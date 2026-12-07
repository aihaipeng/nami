// @ts-expect-error Vitest runs in Node; the app's TypeScript configuration includes browser types only.
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { DEFAULT_THEME_ID, THEME_PRESETS, normalizeThemeId, themeDisplayName } from './index';
import {
  blendHex,
  compileThemesCss,
  contrastRatio,
  mixHex,
  resolveThemeMode,
  type ThemeFile,
} from './schema';

const stylesCss = readFileSync(new URL('../styles.css', import.meta.url), 'utf8');
const clipboardCss = readFileSync(new URL('../clipboard/clipboard.css', import.meta.url), 'utf8');
const settingsCss = readFileSync(new URL('../settings/settings.css', import.meta.url), 'utf8');

const rawThemeModules = import.meta.glob<ThemeFile>('./*.json', {
  eager: true,
  import: 'default',
});

const COLOR_WORDS_ZH = /[红橙黄绿青蓝紫粉黑白灰金银棕褐]/;
const COLOR_WORDS_EN = /\b(red|orange|yellow|green|cyan|blue|indigo|violet|purple|pink|rose|black|white|gray|grey|mono|monochrome|gold|silver|brown|amber)\b/i;

function parseCssAlpha(css: string, varName: string): { light: number; dark: number } {
  const escaped = varName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const matches = [...css.matchAll(new RegExp(`${escaped}:\\s*(?:hsl\\()?var\\(--foreground\\)\\s*/\\s*(\\d*\\.\\d+|\\d+)\\)?`, 'g'))];
  expect(matches.length, `expected light & dark declarations for ${varName}`).toBeGreaterThanOrEqual(2);
  return {
    light: Number.parseFloat(matches[0][1]),
    dark: Number.parseFloat(matches[1][1]),
  };
}

describe('theme catalog and compiler', () => {
  it('loads all theme JSON files with unique non-color names, default lunar, and full WCAG contrast', () => {
    const rawThemes = Object.values(rawThemeModules);
    expect(rawThemes.length).toBeGreaterThanOrEqual(6);
    expect(DEFAULT_THEME_ID).toBe('lunar');
    expect(THEME_PRESETS.map((theme) => theme.id)).toEqual(['lunar', 'nebula', 'fjord', 'moss', 'sakura', 'dune']);
    expect(new Set(THEME_PRESETS.map((theme) => theme.id)).size).toBe(THEME_PRESETS.length);

    const mutedAlphas = parseCssAlpha(stylesCss, '--muted-foreground');
    const placeholderAlphas = parseCssAlpha(stylesCss, '--placeholder-foreground');
    const settingsHintAlphas = parseCssAlpha(settingsCss, '--settings-muted-icon');

    expect(stylesCss).toMatch(/\.translation-empty-label\s*\{[^}]*color:\s*hsl\(var\(--muted-foreground\)\)/);
    expect(stylesCss).toContain('.sr-only {');
    expect(settingsCss).toMatch(/\.clipboard-icon-button\)\s*\{[^}]*color:\s*var\(--settings-muted-icon\)/);
    expect(clipboardCss).toContain('.clipboard-detail-mode button:is([aria-pressed=true], [aria-selected=true])');
    expect(clipboardCss).toContain('var(--success-text)');
    expect(clipboardCss).toContain('var(--destructive-text)');
    expect(stylesCss).toContain('var(--destructive-text)');
    expect(settingsCss).toContain('var(--destructive-text)');

    for (const theme of rawThemes) {
      expect(theme.name['zh-CN']).not.toMatch(COLOR_WORDS_ZH);
      expect(theme.name.en).not.toMatch(COLOR_WORDS_EN);
      for (const [modeName, dark] of [['light', false], ['dark', true]] as const) {
        const resolved = resolveThemeMode(theme[modeName], dark, `${theme.id}.${modeName}`);
        const surfaces = [
          ['background', resolved.background],
          ['backgroundSecondary', resolved.backgroundSecondary],
          ['card', resolved.card],
          ['popover', resolved.popover],
          ['settings.card', resolved.settings.card],
        ] as const;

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
        expect(
          contrastRatio(resolved.destructiveForeground, resolved.destructive),
          `${theme.id}.${modeName} destructiveFg vs destructive`,
        ).toBeGreaterThanOrEqual(4.5);

        const mutedAlpha = dark ? mutedAlphas.dark : mutedAlphas.light;
        const placeholderAlpha = dark ? placeholderAlphas.dark : placeholderAlphas.light;
        const hintAlpha = dark ? settingsHintAlphas.dark : settingsHintAlphas.light;

        for (const [surfaceName, surfaceHex] of surfaces) {
          expect(
            contrastRatio(blendHex(resolved.foreground, surfaceHex, mutedAlpha), surfaceHex),
            `${theme.id}.${modeName} mutedForeground(${mutedAlpha}) vs ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(blendHex(resolved.foreground, surfaceHex, placeholderAlpha), surfaceHex),
            `${theme.id}.${modeName} placeholder(${placeholderAlpha}) vs ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(resolved.destructiveText, surfaceHex),
            `${theme.id}.${modeName} destructiveText vs ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(resolved.destructiveText, mixHex(surfaceHex, resolved.destructive, 0.14)),
            `${theme.id}.${modeName} destructiveText vs tinted ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(resolved.successText, surfaceHex),
            `${theme.id}.${modeName} successText vs ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
          expect(
            contrastRatio(resolved.successText, mixHex(surfaceHex, resolved.success, 0.14)),
            `${theme.id}.${modeName} successText vs tinted ${surfaceName}`,
          ).toBeGreaterThanOrEqual(4.5);
        }

        expect(
          contrastRatio(blendHex(resolved.foreground, resolved.settings.card, hintAlpha), resolved.settings.card),
          `${theme.id}.${modeName} settingsHintIcon(${hintAlpha}) vs settings.card`,
        ).toBeGreaterThanOrEqual(3);
      }
    }
  });

  it('normalizes unknown theme IDs back to default and formats localized names', () => {
    expect(normalizeThemeId('lunar')).toBe('lunar');
    expect(normalizeThemeId('nonexistent')).toBe(DEFAULT_THEME_ID);
    expect(normalizeThemeId(undefined)).toBe(DEFAULT_THEME_ID);
    const lunar = THEME_PRESETS.find((theme) => theme.id === DEFAULT_THEME_ID)!;
    expect(themeDisplayName(lunar, 'zh-CN')).toBe('月影');
    expect(themeDisplayName(lunar, 'en')).toBe('Lunar');
  });

  it('derives optional and WCAG-safe semantic text tokens from a minimal 5-color theme file', () => {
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
    const minimalLight = resolveThemeMode(minimal.light, false, 'tide.light');
    expect(contrastRatio(minimalLight.destructiveText, minimalLight.background)).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(minimalLight.successText, minimalLight.background)).toBeGreaterThanOrEqual(4.5);

    const css = compileThemesCss([...Object.values(rawThemeModules), minimal]);
    expect(css).toContain(':root {');
    expect(css).toContain('--background: 40 23.1% 97.5%;');
    expect(css).toContain('--destructive-text:');
    expect(css).toContain('--success-text:');
    expect(css).toContain(':root[data-theme="nebula"] {');
    expect(css).not.toContain(':root[data-theme="lunar"] {');
    expect(css).toContain(':root[data-theme="tide"] {');
    expect(css).toContain(':root[data-theme="tide"][data-appearance="dark"] {');
    expect(css).toContain(':root[data-theme="tide"]:not([data-appearance="light"]) {');
  });
});
