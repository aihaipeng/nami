import AppKit
import Foundation
import NaturalLanguage
import SwiftUI
import Translation

private typealias NamiTranslationCallback = @convention(c) (
    UnsafeMutableRawPointer?,
    UnsafePointer<CChar>?
) -> Void

private struct CallbackBox: @unchecked Sendable {
    let callback: NamiTranslationCallback
    let context: UnsafeMutableRawPointer?

    func invoke(json: String) {
        json.withCString { pointer in
            callback(context, pointer)
        }
    }
}

private struct BridgeItem: Encodable {
    let text: String
    let detectedLanguage: String?
    let score: Double?
}

private struct BridgeResponse: Encodable {
    let ok: Bool
    let items: [BridgeItem]?
    let error: String?
    let code: String?
}

private enum RequestedStrategy {
    case highFidelity
    case lowLatency

    init(raw: String) {
        self = raw == "low_latency" ? .lowLatency : .highFidelity
    }
}

private let placeholderRegex = try! NSRegularExpression(pattern: #"\[NAMIX*[0-9]+\]"#)

@available(macOS 15.0, *)
private final class InstalledPairCache: @unchecked Sendable {
    static let shared = InstalledPairCache()
    private let lock = NSLock()
    private var entries: [String: Date] = [:]
    private let maxEntries = 64
    private let ttl: TimeInterval = 60

    func isInstalledCached(key: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        let now = Date()
        guard let expiresAt = entries[key] else { return false }
        if expiresAt <= now {
            entries.removeValue(forKey: key)
            return false
        }
        return true
    }

    func markInstalled(key: String) {
        lock.lock()
        defer { lock.unlock() }
        let now = Date()
        if entries.count >= maxEntries {
            entries = entries.filter { $0.value > now }
            if entries.count >= maxEntries, let oldest = entries.min(by: { $0.value < $1.value })?.key {
                entries.removeValue(forKey: oldest)
            }
        }
        entries[key] = now.addingTimeInterval(ttl)
    }
}

private func encodeResponse(_ response: BridgeResponse) -> String {
    let encoder = JSONEncoder()
    guard let data = try? encoder.encode(response),
          let string = String(data: data, encoding: .utf8)
    else {
        return "{\"ok\":false,\"error\":\"Apple Translate returned an unreadable response.\",\"code\":\"failed\"}"
    }
    return string
}

private func nlLanguageToAppleIdentifier(_ language: NLLanguage) -> String? {
    switch language {
    case .arabic: return "ar-AE"
    case .simplifiedChinese: return "zh-Hans"
    case .traditionalChinese: return "zh-Hant"
    case .danish: return "da"
    case .dutch: return "nl"
    case .english: return "en"
    case .finnish: return "fi"
    case .french: return "fr"
    case .german: return "de"
    case .hebrew: return "he"
    case .hindi: return "hi"
    case .indonesian: return "id"
    case .italian: return "it"
    case .japanese: return "ja"
    case .korean: return "ko"
    case .malay: return "ms"
    case .norwegian: return "nb"
    case .polish: return "pl"
    case .portuguese: return "pt"
    case .russian: return "ru"
    case .spanish: return "es"
    case .swedish: return "sv"
    case .thai: return "th"
    case .turkish: return "tr"
    case .ukrainian: return "uk"
    case .vietnamese: return "vi"
    default: return nil
    }
}

private func canonicalLanguageGroup(_ identifier: String) -> String {
    let normalized = identifier.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    switch normalized {
    case "zh", "zh-cn", "zh-hans", "zh-hans-cn", "zh-chs":
        return "zh-hans"
    case "zh-hk", "zh-hant-hk", "zh-mo", "zh-hant-mo":
        return "zh-hk"
    case "zh-tw", "zh-hant", "zh-hant-tw", "zh-cht":
        return "zh-hant"
    case "ar", "ar-ae":
        return "ar"
    case "en", "en-us":
        return "en"
    case "en-gb":
        return "en-gb"
    case "pt", "pt-br":
        return "pt"
    case "pt-pt":
        return "pt-pt"
    case "fr-ca":
        return "fr-ca"
    case "es-mx":
        return "es-mx"
    case "iw", "he":
        return "he"
    case "no", "nb":
        return "nb"
    default:
        return normalized
    }
}

private func baseLanguage(_ identifier: String) -> String {
    let group = canonicalLanguageGroup(identifier)
    return group.split(separator: "-").first.map(String.init) ?? group
}

private enum LanguageRelation {
    case identical
    case chineseScriptConvert(toTraditional: Bool)
    case unsupportedRegionalVariant
    case crossLanguage
}

private func languageRelation(_ source: String, _ target: String) -> LanguageRelation {
    let srcGroup = canonicalLanguageGroup(source)
    let tgtGroup = canonicalLanguageGroup(target)
    if srcGroup == tgtGroup {
        return .identical
    }
    let srcBase = baseLanguage(srcGroup)
    let tgtBase = baseLanguage(tgtGroup)
    if srcBase != tgtBase {
        return .crossLanguage
    }
    if srcBase == "zh" {
        let srcIsSimp = srcGroup == "zh-hans"
        let tgtIsSimp = tgtGroup == "zh-hans"
        if srcIsSimp != tgtIsSimp {
            return .chineseScriptConvert(toTraditional: srcIsSimp)
        }
    }
    return .unsupportedRegionalVariant
}

private func convertChineseScriptOffline(_ text: String, toTraditional: Bool) -> String {
    let transform = StringTransform(toTraditional ? "Hans-Hant" : "Hant-Hans")
    let ns = text as NSString
    let matches = placeholderRegex.matches(in: text, range: NSRange(location: 0, length: ns.length))
    if matches.isEmpty {
        return text.applyingTransform(transform, reverse: false) ?? text
    }
    var output = ""
    var cursor = 0
    for match in matches {
        if match.range.location > cursor {
            let chunk = ns.substring(with: NSRange(location: cursor, length: match.range.location - cursor))
            output += chunk.applyingTransform(transform, reverse: false) ?? chunk
        }
        output += ns.substring(with: match.range)
        cursor = match.range.location + match.range.length
    }
    if cursor < ns.length {
        let tail = ns.substring(from: cursor)
        output += tail.applyingTransform(transform, reverse: false) ?? tail
    }
    return output
}

private struct ScriptCounts {
    var han = 0
    var kana = 0
    var hangul = 0
    var latin = 0
    var latinNonAscii = 0
    var cyrillic = 0
    var arabic = 0
    var hebrew = 0
    var thai = 0
    var devanagari = 0
    var totalLetters = 0
    var hanBuffer = ""
}

private func analyzeScripts(_ text: String) -> ScriptCounts {
    var counts = ScriptCounts()
    for scalar in text.unicodeScalars {
        let v = scalar.value
        let isHan = (0x3400...0x4DBF).contains(v)
            || (0x4E00...0x9FFF).contains(v)
            || (0xF900...0xFAFF).contains(v)
            || (0x20000...0x2EBEF).contains(v)
            || (0x30000...0x323AF).contains(v)
        let isKana = (0x3040...0x309F).contains(v)
            || (0x30A0...0x30FF).contains(v)
            || (0x31F0...0x31FF).contains(v)
            || (0xFF66...0xFF9F).contains(v)
        let isHangul = (0x1100...0x11FF).contains(v)
            || (0x3130...0x318F).contains(v)
            || (0xA960...0xA97F).contains(v)
            || (0xAC00...0xD7AF).contains(v)
            || (0xD7B0...0xD7FF).contains(v)
        let isLatin = (0x0041...0x005A).contains(v)
            || (0x0061...0x007A).contains(v)
            || (0x00C0...0x024F).contains(v)
            || (0x1E00...0x1EFF).contains(v)

        if isHan {
            counts.han += 1
            counts.totalLetters += 1
            if counts.hanBuffer.count < 256 {
                counts.hanBuffer.unicodeScalars.append(scalar)
            }
        } else if isKana {
            counts.kana += 1
            counts.totalLetters += 1
        } else if isHangul {
            counts.hangul += 1
            counts.totalLetters += 1
        } else if isLatin {
            counts.latin += 1
            counts.totalLetters += 1
            if v > 0x7F {
                counts.latinNonAscii += 1
            }
        } else if (0x0400...0x052F).contains(v) {
            counts.cyrillic += 1
            counts.totalLetters += 1
        } else if (0x0600...0x06FF).contains(v) || (0x0750...0x077F).contains(v) || (0x08A0...0x08FF).contains(v) {
            counts.arabic += 1
            counts.totalLetters += 1
        } else if (0x0590...0x05FF).contains(v) {
            counts.hebrew += 1
            counts.totalLetters += 1
        } else if (0x0E00...0x0E7F).contains(v) {
            counts.thai += 1
            counts.totalLetters += 1
        } else if (0x0900...0x097F).contains(v) {
            counts.devanagari += 1
            counts.totalLetters += 1
        } else if CharacterSet.letters.contains(scalar) {
            counts.totalLetters += 1
        }
    }
    return counts
}

private func classifyHanScript(_ hanSample: String) -> String {
    guard !hanSample.isEmpty else { return "zh-Hans" }
    let toHans = hanSample.applyingTransform(StringTransform("Hant-Hans"), reverse: false) ?? hanSample
    let toHant = hanSample.applyingTransform(StringTransform("Hans-Hant"), reverse: false) ?? hanSample
    let origChars = Array(hanSample)
    let hansChars = Array(toHans)
    let hantChars = Array(toHant)
    let diffToHans = zip(origChars, hansChars).filter { $0 != $1 }.count
    let diffToHant = zip(origChars, hantChars).filter { $0 != $1 }.count
    if diffToHans > diffToHant {
        return "zh-Hant"
    }
    return "zh-Hans"
}

private func detectLanguage(for text: String) -> (identifier: String, score: Double?)? {
    let range = NSRange(text.startIndex..<text.endIndex, in: text)
    let cleaned = placeholderRegex.stringByReplacingMatches(in: text, options: [], range: range, withTemplate: " ")
    let counts = analyzeScripts(cleaned)
    guard counts.totalLetters > 0 else { return nil }

    // Unconstrained recognizer avoids forcing unsupported languages or short English words into
    // arbitrary supported buckets with inflated probabilities.
    let recognizer = NLLanguageRecognizer()
    recognizer.processString(cleaned)
    let ranked = recognizer.languageHypotheses(withMaximum: 5).sorted { $0.value > $1.value }

    // Distinctive non-Latin scripts first.
    if counts.kana > 0 && (counts.kana >= 2 || counts.kana * 5 >= counts.totalLetters) {
        let score = ranked.first(where: { $0.key == .japanese })?.value
        return ("ja", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.hangul > 0 && (counts.hangul >= 2 || counts.hangul * 5 >= counts.totalLetters) {
        let score = ranked.first(where: { $0.key == .korean })?.value
        return ("ko", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.han > 0 && counts.kana == 0 && counts.hangul == 0
        && (counts.han >= 4 || counts.han * 5 >= counts.totalLetters)
    {
        let scriptId = classifyHanScript(counts.hanBuffer)
        let targetNL: NLLanguage = scriptId == "zh-Hant" ? .traditionalChinese : .simplifiedChinese
        let score = ranked.first(where: { $0.key == targetNL })?.value
            ?? ranked.first(where: { $0.key == .simplifiedChinese || $0.key == .traditionalChinese })?.value
        return (scriptId, score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.hebrew > 0 && counts.hebrew * 2 >= counts.totalLetters {
        let score = ranked.first(where: { $0.key == .hebrew })?.value
        return ("he", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.arabic > 0 && counts.arabic * 2 >= counts.totalLetters {
        let score = ranked.first(where: { $0.key == .arabic })?.value
        return ("ar-AE", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.thai > 0 && counts.thai * 2 >= counts.totalLetters {
        let score = ranked.first(where: { $0.key == .thai })?.value
        return ("th", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.devanagari > 0 && counts.devanagari * 2 >= counts.totalLetters {
        let score = ranked.first(where: { $0.key == .hindi })?.value
        return ("hi", score.map { min(1.0, max(0.0, $0)) })
    }
    if counts.cyrillic > 0 && counts.cyrillic * 2 >= counts.totalLetters {
        if let best = ranked.first(where: { $0.key == .russian || $0.key == .ukrainian }),
           let id = nlLanguageToAppleIdentifier(best.key)
        {
            return (id, min(1.0, max(0.0, best.value)))
        }
        return ("ru", nil)
    }

    let pureAsciiLatin = counts.latin > 0
        && counts.latinNonAscii == 0
        && counts.latin == counts.totalLetters

    if pureAsciiLatin {
        if let top = ranked.first {
            if top.key == .english && top.value >= 0.20 {
                return ("en", min(1.0, max(0.0, top.value)))
            }
            let nonEnglishThreshold: Double
            if counts.latin <= 10 {
                nonEnglishThreshold = 0.92
            } else if counts.latin < 30 {
                nonEnglishThreshold = 0.80
            } else {
                nonEnglishThreshold = 0.50
            }
            if top.value >= nonEnglishThreshold {
                if let id = nlLanguageToAppleIdentifier(top.key) {
                    return (id, min(1.0, max(0.0, top.value)))
                }
                // High-confidence unsupported language (e.g. long Esperanto/Latin prose):
                // hand off to system framework rather than forcing a wrong supported language.
                if counts.latin >= 20 && top.value >= 0.85 {
                    return nil
                }
            }
        }
        if let en = ranked.first(where: { $0.key == .english }) {
            return ("en", min(1.0, max(0.0, en.value)))
        }
        // Very short ASCII tokens like "Hi" or "OK" where NLLanguageRecognizer guesses Catalan/Polish.
        if counts.latin <= 10 {
            return ("en", nil)
        }
    }

    if let top = ranked.first {
        if let id = nlLanguageToAppleIdentifier(top.key), top.value >= 0.25 {
            return (id, min(1.0, max(0.0, top.value)))
        }
        // If top hypothesis is confidently an unsupported language, do not coerce into a weaker supported guess.
        if nlLanguageToAppleIdentifier(top.key) == nil && top.value >= 0.70 {
            return nil
        }
    }
    if let bestSupported = ranked.first(where: { nlLanguageToAppleIdentifier($0.key) != nil && $0.value >= 0.25 }),
       let id = nlLanguageToAppleIdentifier(bestSupported.key)
    {
        return (id, min(1.0, max(0.0, bestSupported.value)))
    }
    return nil
}

private final class AppleTranslationRegistry: @unchecked Sendable {
    static let shared = AppleTranslationRegistry()

    private let lock = NSLock()
    private var tasks: [UInt64: Task<Void, Never>] = [:]
    private var cancelHandlers: [UInt64: () -> Void] = [:]
    private var cancelledIds: Set<UInt64> = []

    func start(requestId: UInt64, operation: @escaping @Sendable () async -> Void) {
        lock.lock()
        tasks[requestId] = Task.detached(priority: .userInitiated, operation: operation)
        lock.unlock()
    }

    func setCancelHandler(requestId: UInt64, handler: @escaping () -> Void) {
        var shouldRunNow = false
        lock.lock()
        if cancelledIds.contains(requestId) || tasks[requestId] == nil {
            shouldRunNow = true
        } else {
            cancelHandlers[requestId] = handler
        }
        lock.unlock()
        if shouldRunNow {
            handler()
        }
    }

    func isActive(requestId: UInt64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return tasks[requestId] != nil && !cancelledIds.contains(requestId)
    }

    func finish(requestId: UInt64) {
        lock.lock()
        tasks.removeValue(forKey: requestId)
        cancelHandlers.removeValue(forKey: requestId)
        cancelledIds.remove(requestId)
        lock.unlock()
    }

    func cancel(requestId: UInt64) {
        lock.lock()
        guard let task = tasks[requestId], cancelledIds.insert(requestId).inserted else {
            lock.unlock()
            return
        }
        let handler = cancelHandlers.removeValue(forKey: requestId)
        lock.unlock()
        task.cancel()
        handler?()
    }
}

private enum AppleBridgeError: Error {
    case cancelled
    case notInstalled
    case unsupportedPair
    case unsupportedVariant
    case unableToIdentify
    case failed(String)

    var response: BridgeResponse {
        switch self {
        case .cancelled:
            return BridgeResponse(ok: false, items: nil, error: "cancelled", code: "cancelled")
        case .notInstalled:
            return BridgeResponse(
                ok: false,
                items: nil,
                error: "Apple Translate language pack is not downloaded. Download it in System Settings → General → Language & Region → Translation Languages.",
                code: "not_installed"
            )
        case .unsupportedPair:
            return BridgeResponse(
                ok: false,
                items: nil,
                error: "This language pair is not supported by Apple Translate.",
                code: "unsupported"
            )
        case .unsupportedVariant:
            return BridgeResponse(
                ok: false,
                items: nil,
                error: "Apple Translate does not support translating between regional variants of the same language.",
                code: "unsupported_variant"
            )
        case .unableToIdentify:
            return BridgeResponse(
                ok: false,
                items: nil,
                error: "Apple Translate could not detect the source language. Choose a source language manually.",
                code: "unable_to_identify"
            )
        case .failed(let message):
            return BridgeResponse(ok: false, items: nil, error: message, code: "failed")
        }
    }
}

@available(macOS 15.0, *)
private func classifyError(_ error: Error) -> AppleBridgeError {
    if let bridgeError = error as? AppleBridgeError {
        return bridgeError
    }
    if error is CancellationError {
        return .cancelled
    }
    #if compiler(>=6.2)
    if #available(macOS 26.0, *) {
        if TranslationError.alreadyCancelled ~= error {
            return .cancelled
        }
        if TranslationError.notInstalled ~= error {
            return .notInstalled
        }
    }
    #endif
    if TranslationError.unsupportedSourceLanguage ~= error
        || TranslationError.unsupportedTargetLanguage ~= error
        || TranslationError.unsupportedLanguagePairing ~= error {
        return .unsupportedPair
    }
    if TranslationError.unableToIdentifyLanguage ~= error {
        return .unableToIdentify
    }
    let description = error.localizedDescription.trimmingCharacters(in: .whitespacesAndNewlines)
    if description.isEmpty {
        return .failed("Apple Translate failed. Try again.")
    }
    let lowered = description.lowercased()
    if lowered.contains("cancel") {
        return .cancelled
    }
    if lowered.contains("offline") || lowered.contains("not installed") || lowered.contains("download") {
        return .notInstalled
    }
    return .failed(description)
}

@available(macOS 15.0, *)
private final class PassthroughHostingView<Content: View>: NSHostingView<Content> {
    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }
}

@available(macOS 15.0, *)
private struct HostedJob {
    let requestId: UInt64
    let source: Locale.Language?
    let target: Locale.Language
    let texts: [String]
    let useSkipAttributes: Bool
    let completion: (Result<[(text: String, detectedLanguage: String)], AppleBridgeError>) -> Void
}

@available(macOS 15.0, *)
@MainActor
private final class AppleTranslationHostModel: ObservableObject {
    @Published var configuration: TranslationSession.Configuration?

    private var queue: [HostedJob] = []
    private var activeJob: HostedJob?
    private var hostingView: PassthroughHostingView<AppleTranslationHostView>?

    var activeRequestId: UInt64? { activeJob?.requestId }

    func enqueue(_ job: HostedJob) {
        queue.append(job)
        pumpIfIdle()
    }

    func cancel(requestId: UInt64) {
        if let index = queue.firstIndex(where: { $0.requestId == requestId }) {
            let removed = queue.remove(at: index)
            removed.completion(.failure(.cancelled))
            return
        }
        if let current = activeJob, current.requestId == requestId {
            activeJob = nil
            configuration = nil
            current.completion(.failure(.cancelled))
            pumpIfIdle()
        }
    }

    private func attachToActiveWindowIfPossible() -> Bool {
        let candidate = NSApp.keyWindow
            ?? NSApp.mainWindow
            ?? NSApp.windows.first(where: { $0.isVisible && $0.canBecomeKey })
        guard let window = candidate, let contentView = window.contentView else {
            return false
        }
        if let existing = hostingView {
            if existing.superview !== contentView {
                existing.removeFromSuperview()
                existing.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
                contentView.addSubview(existing)
            }
        } else {
            let view = PassthroughHostingView(rootView: AppleTranslationHostView(model: self))
            view.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
            view.translatesAutoresizingMaskIntoConstraints = true
            contentView.addSubview(view)
            hostingView = view
        }
        return true
    }

    private func pumpIfIdle() {
        guard activeJob == nil, !queue.isEmpty else { return }
        let next = queue.removeFirst()
        guard attachToActiveWindowIfPossible() else {
            next.completion(.failure(.failed("Apple Translate requires an active Nami window on this macOS version.")))
            pumpIfIdle()
            return
        }
        activeJob = next
        configuration = TranslationSession.Configuration(source: next.source, target: next.target)
    }

    func executeActive(requestId: UInt64?, with session: TranslationSession) async {
        guard let job = activeJob, requestId == job.requestId else { return }
        do {
            let translated = try await translateTexts(
                job.texts,
                with: session,
                useSkipAttributes: job.useSkipAttributes
            )
            finishActive(requestId: job.requestId, result: .success(translated))
        } catch {
            finishActive(requestId: job.requestId, result: .failure(classifyError(error)))
        }
    }

    private func finishActive(
        requestId: UInt64,
        result: Result<[(text: String, detectedLanguage: String)], AppleBridgeError>
    ) {
        guard let current = activeJob, current.requestId == requestId else { return }
        activeJob = nil
        configuration = nil
        current.completion(result)
        pumpIfIdle()
    }
}

@available(macOS 15.0, *)
private struct AppleTranslationHostView: View {
    @ObservedObject var model: AppleTranslationHostModel

    var body: some View {
        let requestId = model.activeRequestId
        Color.clear
            .frame(width: 1, height: 1)
            .allowsHitTesting(false)
            .translationTask(model.configuration) { session in
                await model.executeActive(requestId: requestId, with: session)
            }
            .id(requestId)
    }
}

@available(macOS 15.0, *)
@MainActor
private enum AppleTranslationHost {
    static let shared = AppleTranslationHostModel()
}

@available(macOS 15.0, *)
private func runHostedBatch(
    requestId: UInt64,
    source: Locale.Language?,
    target: Locale.Language,
    texts: [String],
    useSkipAttributes: Bool
) async throws -> [(text: String, detectedLanguage: String)] {
    try await withTaskCancellationHandler {
        try await withCheckedThrowingContinuation { continuation in
            Task { @MainActor in
                AppleTranslationRegistry.shared.setCancelHandler(requestId: requestId) {
                    Task { @MainActor in
                        AppleTranslationHost.shared.cancel(requestId: requestId)
                    }
                }
                guard AppleTranslationRegistry.shared.isActive(requestId: requestId) else {
                    continuation.resume(throwing: AppleBridgeError.cancelled)
                    return
                }
                AppleTranslationHost.shared.enqueue(
                    HostedJob(
                        requestId: requestId,
                        source: source,
                        target: target,
                        texts: texts,
                        useSkipAttributes: useSkipAttributes,
                        completion: { result in
                            switch result {
                            case .success(let items):
                                continuation.resume(returning: items)
                            case .failure(let error):
                                continuation.resume(throwing: error)
                            }
                        }
                    )
                )
            }
        }
    } onCancel: {
        Task { @MainActor in
            AppleTranslationHost.shared.cancel(requestId: requestId)
        }
    }
}

#if compiler(>=6.2)
@available(macOS 26.4, *)
private func makeSkipProtectedAttributedString(_ text: String) -> AttributedString? {
    let ns = text as NSString
    let matches = placeholderRegex.matches(in: text, range: NSRange(location: 0, length: ns.length))
    guard !matches.isEmpty else { return nil }
    var result = AttributedString()
    var cursor = 0
    for match in matches {
        if match.range.location > cursor {
            let chunk = ns.substring(with: NSRange(location: cursor, length: match.range.location - cursor))
            result.append(AttributedString(chunk))
        }
        var token = AttributedString(ns.substring(with: match.range))
        token.translation.skipsTranslation = true
        result.append(token)
        cursor = match.range.location + match.range.length
    }
    if cursor < ns.length {
        result.append(AttributedString(ns.substring(from: cursor)))
    }
    return result
}
#endif

@available(macOS 15.0, *)
private func translateGroup(
    requestId: UInt64,
    sourceIdentifier: String?,
    targetIdentifier: String,
    texts: [String],
    strategy: RequestedStrategy
) async throws -> [(text: String, detectedLanguage: String)] {
    if Task.isCancelled {
        throw AppleBridgeError.cancelled
    }
    if let sourceIdentifier {
        switch languageRelation(sourceIdentifier, targetIdentifier) {
        case .identical:
            return texts.map { (text: $0, detectedLanguage: sourceIdentifier) }
        case .chineseScriptConvert(let toTraditional):
            return texts.map {
                (
                    text: convertChineseScriptOffline($0, toTraditional: toTraditional),
                    detectedLanguage: sourceIdentifier
                )
            }
        case .unsupportedRegionalVariant:
            throw AppleBridgeError.unsupportedVariant
        case .crossLanguage:
            break
        }
    }
    let targetLanguage = Locale.Language(identifier: targetIdentifier)
    let sourceLanguage = sourceIdentifier.map { Locale.Language(identifier: $0) }

    #if compiler(>=6.2)
    if let sourceLanguage, #available(macOS 26.4, *) {
        let preferred: TranslationSession.Strategy = strategy == .lowLatency ? .lowLatency : .highFidelity
        let preferredTag = strategy == .lowLatency ? "low" : "high"
        let pairBase = "\(sourceIdentifier ?? "")->\(targetIdentifier)"
        var effectiveStrategy = preferred
        let cachedPreferred = InstalledPairCache.shared.isInstalledCached(key: "26.4:\(preferredTag):\(pairBase)")
        let cachedHighFallback = !cachedPreferred
            && preferred == .lowLatency
            && InstalledPairCache.shared.isInstalledCached(key: "26.4:high:\(pairBase)")
        if cachedHighFallback {
            effectiveStrategy = .highFidelity
        } else if !cachedPreferred {
            var status = await LanguageAvailability(preferredStrategy: preferred)
                .status(from: sourceLanguage, to: targetLanguage)
            // If auto-detect produced one of the 6 extended languages while lowLatency was requested,
            // seamlessly fall back to highFidelity before declaring the pair unsupported.
            if status == .unsupported && preferred == .lowLatency {
                let highStatus = await LanguageAvailability(preferredStrategy: .highFidelity)
                    .status(from: sourceLanguage, to: targetLanguage)
                if highStatus != .unsupported {
                    effectiveStrategy = .highFidelity
                    status = highStatus
                }
            }
            try requireInstalled(status)
            let effectiveTag = effectiveStrategy == .lowLatency ? "low" : "high"
            InstalledPairCache.shared.markInstalled(key: "26.4:\(effectiveTag):\(pairBase)")
        }
        try Task.checkCancellation()
        let session = TranslationSession(
            installedSource: sourceLanguage,
            target: targetLanguage,
            preferredStrategy: effectiveStrategy
        )
        AppleTranslationRegistry.shared.setCancelHandler(requestId: requestId) {
            session.cancel()
        }
        return try await translateTexts(
            texts,
            with: session,
            useSkipAttributes: effectiveStrategy == .highFidelity
        )
    }
    #endif

    let availability = LanguageAvailability()
    if let sourceLanguage {
        let pairKey = "base:\(sourceIdentifier ?? "")->\(targetIdentifier)"
        if !InstalledPairCache.shared.isInstalledCached(key: pairKey) {
            try requireInstalled(await availability.status(from: sourceLanguage, to: targetLanguage))
            InstalledPairCache.shared.markInstalled(key: pairKey)
        }
    } else {
        for text in texts {
            try Task.checkCancellation()
            try requireInstalled(try await availability.status(for: text, to: targetLanguage))
        }
    }
    try Task.checkCancellation()
    #if compiler(>=6.2)
    if let sourceLanguage, #available(macOS 26.0, *) {
        let session = TranslationSession(installedSource: sourceLanguage, target: targetLanguage)
        AppleTranslationRegistry.shared.setCancelHandler(requestId: requestId) {
            session.cancel()
        }
        return try await translateTexts(texts, with: session, useSkipAttributes: false)
    }
    #endif
    return try await runHostedBatch(
        requestId: requestId,
        source: sourceLanguage,
        target: targetLanguage,
        texts: texts,
        useSkipAttributes: false
    )
}

@available(macOS 15.0, *)
private func requireInstalled(_ status: LanguageAvailability.Status) throws {
    switch status {
    case .installed: return
    case .supported: throw AppleBridgeError.notInstalled
    case .unsupported: throw AppleBridgeError.unsupportedPair
    @unknown default: throw AppleBridgeError.unsupportedPair
    }
}

@available(macOS 15.0, *)
private func translateTexts(
    _ texts: [String],
    with session: TranslationSession,
    useSkipAttributes: Bool
) async throws -> [(text: String, detectedLanguage: String)] {
    let requests: [TranslationSession.Request] = texts.enumerated().map { index, text in
        #if compiler(>=6.2)
        if useSkipAttributes, #available(macOS 26.4, *),
           let protected = makeSkipProtectedAttributedString(text)
        {
            return TranslationSession.Request(sourceText: protected, clientIdentifier: String(index))
        }
        #endif
        return TranslationSession.Request(sourceText: text, clientIdentifier: String(index))
    }
    let responses = try await session.translations(from: requests)
    let malformed = AppleBridgeError.failed("Apple Translate returned an incomplete result. Try again.")
    guard responses.count == requests.count else { throw malformed }
    var ordered = Array<(text: String, detectedLanguage: String)?>(repeating: nil, count: texts.count)
    for response in responses {
        guard let index = response.clientIdentifier.flatMap(Int.init),
              ordered.indices.contains(index), ordered[index] == nil else { throw malformed }
        ordered[index] = (response.targetText, response.sourceLanguage.minimalIdentifier)
    }
    return ordered.compactMap { $0 }
}

@available(macOS 15.0, *)
private func executeTranslation(
    requestId: UInt64,
    texts: [String],
    source: String,
    target: String,
    strategy: RequestedStrategy
) async -> BridgeResponse {
    do {
        if texts.isEmpty {
            return BridgeResponse(ok: true, items: [], error: nil, code: nil)
        }
        if source != "auto" {
            let results = try await translateGroup(
                requestId: requestId,
                sourceIdentifier: source,
                targetIdentifier: target,
                texts: texts,
                strategy: strategy
            )
            let items = results.map { item in
                BridgeItem(text: item.text, detectedLanguage: nil, score: nil)
            }
            return BridgeResponse(ok: true, items: items, error: nil, code: nil)
        }

        // Auto-detect source language per segment while preserving original ordering.
        var groupedIndices: [String: [Int]] = [:]
        var groupOrder: [String] = []
        var scores = Array<Double?>(repeating: nil, count: texts.count)
        let unknownKey = "__auto__"

        for (index, text) in texts.enumerated() {
            if let detected = detectLanguage(for: text) {
                scores[index] = detected.score
                if groupedIndices[detected.identifier] == nil {
                    groupOrder.append(detected.identifier)
                }
                groupedIndices[detected.identifier, default: []].append(index)
            } else {
                if groupedIndices[unknownKey] == nil {
                    groupOrder.append(unknownKey)
                }
                groupedIndices[unknownKey, default: []].append(index)
            }
        }

        var output = Array<BridgeItem?>(repeating: nil, count: texts.count)
        for key in groupOrder {
            guard let indices = groupedIndices[key], !indices.isEmpty else { continue }
            let groupTexts = indices.map { texts[$0] }
            let groupSource = key == unknownKey ? nil : key
            let translated = try await translateGroup(
                requestId: requestId,
                sourceIdentifier: groupSource,
                targetIdentifier: target,
                texts: groupTexts,
                strategy: strategy
            )
            for (offset, originalIndex) in indices.enumerated() {
                let row = translated[offset]
                let detectedLang = row.detectedLanguage.isEmpty ? (groupSource ?? "und") : row.detectedLanguage
                output[originalIndex] = BridgeItem(
                    text: row.text,
                    detectedLanguage: detectedLang,
                    score: scores[originalIndex]
                )
            }
        }

        let finalized = output.enumerated().map { index, item in
            item ?? BridgeItem(text: texts[index], detectedLanguage: "und", score: nil)
        }
        return BridgeResponse(ok: true, items: finalized, error: nil, code: nil)
    } catch let bridgeError as AppleBridgeError {
        return bridgeError.response
    } catch {
        return classifyError(error).response
    }
}

@_cdecl("nami_apple_translation_available")
public func namiAppleTranslationAvailable() -> Bool {
    if #available(macOS 15.0, *) {
        return true
    }
    return false
}

@_cdecl("nami_apple_translation_supported_languages")
public func namiAppleTranslationSupportedLanguages(
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void,
    _ context: UnsafeMutableRawPointer?
) {
    let box = CallbackBox(callback: callback, context: context)
    guard #available(macOS 15.0, *) else {
        box.invoke(json: "[]")
        return
    }
    Task.detached(priority: .userInitiated) {
        let supported = await LanguageAvailability().supportedLanguages
        let ids = supported.map { $0.minimalIdentifier }.sorted()
        let encoded: String
        if let data = try? JSONEncoder().encode(ids),
           let string = String(data: data, encoding: .utf8)
        {
            encoded = string
        } else {
            encoded = "[]"
        }
        box.invoke(json: encoded)
    }
}

@_cdecl("nami_apple_translation_cancel")
public func namiAppleTranslationCancel(_ requestId: UInt64) {
    AppleTranslationRegistry.shared.cancel(requestId: requestId)
}

@_cdecl("nami_apple_translation_translate")
public func namiAppleTranslationTranslate(
    _ requestId: UInt64,
    _ textsJson: UnsafePointer<CChar>,
    _ source: UnsafePointer<CChar>,
    _ target: UnsafePointer<CChar>,
    _ strategy: UnsafePointer<CChar>,
    _ callback: @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<CChar>?) -> Void,
    _ context: UnsafeMutableRawPointer?
) {
    let box = CallbackBox(callback: callback, context: context)
    guard #available(macOS 15.0, *) else {
        box.invoke(json: encodeResponse(BridgeResponse(
            ok: false,
            items: nil,
            error: "Apple Translate requires macOS 15 or later.",
            code: "platform_unavailable"
        )))
        return
    }

    let rawJson = String(cString: textsJson)
    let sourceCode = String(cString: source)
    let targetCode = String(cString: target)
    let requestedStrategy = RequestedStrategy(raw: String(cString: strategy))

    guard let jsonData = rawJson.data(using: .utf8),
          let texts = try? JSONDecoder().decode([String].self, from: jsonData)
    else {
        box.invoke(json: encodeResponse(BridgeResponse(
            ok: false,
            items: nil,
            error: "Invalid Apple Translate request payload.",
            code: "invalid_argument"
        )))
        return
    }

    AppleTranslationRegistry.shared.start(requestId: requestId) {
        let response = await executeTranslation(
            requestId: requestId,
            texts: texts,
            source: sourceCode,
            target: targetCode,
            strategy: requestedStrategy
        )
        AppleTranslationRegistry.shared.finish(requestId: requestId)
        box.invoke(json: encodeResponse(response))
    }
}
