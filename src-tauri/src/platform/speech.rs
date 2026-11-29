use nami::speech::{
    av_speech_rate, resolve_text_speech_language, select_best_voice, speech_language_sample,
    split_speech_chunks, LanguageHypothesis, SpeechState, SpeechTarget, VoiceCandidate,
    MAX_SPEECH_UTF16_LEN,
};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, Bool, NSObject, Sel};
use objc2::{class, define_class, msg_send, sel, AnyThread};
use objc2_foundation::{NSString, NSURL};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const AV_SPEECH_BOUNDARY_IMMEDIATE: isize = 0;
const AV_VOICE_TRAIT_NOVELTY: usize = 1 << 0;
const AV_VOICE_TRAIT_PERSONAL: usize = 1 << 1;
const VOICE_CACHE_TTL: Duration = Duration::from_secs(30);

unsafe extern "C" {
    static AVSpeechUtteranceMinimumSpeechRate: f32;
    static AVSpeechUtteranceMaximumSpeechRate: f32;
    static AVSpeechUtteranceDefaultSpeechRate: f32;
}

type StateCallback = Arc<dyn Fn(SpeechState) + Send + Sync>;
type VoiceCacheSlot = Mutex<Option<(Instant, Vec<VoiceCandidate>)>>;

static SPEAKING_ACTIVE: AtomicBool = AtomicBool::new(false);
static SPEECH_SESSION: AtomicU64 = AtomicU64::new(0);
static STATE_CALLBACK: OnceLock<Mutex<Option<StateCallback>>> = OnceLock::new();
static VOICE_CACHE: OnceLock<VoiceCacheSlot> = OnceLock::new();
static VOICE_WARMING: AtomicBool = AtomicBool::new(false);

pub struct PreparedSpeech {
    pub chunks: VecDeque<String>,
    pub voice_identifier: String,
    pub rate_key: String,
    pub target: SpeechTarget,
}

struct DelegateIvars;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[ivars = DelegateIvars]
    struct NamiSpeechDelegate;

    impl NamiSpeechDelegate {
        #[unsafe(method(speechSynthesizer:didFinishSpeechUtterance:))]
        fn did_finish(&self, _synthesizer: *mut AnyObject, utterance: *mut AnyObject) {
            let ptr = utterance as usize;
            if ptr != 0 {
                super::defer_on_main(move || handle_utterance_event(ptr, true));
            }
        }

        #[unsafe(method(speechSynthesizer:didCancelSpeechUtterance:))]
        fn did_cancel(&self, _synthesizer: *mut AnyObject, utterance: *mut AnyObject) {
            let ptr = utterance as usize;
            if ptr != 0 {
                super::defer_on_main(move || handle_utterance_event(ptr, false));
            }
        }
    }
);

impl NamiSpeechDelegate {
    fn new() -> Retained<Self> {
        let allocated = Self::alloc().set_ivars(DelegateIvars);
        unsafe { msg_send![super(allocated), init] }
    }
}

struct MainThreadSpeechEngine {
    delegate: Retained<NamiSpeechDelegate>,
    synthesizer: Option<Retained<AnyObject>>,
    active_utterance: Option<Retained<AnyObject>>,
    active_utterance_ptr: usize,
    session_id: u64,
    pending_chunks: VecDeque<String>,
    voice_identifier: String,
    rate_key: String,
    state: SpeechState,
}

impl MainThreadSpeechEngine {
    fn new() -> Self {
        Self {
            delegate: NamiSpeechDelegate::new(),
            synthesizer: None,
            active_utterance: None,
            active_utterance_ptr: 0,
            session_id: 0,
            pending_chunks: VecDeque::new(),
            voice_identifier: String::new(),
            rate_key: String::new(),
            state: SpeechState::idle(),
        }
    }

