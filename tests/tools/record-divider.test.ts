/** The pinned-record rule is the only record seam. */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const HORIZONTAL =
  'linear-gradient(to right, transparent, var(--divider-edge-color) 6%, '
  + 'var(--divider-soft-color) 16%, var(--divider-mid-color) 30%, '
  + 'var(--divider-color) 50%, var(--divider-mid-color) 70%, '
  + 'var(--divider-soft-color) 84%, var(--divider-edge-color) 94%, transparent)';
const VERTICAL = HORIZONTAL.replace('to right', 'to bottom');
const SUBTLE_HORIZONTAL =
  'linear-gradient(to right, transparent, var(--divider-subtle-edge-color) 6%, '
  + 'var(--divider-subtle-soft-color) 16%, var(--divider-subtle-mid-color) 30%, '
  + 'var(--divider-subtle-color) 50%, var(--divider-subtle-mid-color) 70%, '
  + 'var(--divider-subtle-soft-color) 84%, var(--divider-subtle-edge-color) 94%, transparent)';

function read(rel: string): string {
  return fs.readFileSync(path.join(ROOT, rel), 'utf8').replaceAll('\r\n', '\n');
}

function readDirRs(relDir: string): string {
  const dir = path.join(ROOT, relDir);
  return fs.readdirSync(dir)
    .filter((f) => f.endsWith('.rs'))
    .sort()
    .map((f) => fs.readFileSync(path.join(dir, f), 'utf8').replaceAll('\r\n', '\n'))
    .join('\n');
}

