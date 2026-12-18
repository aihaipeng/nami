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

    expect(stylesCss).toMatch(/\.translation-empty-label\s*\{[^}]*color:\s*hsl\(var\(--muted-foreground\)\)/);
    expect(stylesCss).toContain('.sr-only {');
    expect(clipboardCss).toContain('.clipboard-detail-mode button:is([aria-pressed=true], [aria-selected=true])');
    expect(clipboardCss).toContain('var(--success-text)');
    expect(clipboardCss).toContain('var(--destructive-text)');
    expect(stylesCss).toContain('var(--destructive-text)');

    // Settings window isolates itself from Nami theme palettes and uses fixed spec light/dark tokens.
    expect(settingsCss).toContain('html:root[data-window="settings"]');
    expect(settingsCss).not.toContain('var(--settings-card)');
    expect(settingsCss).not.toContain('var(--settings-sidebar)');
    expect(settingsCss).not.toContain('var(--settings-page-top)');
    expect(settingsCss).toContain('--s-accent: #2988f5;');
    expect(settingsCss).toContain('--s-accent: #007aff;');
    expect(settingsCss).toContain('.settings-help-trigger');
    // Settings window suppresses focus outlines globally (except OS forced-colors high-contrast mode).
    expect(settingsCss).toContain('html:root[data-window="settings"] *:focus,');
    expect(settingsCss).toContain('html:root[data-window="settings"] *:focus-visible {');
    expect(settingsCss).not.toContain('--s-focus-ring');
    const settingsCssWithoutForcedColors = settingsCss.replace(/@media\s*\(forced-colors:\s*active\)\s*\{[\s\S]*?\n\}/g, '');
    const nonNoneOutlines = [...settingsCssWithoutForcedColors.matchAll(/outline\s*:\s*([^;]+);/g)]
      .map((match) => match[1].trim())
      .filter((value) => value !== 'none' && value !== '0');
    expect(nonNoneOutlines).toEqual([]);

    // Spec dark (#171717 card) and light (#FFFFFF card) semantic contrast checks.
    expect(contrastRatio('#FFFFFF', '#171717')).toBeGreaterThanOrEqual(7);
    expect(contrastRatio(blendHex('#FFFFFF', '#171717', 0.6), '#171717')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#FF6363', '#171717')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#59D499', '#171717')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#4FA3F8', '#171717')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#000000', '#FFFFFF')).toBeGreaterThanOrEqual(7);
    expect(contrastRatio(blendHex('#000000', '#FFFFFF', 0.6), '#FFFFFF')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#B12424', '#FFFFFF')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#006B4F', '#FFFFFF')).toBeGreaterThanOrEqual(4.5);

    // Local clipboard semantic badges & feedback icon contrast guards.
    expect(contrastRatio('#FFFFFF', '#1B873F')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#0B2914', '#30D158')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#FFFFFF', '#D92D20')).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio('#FFFFFF', '#D9382E')).toBeGreaterThanOrEqual(4.5);
    expect(clipboardCss).not.toContain(':root[data-theme=dark]');

    for (const theme of rawThemes) {
      expect(theme.name['zh-CN']).not.toMatch(COLOR_WORDS_ZH);
      expect(theme.name.en).not.toMatch(COLOR_WORDS_EN);
      expect(theme.light.noteTitle).toBeTruthy();
      expect(theme.dark.noteTitle).toBeTruthy();
      expect(theme.light.noteTitle).not.toBe(theme.dark.noteTitle);
      for (const [modeName, dark] of [['light', false], ['dark', true]] as const) {
        const resolved = resolveThemeMode(theme[modeName], dark, `${theme.id}.${modeName}`);
        const linkColor = dark ? '#6EB5FF' : '#07418F';
        const curlPutText = dark ? '#F5B749' : '#7A3E00';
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
        expect(
          contrastRatio(resolved.noteTitle, resolved.background),
          `${theme.id}.${modeName} noteTitle vs bg`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(resolved.noteTitle, resolved.backgroundSecondary),
          `${theme.id}.${modeName} noteTitle vs bgSecondary`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(resolved.noteTitle, resolved.card),
          `${theme.id}.${modeName} noteTitle vs card`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(resolved.noteTitle, mixHex(resolved.backgroundSecondary, resolved.selection, dark ? 0.14 : 0.1)),
          `${theme.id}.${modeName} noteTitle vs selected row`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(linkColor, resolved.backgroundSecondary),
          `${theme.id}.${modeName} linkColor vs bgSecondary`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(linkColor, mixHex(resolved.backgroundSecondary, linkColor, 0.14)),
          `${theme.id}.${modeName} linkColor vs tinted bgSecondary`,
        ).toBeGreaterThanOrEqual(4.5);
        expect(
          contrastRatio(curlPutText, resolved.backgroundSecondary),
          `${theme.id}.${modeName} curlPut vs bgSecondary`,
        ).toBeGreaterThanOrEqual(4.5);

        const mutedAlpha = dark ? mutedAlphas.dark : mutedAlphas.light;
        const placeholderAlpha = dark ? placeholderAlphas.dark : placeholderAlphas.light;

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
    expect(contrastRatio(minimalLight.noteTitle, minimalLight.background)).toBeGreaterThanOrEqual(4.5);

    const css = compileThemesCss([...Object.values(rawThemeModules), minimal]);
    expect(css).toContain(':root {');
    expect(css).toContain('--background: 40 23.1% 97.5%;');
    expect(css).toContain('--clipboard-note-title-color: #195B66;');
    expect(css).toContain('--clipboard-note-title-color: #78BFC9;');
    expect(css).toContain('--clipboard-note-title-color: #C7A2F5;');
    expect(css).toContain(`--clipboard-note-title-color: ${minimalLight.noteTitle};`);
    expect(css).toContain('--destructive-text:');
    expect(css).toContain('--success-text:');
    expect(css).toContain(':root[data-theme="nebula"] {');
    expect(css).not.toContain(':root[data-theme="lunar"] {');
    expect(css).toContain(':root[data-theme="tide"] {');
    expect(css).toContain(':root[data-theme="tide"][data-appearance="dark"] {');
    expect(css).toContain(':root[data-theme="tide"]:not([data-appearance="light"]) {');
  });
});