    fn teardown_synthesizer(&mut self) {
        self.active_utterance = None;
        self.active_utterance_ptr = 0;
        self.pending_chunks.clear();
        if let Some(synthesizer) = self.synthesizer.take() {
            unsafe {
                let _: () = msg_send![&*synthesizer, setDelegate: std::ptr::null::<AnyObject>()];
                let _: Bool = msg_send![
                    &*synthesizer,
                    stopSpeakingAtBoundary: AV_SPEECH_BOUNDARY_IMMEDIATE
                ];
            }
        }
    }

    fn speak_next_chunk(&mut self) -> Result<(), String> {
        let Some(chunk) = self.pending_chunks.pop_front() else {
            return Ok(());
        };
        let Some(synthesizer) = self.synthesizer.as_ref() else {
            return Err("speech_unavailable".into());
        };
        unsafe {
            let voice = voice_by_identifier(&self.voice_identifier)
                .ok_or_else(|| "speech_unavailable".to_string())?;
            let text = NSString::from_str(&chunk);
            let utterance: Option<Retained<AnyObject>> =
                msg_send![class!(AVSpeechUtterance), speechUtteranceWithString: &*text];
            let utterance = utterance.ok_or_else(|| "speech_unavailable".to_string())?;
            let _: () = msg_send![&*utterance, setVoice: &*voice];
            let rate = av_speech_rate(
                &self.rate_key,
                AVSpeechUtteranceMinimumSpeechRate,
                AVSpeechUtteranceDefaultSpeechRate,
                AVSpeechUtteranceMaximumSpeechRate,
            );
            let _: () = msg_send![&*utterance, setRate: rate];
            let ptr = Retained::as_ptr(&utterance) as usize;
            self.active_utterance_ptr = ptr;
            self.active_utterance = Some(utterance);
            if let Some(active) = self.active_utterance.as_ref() {
                let _: () = msg_send![&**synthesizer, speakUtterance: &**active];
            }
            Ok(())
        }
    }
}

thread_local! {
    static SPEECH_ENGINE: RefCell<Option<MainThreadSpeechEngine>> = const { RefCell::new(None) };
}

fn with_engine<R>(f: impl FnOnce(&mut MainThreadSpeechEngine) -> R) -> R {
    SPEECH_ENGINE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let engine = guard.get_or_insert_with(MainThreadSpeechEngine::new);
        f(engine)
    })
}

fn notify_state(state: SpeechState) {
    let callback = STATE_CALLBACK
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap()
        .clone();
    if let Some(callback) = callback {
        callback(state);
    }
}

fn handle_utterance_event(utterance_ptr: usize, finished: bool) {
    let next_state = autoreleasepool(|_| {
        with_engine(|engine| {
            let current_session = SPEECH_SESSION.load(Ordering::SeqCst);
            if !engine.state.speaking
                || engine.session_id != current_session
                || engine.active_utterance_ptr != utterance_ptr
            {
                return None;
            }
            engine.active_utterance = None;
            engine.active_utterance_ptr = 0;

            if finished && !engine.pending_chunks.is_empty() && engine.speak_next_chunk().is_ok() {
                return None;
            }

            engine.teardown_synthesizer();
            SPEAKING_ACTIVE.store(false, Ordering::SeqCst);
            engine.state = SpeechState::idle();
            engine.session_id = 0;
            Some(engine.state.clone())
        })
    });
    if let Some(state) = next_state {
        notify_state(state);
    }
}

unsafe fn ns_string_to_rust(value: *mut AnyObject) -> String {
    if value.is_null() {
        return String::new();
    }
    let string: &NSString = &*(value.cast::<NSString>());
    string.to_string()
}

unsafe fn voice_by_identifier(identifier: &str) -> Option<Retained<AnyObject>> {
    let id = NSString::from_str(identifier);
    msg_send![class!(AVSpeechSynthesisVoice), voiceWithIdentifier: &*id]
}

pub fn speech_set_state_callback(callback: StateCallback) {
    *STATE_CALLBACK
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap() = Some(callback);
}

