import appleIcon from '../assets/translation/apple-translate.svg?url';
import edgeIcon from '../assets/translation/microsoft-translate.svg?url';
import googleIcon from '../assets/translation/google-translate.svg?url';
import type { ResolvedLocale, Translate } from './i18n';
import { providerLanguages, providerLanguagesForEngines, supportsLanguage, supportsTranslation, type LanguageOption, type LanguageSide, type TranslationEngine } from './languages';

export const translationServices = {
  edge: { code: 'edge', name: 'Microsoft Translate', icon: edgeIcon, retry: 'retryWithEdge' },
  google: { code: 'google', name: 'Google Translate', icon: googleIcon, retry: 'retryWithGoogle' },
  apple: { code: 'apple', name: 'Apple Translate', icon: appleIcon, monochrome: true, retry: 'retryWithApple' },
} as const;

export function availableTranslationServices(appleAvailable: boolean) {
  return Object.values(translationServices).filter(({ code }) => code !== 'apple' || appleAvailable);
}

const FALLBACK_CHAINS: Readonly<Record<TranslationEngine, readonly TranslationEngine[]>> = {
  edge: ['edge', 'google', 'apple'],
  google: ['google', 'edge', 'apple'],
  apple: ['apple', 'edge', 'google'],
};

export function translationFallbackChain(primary: TranslationEngine, appleAvailable: boolean): TranslationEngine[] {
  return FALLBACK_CHAINS[primary].filter((code) => code !== 'apple' || appleAvailable);
}

export function supportsLanguageWithFallback(
  engine: TranslationEngine,
  side: LanguageSide,
  code: string,
  autoFallback: boolean,
  appleAvailable: boolean,
): boolean {
  if (!autoFallback) return supportsLanguage(engine, side, code);
  return translationFallbackChain(engine, appleAvailable).some((candidate) => supportsLanguage(candidate, side, code));
}

export function unsupportedLanguageReason(
  engine: TranslationEngine,
  allowFallback: boolean,
  appleAvailable: boolean,
  source: string,
  target: string,
): 'source' | 'target' | null {
  if (!supportsLanguageWithFallback(engine, 'source', source, allowFallback, appleAvailable)) return 'source';
  if (!supportsLanguageWithFallback(engine, 'target', target, allowFallback, appleAvailable)) return 'target';
  return null;
}

export function providerLanguagesWithFallback(
  engine: TranslationEngine,
  side: LanguageSide,
  autoFallback: boolean,
  appleAvailable: boolean,
  localeOrT?: ResolvedLocale | Translate,
): readonly LanguageOption[] {
  if (!autoFallback) return providerLanguages(engine, side, localeOrT);
  return providerLanguagesForEngines(translationFallbackChain(engine, appleAvailable), side, localeOrT);
}

export function translationRetryServices(appleAvailable: boolean, current: TranslationEngine, source: string, targets: string[]) {
  return availableTranslationServices(appleAvailable).filter(({ code }) => code !== current && supportsTranslation(code, source, targets));
}

export function translationRecoveryServices({
  autoFallback,
  allowFallback,
  appleAvailable,
  currentEngine,
  source,
  targets,
  partialErrors,
  slotIndices,
}: {
  autoFallback?: boolean;
  allowFallback?: boolean;
  appleAvailable: boolean;
  currentEngine: TranslationEngine | null | undefined;
  source: string | undefined;
  targets: readonly string[] | undefined;
  partialErrors?: readonly (string | null)[];
  slotIndices?: readonly number[];
}) {
  const effectiveAllowFallback = allowFallback ?? autoFallback ?? false;
  if (effectiveAllowFallback || !currentEngine || !source || !targets) return [];
  const failedTargets = partialErrors
    ? targets.filter((_, index) => Boolean(partialErrors[slotIndices?.[index] ?? index]))
    : [...targets];
  return translationRetryServices(appleAvailable, currentEngine, source, failedTargets);
}

export function appleLanguagePackMissing(error: string | null | undefined) {
  return error?.startsWith('Apple Translate language pack is not downloaded.') ?? false;
}

