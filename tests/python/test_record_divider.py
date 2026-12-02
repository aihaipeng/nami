"""The pinned-record rule is the only record seam."""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HORIZONTAL = 'linear-gradient(to right, transparent, hsl(var(--foreground) / .28) 25%, hsl(var(--foreground) / .28) 75%, transparent)'
VERTICAL = HORIZONTAL.replace('to right', 'to bottom')


def test_detail_metadata_and_pane_seams_match_the_pinned_divider():
    styles = (ROOT / 'src/styles.css').read_text()
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    native = (ROOT / 'src-tauri/src/windows.rs').read_text()
    assert HORIZONTAL in styles
    assert VERTICAL in styles
    assert 'top: 3%; width: 8px; height: 94%' in styles
    assert 'top: 3%; height: 94%; width: 1px' in styles
    assert 'hsl(var(--foreground) / .12) 50%' not in styles
    assert HORIZONTAL in clipboard
    assert 'left: 3%; width: 94%' in clipboard
    assert '[0.0_f64, 0.28, 0.28, 0.28, 0.0]' in native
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


def test_loading_glow_pulses_in_place_and_reduced_motion_stops_it():
    styles = (ROOT / 'src/styles.css').read_text()
    assert 'beam-breathe 1200ms ease-in-out infinite' in styles
    assert 'beam-travel' not in styles
    assert '--beam-distance' not in styles
    assert 'width: 100%' in next(block for block in styles.split('}') if '.activity-beam > span {' in block)
    breathe = styles.split('@keyframes beam-breathe')[1].split('@media')[0]
    assert 'opacity:' in breathe
    for property in ['transform:', 'left:', 'width:']:
        assert property not in breathe
    assert 'transition: opacity 160ms ease-out' in styles
    reduced = next(block for block in styles.split('@media (prefers-reduced-motion: reduce)') if '.activity-beam { transition: none; }' in block)
    assert '.activity-beam { transition: none; }' in reduced
    assert '.activity-beam > span { animation: none; opacity: .7; }' in reduced


def test_paper_and_graphite_palette_is_unified_across_css_and_native():
    styles = (ROOT / 'src/styles.css').read_text()
    clipboard = (ROOT / 'src/clipboard/clipboard.css').read_text()
    settings = (ROOT / 'src/settings/settings.css').read_text()
    windows = (ROOT / 'src-tauri/src/windows.rs').read_text()
    macos = (ROOT / 'src-tauri/src/platform/macos.rs').read_text()
    assert '@supports (color: -apple-system-label)' not in styles
    assert '--background: 42.9 22.6% 93.9%;' in styles
    assert '--background: 40 7.3% 8%;' in styles
    assert '--foreground: 0 0% 0%;' in styles
    assert '--foreground: 0 0% 100%;' in styles
    assert ':root[data-appearance="dark"]' in styles
    assert ':root:not([data-appearance="light"])' in styles
    assert '--record-favorite-color: #906102;' in styles
    assert '--record-favorite-color: #E0A23A;' in styles
    assert '--record-success-color: #248A3D;' in styles
    assert '--record-success-color: #30D158;' in styles
    assert '.clipboard-link-muted, .clipboard-link-rest, .clipboard-link-host { color: var(--history-label); }' in clipboard
    assert '--settings-sidebar: 237 235 230;' in settings
    assert '--settings-page: 243 241 236;' in settings
    assert '--settings-card: 248 247 244;' in settings
    assert ':root[data-appearance="dark"] .settings-shell' in settings
    assert '(22.0 / 255.0, 21.0 / 255.0, 19.0 / 255.0)' in windows
    assert '(243.0 / 255.0, 241.0 / 255.0, 236.0 / 255.0)' in windows
    assert 'let alpha = if reduced { 1.0_f64 } else { 0.0_f64 };' in windows
    assert '--glass-surface: hsl(var(--background) / .72);' in styles
    assert '--glass-surface: hsl(var(--background) / .62);' in styles
    assert '--popover: 0 0% 98%;' in styles
    assert '--popover-glass: hsl(var(--popover) / .78);' in styles
    assert '--muted-foreground: 0 0% 0% / .75;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .55);' in styles
    assert '--row-target-bg: hsl(var(--foreground) / .09);' in styles
    assert '--popover: 0 0% 15%;' in styles
    assert '--popover-glass: hsl(var(--popover) / .74);' in styles
    assert '--muted-foreground: 0 0% 100% / .78;' in styles
    assert '--placeholder-foreground: hsl(var(--foreground) / .58);' in styles
    assert '--row-target-bg: hsl(var(--foreground) / .11);' in styles
    assert 'pub fn apply_app_appearance(mode: nami::model::AppearanceMode)' in macos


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
