"""The pinned-record rule is the only record seam."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HORIZONTAL = (
    'linear-gradient(to right, transparent, var(--divider-edge-color) 6%, '
    'var(--divider-soft-color) 16%, var(--divider-mid-color) 30%, '
    'var(--divider-color) 50%, var(--divider-mid-color) 70%, '
    'var(--divider-soft-color) 84%, var(--divider-edge-color) 94%, transparent)'
)
VERTICAL = HORIZONTAL.replace('to right', 'to bottom')
SUBTLE_HORIZONTAL = (
    'linear-gradient(to right, transparent, var(--divider-subtle-edge-color) 6%, '
    'var(--divider-subtle-soft-color) 16%, var(--divider-subtle-mid-color) 30%, '
    'var(--divider-subtle-color) 50%, var(--divider-subtle-mid-color) 70%, '
    'var(--divider-subtle-soft-color) 84%, var(--divider-subtle-edge-color) 94%, transparent)'
)


def test_detail_metadata_and_pane_seams_match_the_pinned_divider():
    styles = (ROOT / 'src/styles.css').read_text(encoding='utf-8')
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    native = (ROOT / 'src-tauri/src/windows.rs').read_text(encoding='utf-8')
    assert '--hairline: 1px;' in styles
    assert '--hairline: .5px;' in styles
    assert '--divider-thickness: 1px;' in styles
    assert '--divider-color: hsl(var(--foreground) / .22);' in styles
    assert '--divider-color: hsl(var(--foreground) / .26);' in styles
    assert f'--divider-gradient-x: {HORIZONTAL};' in styles
    assert f'--divider-gradient-y: {VERTICAL};' in styles
    assert f'--divider-subtle-gradient-x: {SUBTLE_HORIZONTAL};' in styles
    assert 'var(--divider-gradient-x)' in styles
    assert 'var(--divider-gradient-y)' in styles
    assert 'var(--divider-subtle-gradient-x)' in styles
    assert 'top: 3%; width: 8px; height: 94%' in styles
    assert 'top: 3%; height: 94%; width: var(--divider-thickness)' in styles
    assert 'hsl(var(--foreground) / .28) 25%' not in styles
    assert 'hsl(var(--foreground) / .28) 25%' not in clipboard
    assert 'var(--divider-gradient-x)' in clipboard
    assert 'var(--divider-subtle-gradient-x)' in clipboard
    assert 'height: var(--divider-thickness)' in clipboard
    assert 'left: 3%; width: 94%' in clipboard
    assert 'DIVIDER_GRADIENT_WEIGHTS' in native
    assert 'DIVIDER_GRADIENT_LOCATIONS' in native
    assert 'divider_stroke_width' in native
    assert 'bounds.size.height * 0.03' in native
    assert 'bounds.size.height * 0.94' in native


def test_record_labels_share_the_theme_secondary_color():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    heading = (ROOT / 'src/shared/RecordHeading.tsx').read_text(encoding='utf-8')
    styles = (ROOT / 'src/styles.css').read_text(encoding='utf-8')
    assert '.clipboard-panel .history-row .history-languages' not in clipboard
    assert 'brightLabel' not in heading
    assert '.history-row-heading' in styles and 'color: var(--history-secondary)' in styles
    assert "WebkitTextFillColor: '#fff'" not in heading


def test_translation_results_use_the_clipboard_detail_font():
    styles = (ROOT / 'src/styles.css').read_text(encoding='utf-8')
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    translation = (ROOT / 'src/translation/Translation.tsx').read_text(encoding='utf-8')
    family = "-apple-system, BlinkMacSystemFont, 'Helvetica Neue', sans-serif"
    detail = next(block for block in clipboard.split('}') if block.lstrip().startswith('.clipboard-detail-text {'))
    records = next(block for block in styles.split('}') if block.lstrip().startswith('.history-panel {'))
    assert 'className="translation-detail history-panel"' in translation
    assert 'className="clipboard-detail-text"' in translation
    assert 'font-size: 13px' in detail
    assert 'line-height: 1.38' in detail
    assert f'font-family: {family}' in records


def test_detail_metadata_height_stays_four_rows():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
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
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    assert '.clipboard-smart-rows { display: grid; grid-template-columns: minmax(52px, max-content) minmax(0, 1fr) auto; column-gap: 0;' in clipboard
    assert '.clipboard-smart-section { display: contents; }' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-row { display: contents; }' in clipboard
    assert '.clipboard-smart-section.clipboard-smart-divider::before { position: static; grid-column: 1 / -1; margin: 4px 0; }' in clipboard
    assert 'grid-template-columns: subgrid' not in clipboard
    assert 'max-width: 104px;' in clipboard
    assert 'text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-value { margin: 0; padding: 3px 10px; line-height: 18px; white-space: normal; overflow-wrap: anywhere;' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-row > .clipboard-smart-value:last-child,' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-row > .clipboard-smart-jwt-value:last-child { grid-column: 2 / -1; padding-right: 0; }' in clipboard
    assert '.clipboard-smart-rows .clipboard-smart-jwt-value .clipboard-smart-value { flex: 0 1 auto; margin: 0; padding: 0; }' in clipboard
    assert ':is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section) .clipboard-smart-icon-button { opacity: 0; transition: opacity 0ms,' in clipboard
    assert 'opacity 110ms ease-out 120ms' not in clipboard
    assert ':where(:root:not([data-focus-modality=pointer])) :is(.clipboard-smart-row, .clipboard-smart-header, .clipboard-curl-endpoint, .clipboard-smart-jwt-section):focus-within .clipboard-smart-icon-button:not(:disabled)' in clipboard
    assert '.clipboard-navigation-confirm { position: absolute; inset: 0;' not in clipboard
    assert '.clipboard-detail-metadata > div > span:first-child { color: var(--history-secondary); flex: 0 0 72px; text-align: left;' in clipboard


def test_detail_content_uses_consistent_stack_spacing_and_responsive_palette_grid():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    assert '.clipboard-detail-content { display: flex; flex-direction: column; gap: 10px; min-width: 0; }' in clipboard
    smart_card = next(block for block in clipboard.split('}') if '.clipboard-smart-card {' in block)
    assert 'margin-top:' not in smart_card
    assert '.clipboard-palette-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(52px, 1fr)); gap: 6px; min-width: 0; }' in clipboard


def test_loading_glow_sweeps_with_six_blur_layers_and_reduced_motion_stops_it():
    styles = (ROOT / 'src/styles.css').read_text(encoding='utf-8')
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
    assert '--loader' not in glow
    assert 'var(--activity-beam-halo)' in glow
    assert '.activity-beam-glow:nth-child(6) { background-image: var(--activity-beam-core); }' in styles
    for index, radius in enumerate([10, 8, 6, 4, 2], start=1):
        assert f'.activity-beam-glow:nth-child({index}) {{ filter: blur({radius}px); }}' in styles
    halo_def = styles.split('--activity-beam-halo:')[1].split(';')[0]
    core_def = styles.split('--activity-beam-core:')[1].split(';')[0]
    assert 'transparent 4%' in halo_def and 'transparent 96%' in halo_def and '--loader' not in halo_def
    assert 'transparent 4%' in core_def and 'transparent 96%' in core_def and '--loader' not in core_def
    for idx in range(1, 6):
        assert f'var(--beam-c{idx})' in halo_def
        assert f'var(--beam-core-c{idx})' in core_def
    dark_explicit = styles.split(':root[data-appearance="dark"] {')[1].split('}')[0]
    dark_media = styles.split(':root:not([data-appearance="light"]) {')[1].split('}')[0]
    for dark_block in (dark_explicit, dark_media):
        assert '--beam-c1: 194 92% 68%;' in dark_block
        assert '--beam-core-c1: 194 96% 85%;' in dark_block
    for block in styles.split('}'):
        if 'data-theme' in block:
            assert '--beam-' not in block and '--activity-beam-' not in block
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
    import json

    styles = (ROOT / 'src/styles.css').read_text(encoding='utf-8')
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    settings = (ROOT / 'src/settings/settings.css').read_text(encoding='utf-8')
    windows = (ROOT / 'src-tauri/src/windows.rs').read_text(encoding='utf-8')
    macos = (ROOT / 'src-tauri/src/platform/macos.rs').read_text(encoding='utf-8')
    rust_theme = (ROOT / 'src-tauri/src/theme.rs').read_text(encoding='utf-8')
    nebula = json.loads((ROOT / 'src/themes/nebula.json').read_text(encoding='utf-8'))
    theme_files = sorted((ROOT / 'src/themes').glob('*.json'))

    assert len(theme_files) >= 6
    assert nebula['id'] == 'nebula'
    assert nebula['light']['background'] == '#FFF1F7'
    assert nebula['light']['backgroundSecondary'] == '#D0C1FF'
    assert nebula['light']['foreground'] == '#120032'
    assert nebula['light']['selection'] == '#602AFF'
    assert nebula['light']['loader'] == '#5A00FF'
    assert nebula['light']['favorite'] == '#C8551B'
    assert nebula['light']['success'] == '#008B4B'
    assert nebula['light']['settings']['sidebar'] == '#ECE6FF'
    assert nebula['light']['settings']['card'] == '#FFF9FC'
    assert nebula['dark']['background'] == '#070034'
    assert nebula['dark']['backgroundSecondary'] == '#11005B'
    assert nebula['dark']['foreground'] == '#FAF0FF'
    assert nebula['dark']['selection'] == '#B1A7FF'
    assert nebula['dark']['loader'] == '#F4C4FF'
    assert nebula['dark']['favorite'] == '#FFC100'
    assert nebula['dark']['success'] == '#63BA89'
    assert nebula['dark']['settings']['sidebar'] == '#1E173B'
    assert nebula['dark']['settings']['card'] == '#252236'

    assert '@supports (color: -apple-system-label)' not in styles
    assert ':root[data-appearance="dark"]' in styles
    assert ':root:not([data-appearance="light"])' in styles
    assert '--glass-surface: var(--window-tint-gradient);' in styles
    assert '--popover-glass: hsl(var(--popover) / .84);' in styles
    assert '--muted-foreground: var(--foreground) / .68;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .65);' in styles
    assert '--row-target-bg: hsl(var(--selection) / .1);' in styles
    assert '--popover-glass: hsl(var(--popover) / .82);' in styles
    assert '--muted-foreground: var(--foreground) / .72;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .66);' in styles
    assert '--row-target-bg: hsl(var(--selection) / .14);' in styles
    assert '.clipboard-link-muted, .clipboard-link-rest, .clipboard-link-host { color: var(--history-label); }' in clipboard
    assert 'rgb(22 21 19' not in clipboard
    assert 'rgb(22 21 19' not in settings
    assert 'html:root[data-window="settings"]' in settings
    assert 'html:root[data-window="settings"][data-appearance="dark"]' in settings
    assert '--s-page-bg: #111111;' in settings
    assert '--s-sidebar-bg: rgb(25 25 28);' in settings
    assert '.settings-theme-swatch' in settings
    assert '.settings-theme-divider' in settings

    assert 'const TRANSLATION_SURFACE_TINT_ALPHA: f64 = 0.72;' in windows
    assert 'CAGradientLayer' in windows
    assert 'self.refresh_layer();' in windows
    assert 'nami::theme::active_theme().palette(dark)' in windows
    assert 'pub fn sync_theme(app: &AppHandle)' in windows
    assert 'pub fn apply_app_appearance(mode: nami::model::AppearanceMode)' in macos
    assert 'pub fn apply_app_theme(theme: nami::theme::ThemeId)' in macos
    assert 'nami::theme::active_theme().palette(dark)' in macos
    assert 'pub struct ThemeSurfacePalette' in rust_theme
    assert 'pub fn set_active_theme(theme: ThemeId)' in rust_theme


def test_detail_image_preview_clips_zoom_and_focus_ring_inside_layout_bounds():
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text(encoding='utf-8')
    preview = next(block for block in clipboard.split('}') if '.clipboard-detail .clipboard-image-preview {' in block)
    trigger = next(block for block in clipboard.split('}') if '.clipboard-image-trigger {' in block)
    focus = next(block for block in clipboard.split('}') if '.clipboard-image-trigger:focus-visible {' in block)
    assert 'overflow: hidden' in preview
    assert 'overflow: visible' not in preview
    assert 'overflow: hidden' in trigger
    assert 'clip-path: inset(0 round 8px)' in trigger
    assert '.clipboard-image-trigger:hover {' not in clipboard
    assert '.clipboard-image-trigger:active {' not in clipboard
    assert '.clipboard-image-trigger:hover img { transform: scale(1.01); }' in clipboard
    assert '.clipboard-image-trigger:active img { transform: scale(.99); }' in clipboard
    assert 'outline-offset: -2px' in focus
    assert '.clipboard-image-trigger img, .clipboard-smart-image-img { transition: none; transform: none !important; }' in clipboard