pub fn speech_available_voices() -> Vec<VoiceCandidate> {
    autoreleasepool(|_| unsafe {
        let voices: Option<Retained<AnyObject>> =
            msg_send![class!(AVSpeechSynthesisVoice), speechVoices];
        let Some(voices) = voices else {
            return Vec::new();
        };
        let count: usize = msg_send![&*voices, count];
        let traits_sel: Sel = sel!(voiceTraits);
        let mut result = Vec::with_capacity(count);
        for index in 0..count {
            let voice: *mut AnyObject = msg_send![&*voices, objectAtIndex: index];
            if voice.is_null() {
                continue;
            }
            let identifier = ns_string_to_rust(msg_send![voice, identifier]);
            let language = ns_string_to_rust(msg_send![voice, language]);
            let name = ns_string_to_rust(msg_send![voice, name]);
            if identifier.is_empty() || language.is_empty() {
                continue;
            }
            let quality: isize = msg_send![voice, quality];
            let has_traits: Bool = msg_send![voice, respondsToSelector: traits_sel];
            let traits: usize = if has_traits.as_bool() {
                msg_send![voice, voiceTraits]
            } else {
                0
            };
            result.push(VoiceCandidate {
                identifier,
                language,
                name,
                quality: quality as i64,
                is_novelty: (traits & AV_VOICE_TRAIT_NOVELTY) != 0,
                is_personal: (traits & AV_VOICE_TRAIT_PERSONAL) != 0,
            });
        }
        result
    })
}

fn speech_available_voices_cached(force_refresh: bool) -> Vec<VoiceCandidate> {
    let cache = VOICE_CACHE.get_or_init(|| Mutex::new(None));
    if !force_refresh {
        let guard = cache.lock().unwrap();
        if let Some((fetched_at, voices)) = guard.as_ref() {
            if fetched_at.elapsed() < VOICE_CACHE_TTL {
                return voices.clone();
            }
        }
    }
    let voices = speech_available_voices();
    let mut guard = cache.lock().unwrap();
    *guard = Some((Instant::now(), voices.clone()));
    voices
}

pub fn speech_warm_voices() {
    let cache = VOICE_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap();
        if let Some((fetched_at, _)) = guard.as_ref() {
            if fetched_at.elapsed() < VOICE_CACHE_TTL {
                return;
            }
        }
    }
    if VOICE_WARMING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let _ = speech_available_voices_cached(true);
        VOICE_WARMING.store(false, Ordering::SeqCst);
    });
}

pub fn speech_supported_languages(languages: &[String], refresh: bool) -> Vec<String> {
    if languages.is_empty() {
        return Vec::new();
    }
    let voices = speech_available_voices_cached(refresh);
    let mut supported = Vec::new();
    for code in languages {
        if !supported.contains(code) && select_best_voice(code, &voices).is_some() {
            supported.push(code.clone());
        }
    }
    supported
}

fn detect_language_hypotheses(sample: &str) -> Vec<LanguageHypothesis> {
    if sample.is_empty() {
        return Vec::new();
    }
    autoreleasepool(|_| unsafe {
        let recognizer: Option<Retained<AnyObject>> = msg_send![class!(NLLanguageRecognizer), new];
        let Some(recognizer) = recognizer else {
            return Vec::new();
        };
        let ns_sample = NSString::from_str(sample);
        let _: () = msg_send![&*recognizer, processString: &*ns_sample];
        let hypotheses: Option<Retained<AnyObject>> =
            msg_send![&*recognizer, languageHypothesesWithMaximum: 3usize];
        let Some(hypotheses) = hypotheses else {
            return Vec::new();
        };
        let keys: Option<Retained<AnyObject>> = msg_send![&*hypotheses, allKeys];
        let Some(keys) = keys else {
            return Vec::new();
        };
        let count: usize = msg_send![&*keys, count];
        let mut results = Vec::with_capacity(count);
        for index in 0..count {
            let key: *mut AnyObject = msg_send![&*keys, objectAtIndex: index];
            if key.is_null() {
                continue;
            }
            let language = ns_string_to_rust(key);
            if language.is_empty() {
                continue;
            }
            let value: *mut AnyObject = msg_send![&*hypotheses, objectForKey: key];
            if value.is_null() {
                continue;
            }
            let confidence: f64 = msg_send![value, doubleValue];
            results.push(LanguageHypothesis {
                language,
                confidence,
            });
        }
        results
    })
}

