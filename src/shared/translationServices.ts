import appleIcon from '../assets/translation/apple-translate.svg?url';
import edgeIcon from '../assets/translation/microsoft-edge-translate.svg?url';
import googleIcon from '../assets/translation/google-translate.svg?url';
import type { Translate } from './i18n';
import { supportsTranslation, type TranslationEngine } from './languages';

export const translationServices = {
  edge: { code: 'edge', name: 'Microsoft Edge Translate', icon: edgeIcon, retry: 'retryWithEdge' },
  google: { code: 'google', name: 'Google Translate', icon: googleIcon, retry: 'retryWithGoogle' },
  apple: { code: 'apple', name: 'Apple Translate', icon: appleIcon, monochrome: true, retry: 'retryWithApple' },
} as const;

export function availableTranslationServices(appleAvailable: boolean) {
  return Object.values(translationServices).filter(({ code }) => code !== 'apple' || appleAvailable);
}

export function translationRetryServices(appleAvailable: boolean, current: TranslationEngine, source: string, targets: string[]) {
  return availableTranslationServices(appleAvailable).filter(({ code }) => code !== current && supportsTranslation(code, source, targets));
}

export function appleLanguagePackMissing(error: string | null | undefined) {
  return error?.startsWith('Apple Translate language pack is not downloaded.') ?? false;
}

const zhTranslationErrors: Readonly<Record<string, string>> = {
  'Text exceeds 100,000 UTF-16 characters.': '文本超过 100,000 个 UTF-16 字符上限。',
  'Text exceeds 2,000 lines.': '文本超过 2,000 行上限。',
  'Choose a supported translation engine.': '请选择受支持的翻译服务。',
  'Choose a supported source language.': '请选择受支持的源语言。',
  'Choose one or two supported target languages.': '请选择 1 到 2 种受支持的目标语言。',
  'The translation request timed out. Try again.': '翻译请求超时，请重试。',
  'Unable to connect to the translation service. Check your network.': '无法连接到翻译服务，请检查网络设置。',
  'Too many translation requests. Try again later.': '翻译请求过于频繁，请稍后重试。',
  'The translation service is temporarily unavailable.': '翻译服务暂时不可用，请稍后重试。',
  'The translation response exceeds the supported size.': '翻译结果超出支持的大小上限。',
  'The translation service returned an invalid response.': '翻译服务返回了无效响应，请重试。',
  'Apple Translate is available on macOS 15 or later.': 'Apple Translate 需要 macOS 15 或更高版本。',
  'Apple Translate requires macOS 15 or later.': 'Apple Translate 需要 macOS 15 或更高版本。',
  'Apple Translate language pack is not downloaded.': '尚未下载 Apple Translate 语言包。',
  'Apple Translate language pack is not downloaded. Download it in System Settings → General → Language & Region → Translation Languages.':
    '尚未下载 Apple Translate 语言包。请前往「系统设置 → 通用 → 语言与地区 → 翻译语言」下载。',
  'This language pair is not supported by Apple Translate.': 'Apple Translate 不支持此语言组合。',
  'Apple Translate does not support translating between regional variants of the same language.':
    'Apple Translate 不支持同一语言的不同地区变体互译。',
  'Apple Translate could not detect the source language. Choose a source language manually.':
    'Apple Translate 无法识别源语言，请手动选择源语言。',
  'Apple Translate requires an active Nami window on this macOS version.':
    '当前 macOS 版本需要保持 Nami 窗口打开才能使用 Apple Translate。',
  'Apple Translate returned an incomplete result. Try again.': 'Apple Translate 返回的结果不完整，请重试。',
  'Apple Translate returned an unreadable response.': 'Apple Translate 返回了无法解析的响应，请重试。',
  'Apple Translate failed. Try again.': 'Apple Translate 翻译失败，请重试。',
  'Invalid Apple Translate request payload.': 'Apple Translate 请求参数无效。',
};

const HTTP_STATUS_ERROR = /^The translation service request failed \(HTTP (\d+)\)\. Try again\.$/;

export function localizeTranslationError(error: string | null | undefined, t: Translate): string | null {
  if (!error) return null;
  if (t.locale !== 'zh-CN') return error;
  const direct = zhTranslationErrors[error];
  if (direct) return direct;
  const httpMatch = HTTP_STATUS_ERROR.exec(error);
  if (httpMatch) return `翻译服务请求失败（HTTP ${httpMatch[1]}），请重试。`;
  if (appleLanguagePackMissing(error)) {
    return '尚未下载 Apple Translate 语言包。请前往「系统设置 → 通用 → 语言与地区 → 翻译语言」下载。';
  }
  return error;
}
