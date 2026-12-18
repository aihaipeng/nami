export const DEFAULT_THEME_ID = 'lunar';
const DEFAULT_THEME_ORDER = 100;

export type ThemeId = string;

export interface ThemeLocalizedName {
  readonly 'zh-CN': string;
  readonly en: string;
}

export interface ThemeSettingsColorsInput {
  readonly sidebar?: string;
  readonly pageTop?: string;
  readonly pageBottom?: string;
  readonly card?: string;
}

export interface ThemeModeInput {
  readonly background: string;
  readonly backgroundSecondary?: string;
  readonly foreground: string;
  readonly selection: string;
  readonly primaryForeground?: string;
  readonly loader: string;
  readonly card?: string;
  readonly popover?: string;
  readonly secondary?: string;
  readonly accent?: string;
  readonly border?: string;
  readonly input?: string;
  readonly favorite?: string;
  readonly noteTitle?: string;
  readonly success?: string;
  readonly successText?: string;
  readonly destructive?: string;
  readonly destructiveText?: string;
  readonly destructiveForeground?: string;
  readonly shadowBase?: string;
  readonly settings?: ThemeSettingsColorsInput;
  readonly checkerboard?: readonly [string, string];
}

export interface ThemeFile {
  readonly schemaVersion: 1;
  readonly id: string;
  readonly order?: number;
  readonly name: ThemeLocalizedName;
  readonly swatch: readonly [string, string];
  readonly light: ThemeModeInput;
  readonly dark: ThemeModeInput;
}

export interface ResolvedThemeMode {
  readonly background: string;
  readonly backgroundSecondary: string;
  readonly foreground: string;
  readonly selection: string;
  readonly primaryForeground: string;
  readonly loader: string;
  readonly card: string;
  readonly popover: string;
  readonly secondary: string;
  readonly accent: string;
  readonly border: string;
  readonly input: string;
  readonly favorite: string;
  readonly noteTitle: string;
  readonly success: string;
  readonly successText: string;
  readonly destructive: string;
  readonly destructiveText: string;
  readonly destructiveForeground: string;
  readonly shadowBase: string;
  readonly settings: {
    readonly sidebar: string;
    readonly pageTop: string;
    readonly pageBottom: string;
    readonly card: string;
  };
  readonly checkerboard: readonly [string, string];
}

export interface ThemePreset {
  readonly id: string;
  readonly order: number;
  readonly name: ThemeLocalizedName;
  readonly swatchGradient: string;
}

interface ResolvedThemeFile {
  readonly preset: ThemePreset;
  readonly light: ResolvedThemeMode;
  readonly dark: ResolvedThemeMode;
}

const THEME_ID_PATTERN = /^[a-z][a-z0-9-]{0,31}$/;
const HEX_COLOR_PATTERN = /^#[0-9A-Fa-f]{6}$/;

function normalizeOrder(order?: number): number {
  return typeof order === 'number' && Number.isFinite(order) ? order : DEFAULT_THEME_ORDER;
}

export function assertHexColor(value: string, label: string): string {
  if (!HEX_COLOR_PATTERN.test(value)) {
    throw new Error(`Invalid hex color for ${label}: ${value}`);
  }
  return value.toUpperCase();
}

export function parseHexRgb(hex: string): [number, number, number] {
  const normalized = assertHexColor(hex, 'hex');
  return [
    Number.parseInt(normalized.slice(1, 3), 16),
    Number.parseInt(normalized.slice(3, 5), 16),
    Number.parseInt(normalized.slice(5, 7), 16),
  ];
}

function channelToHex(value: number): string {
  return Math.max(0, Math.min(255, Math.round(value)))
    .toString(16)
    .padStart(2, '0')
    .toUpperCase();
}

export function mixHex(a: string, b: string, weightB: number): string {
  const [ar, ag, ab] = parseHexRgb(a);
  const [br, bg, bb] = parseHexRgb(b);
  const t = Math.max(0, Math.min(1, weightB));
  const s = 1 - t;
  return `#${channelToHex(ar * s + br * t)}${channelToHex(ag * s + bg * t)}${channelToHex(ab * s + bb * t)}`;
}

export function blendHex(foregroundHex: string, backgroundHex: string, alpha: number): string {
  return mixHex(backgroundHex, foregroundHex, alpha);
}

