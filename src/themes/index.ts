import { DEFAULT_THEME_ID, THEME_PRESETS } from 'virtual:nami-themes';
import type { Locale } from '../shared/contracts';
import { resolveLanguage } from '../shared/i18n';
import type { ThemeId, ThemePreset } from './schema';

const themeIdSet = new Set<string>(THEME_PRESETS.map((theme) => theme.id));

export { DEFAULT_THEME_ID, THEME_PRESETS, type ThemeId, type ThemePreset };

export function normalizeThemeId(candidate: string | null | undefined): ThemeId {
  return candidate && themeIdSet.has(candidate) ? candidate : DEFAULT_THEME_ID;
}

export function themeDisplayName(preset: ThemePreset, locale: Locale): string {
  return resolveLanguage(locale) === 'zh-CN' ? preset.name['zh-CN'] : preset.name.en;
}
