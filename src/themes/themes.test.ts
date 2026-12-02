import { describe, expect, it } from 'vitest';
import { DEFAULT_THEME_ID, THEME_PRESETS, normalizeThemeId, themeDisplayName } from './index';
import {
  compileThemesCss,
  contrastRatio,
  resolveThemeMode,
  type ThemeFile,
} from './schema';

const rawThemeModules = import.meta.glob<ThemeFile>('./*.json', {
  eager: true,
  import: 'default',
});

const COLOR_WORDS_ZH = /[红橙黄绿青蓝紫粉黑白灰金银棕褐]/;
const COLOR_WORDS_EN = /\b(red|orange|yellow|green|cyan|blue|indigo|violet|purple|pink|rose|black|white|gray|grey|mono|monochrome|gold|silver|brown|amber)\b/i;

describe('theme catalog and compiler', () => {
  it('loads all theme JSON files with unique non-color names, default nebula, and WCAG contrast', () => {
    const rawThemes = Object.values(rawThemeModules);
    expect(rawThemes.length).toBeGreaterThanOrEqual(6);
    expect(THEME_PRESETS.map((theme) => theme.id)).toContain(DEFAULT_THEME_ID);
    expect(THEME_PRESETS[0]?.id).toBe(DEFAULT_THEME_ID);
    expect(new Set(THEME_PRESETS.map((theme) => theme.id)).size).toBe(THEME_PRESETS.length);

    for (const theme of rawThemes) {
      expect(theme.name['zh-CN']).not.toMatch(COLOR_WORDS_ZH);
      expect(theme.name.en).not.toMatch(COLOR_WORDS_EN);
      for (const [modeName, dark] of [['light', false], ['dark', true]] as const) {
        const resolved = resolveThemeMode(theme[modeName], dark, `${theme.id}.${modeName}`);
        expect(
          contrastRatio(resolved.foreground, resolved.background),
          `${theme.id}.${modeName} fg vs bg`,
        ).toBeGreaterThanOrEqual(7);
        expect(
          contrastRatio(resolved.foreground, resolved.backgroundSecondary),
          `${theme.id}.${modeName} fg vs bgSecondary`,
        ).toBeGreaterThanOrEqual(7);
        expect(
          contrastRatio(resolved.primaryForeground, resolved.selection),
          `${theme.id}.${modeName} primaryFg vs selection`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });

  it('normalizes unknown theme IDs back to default and formats localized names', () => {
    expect(normalizeThemeId('lunar')).toBe('lunar');
    expect(normalizeThemeId('nonexistent')).toBe(DEFAULT_THEME_ID);
    expect(normalizeThemeId(undefined)).toBe(DEFAULT_THEME_ID);
    const nebula = THEME_PRESETS.find((theme) => theme.id === DEFAULT_THEME_ID)!;
    expect(themeDisplayName(nebula, 'zh-CN')).toBe('星云');
    expect(themeDisplayName(nebula, 'en')).toBe('Nebula');
  });

  it('derives optional tokens from a minimal 5-color theme file and emits scoped CSS', () => {
    const minimal: ThemeFile = {
      schemaVersion: 1,
      id: 'tide',
      order: 9,
      name: { 'zh-CN': '潮汐', en: 'Tide' },
      swatch: ['#59D6D2', '#0E7D86'],
      light: {
        background: '#EFFDFC',
        foreground: '#062629',
        selection: '#0E7D86',
        loader: '#0A6E76',
      },
      dark: {
        background: '#061D20',
        foreground: '#ECFEFF',
        selection: '#59D6D2',
        loader: '#8BE8E5',
      },
    };
    const css = compileThemesCss([...Object.values(rawThemeModules), minimal]);
    expect(css).toContain(':root {');
    expect(css).toContain('--background: 334.3 100% 97.3%;');
    expect(css).toContain(':root[data-theme="lunar"] {');
    expect(css).toContain(':root[data-theme="tide"] {');
    expect(css).toContain(':root[data-theme="tide"][data-appearance="dark"] {');
    expect(css).toContain(':root[data-theme="tide"]:not([data-appearance="light"]) {');
  });
});