pub fn speech_resolve_language(text: &str, refresh: bool) -> Option<String> {
    if text.trim().is_empty() || text.encode_utf16().count() > MAX_SPEECH_UTF16_LEN {
        return None;
    }
    let sample = speech_language_sample(text);
    if sample.is_empty() {
        return None;
    }
    let hypotheses = detect_language_hypotheses(&sample);
    let voices = speech_available_voices_cached(refresh);
    resolve_text_speech_language(&sample, &hypotheses, &voices)
}

pub fn speech_prepare(
    text: &str,
    language: &str,
    rate_key: String,
    target: SpeechTarget,
) -> Result<PreparedSpeech, String> {
    let chunks: VecDeque<String> = split_speech_chunks(text).into();
    if chunks.is_empty() {
        return Err("invalid_argument".into());
    }
    let cached_voices = speech_available_voices_cached(false);
    let voice_identifier = if let Some(voice) = select_best_voice(language, &cached_voices) {
        voice.identifier.clone()
    } else {
        let fresh_voices = speech_available_voices_cached(true);
        select_best_voice(language, &fresh_voices)
            .ok_or_else(|| "speech_unavailable".to_string())?
            .identifier
            .clone()
    };
    Ok(PreparedSpeech {
        chunks,
        voice_identifier,
        rate_key,
        target,
    })
}

pub fn speech_bump_generation() -> u64 {
    SPEECH_SESSION.fetch_add(1, Ordering::SeqCst) + 1
}

fn should_teardown_for_stop(
    engine_session_id: u64,
    engine_active: bool,
    stop_session: u64,
) -> bool {
    engine_active && engine_session_id < stop_session
}

pub fn speech_start_on_main(
    prepared: PreparedSpeech,
    expected_generation: u64,
) -> Result<SpeechState, String> {
    if SPEECH_SESSION.load(Ordering::SeqCst) != expected_generation {
        return Err("cancelled".into());
    }
    let mut notify_idle = false;
    let state = autoreleasepool(|_| {
        with_engine(|engine| {
            // Dekker fence: publish SPEAKING_ACTIVE before checking session so a concurrent
            // speech_stop() either observes active=true or advances session before our check.
            SPEAKING_ACTIVE.store(true, Ordering::SeqCst);
            let current_session = SPEECH_SESSION.load(Ordering::SeqCst);
            if current_session != expected_generation {
                let engine_active = engine.synthesizer.is_some() || engine.state.speaking;
                if should_teardown_for_stop(engine.session_id, engine_active, current_session) {
                    engine.teardown_synthesizer();
                    engine.state = SpeechState::idle();
                    engine.session_id = 0;
                    notify_idle = true;
                }
                if !engine.state.speaking {
                    SPEAKING_ACTIVE.store(false, Ordering::SeqCst);
                }
                return Err("cancelled".into());
            }
            let was_speaking = engine.state.speaking;
            engine.teardown_synthesizer();
            engine.state = SpeechState::idle();
            engine.session_id = 0;
            let session_id = expected_generation;

            let synthesizer: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(AVSpeechSynthesizer), new] };
            let Some(synthesizer) = synthesizer else {
                SPEAKING_ACTIVE.store(false, Ordering::SeqCst);
                notify_idle = was_speaking;
                return Err("speech_unavailable".to_string());
            };
            unsafe {
                let _: () = msg_send![&*synthesizer, setDelegate: &*engine.delegate];
            }

            engine.synthesizer = Some(synthesizer);
            engine.session_id = session_id;
            engine.pending_chunks = prepared.chunks;
            engine.voice_identifier = prepared.voice_identifier;
            engine.rate_key = prepared.rate_key;

            if let Err(error) = engine.speak_next_chunk() {
                engine.teardown_synthesizer();
                SPEAKING_ACTIVE.store(false, Ordering::SeqCst);
                engine.state = SpeechState::idle();
                engine.session_id = 0;
                notify_idle = was_speaking;
                return Err(error);
            }

            if SPEECH_SESSION.load(Ordering::SeqCst) != expected_generation {
                engine.teardown_synthesizer();
                SPEAKING_ACTIVE.store(false, Ordering::SeqCst);
                engine.state = SpeechState::idle();
                engine.session_id = 0;
                notify_idle = was_speaking;
                return Err("cancelled".into());
            }

            let next_state = SpeechState::active(&prepared.target);
            engine.state = next_state.clone();
            Ok(next_state)
        })
    });
    match state {
        Ok(state) => {
            if SPEECH_SESSION.load(Ordering::SeqCst) == expected_generation {
                notify_state(state.clone());
            }
            Ok(state)
        }
        Err(error) => {
            if notify_idle {
                notify_state(SpeechState::idle());
            }
            Err(error)
        }
    }
}

