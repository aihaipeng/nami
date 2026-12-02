"""The pinned-record rule is the only record seam."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HORIZONTAL = 'linear-gradient(to right, transparent, var(--divider-color) 18%, var(--divider-color) 82%, transparent)'
VERTICAL = HORIZONTAL.replace('to right', 'to bottom')


def test_detail_metadata_and_pane_seams_match_the_pinned_divider():
    styles = (ROOT / 'src/styles.css').read_text()
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    native = (ROOT / 'src-tauri/src/windows.rs').read_text()
    assert '--hairline: 1px;' in styles
    assert '--hairline: .5px;' in styles
    assert '--divider-color: hsl(var(--foreground) / .1);' in styles
    assert '--divider-color: hsl(var(--foreground) / .14);' in styles
    assert HORIZONTAL in styles
    assert VERTICAL in styles
    assert 'top: 3%; width: 8px; height: 94%' in styles
    assert 'top: 3%; height: 94%; width: var(--hairline)' in styles
    assert 'hsl(var(--foreground) / .28) 25%' not in styles
    assert 'hsl(var(--foreground) / .28) 25%' not in clipboard
    assert HORIZONTAL in clipboard
    assert 'left: 3%; width: 94%' in clipboard
    assert '[0.0_f64, peak, peak, peak, 0.0]' in native
    assert '[0.0_f64, 0.18, 0.5, 0.82, 1.0]' in native
    assert 'divider_hairline_width' in native
    assert 'bounds.size.height * 0.03' in native
    assert 'bounds.size.height * 0.94' in native


def test_record_labels_share_the_theme_secondary_color():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    heading = (ROOT / 'src/shared/RecordHeading.tsx').read_text()
    styles = (ROOT / 'src/styles.css').read_text()
    assert '.clipboard-panel .history-row .history-languages' not in clipboard
    assert 'brightLabel' not in heading
    assert '.history-row-heading' in styles and 'color: var(--history-secondary)' in styles
    assert "WebkitTextFillColor: '#fff'" not in heading


def test_translation_results_use_the_clipboard_detail_font():
    styles = (ROOT / 'src/styles.css').read_text()
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    translation = (ROOT / 'src/translation/Translation.tsx').read_text()
    family = "-apple-system, BlinkMacSystemFont, 'Helvetica Neue', sans-serif"
    detail = next(block for block in clipboard.split('}') if block.lstrip().startswith('.clipboard-detail-text {'))
    records = next(block for block in styles.split('}') if block.lstrip().startswith('.history-panel {'))
    assert 'className="translation-detail history-panel"' in translation
    assert 'className="clipboard-detail-text"' in translation
    assert 'font-size: 13px' in detail
    assert 'line-height: 1.38' in detail
    assert f'font-family: {family}' in records


def test_detail_metadata_height_stays_four_rows():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    assert 'height: calc(10px + 16px * 4 + 5px * 3)' in clipboard
    assert '.clipboard-detail-metadata { position: relative; flex: 0 0 auto;' in clipboard
    assert '.clipboard-detail-metadata .history-row-heading time { display: none; }' in clipboard
    assert '.clipboard-detail-metadata time { display: none; }' not in clipboard
    assert (
        '.clipboard-detail-metadata > div > time:last-child,\n'
        '.clipboard-detail-metadata > div[data-meta="count"] > span:last-child,\n'
        '.clipboard-detail-metadata > div[data-meta="size"] > span:last-child '
        '{ font-variant-numeric: tabular-nums; }'
    ) in clipboard


def test_detail_key_value_fields_use_shared_grid_with_left_aligned_keys_and_values():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    assert '.clipboard-smart-rows { display: grid; grid-template-columns: minmax(52px, max-content) minmax(0, 1fr) auto;' in clipboard
    assert '.clipboard-smart-section { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid;' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-row { display: grid; grid-column: 1 / -1; grid-template-columns: subgrid;' in clipboard
    assert 'max-width: 104px;' in clipboard
    assert 'text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-value { margin: 3px 0; line-height: 18px; white-space: normal; overflow-wrap: anywhere;' in clipboard
    assert '.clipboard-detail-metadata > div > span:first-child { color: var(--history-secondary); flex: 0 0 72px; text-align: left;' in clipboard


def test_detail_content_uses_consistent_stack_spacing_and_responsive_palette_grid():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    assert '.clipboard-detail-content { display: flex; flex-direction: column; gap: 10px; min-width: 0; }' in clipboard
    smart_card = next(block for block in clipboard.split('}') if '.clipboard-smart-card {' in block)
    assert 'margin-top:' not in smart_card
    assert '.clipboard-palette-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(52px, 1fr)); gap: 6px; min-width: 0; }' in clipboard


def test_loading_glow_sweeps_with_six_blur_layers_and_reduced_motion_stops_it():
    styles = (ROOT / 'src/styles.css').read_text()
    beam = next(block for block in styles.split('}') if block.lstrip().startswith('.activity-beam {'))
    visible = next(block for block in styles.split('}') if block.lstrip().startswith('.activity-beam[data-visible=true] {'))
    sweep_rule = next(block for block in styles.split('}') if block.lstrip().startswith('.activity-beam-sweep {'))
    glow = next(block for block in styles.split('}') if block.lstrip().startswith('.activity-beam-glow {'))
    assert 'overflow: clip' in beam
    assert 'height: min(100%, 56px)' in beam
    assert 'mask-image:' in beam and 'mask-composite: intersect' in beam
    assert 'transition: opacity 700ms ease-out' in beam
    assert 'transition: opacity 300ms ease-in' in visible
    assert 'activity-beam-sweep 1500ms cubic-bezier(.45, 0, .55, 1) infinite paused' in sweep_rule
    assert 'height: 1px' in glow
    assert 'hsl(var(--loader)) 50%' in glow
    assert 'transparent 4%' in glow and 'transparent 96%' in glow
    for index, radius in enumerate([10, 8, 6, 4, 2], start=1):
        assert f'.activity-beam-glow:nth-child({index}) {{ filter: blur({radius}px); }}' in styles
    assert 'beam-travel' not in styles
    assert '--beam-distance' not in styles
    sweep_keyframes = styles.split('@keyframes activity-beam-sweep')[1].split('@media')[0]
    assert 'translateX(-35%)' in sweep_keyframes
    assert 'translateX(35%)' in sweep_keyframes
    for property in ['left:', 'width:', 'background-position:', 'filter:']:
        assert property not in sweep_keyframes
    reduced = next(block for block in styles.split('@media (prefers-reduced-motion: reduce)') if '.activity-beam { transition: none; }' in block)
    assert '.activity-beam { transition: none; }' in reduced
    assert '.activity-beam[data-visible=true] { opacity: .6; }' in reduced
    assert '.activity-beam-sweep { animation: none; transform: none; will-change: auto; }' in reduced


def test_theme_palette_is_unified_across_css_and_native():
    styles = (ROOT / 'src/styles.css').read_text()
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    settings = (ROOT / 'src/settings/settings.css').read_text()
    windows = (ROOT / 'src-tauri/src/windows.rs').read_text()
    macos = (ROOT / 'src-tauri/src/platform/macos.rs').read_text()
    copy_hud = (ROOT / 'src-tauri/src/platform/copy_hud.rs').read_text()
    assert '@supports (color: -apple-system-label)' not in styles
    assert '--background: 334.3 100% 97.3%;' in styles
    assert '--background-secondary: 254.5 100% 87.8%;' in styles
    assert '--background: 248.1 100% 10.2%;' in styles
    assert '--background-secondary: 251.2 100% 17.8%;' in styles
    assert '--foreground: 261.6 100% 9.8%;' in styles
    assert '--foreground: 280 100% 97.1%;' in styles
    assert '--selection: 255.2 100% 58.2%;' in styles
    assert '--selection: 246.8 100% 82.7%;' in styles
    assert '--loader: 261.2 100% 50%;' in styles
    assert '--loader: 288.8 100% 88.4%;' in styles
    assert ':root[data-appearance="dark"]' in styles
    assert ':root:not([data-appearance="light"])' in styles
    assert '--record-favorite-color: #C8551B;' in styles
    assert '--record-favorite-color: #FFC100;' in styles
    assert '--record-success-color: #008B4B;' in styles
    assert '--record-success-color: #63BA89;' in styles
    assert '.clipboard-link-muted, .clipboard-link-rest, .clipboard-link-host { color: var(--history-label); }' in clipboard
    assert 'rgb(22 21 19' not in clipboard
    assert 'rgb(22 21 19' not in settings
    assert '--settings-sidebar: 236 230 255;' in settings
    assert '--settings-page-gradient: linear-gradient(to bottom, rgb(255 241 247 / .92), rgb(224 213 255 / .92));' in settings
    assert '--settings-card: 255 249 252;' in settings
    assert '--settings-sidebar: 30 23 59;' in settings
    assert '--settings-page-gradient: linear-gradient(to bottom, rgb(26 23 44 / .94), rgb(30 23 59 / .94));' in settings
    assert '--settings-card: 37 34 54;' in settings
    assert ':root[data-appearance="dark"] .settings-shell' in settings
    assert 'const TRANSLATION_SURFACE_TINT_ALPHA: f64 = 0.72;' in windows
    assert 'CAGradientLayer' in windows
    assert 'self.refresh_layer();' in windows
    assert '(18.0 / 255.0, 0.0, 50.0 / 255.0)' in windows
    assert '(250.0 / 255.0, 240.0 / 255.0, 1.0)' in windows
    assert '[7.0 / 255.0, 0.0, 52.0 / 255.0, alpha]' in windows
    assert '[17.0 / 255.0, 0.0, 91.0 / 255.0, alpha]' in windows
    assert '[1.0, 241.0 / 255.0, 247.0 / 255.0, alpha]' in windows
    assert '[208.0 / 255.0, 193.0 / 255.0, 1.0, alpha]' in windows
    assert '--glass-surface: var(--window-tint-gradient);' in styles
    assert '--popover: 285 57.1% 97.3%;' in styles
    assert '--popover-glass: hsl(var(--popover) / .84);' in styles
    assert '--muted-foreground: 261.6 100% 9.8% / .68;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .5);' in styles
    assert '--row-target-bg: hsl(var(--selection) / .1);' in styles
    assert '--popover: 250.6 43.6% 15.3%;' in styles
    assert '--popover-glass: hsl(var(--popover) / .82);' in styles
    assert '--muted-foreground: 280 100% 97.1% / .72;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .52);' in styles
    assert '--row-target-bg: hsl(var(--selection) / .14);' in styles
    assert 'pub fn apply_app_appearance(mode: nami::model::AppearanceMode)' in macos
    assert '37.0 / 255.0' in macos and '243.0 / 255.0' in macos
    assert 'hud_ink_color' in copy_hud


def test_detail_image_preview_clips_zoom_and_focus_ring_inside_layout_bounds():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    preview = next(block for block in clipboard.split('}') if '.clipboard-detail .clipboard-image-preview {' in block)
    trigger = next(block for block in clipboard.split('}') if '.clipboard-image-trigger {' in block)
    focus = next(block for block in clipboard.split('}') if '.clipboard-image-trigger:focus-visible {' in block)
    assert 'overflow: hidden' in preview
    assert 'overflow: visible' not in preview
    assert 'overflow: hidden' in trigger
    assert 'clip-path: inset(0 round 6px)' in trigger
    assert '.clipboard-image-trigger:hover {' not in clipboard
    assert '.clipboard-image-trigger:active {' not in clipboard
    assert '.clipboard-image-trigger:hover img { transform: scale(1.01); }' in clipboard
    assert '.clipboard-image-trigger:active img { transform: scale(.99); }' in clipboard
    assert 'outline-offset: -2px' in focus
    assert '.clipboard-image-trigger img, .clipboard-smart-image-img { transition: none; transform: none !important; }' in clipboard