function ensureContrastText(
  baseHex: string,
  targetHex: string,
  surfaces: readonly string[],
  minRatio = 4.6,
): string {
  const minContrast = (candidate: string) => Math.min(...surfaces.map((surface) => contrastRatio(candidate, surface)));
  if (minContrast(baseHex) >= minRatio) {
    return baseHex;
  }
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (minContrast(mixHex(baseHex, targetHex, mid)) >= minRatio) {
      hi = mid;
    } else {
      lo = mid;
    }
  }
  return mixHex(baseHex, targetHex, hi);
}

export function relativeLuminance(hex: string): number {
  const [r, g, b] = parseHexRgb(hex).map((channel) => {
    const normalized = channel / 255;
    return normalized <= 0.03928
      ? normalized / 12.92
      : ((normalized + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrastRatio(hexA: string, hexB: string): number {
  const lumA = relativeLuminance(hexA);
  const lumB = relativeLuminance(hexB);
  const lighter = Math.max(lumA, lumB);
  const darker = Math.min(lumA, lumB);
  return (lighter + 0.05) / (darker + 0.05);
}

function formatNumber(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
}

export function hexToHslCss(hex: string): string {
  const [r255, g255, b255] = parseHexRgb(hex);
  const r = r255 / 255;
  const g = g255 / 255;
  const b = b255 / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  let h = 0;
  let s = 0;
  if (max !== min) {
    const d = max - min;
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    switch (max) {
      case r:
        h = (g - b) / d + (g < b ? 6 : 0);
        break;
      case g:
        h = (b - r) / d + 2;
        break;
      default:
        h = (r - g) / d + 4;
        break;
    }
    h *= 60;
  }
  return `${formatNumber(h)} ${formatNumber(s * 100)}% ${formatNumber(l * 100)}%`;
}

export function hexToRgbTriplet(hex: string): string {
  const [r, g, b] = parseHexRgb(hex);
  return `${r} ${g} ${b}`;
}

export function resolveThemeMode(input: ThemeModeInput, dark: boolean, label: string): ResolvedThemeMode {
  const optHex = (value: string | undefined, key: string, fallback: () => string): string => (
    value ? assertHexColor(value, `${label}.${key}`) : fallback()
  );

  const background = assertHexColor(input.background, `${label}.background`);
  const backgroundSecondary = optHex(input.backgroundSecondary, 'backgroundSecondary', () => background);
  const foreground = assertHexColor(input.foreground, `${label}.foreground`);
  const selection = assertHexColor(input.selection, `${label}.selection`);
  const loader = assertHexColor(input.loader, `${label}.loader`);
  const primaryForeground = optHex(input.primaryForeground, 'primaryForeground', () => (
    contrastRatio(selection, '#FFFFFF') >= contrastRatio(selection, background) ? '#FFFFFF' : background
  ));
  const card = optHex(input.card, 'card', () => (
    dark ? mixHex(backgroundSecondary, foreground, 0.08) : mixHex(background, backgroundSecondary, 0.25)
  ));
  const popover = optHex(input.popover, 'popover', () => (
    dark ? mixHex(background, backgroundSecondary, 0.65) : mixHex(background, '#FFFFFF', 0.45)
  ));
  const secondary = optHex(input.secondary, 'secondary', () => (
    dark ? mixHex(background, backgroundSecondary, 0.72) : mixHex(background, backgroundSecondary, 0.45)
  ));
  const accent = optHex(input.accent, 'accent', () => (
    dark ? mixHex(backgroundSecondary, foreground, 0.14) : mixHex(background, backgroundSecondary, 0.72)
  ));
  const border = optHex(input.border, 'border', () => (
    mixHex(backgroundSecondary, foreground, dark ? 0.18 : 0.14)
  ));
  const inputColor = optHex(input.input, 'input', () => (
    mixHex(backgroundSecondary, foreground, dark ? 0.26 : 0.22)
  ));
  const favorite = optHex(input.favorite, 'favorite', () => (dark ? '#FFC100' : '#C8551B'));
  const success = optHex(input.success, 'success', () => (dark ? '#63BA89' : '#008B4B'));
  const destructive = optHex(input.destructive, 'destructive', () => (dark ? '#F84141' : '#DC2626'));
  const destructiveForeground = optHex(input.destructiveForeground, 'destructiveForeground', () => (
    dark ? background : '#FFFFFF'
  ));
  const shadowBase = optHex(input.shadowBase, 'shadowBase', () => (
    dark ? mixHex(background, '#000000', 0.5) : foreground
  ));
  const settings = {
    sidebar: optHex(input.settings?.sidebar, 'settings.sidebar', () => (
      dark ? mixHex(backgroundSecondary, card, 0.4) : mixHex(background, backgroundSecondary, 0.42)
    )),
    pageTop: optHex(input.settings?.pageTop, 'settings.pageTop', () => (
      dark ? mixHex(background, card, 0.48) : background
    )),
    pageBottom: optHex(input.settings?.pageBottom, 'settings.pageBottom', () => (
      dark ? mixHex(backgroundSecondary, card, 0.4) : mixHex(background, backgroundSecondary, 0.65)
    )),
    card: optHex(input.settings?.card, 'settings.card', () => (
      dark ? card : mixHex(background, '#FFFFFF', 0.65)
    )),
  };
  const checkerboard: readonly [string, string] = input.checkerboard
    ? [
        assertHexColor(input.checkerboard[0], `${label}.checkerboard[0]`),
        assertHexColor(input.checkerboard[1], `${label}.checkerboard[1]`),
      ]
    : dark
      ? [settings.pageTop, mixHex(card, foreground, 0.08)]
      : [settings.card, mixHex(settings.sidebar, foreground, 0.06)];

  const contrastSurfaces = [background, backgroundSecondary, card, popover, settings.card];
  const noteTitle = optHex(input.noteTitle, 'noteTitle', () => (
    ensureContrastText(
      selection,
      dark ? '#FFFFFF' : '#000000',
      contrastSurfaces,
    )
  ));
  const destructiveText = optHex(input.destructiveText, 'destructiveText', () => {
    const tintedSurfaces = contrastSurfaces.map((surface) => mixHex(surface, destructive, 0.14));
    return ensureContrastText(
      destructive,
      dark ? '#FFFFFF' : '#140000',
      [...contrastSurfaces, ...tintedSurfaces],
    );
  });
  const successText = optHex(input.successText, 'successText', () => {
    const tintedSurfaces = contrastSurfaces.map((surface) => mixHex(surface, success, 0.14));
    return ensureContrastText(
      success,
      dark ? '#FFFFFF' : '#00140A',
      [...contrastSurfaces, ...tintedSurfaces],
    );
  });

  return {
    background,
    backgroundSecondary,
    foreground,
    selection,
    primaryForeground,
    loader,
    card,
    popover,
    secondary,
    accent,
    border,
    input: inputColor,
    favorite,
    noteTitle,
    success,
    successText,
    destructive,
    destructiveText,
    destructiveForeground,
    shadowBase,
    settings,
    checkerboard,
  };
}

function resolveThemeFile(theme: ThemeFile): ResolvedThemeFile {
  if (theme.schemaVersion !== 1) {
    throw new Error(`Unsupported theme schemaVersion for ${theme.id}: ${String(theme.schemaVersion)}`);
  }
  if (!THEME_ID_PATTERN.test(theme.id)) {
    throw new Error(`Invalid theme id: ${theme.id}`);
  }
  if (!theme.name?.['zh-CN']?.trim() || !theme.name?.en?.trim()) {
    throw new Error(`Theme ${theme.id} must define non-empty zh-CN and en names`);
  }
  if (!Array.isArray(theme.swatch) || theme.swatch.length !== 2) {
    throw new Error(`Theme ${theme.id} swatch must contain two hex colors`);
  }
  const swatchStart = assertHexColor(theme.swatch[0], `${theme.id}.swatch[0]`);
  const swatchEnd = assertHexColor(theme.swatch[1], `${theme.id}.swatch[1]`);
  const light = resolveThemeMode(theme.light, false, `${theme.id}.light`);
  const dark = resolveThemeMode(theme.dark, true, `${theme.id}.dark`);
  return {
    preset: {
      id: theme.id,
      order: normalizeOrder(theme.order),
      name: { 'zh-CN': theme.name['zh-CN'].trim(), en: theme.name.en.trim() },
      swatchGradient: `linear-gradient(135deg, ${swatchStart} 0%, ${swatchEnd} 100%)`,
    },
    light,
    dark,
  };
}

export function validateThemeFile(theme: ThemeFile): ThemePreset {
  return resolveThemeFile(theme).preset;
}

export function sortThemes<T extends { readonly id: string; readonly order?: number }>(
  themes: readonly T[],
): T[] {
  return [...themes].sort((a, b) => normalizeOrder(a.order) - normalizeOrder(b.order) || a.id.localeCompare(b.id));
}

function renderModeDeclarations(mode: ResolvedThemeMode): string {
  return [
    `--background: ${hexToHslCss(mode.background)};`,
    `--background-secondary: ${hexToHslCss(mode.backgroundSecondary)};`,
    `--foreground: ${hexToHslCss(mode.foreground)};`,
    `--card: ${hexToHslCss(mode.card)};`,
    `--popover: ${hexToHslCss(mode.popover)};`,
    `--selection: ${hexToHslCss(mode.selection)};`,
    `--primary-foreground: ${hexToHslCss(mode.primaryForeground)};`,
    `--loader: ${hexToHslCss(mode.loader)};`,
    `--secondary: ${hexToHslCss(mode.secondary)};`,
    `--accent: ${hexToHslCss(mode.accent)};`,
    `--destructive: ${hexToHslCss(mode.destructive)};`,
    `--destructive-text: ${hexToHslCss(mode.destructiveText)};`,
    `--destructive-foreground: ${hexToHslCss(mode.destructiveForeground)};`,
    `--border: ${hexToHslCss(mode.border)};`,
    `--input: ${hexToHslCss(mode.input)};`,
    `--shadow-base: ${hexToRgbTriplet(mode.shadowBase)};`,
    `--record-favorite-color: ${mode.favorite};`,
    `--clipboard-note-title-color: ${mode.noteTitle};`,
    `--record-success-color: ${mode.success};`,
    `--success-text: ${mode.successText};`,
    `--settings-sidebar: ${hexToRgbTriplet(mode.settings.sidebar)};`,
    `--settings-page-top: ${hexToRgbTriplet(mode.settings.pageTop)};`,
    `--settings-page-bottom: ${hexToRgbTriplet(mode.settings.pageBottom)};`,
    `--settings-card: ${hexToRgbTriplet(mode.settings.card)};`,
  ].join('\n    ');
}

export function compileThemesCss(rawThemes: readonly ThemeFile[]): string {
  const resolved = sortThemes(rawThemes).map(resolveThemeFile);
  const seen = new Set<string>();
  for (const { preset } of resolved) {
    if (seen.has(preset.id)) {
      throw new Error(`Duplicate theme id: ${preset.id}`);
    }
    seen.add(preset.id);
  }
  const defaultTheme = resolved.find(({ preset }) => preset.id === DEFAULT_THEME_ID);
  if (!defaultTheme) {
    throw new Error(`Missing default theme: ${DEFAULT_THEME_ID}`);
  }

  const ordered = [defaultTheme, ...resolved.filter(({ preset }) => preset.id !== DEFAULT_THEME_ID)];
  const blocks: string[] = [];

  for (const { preset, light, dark } of ordered) {
    const lightDecls = renderModeDeclarations(light);
    const darkDecls = renderModeDeclarations(dark);

    if (preset.id === DEFAULT_THEME_ID) {
      blocks.push(
        `  :root {\n    ${lightDecls}\n  }`,
        `  :root[data-appearance="dark"] {\n    ${darkDecls}\n  }`,
        `  @media (prefers-color-scheme: dark) {\n    :root:not([data-appearance="light"]) {\n    ${darkDecls}\n    }\n  }`,
      );
    } else {
      const sel = `:root[data-theme="${preset.id}"]`;
      blocks.push(
        `  ${sel} {\n    ${lightDecls}\n  }`,
        `  ${sel}[data-appearance="dark"] {\n    ${darkDecls}\n  }`,
        `  @media (prefers-color-scheme: dark) {\n    ${sel}:not([data-appearance="light"]) {\n    ${darkDecls}\n    }\n  }`,
      );
    }
  }

  return `/* @generated at build time from src/themes/*.json */\n@layer base {\n${blocks.join('\n')}\n}\n`;
}