pub fn speech_stop() {
    let stop_session = SPEECH_SESSION.fetch_add(1, Ordering::SeqCst) + 1;
    let was_active = SPEAKING_ACTIVE.swap(false, Ordering::SeqCst);
    if !was_active {
        return;
    }
    if super::is_main_thread() {
        autoreleasepool(|_| {
            with_engine(|engine| {
                engine.teardown_synthesizer();
                engine.state = SpeechState::idle();
                engine.session_id = 0;
            });
        });
        notify_state(SpeechState::idle());
    } else {
        super::defer_on_main(move || {
            let should_notify = autoreleasepool(|_| {
                with_engine(|engine| {
                    let engine_active = engine.synthesizer.is_some() || engine.state.speaking;
                    if should_teardown_for_stop(engine.session_id, engine_active, stop_session) {
                        engine.teardown_synthesizer();
                        engine.state = SpeechState::idle();
                        engine.session_id = 0;
                        true
                    } else {
                        false
                    }
                })
            });
            if should_notify {
                notify_state(SpeechState::idle());
            }
        });
    }
}

pub const SPEECH_SETTINGS_URLS: &[&str] = &[
    "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?AX_SPEECH_VOICES",
    "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?AX_FEATURE_SPOKENCONTENT",
    "x-apple.systempreferences:com.apple.Accessibility-Settings.extension",
];

pub fn open_speech_settings() -> Result<(), String> {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        for candidate in SPEECH_SETTINGS_URLS {
            let candidate = NSString::from_str(candidate);
            if let Some(url) = NSURL::URLWithString(&candidate) {
                let opened: bool = msg_send![workspace, openURL: &*url];
                if opened {
                    return Ok(());
                }
            }
        }
        Err("speech_settings_open_failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::{should_teardown_for_stop, SPEECH_SETTINGS_URLS};

    #[test]
    fn speech_settings_urls_target_accessibility_settings_extension() {
        assert_eq!(
            SPEECH_SETTINGS_URLS[0],
            "x-apple.systempreferences:com.apple.Accessibility-Settings.extension?AX_SPEECH_VOICES"
        );
        for url in SPEECH_SETTINGS_URLS {
            assert!(url.starts_with(
                "x-apple.systempreferences:com.apple.Accessibility-Settings.extension"
            ));
        }
    }

    #[test]
    fn stop_teardown_cleans_older_sessions_even_after_subsequent_stops_without_touching_newer() {
        // Active session 5 invalidated by stop 6 (even if stop 7 / failed bump 8 happened later).
        assert!(should_teardown_for_stop(5, true, 6));
        assert!(should_teardown_for_stop(5, true, 7));
        // Already-idle engine needs no teardown or duplicate idle notification.
        assert!(!should_teardown_for_stop(5, false, 6));
        assert!(!should_teardown_for_stop(0, false, 6));
        // Newer session already started on main thread (>= stop_session) must not be disturbed.
        assert!(!should_teardown_for_stop(6, true, 6));
        assert!(!should_teardown_for_stop(8, true, 6));
    }
}