describe('record divider and visual tokens', () => {
  it('detail metadata and pane seams match the pinned divider', () => {
    const styles = read('src/styles.css');
    const clipboard = read('src/clipboard/clipboard.css');
    const native = readDirRs('src-tauri/src/windows');
    expect(styles).toContain('--hairline: 1px;');
    expect(styles).toContain('--hairline: .5px;');
    expect(styles).toContain('--divider-thickness: 1px;');
    expect(styles).toContain('--divider-color: hsl(var(--foreground) / .22);');
    expect(styles).toContain('--divider-color: hsl(var(--foreground) / .26);');
    expect(styles).toContain(`--divider-gradient-x: ${HORIZONTAL};`);
    expect(styles).toContain(`--divider-gradient-y: ${VERTICAL};`);
    expect(styles).toContain(`--divider-subtle-gradient-x: ${SUBTLE_HORIZONTAL};`);
    expect(styles).toContain('var(--divider-gradient-x)');
    expect(styles).toContain('var(--divider-gradient-y)');
    expect(styles).toContain('var(--divider-subtle-gradient-x)');
    expect(styles).toContain('top: 3%; width: 8px; height: 94%');
    expect(styles).toContain('top: 3%; height: 94%; width: var(--divider-thickness)');
    expect(styles).not.toContain('hsl(var(--foreground) / .28) 25%');
    expect(clipboard).not.toContain('hsl(var(--foreground) / .28) 25%');
    expect(clipboard).toContain('var(--divider-gradient-x)');
    expect(clipboard).toContain('var(--divider-subtle-gradient-x)');
    expect(clipboard).toContain('height: var(--divider-thickness)');
    expect(clipboard).toContain('left: 3%; width: 94%');
    expect(native).toContain('DIVIDER_GRADIENT_WEIGHTS');
    expect(native).toContain('DIVIDER_GRADIENT_LOCATIONS');
    expect(native).toContain('divider_stroke_width');
    expect(native).toContain('bounds.size.height * 0.03');
    expect(native).toContain('bounds.size.height * 0.94');
  });

  it('record labels share the theme secondary color', () => {
    const clipboard = read('src/clipboard/clipboard.css');
    const heading = read('src/shared/RecordHeading.tsx');
    const styles = read('src/styles.css');
    expect(clipboard).not.toContain('.clipboard-panel .history-row .history-languages');
    expect(heading).not.toContain('brightLabel');
    expect(styles).toContain('.history-row-heading');
    expect(styles).toContain('color: var(--history-secondary)');
    expect(heading).not.toContain("WebkitTextFillColor: '#fff'");
  });

  it('translation results use the clipboard detail font', () => {
    const styles = read('src/styles.css');
    const translation = read('src/translation/Translation.tsx');
    const family = "-apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Helvetica Neue'";
    const detail = styles.split('}').find((block) => block.trimStart().startsWith('.clipboard-detail-text {'));
    expect(detail).toBeDefined();
    expect(translation).toContain('className="translation-detail history-panel"');
    expect(translation).toContain('className="clipboard-detail-text"');
    expect(detail).toContain('font-size: 13px');
    expect(detail).toContain('line-height: 1.38');
    expect(styles).toContain(`font-family: ${family}`);
  });

  it('detail metadata height stays four rows', () => {
    const clipboard = read('src/clipboard/clipboard.css');
    expect(clipboard).toContain('height: calc(10px + 16px * 4 + 5px * 3)');
    expect(clipboard).toContain('.clipboard-detail-metadata { position: relative; flex: 0 0 auto;');
    expect(clipboard).toContain('.clipboard-detail-metadata .history-row-heading time { display: none; }');
    expect(clipboard).not.toContain('.clipboard-detail-metadata time { display: none; }');
    expect(clipboard).toContain(
      '.clipboard-detail-metadata > div > time:last-child,\n'
        + '.clipboard-detail-metadata > div[data-meta="count"] > span:last-child,\n'
        + '.clipboard-detail-metadata > div[data-meta="size"] > span:last-child '
        + '{ font-variant-numeric: tabular-nums; }',
    );
  });

  it('detail key-value fields use shared grid with left-aligned keys and values', () => {
    const clipboard = read('src/clipboard/clipboard.css');
    expect(clipboard).toContain(
      '.clipboard-smart-rows { display: grid; grid-template-columns: minmax(52px, max-content) minmax(0, 1fr) auto; column-gap: 0;',
    );
    expect(clipboard).toContain('.clipboard-smart-section { display: contents; }');
    expect(clipboard).toContain('.clipboard-smart-rows .clipboard-smart-row { display: contents; }');
    expect(clipboard).toContain('.clipboard-smart-section.clipboard-smart-divider::before { position: static; grid-column: 1 / -1; margin: 4px 0; }');
    expect(clipboard).not.toContain('grid-template-columns: subgrid');
    expect(clipboard).toContain('max-width: 104px;');
    expect(clipboard).toContain('text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;');
    expect(clipboard).toContain('.clipboard-smart-rows .clipboard-smart-value { margin: 0; padding: 3px 10px; line-height: 18px; white-space: normal; overflow-wrap: anywhere;');
    expect(clipboard).toContain('.clipboard-smart-rows .clipboard-smart-row > .clipboard-smart-value:last-child,');
    expect(clipboard).toContain('.clipboard-smart-rows .clipboard-smart-row > .clipboard-smart-jwt-value:last-child { grid-column: 2 / -1; padding-right: 0; }');
    expect(clipboard).toContain('.clipboard-smart-rows .clipboard-smart-jwt-value .clipboard-smart-value { flex: 0 1 auto; margin: 0; padding: 0; }');
    expect(clipboard).toContain(':is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section) .clipboard-smart-icon-button { opacity: 0; transition: opacity 0ms,');
    expect(clipboard).not.toContain('opacity 110ms ease-out 120ms');
    expect(clipboard).toContain(':where(:root:not([data-focus-modality=pointer])) :is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section):focus-within .clipboard-smart-icon-button:not(:disabled)');
    expect(clipboard).not.toContain('.clipboard-navigation-confirm { position: absolute; inset: 0;');
    expect(clipboard).toContain('.clipboard-detail-metadata > div > span:first-child { color: var(--history-secondary); flex: 0 0 72px; text-align: left;');
  });

  it('detail content uses consistent stack spacing and responsive palette grid', () => {
    const clipboard = read('src/clipboard/clipboard.css');
    expect(clipboard).toContain('.clipboard-detail-content { display: flex; flex-direction: column; gap: 10px; min-width: 0; }');
    const smartCard = clipboard.split('}').find((block) => block.includes('.clipboard-smart-card {'));
    expect(smartCard).toBeDefined();
    expect(smartCard).not.toContain('margin-top:');
    expect(clipboard).toContain('.clipboard-palette-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(52px, 1fr)); gap: 6px; min-width: 0; }');
  });

  it('loading glow sweeps with six blur layers and reduced motion stops it', () => {
    const styles = read('src/styles.css');
    const beam = styles.split('}').find((b) => b.trimStart().startsWith('.activity-beam {'))!;
    const visible = styles.split('}').find((b) => b.trimStart().startsWith('.activity-beam[data-visible=true] {'))!;
    const sweepRule = styles.split('}').find((b) => b.trimStart().startsWith('.activity-beam-sweep {'))!;
    const glow = styles.split('}').find((b) => b.trimStart().startsWith('.activity-beam-glow {'))!;
    expect(beam).toContain('overflow: clip');
    expect(beam).toContain('height: min(100%, 56px)');
    expect(beam).toContain('mask-image:');
    expect(beam).toContain('mask-composite: intersect');
    expect(beam).toContain('transition: opacity 700ms ease-out');
    expect(visible).toContain('transition: opacity 300ms ease-in');
    expect(sweepRule).toContain('activity-beam-sweep 1500ms cubic-bezier(.45, 0, .55, 1) infinite paused');
    expect(glow).toContain('height: 1px');
    expect(glow).not.toContain('--loader');
    expect(glow).toContain('var(--activity-beam-halo)');
    expect(styles).toContain('.activity-beam-glow:nth-child(6) { background-image: var(--activity-beam-core); }');
    [10, 8, 6, 4, 2].forEach((radius, idx) => {
      expect(styles).toContain(`.activity-beam-glow:nth-child(${idx + 1}) { filter: blur(${radius}px); }`);
    });
    const haloDef = styles.split('--activity-beam-halo:')[1].split(';')[0];
    const coreDef = styles.split('--activity-beam-core:')[1].split(';')[0];
    expect(haloDef).toContain('transparent 4%');
    expect(haloDef).toContain('transparent 96%');
    expect(haloDef).not.toContain('--loader');
    expect(coreDef).toContain('transparent 4%');
    expect(coreDef).toContain('transparent 96%');
    expect(coreDef).not.toContain('--loader');
    for (let idx = 1; idx <= 5; idx++) {
      expect(haloDef).toContain(`var(--beam-c${idx})`);
      expect(coreDef).toContain(`var(--beam-core-c${idx})`);
    }
    const darkExplicit = styles.split(':root[data-appearance="dark"] {')[1].split('}')[0];
    const darkMedia = styles.split(':root:not([data-appearance="light"]) {')[1].split('}')[0];
    for (const darkBlock of [darkExplicit, darkMedia]) {
      expect(darkBlock).toContain('--beam-c1: 194 92% 68%;');
      expect(darkBlock).toContain('--beam-core-c1: 194 96% 85%;');
    }
    for (const block of styles.split('}')) {
      if (block.includes('data-theme')) {
        expect(block).not.toContain('--beam-');
        expect(block).not.toContain('--activity-beam-');
      }
    }
    expect(styles).not.toContain('beam-travel');
    expect(styles).not.toContain('--beam-distance');
    const sweepKeyframes = styles.split('@keyframes activity-beam-sweep')[1].split('@media')[0];
    expect(sweepKeyframes).toContain('translateX(-35%)');
    expect(sweepKeyframes).toContain('translateX(35%)');
    for (const prop of ['left:', 'width:', 'background-position:', 'filter:']) {
      expect(sweepKeyframes).not.toContain(prop);
    }
    const reduced = styles
      .split('@media (prefers-reduced-motion: reduce)')
      .find((b) => b.includes('.activity-beam { transition: none; }'))!;
    expect(reduced).toContain('.activity-beam { transition: none; }');
    expect(reduced).toContain('.activity-beam[data-visible=true] { opacity: .6; }');
    expect(reduced).toContain('.activity-beam-sweep { animation: none; transform: none; will-change: auto; }');
  });

  it('theme palette is unified across CSS and native', () => {
    const styles = read('src/styles.css');
    const clipboard = read('src/clipboard/clipboard.css');
    const settings = read('src/settings/settings.css');
    const windows = readDirRs('src-tauri/src/windows');
    const macos = readDirRs('src-tauri/src/platform/macos');
    const rustTheme = read('src-tauri/src/theme.rs');
    const nebula = JSON.parse(read('src/themes/nebula.json')) as {
      id: string;
      light: Record<string, unknown> & { settings: Record<string, string> };
      dark: Record<string, unknown> & { settings: Record<string, string> };
    };
    const themeFiles = fs.readdirSync(path.join(ROOT, 'src/themes')).filter((f) => f.endsWith('.json'));

    expect(themeFiles.length).toBe(4);
    expect(nebula.id).toBe('nebula');
    expect(nebula.light.background).toBe('#FFF1F7');
    expect(nebula.light.backgroundSecondary).toBe('#D0C1FF');
    expect(nebula.light.foreground).toBe('#120032');
    expect(nebula.light.selection).toBe('#602AFF');
    expect(nebula.light.loader).toBe('#5A00FF');
    expect(nebula.light.favorite).toBe('#C8551B');
    expect(nebula.light.success).toBe('#008B4B');
    expect(nebula.light.settings.sidebar).toBe('#ECE6FF');
    expect(nebula.light.settings.card).toBe('#FFF9FC');
    expect(nebula.dark.background).toBe('#070034');
    expect(nebula.dark.backgroundSecondary).toBe('#11005B');
    expect(nebula.dark.foreground).toBe('#FAF0FF');
    expect(nebula.dark.selection).toBe('#B1A7FF');
    expect(nebula.dark.loader).toBe('#F4C4FF');
    expect(nebula.dark.favorite).toBe('#FFC100');
    expect(nebula.dark.success).toBe('#63BA89');
    expect(nebula.dark.settings.sidebar).toBe('#1E173B');
    expect(nebula.dark.settings.card).toBe('#252236');

    expect(styles).not.toContain('@supports (color: -apple-system-label)');
    expect(styles).toContain(':root[data-appearance="dark"]');
    expect(styles).toContain(':root:not([data-appearance="light"])');
    expect(styles).toContain('--glass-surface: var(--window-tint-gradient);');
    expect(styles).toContain('--popover-glass: hsl(var(--popover) / .84);');
    expect(styles).toContain('--muted-foreground: var(--foreground) / .68;');
    expect(styles).toContain('--placeholder-foreground: hsl(var(--foreground) / .65);');
    expect(styles).toContain('--row-target-bg: hsl(var(--selection) / .1);');
    expect(styles).toContain('--popover-glass: hsl(var(--popover) / .82);');
    expect(styles).toContain('--muted-foreground: var(--foreground) / .72;');
    expect(styles).toContain('--placeholder-foreground: hsl(var(--foreground) / .66);');
    expect(styles).toContain('--row-target-bg: hsl(var(--selection) / .14);');
    expect(clipboard).toContain('.clipboard-link-muted, .clipboard-link-rest, .clipboard-link-host { color: var(--history-label); }');
    expect(clipboard).not.toContain('rgb(22 21 19');
    expect(settings).not.toContain('rgb(22 21 19');
    expect(settings).toContain('html:root[data-window="settings"]');
    expect(settings).toContain('html:root[data-window="settings"][data-appearance="dark"]');
    expect(settings).toContain('--s-page-bg: #161617;');
    expect(settings).toContain('--s-titlebar-bg: #161617;');
    expect(settings).toContain('.theme-gallery-card');
    expect(settings).toContain('.settings-tabbar');

    expect(windows).toContain('struct WallpaperSurface;');
    expect(windows).toContain('nami::theme::active_window_opacity()');
    expect(windows).toContain('pub fn sync_window_opacity(app: &AppHandle)');
    expect(windows).toContain('CAGradientLayer');
    expect(windows).toContain('self.refresh_layer();');
    expect(windows).toContain('nami::theme::active_theme().palette(dark)');
    expect(windows).toContain('pub fn sync_theme(app: &AppHandle)');
    expect(macos).toContain('pub fn apply_app_appearance(mode: nami::model::AppearanceMode)');
    expect(macos).toContain('pub fn apply_app_theme(theme: nami::theme::ThemeId)');
    expect(macos).toContain('nami::theme::active_theme().palette(dark)');
    expect(rustTheme).toContain('pub struct ThemeSurfacePalette');
    expect(rustTheme).toContain('pub fn set_active_theme(theme: ThemeId)');
    expect(rustTheme).toContain('pub const DEFAULT_WINDOW_OPACITY: u8 = 72;');
  });

  it('detail image preview clips zoom and focus ring inside layout bounds', () => {
    const clipboard = read('src/clipboard/clipboard.css');
    const preview = clipboard.split('}').find((b) => b.includes('.clipboard-detail .clipboard-image-preview {'))!;
    const trigger = clipboard.split('}').find((b) => b.includes('.clipboard-image-trigger {'))!;
    const focus = clipboard
      .split('}')
      .find((b) => b.includes(':where(:root:not([data-focus-modality=pointer])) .clipboard-image-trigger:focus-visible {'))!;
    expect(preview).toContain('overflow: hidden');
    expect(preview).not.toContain('overflow: visible');
    expect(trigger).toContain('overflow: hidden');
    expect(trigger).toContain('clip-path: inset(0 round 8px)');
    expect(clipboard).not.toContain('.clipboard-image-trigger:hover {');
    expect(clipboard).not.toContain('.clipboard-image-trigger:active {');
    expect(clipboard).toContain(
      ':where(:root:not([data-window-moving=true], [data-hover-inactive=true])) .clipboard-image-trigger[data-hovered=true] img { transform: scale(1.01); }',
    );
    expect(clipboard).not.toContain('.clipboard-image-trigger:hover img');
    expect(clipboard).toContain('.clipboard-image-trigger:active img { transform: scale(.99); }');
    expect(focus).toContain('outline-offset: -2px');
    expect(clipboard).toContain('.clipboard-image-trigger img, .clipboard-smart-image-img { transition: none; transform: none !important; }');
  });
});