const conciseTranslationErrors: Readonly<Record<string, readonly [zh: string, en: string]>> = {
  'All translation services failed.': ['所有翻译服务均失败', 'All translation services failed'],
  'Text exceeds 100,000 UTF-16 characters.': ['文本超过 100,000 字符上限', 'Text exceeds 100,000 characters'],
  'Text exceeds 2,000 lines.': ['文本超过 2,000 行上限', 'Text exceeds 2,000 lines'],
  'Choose a supported translation engine.': ['不支持的翻译服务', 'Unsupported translation service'],
  'Choose a supported source language.': ['不支持的源语言', 'Unsupported source language'],
  'Choose one or two supported target languages.': ['不支持的目标语言', 'Unsupported target language'],
  'The translation request timed out. Try again.': ['翻译请求超时', 'Translation request timed out'],
  'Unable to connect to the translation service. Check your network.': ['无法连接到翻译服务，请检查网络或切换服务', 'Unable to connect to the translation service. Check your network or switch services'],
  'Too many translation requests. Try again later.': ['翻译请求过于频繁，请稍后重试或切换其他翻译服务', 'Too many translation requests. Try again shortly or switch services'],
  'The translation service is temporarily unavailable.': ['翻译服务暂时不可用，请稍后重试或切换其他翻译服务', 'Translation service temporarily unavailable. Try again or switch services'],
  'The translation response exceeds the supported size.': ['翻译结果超出大小上限', 'Translation response too large'],
  'The translation service returned an invalid response.': ['翻译服务响应无效', 'Invalid response from translation service'],
  'Apple Translate is available on macOS 15 or later.': ['Apple Translate 需要 macOS 15 或更高版本', 'Apple Translate requires macOS 15 or later'],
  'Apple Translate requires macOS 15 or later.': ['Apple Translate 需要 macOS 15 或更高版本', 'Apple Translate requires macOS 15 or later'],
  'This language pair is not supported by Apple Translate.': ['Apple Translate 不支持此语言组合', 'Language pair not supported by Apple Translate'],
  'Apple Translate does not support translating between regional variants of the same language.':
    ['Apple Translate 不支持同语言地区变体互译', 'Apple Translate does not support regional variants of the same language'],
  'Apple Translate could not detect the source language. Choose a source language manually.':
    ['无法识别源语言，请手动选择', 'Could not detect source language'],
  'Apple Translate requires an active Nami window on this macOS version.':
    ['当前 macOS 版本需要保持 Nami 窗口打开', 'Active Nami window required for Apple Translate'],
  'Apple Translate returned an incomplete result. Try again.': ['翻译失败', 'Translation failed'],
  'Apple Translate returned an unreadable response.': ['翻译失败', 'Translation failed'],
  'Apple Translate failed. Try again.': ['翻译失败', 'Translation failed'],
  'Invalid Apple Translate request payload.': ['翻译请求参数无效', 'Invalid translation request'],
  'Unable to initialize the translation service.': ['无法初始化翻译服务', 'Unable to initialize the translation service'],
  'Unable to encode Apple Translate input.': ['无法处理待翻译文本', 'Unable to process translation input'],
  'Invalid source language for Apple Translate.': ['Apple Translate 不支持所选源语言', 'Source language not supported by Apple Translate'],
  'Invalid target language for Apple Translate.': ['Apple Translate 不支持所选目标语言', 'Target language not supported by Apple Translate'],
  'Invalid Apple Translate strategy.': ['翻译请求参数无效', 'Invalid translation request'],
};

const HTTP_STATUS_ERROR = /^The translation service request failed \(HTTP (\d+)\)\. Try again\.$/;

export function localizeTranslationError(error: string | null | undefined, t: Translate): string | null {
  if (!error) return null;
  const isZh = t.locale === 'zh-CN';
  const direct = conciseTranslationErrors[error];
  if (direct) return isZh ? direct[0] : direct[1];
  const httpMatch = HTTP_STATUS_ERROR.exec(error);
  if (httpMatch) return isZh ? `翻译失败（HTTP ${httpMatch[1]}）` : `Translation failed (HTTP ${httpMatch[1]})`;
  if (appleLanguagePackMissing(error)) {
    return isZh ? '尚未下载 Apple Translate 语言包' : 'Apple Translate language pack not downloaded';
  }
  return error;
}
