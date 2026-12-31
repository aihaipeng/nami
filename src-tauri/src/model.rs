use serde::Serialize;
use std::collections::VecDeque;

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageDetection {
    pub raw_language: String,
    pub language: String,
    pub score: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationMetadata {
    pub requested_source: String,
    pub engine: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_engines: Vec<String>,
    pub strategy_version: u32,
    pub detections: Vec<LanguageDetection>,
}

#[derive(Clone, Debug, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationOutput {
    pub id: String,
    pub text: String,
    pub source_language: String,
    pub translation: TranslationMetadata,
    pub target_languages: Vec<String>,
    pub translations: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranslationScope {
    #[default]
    Standalone,
    Clipboard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranslationLane {
    #[default]
    All,
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

impl AppearanceMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            Some("dark") => Self::Dark,
            _ => Self::System,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MenuBarIcon {
    #[default]
    Hidden,
    Default,
}

impl MenuBarIcon {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Default => "default",
        }
    }

    pub fn is_visible(self) -> bool {
        self != Self::Hidden
    }

    pub fn parse(value: Option<&str>) -> Self {
        match value {
            // Map retired icon variants (`shell`, `fin`) to `Default` so existing users keep
            // the menu bar icon visible after upgrading.
            Some("true" | "default" | "shell" | "fin") => Self::Default,
            _ => Self::Hidden,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowPositionMode {
    LastPosition,
    Center,
    #[default]
    Mouse,
    Cursor,
}

impl WindowPositionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LastPosition => "lastPosition",
            Self::Center => "center",
            Self::Mouse => "mouse",
            Self::Cursor => "cursor",
        }
    }

    pub fn parse_with_default(value: Option<&str>, default: Self) -> Self {
        match value {
            Some("lastPosition") => Self::LastPosition,
            Some("center") => Self::Center,
            Some("mouse") => Self::Mouse,
            Some("cursor") => Self::Cursor,
            _ => default,
        }
    }

    pub fn parse(value: Option<&str>) -> Self {
        Self::parse_with_default(value, Self::Mouse)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowKind {
    Clipboard,
    Translation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowPositionMemory {
    pub clipboard_origin: Option<ScreenPoint>,
    pub translation_origin: Option<ScreenPoint>,
}

impl WindowPositionMemory {
    pub fn origin(&self, kind: WindowKind) -> Option<ScreenPoint> {
        match kind {
            WindowKind::Clipboard => self.clipboard_origin,
            WindowKind::Translation => self.translation_origin,
        }
    }

    pub fn record_origin(&mut self, kind: WindowKind, origin: ScreenPoint) {
        if !origin.x.is_finite() || !origin.y.is_finite() {
            return;
        }
        let rounded = ScreenPoint {
            x: origin.x.round(),
            y: origin.y.round(),
        };
        match kind {
            WindowKind::Clipboard => self.clipboard_origin = Some(rounded),
            WindowKind::Translation => self.translation_origin = Some(rounded),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementAnchor {
    pub visible_frame: ScreenRect,
    pub mouse: Option<ScreenPoint>,
    pub caret: Option<ScreenRect>,
}

/// Clamps an existing window origin (bottom-left in AppKit coordinates, logical points)
/// within `visible_frame`.
pub fn clamp_window_origin(
    origin: ScreenPoint,
    width: f64,
    height: f64,
    visible_frame: ScreenRect,
) -> Option<ScreenPoint> {
    if !origin.x.is_finite()
        || !origin.y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || !visible_frame.x.is_finite()
        || !visible_frame.y.is_finite()
        || !visible_frame.width.is_finite()
        || !visible_frame.height.is_finite()
        || visible_frame.width <= 0.0
        || visible_frame.height <= 0.0
    {
        return None;
    }
    let clamped_w = width.max(0.0).min(visible_frame.width);
    let clamped_h = height.max(0.0).min(visible_frame.height);
    let max_x = (visible_frame.x + visible_frame.width - clamped_w).max(visible_frame.x);
    let max_y = (visible_frame.y + visible_frame.height - clamped_h).max(visible_frame.y);
    Some(ScreenPoint {
        x: origin.x.clamp(visible_frame.x, max_x).round(),
        y: origin.y.clamp(visible_frame.y, max_y).round(),
    })
}

/// Resolves the target origin for a window becoming visible or switching modes.
///
/// - For `LastPosition`: restores `saved_origin` clamped to `saved_visible_frame` (or
///   `fallback_visible_frame`), or falls back to centering inside `fallback_visible_frame` when
///   this window kind has no saved origin yet.
/// - For `Center` / `Mouse` / `Cursor`: computes from `anchor` via `compute_window_origin`.
pub fn resolve_window_origin(
    mode: WindowPositionMode,
    width: f64,
    height: f64,
    anchor: Option<PlacementAnchor>,
    saved_origin: Option<ScreenPoint>,
    saved_visible_frame: Option<ScreenRect>,
    fallback_visible_frame: Option<ScreenRect>,
) -> Option<ScreenPoint> {
    match mode {
        WindowPositionMode::LastPosition => {
            if let Some(origin) = saved_origin {
                if let Some(frame) = saved_visible_frame.or(fallback_visible_frame) {
                    clamp_window_origin(origin, width, height, frame)
                } else if origin.x.is_finite() && origin.y.is_finite() {
                    Some(ScreenPoint {
                        x: origin.x.round(),
                        y: origin.y.round(),
                    })
                } else {
                    None
                }
            } else {
                let frame = fallback_visible_frame.or_else(|| anchor.map(|a| a.visible_frame))?;
                compute_window_origin(
                    WindowPositionMode::Center,
                    width,
                    height,
                    PlacementAnchor {
                        visible_frame: frame,
                        mouse: None,
                        caret: None,
                    },
                )
            }
        }
        _ => anchor.and_then(|a| compute_window_origin(mode, width, height, a)),
    }
}

/// Computes the target window origin (bottom-left in AppKit coordinates, logical points)
/// clamped within `anchor.visible_frame`. Returns `None` for `LastPosition`.
pub fn compute_window_origin(
    mode: WindowPositionMode,
    width: f64,
    height: f64,
    anchor: PlacementAnchor,
) -> Option<ScreenPoint> {
    const MOUSE_X_OFFSET: f64 = 24.0;
    const MOUSE_Y_OFFSET: f64 = 16.0;
    const CARET_GAP: f64 = 8.0;

    if mode == WindowPositionMode::LastPosition {
        return None;
    }
    let screen = anchor.visible_frame;
    if !width.is_finite()
        || !height.is_finite()
        || !screen.x.is_finite()
        || !screen.y.is_finite()
        || !screen.width.is_finite()
        || !screen.height.is_finite()
        || screen.width <= 0.0
        || screen.height <= 0.0
    {
        return None;
    }
    let clamped_w = width.max(0.0).min(screen.width);
    let clamped_h = height.max(0.0).min(screen.height);

    let clamp =
        |x: f64, y: f64| clamp_window_origin(ScreenPoint { x, y }, clamped_w, clamped_h, screen);
    let center = || {
        clamp(
            screen.x + (screen.width - clamped_w) / 2.0,
            screen.y + (screen.height - clamped_h) / 2.0,
        )
    };
    let from_mouse = |mouse: ScreenPoint| {
        clamp(
            mouse.x - MOUSE_X_OFFSET,
            mouse.y + MOUSE_Y_OFFSET - clamped_h,
        )
    };

    match mode {
        WindowPositionMode::LastPosition => None,
        WindowPositionMode::Center => center(),
        WindowPositionMode::Mouse => anchor.mouse.and_then(from_mouse).or_else(center),
        WindowPositionMode::Cursor => {
            if let Some(caret) = anchor.caret {
                let below_y = caret.y - CARET_GAP - clamped_h;
                let above_y = caret.y + caret.height + CARET_GAP;
                let space_below = caret.y - screen.y;
                let space_above = (screen.y + screen.height) - (caret.y + caret.height);
                let y = if below_y >= screen.y || space_below >= space_above {
                    below_y
                } else {
                    above_y
                };
                clamp(caret.x, y)
            } else {
                anchor.mouse.and_then(from_mouse).or_else(center)
            }
        }
    }
}

pub const CLIPBOARD_MIN_WIDTH: f64 = 320.0;
pub const CLIPBOARD_MAX_WIDTH: f64 = 720.0;
pub const CLIPBOARD_DEFAULT_WIDTH: f64 = 380.0;
pub const CLIPBOARD_DEFAULT_HEIGHT: f64 = 640.0;
pub const CLIPBOARD_MIN_HEIGHT: f64 = 480.0;
pub const CLIPBOARD_DETAIL_MIN_WIDTH: f64 = 400.0;
pub const CLIPBOARD_DETAIL_DEFAULT_WIDTH: f64 = 500.0;
pub const STANDALONE_TRANSLATION_LIST_DEFAULT_WIDTH: f64 = 300.0;
pub const STANDALONE_TRANSLATION_LIST_MIN_WIDTH: f64 = 288.0;
pub const STANDALONE_TRANSLATION_LIST_MAX_WIDTH: f64 = 520.0;
pub const STANDALONE_TRANSLATION_DETAIL_DEFAULT_WIDTH: f64 = 520.0;
pub const STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH: f64 = 392.0;
pub const STANDALONE_TRANSLATION_DEFAULT_WIDTH: f64 =
    STANDALONE_TRANSLATION_LIST_DEFAULT_WIDTH + STANDALONE_TRANSLATION_DETAIL_DEFAULT_WIDTH;
pub const STANDALONE_TRANSLATION_MIN_WIDTH: f64 =
    STANDALONE_TRANSLATION_LIST_MIN_WIDTH + STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH;
pub const STANDALONE_TRANSLATION_DEFAULT_HEIGHT: f64 = 520.0;
pub const STANDALONE_TRANSLATION_MIN_HEIGHT: f64 = 220.0;
pub const WINDOW_SAVED_DIMENSION_MAX: f64 = 4096.0;

pub const CLIPBOARD_DETAIL_MODE_LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardDetailSide {
    #[default]
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeResizePane {
    #[default]
    Detail,
    Clipboard,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranslationResizePane {
    List,
    #[default]
    Detail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SavedWindowSizes {
    pub clipboard_width: Option<f64>,
    pub clipboard_detail_width: Option<f64>,
    pub clipboard_height: Option<f64>,
    pub translation_width: Option<f64>,
    pub translation_list_width: Option<f64>,
    pub translation_detail_width: Option<f64>,
    pub translation_height: Option<f64>,
}

/// Decides whether the clipboard detail pane opens to the right or left of the list.
///
/// Prefers `Right` whenever the detail pane fits within `visible_frame`. Otherwise flips to
/// `Left` when the left side fits or offers strictly more horizontal room than the right side.
pub fn compute_clipboard_detail_side(
    list_left: f64,
    list_width: f64,
    detail_width: f64,
    visible_frame: ScreenRect,
) -> ClipboardDetailSide {
    if !list_left.is_finite()
        || !list_width.is_finite()
        || !detail_width.is_finite()
        || !visible_frame.x.is_finite()
        || !visible_frame.width.is_finite()
        || visible_frame.width <= 0.0
    {
        return ClipboardDetailSide::Right;
    }
    let list_right = list_left + list_width;
    let screen_left = visible_frame.x;
    let screen_right = visible_frame.x + visible_frame.width;
    let space_right = (screen_right - list_right).max(0.0);
    let space_left = (list_left - screen_left).max(0.0);
    if space_right + 0.5 >= detail_width {
        ClipboardDetailSide::Right
    } else if space_left + 0.5 >= detail_width || space_left > space_right {
        ClipboardDetailSide::Left
    } else {
        ClipboardDetailSide::Right
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardDetailMode {
    Translate,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub records_browsing: bool,
    pub clipboard_detail_id: Option<String>,
    pub clipboard_detail_translate: bool,
    pub clipboard_detail_derived: bool,
    #[serde(skip)]
    pub clipboard_detail_modes: VecDeque<(String, ClipboardDetailMode)>,
    #[serde(skip)]
    pub detail_selection_revision: u64,
    pub detail_reveal_revision: u64,
    #[serde(skip)]
    pub preview_qr_revision: u64,
    pub records_editor_open: bool,
    pub records_session: u64,
    pub records_focus: u64,
    pub standalone_focus: u64,
    #[serde(skip)]
    pub records_open: bool,
    pub standalone_translation_visible: bool,
    pub clipboard_visible: bool,
    pub clipboard_detail_visible: bool,
    pub clipboard_detail_side: ClipboardDetailSide,
    pub translation_pinned: bool,
    pub clipboard_pinned: bool,
    pub clipboard_width: f64,
    pub clipboard_detail_width: f64,
    pub translation_width: f64,
    pub translation_list_width: f64,
    pub translation_detail_width: f64,
    pub translation_resize_pane: TranslationResizePane,
    #[serde(skip)]
    pub clipboard_height: f64,
    #[serde(skip)]
    pub translation_height: f64,
    #[serde(skip)]
    pub preferred_clipboard_detail_width: Option<f64>,
    #[serde(skip)]
    pub preferred_translation_width: Option<f64>,
    #[serde(skip)]
    pub preferred_clipboard_height: Option<f64>,
    #[serde(skip)]
    pub preferred_translation_height: Option<f64>,
    pub clipboard_extent: f64,
    pub right_extent: f64,
    #[serde(skip)]
    pub motion_revision: u64,
    #[serde(skip)]
    pub motion_anchor: Option<f64>,
    #[serde(skip)]
    pub motion_velocity: PanelFrame,
    #[serde(skip)]
    pub native_resizing: bool,
    #[serde(skip)]
    pub native_resize_pane: NativeResizePane,
    #[serde(skip)]
    pub translation_resizing: bool,
    #[serde(skip)]
    pub clipboard_width_initialized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            records_browsing: true,
            clipboard_detail_id: None,
            clipboard_detail_translate: false,
            clipboard_detail_derived: false,
            clipboard_detail_modes: VecDeque::new(),
            detail_selection_revision: 0,
            detail_reveal_revision: 0,
            preview_qr_revision: 0,
            records_editor_open: false,
            records_session: 0,
            records_focus: 0,
            standalone_focus: 0,
            records_open: false,
            standalone_translation_visible: false,
            clipboard_visible: false,
            clipboard_detail_visible: false,
            clipboard_detail_side: ClipboardDetailSide::Right,
            translation_pinned: false,
            clipboard_pinned: false,
            clipboard_width: CLIPBOARD_DEFAULT_WIDTH,
            clipboard_detail_width: CLIPBOARD_DETAIL_DEFAULT_WIDTH,
            translation_width: STANDALONE_TRANSLATION_DEFAULT_WIDTH,
            translation_list_width: STANDALONE_TRANSLATION_LIST_DEFAULT_WIDTH,
            translation_detail_width: STANDALONE_TRANSLATION_DETAIL_DEFAULT_WIDTH,
            translation_resize_pane: TranslationResizePane::Detail,
            clipboard_height: CLIPBOARD_DEFAULT_HEIGHT,
            translation_height: STANDALONE_TRANSLATION_DEFAULT_HEIGHT,
            preferred_clipboard_detail_width: None,
            preferred_translation_width: None,
            preferred_clipboard_height: None,
            preferred_translation_height: None,
            clipboard_extent: 0.0,
            right_extent: 0.0,
            motion_revision: 0,
            motion_anchor: None,
            motion_velocity: PanelFrame::default(),
            native_resizing: false,
            native_resize_pane: NativeResizePane::Detail,
            translation_resizing: false,
            clipboard_width_initialized: false,
        }
    }
}

impl WindowState {
    pub fn right_visible(&self) -> bool {
        self.clipboard_visible && self.clipboard_detail_visible
    }

    pub fn any_visible(&self) -> bool {
        self.standalone_translation_visible || self.clipboard_visible
    }

    pub fn right_target_width(&self) -> f64 {
        if self.clipboard_visible && self.clipboard_detail_visible {
            self.clipboard_detail_width
        } else {
            0.0
        }
    }

    pub fn standalone_translation_min_width(&self) -> f64 {
        STANDALONE_TRANSLATION_MIN_WIDTH
    }

    pub fn apply_saved_window_sizes(&mut self, saved: SavedWindowSizes) {
        let apply_preferred =
            |current: &mut f64, preferred: &mut Option<f64>, value: Option<f64>, min: f64| {
                if let Some(value) = value.filter(|v| v.is_finite()) {
                    let clamped = value.clamp(min, WINDOW_SAVED_DIMENSION_MAX).round();
                    *current = clamped;
                    *preferred = Some(clamped);
                }
            };
        if let Some(width) = saved.clipboard_width.filter(|v| v.is_finite()) {
            self.clipboard_width = width
                .clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH)
                .round();
            self.clipboard_width_initialized = true;
        }
        apply_preferred(
            &mut self.clipboard_detail_width,
            &mut self.preferred_clipboard_detail_width,
            saved.clipboard_detail_width,
            CLIPBOARD_DETAIL_MIN_WIDTH,
        );
        apply_preferred(
            &mut self.clipboard_height,
            &mut self.preferred_clipboard_height,
            saved.clipboard_height,
            CLIPBOARD_MIN_HEIGHT,
        );
        if let Some(list_w) = saved.translation_list_width.filter(|v| v.is_finite()) {
            self.translation_list_width = list_w
                .clamp(
                    STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
                    STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
                )
                .round();
        }
        if let Some(detail_w) = saved.translation_detail_width.filter(|v| v.is_finite()) {
            self.translation_detail_width = detail_w
                .clamp(
                    STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH,
                    WINDOW_SAVED_DIMENSION_MAX,
                )
                .round();
        }
        if saved.translation_list_width.is_some() || saved.translation_detail_width.is_some() {
            let total = (self.translation_list_width + self.translation_detail_width)
                .clamp(STANDALONE_TRANSLATION_MIN_WIDTH, WINDOW_SAVED_DIMENSION_MAX)
                .round();
            self.translation_width = total;
            self.preferred_translation_width = Some(total);
        } else if let Some(total) = saved.translation_width.filter(|v| v.is_finite()) {
            let clamped = total
                .clamp(STANDALONE_TRANSLATION_MIN_WIDTH, WINDOW_SAVED_DIMENSION_MAX)
                .round();
            self.translation_list_width = STANDALONE_TRANSLATION_LIST_DEFAULT_WIDTH.min(
                (clamped - STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH)
                    .max(STANDALONE_TRANSLATION_LIST_MIN_WIDTH),
            );
            self.translation_detail_width = (clamped - self.translation_list_width)
                .max(STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH)
                .round();
            self.translation_width = self.translation_list_width + self.translation_detail_width;
            self.preferred_translation_width = Some(self.translation_width);
        }
        apply_preferred(
            &mut self.translation_height,
            &mut self.preferred_translation_height,
            saved.translation_height,
            STANDALONE_TRANSLATION_MIN_HEIGHT,
        );
    }

    /// Updates predicted detail placement while the clipboard list is visible and detail is closed.
    /// Returns `true` only when the placement side actually changes.
    pub fn update_predicted_detail_side(
        &mut self,
        list_left: f64,
        visible_frame: ScreenRect,
    ) -> bool {
        if !self.clipboard_visible
            || self.clipboard_detail_visible
            || self.right_extent > 0.5
            || self.motion_anchor.is_some()
        {
            return false;
        }
        let next = compute_clipboard_detail_side(
            list_left,
            self.clipboard_width,
            self.desired_clipboard_detail_width(),
            visible_frame,
        );
        if self.clipboard_detail_side == next {
            return false;
        }
        self.clipboard_detail_side = next;
        true
    }

    pub fn clipboard_target_height(&self) -> f64 {
        self.preferred_clipboard_height
            .unwrap_or(self.clipboard_height)
    }

    pub fn clipboard_min_height(&self) -> f64 {
        CLIPBOARD_MIN_HEIGHT
    }

    pub fn translation_target_height(&self) -> f64 {
        self.preferred_translation_height
            .unwrap_or(self.translation_height)
    }

    pub fn translation_min_height(&self) -> f64 {
        STANDALONE_TRANSLATION_MIN_HEIGHT
    }

    pub fn desired_clipboard_detail_width(&self) -> f64 {
        self.preferred_clipboard_detail_width
            .unwrap_or(self.clipboard_detail_width)
            .max(CLIPBOARD_DETAIL_MIN_WIDTH)
    }

    pub fn resize_clipboard_height(&mut self, visible_height: f64) {
        if !visible_height.is_finite() || visible_height <= 0.0 || !self.clipboard_visible {
            return;
        }
        let next = visible_height.max(CLIPBOARD_MIN_HEIGHT);
        self.clipboard_height = next;
        self.preferred_clipboard_height = Some(next);
    }

    pub fn resize_translation_size(&mut self, visible_width: f64, visible_height: f64) {
        let pane = self.translation_resize_pane;
        self.resize_translation_size_for_pane(visible_width, visible_height, pane);
    }

    pub fn resize_translation_size_for_pane(
        &mut self,
        visible_width: f64,
        visible_height: f64,
        pane: TranslationResizePane,
    ) {
        if visible_width.is_finite() && visible_width > 0.0 {
            match pane {
                TranslationResizePane::List => {
                    let next_list = (visible_width - self.translation_detail_width)
                        .clamp(
                            STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
                            STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
                        )
                        .round();
                    self.translation_list_width = next_list;
                }
                TranslationResizePane::Detail => {
                    let next_detail = (visible_width - self.translation_list_width)
                        .max(STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH)
                        .round();
                    self.translation_detail_width = next_detail;
                }
            }
            let next_w = self.translation_list_width + self.translation_detail_width;
            self.translation_width = next_w;
            self.preferred_translation_width = Some(next_w);
        }
        if visible_height.is_finite() && visible_height > 0.0 {
            let next_h = visible_height.max(STANDALONE_TRANSLATION_MIN_HEIGHT);
            self.translation_height = next_h;
            self.preferred_translation_height = Some(next_h);
        }
    }

    pub fn right_min_width(&self) -> f64 {
        if self.clipboard_visible && self.clipboard_detail_visible {
            CLIPBOARD_DETAIL_MIN_WIDTH
        } else {
            0.0
        }
    }

    pub fn summon_standalone_translation(&mut self) {
        self.standalone_translation_visible = true;
        self.standalone_focus += 1;
    }

    pub fn show_clipboard(&mut self) {
        let was_clipboard = self.clipboard_visible;
        self.clipboard_visible = true;
        self.records_browsing = true;
        if !was_clipboard {
            self.reset_clipboard_detail_modes();
            self.set_clipboard_detail_visible(false);
            self.select_clipboard_detail(None);
        }
    }

    pub fn hide_standalone_translation(&mut self) -> bool {
        let was = self.standalone_translation_visible;
        self.standalone_translation_visible = false;
        was
    }

    pub fn hide_clipboard(&mut self) -> bool {
        let was = self.clipboard_visible;
        self.clipboard_visible = false;
        self.reset_clipboard_detail_modes();
        self.set_clipboard_detail_visible(false);
        was
    }

    pub fn invalidate_preview_qr(&mut self) -> u64 {
        self.preview_qr_revision = self.preview_qr_revision.wrapping_add(1);
        self.preview_qr_revision
    }

    pub fn has_clipboard_detail_mode(&self) -> bool {
        self.clipboard_detail_visible && self.clipboard_detail_translate
    }

    fn remember_clipboard_detail_mode(&mut self, record_id: String, mode: ClipboardDetailMode) {
        self.clipboard_detail_modes
            .retain(|(stored, _)| stored != &record_id);
        while self.clipboard_detail_modes.len() >= CLIPBOARD_DETAIL_MODE_LIMIT {
            self.clipboard_detail_modes.pop_front();
        }
        self.clipboard_detail_modes.push_back((record_id, mode));
    }

    pub fn reset_clipboard_detail_modes(&mut self) {
        self.clipboard_detail_modes.clear();
        self.clipboard_detail_translate = false;
        self.clipboard_detail_derived = false;
    }

    pub fn set_clipboard_detail_derived(&mut self, active: bool) -> bool {
        let next = active
            && self.clipboard_visible
            && self.clipboard_detail_visible
            && !self.clipboard_detail_translate
            && self.clipboard_detail_id.is_some();
        if self.clipboard_detail_derived == next {
            return false;
        }
        self.clipboard_detail_derived = next;
        true
    }

    pub fn forget_clipboard_detail_mode(&mut self, record_id: &str) -> (bool, bool) {
        self.clipboard_detail_modes
            .retain(|(stored, _)| stored != record_id);
        if self.clipboard_detail_id.as_deref() == Some(record_id) {
            let exited_translate = self.clipboard_detail_translate;
            self.clipboard_detail_translate = false;
            (exited_translate, exited_translate)
        } else {
            (false, false)
        }
    }

    pub fn forget_clipboard_detail_translate_modes(
        &mut self,
        record_ids: &[String],
    ) -> (bool, bool) {
        self.clipboard_detail_modes.retain(|(stored, mode)| {
            !(*mode == ClipboardDetailMode::Translate && record_ids.iter().any(|id| id == stored))
        });
        if self.clipboard_detail_translate
            && self
                .clipboard_detail_id
                .as_deref()
                .is_some_and(|active| record_ids.iter().any(|id| id == active))
        {
            self.clipboard_detail_translate = false;
            (true, true)
        } else {
            (false, false)
        }
    }

    pub fn clear_clipboard_detail_modes(&mut self) -> bool {
        let exited_translate = self.clipboard_detail_translate;
        if let Some(record_id) = self.clipboard_detail_id.clone() {
            self.clipboard_detail_modes
                .retain(|(stored, _)| stored != &record_id);
        }
        self.clipboard_detail_translate = false;
        exited_translate
    }

    pub fn select_clipboard_detail(&mut self, id: Option<String>) {
        if self.clipboard_detail_id != id {
            self.clipboard_detail_id = id;
            self.reset_clipboard_detail_modes();
            self.detail_selection_revision = self.detail_selection_revision.wrapping_add(1);
            self.invalidate_preview_qr();
        }
    }

    fn set_clipboard_detail_visible(&mut self, visible: bool) {
        if self.clipboard_detail_visible != visible {
            self.clipboard_detail_visible = visible;
            if !visible {
                self.reset_clipboard_detail_modes();
            }
            self.detail_selection_revision = self.detail_selection_revision.wrapping_add(1);
            self.invalidate_preview_qr();
        }
    }

    pub fn toggle_clipboard_details(&mut self) {
        if !self.clipboard_visible {
            return;
        }
        self.records_browsing = true;
        self.set_clipboard_detail_visible(!self.clipboard_detail_visible);
        if self.clipboard_detail_visible {
            self.clipboard_detail_width =
                self.clipboard_detail_width.max(CLIPBOARD_DETAIL_MIN_WIDTH);
        }
    }

    pub fn preview_clipboard_record(&mut self, record_id: String) {
        if !self.clipboard_visible {
            return;
        }
        if !self.clipboard_detail_visible || self.clipboard_detail_id.as_ref() == Some(&record_id) {
            self.toggle_clipboard_details();
        }
        self.records_browsing = true;
        self.select_clipboard_detail(Some(record_id));
    }

    pub fn open_clipboard_translation(&mut self, record_id: String) {
        self.clipboard_visible = true;
        self.records_browsing = true;
        self.select_clipboard_detail(Some(record_id.clone()));
        self.set_clipboard_detail_visible(true);
        self.clipboard_detail_width = self.clipboard_detail_width.max(CLIPBOARD_DETAIL_MIN_WIDTH);
        self.clipboard_detail_derived = false;
        self.remember_clipboard_detail_mode(record_id, ClipboardDetailMode::Translate);
        self.clipboard_detail_translate = true;
    }

    pub fn close_clipboard_translation(&mut self) {
        if let Some(record_id) = self.clipboard_detail_id.as_deref() {
            self.clipboard_detail_modes.retain(|(stored, mode)| {
                !(stored == record_id && *mode == ClipboardDetailMode::Translate)
            });
        }
        self.clipboard_detail_translate = false;
    }

    pub fn sync_records_session(&mut self) -> bool {
        let open = self.clipboard_visible;
        let ended = self.records_open && !open;
        if ended {
            self.records_session += 1;
            self.records_browsing = true;
            self.records_editor_open = false;
            self.reset_clipboard_detail_modes();
            self.select_clipboard_detail(None);
            self.set_clipboard_detail_visible(false);
        }
        self.records_open = open;
        ended
    }

    pub fn blur(&mut self) {
        if self.standalone_translation_visible {
            self.standalone_translation_visible &= self.translation_pinned;
        }
        if self.clipboard_visible && !self.clipboard_pinned {
            self.clipboard_visible = false;
            self.reset_clipboard_detail_modes();
            self.set_clipboard_detail_visible(false);
        }
    }

    pub fn dismiss(&mut self) {
        self.standalone_translation_visible = false;
        self.clipboard_visible = false;
        self.reset_clipboard_detail_modes();
        self.set_clipboard_detail_visible(false);
    }

    pub fn clamp_clipboard_detail_to_available(&mut self, max_total_width: f64) {
        if !max_total_width.is_finite()
            || max_total_width <= 0.0
            || !self.clipboard_visible
            || !self.clipboard_detail_visible
        {
            return;
        }
        let available_detail = (max_total_width - self.clipboard_width).max(0.0);
        let desired = self
            .preferred_clipboard_detail_width
            .unwrap_or(self.clipboard_detail_width)
            .max(CLIPBOARD_DETAIL_MIN_WIDTH);
        if self.preferred_clipboard_detail_width.is_none() && desired > available_detail {
            self.preferred_clipboard_detail_width = Some(desired);
        }
        self.clipboard_detail_width = desired
            .min(available_detail)
            .max(CLIPBOARD_DETAIL_MIN_WIDTH)
            .round();
    }

    pub fn clamp_standalone_translation_to_available(&mut self, max_total_width: f64) {
        if !max_total_width.is_finite() || max_total_width <= 0.0 {
            return;
        }
        let min_width = self.standalone_translation_min_width();
        let desired = self
            .preferred_translation_width
            .unwrap_or(self.translation_width)
            .max(min_width);
        if self.preferred_translation_width.is_none() && desired > max_total_width {
            self.preferred_translation_width = Some(desired);
        }
        let target_total = desired.min(max_total_width).max(min_width).round();
        let max_list_for_target = (target_total - STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH)
            .clamp(
                STANDALONE_TRANSLATION_LIST_MIN_WIDTH,
                STANDALONE_TRANSLATION_LIST_MAX_WIDTH,
            )
            .round();
        self.translation_list_width = self
            .translation_list_width
            .clamp(STANDALONE_TRANSLATION_LIST_MIN_WIDTH, max_list_for_target)
            .round();
        self.translation_detail_width = (target_total - self.translation_list_width)
            .max(STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH)
            .round();
        self.translation_width = self.translation_list_width + self.translation_detail_width;
    }

    pub fn resize_clipboard_width(&mut self, visible_width: f64) {
        let pane = self.native_resize_pane;
        self.resize_clipboard_width_for_pane(visible_width, pane);
    }

    pub fn resize_clipboard_width_for_pane(&mut self, visible_width: f64, pane: NativeResizePane) {
        if !visible_width.is_finite() || visible_width <= 0.0 || !self.clipboard_visible {
            return;
        }
        if !self.clipboard_detail_visible {
            self.clipboard_width = visible_width.clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH);
            self.clipboard_extent = self.clipboard_width;
            return;
        }
        match pane {
            NativeResizePane::Clipboard => {
                let next = (visible_width - self.clipboard_detail_width)
                    .clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH);
                self.clipboard_width = next;
                self.clipboard_extent = next;
                self.right_extent = self.clipboard_detail_width;
            }
            NativeResizePane::Detail => {
                let next = (visible_width - self.clipboard_width).max(CLIPBOARD_DETAIL_MIN_WIDTH);
                self.clipboard_detail_width = next;
                self.preferred_clipboard_detail_width = Some(next);
                self.right_extent = self.right_target_width();
            }
        }
    }

    /// Splits the current combined two-pane width between the clipboard list and detail pane
    /// without changing the overall window width.
    pub fn split_clipboard_width(&mut self, target_list_width: f64) {
        if !target_list_width.is_finite() || !self.clipboard_visible {
            return;
        }
        if !self.clipboard_detail_visible {
            let next = target_list_width
                .clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH)
                .round();
            self.clipboard_width = next;
            self.clipboard_extent = next;
            return;
        }
        let total = self.clipboard_width + self.clipboard_detail_width;
        let max_list =
            (total - CLIPBOARD_DETAIL_MIN_WIDTH).clamp(CLIPBOARD_MIN_WIDTH, CLIPBOARD_MAX_WIDTH);
        let next_list = target_list_width
            .clamp(CLIPBOARD_MIN_WIDTH, max_list)
            .round();
        let next_detail = (total - next_list).max(CLIPBOARD_DETAIL_MIN_WIDTH).round();
        self.clipboard_width = next_list;
        self.clipboard_extent = next_list;
        self.clipboard_detail_width = next_detail;
        self.preferred_clipboard_detail_width = Some(next_detail);
        self.right_extent = next_detail;
    }
}

/// Aligns clipboard detail expand/collapse duration with Maccy 2.8.0 (`SlideoutController.animationDuration`).
pub const DETAIL_ANIMATION_DURATION_SECS: f64 = 0.25;

/// Evaluates the standard `ease-in-out` cubic Bézier `(0.42, 0.0, 0.58, 1.0)`
/// (matching `CAMediaTimingFunction(name: .easeInEaseOut)`), returning `(value, d_value/d_progress)`.
pub fn ease_in_out_bezier(progress: f64) -> (f64, f64) {
    if progress.is_nan() {
        return (0.0, 0.0);
    }
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.0 {
        return (0.0, 0.0);
    }
    if p >= 1.0 {
        return (1.0, 0.0);
    }
    // x(u) = ((0.52 * u - 0.78) * u + 1.26) * u is strictly monotonic with x'(u) >= 0.87.
    let mut u = p;
    for _ in 0..6 {
        let x = ((0.52 * u - 0.78) * u + 1.26) * u;
        let dx = (1.56 * u - 1.56) * u + 1.26;
        let err = x - p;
        if err.abs() < 1e-13 {
            break;
        }
        u = (u - err / dx).clamp(0.0, 1.0);
    }
    let y = u * u * (3.0 - 2.0 * u);
    let dy = 6.0 * u * (1.0 - u);
    let dx = (1.56 * u - 1.56) * u + 1.26;
    (y, dy / dx)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PanelFrame {
    pub left: f64,
    pub clipboard: f64,
    pub right: f64,
}

impl PanelFrame {
    pub fn spring(self, target: Self, velocity: Self, elapsed: f64) -> (Self, Self) {
        self.spring_for_side(target, velocity, elapsed, false)
    }

    pub fn spring_for_side(
        self,
        target: Self,
        velocity: Self,
        elapsed: f64,
        left_detail: bool,
    ) -> (Self, Self) {
        let sample_spring = |start: f64, end: f64, speed: f64| {
            let delta = start - end;
            let decay = (-32.0 * elapsed).exp();
            let coefficient = speed + 32.0 * delta;
            (
                end + (delta + coefficient * elapsed) * decay,
                (speed - 32.0 * coefficient * elapsed) * decay,
            )
        };
        let duration = DETAIL_ANIMATION_DURATION_SECS;
        let progress = (elapsed / duration).clamp(0.0, 1.0);
        let (eased, eased_deriv) = ease_in_out_bezier(progress);
        let carry = progress * (1.0 - progress).powi(2);
        let carry_deriv = 1.0 - 4.0 * progress + 3.0 * progress * progress;
        let sample_ease_in_out = |start: f64, end: f64, speed: f64| {
            if progress >= 1.0 {
                (end, 0.0)
            } else {
                let delta = end - start;
                (
                    start + delta * eased + speed * duration * carry,
                    delta * eased_deriv / duration + speed * carry_deriv,
                )
            }
        };
        let detail_only =
            (self.clipboard - target.clipboard).abs() < 0.5 && velocity.clipboard.abs() < 0.5;
        let (clipboard, clipboard_speed) =
            sample_spring(self.clipboard, target.clipboard, velocity.clipboard);
        let (right, right_speed) = sample_ease_in_out(self.right, target.right, velocity.right);
        let sample_anchor = |start: f64, end: f64, speed: f64| {
            if detail_only {
                sample_ease_in_out(start, end, speed)
            } else {
                sample_spring(start, end, speed)
            }
        };
        let (frame, speed) = if left_detail {
            // Anchor the list's right edge (left + right + clipboard) so the list never jitters
            // while the detail pane expands or collapses to the left.
            let (anchor, anchor_speed) = sample_anchor(
                self.left + self.right + self.clipboard,
                target.left + target.right + target.clipboard,
                velocity.left + velocity.right + velocity.clipboard,
            );
            (
                Self {
                    left: anchor - right - clipboard,
                    clipboard,
                    right,
                },
                Self {
                    left: anchor_speed - right_speed - clipboard_speed,
                    clipboard: clipboard_speed,
                    right: right_speed,
                },
            )
        } else {
            let (anchor, anchor_speed) = sample_anchor(
                self.left + self.clipboard,
                target.left + target.clipboard,
                velocity.left + velocity.clipboard,
            );
            (
                Self {
                    left: anchor - clipboard,
                    clipboard,
                    right,
                },
                Self {
                    left: anchor_speed - clipboard_speed,
                    clipboard: clipboard_speed,
                    right: right_speed,
                },
            )
        };
        if frame.settled(target, speed) {
            (target, Self::default())
        } else {
            (frame, speed)
        }
    }

    pub fn settled(self, target: Self, velocity: Self) -> bool {
        (self.left - target.left).abs() < 0.25
            && (self.clipboard - target.clipboard).abs() < 0.25
            && (self.right - target.right).abs() < 0.25
            && velocity.left.abs() < 8.0
            && velocity.clipboard.abs() < 8.0
            && velocity.right.abs() < 8.0
    }
}

pub fn sample(id: &str) -> Option<&'static str> {
    match id {
        "welcome" => Some("Hello from Nami — synthetic clipboard sample."),
        "multiline" => Some("第一行 / First line\n\n第三行 / Third line\n"),
        "unicode" => Some("中文、English、emoji 🌊 — 100%_literal"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationResult {
    pub status: &'static str,
    pub copy_status: &'static str,
    pub code: Option<&'static str>,
}

impl OperationResult {
    pub fn failed(code: &'static str, version: Option<i64>, current: i64) -> Self {
        Self {
            status: "failed",
            copy_status: match version {
                None => "not_written",
                Some(value) if value == current => "current",
                Some(_) => "superseded",
            },
            code: Some(code),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_detail_translate_shares_detail_pane_and_is_mutually_exclusive_with_ocr() {
        let mut state = WindowState::default();
        state.show_clipboard();
        assert!(state.clipboard_visible);
        assert!(!state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
        assert_eq!(state.right_target_width(), 0.0);

        // Open translation directly from list-only: expands detail pane into translate mode
        state.open_clipboard_translation("rec-1".into());
        assert!(state.clipboard_visible);
        assert!(state.clipboard_detail_visible);
        assert!(state.clipboard_detail_translate);
        assert_eq!(state.clipboard_detail_id.as_deref(), Some("rec-1"));
        assert_eq!(state.right_target_width(), CLIPBOARD_DETAIL_DEFAULT_WIDTH);

        // Closing translation returns to normal detail preview while keeping detail open
        state.close_clipboard_translation();
        assert!(state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
        assert_eq!(state.clipboard_detail_id.as_deref(), Some("rec-1"));
        assert_eq!(state.right_target_width(), CLIPBOARD_DETAIL_DEFAULT_WIDTH);

        // Navigating to another record exits translate mode and returning to img-1 starts in the default raw view.
        state.open_clipboard_translation("img-1".into());
        assert!(state.clipboard_detail_translate);
        state.select_clipboard_detail(Some("rec-2".into()));
        assert!(state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
        assert_eq!(state.clipboard_detail_id.as_deref(), Some("rec-2"));
        state.select_clipboard_detail(Some("img-1".into()));
        assert!(!state.clipboard_detail_translate);

        // Collapsing detail resets translate mode so re-expanding starts in the default raw view.
        state.open_clipboard_translation("rec-2".into());
        state.toggle_clipboard_details();
        assert!(!state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
        assert_eq!(state.right_target_width(), 0.0);
        state.toggle_clipboard_details();
        assert!(state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
    }

    #[test]
    fn standalone_translation_and_clipboard_have_independent_pins_and_blur() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.open_clipboard_translation("rec-1".into());
        state.clipboard_pinned = true;
        state.translation_pinned = false;
        state.blur();
        assert!(
            state.clipboard_visible
                && state.clipboard_detail_visible
                && state.clipboard_detail_translate,
            "pinned clipboard keeps list and detail translation on blur"
        );

        state.clipboard_pinned = false;
        state.blur();
        assert!(!state.any_visible());
        assert!(!state.clipboard_detail_translate);

        state.summon_standalone_translation();
        state.translation_pinned = true;
        state.blur();
        assert!(state.standalone_translation_visible);

        state.translation_pinned = false;
        state.blur();
        assert!(!state.standalone_translation_visible);
    }

    #[test]
    fn keyboard_preview_toggles_the_same_item_and_selects_another_without_closing() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.preview_clipboard_record("first".into());
        assert!(state.clipboard_detail_visible && state.records_browsing);
        state.preview_clipboard_record("second".into());
        assert!(state.clipboard_detail_visible);
        assert_eq!(state.clipboard_detail_id.as_deref(), Some("second"));
        state.preview_clipboard_record("second".into());
        assert!(!state.clipboard_detail_visible);
    }

    #[test]
    fn clamp_right_panes_fits_detail_pane_within_narrow_screen() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.clipboard_detail_width = 700.0;
        state.open_clipboard_translation("rec-1".into());
        state.clamp_clipboard_detail_to_available(900.0);
        assert!(
            state.clipboard_width + state.right_target_width() <= 900.0 + 1.0,
            "total {} exceeds 900",
            state.clipboard_width + state.right_target_width()
        );
        assert!(state.clipboard_detail_width >= CLIPBOARD_DETAIL_MIN_WIDTH);
    }

    #[test]
    fn clamp_right_panes_clamps_standalone_translation_width_to_available() {
        let mut state = WindowState::default();
        state.summon_standalone_translation();
        state.translation_width = 1600.0;
        state.clamp_standalone_translation_to_available(1100.0);
        assert_eq!(state.translation_width, 1100.0);
        state.clamp_standalone_translation_to_available(400.0);
        assert_eq!(
            state.translation_width,
            state.standalone_translation_min_width()
        );
    }

    #[test]
    fn standalone_translation_and_clipboard_coexist_with_independent_lifecycle_and_sizes() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.open_clipboard_translation("rec-1".into());
        state.summon_standalone_translation();
        assert!(
            state.clipboard_visible
                && state.clipboard_detail_visible
                && state.clipboard_detail_translate
                && state.standalone_translation_visible,
            "summoning standalone translation must not hide clipboard or its detail pane"
        );

        assert_eq!(
            state.translation_target_height(),
            STANDALONE_TRANSLATION_DEFAULT_HEIGHT
        );
        assert_eq!(
            state.translation_min_height(),
            STANDALONE_TRANSLATION_MIN_HEIGHT
        );
        assert_eq!(state.clipboard_target_height(), CLIPBOARD_DEFAULT_HEIGHT);
        assert_eq!(state.clipboard_min_height(), CLIPBOARD_MIN_HEIGHT);

        state.resize_translation_size(820.0, 520.0);
        assert_eq!(state.translation_width, 820.0);
        assert_eq!(state.translation_height, 520.0);
        state.resize_translation_size(820.0, 240.0);
        assert_eq!(state.translation_height, 240.0);
        state.resize_translation_size(300.0, 200.0);
        assert_eq!(
            state.translation_width,
            STANDALONE_TRANSLATION_LIST_DEFAULT_WIDTH + STANDALONE_TRANSLATION_DETAIL_MIN_WIDTH
        );
        assert_eq!(state.translation_height, STANDALONE_TRANSLATION_MIN_HEIGHT);
        assert_eq!(STANDALONE_TRANSLATION_MIN_HEIGHT, 220.0);
        state.resize_translation_size_for_pane(300.0, 200.0, TranslationResizePane::List);
        assert_eq!(state.translation_width, STANDALONE_TRANSLATION_MIN_WIDTH);
        assert_eq!(state.translation_height, STANDALONE_TRANSLATION_MIN_HEIGHT);

        state.resize_clipboard_height(700.0);
        assert_eq!(state.clipboard_height, 700.0);
        assert_eq!(
            state.translation_target_height(),
            STANDALONE_TRANSLATION_MIN_HEIGHT
        );

        // App-level blur hides only unpinned windows when both are visible.
        state.clipboard_pinned = true;
        state.translation_pinned = false;
        state.blur();
        assert!(state.clipboard_visible && state.clipboard_detail_visible);
        assert!(!state.standalone_translation_visible);

        // Re-summoning translation and hiding clipboard leaves translation untouched.
        state.summon_standalone_translation();
        assert!(state.hide_clipboard());
        assert!(!state.clipboard_visible && !state.clipboard_detail_visible);
        assert!(state.standalone_translation_visible);

        // Hiding standalone translation leaves clipboard untouched.
        state.show_clipboard();
        assert!(state.hide_standalone_translation());
        assert!(!state.standalone_translation_visible);
        assert!(state.clipboard_visible);
    }

    #[test]
    fn session_ends_when_clipboard_closes_and_resets_detail_modes() {
        let mut state = WindowState::default();
        state.show_clipboard();
        assert!(!state.sync_records_session());
        state.open_clipboard_translation("rec-1".into());
        state.dismiss();
        assert!(state.sync_records_session());
        assert_eq!(state.records_session, 1);
        assert!(state.clipboard_detail_id.is_none());
        assert!(!state.clipboard_detail_visible);
        assert!(!state.clipboard_detail_translate);
    }

    #[test]
    fn details_open_and_close_have_mirrored_motion_and_finish_in_250ms() {
        // Verify cubic-bezier(0.42, 0, 0.58, 1) checkpoints, symmetry, and NaN/clamping guards.
        assert_eq!(ease_in_out_bezier(f64::NAN), (0.0, 0.0));
        assert_eq!(ease_in_out_bezier(-0.5), (0.0, 0.0));
        assert_eq!(ease_in_out_bezier(0.0), (0.0, 0.0));
        assert_eq!(ease_in_out_bezier(1.0), (1.0, 0.0));
        assert_eq!(ease_in_out_bezier(1.5), (1.0, 0.0));
        assert!((ease_in_out_bezier(0.5).0 - 0.5).abs() < 1e-12);
        assert!((ease_in_out_bezier(0.25).0 - 0.129_161_76).abs() < 1e-5);
        assert!((ease_in_out_bezier(0.75).0 - (1.0 - ease_in_out_bezier(0.25).0)).abs() < 1e-12);

        for width in [440.0, 480.0, 920.0] {
            let closed = PanelFrame {
                left: 100.0,
                clipboard: 360.0,
                right: 0.0,
            };
            let open = PanelFrame {
                right: width,
                ..closed
            };
            for tick in 0..=25 {
                let elapsed = tick as f64 / 100.0;
                let opening = closed.spring(open, PanelFrame::default(), elapsed).0;
                let closing = open
                    .spring(
                        closed,
                        PanelFrame::default(),
                        DETAIL_ANIMATION_DURATION_SECS - elapsed,
                    )
                    .0;
                assert!(
                    (opening.right - closing.right).abs() < 1e-8,
                    "width={width}, elapsed={elapsed}: open={}, close={}",
                    opening.right,
                    closing.right
                );
            }
            assert_eq!(
                closed
                    .spring(open, PanelFrame::default(), DETAIL_ANIMATION_DURATION_SECS)
                    .0
                    .right,
                width
            );
            assert_eq!(
                open.spring(
                    closed,
                    PanelFrame::default(),
                    DETAIL_ANIMATION_DURATION_SECS
                )
                .0
                .right,
                0.0
            );
        }
    }

    #[test]
    fn details_reversal_preserves_position_and_velocity_then_finishes_in_250ms() {
        let closed = PanelFrame {
            left: 100.0,
            clipboard: 360.0,
            right: 0.0,
        };
        let open = PanelFrame {
            right: 480.0,
            ..closed
        };
        for elapsed in [0.04, 0.125, 0.21] {
            let (frame, velocity) = closed.spring(open, PanelFrame::default(), elapsed);
            let (reversed, speed) = frame.spring(closed, velocity, 0.0);
            assert_eq!(reversed.right, frame.right);
            assert_eq!(speed.right, velocity.right);
            let next = frame.spring(closed, velocity, 1e-8).0;
            assert!(
                ((next.right - frame.right) / 1e-8 - velocity.right).abs() < 0.05,
                "C1 derivative mismatch at elapsed={elapsed}"
            );
            let (finished, final_speed) =
                frame.spring(closed, velocity, DETAIL_ANIMATION_DURATION_SECS);
            assert_eq!(finished.right, 0.0);
            assert_eq!(final_speed.right, 0.0);
        }
    }

    #[test]
    fn window_position_center_mouse_cursor_and_last_position() {
        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let anchor = PlacementAnchor {
            visible_frame: screen,
            mouse: Some(ScreenPoint { x: 500.0, y: 600.0 }),
            caret: Some(ScreenRect {
                x: 400.0,
                y: 700.0,
                width: 2.0,
                height: 20.0,
            }),
        };
        assert_eq!(
            compute_window_origin(WindowPositionMode::LastPosition, 400.0, 500.0, anchor),
            None
        );
        assert_eq!(
            compute_window_origin(WindowPositionMode::Center, 400.0, 500.0, anchor),
            Some(ScreenPoint { x: 520.0, y: 200.0 })
        );
        assert_eq!(
            compute_window_origin(WindowPositionMode::Mouse, 400.0, 500.0, anchor),
            Some(ScreenPoint { x: 476.0, y: 116.0 })
        );
        assert_eq!(
            compute_window_origin(WindowPositionMode::Cursor, 400.0, 500.0, anchor),
            Some(ScreenPoint { x: 400.0, y: 192.0 })
        );
    }

    #[test]
    fn window_position_mode_parse_with_default_and_independent_memory() {
        assert_eq!(
            WindowPositionMode::parse_with_default(None, WindowPositionMode::Center),
            WindowPositionMode::Center
        );
        assert_eq!(
            WindowPositionMode::parse_with_default(Some("invalid"), WindowPositionMode::Center),
            WindowPositionMode::Center
        );
        assert_eq!(
            WindowPositionMode::parse_with_default(Some("mouse"), WindowPositionMode::Center),
            WindowPositionMode::Mouse
        );

        let mut memory = WindowPositionMemory::default();
        assert_eq!(memory.origin(WindowKind::Clipboard), None);
        assert_eq!(memory.origin(WindowKind::Translation), None);

        memory.record_origin(WindowKind::Clipboard, ScreenPoint { x: 120.4, y: 310.6 });
        memory.record_origin(WindowKind::Translation, ScreenPoint { x: 840.2, y: 205.8 });
        // Recording one kind does not overwrite the other, and non-finite coordinates are ignored.
        memory.record_origin(
            WindowKind::Clipboard,
            ScreenPoint {
                x: f64::NAN,
                y: 10.0,
            },
        );
        assert_eq!(
            memory.origin(WindowKind::Clipboard),
            Some(ScreenPoint { x: 120.0, y: 311.0 })
        );
        assert_eq!(
            memory.origin(WindowKind::Translation),
            Some(ScreenPoint { x: 840.0, y: 206.0 })
        );

        let primary = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        // LastPosition with saved origin restores and clamps inside the target screen.
        assert_eq!(
            resolve_window_origin(
                WindowPositionMode::LastPosition,
                400.0,
                500.0,
                None,
                Some(ScreenPoint {
                    x: 1300.0,
                    y: -50.0
                }),
                Some(primary),
                Some(primary),
            ),
            Some(ScreenPoint { x: 1040.0, y: 0.0 })
        );
        // LastPosition without a saved origin yet falls back to centering.
        assert_eq!(
            resolve_window_origin(
                WindowPositionMode::LastPosition,
                400.0,
                500.0,
                None,
                None,
                None,
                Some(primary),
            ),
            Some(ScreenPoint { x: 520.0, y: 200.0 })
        );
    }

    #[test]
    fn clipboard_detail_modes_reset_on_record_switch_and_detail_collapse() {
        let mut state = WindowState::default();
        state.show_clipboard();
        assert!(!state.sync_records_session());
        state.preview_clipboard_record("rec-1".into());
        assert!(!state.has_clipboard_detail_mode());
        assert!(!state.clipboard_detail_derived);

        // Derived view flag toggles only while detail is open and not translating.
        assert!(state.set_clipboard_detail_derived(true));
        assert!(state.clipboard_detail_derived);

        // Switching records resets derived view and translate mode cleanly (never auto-restores).
        state.select_clipboard_detail(Some("rec-2".into()));
        assert!(!state.clipboard_detail_derived);
        assert!(!state.clipboard_detail_translate);

        // Entering translate mode clears derived flag and marks translate active.
        state.open_clipboard_translation("rec-1".into());
        assert!(state.clipboard_detail_translate);
        assert!(!state.clipboard_detail_derived);
        assert!(state.has_clipboard_detail_mode());
        assert!(!state.set_clipboard_detail_derived(true));

        // Switching away and returning resets to default raw view.
        state.select_clipboard_detail(Some("rec-2".into()));
        assert!(!state.clipboard_detail_translate);
        state.select_clipboard_detail(Some("rec-1".into()));
        assert!(!state.clipboard_detail_translate);

        // Collapsing detail clears active translate/derived mode as well.
        state.open_clipboard_translation("rec-1".into());
        state.toggle_clipboard_details();
        assert!(!state.clipboard_detail_visible && !state.clipboard_detail_translate);
        state.toggle_clipboard_details();
        assert!(state.clipboard_detail_visible && !state.clipboard_detail_translate);

        // Explicit clear and selective forget still clear active translate cleanly.
        state.open_clipboard_translation("rec-2".into());
        assert!(state.clear_clipboard_detail_modes());
        assert!(state.clipboard_detail_visible && !state.has_clipboard_detail_mode());

        state.open_clipboard_translation("rec-4".into());
        let (changed, exited) = state.forget_clipboard_detail_translate_modes(&["rec-4".into()]);
        assert!(changed && exited);
        assert!(!state.clipboard_detail_translate);

        // Hiding clipboard clears every active mode.
        state.open_clipboard_translation("rec-5".into());
        state.dismiss();
        assert!(state.sync_records_session());
        state.show_clipboard();
        state.preview_clipboard_record("rec-5".into());
        assert!(!state.has_clipboard_detail_mode());
        assert!(!state.clipboard_detail_derived);
    }

    #[test]
    fn appearance_mode_parses_known_values_and_defaults_to_system() {
        assert_eq!(AppearanceMode::default(), AppearanceMode::System);
        assert_eq!(AppearanceMode::parse(None), AppearanceMode::System);
        assert_eq!(
            AppearanceMode::parse(Some("system")),
            AppearanceMode::System
        );
        assert_eq!(AppearanceMode::parse(Some("light")), AppearanceMode::Light);
        assert_eq!(AppearanceMode::parse(Some("dark")), AppearanceMode::Dark);
        assert_eq!(
            AppearanceMode::parse(Some("invalid")),
            AppearanceMode::System
        );
        assert_eq!(AppearanceMode::System.as_str(), "system");
        assert_eq!(AppearanceMode::Light.as_str(), "light");
        assert_eq!(AppearanceMode::Dark.as_str(), "dark");
    }

    #[test]
    fn menu_bar_icon_parses_legacy_and_icon_values() {
        assert_eq!(MenuBarIcon::default(), MenuBarIcon::Hidden);
        assert_eq!(MenuBarIcon::parse(None), MenuBarIcon::Hidden);
        assert_eq!(MenuBarIcon::parse(Some("true")), MenuBarIcon::Default);
        assert_eq!(MenuBarIcon::parse(Some("default")), MenuBarIcon::Default);
        assert_eq!(MenuBarIcon::parse(Some("invalid")), MenuBarIcon::Hidden);
        assert_eq!(MenuBarIcon::parse(Some("false")), MenuBarIcon::Hidden);
        assert_eq!(MenuBarIcon::parse(Some("hidden")), MenuBarIcon::Hidden);
        assert_eq!(MenuBarIcon::parse(Some("shell")), MenuBarIcon::Default);
        assert_eq!(MenuBarIcon::parse(Some("fin")), MenuBarIcon::Default);
        assert_eq!(MenuBarIcon::Hidden.as_str(), "hidden");
        assert_eq!(MenuBarIcon::Default.as_str(), "default");
        assert!(!MenuBarIcon::Hidden.is_visible());
        assert!(MenuBarIcon::Default.is_visible());
        assert_eq!(
            serde_json::to_string(&MenuBarIcon::Hidden).unwrap(),
            "\"hidden\""
        );
        assert_eq!(
            serde_json::to_string(&MenuBarIcon::Default).unwrap(),
            "\"default\""
        );
        assert_eq!(
            serde_json::from_str::<MenuBarIcon>("\"hidden\"").unwrap(),
            MenuBarIcon::Hidden
        );
        assert_eq!(
            serde_json::from_str::<MenuBarIcon>("\"default\"").unwrap(),
            MenuBarIcon::Default
        );
        assert!(serde_json::from_str::<MenuBarIcon>("\"shell\"").is_err());
        assert!(serde_json::from_str::<MenuBarIcon>("\"fin\"").is_err());
    }

    #[test]
    fn summon_standalone_translation_increments_focus_counter_even_when_visible() {
        let mut state = WindowState::default();
        assert_eq!(state.standalone_focus, 0);
        state.summon_standalone_translation();
        assert!(state.standalone_translation_visible);
        assert_eq!(state.standalone_focus, 1);
        state.summon_standalone_translation();
        assert_eq!(state.standalone_focus, 2);
    }

    #[test]
    fn compute_clipboard_detail_side_prefers_right_flips_left_and_picks_wider_side_on_narrow_screen(
    ) {
        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        // Plenty of room on the right -> Right
        assert_eq!(
            compute_clipboard_detail_side(100.0, 360.0, 480.0, screen),
            ClipboardDetailSide::Right
        );
        // Right overflows (only 40pt available), left has 1040pt -> Left
        assert_eq!(
            compute_clipboard_detail_side(1040.0, 360.0, 480.0, screen),
            ClipboardDetailSide::Left
        );
        // Narrow screen where neither side fits 480pt: compare remaining space
        let narrow = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        };
        // space_left = 200, space_right = 240 -> Right
        assert_eq!(
            compute_clipboard_detail_side(200.0, 360.0, 480.0, narrow),
            ClipboardDetailSide::Right
        );
        // space_left = 300, space_right = 140 -> Left
        assert_eq!(
            compute_clipboard_detail_side(300.0, 360.0, 480.0, narrow),
            ClipboardDetailSide::Left
        );
        // Multi-monitor negative X origin
        let left_monitor = ScreenRect {
            x: -1920.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        assert_eq!(
            compute_clipboard_detail_side(-400.0, 360.0, 480.0, left_monitor),
            ClipboardDetailSide::Left
        );
        assert_eq!(
            compute_clipboard_detail_side(-1800.0, 360.0, 480.0, left_monitor),
            ClipboardDetailSide::Right
        );
    }

    #[test]
    fn left_side_detail_animation_keeps_list_screen_origin_stationary() {
        let list_left = 1040.0;
        let list_width = 360.0;
        let detail_width = 480.0;
        let closed = PanelFrame {
            left: list_left,
            clipboard: list_width,
            right: 0.0,
        };
        let open = PanelFrame {
            left: list_left - detail_width,
            clipboard: list_width,
            right: detail_width,
        };
        for tick in 0..=25 {
            let elapsed = tick as f64 / 100.0;
            let opening = closed
                .spring_for_side(open, PanelFrame::default(), elapsed, true)
                .0;
            let closing = open
                .spring_for_side(
                    closed,
                    PanelFrame::default(),
                    DETAIL_ANIMATION_DURATION_SECS - elapsed,
                    true,
                )
                .0;
            // List screen X is window.left + detail_extent (= frame.left + frame.right).
            assert!(
                ((opening.left + opening.right) - list_left).abs() < 1e-8,
                "opening tick {tick}: list_x={}",
                opening.left + opening.right
            );
            assert!(
                ((closing.left + closing.right) - list_left).abs() < 1e-8,
                "closing tick {tick}: list_x={}",
                closing.left + closing.right
            );
            assert!(
                (opening.right - closing.right).abs() < 1e-8,
                "opening/closing mirror mismatch at tick {tick}"
            );
        }
    }

    #[test]
    fn saved_window_sizes_restore_and_survive_temporary_narrow_screen_clamp() {
        let mut state = WindowState::default();
        state.apply_saved_window_sizes(SavedWindowSizes {
            clipboard_width: Some(420.0),
            clipboard_detail_width: Some(640.0),
            clipboard_height: Some(740.0),
            translation_width: Some(900.0),
            translation_height: Some(560.0),
            ..Default::default()
        });
        assert_eq!(state.clipboard_width, 420.0);
        assert_eq!(state.clipboard_detail_width, 640.0);
        assert_eq!(state.clipboard_height, 740.0);
        assert_eq!(state.translation_width, 900.0);
        assert_eq!(state.translation_height, 560.0);

        state.show_clipboard();
        state.toggle_clipboard_details();
        // Narrow 900pt screen temporarily clamps detail to 480pt without overwriting preferred 640pt.
        state.clamp_clipboard_detail_to_available(900.0);
        assert_eq!(state.clipboard_detail_width, 480.0);
        assert_eq!(state.desired_clipboard_detail_width(), 640.0);
        // Moving back to a wide 1440pt screen restores the preferred 640pt width.
        state.clamp_clipboard_detail_to_available(1440.0);
        assert_eq!(state.clipboard_detail_width, 640.0);

        // Standalone translation preserves preferred width across narrow-screen clamp too.
        state.summon_standalone_translation();
        state.clamp_standalone_translation_to_available(700.0);
        assert_eq!(state.translation_width, 700.0);
        state.clamp_standalone_translation_to_available(1440.0);
        assert_eq!(state.translation_width, 900.0);

        // Saved compact translation height (240pt) restores cleanly, while sub-minimum values clamp to 220pt.
        state.apply_saved_window_sizes(SavedWindowSizes {
            translation_height: Some(240.0),
            ..Default::default()
        });
        assert_eq!(state.translation_height, 240.0);
        state.apply_saved_window_sizes(SavedWindowSizes {
            translation_height: Some(180.0),
            ..Default::default()
        });
        assert_eq!(state.translation_height, STANDALONE_TRANSLATION_MIN_HEIGHT);
    }

    #[test]
    fn resize_for_pane_and_split_clipboard_width_match_maccy_semantics() {
        let mut state = WindowState::default();
        state.show_clipboard();
        state.toggle_clipboard_details();
        assert_eq!(state.clipboard_width, 380.0);
        assert_eq!(state.clipboard_detail_width, 500.0);

        // Outer edge on list side changes only list width (clamped to 280..=720)
        state.resize_clipboard_width_for_pane(940.0, NativeResizePane::Clipboard);
        assert_eq!(state.clipboard_width, 440.0);
        assert_eq!(state.clipboard_detail_width, 500.0);

        // Outer edge on detail side changes only detail width (>= 360)
        state.resize_clipboard_width_for_pane(1040.0, NativeResizePane::Detail);
        assert_eq!(state.clipboard_width, 440.0);
        assert_eq!(state.clipboard_detail_width, 600.0);

        // Middle divider keeps total width (1040pt) constant and trades width between panes
        state.split_clipboard_width(500.0);
        assert_eq!(state.clipboard_width, 500.0);
        assert_eq!(state.clipboard_detail_width, 540.0);
        assert_eq!(state.clipboard_width + state.clipboard_detail_width, 1040.0);

        // Divider respects CLIPBOARD_DETAIL_MIN_WIDTH (400) -> max list is 1040 - 400 = 640
        state.split_clipboard_width(720.0);
        assert_eq!(state.clipboard_width, 640.0);
        assert_eq!(state.clipboard_detail_width, 400.0);
    }

    #[test]
    fn update_predicted_detail_side_ignores_active_detail_extent_or_motion() {
        let screen = ScreenRect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let mut state = WindowState::default();
        state.show_clipboard();
        state.clipboard_detail_side = ClipboardDetailSide::Left;
        state.right_extent = 240.0;
        assert!(!state.update_predicted_detail_side(100.0, screen));
        assert_eq!(state.clipboard_detail_side, ClipboardDetailSide::Left);

        state.right_extent = 0.0;
        state.motion_anchor = Some(1000.0);
        assert!(!state.update_predicted_detail_side(100.0, screen));
        assert_eq!(state.clipboard_detail_side, ClipboardDetailSide::Left);

        state.motion_anchor = None;
        assert!(state.update_predicted_detail_side(100.0, screen));
        assert_eq!(state.clipboard_detail_side, ClipboardDetailSide::Right);
    }

    #[test]
    fn clamped_offscreen_detail_collapse_is_monotonic_on_both_sides() {
        // Left detail dragged past right screen edge: list is clamped back inside screen_right.
        let left_start = PanelFrame {
            left: 800.0,
            clipboard: 360.0,
            right: 480.0,
        };
        let left_target = PanelFrame {
            left: 1080.0,
            clipboard: 360.0,
            right: 0.0,
        };
        let mut prev_left = left_start.left;
        let mut prev_right = left_start.right;
        let mut prev_end = left_start.left + left_start.clipboard + left_start.right;
        for tick in 0..=25 {
            let elapsed = tick as f64 / 100.0;
            let sample = left_start
                .spring_for_side(left_target, PanelFrame::default(), elapsed, true)
                .0;
            let end = sample.left + sample.clipboard + sample.right;
            assert!(
                sample.left + 1e-9 >= prev_left,
                "left reversed leftward at tick {tick}: {} < {}",
                sample.left,
                prev_left
            );
            assert!(
                sample.right <= prev_right + 1e-9,
                "right grew at tick {tick}: {} > {}",
                sample.right,
                prev_right
            );
            assert!(
                end <= prev_end + 1e-9,
                "right edge reversed rightward at tick {tick}: {} > {}",
                end,
                prev_end
            );
            prev_left = sample.left;
            prev_right = sample.right;
            prev_end = end;
        }

        // Right detail dragged past left screen edge: window origin clamps back to 0.0.
        let right_start = PanelFrame {
            left: -180.0,
            clipboard: 360.0,
            right: 480.0,
        };
        let right_target = PanelFrame {
            left: 0.0,
            clipboard: 360.0,
            right: 0.0,
        };
        let mut prev_left = right_start.left;
        let mut prev_right = right_start.right;
        let mut prev_end = right_start.left + right_start.clipboard + right_start.right;
        for tick in 0..=25 {
            let elapsed = tick as f64 / 100.0;
            let sample = right_start
                .spring_for_side(right_target, PanelFrame::default(), elapsed, false)
                .0;
            let end = sample.left + sample.clipboard + sample.right;
            assert!(
                sample.left + 1e-9 >= prev_left,
                "right-detail left reversed at tick {tick}: {} < {}",
                sample.left,
                prev_left
            );
            assert!(
                sample.right <= prev_right + 1e-9,
                "right grew at tick {tick}: {} > {}",
                sample.right,
                prev_right
            );
            assert!(
                end <= prev_end + 1e-9,
                "right edge reversed at tick {tick}: {} > {}",
                end,
                prev_end
            );
            prev_left = sample.left;
            prev_right = sample.right;
            prev_end = end;
        }
    }

    #[test]
    fn standalone_translation_pane_resize_bounds_clamping_and_legacy_migration() {
        let mut state = WindowState::default();
        assert_eq!(state.translation_list_width, 300.0);
        assert_eq!(state.translation_detail_width, 520.0);
        assert_eq!(state.translation_width, 820.0);

        // Left-edge drag modifies only translation_list_width within [288, 520].
        state.resize_translation_size_for_pane(920.0, 560.0, TranslationResizePane::List);
        assert_eq!(state.translation_list_width, 400.0);
        assert_eq!(state.translation_detail_width, 520.0);
        assert_eq!(state.translation_width, 920.0);

        state.resize_translation_size_for_pane(1500.0, 560.0, TranslationResizePane::List);
        assert_eq!(state.translation_list_width, 520.0);
        assert_eq!(state.translation_detail_width, 520.0);
        assert_eq!(state.translation_width, 1040.0);

        state.resize_translation_size_for_pane(600.0, 560.0, TranslationResizePane::List);
        assert_eq!(state.translation_list_width, 288.0);
        assert_eq!(state.translation_detail_width, 520.0);
        assert_eq!(state.translation_width, 808.0);

        // Right-edge drag modifies only translation_detail_width >= 392.
        state.resize_translation_size_for_pane(1000.0, 600.0, TranslationResizePane::Detail);
        assert_eq!(state.translation_list_width, 288.0);
        assert_eq!(state.translation_detail_width, 712.0);
        assert_eq!(state.translation_width, 1000.0);

        state.resize_translation_size_for_pane(400.0, 600.0, TranslationResizePane::Detail);
        assert_eq!(state.translation_list_width, 288.0);
        assert_eq!(state.translation_detail_width, 392.0);
        assert_eq!(state.translation_width, 680.0);

        // Available display clamping shrinks detail first, then list down to 288.
        let mut wide = WindowState::default();
        wide.apply_saved_window_sizes(SavedWindowSizes {
            translation_list_width: Some(460.0),
            translation_detail_width: Some(600.0),
            ..Default::default()
        });
        assert_eq!(wide.translation_width, 1060.0);
        wide.clamp_standalone_translation_to_available(900.0);
        assert_eq!(wide.translation_list_width, 460.0);
        assert_eq!(wide.translation_detail_width, 440.0);
        wide.clamp_standalone_translation_to_available(760.0);
        assert_eq!(wide.translation_list_width, 368.0);
        assert_eq!(wide.translation_detail_width, 392.0);

        // Legacy saved translation_width without separate pane widths migrates cleanly.
        let mut legacy = WindowState::default();
        legacy.apply_saved_window_sizes(SavedWindowSizes {
            translation_width: Some(960.0),
            ..Default::default()
        });
        assert_eq!(legacy.translation_list_width, 300.0);
        assert_eq!(legacy.translation_detail_width, 660.0);
        assert_eq!(legacy.translation_width, 960.0);
    }
}
