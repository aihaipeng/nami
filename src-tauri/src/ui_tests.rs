use super::*;
use crate::clipboard_preferences::RecordsOpenFocus;
use crate::model::WindowState;
use serde::Serialize;
use std::{sync::mpsc, time::Duration};
use tauri::Listener;

unsafe fn gradient_stop_srgb(
    layer: *mut objc2::runtime::AnyObject,
    idx: usize,
) -> Result<(f64, f64, f64, f64), String> {
    let colors: *mut objc2::runtime::AnyObject = objc2::msg_send![layer, colors];
    let cg_obj: *mut objc2::runtime::AnyObject = objc2::msg_send![colors, objectAtIndex: idx];
    let ns: Option<Retained<objc2::runtime::AnyObject>> = objc2::msg_send![
        objc2::class!(NSColor),
        colorWithCGColor: cg_obj.cast::<std::ffi::c_void>()
    ];
    let ns = ns.ok_or("failed to convert CGColor stop")?;
    let srgb: *mut objc2::runtime::AnyObject =
        objc2::msg_send![objc2::class!(NSColorSpace), sRGBColorSpace];
    let converted: Option<Retained<objc2::runtime::AnyObject>> =
        objc2::msg_send![&*ns, colorUsingColorSpace: srgb];
    let converted = converted.unwrap_or(ns);
    let r: f64 = objc2::msg_send![&*converted, redComponent];
    let g: f64 = objc2::msg_send![&*converted, greenComponent];
    let b: f64 = objc2::msg_send![&*converted, blueComponent];
    let a: f64 = objc2::msg_send![&*converted, alphaComponent];
    Ok((r, g, b, a))
}

unsafe fn verify_gradient_surface(
    view: *mut objc2::runtime::AnyObject,
    check_live_switch: bool,
) -> Result<(), String> {
    let layer: *mut objc2::runtime::AnyObject = objc2::msg_send![view, layer];
    if layer.is_null() {
        return Err("shared native surface layer missing".into());
    }
    let Some(grad_cls) = objc2::runtime::AnyClass::get(c"CAGradientLayer") else {
        return Ok(());
    };
    let is_grad: bool = objc2::msg_send![layer, isKindOfClass: grad_cls];
    if !is_grad {
        return Err("shared native surface does not use CAGradientLayer".into());
    }
    let colors: *mut objc2::runtime::AnyObject = objc2::msg_send![layer, colors];
    let color_count: usize = if colors.is_null() {
        0
    } else {
        objc2::msg_send![colors, count]
    };
    if color_count != 2 {
        return Err(format!(
            "shared native gradient stop count {color_count} != 2"
        ));
    }
    if !check_live_switch {
        return Ok(());
    }
    crate::platform::test_set_app_appearance(Some("dark"));
    let dark_top = gradient_stop_srgb(layer, 0)?;
    let dark_bottom = gradient_stop_srgb(layer, 1)?;
    crate::platform::test_set_app_appearance(Some("light"));
    let light_top = gradient_stop_srgb(layer, 0)?;
    let light_bottom = gradient_stop_srgb(layer, 1)?;
    crate::platform::test_set_app_appearance(Some("dark"));
    let dark_top_again = gradient_stop_srgb(layer, 0)?;
    crate::platform::test_set_app_appearance(None);
    if dark_top.0 > 0.08 || dark_top.2 < 0.15 || dark_bottom.2 < 0.30 {
        return Err(format!(
            "dark gradient did not apply Midnight colors: top={dark_top:?} bottom={dark_bottom:?}"
        ));
    }
    if light_top.0 < 0.95
        || light_top.1 < 0.90
        || light_top.2 < 0.92
        || light_bottom.0 < 0.78
        || light_bottom.1 < 0.72
        || light_bottom.2 < 0.95
    {
        return Err(format!(
            "light gradient did not refresh to Dawn colors: top={light_top:?} bottom={light_bottom:?}"
        ));
    }
    if dark_top_again.0 > 0.08 || dark_top_again.2 < 0.15 {
        return Err(format!(
            "dark gradient did not refresh back from Dawn: top={dark_top_again:?}"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct LayerFrame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl From<objc2_foundation::NSRect> for LayerFrame {
    fn from(frame: objc2_foundation::NSRect) -> Self {
        Self {
            x: frame.origin.x,
            y: frame.origin.y,
            width: frame.size.width,
            height: frame.size.height,
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct LayerSample {
    model: LayerFrame,
    presentation: Option<LayerFrame>,
    animation_count: usize,
}

impl LayerSample {
    fn presentation_delta(self) -> Option<f64> {
        self.presentation.map(|presented| {
            [
                (presented.x - self.model.x).abs(),
                (presented.y - self.model.y).abs(),
                (presented.width - self.model.width).abs(),
                (presented.height - self.model.height).abs(),
                ((presented.x + presented.width) - (self.model.x + self.model.width)).abs(),
            ]
            .into_iter()
            .fold(0.0_f64, f64::max)
        })
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct Geometry {
    stage: &'static str,
    window_left: f64,
    window_right: f64,
    window_width: f64,
    history_x: f64,
    history_width: f64,
    translation_x: f64,
    translation_width: f64,
    history_state_width: f64,
    translation_state_width: f64,
    detail_side: ClipboardDetailSide,
    history_layer: Option<LayerSample>,
    translation_layer: Option<LayerSample>,
}

impl Geometry {
    fn translation_left(self) -> f64 {
        self.window_left + self.translation_x
    }

    fn translation_right(self) -> f64 {
        self.translation_left() + self.translation_width
    }

    fn adjacent(self) -> Result<(), String> {
        if self.detail_side == ClipboardDetailSide::Left {
            equal(
                self.translation_x + self.translation_width,
                self.history_x,
                "left-detail sibling view seam",
            )
        } else {
            equal(
                self.history_x + self.history_width,
                self.translation_x,
                "sibling view seam",
            )
        }
    }
}

#[derive(Serialize)]
struct Case {
    name: &'static str,
    passed: bool,
    error: Option<String>,
    samples: Vec<Geometry>,
}

fn equal(actual: f64, expected: f64, field: &str) -> Result<(), String> {
    if (actual - expected).abs() > 0.01 {
        Err(format!("{field}: expected {expected:.4}, got {actual:.4}"))
    } else {
        Ok(())
    }
}

fn on_main<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&AppHandle) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
        std::thread::sleep(Duration::from_secs_f64(1.0 / 60.0));
    }
    let (send, receive) = mpsc::sync_channel(1);
    let owned = app.clone();
    app.run_on_main_thread(move || {
        let _ = send.send(f(&owned));
    })
    .map_err(|error| error.to_string())?;
    receive
        .recv_timeout(Duration::from_secs(10))
        .map_err(|error| error.to_string())?
}

fn view_frame(app: &AppHandle, label: &str) -> Result<objc2_foundation::NSRect, String> {
    let label = if label == "history" {
        "clipboard"
    } else {
        label
    };
    let view = app.get_webview(label).ok_or("missing_test_webview")?;
    let (send, receive) = mpsc::sync_channel(1);
    view.with_webview(move |view| unsafe {
        let frame: objc2_foundation::NSRect =
            objc2::msg_send![view.inner().cast::<objc2::runtime::AnyObject>(), frame];
        let _ = send.send(frame);
    })
    .map_err(|error| error.to_string())?;
    // This function runs on the main thread; dispatch must have executed inline.
    receive
        .try_recv()
        .map_err(|_| "native frame read was unexpectedly deferred".into())
}

/// A point of the records WebView in CSS pixels, as the window and the pointer each see it.
struct PointerTarget {
    window: isize,
    in_window: (f64, f64),
    on_screen: (f64, f64),
}

/// Locates a point of the records WebView for its window and for the pointer.
fn records_pointer_target(app: &AppHandle, x: f64, y: f64) -> Result<PointerTarget, String> {
    on_main(app, move |app| {
        let view = app.get_webview("clipboard").ok_or("missing_test_webview")?;
        let (send, receive) = mpsc::sync_channel(1);
        view.with_webview(move |view| unsafe {
            let view = view.inner().cast::<AnyObject>();
            let window: *mut AnyObject = objc2::msg_send![view, window];
            let number: isize = objc2::msg_send![window, windowNumber];
            let bounds: objc2_foundation::NSRect = objc2::msg_send![view, bounds];
            // Only a window converts to the screen. AppKit measures the window and the screen from the
            // bottom-left corner; the page and pointer events from the top-left.
            let frame: objc2_foundation::NSRect = objc2::msg_send![
                view,
                convertRect: bounds,
                toView: std::ptr::null_mut::<AnyObject>()
            ];
            let screen: objc2_foundation::NSRect =
                objc2::msg_send![window, convertRectToScreen: frame];
            let screens: *mut AnyObject = objc2::msg_send![objc2::class!(NSScreen), screens];
            let primary: *mut AnyObject = objc2::msg_send![screens, firstObject];
            let display: objc2_foundation::NSRect = objc2::msg_send![primary, frame];
            let _ = send.send(PointerTarget {
                window: number,
                in_window: (frame.origin.x + x, frame.origin.y + frame.size.height - y),
                on_screen: (
                    screen.origin.x + x,
                    display.size.height - screen.origin.y - screen.size.height + y,
                ),
            });
        })
        .map_err(|error| error.to_string())?;
        // This function runs on the main thread; dispatch must have executed inline.
        receive
            .try_recv()
            .map_err(|_| "native pointer target read was unexpectedly deferred".to_string())
    })
}

/// Where the case last placed the pointer, so that it is put back only while nobody has moved it since.
type Placed = std::sync::Mutex<Option<(f64, f64)>>;

/// Moves the pointer to the center of an element of the records WebView, then delivers the mouse-moved event
/// that a person's move produces. A pointer this process posts moves the cursor, but AppKit hands the window
/// no mouseMoved for it. Returns where the pointer then is on the screen.
fn move_pointer_to(app: &AppHandle, element: &str, placed: &Placed) -> Result<(f64, f64), String> {
    let center = evaluate_view_dom(
        app,
        "clipboard",
        &format!("const r=({element}).getBoundingClientRect();return {{x:r.left+r.width/2,y:r.top+r.height/2}};"),
    )?;
    let x = center["x"].as_f64().ok_or("pointer x")?;
    let y = center["y"].as_f64().ok_or("pointer y")?;
    let target = records_pointer_target(app, x, y)?;
    crate::platform::test_move_pointer(target.on_screen.0, target.on_screen.1)?;
    *placed.lock().unwrap() = Some(target.on_screen);
    let on_screen = target.on_screen;
    on_main(app, move |_| unsafe {
        let application: *mut AnyObject =
            objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
        // NSEventTypeMouseMoved
        let event: *mut AnyObject = objc2::msg_send![objc2::class!(NSEvent), mouseEventWithType: 5usize, location: objc2_foundation::NSPoint::new(target.in_window.0, target.in_window.1), modifierFlags: 0usize, timestamp: 0.0f64
            , windowNumber: target.window, context: std::ptr::null_mut::<AnyObject>(), eventNumber: 0isize, clickCount: 0isize, pressure: 0.0f64];
        if event.is_null() {
            return Err("cannot create native mouse event".into());
        }
        let _: () = objc2::msg_send![application, postEvent: event, atStart: false];
        Ok(())
    })?;
    Ok(on_screen)
}

/// The case borrows the pointer from the person at the machine: a check during which it was moved proves
/// nothing.
fn require_pointer_at(target: (f64, f64)) -> Result<(), String> {
    let now = crate::platform::test_pointer_location()?;
    same_place(now, target).then_some(()).ok_or_else(|| {
        format!("the pointer left where the case put it: {now:?} instead of {target:?}")
    })
}

fn same_place(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
}

/// What became of the pointer when the case ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointerReturn {
    /// Back where the case found it.
    PutBack,
    /// Moved since the case placed it: left where it is.
    InUse,
    /// The case never placed it, so there was nothing to put back.
    NeverPlaced,
}

/// The pointer goes back only while it still rests where the case left it: one moved since is in use, and
/// pulling it away would take over the person's own input.
fn pointer_return(placed: Option<(f64, f64)>, now: (f64, f64)) -> PointerReturn {
    match placed {
        None => PointerReturn::NeverPlaced,
        Some(placed) if same_place(now, placed) => PointerReturn::PutBack,
        Some(_) => PointerReturn::InUse,
    }
}

/// Puts the pointer back where the case found it, unless it was moved or never placed.
fn return_pointer(start: (f64, f64), placed: Option<(f64, f64)>) -> Result<PointerReturn, String> {
    let decided = pointer_return(placed, crate::platform::test_pointer_location()?);
    if decided == PointerReturn::PutBack {
        crate::platform::test_move_pointer(start.0, start.1)?;
    }
    Ok(decided)
}

#[cfg(test)]
mod pointer_tests {
    use super::{pointer_return, PointerReturn};

    #[test]
    fn puts_the_pointer_back_only_while_it_still_rests_where_the_case_left_it() {
        let placed = Some((872.0, 458.0));
        // The case never placed it: nothing to put back, and no event to post.
        assert_eq!(
            pointer_return(None, (0.0, 700.0)),
            PointerReturn::NeverPlaced
        );
        // Still where the case left it, within a point.
        assert_eq!(
            pointer_return(placed, (872.75, 457.5)),
            PointerReturn::PutBack
        );
        // Moved since, near or far: someone is using it.
        assert_eq!(pointer_return(placed, (872.0, 459.0)), PointerReturn::InUse);
        assert_eq!(
            pointer_return(placed, (1497.25, 399.0)),
            PointerReturn::InUse
        );
    }
}

fn view_layer(app: &AppHandle, label: &str) -> Result<Option<LayerSample>, String> {
    let label = if label == "history" {
        "clipboard"
    } else {
        label
    };
    let view = app.get_webview(label).ok_or("missing_test_webview")?;
    let (send, receive) = mpsc::sync_channel(1);
    view.with_webview(move |view| unsafe {
        let layer: *mut objc2::runtime::AnyObject =
            objc2::msg_send![view.inner().cast::<objc2::runtime::AnyObject>(), layer];
        let sample = if layer.is_null() {
            None
        } else {
            let model: objc2_foundation::NSRect = objc2::msg_send![layer, frame];
            let presentation: *mut objc2::runtime::AnyObject =
                objc2::msg_send![layer, presentationLayer];
            let presented = if presentation.is_null() {
                None
            } else {
                let frame: objc2_foundation::NSRect = objc2::msg_send![presentation, frame];
                Some(frame.into())
            };
            let keys: *mut objc2::runtime::AnyObject = objc2::msg_send![layer, animationKeys];
            let animation_count: usize = if keys.is_null() {
                0
            } else {
                objc2::msg_send![keys, count]
            };
            Some(LayerSample {
                model: model.into(),
                presentation: presented,
                animation_count,
            })
        };
        let _ = send.send(sample);
    })
    .map_err(|error| error.to_string())?;
    receive
        .try_recv()
        .map_err(|_| "native layer read was unexpectedly deferred".into())
}

fn geometry(app: &AppHandle) -> Result<Geometry, String> {
    let state = app.state::<AppState>().windows.lock().unwrap().clone();
    if !state.clipboard_visible && state.standalone_translation_visible {
        let window = app.get_window("translation").ok_or("missing_test_window")?;
        let frame = native_window_frame(&window)?;
        let t = view_frame(app, "translation")?;
        return Ok(Geometry {
            stage: "after_command",
            window_left: frame.origin.x,
            window_right: frame.origin.x + frame.size.width,
            window_width: frame.size.width,
            history_x: 0.0,
            history_width: 0.0,
            translation_x: t.origin.x,
            translation_width: t.size.width,
            history_state_width: state.clipboard_width,
            translation_state_width: state.translation_width,
            detail_side: ClipboardDetailSide::Right,
            history_layer: None,
            translation_layer: view_layer(app, "translation")?,
        });
    }
    let window = app.get_window("clipboard").ok_or("missing_test_window")?;
    let frame = native_window_frame(&window)?;
    let h = view_frame(app, "clipboard")?;
    let t = view_frame(app, "clipboard-detail")?;
    Ok(Geometry {
        stage: "after_command",
        window_left: frame.origin.x,
        window_right: frame.origin.x + frame.size.width,
        window_width: frame.size.width,
        history_x: h.origin.x,
        history_width: h.size.width,
        translation_x: t.origin.x,
        translation_width: t.size.width,
        history_state_width: state.clipboard_width,
        translation_state_width: state.right_target_width(),
        detail_side: state.clipboard_detail_side,
        history_layer: view_layer(app, "clipboard")?,
        translation_layer: view_layer(app, "clipboard-detail")?,
    })
}

fn set_native_width(app: &AppHandle, width: f64, fixed_right: bool) -> Result<(), String> {
    let standalone_only = {
        let state = app.state::<AppState>();
        let windows = state.windows.lock().unwrap();
        !windows.clipboard_visible && windows.standalone_translation_visible
    };
    let label = if standalone_only {
        "translation"
    } else {
        "clipboard"
    };
    let window = app.get_window(label).ok_or("missing_test_window")?;
    let mut frame = native_window_frame(&window)?;
    if fixed_right {
        frame.origin.x += frame.size.width - width;
    }
    frame.size.width = width;
    unsafe {
        let native = window
            .ns_window()
            .map_err(|_| "window_geometry")?
            .cast::<objc2::runtime::AnyObject>();
        let _: () = objc2::msg_send![native, setFrame: frame, display: false];
    }
    if standalone_only {
        standalone_translation_stage(&window)?.finish_layout();
    } else {
        clipboard_stage(&window)?.finish_layout();
    }
    Ok(())
}

fn reset(app: &AppHandle, clipboard: f64, right: f64) -> Result<(), String> {
    let window = app.get_window("clipboard").ok_or("missing_test_window")?;
    let scale = window.scale_factor().map_err(|_| "window_geometry")?;
    let left = window
        .current_monitor()
        .map_err(|_| "window_geometry")?
        .map(|monitor| monitor.work_area().position.x as f64 / scale + 20.0)
        .unwrap_or(20.0);
    let top = window
        .outer_position()
        .map_err(|_| "window_geometry")?
        .to_logical::<f64>(scale)
        .y;
    let state = WindowState {
        standalone_translation_visible: false,
        clipboard_visible: true,
        clipboard_detail_visible: true,
        clipboard_detail_translate: false,
        clipboard_pinned: true,
        translation_pinned: true,
        clipboard_width: clipboard,
        clipboard_extent: clipboard,
        clipboard_detail_width: right,
        translation_width: right,
        right_extent: right,
        clipboard_width_initialized: true,
        motion_revision: 1,
        motion_anchor: Some(left + clipboard),
        ..WindowState::default()
    };
    *app.state::<AppState>().windows.lock().unwrap() = state;
    window
        .set_min_size(Some(LogicalSize::new(1.0, 440.0)))
        .map_err(|_| "window_geometry")?;
    window
        .set_max_size::<LogicalSize<f64>>(None)
        .map_err(|_| "window_geometry")?;
    set_panel_frame(
        app,
        &window,
        1,
        (
            PanelFrame {
                left,
                clipboard,
                right,
            },
            PanelFrame::default(),
        ),
        top,
        620.0,
        true,
    )?;
    Ok(())
}

fn reset_standalone(app: &AppHandle, translation: f64) -> Result<(), String> {
    reset_standalone_size(
        app,
        translation,
        crate::model::STANDALONE_TRANSLATION_DEFAULT_HEIGHT,
    )
}

fn reset_standalone_size(app: &AppHandle, translation: f64, height: f64) -> Result<(), String> {
    let window = app.get_window("translation").ok_or("missing_test_window")?;
    let state = WindowState {
        standalone_translation_visible: true,
        clipboard_visible: false,
        clipboard_detail_visible: false,
        clipboard_detail_translate: false,
        clipboard_pinned: true,
        translation_pinned: true,
        translation_width: translation,
        preferred_translation_width: Some(translation),
        translation_height: height,
        preferred_translation_height: Some(height),
        right_extent: 0.0,
        clipboard_extent: 0.0,
        clipboard_width_initialized: true,
        ..WindowState::default()
    };
    *app.state::<AppState>().windows.lock().unwrap() = state;
    layout_clipboard(app, false)?;
    layout_standalone_translation(app)?;
    window.show().map_err(|_| "window_show")?;
    Ok(())
}

fn owner(app: &AppHandle, left_edge: bool) -> Result<(), String> {
    let geometry = {
        let state = app.state::<AppState>();
        let mut state = state.windows.lock().unwrap();
        let pane = if !state.clipboard_detail_visible {
            NativeResizePane::Clipboard
        } else {
            let left_detail = state.clipboard_detail_side == ClipboardDetailSide::Left;
            if left_edge == left_detail {
                NativeResizePane::Detail
            } else {
                NativeResizePane::Clipboard
            }
        };
        state.native_resizing = true;
        state.native_resize_pane = pane;
        StageGeometry {
            mode: StageMode::NativeResize,
            clipboard_extent: state.clipboard_extent,
            detail_extent: state.right_extent,
            clipboard_width: state.clipboard_width,
            right_width: state.right_target_width(),
            clipboard_visible: state.clipboard_visible,
            right_visible: state.right_visible(),
            detail_side: state.clipboard_detail_side,
            resize_pane: pane,
        }
    };
    let window = app.get_window("clipboard").ok_or("missing_test_window")?;
    update_clipboard_stage(&window, geometry)?;
    update_clipboard_size_limits(app, &window)
}

fn record_case(
    cases: &mut Vec<Case>,
    name: &'static str,
    run: impl FnOnce(&mut Vec<Geometry>) -> Result<(), String>,
) {
    let mut samples = Vec::new();
    let result = run(&mut samples);
    cases.push(Case {
        name,
        passed: result.is_ok(),
        error: result.err(),
        samples,
    });
}

fn anchor_right_on_screen(app: &AppHandle) -> Result<(), String> {
    let window = app.get_window("clipboard").ok_or("window")?;
    let scale = window.scale_factor().map_err(|_| "scale")?;
    if let Some(monitor) = window.current_monitor().map_err(|_| "monitor")? {
        let area = monitor.work_area();
        let mut frame = native_window_frame(&window)?;
        // Keep fixed-right sweeps inside the work area, outside AppKit's off-screen constraints.
        frame.origin.x =
            (area.position.x as f64 + area.size.width as f64) / scale - 20.0 - frame.size.width;
        unsafe {
            let native = window
                .ns_window()
                .map_err(|_| "native window")?
                .cast::<AnyObject>();
            let _: () = objc2::msg_send![native, setFrame: frame, display: false];
        }
    }
    Ok(())
}

fn run(app: &AppHandle) -> Vec<Case> {
    let mut cases = Vec::new();
    record_case(
        &mut cases,
        "Maccy left outer edge: resizes clipboard list width and preserves detail width",
        |samples| {
            let baseline = on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                anchor_right_on_screen(app)?;
                owner(app, true)?;
                geometry(app)
            })?;
            for index in 0..80 {
                let h = [360.0, 440.0, 520.0, 640.0, 280.0][index % 5];
                let pair = on_main(app, move |app| {
                    set_native_width(app, h + 700.0, true)?;
                    let mut before = geometry(app)?;
                    before.stage = "before_callback";
                    let window = app.get_window("clipboard").unwrap();
                    track_clipboard_resize(app, &window)?;
                    let mut after = geometry(app)?;
                    after.stage = "after_callback";
                    Ok((before, after))
                })?;
                for current in [pair.0, pair.1] {
                    samples.push(current);
                    equal(current.window_right, baseline.window_right, "window right")?;
                    equal(
                        current.translation_right(),
                        baseline.translation_right(),
                        "translation screen right",
                    )?;
                    equal(current.translation_width, 700.0, "detail width")?;
                    equal(current.history_x, 0.0, "history left")?;
                    equal(current.history_width, h, "history width")?;
                    current.adjacent()?;
                }
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "middle divider: keeps total width fixed and splits between list and detail",
        |samples| {
            let baseline = on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                geometry(app)
            })?;
            for index in 0..80 {
                let h = [280.0, 441.0, 360.0, 500.0, 320.0][index % 5];
                let current = on_main(app, move |app| {
                    resize_clipboard(app, h, false)?;
                    geometry(app)
                })?;
                samples.push(current);
                equal(current.window_left, baseline.window_left, "window left")?;
                equal(
                    current.window_width,
                    baseline.window_width,
                    "divider preserves total width",
                )?;
                equal(current.history_width, h, "history width")?;
                equal(
                    current.translation_width,
                    baseline.window_width - h,
                    "detail absorbs remaining width",
                )?;
                equal(
                    current.history_width,
                    current.history_state_width,
                    "history viewport/state width",
                )?;
                equal(
                    current.translation_x,
                    current.history_width,
                    "translation origin",
                )?;
                current.adjacent()?;
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "alternate left edge and divider without width accumulation",
        |samples| {
            on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                anchor_right_on_screen(app)
            })?;
            for index in 0..40 {
                let h = [400.0, 460.0, 520.0, 360.0][index % 4];
                let (baseline, current) = on_main(app, move |app| {
                    owner(app, true)?;
                    let baseline = geometry(app)?;
                    set_native_width(app, h + baseline.translation_width, true)?;
                    let window = app.get_window("clipboard").unwrap();
                    track_clipboard_resize(app, &window)?;
                    Ok((baseline, geometry(app)?))
                })?;
                samples.push(current);
                equal(
                    current.window_right,
                    baseline.window_right,
                    "left resize window right anchor",
                )?;
                equal(
                    current.translation_width,
                    baseline.translation_width,
                    "left outer resize preserves detail width",
                )?;
                current.adjacent()?;
                let (baseline, current) = on_main(app, |app| {
                    app.state::<AppState>()
                        .windows
                        .lock()
                        .unwrap()
                        .native_resizing = false;
                    let baseline = geometry(app)?;
                    resize_clipboard(app, 360.0, false)?;
                    Ok((baseline, geometry(app)?))
                })?;
                samples.push(current);
                equal(
                    current.window_left,
                    baseline.window_left,
                    "divider left anchor",
                )?;
                equal(
                    current.window_width,
                    baseline.window_width,
                    "divider total width after alternating",
                )?;
                equal(current.history_width, 360.0, "divider target list width")?;
                equal(
                    current.translation_width,
                    baseline.window_width - 360.0,
                    "divider complementary detail width",
                )?;
                current.adjacent()?;
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "translation right edge changes only translation width",
        |samples| {
            let baseline = on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                owner(app, false)?;
                geometry(app)
            })?;
            for t in [800.0, 1050.0, 700.0, 920.0, 740.0] {
                let pair = on_main(app, move |app| {
                    set_native_width(app, 360.0 + t, false)?;
                    let mut before = geometry(app)?;
                    before.stage = "before_callback";
                    let window = app.get_window("clipboard").unwrap();
                    track_clipboard_resize(app, &window)?;
                    let mut after = geometry(app)?;
                    after.stage = "after_callback";
                    Ok((before, after))
                })?;
                for current in [pair.0, pair.1] {
                    samples.push(current);
                    equal(current.window_left, baseline.window_left, "window left")?;
                    equal(current.history_width, 360.0, "history width")?;
                    equal(
                        current.translation_left(),
                        baseline.translation_left(),
                        "translation left",
                    )?;
                    equal(current.translation_width, t, "translation width")?;
                    current.adjacent()?;
                }
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "standalone translation native minimum width",
        |samples| {
            on_main(app, |app| {
                reset_standalone(app, crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH)?;
                owner(app, false)
            })?;
            let min = on_main(app, |app| {
                set_native_width(app, crate::model::STANDALONE_TRANSLATION_MIN_WIDTH, false)?;
                track_clipboard_resize(app, &app.get_window("clipboard").unwrap())?;
                geometry(app)
            })?;
            samples.push(min);
            equal(
                min.translation_width,
                crate::model::STANDALONE_TRANSLATION_MIN_WIDTH,
                "standalone translation minimum width",
            )?;
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "clipboard detail toggle 40 times keeps view boundaries and stored widths",
        |samples| {
            on_main(app, |app| reset(app, 360.0, 700.0))?;
            for index in 0..40 {
                let current = on_main(app, move |app| {
                    app.state::<AppState>()
                        .windows
                        .lock()
                        .unwrap()
                        .toggle_clipboard_details();
                    layout_clipboard(app, false)?;
                    geometry(app)
                })?;
                samples.push(current);
                equal(current.history_width, 360.0, "stored clipboard view width")?;
                equal(
                    current.window_width,
                    if index % 2 == 0 { 360.0 } else { 1060.0 },
                    "visible window width",
                )?;
                current.adjacent()?;
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "detail animation intermediate native frames preserve clipboard anchor",
        |samples| {
            on_main(app, |app| reset(app, 360.0, 700.0))?;
            let baseline = on_main(app, geometry)?;
            for open in [false, true, false, true] {
                for step in 0..=30 {
                    let extent = if open {
                        step as f64 * (700.0 / 30.0)
                    } else {
                        700.0 - step as f64 * (700.0 / 30.0)
                    };
                    let current = on_main(app, move |app| {
                        let state = app.state::<AppState>();
                        let mut state = state.windows.lock().unwrap();
                        state.clipboard_detail_visible = open;
                        state.motion_revision += 1;
                        state.motion_anchor = Some(baseline.window_left);
                        let revision = state.motion_revision;
                        drop(state);
                        let window = app.get_window("translation").unwrap();
                        window
                            .set_min_size(Some(LogicalSize::new(1.0, 440.0)))
                            .map_err(|_| "window_geometry")?;
                        let scale = window.scale_factor().map_err(|_| "window_geometry")?;
                        let top = window
                            .outer_position()
                            .map_err(|_| "window_geometry")?
                            .to_logical::<f64>(scale)
                            .y;
                        set_panel_frame(
                            app,
                            &window,
                            revision,
                            (
                                PanelFrame {
                                    left: baseline.window_left,
                                    clipboard: 360.0,
                                    right: extent,
                                },
                                PanelFrame::default(),
                            ),
                            top,
                            620.0,
                            false,
                        )?;
                        let mut current = geometry(app)?;
                        current.stage = "animation_intermediate";
                        Ok(current)
                    })?;
                    samples.push(current);
                    equal(
                        current.window_left,
                        baseline.window_left,
                        "animation clipboard screen left",
                    )?;
                    equal(
                        current.history_width,
                        360.0,
                        "animation clipboard viewport width",
                    )?;
                    equal(
                        current.translation_width,
                        700.0,
                        "animation detail viewport width",
                    )?;
                    current.adjacent()?;
                }
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "shared native background covers sibling views without viewport focus outlines",
        |samples| {
            on_main(app, |app| reset(app, 360.0, 700.0))?;
            for (step, h) in [280.0, 620.0, 360.0].into_iter().enumerate() {
                let current = on_main(app, move |app| {
                    resize_clipboard(app, h, false)?;
                    let window = app.get_window("translation").unwrap();
                    unsafe {
                        let native = window
                            .ns_window()
                            .map_err(|_| "window_geometry")?
                            .cast::<objc2::runtime::AnyObject>();
                        let content: *mut objc2::runtime::AnyObject =
                            objc2::msg_send![native, contentView];
                        let bounds: objc2_foundation::NSRect = objc2::msg_send![content, bounds];
                        let subviews: *mut objc2::runtime::AnyObject =
                            objc2::msg_send![content, subviews];
                        let count: usize = objc2::msg_send![subviews, count];
                        let mut found = false;
                        for index in 0..count {
                            let view: *mut objc2::runtime::AnyObject =
                                objc2::msg_send![subviews, objectAtIndex: index];
                            let is_surface: bool = objc2::msg_send![view, isKindOfClass: <TranslationSurface as objc2::ClassType>::class()];
                            if is_surface {
                                found = true;
                                let frame: objc2_foundation::NSRect = objc2::msg_send![view, frame];
                                equal(frame.origin.x, bounds.origin.x, "surface origin")?;
                                equal(frame.size.width, bounds.size.width, "surface width")?;
                                equal(frame.size.height, bounds.size.height, "surface height")?;
                                let hit: *mut objc2::runtime::AnyObject = objc2::msg_send![view, hitTest: objc2_foundation::NSPoint::new(20.0, 20.0)];
                                if !hit.is_null() {
                                    return Err("background intercepts pointer events".into());
                                }
                                verify_gradient_surface(view, step == 0)?;
                            }
                        }
                        if !found {
                            return Err("shared native surface missing".into());
                        }
                    }
                    if app.get_webview("history").is_some() {
                        return Err("history still uses a WebView".into());
                    }
                    {
                        let label = "translation";
                        let view = app.get_webview(label).unwrap();
                        let (send, receive) = mpsc::sync_channel(1);
                        view.with_webview(move |view| unsafe {
                            let focus: usize = objc2::msg_send![
                                view.inner().cast::<objc2::runtime::AnyObject>(),
                                focusRingType
                            ];
                            let _ = send.send(focus);
                        })
                        .map_err(|_| "window_geometry")?;
                        if receive.try_recv().map_err(|_| "focus ring read deferred")? != 1 {
                            return Err(format!("{label} viewport focus ring enabled"));
                        }
                    }
                    geometry(app)
                })?;
                samples.push(current);
                current.adjacent()?;
            }
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "clipboard-only resize and restore detail",
        |samples| {
            on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                app.state::<AppState>()
                    .windows
                    .lock()
                    .unwrap()
                    .clipboard_detail_visible = false;
                layout_clipboard(app, false)?;
                anchor_right_on_screen(app)?;
                owner(app, true)
            })?;
            let h_only = on_main(app, |app| {
                set_native_width(app, 500.0, true)?;
                track_clipboard_resize(app, &app.get_window("clipboard").unwrap())?;
                geometry(app)
            })?;
            samples.push(h_only);
            equal(h_only.window_width, 500.0, "clipboard-only window width")?;
            equal(h_only.history_width, 500.0, "clipboard-only view width")?;
            let restored = on_main(app, |app| {
                let state = app.state::<AppState>();
                let mut state = state.windows.lock().unwrap();
                state.clipboard_detail_visible = true;
                state.native_resizing = false;
                drop(state);
                layout_clipboard(app, false)?;
                geometry(app)
            })?;
            samples.push(restored);
            equal(restored.history_width, 500.0, "restored clipboard width")?;
            equal(restored.translation_width, 700.0, "restored detail width")?;
            equal(restored.window_width, 1200.0, "restored window width")?;
            restored.adjacent()
        },
    );
    for detail_visible in [true, false] {
        record_case(
            &mut cases,
            if detail_visible {
                "Maccy outer left edge sweep with detail resizes clipboard width and preserves detail"
            } else {
                "Maccy clipboard-only outer edge sweep clamps clipboard width"
            },
            |samples| {
                let baseline = on_main(app, move |app| {
                    reset(app, 360.0, 700.0)?;
                    if !detail_visible {
                        app.state::<AppState>()
                            .windows
                            .lock()
                            .unwrap()
                            .clipboard_detail_visible = false;
                        layout_clipboard(app, false)?;
                    }
                    anchor_right_on_screen(app)?;
                    owner(app, true)?;
                    geometry(app)
                })?;
                for index in 0..80 {
                    let width = if detail_visible {
                        [980.0, 1060.0, 1200.0, 1380.0][index % 4]
                    } else {
                        [280.0, 360.0, 500.0, 720.0][index % 4]
                    };
                    let current = on_main(app, move |app| {
                        set_native_width(app, width, true)?;
                        track_clipboard_resize(app, &app.get_window("clipboard").unwrap())?;
                        geometry(app)
                    })?;
                    samples.push(current);
                    equal(
                        current.window_right,
                        baseline.window_right,
                        "outer sweep fixed right",
                    )?;
                    let expected_history = if detail_visible { width - 700.0 } else { width };
                    equal(
                        current.history_width,
                        expected_history,
                        "outer sweep clipboard width",
                    )?;
                    if detail_visible {
                        equal(current.translation_width, 700.0, "outer sweep detail width")?;
                    }
                    current.adjacent()?;
                }
                Ok(())
            },
        );
    }
    record_case(
        &mut cases,
        "left-side detail placement near right screen edge keeps list stationary and parks on hide",
        |samples| {
            let (before, opened, closed, parked_left) = on_main(app, |app| {
                reset(app, 360.0, 480.0)?;
                {
                    let state = app.state::<AppState>();
                    let mut windows = state.windows.lock().unwrap();
                    windows.clipboard_detail_visible = false;
                    windows.right_extent = 0.0;
                    windows.preferred_clipboard_detail_width = Some(480.0);
                }
                layout_clipboard(app, false)?;
                anchor_right_on_screen(app)?;
                sync_predicted_detail_side(app);
                let before = geometry(app)?;
                if before.detail_side != ClipboardDetailSide::Left {
                    return Err(format!(
                        "expected predicted Left detail side near right edge, got {:?}",
                        before.detail_side
                    ));
                }
                {
                    let state = app.state::<AppState>();
                    state.windows.lock().unwrap().toggle_clipboard_details();
                }
                layout_clipboard(app, false)?;
                let opened = geometry(app)?;
                {
                    let state = app.state::<AppState>();
                    state.windows.lock().unwrap().toggle_clipboard_details();
                }
                layout_clipboard(app, false)?;
                let closed = geometry(app)?;
                // Re-open on left, then dismiss to verify hidden NSWindow parks back at list X.
                {
                    let state = app.state::<AppState>();
                    state.windows.lock().unwrap().toggle_clipboard_details();
                }
                layout_clipboard(app, false)?;
                {
                    let state = app.state::<AppState>();
                    state.windows.lock().unwrap().dismiss();
                }
                layout_clipboard(app, false)?;
                let window = app.get_window("clipboard").ok_or("missing_test_window")?;
                let parked_left = native_window_frame(&window)?.origin.x;
                reset(app, 360.0, 700.0)?;
                Ok((before, opened, closed, parked_left))
            })?;
            samples.extend([before, opened, closed]);
            if opened.detail_side != ClipboardDetailSide::Left {
                return Err(format!(
                    "expected Left side on open, got {:?}",
                    opened.detail_side
                ));
            }
            equal(opened.translation_x, 0.0, "left detail x")?;
            equal(opened.translation_width, 480.0, "left detail width")?;
            equal(opened.history_x, 480.0, "list shifted inside window")?;
            equal(
                opened.window_left + opened.history_x,
                before.window_left,
                "list screen left stayed stationary on left open",
            )?;
            opened.adjacent()?;
            equal(
                closed.window_left,
                before.window_left,
                "list screen left stayed stationary on left close",
            )?;
            equal(closed.window_width, 360.0, "closed window width")?;
            equal(
                parked_left,
                before.window_left,
                "hidden window parked back at list left",
            )?;
            Ok(())
        },
    );
    record_case(
        &mut cases,
        "saved_window_sizes persists and restores all five dimensions in NSUserDefaults",
        |_samples| {
            on_main(app, |_app| {
                platform::save_history_width(412.0);
                platform::save_clipboard_detail_width(544.0);
                platform::save_clipboard_height(688.0);
                platform::save_translation_width(820.0);
                platform::save_translation_height(512.0);
                let restored = platform::saved_window_sizes();
                equal(
                    restored.clipboard_width.unwrap_or_default(),
                    412.0,
                    "saved clipboard_width",
                )?;
                equal(
                    restored.clipboard_detail_width.unwrap_or_default(),
                    544.0,
                    "saved clipboard_detail_width",
                )?;
                equal(
                    restored.clipboard_height.unwrap_or_default(),
                    688.0,
                    "saved clipboard_height",
                )?;
                equal(
                    restored.translation_width.unwrap_or_default(),
                    820.0,
                    "saved translation_width",
                )?;
                equal(
                    restored.translation_height.unwrap_or_default(),
                    512.0,
                    "saved translation_height",
                )?;
                platform::save_history_width(crate::model::CLIPBOARD_DEFAULT_WIDTH);
                platform::save_clipboard_detail_width(crate::model::CLIPBOARD_DETAIL_DEFAULT_WIDTH);
                platform::save_clipboard_height(crate::model::CLIPBOARD_DEFAULT_HEIGHT);
                platform::save_translation_width(
                    crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH,
                );
                platform::save_translation_height(
                    crate::model::STANDALONE_TRANSLATION_DEFAULT_HEIGHT,
                );
                Ok(())
            })
        },
    );
    cases
}

fn run_visible_paced(app: &AppHandle) -> Vec<Case> {
    let mut cases = Vec::new();
    for detail_visible in [true, false] {
        record_case(
            &mut cases,
            if detail_visible {
                "visible paced Maccy native outer resize with detail"
            } else {
                "visible paced Maccy clipboard-only native outer resize"
            },
            |samples| {
                let baseline = on_main(app, move |app| {
                    reset(app, 360.0, 700.0)?;
                    if !detail_visible {
                        app.state::<AppState>()
                            .windows
                            .lock()
                            .unwrap()
                            .clipboard_detail_visible = false;
                        layout_clipboard(app, false)?;
                    }
                    anchor_right_on_screen(app)?;
                    owner(app, true)?;
                    geometry(app)
                })?;
                let mut first_error = None;
                for index in 0..60 {
                    let phase = index as f64 * std::f64::consts::TAU / 59.0;
                    let width = if detail_visible {
                        (1140.0 + 160.0 * phase.sin()).round()
                    } else {
                        (440.0 + 160.0 * phase.sin()).round()
                    };
                    let pair = on_main(app, move |app| {
                        let before = geometry(app)?;
                        set_native_width(app, width, true)?;
                        track_clipboard_resize(app, &app.get_window("clipboard").unwrap())?;
                        Ok((before, geometry(app)?))
                    })?;
                    samples.extend([pair.0, pair.1]);
                    let presented = on_main(app, |app| {
                        let mut current = geometry(app)?;
                        current.stage = "post_presentation";
                        Ok(current)
                    })?;
                    samples.push(presented);
                    let check = (|| {
                        equal(
                            presented.window_right,
                            baseline.window_right,
                            "paced fixed window right",
                        )?;
                        presented.adjacent()?;
                        let expected_history = if detail_visible { width - 700.0 } else { width };
                        equal(
                            presented.history_width,
                            expected_history,
                            "paced clipboard model width",
                        )?;
                        let history = presented
                            .history_layer
                            .and_then(|layer| layer.presentation)
                            .ok_or("clipboard presentation unavailable")?;
                        equal(
                            history.width,
                            expected_history,
                            "paced clipboard presentation width",
                        )?;
                        if detail_visible {
                            let translation = presented
                                .translation_layer
                                .and_then(|layer| layer.presentation)
                                .ok_or("detail presentation unavailable")?;
                            equal(translation.width, 700.0, "paced detail presentation width")?;
                            equal(
                                presented.window_left + translation.x + translation.width,
                                baseline.window_right,
                                "paced detail presentation right",
                            )?;
                        }
                        Ok::<(), String>(())
                    })();
                    if first_error.is_none() {
                        first_error = check.err();
                    }
                }
                first_error.map_or(Ok(()), Err)
            },
        );
    }
    cases
}

#[derive(Serialize)]
struct DomCase {
    name: &'static str,
    passed: bool,
    error: Option<String>,
    samples: Vec<serde_json::Value>,
}

fn evaluate_dom(app: &AppHandle, script: &str) -> Result<serde_json::Value, String> {
    evaluate_view_dom(app, "translation", script)
}

fn evaluate_view_dom(
    app: &AppHandle,
    label: &'static str,
    script: &str,
) -> Result<serde_json::Value, String> {
    let (send, receive) = mpsc::sync_channel(1);
    let script = format!("JSON.stringify((() => {{ {script} }})())");
    on_main(app, move |app| {
        let view = app.get_webview(label).ok_or("missing_test_webview")?;
        view.with_webview(move |view| unsafe {
            let completion = block2::RcBlock::new(move |value: *mut AnyObject, error: *mut AnyObject| {
                let result = if !error.is_null() {
                    let description: Retained<objc2_foundation::NSString> = objc2::msg_send![error, description];
                    Err(format!("WKWebView evaluateJavaScript error: {description}"))
                } else if value.is_null() {
                    Err("WKWebView evaluateJavaScript returned no value".to_string())
                } else {
                    let text = &*value.cast::<objc2_foundation::NSString>();
                    serde_json::from_str(&text.to_string()).map_err(|error| error.to_string())
                };
                let _ = send.send(result);
            });
            let script = objc2_foundation::NSString::from_str(&script);
            let _: () = objc2::msg_send![view.inner().cast::<AnyObject>(), evaluateJavaScript: &*script, completionHandler: &*completion];
        })
        .map_err(|error| error.to_string())?;
        Ok(())
    })?;
    receive
        .recv_timeout(Duration::from_secs(10))
        .map_err(|error| error.to_string())?
}

fn wait_dom(app: &AppHandle, script: &str) -> Result<serde_json::Value, String> {
    wait_view_dom(app, "translation", script)
}

fn wait_view_dom(
    app: &AppHandle,
    label: &'static str,
    script: &str,
) -> Result<serde_json::Value, String> {
    wait_view_dom_attempts(app, label, script, 80)
}

fn wait_view_dom_attempts(
    app: &AppHandle,
    label: &'static str,
    script: &str,
    attempts: usize,
) -> Result<serde_json::Value, String> {
    let mut last = serde_json::Value::Null;
    for _ in 0..attempts {
        let value = match evaluate_view_dom(app, label, script) {
            Ok(value) => value,
            Err(error) if error == "missing_test_webview" => {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) => return Err(error),
        };
        if value["ready"] == true {
            return Ok(value);
        }
        last = value;
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(format!(
        "WKWebView DOM did not reach expected state for {script}; last={last}"
    ))
}

fn settle_chrome_dom(app: &AppHandle) -> Result<(), String> {
    // Native geometry notifications are asynchronous; interact after they stop,
    // rather than racing the application's intentional resize-dismiss behavior.
    evaluate_dom(app, "window.__namiTestLayoutQuietSince = performance.now(); if (!window.__namiTestLayoutObserved) { window.__namiTestLayoutObserved = true; for (const event of ['resize', 'nami:window-moved']) window.addEventListener(event, () => { window.__namiTestLayoutQuietSince = performance.now(); }); } return true;")?;
    let script = if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
        "window.__namiTestSettled = false; requestAnimationFrame(() => requestAnimationFrame(() => { window.__namiTestSettled = true; })); return true;"
    } else {
        "window.__namiTestSettled = false; setTimeout(() => setTimeout(() => { window.__namiTestSettled = true; }, 0), 0); return true;"
    };
    evaluate_dom(app, script)?;
    wait_dom(app, "const inert = document.querySelector('.translation-clip').inert, historyWidth = getComputedStyle(document.querySelector('.translation-shell')).getPropertyValue('--history-width').trim(); return {ready: window.__namiTestSettled === true && performance.now() - window.__namiTestLayoutQuietSince >= 80 && !inert && historyWidth === '360px', settled: window.__namiTestSettled, inert, historyWidth};")?;
    Ok(())
}

fn run_apple_translate(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| show(app, "translation"))?;
        wait_dom(
            app,
            "return {ready:!!document.querySelector('.source-input')};",
        )?;
        evaluate_dom(
            app,
            r#"
window.__appleResult = null;
(async () => {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const text = 'This is a synthetic test. Keep `git status` unchanged.';
  try {
    const snapshot = await invoke('app_snapshot');
    if (!snapshot.capabilities.appleTranslation) throw 'Apple Translate unavailable';
    const appleLangs = Array.isArray(snapshot.appleLanguages) ? snapshot.appleLanguages : [];
    const args = { text, source: 'en', targets: ['en', 'zh-CN'], scope: 'standalone' };
    const cloudRejected = await invoke('translation_run', {...args, retryEngine: 'edge'})
      .then(() => false, error => error === 'translation_network_disabled_in_tests');
    const output = await invoke('translation_run', {...args, retryEngine: 'apple'});
    const values = (output.partial ?? output).translations;
    // Offline Simplified <-> Traditional Chinese conversion preserves inline code.
    const zhSimp = '请使用软件和鼠标运行 `npm run build`。';
    const zhTradOut = await invoke('translation_run', { text: zhSimp, source: 'zh-CN', targets: ['zh-TW'], scope: 'standalone', retryEngine: 'apple' });
    const zhTradText = (zhTradOut.partial ?? zhTradOut).translations[0] ?? '';
    const offlineScriptOk = zhTradOut.translation?.engine === 'apple'
      && zhTradText.includes('`npm run build`')
      && zhTradText.includes('軟')
      && zhTradText !== zhSimp;
    // Short English "Hi" must not be misclassified as Turkish/Catalan under auto-detect.
    const shortAuto = await invoke('translation_run', { text: 'Hi', source: 'auto', targets: ['zh-CN'], scope: 'standalone', retryEngine: 'apple' });
    const shortAutoSource = shortAuto.sourceLanguage ?? shortAuto.partial?.sourceLanguage ?? null;
    // Long single line (> 5,000 UTF-16) is accepted and soft-chunked automatically.
    const longSingleLine = 'The quick brown fox jumps over the lazy dog near the river. '.repeat(95);
    const longOut = await invoke('translation_run', { text: longSingleLine, source: 'en', targets: ['zh-CN'], scope: 'standalone', retryEngine: 'apple' });
    const longText = (longOut.partial ?? longOut).translations[0] ?? '';
    const longLineOk = longOut.translation?.engine === 'apple' && longText.length > 500;
    window.__appleResult = {
      cloudRejected,
      appleLanguageCount: appleLangs.length,
      hasExtendedDanish: appleLangs.some(l => l.code === 'da'),
      protectedPrimary: values[0] === text,
      translated: output.translation?.engine === 'apple' && values[1] !== text && values[1].includes('`git status`'),
      missingPack: output.partial?.errors[1]?.startsWith('Apple Translate language pack is not downloaded.') ?? false,
      secondaryError: output.partial?.errors[1] ?? null,
      offlineScriptOk,
      shortAutoSource,
      longLineOk,
    };
  } catch (error) { window.__appleResult = {error:String(error)}; }
})();return true;
"#,
        )?;
        let output = wait_view_dom_attempts(
            app,
            "translation",
            "return {ready:!!window.__appleResult,...window.__appleResult};",
            600,
        )?;
        if output["cloudRejected"] != true
            || output["protectedPrimary"] != true
            || output["offlineScriptOk"] != true
            || (output["translated"] != true && output["missingPack"] != true)
            || (output["translated"] == true
                && (output["shortAutoSource"] != "en" || output["longLineOk"] != true))
        {
            return Err(format!(
                "Apple Translate did not pass expanded native assertions: {output}"
            ));
        }
        samples.push(output);
        Ok::<(), String>(())
    })();
    DomCase {
        name: "Apple Translate through WKWebView IPC and the native framework",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_translation_partial(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| show(app, "translation"))?;
        wait_dom(
            app,
            "return {ready:!!document.querySelector('.source-input')};",
        )?;
        evaluate_dom(
            app,
            r#"
window.__partialArgs = {text:'Synthetic split primary',source:'auto',targets:['en','ja'],scope:'standalone'};
window.__partialRun = null;
(async()=>{
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const reject = async action => {try{await action();return 'unexpected success';}catch(e){return String(e);}};
  try {
    const {partial} = await invoke('translation_run',window.__partialArgs);
    await invoke('translation_copy',{scope:'standalone',part:'primary'});
    const badCopy=await reject(()=>invoke('translation_copy',{scope:'standalone',part:'secondary'}));
    const badRetry=await reject(()=>invoke('translation_run',{...window.__partialArgs,text:'Changed original',retryId:partial.id}));
    window.__partialRun={partial,badCopy,badRetry};
  } catch(e) { window.__partialRun={error:String(e)}; }
})();return true;
"#,
        )?;
        let initial = wait_dom(
            app,
            "return {ready:!!window.__partialRun,...window.__partialRun};",
        )?;
        if initial["partial"]["id"].as_str().is_none()
            || initial["partial"]["translations"]
                != serde_json::json!(["Synthetic translation en", ""])
            || initial["partial"]["errors"]
                != serde_json::json!([null, crate::translation::ALL_ENGINES_FAILED])
            || initial["badCopy"] != "invalid_argument"
            || initial["badRetry"] != "invalid_argument"
            || on_main(app, |_| {
                Ok(crate::platform::read_clipboard(|_| false)?.map(|capture| capture.payload))
            })? != Some(crate::platform::ClipboardPayload::Text(
                "Synthetic translation en".into(),
            ))
        {
            return Err(format!(
                "partial copy, isolation or retry validation failed: {initial}"
            ));
        }
        samples.push(serde_json::json!({"primarySurvives":true,"secondaryCopyRejected":true,"requestMutationRejected":true}));
        evaluate_dom(
            app,
            r#"
window.__retryRun=null;
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke, retryId=window.__partialRun.partial.id;
  try {
    const record=await invoke('translation_run',{...window.__partialArgs,retryId});
    await invoke('translation_copy',{scope:'standalone',part:'secondary'});
    window.__retryRun={record};
  } catch(e) { window.__retryRun={error:String(e)}; }
})();return true;
"#,
        )?;
        let retried = wait_dom(
            app,
            "return {ready:!!window.__retryRun,...window.__retryRun};",
        )?;
        if retried["record"]["translations"]
            != serde_json::json!(["Synthetic translation en", "Synthetic translation ja"])
            || on_main(app, |_| {
                Ok(crate::platform::read_clipboard(|_| false)?.map(|capture| capture.payload))
            })? != Some(crate::platform::ClipboardPayload::Text(
                "Synthetic translation ja".into(),
            ))
        {
            return Err(format!("retry completion or copy check failed: {retried}"));
        }
        samples.push(
            serde_json::json!({"onlyFailedColumnRetried":true,"completedCopySucceeded":true}),
        );

        evaluate_dom(
            app,
            r#"
window.__nextRun=null;
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke;
  try {
    const {partial}=await invoke('translation_run',{...window.__partialArgs,text:'Synthetic split secondary'});
    await invoke('translation_copy',{scope:'standalone',part:'secondary'});
    let totalError;
    try{await invoke('translation_run',{...window.__partialArgs,text:'Synthetic split total failure'});}catch(e){totalError=String(e);}
    const heldArgs={...window.__partialArgs,text:'Synthetic held retry'};
    const held=(await invoke('translation_run',heldArgs)).partial;
    window.__nextRun={partial,totalError,held};
    window.__heldResult=null;
    invoke('translation_run',{...heldArgs,retryId:held.id}).then(value=>window.__heldResult={value}, error=>window.__heldResult={error:String(error)});
  } catch(e) {window.__nextRun={error:String(e)};}
})();return true;
"#,
        )?;
        let next = wait_dom(
            app,
            "return {ready:!!window.__nextRun,...window.__nextRun};",
        )?;
        if next["partial"]["translations"] != serde_json::json!(["", "Synthetic translation ja"])
            || next["partial"]["errors"]
                != serde_json::json!([crate::translation::ALL_ENGINES_FAILED, null])
            || next["totalError"] != crate::translation::ALL_ENGINES_FAILED
            || on_main(app, |_| {
                Ok(crate::platform::read_clipboard(|_| false)?.map(|capture| capture.payload))
            })? != Some(crate::platform::ClipboardPayload::Text(
                "Synthetic translation ja".into(),
            ))
        {
            return Err(format!(
                "secondary preservation or total error failed: {next}"
            ));
        }
        samples.push(serde_json::json!({"secondarySurvives":true,"doubleFailureRejected":true}));
        let state = app.state::<AppState>();
        let retrying = || {
            state
                .standalone_translation
                .pending
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|draft| draft.retrying)
        };
        for _ in 0..50 {
            if retrying() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !retrying() {
            return Err("held retry did not start".into());
        }
        evaluate_dom(
            app,
            r#"
window.__heldCopy=null;
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke;
  const retryId=window.__nextRun.held.id;
  try {
    await invoke('translation_copy',{scope:'standalone',part:'primary'});
    let doubleRetry;
    try { await invoke('translation_run',{...window.__partialArgs,text:'Synthetic held retry',retryId}); } catch(e) { doubleRetry=String(e); }
    await invoke('translation_cancel',{scope:'standalone'});
    window.__heldCopy={doubleRetry};
  } catch(e) {window.__heldCopy={error:String(e)};}
})();return true;
"#,
        )?;
        let during = wait_dom(
            app,
            "return {ready:!!window.__heldCopy,...window.__heldCopy};",
        )?;
        if during["doubleRetry"] != "invalid_argument"
            || on_main(app, |_| {
                Ok(crate::platform::read_clipboard(|_| false)?.map(|capture| capture.payload))
            })? != Some(crate::platform::ClipboardPayload::Text(
                "Synthetic translation en".into(),
            ))
        {
            return Err(format!(
                "copy or duplicate retry protection during failed-column retry: {during}"
            ));
        }
        samples.push(serde_json::json!({"copyDuringRetry":true,"duplicateRetryRejected":true}));
        let cancelled = wait_dom(
            app,
            "return {ready:!!window.__heldResult,...window.__heldResult};",
        )?;
        if cancelled["error"] != "cancelled" {
            return Err(format!(
                "cancelled retry did not report cancellation: {cancelled}"
            ));
        }
        samples.push(serde_json::json!({"inFlightRetryCancelled":true}));
        evaluate_dom(
            app,
            r#"
window.__alternateRun=null;
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke, args=window.__partialArgs;
  try {
    const {partial}=await invoke('translation_run',args);
    const mixed=await invoke('translation_run',{...args,retryId:partial.id,retryEngine:'google'});
    const full=await invoke('translation_run',{...args,text:'Synthetic split total failure',retryEngine:'google'});
    const snapshot=await invoke('app_snapshot');
    window.__alternateRun={mixed,full,engine:snapshot.translationEngine};
  } catch(e) {window.__alternateRun={error:String(e)};}
})();return true;
"#,
        )?;
        let swapped = wait_dom(
            app,
            "return {ready:!!window.__alternateRun,...window.__alternateRun};",
        )?;
        if swapped["mixed"]["translations"]
            != serde_json::json!([
                "Synthetic translation en",
                "Synthetic Google translation ja"
            ])
            || swapped["mixed"]["translation"]["targetEngines"]
                != serde_json::json!(["edge", "google"])
            || swapped["full"]["translations"]
                != serde_json::json!([
                    "Synthetic Google translation en",
                    "Synthetic Google translation ja"
                ])
            || swapped["engine"] != "edge"
        {
            return Err(format!(
                "alternate engine reran a successful column or changed the default: {swapped}"
            ));
        }
        samples.push(serde_json::json!({"failedColumnOnly":true,"providerProvenancePreserved":true,"totalFailureRecovered":true,"preferredEngineUnchanged":true}));
        Ok(())
    })();
    DomCase {
        name: "translation partial columns and retry through WKWebView IPC",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_right_control_dom(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| create(app, "translation").map(|_| ()))?;
        on_main(app, |app| {
            reset_standalone(app, crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH)
        })?;
        wait_dom(app, "return { ready: document.fonts.status === 'loaded' && !!document.querySelector('.source-bar-controls .language-picker') && !document.querySelector('.history-trigger'), fonts:document.fonts.status, error:document.querySelector('.global-error')?.textContent };")?;
        evaluate_dom(app,"const input=document.querySelector('.source-input');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,'');input.dispatchEvent(new Event('input',{bubbles:true}));return true;")?;
        wait_dom(
            app,
            "return {ready:document.querySelector('.source-input').value===''};",
        )?;
        evaluate_dom(
            app,
            "document.querySelector('.source-bar-controls .language-picker').click(); return true;",
        )?;
        wait_dom(
            app,
            "return { ready: !!document.querySelector('.language-options [role=option]') };",
        )?;
        evaluate_dom(app, "const option = [...document.querySelectorAll('.language-options [role=option]')].find(e => e.textContent === 'Chinese (Traditional)'); if (!option) throw Error('missing long source language'); option.click(); return true;")?;
        wait_dom(app, "return { ready: document.querySelector('.source-bar-controls .language-picker').textContent === 'Chinese (Traditional)' && !document.querySelector('.language-popover') && document.activeElement === document.querySelector('.source-input') };")?;
        // Empty-state Cmd+K opens ShortcutsPopover cleanly and Escape restores input focus (H3).
        evaluate_dom(app, "const input=document.querySelector('.source-input'); input.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', code: 'KeyK', metaKey: true, bubbles: true, cancelable: true })); return true;")?;
        wait_dom(app, "return { ready: !!document.querySelector('.history-shortcuts-panel[role=dialog]') && document.activeElement === document.querySelector('.history-shortcuts-panel') };")?;
        evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); return true;")?;
        wait_dom(app, "return { ready: !document.querySelector('.history-shortcuts-panel[role=dialog]') && document.activeElement === document.querySelector('.source-input') };")?;
        for width in [
            crate::model::STANDALONE_TRANSLATION_MIN_WIDTH,
            crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH,
            1080.0,
        ] {
            on_main(app, move |app| reset_standalone(app, width))?;
            settle_chrome_dom(app)?;
            samples.push(check_right_control_dom(app, width)?);
        }
        // Reset to default width (820pt), then verify 450ms auto-translate transitions to pure-text master-detail with flat bottom bar and full language labels.
        on_main(app, |app| {
            reset_standalone(app, crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH)
        })?;
        settle_chrome_dom(app)?;
        let expect_synthetic =
            std::env::var("NAMI_UI_TEST_CASE").as_deref() == Ok("translation-controls");
        evaluate_dom(app, "const input=document.querySelector('.source-input'); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,'Synthetic clipboard Command-T'); input.dispatchEvent(new Event('input',{bubbles:true})); return true;")?;
        let transition_script = if expect_synthetic {
            "const rows=[...document.querySelectorAll('.translation-result-row')]; const langs=[...document.querySelectorAll('.translation-result-row .translation-result-lang')]; const fullLangs=langs.length===3 && langs.every(el=>el.scrollWidth<=el.clientWidth+1); const pureDetail=!document.querySelector('.translation-detail-toolbar') && !document.querySelector('.translation-detail .clipboard-detail-metadata'); const footer=document.querySelector('.translation-footer'); const detailText=document.querySelector('.translation-detail .clipboard-detail-text')?.textContent ?? ''; return { ready: !document.querySelector('.translation-empty') && rows.length === 3 && fullLangs && pureDetail && !!footer && !!footer.querySelector('[data-action=language] button') && !!footer.querySelector('.translation-footer-meta[data-action=engine] button.translation-footer-engine') && !!footer.querySelector('.translation-footer-engine-chevron') && !footer.querySelector('.translation-footer-actions [data-action=engine]') && !footer.querySelector('[data-action=copy]') && !footer.querySelector('[data-action=paste]') && !!footer.querySelector('.history-shortcuts') && !!document.querySelector('.source-clear') && detailText.includes('Synthetic translation'), rowCount: rows.length, fullLangs, pureDetail, footerMeta: footer?.querySelector('.translation-footer-meta-text')?.textContent ?? '', detailText };"
        } else {
            "const rows=[...document.querySelectorAll('.translation-result-row')]; const langs=[...document.querySelectorAll('.translation-result-row .translation-result-lang')]; const fullLangs=langs.length===3 && langs.every(el=>el.scrollWidth<=el.clientWidth+1); const pureDetail=!document.querySelector('.translation-detail-toolbar') && !document.querySelector('.translation-detail .clipboard-detail-metadata'); const footer=document.querySelector('.translation-footer'); const alertText=document.querySelector('.translation-status [role=alert]')?.textContent ?? ''; return { ready: !document.querySelector('.translation-empty') && rows.length === 3 && fullLangs && pureDetail && !!footer && !!footer.querySelector('[data-action=language] button') && !!footer.querySelector('.translation-footer-meta[data-action=engine] button.translation-footer-engine') && !!footer.querySelector('.translation-footer-engine-chevron') && !footer.querySelector('.translation-footer-actions [data-action=engine]') && !footer.querySelector('[data-action=copy]') && !footer.querySelector('[data-action=paste]') && !!footer.querySelector('.history-shortcuts') && !!document.querySelector('.source-clear') && alertText.length > 0, rowCount: rows.length, fullLangs, pureDetail, footerMeta: footer?.querySelector('.translation-footer-meta-text')?.textContent ?? '', alertText };"
        };
        samples.push(wait_dom(app, transition_script)?);
        // Open shared shortcuts popover via Cmd+K, verify keycaps (Paste = ↵, Copy = ⌘ C, Switch Item = ↑ ↓ without slash separator, Close Window), verify Enter does not mutate draft, and verify outside pointerdown over Pin does not toggle Pin (H2, L1).
        evaluate_dom(app, "const input=document.querySelector('.source-input'); input.focus(); input.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', code: 'KeyK', metaKey: true, bubbles: true, cancelable: true })); return true;")?;
        wait_dom(
            app,
            "const panel=document.querySelector('.history-shortcuts-panel'); const rect=panel?.getBoundingClientRect(); const rows=[...(panel?.querySelectorAll('.history-shortcuts-row')??[])].map(r=>({label:r.querySelector('.history-shortcut-label')?.textContent,keys:[...r.querySelectorAll('kbd')].map(k=>k.textContent).join(' ')})); const copyRow=rows.find(r=>r.label==='Copy'); const pasteRow=rows.find(r=>r.label==='Paste'); const switchRow=rows.find(r=>r.label==='Switch Item'); const serviceRow=rows.find(r=>r.label==='Switch Translation Service'); const langRow=rows.find(r=>r.label==='Switch Language'); const hideRow=rows.find(r=>r.label==='Close Window'); const noSep=!panel?.querySelector('.history-shortcut-sep'); return { ready: !!panel && document.activeElement === panel && !!rect && rect.left >= 7 && rect.right <= innerWidth - 7 && copyRow?.keys === '⌘ C' && pasteRow?.keys === '↵' && switchRow?.keys === '↑ ↓' && serviceRow?.keys === '⇧ Tab' && langRow?.keys === 'Tab' && !!hideRow && noSep, copyKeys: copyRow?.keys, pasteKeys: pasteRow?.keys, switchKeys: switchRow?.keys, serviceKeys: serviceRow?.keys, langKeys: langRow?.keys, noSep };",
        )?;
        evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', bubbles: true, cancelable: true })); const pin=document.querySelector('.translation-pin'); pin.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, button: 0 })); pin.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 })); return true;")?;
        wait_dom(
            app,
            "const clear=document.querySelector('.source-clear'); const picker=document.querySelector('.source-bar-controls .language-picker'); const pin=document.querySelector('.translation-pin'); const primary=document.querySelector('.translation-result-row[data-item=primary]'); return { ready: !document.querySelector('.history-shortcuts-panel[role=dialog]') && document.querySelector('.source-input').value === 'Synthetic clipboard Command-T' && !!document.querySelector('.translation-body') && !!clear?.querySelector('svg') && !clear?.querySelector('.history-symbol') && !clear?.hasAttribute('data-tooltip') && !picker?.hasAttribute('data-tooltip') && !pin?.hasAttribute('data-tooltip') && pin?.getAttribute('aria-pressed') === 'true' && getComputedStyle(pin).backgroundColor === 'rgba(0, 0, 0, 0)' && document.activeElement === primary };",
        )?;
        // Clicking the bottom-left engine label opens the engine popover inside the viewport.
        evaluate_dom(
            app,
            "document.querySelector('.translation-footer-engine').click(); return true;",
        )?;
        wait_dom(
            app,
            "const panel=document.querySelector('.language-popover'); const rect=panel?.getBoundingClientRect(); const list=panel?.querySelector('.language-options'); const options=[...(panel?.querySelectorAll('[role=option]')??[])]; const first=options[0]; const compact=!!list && !!first && getComputedStyle(list).marginTop==='0px' && getComputedStyle(first).minHeight==='29px' && getComputedStyle(first).fontSize==='12px'; return { ready: !!panel && !!rect && rect.left >= 7 && rect.right <= innerWidth - 7 && options.length >= 2 && compact, compact };",
        )?;
        evaluate_dom(app, "const opts=[...document.querySelectorAll('.language-popover [role=option]')]; const second=opts[1]; second.dispatchEvent(new PointerEvent('pointermove', { bubbles: true, clientX: 60, clientY: 220 })); return true;")?;
        wait_dom(
            app,
            "const opts=[...document.querySelectorAll('.language-popover [role=option]')]; const actives=opts.filter(o=>o.dataset.active==='true'); return { ready: actives.length === 1 && actives[0] === opts[1] && document.activeElement === opts[1] };",
        )?;
        evaluate_dom(app, "document.querySelector('.language-popover').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); return true;")?;
        wait_dom(
            app,
            "return { ready: !document.querySelector('.language-popover') };",
        )?;
        if expect_synthetic {
            // While pinned, pressing Cmd+C copies the active item, announces via sr-only live region, and keeps the window open without footer Copy/Paste buttons.
            evaluate_dom(app, "const input=document.querySelector('.source-input'); input.focus(); input.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', code: 'KeyC', metaKey: true, bubbles: true, cancelable: true })); return true;")?;
            wait_dom(
                app,
                "return { ready: !document.querySelector('.translation-footer [data-action=copy]') && !document.querySelector('.translation-footer [data-action=paste]') && !document.querySelector('.translation-panel')?.hidden && document.querySelector('.translation-panel > .sr-only[aria-live=polite]')?.textContent === 'Copied to Clipboard' };",
            )?;
        }
        // Open flat footer language picker (no None option) and swap primary/secondary on duplicate pick.
        evaluate_dom(
            app,
            "document.querySelector('.translation-footer [data-action=language] button').click(); return true;",
        )?;
        wait_dom(
            app,
            "const options=[...document.querySelectorAll('.language-popover .language-options [role=option]')].map(e=>e.textContent); if(options.includes('None')) throw Error('None option must be removed'); return { ready: options.length > 0 };",
        )?;
        evaluate_dom(app, "const option = [...document.querySelectorAll('.language-popover .language-options [role=option]')].find(e => e.textContent === 'Chinese (Simplified)'); if (!option) throw Error('missing secondary swap target'); option.click(); return true;")?;
        wait_dom(
            app,
            "const langs=[...document.querySelectorAll('.translation-result-row .translation-result-lang')].map(e=>e.textContent); const primary=document.querySelector('.translation-result-row[data-item=primary]'); return { ready: !document.querySelector('.language-popover') && langs[0] === 'Chinese (Simplified)' && langs[1] === 'English' && langs[2] === 'Original' && document.activeElement === primary, langs };",
        )?;
        // Navigate result list with ArrowDown and ArrowUp while locking focus to the active result row.
        evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); return true;")?;
        wait_dom(
            app,
            "const secondary=document.querySelector('.translation-result-row[data-item=secondary]'); return { ready: secondary?.dataset.selected === 'true' && document.activeElement === secondary };",
        )?;
        evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); return true;")?;
        wait_dom(
            app,
            "return { ready: document.querySelector('.translation-result-row[data-selected=true]')?.dataset.item === 'source' };",
        )?;
        evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true })); document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true })); return true;")?;
        wait_dom(
            app,
            "return { ready: document.querySelector('.translation-result-row[data-selected=true]')?.dataset.item === 'primary' };",
        )?;
        // Focusing a result row via keyboard and clicking another row moves focus to the clicked row and keeps source input outline-free.
        evaluate_dom(app, "const primary=document.querySelector('.translation-result-row[data-item=primary]'); const secondary=document.querySelector('.translation-result-row[data-item=secondary]'); primary.focus(); secondary.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0, detail: 1 })); secondary.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0, detail: 1 })); return true;")?;
        wait_dom(
            app,
            "const input=document.querySelector('.source-input'); const primary=document.querySelector('.translation-result-row[data-item=primary]'); const secondary=document.querySelector('.translation-result-row[data-item=secondary]'); return { ready: secondary?.dataset.selected === 'true' && secondary.tabIndex === 0 && primary?.dataset.selected === undefined && primary?.tabIndex === -1 && document.activeElement === secondary && getComputedStyle(input).outlineStyle === 'none' };",
        )?;
        // Clicking a result row while the footer language dropdown is open must return focus to that result row without FloatingPanel stealing it back on rAF.
        evaluate_dom(app, "document.querySelector('.translation-footer [data-action=language] button').click(); return true;")?;
        wait_dom(
            app,
            "return { ready: !!document.querySelector('.language-popover') };",
        )?;
        let settle_dropdown_click = if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
            "requestAnimationFrame(() => requestAnimationFrame(() => { window.__rowDropdownSettled = true; }));"
        } else {
            "setTimeout(() => setTimeout(() => { window.__rowDropdownSettled = true; }, 0), 0);"
        };
        evaluate_dom(
            app,
            &format!("window.__rowDropdownSettled = false; const primary=document.querySelector('.translation-result-row[data-item=primary]'); primary.dispatchEvent(new PointerEvent('pointerdown', {{ bubbles: true, cancelable: true, button: 0 }})); primary.dispatchEvent(new MouseEvent('mousedown', {{ bubbles: true, cancelable: true, button: 0, detail: 1 }})); primary.dispatchEvent(new MouseEvent('click', {{ bubbles: true, cancelable: true, button: 0, detail: 1 }})); {settle_dropdown_click} return true;"),
        )?;
        wait_dom(
            app,
            "const primary=document.querySelector('.translation-result-row[data-item=primary]'); const active=document.activeElement; const selected=document.querySelector('.translation-result-row[data-selected=true]')?.dataset.item; const hasPopover=!!document.querySelector('.language-popover'); return { ready: window.__rowDropdownSettled === true && !hasPopover && selected === 'primary' && active === primary, settled: window.__rowDropdownSettled, hasPopover, selected, activeTag: active?.tagName, activeClass: active?.className };",
        )?;
        if expect_synthetic {
            // Minimum viewport (680 x 420) keeps preview readable (>= 70px) next to long Chinese (Simplified) label (M2).
            on_main(app, |app| {
                reset_standalone_size(
                    app,
                    crate::model::STANDALONE_TRANSLATION_MIN_WIDTH,
                    crate::model::STANDALONE_TRANSLATION_MIN_HEIGHT,
                )
            })?;
            settle_chrome_dom(app)?;
            samples.push(wait_dom(app, "const preview=document.querySelector('.translation-result-row[data-item=primary] .translation-result-preview'); const w=preview?.getBoundingClientRect().width ?? 0; return { ready: Math.abs(innerWidth - 680) < 1 && Math.abs(innerHeight - 420) < 1 && w >= 70, narrowPreviewWidth: w };")?);
            on_main(app, |app| {
                reset_standalone(app, crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH)
            })?;
            settle_chrome_dom(app)?;
            // Unpin and press Cmd+C: copying keeps the standalone translation window open without showing any HUD.
            evaluate_dom(
                app,
                "document.querySelector('.translation-pin').click(); return true;",
            )?;
            wait_dom(
                app,
                "return { ready: document.querySelector('.translation-pin')?.getAttribute('aria-pressed') === 'false' };",
            )?;
            evaluate_dom(app, "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', code: 'KeyC', metaKey: true, bubbles: true, cancelable: true })); return true;")?;
            wait_dom(
                app,
                "const hidden = document.querySelector('.translation-panel')?.hidden; const toast = document.querySelector('.clipboard-feedback-toast[data-feedback-kind=copied]')?.textContent; const srText = document.querySelector('.translation-panel > .sr-only[aria-live=polite]')?.textContent; return { ready: !hidden && toast === 'Copied' && srText === 'Copied to Clipboard', hidden, toast, srText };",
            )?;
            // Right-clicking a result row selects it and opens the context menu with Paste, Copy, Switch Translation Service (⇧Tab), and Switch Language (Tab).
            evaluate_dom(
                app,
                "const row=document.querySelector('.translation-result-row[data-item=secondary]'); row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 80, clientY: 120 })); return true;",
            )?;
            wait_dom(
                app,
                "const items=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].map(el=>el.querySelector('.record-menu-label')?.textContent?.trim()); const selected=document.querySelector('.translation-result-row[data-selected=true]')?.dataset.item; return { ready: selected === 'secondary' && items.length === 4 && items[0] === 'Paste Secondary' && items[1] === 'Copy Secondary' && items[2] === 'Switch Translation Service' && items[3] === 'Switch Secondary Language', selected, items };",
            )?;
            evaluate_dom(
                app,
                "const copyBtn=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent?.trim()==='Copy Secondary'); copyBtn.click(); return true;",
            )?;
            wait_dom(
                app,
                "const menuOpen=!!document.querySelector('.record-context-menu'); const secondary=document.querySelector('.translation-result-row[data-item=secondary]'); const toast = document.querySelector('.clipboard-feedback-toast[data-feedback-kind=copied]')?.textContent; const srText = document.querySelector('.translation-panel > .sr-only[aria-live=polite]')?.textContent; return { ready: !menuOpen && document.activeElement === secondary && toast === 'Copied' && srText === 'Copied to Clipboard', menuOpen, toast, srText };",
            )?;
            on_main(app, |app| {
                reset_standalone(app, crate::model::STANDALONE_TRANSLATION_DEFAULT_WIDTH)
            })?;
            settle_chrome_dom(app)?;
        }
        // Clicking top-bar clear button returns cleanly to empty state while keeping the permanent footer visible (H3, L3).
        evaluate_dom(
            app,
            "document.querySelector('.source-clear').click(); return true;",
        )?;
        wait_dom(
            app,
            "return { ready: document.querySelector('.source-input').value === '' && !document.querySelector('.source-clear') && !!document.querySelector('.translation-empty') && document.querySelector('.translation-empty-label')?.textContent === 'Type to translate' && !!document.querySelector('.translation-footer') && !document.querySelector('.translation-footer [data-action=language]') && document.querySelectorAll('.translation-result-row').length === 0 && document.activeElement === document.querySelector('.source-input') };",
        )?;
        // Minimum viewport (680 x 420) keeps source language popover below header trigger and inside viewport (M2).
        on_main(app, |app| {
            reset_standalone_size(
                app,
                crate::model::STANDALONE_TRANSLATION_MIN_WIDTH,
                crate::model::STANDALONE_TRANSLATION_MIN_HEIGHT,
            )
        })?;
        settle_chrome_dom(app)?;
        evaluate_dom(
            app,
            "document.querySelector('.source-bar-controls .language-picker').click(); return true;",
        )?;
        samples.push(wait_dom(app, "const trigger = document.querySelector('.source-bar-controls .language-picker'); const tRect = trigger?.getBoundingClientRect(); const panel = document.querySelector('.language-popover'); const rect = panel?.getBoundingClientRect(); const search = panel?.querySelector('.language-search'); const list = panel?.querySelector('.language-options'); const compactSearch = !!search && !!list && Math.abs(search.getBoundingClientRect().height - 30) <= 1 && getComputedStyle(list).marginTop === '4px' && list.dataset.scrollable === 'true'; return { ready: !!panel && !!rect && !!tRect && compactSearch, sourceMenuInsideViewport: !!rect && rect.left >= 7 && rect.right <= innerWidth - 7 && rect.bottom <= innerHeight - 7, sourceMenuBelowHeader: !!rect && !!tRect && panel.dataset.side === 'bottom' && rect.top >= tRect.bottom, compactSearch }; ")?);
        if samples.last().unwrap()["sourceMenuInsideViewport"] != true
            || samples.last().unwrap()["sourceMenuBelowHeader"] != true
        {
            return Err(format!(
                "source menu extends outside or covers header at 680x420: {}",
                samples.last().unwrap()
            ));
        }
        evaluate_dom(app, "document.querySelector('.language-popover').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })); return true;")?;
        wait_dom(
            app,
            "return { ready: !document.querySelector('.language-popover') };",
        )?;
        // Auto-translate after 450ms pause validates over-limit input automatically.
        on_main(app, |app| show(app, "translation"))?;
        evaluate_dom(app, "const input = document.querySelector('.source-input'); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(input, 'x'.repeat(100001)); input.dispatchEvent(new Event('input', {bubbles:true})); return true;")?;
        samples.push(wait_dom(app, "const status = document.querySelector('.translation-status'); return { ready: !!status, translatedNotice: status?.textContent }; ")?);
        if !samples.last().unwrap()["translatedNotice"]
            .as_str()
            .unwrap_or_default()
            .contains("Input limit:")
        {
            return Err("auto-translate did not report over-limit input".into());
        }
        Ok::<(), String>(())
    })();
    DomCase {
        name: "real WK standalone master-detail: pure React header, 3-row list, swap, narrow menu and auto-translate validation",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn check_right_control_dom(app: &AppHandle, width: f64) -> Result<serde_json::Value, String> {
    let script = format!(
        r#"
        const controls = document.querySelector('.source-bar-controls');
        const source = controls.querySelector('.language-picker');
        const pin = controls.querySelector('.translation-pin');
        const input = document.querySelector('.source-input');
        const empty = document.querySelector('.translation-empty');
        const s = source.getBoundingClientRect(), i = input.getBoundingClientRect(), p = pin.getBoundingClientRect();
        const rows = [...document.querySelectorAll('.translation-result-row')];
        const footer = document.querySelector('.translation-footer');
        const hasFooter = !!footer && !!footer.querySelector('.translation-footer-engine') && !!footer.querySelector('.history-shortcuts') && !footer.querySelector('[data-action=language]') && !footer.querySelector('[data-action=copy]') && !footer.querySelector('[data-action=paste]');
        return {{ ready: Math.abs(innerWidth - {width}) < .01 && i.right <= s.left - 1 && s.right <= p.left + 1,
            width: innerWidth, native: document.documentElement.dataset.native,
            sourceVisible: getComputedStyle(source).visibility === 'visible' && s.width > 0,
            pinVisible: getComputedStyle(pin).visibility === 'visible' && p.width > 0,
            emptyVisible: !!empty && !!empty.querySelector('.translation-empty-art') && empty.querySelector('.translation-empty-label')?.textContent === 'Type to translate',
            rowCount: rows.length, hasFooter, sourceLabel: source.textContent }};
    "#
    );
    let value = wait_dom(app, &script)?;
    if value["sourceVisible"] != true
        || value["pinVisible"] != true
        || value["emptyVisible"] != true
        || value["rowCount"] != 0
        || value["hasFooter"] != true
    {
        return Err(format!(
            "standalone empty-state layout invariant violated: {value}"
        ));
    }
    if value["native"] != "true" {
        return Err("DOM test did not load the native stylesheet".into());
    }
    Ok(value)
}

fn clipboard_host(app: &AppHandle) -> Result<Window, String> {
    create(app, "clipboard")?;
    {
        let state = app.state::<AppState>();
        state.windows.lock().unwrap().show_clipboard();
    }
    apply_clipboard(app)?;
    Ok(app
        .get_webview("clipboard")
        .ok_or("missing clipboard view")?
        .window())
}

fn wait_motion(app: &AppHandle) -> Result<(), String> {
    for _ in 0..100 {
        if on_main(app, |app| {
            Ok(app
                .state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .motion_anchor
                .is_none())
        })? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("real animation driver did not settle".into())
}

fn run_resize_hit_targets(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| reset(app, 360.0, 920.0))?;
        let sample = on_main(app, |app| {
            let window = app.get_window("clipboard").ok_or("window_unavailable")?;
            let stage = clipboard_stage(&window)?;
            unsafe {
                let bounds: objc2_foundation::NSRect = objc2::msg_send![&*stage, bounds];
                let divider: *mut AnyObject = objc2::msg_send![&*stage, viewWithTag: 206isize];
                for y in [12.0, bounds.size.height / 2.0, bounds.size.height - 12.0] {
                    for x in [355.0, 360.0, 365.0] {
                        let hit: *mut AnyObject =
                            objc2::msg_send![&*stage, hitTest: objc2_foundation::NSPoint::new(x,y)];
                        if hit != divider {
                            return Err(format!("seam missed at {x},{y}"));
                        }
                    }
                }
                for (x, y) in [
                    (6.0, 100.0),
                    (bounds.size.width - 6.0, 100.0),
                    (100.0, 6.0),
                    (100.0, bounds.size.height - 6.0),
                ] {
                    let hit: *mut AnyObject =
                        objc2::msg_send![&*stage, hitTest: objc2_foundation::NSPoint::new(x,y)];
                    let edge: bool = !hit.is_null()
                        && objc2::msg_send![hit, respondsToSelector: objc2::sel!(resizeDirectionAtPoint:)];
                    if !edge {
                        return Err(format!("outer edge missed at {x},{y}"));
                    }
                }
                for (x, y) in [
                    (12.0, 12.0),
                    (12.0, bounds.size.height - 12.0),
                    (bounds.size.width - 12.0, 12.0),
                    (bounds.size.width - 12.0, bounds.size.height - 12.0),
                    (360.0, 4.0),
                    (360.0, bounds.size.height - 4.0),
                ] {
                    let hit: *mut AnyObject =
                        objc2::msg_send![&*stage,hitTest:objc2_foundation::NSPoint::new(x,y)];
                    let edge: bool = !hit.is_null()
                        && objc2::msg_send![hit,respondsToSelector:objc2::sel!(resizeDirectionAtPoint:)];
                    if !edge {
                        return Err(format!("corner or outer-edge priority missed at {x},{y}"));
                    }
                }
                Ok(
                    serde_json::json!({"seamSamples":9,"outerEdgeSamples":4,"cornerAndPrioritySamples":6,"wordmarkDraggable":true}),
                )
            }
        })?;
        samples.push(sample);
        for mode in 0..3 {
            samples.push(on_main(app, move |app| {
                if mode == 2 {
                    reset_standalone(app, 920.0)?;
                } else {
                    reset(app, 360.0, 920.0)?;
                    if mode == 1 {
                        app.state::<AppState>()
                            .windows
                            .lock()
                            .unwrap()
                            .clipboard_detail_visible = false;
                        layout_clipboard(app, false)?;
                    }
                }
                let before = geometry(app)?;
                let window = app
                    .get_window(if mode == 2 {
                        "translation"
                    } else {
                        "clipboard"
                    })
                    .ok_or("window_unavailable")?;
                native_resize::test_drag(&window, objc2_foundation::NSPoint::new(6.0,100.0), objc2_foundation::NSPoint::new(48.0,0.0))?;
                let after = geometry(app)?;
                equal(after.window_right,before.window_right,"grab band preserves opposite edge")?;
                equal(after.window_width,before.window_width-48.0,"grab band drag changes width")?;
                if mode == 0 {
                    equal(after.history_width,before.history_width-48.0,"left grab band resizes clipboard list width")?;
                    equal(after.translation_width,before.translation_width,"left grab band preserves detail width")?;
                    after.adjacent()?;
                }
                if mode == 1 { equal(after.history_width,after.window_width,"clipboard-only grab band uses full width")?; }
                if mode == 2 {
                    let stage = standalone_translation_stage(&window)?;
                    unsafe {
                        let bounds: objc2_foundation::NSRect=objc2::msg_send![&*stage,bounds];
                        let hit:*mut AnyObject=objc2::msg_send![&*stage,hitTest:objc2_foundation::NSPoint::new(bounds.size.width-6.0,100.0)];
                        let edge:bool=!hit.is_null() && objc2::msg_send![hit,respondsToSelector:objc2::sel!(resizeDirectionAtPoint:)];
                        if !edge { return Err("resize hit target did not follow the new window bounds".into()); }
                        let _:()=objc2::msg_send![hit,resetCursorRects];
                    }
                } else {
                    let stage=clipboard_stage(&window)?;
                    unsafe {
                        let bounds: objc2_foundation::NSRect=objc2::msg_send![&*stage,bounds];
                        let hit:*mut AnyObject=objc2::msg_send![&*stage,hitTest:objc2_foundation::NSPoint::new(bounds.size.width-6.0,100.0)];
                        let edge:bool=!hit.is_null() && objc2::msg_send![hit,respondsToSelector:objc2::sel!(resizeDirectionAtPoint:)];
                        if !edge { return Err("resize hit target did not follow the new window bounds".into()); }
                        let _:()=objc2::msg_send![&*stage,resetCursorRects];
                        let _:()=objc2::msg_send![hit,resetCursorRects];
                        if mode != 0 {
                            let seam:*mut AnyObject=objc2::msg_send![&*stage,viewWithTag:206isize];
                            let hit:*mut AnyObject=objc2::msg_send![&*stage,hitTest:objc2_foundation::NSPoint::new(300.0,100.0)];
                            if hit == seam { return Err("hidden divider still captures input".into()); }
                        }
                    }
                }
                Ok(serde_json::json!({"mode":mode,"beforeWidth":before.window_width,"afterWidth":after.window_width}))
            })?);
        }
        Ok::<(), String>(())
    })();
    DomCase {
        name: "native resize hit targets: both sides of seam and all outer edges",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_source_editing(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| reset_standalone(app, 920.0))?;
        evaluate_dom(app, "const input=document.querySelector('.source-input'); input.focus(); input.select(); document.execCommand('insertText', false, ''); return true;")?;
        for (text, expected) in [("a", "a"), ("b", "ab"), ("c", "abc")] {
            evaluate_dom(app, &format!("document.execCommand('insertText', false, {text:?}); window.__sourceEditReady=false; requestAnimationFrame(()=>requestAnimationFrame(()=>window.__sourceEditReady=true)); return true;"))?;
            let sample = wait_dom(app, "const input=document.querySelector('.source-input'); return {ready:window.__sourceEditReady, value:input.value, start:input.selectionStart, end:input.selectionEnd};")?;
            if sample["value"] != expected || sample["start"] != expected.len() {
                return Err(format!(
                    "sequential typing reversed or moved the caret: {sample}"
                ));
            }
            samples.push(sample);
        }
        evaluate_dom(app, "const input=document.querySelector('.source-input'); input.setSelectionRange(1,2); document.execCommand('insertText', false, 'X'); input.setSelectionRange(0,0); window.__sourceEditReady=false; requestAnimationFrame(()=>requestAnimationFrame(()=>window.__sourceEditReady=true)); return true;")?;
        let sample = wait_dom(app, "const input=document.querySelector('.source-input'); return {ready:window.__sourceEditReady, value:input.value, start:input.selectionStart, end:input.selectionEnd};")?;
        if sample["value"] != "aXc" || sample["start"] != 0 || sample["end"] != 0 {
            return Err(format!(
                "editing overwrote the newer caret position: {sample}"
            ));
        }
        samples.push(sample);
        Ok::<(), String>(())
    })();
    DomCase {
        name: "source editing: sequential text, replacement and caret ownership in WKWebView",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_translation_settings(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let visible = std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1");
    let result = (|| {
        on_main(app, move |app| {
            let window = create(app, "settings")?;
            window
                .set_size(tauri::LogicalSize::new(760.0, 640.0))
                .map_err(|_| "window_size")?;
            if visible {
                show(app, "settings")?;
            }
            Ok(())
        })?;
        wait_view_dom(
            app,
            "settings",
            r#"const nav=document.querySelector('button[aria-label="Translation"]');if(!nav)return {ready:false};if(!nav.hasAttribute('aria-current'))nav.click();return {ready:!!document.querySelector('#translation-proxy-url')};"#,
        )?;
        on_main(app, |app| {
            create(app, "settings")?
                .set_size(tauri::LogicalSize::new(460.0, 640.0))
                .map_err(|_| "window_size".to_owned())
        })?;
        samples.push(wait_view_dom(app, "settings", r#"
if(!matchMedia('(max-width: 480px)').matches)return {ready:false};
const field=document.querySelector('#translation-proxy-url'), toggle=document.querySelector('#translation-proxy-enabled');
const row=toggle.parentElement, page=document.querySelector('.settings-content');
const box=node=>node.getBoundingClientRect(), address=box(field), checkbox=box(toggle);
if(Math.abs(address.left+address.width/2-box(row).left-box(row).width/2)>.5||box(row.querySelector('.settings-field-content')).bottom>address.top||Math.abs(checkbox.top+checkbox.height/2-address.top-address.height/2)>.1||address.width<170||address.width>240||page.scrollWidth!==page.clientWidth)throw Error('narrow proxy layout crowds the address or spills outside its page');
return {ready:true,narrowAddressWidth:address.width};
"#)?);
        on_main(app, |app| {
            create(app, "settings")?
                .set_size(tauri::LogicalSize::new(760.0, 640.0))
                .map_err(|_| "window_size".to_owned())
        })?;
        wait_view_dom(app, "settings", "return {ready:innerWidth>700};")?;
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('#translation-proxy-enabled').click();return true;"#,
        )?;
        samples.push(wait_view_dom(app, "settings", r#"const field=document.querySelector('#translation-proxy-url'), toggle=document.querySelector('#translation-proxy-enabled'), page=document.querySelector('.settings-content');return {ready:field.getAttribute('aria-invalid')==='true'&&!toggle.checked&&page.scrollWidth===page.clientWidth,rejectedEmpty:!toggle.checked,horizontalOverflow:page.scrollWidth-page.clientWidth};"#)?);
        evaluate_view_dom(
            app,
            "settings",
            r#"const field=document.querySelector('#translation-proxy-url');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(field,'http://proxy.example.test:8080');field.dispatchEvent(new Event('input',{bubbles:true}));return true;"#,
        )?;
        samples.push(evaluate_view_dom(app, "settings", r#"
const field=document.querySelector('#translation-proxy-url'), row=field.parentElement;
const address=field.getBoundingClientRect(), bounds=row.getBoundingClientRect();
const save=row.querySelector('button[type=submit]'), checkbox=row.querySelector('input[type=checkbox]');
if(save||Math.abs(address.left+address.width/2-bounds.left-bounds.width/2)>.5||address.right>=checkbox.getBoundingClientRect().left)throw Error('editing proxy must not render a Save button, shift the input, or overlap the checkbox');
return {centeredWhileEditing:true};
"#)?);
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('#translation-proxy-enabled').click();return true;"#,
        )?;
        samples.push(wait_view_dom(app, "settings", r#"const field=document.querySelector('#translation-proxy-url'), toggle=document.querySelector('#translation-proxy-enabled');return {ready:toggle.checked&&!field.readOnly&&field.getAttribute('aria-invalid')==='false',enabled:toggle.checked};"#)?);
        let state = app.state::<AppState>();
        if state.translation_preferences.lock().unwrap().proxy_url
            != "http://proxy.example.test:8080"
        {
            return Err("proxy was enabled without the submitted address".into());
        }
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('#translation-proxy-enabled').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!document.querySelector('#translation-proxy-enabled').checked&&!document.querySelector('#translation-proxy-url').readOnly};"#,
        )?;
        let styles = evaluate_view_dom(
            app,
            "settings",
            r#"
const controls=[...document.querySelectorAll('.settings-dropdown')];
if(document.querySelector('.settings-recorder'))throw Error('translation preferences still contain shortcut recorders');
const transparent='rgba(0, 0, 0, 0)', idle=controls.filter(control=>!control.matches(':hover, :focus-visible'));
if(!idle.length||idle.some(control=>getComputedStyle(control).backgroundColor!==transparent||getComputedStyle(control).borderTopColor!==transparent))throw Error('idle controls still draw a surface or boundary');
const title=parseFloat(getComputedStyle(document.querySelector('.settings-page h1')).fontSize);
const headings=[...document.querySelectorAll('.settings-page h2')].map(h=>parseFloat(getComputedStyle(h).fontSize));
if(title!==22||headings.some(size=>size!==16)||document.querySelector('.settings-page :is(h1,h2) svg'))throw Error('settings titles must use a compact, text-only hierarchy');
const groups=[...document.querySelectorAll('.settings-group')];
if(groups.some(group=>getComputedStyle(group).borderTopWidth!=='0px'||getComputedStyle(group).backgroundColor===transparent))throw Error('settings groups must use fill without an enclosing line');
const divider=getComputedStyle(document.querySelector('.settings-field + .settings-field')).borderTopWidth;
if(divider!=='1px')throw Error('row separators were removed');
const proxy=document.querySelector('#translation-proxy-url'), toggle=document.querySelector('#translation-proxy-enabled');
const row=toggle.closest('.settings-field'), label=row.querySelector('.settings-field-content');
const box=node=>node.getBoundingClientRect(), checkbox=box(toggle), address=box(proxy);
if(row!==proxy.closest('.settings-field')||toggle.checked||proxy.readOnly||getComputedStyle(row).opacity!=='1')throw Error('the disabled proxy should retain an editable address in the same row');
if(checkbox.width!==16||checkbox.height!==16||Math.abs(checkbox.right-box(row).right)>.1||box(label).right>=address.left||address.right>=checkbox.left||Math.abs(checkbox.top+checkbox.height/2-address.top-address.height/2)>.1)throw Error('proxy label, address and checkbox do not align in one row');
if(address.width>240||address.width<200||Math.abs(address.left+address.width/2-box(row).left-box(row).width/2)>.5||getComputedStyle(proxy).textAlign!=='center')throw Error('proxy input and its text must be centered in the row');
const sectionHeadings=[...document.querySelectorAll('.settings-section-heading')];
if(sectionHeadings.length!==2||sectionHeadings.some(heading=>box(heading).height!==28))throw Error('translation must use the shared settings section heading');
proxy.blur();
const idleProxyBackground=getComputedStyle(proxy).backgroundColor;
proxy.focus({preventScroll:true});
const proxyStyle=getComputedStyle(proxy), proxyFocused=proxy.matches(':focus');
if(document.activeElement!==proxy||proxyStyle.outlineStyle!=='none'||(proxyFocused&&proxyStyle.backgroundColor===idleProxyBackground))throw Error('proxy focus must use a tinted background without an outer outline');
const control=controls.find(item=>!item.matches(':hover'));
control.focus({preventScroll:true});
const focus=getComputedStyle(control);
const focusVisible=control.matches(':focus-visible');
if(document.activeElement!==control||focus.outlineStyle!=='none'||focus.borderTopColor!==transparent||focus.textDecorationLine!=='none'||(focusVisible&&focus.backgroundColor===transparent))throw Error('keyboard focus must use background without a frame or underline');
return {title,headings,cards:groups.length,divider,proxyFocused,focusVisible,focusBackground:focus.backgroundColor};
"#,
        )?;
        if visible && (styles["proxyFocused"] != true || styles["focusVisible"] != true) {
            return Err(format!(
                "visible proxy input or dropdown did not show focus: {styles}"
            ));
        }
        samples.push(styles);
        evaluate_view_dom(
            app,
            "settings",
            "document.querySelector('.settings-dropdown').click();return true;",
        )?;
        samples.push(wait_view_dom(app, "settings", r#"
const popup=document.querySelector('.settings-popover');if(!popup)return {ready:false};
const option=popup.querySelector('button[data-active=true]');if(!option)return {ready:false};
if(getComputedStyle(popup).borderTopWidth!=='0px'||getComputedStyle(option).outlineStyle!=='none')throw Error('settings picker still draws an enclosing or focus line');
option.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
return {ready:true,framelessPicker:true};
"#)?);
        wait_view_dom(
            app,
            "settings",
            r#"
const nav=document.querySelector('button[aria-label="HotKey"]');if(!nav)return {ready:false};
if(!nav.hasAttribute('aria-current'))nav.click();
return {ready:!!document.querySelector('#record-shortcuts-heading')};
"#,
        )?;
        if visible {
            wait_view_dom(app, "settings", "return {ready:document.hasFocus()};")?;
        }
        let clear_style = evaluate_view_dom(
            app,
            "settings",
            r#"
const recorder=document.querySelector('[aria-label="Open Translation shortcut"]'), row=recorder.parentElement;
const restore=document.querySelector('#record-shortcuts-heading + button'), transparent='rgba(0, 0, 0, 0)';
for(const control of [recorder,restore].filter(node=>!node.matches(':hover, :focus-visible'))) {
  const style=getComputedStyle(control);
  if(style.backgroundColor!==transparent||style.borderTopColor!==transparent)throw Error('idle shortcut controls still draw a surface or boundary');
}
const clear=row.querySelector('.settings-clear');
if(!row.matches(':hover')&&getComputedStyle(clear).opacity!=='0')throw Error('clear action is visible on an idle recorder');
clear.focus({preventScroll:true});
const clearFocus=getComputedStyle(clear);
const focusVisible=clear.matches(':focus-visible');
if(document.activeElement!==clear||clearFocus.backgroundColor!==transparent||clearFocus.borderTopColor!==transparent||(focusVisible&&(clearFocus.opacity!=='1'||clearFocus.outlineStyle==='none')))throw Error('clear action must keep a keyboard focus indicator without a button surface');
const long=document.querySelector('[aria-label="Pin / Unpin shortcut"]');
const bounds=button=>button.getBoundingClientRect(), keyWidth=button=>bounds(button.querySelector('.keycaps')).width;
const shortWidth=bounds(recorder).width, longWidth=bounds(long).width;
if(shortWidth-keyWidth(recorder)>34||Math.abs((longWidth-shortWidth)-(keyWidth(long)-keyWidth(recorder)))>.1||longWidth<=shortWidth)throw Error('shortcut controls do not fit their keycaps');
const layout=bounds(row.closest('.settings-shortcut-row')), label=bounds(row.previousElementSibling), checkbox=bounds(row.nextElementSibling);
if(Math.abs(label.left-layout.left)>.1||label.right>bounds(recorder).left||checkbox.width!==16||Math.abs(checkbox.right-layout.right)>.1)throw Error('shortcut row is not laid out as name, recorder, checkbox: '+JSON.stringify({layout,label,recorder:bounds(recorder),checkbox}));
window.__shortcutRect=bounds(recorder).toJSON();
recorder.click();
return {focusVisible};
"#,
        )?;
        if visible && clear_style["focusVisible"] != true {
            return Err("visible clear button did not show keyboard focus".into());
        }
        let suspended = || {
            state
                .shortcuts_suspended
                .load(std::sync::atomic::Ordering::SeqCst)
        };
        for _ in 0..40 {
            if suspended() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !suspended() {
            return Err("recording did not suspend global shortcuts".into());
        }
        samples.push(wait_view_dom(app, "settings", r#"
const recorder=document.querySelector('[aria-label="Open Translation shortcut"]'), prompt=recorder.querySelector('.settings-recorder-prompt');
if(!prompt)return {ready:false};
const before=window.__shortcutRect, after=recorder.getBoundingClientRect();
const anchored=Math.abs(before.left-after.left)<.1&&['y','height'].every(key=>Math.abs(before[key]-after[key])<.1);
const clear=getComputedStyle(recorder.parentElement.querySelector('.settings-clear'));
if(clear.backgroundColor!=='rgba(0, 0, 0, 0)'||clear.borderTopColor!=='rgba(0, 0, 0, 0)')throw Error('clear action draws a surface during recording');
if(!anchored||after.width-prompt.getBoundingClientRect().width>34||clear.opacity!=='1'||recorder.querySelector('.keycaps')||prompt.textContent!=='Press shortcut')throw Error('shortcut recording loses alignment or fails to fit the prompt');
return {ready:true,anchored,idleWidth:before.width,recordingWidth:after.width};
"#)?);
        if visible {
            on_main(app, |app| hide(app, "settings"))?;
            let destroyed = on_main(app, |app| Ok(app.get_window("settings").is_none()))?;
            if !destroyed {
                return Err("closing settings did not destroy its window".into());
            }
        } else {
            evaluate_view_dom(
                app,
                "settings",
                "window.dispatchEvent(new FocusEvent('blur'));return true;",
            )?;
        }
        for _ in 0..40 {
            if !suspended() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if suspended() {
            return Err("settings deactivation left global shortcuts suspended".into());
        }
        samples.push(serde_json::json!({"nativeWindowDeactivation": visible, "recordingEnded": !suspended()}));
        on_main(app, |app| show(app, "settings"))?;
        wait_view_dom(
            app,
            "settings",
            r#"
const nav=document.querySelector('button[aria-label="HotKey"]');if(!nav)return {ready:false};
if(!nav.hasAttribute('aria-current'))nav.click();
return {ready:document.hasFocus()&&!!document.querySelector('[aria-label="Pin / Unpin Window shortcut"]')&&!document.querySelector('#translation-shortcuts-heading')};
"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
const recorder=document.querySelector('[aria-label="Pin / Unpin Window shortcut"]');recorder.scrollIntoView();recorder.click();
recorder.dispatchEvent(new KeyboardEvent('keydown',{key:'Meta',code:'MetaLeft',bubbles:true,cancelable:true}));
return true;
"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:document.querySelector('[aria-label="Pin / Unpin Window shortcut"]')?.getAttribute('aria-pressed')==='true'};"#,
        )?;
        post_window_key(app, "settings", 8, 1 << 20, "c", "c", false)?;
        samples.push(wait_view_dom(app,"settings", r#"
const recorder=document.querySelector('[aria-label="Pin / Unpin Window shortcut"]');return {ready:recorder?.textContent==='⌘C',recorded:recorder?.textContent};
"#)?);
        Ok::<(), String>(())
    })();
    DomCase {
        name: "translation settings: proxy validation and shortcut capture in WKWebView",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_capture_setting(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| {
            crate::tray_menu::build(app).map_err(|err| err.to_string())?;
            create(app, "translation")?;
            let window = create(app, "settings")?;
            if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
                window.show().map_err(|_| "window_show")?;
                window.set_focus().map_err(|_| "window_focus")?;
            }
            Ok(())
        })?;
        let mut ready = false;
        for _ in 0..80 {
            let value = evaluate_view_dom(app, "settings", "const button=[...document.querySelectorAll('.settings-sidebar nav button')].find(button=>button.textContent==='Clipboard');if(!button)return {ready:false};button.click();return {ready:true};")?;
            if value["ready"] == true {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !ready {
            return Err("settings clipboard navigation did not connect".into());
        }
        samples.push(wait_view_dom(app, "settings", r#"
const capture=document.querySelector('#clipboard-capture-heading'), ignoreRules=document.querySelector('#clipboard-ignore-rules-heading');
const row=document.querySelector('.clipboard-recording-types .settings-field');
const list=document.querySelector('.clipboard-excluded-list');
if(!row||!ignoreRules||!list)return {ready:false};
const section=ignoreRules.closest('section');
const blocks=[...section.querySelectorAll('.clipboard-ignore-block')];
const addButtons=[...section.querySelectorAll('.clipboard-ignore-add')];
const chips=[...list.querySelectorAll('.clipboard-ignore-chip')];
const rowSize=parseFloat(getComputedStyle(row).fontSize), sizes=[capture,ignoreRules].map(heading=>parseFloat(getComputedStyle(heading).fontSize));
const clean=!section.textContent.includes('Checks the active app only.')&&!section.querySelector('.clipboard-tip-trigger');
const sizesOfIcons=[...list.querySelectorAll('img.clipboard-excluded-icon')].filter(img=>img.naturalWidth).map(img=>[img.naturalWidth,img.naturalHeight]);
if(!sizesOfIcons.length)return {ready:false,iconCount:list.querySelectorAll('img').length};
if(sizesOfIcons.some(size=>Math.max(...size)>40))throw Error('excluded app icon exceeds the thumbnail size');
if(blocks.length!==4||section.querySelectorAll('.settings-group').length!==1||addButtons.length!==3||section.querySelector('.clipboard-rule-input'))throw Error('ignore rules must group apps, pasteboard types, regex, and privacy presets into one card with on-demand inputs');
const addRights=addButtons.map(btn=>btn.getBoundingClientRect().right);
if(addRights.some(right=>Math.abs(right-addRights[0])>0.5))throw Error('ignore rule add buttons must share a right edge');
if(chips.length>=2&&Math.abs(chips[0].getBoundingClientRect().top-chips[1].getBoundingClientRect().top)>1)throw Error('excluded app chips should flow inline');
if(capture.parentElement.querySelector('[role=switch]')||sizes.some(size=>size<=rowSize)||!clean)throw Error('clipboard section hierarchy or disclosure is incorrect');
if(document.querySelector('.settings-recorder'))throw Error('clipboard preferences still contain shortcut recorders');
if(document.querySelector('[aria-label^="When Activating an Item"]')||!document.querySelector('button[aria-label="Automatic Paste Format: Keep Original Formatting"]'))throw Error('clipboard settings must keep paste format without the activation dropdown');
const icons=[...document.querySelectorAll('.clipboard-settings .clipboard-icon-button')];
const iconColor=getComputedStyle(icons[0]).color;
if(icons.length<2||iconColor===getComputedStyle(row).color||icons.some(icon=>getComputedStyle(icon).color!==iconColor))throw Error('app remove and storage refresh must share a muted icon color');
window.__clipboardMutedIcon=iconColor;
addButtons[1].click();
return {ready:true,sizes,rowSize,clean,sizesOfIcons,iconColor};
"#)?);
        samples.push(wait_view_dom(app, "settings", r#"
const input=document.querySelector('#clipboard-ignore-rules-heading')?.closest('section')?.querySelector('.clipboard-rule-input');
if(!input||document.activeElement!==input)return {ready:false};
input.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));
return {ready:true,placeholder:input.placeholder};
"#)?);
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!document.querySelector('.clipboard-rule-input')};"#,
        )?;
        samples.push(wait_view_dom(app, "settings", r#"
const types=[...document.querySelectorAll('.clipboard-recording-types .settings-checkbox')];
if(types.length!==3||document.querySelector('#clipboard-image-index-heading')||document.querySelector('[aria-label="Index image text automatically"]'))return {ready:false};
const right=types[0].getBoundingClientRect().right, recordingRight=types.map(box=>box.getBoundingClientRect().right);
if(recordingRight.some(value=>Math.abs(value-right)>0.25))throw Error(`clipboard checkboxes must share a right edge: ${recordingRight} vs ${right}`);
return {ready:true,recordingRight};
"#)?);
        let state = app.state::<AppState>();
        {
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("missing_test_database")?;
            for (id, is_favorite, is_pinned) in [
                ("settings-regular", false, false),
                ("settings-favorite", true, false),
                ("settings-pinned", false, true),
                ("settings-both", true, true),
            ] {
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    text: format!("Synthetic {id}"),
                    date: "2020-01-01T00:00:00Z".into(),
                    is_favorite,
                    is_pinned,
                    source_app: None,
                    image_path: None,
                    fingerprint: id.into(),
                })?;
            }
        }
        samples.push(wait_view_dom(
            app,
            "settings",
            r#"
const section=document.querySelector('#clipboard-search-heading').closest('section');
const trigger=section.querySelector('[aria-label="Search Rule: Exact Match"]');
const scopes=[...section.querySelectorAll('fieldset input')];
if(!trigger||scopes.length!==0)return {ready:false};
trigger.click();return {ready:true,exactWithoutScopeCheckboxes:true};
"#,
        )?);
        wait_view_dom(
            app,
            "settings",
            r#"
const options=[...document.querySelectorAll('[role=option]')];
const mixed=options.find(option=>option.textContent==='Mixed Match');
if(!mixed||options.length!==4)return {ready:false};
mixed.click();return {ready:true};
"#,
        )?;
        samples.push(wait_view_dom(
            app,
            "settings",
            r#"
const section=document.querySelector('#clipboard-search-heading').closest('section');
return {ready:!!section.querySelector('[aria-label="Search Rule: Mixed Match"]'),ruleSaved:true};
"#,
        )?);
        {
            let database = state.database.lock().unwrap();
            if crate::clipboard_preferences::ClipboardOptions::load(
                database.as_ref().ok_or("missing_test_database")?,
            )?
            .search
            .mode
                != nami::clipboard::ClipboardSearchMode::Mixed
            {
                return Err("clipboard search rule did not persist".into());
            }
        }
        wait_dom(app, "return {ready:!!window.__TAURI_INTERNALS__};")?;
        evaluate_dom(
            app,
            r#"
window.__clipboardSearchProbe=null;
window.__TAURI_INTERNALS__.invoke('clipboard_query',{query:'stngs-fvrt',favoritesOnly:true,kind:'text',cursor:null})
  .then(result=>window.__clipboardSearchProbe={ids:result.page.records.map(record=>record.id),total:result.page.totalRecords,noAlternate:result.alternate===null},error=>window.__clipboardSearchProbe={error:String(error)});
return true;
"#,
        )?;
        let search_probe = wait_dom(
            app,
            "return {ready:!!window.__clipboardSearchProbe,...window.__clipboardSearchProbe};",
        )?;
        if search_probe["ids"] != serde_json::json!(["settings-favorite"])
            || search_probe["total"] != 1
            || search_probe["noAlternate"] != true
        {
            return Err(format!(
                "clipboard query did not use the saved search rule: {search_probe}"
            ));
        }
        samples.push(search_probe);
        let set_recording = |enabled| {
            tauri::async_runtime::block_on(crate::clipboard_preferences::set_recording(
                app,
                Some(enabled),
            ))
        };
        set_recording(false)?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
const image=document.querySelector('#clipboard-type-image'), row=image.closest('.settings-field'), bounds=image.getBoundingClientRect();
if(image.matches(':disabled')||!image.checked)throw Error('image capture must be configurable while paused');
const box=getComputedStyle(image), check=getComputedStyle(image,'::after');
const centered=check.left===check.right&&check.top===check.bottom&&check.marginLeft===check.marginRight&&check.marginTop===check.marginBottom;
const dimmed=color=>Number(color.split(',').at(-1).replace(')',''))<.6;
if(image.type!=='checkbox'||image.hasAttribute('role')||bounds.width!==16||bounds.height!==16||check.clipPath==='none'||!centered||!dimmed(box.borderTopColor)||!dimmed(check.backgroundColor)||getComputedStyle(row).opacity!=='1')throw Error('content type must use a muted checkbox with a centered check');
row.querySelector('.settings-field-content').click();
if(!image.checked)throw Error('clicking row text must not toggle the checkbox');
image.click();return true;
"#,
        )?;
        samples.push(wait_view_dom(app, "settings", r#"
const image=document.querySelector('#clipboard-type-image');
if(image.checked||image.getAttribute('aria-disabled'))return {ready:false};
const opacity=Number(getComputedStyle(image.closest('.settings-field')).opacity), adjacentOpacity=getComputedStyle(document.querySelector('#clipboard-type-text').closest('.settings-field')).opacity;
if(!(opacity>0&&opacity<1)||adjacentOpacity!=='1'||image.matches(':disabled')||getComputedStyle(image,'::after').content!=='none')throw Error('unchecked row must dim without disabling it or affecting its neighbors');
return {ready:true,editableWhilePaused:!image.matches(':disabled'),opacity};
"#)?);
        let stored = state
            .database
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("missing_test_database")?
            .preference("clipboard_recording_types")?
            .ok_or("missing_types")?;
        if serde_json::from_str::<serde_json::Value>(&stored).map_err(|error| error.to_string())?
            ["image"]
            != false
        {
            return Err("image setting did not persist through IPC".into());
        }
        for enabled in [true, false] {
            set_recording(enabled)?;
            let script = format!(
                r#"
const capture=document.querySelector('#clipboard-capture-heading').closest('section');
const master=capture.querySelector('#clipboard-capture-enabled'), image=capture.querySelector('#clipboard-type-image'), paused=!!capture.querySelector('[role=status]');
return {{ready:master?.checked==={enabled}&&!paused&&!image.checked&&!image.matches(':disabled'),paused,imageEnabled:image.checked}};
"#
            );
            samples.push(wait_view_dom(app, "settings", &script)?);
            let menu = state
                .clipboard_recording_menu
                .lock()
                .unwrap()
                .clone()
                .ok_or("missing recording menu")?;
            if state
                .clipboard_enabled
                .load(std::sync::atomic::Ordering::SeqCst)
                != enabled
                || state
                    .database
                    .lock()
                    .unwrap()
                    .as_ref()
                    .ok_or("missing_test_database")?
                    .clipboard_capture_enabled()?
                    != enabled
                || menu.text().map_err(|error| error.to_string())?
                    != crate::clipboard_preferences::recording_menu_label(enabled)
            {
                return Err("recording menu, runtime state and stored preference diverged".into());
            }
        }
        let mut picker = serde_json::Value::Null;
        for _ in 0..80 {
            picker = evaluate_view_dom(app, "settings", "const button=document.querySelector('button[aria-label=\"Automatic Paste Format: Keep Original Formatting\"]');if(!button)return {ready:false};if(button.getAttribute('aria-expanded')==='false')button.click();return {ready:!!document.querySelector('.settings-popover')};")?;
            if picker["ready"] == true {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if picker["ready"] != true {
            return Err("settings behavior dropdown did not open".into());
        }
        let scrolled = evaluate_view_dom(app, "settings", "document.querySelector('.settings-content').dispatchEvent(new Event('scroll'));return true;")?;
        if scrolled != true {
            return Err("settings scroll did not dispatch".into());
        }
        let mut dismissed = false;
        for _ in 0..80 {
            if evaluate_view_dom(app, "settings", "return !document.querySelector('.settings-popover') && document.querySelector('button[aria-label=\"Automatic Paste Format: Keep Original Formatting\"]').getAttribute('aria-expanded')==='false';")? == true {
                dismissed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !dismissed {
            return Err("settings dropdown stayed open after scrolling".into());
        }
        samples.push(serde_json::json!({"settingsScrollDismissedPicker": dismissed}));
        evaluate_view_dom(
            app,
            "settings",
            r#"
const image=document.querySelector('#clipboard-type-image');
if(image.matches(':disabled')||image.checked)throw Error('pause must retain the editable image preference');
document.querySelector('button[aria-label="Storage"]').click();return true;
"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"
const heading=document.querySelector('#clipboard-storage-usage-heading');
const usageSection=heading?.closest('section');
const locationSection=document.querySelector('#storage-location-heading')?.closest('section');
const retentionSection=document.querySelector('#clipboard-storage-heading')?.closest('section');
const locationIcon=locationSection?.querySelector('.clipboard-icon-button');
const rows=[...document.querySelectorAll('.storage-usage-row')];
const locationItems=[...(locationSection?.querySelectorAll('.storage-location-item')??[])];
const retentionInputs=[...(retentionSection?.querySelectorAll('.settings-history-limit .settings-text-input')??[])];
const retentionUnits=[...(retentionSection?.querySelectorAll('.settings-history-limit .settings-input-unit')??[])];
if(!heading||!usageSection||!locationSection||!retentionSection||!locationIcon||rows.length!==4||locationItems.length!==2||retentionInputs.length!==3||retentionUnits.length!==3)return {ready:false};
if(locationSection.querySelectorAll('.settings-field').length!==2)throw Error('storage location must show only Data Directory and Log Directory');
if(usageSection.querySelector('.clipboard-icon-button'))throw Error('storage usage must not render a manual refresh button');
if(locationSection.querySelector('.clipboard-setting-icon')||retentionSection.querySelector('.clipboard-setting-icon'))throw Error('storage location and retention rows must omit left title icons');
for(const item of locationItems){
  const title=item.querySelector('.settings-shortcut-name'), detail=item.querySelector('.storage-location-detail'), path=detail?.querySelector('.storage-location-path'), actions=detail?.querySelector('.storage-location-actions');
  if(!title||!detail||!path||!actions||!path.textContent||path.textContent==='—')return {ready:false};
  const titleBox=title.getBoundingClientRect(), detailBox=detail.getBoundingClientRect();
  if(detailBox.top<titleBox.bottom-1)throw Error('storage path and actions must render on a dedicated row below the title');
}
const inputLefts=retentionInputs.map(el=>el.getBoundingClientRect().left);
const inputWidths=retentionInputs.map(el=>el.getBoundingClientRect().width);
if(Math.max(...inputLefts)-Math.min(...inputLefts)>.5||Math.max(...inputWidths)-Math.min(...inputWidths)>.5)throw Error('retention numeric inputs must align strictly in position and width');
const unitWidths=retentionUnits.map(el=>el.getBoundingClientRect().width);
if(Math.max(...unitWidths)-Math.min(...unitWidths)>.5||retentionUnits.some(el=>getComputedStyle(el).textAlign!=='center'))throw Error('retention input units must share equal width and be center-aligned');
if(getComputedStyle(locationIcon).color!==window.__clipboardMutedIcon)throw Error('storage icon actions must share the muted icon color');
return {ready:true};
"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"
const storage=document.querySelector('.storage-usage-total');
const textCount=document.querySelector('.storage-usage-row[data-storage-kind="text"] .storage-usage-count')?.textContent;
if(!storage||!(parseFloat(storage.textContent)>0)||textCount!=='4 items')return {ready:false};
window.__storageBeforeCleanup=storage.textContent;
return {ready:true,textCount};
"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            "const trigger=document.querySelector('.storage-usage-row[data-storage-kind=\"text\"] .storage-usage-delete');if(!trigger)throw Error('text row cleanup trigger missing');trigger.click();return true;",
        )?;
        let mut confirmation = serde_json::Value::Null;
        for _ in 0..80 {
            confirmation = evaluate_view_dom(app, "settings", "const dialog=document.querySelector('dialog[open]'), cancel=dialog?.querySelector('[data-initial-focus]');return {open:!!dialog,initialFocus:cancel?.textContent,active:document.hasFocus()?document.activeElement?.textContent:null,outline:cancel&&getComputedStyle(cancel).outlineStyle,decoration:cancel&&getComputedStyle(cancel).textDecorationLine};")?;
            if confirmation["open"] == true {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if confirmation["open"] != true
            || confirmation["initialFocus"] != "CancelEsc"
            || confirmation["outline"] != "none"
            || confirmation["decoration"] != "none"
            || (!confirmation["active"].is_null() && confirmation["active"] != "CancelEsc")
        {
            return Err(format!(
                "cleanup confirmation must start on Cancel: {confirmation}"
            ));
        }
        evaluate_view_dom(
            app,
            "settings",
            "document.querySelector('dialog [data-initial-focus]').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));return true;",
        )?;
        samples.push(confirmation);
        evaluate_view_dom(
            app,
            "settings",
            "const trigger=document.querySelector('.storage-usage-row[data-storage-kind=\"text\"] .storage-usage-delete');trigger.focus();const style=getComputedStyle(trigger);if(style.outlineStyle!=='none'||style.textDecorationLine!=='none')throw Error('clear action still draws a border or underline');trigger.click();return true;",
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"
const dialog=document.querySelector('dialog[open]');if(!dialog)return {ready:false};
const confirm=dialog.querySelector('.clipboard-confirm-action');
if(!confirm||confirm.disabled||confirm.querySelector('kbd')?.textContent!=='↵')throw Error('cleanup dialog should show Enter confirm');
return {ready:true};
"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"const confirm=document.querySelector('dialog[open] .clipboard-confirm-action');return {ready:!!confirm&&!confirm.disabled};"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            "const dialog=document.querySelector('dialog[open]');dialog.tabIndex=-1;dialog.focus();if(document.activeElement!==dialog)throw Error('cleanup dialog did not receive focus');return true;",
        )?;
        if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
            wait_view_dom(app, "settings", "return {ready:document.hasFocus()};")?;
            post_window_key(app, "settings", 36, 0, "\r", "\r", false)?;
        } else {
            evaluate_view_dom(app, "settings", "document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true}));return true;")?;
        }
        samples.push(wait_view_dom(app, "settings", r#"
const section=document.querySelector('[aria-labelledby=clipboard-storage-heading]');
const before=window.__storageBeforeCleanup, after=document.querySelector('.storage-usage-total')?.textContent;
return {ready:!document.querySelector('dialog[open]')&&!!after&&before!==after&&parseFloat(after)>=0&&!section.querySelector('[role=status], [role=alert]'),before,after};
"#)?);
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('button[aria-label="HotKey"]').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"
const groups=[...document.querySelectorAll('.hotkey-group')];
if(!groups.length)return {ready:false};
const rowCounts=groups.map(group=>group.children.length).join();
if(rowCounts!=='3,4,8,3')throw Error('unexpected shortcut group row counts: '+rowCounts);
const allRows=[...document.querySelectorAll('.hotkey-group .settings-shortcut-row')];
const rows=allRows.filter(row=>row.querySelector('.settings-recorder'));
if(rows.length!==allRows.length)throw Error('every shortcut needs a recorder');
if(document.querySelector('[aria-label="Paste as Plain Text shortcut"]')?.querySelector('.keycaps')?.textContent!=='⌘↵')throw Error('missing editable plain paste shortcut');
if(document.querySelector('[aria-label="Save Image shortcut"]'))throw Error('retired image save shortcut is still visible');
if(document.querySelector('[aria-label="Extract Text shortcut"]'))throw Error('retired extract text shortcut is still visible');
if(rows.some(row=>!row.querySelector('.settings-recorder')||!row.querySelector('input[type=checkbox]:checked')))throw Error('each shortcut needs an available recorder and an enabled checkbox');
for(const selector of ['.settings-recorder','.keycaps kbd','input']) {
  const starts=rows.map(row=>row.querySelector(selector)).filter(Boolean).map(control=>control.getBoundingClientRect().left);
  if(Math.max(...starts)-Math.min(...starts)>.1)throw Error('shortcut column is not left aligned: '+selector+' '+starts);
}
if(getComputedStyle(document.querySelector('.hotkey-group .settings-clear')).color!==window.__clipboardMutedIcon)throw Error('shortcut clear must share the muted icon color');
const button=document.querySelector('[aria-label="Open Clipboard History shortcut"]');
if(!groups[0].contains(button)||button.disabled||!groups[0].contains(document.querySelector('[aria-label="Open Translation shortcut"]'))||!groups[0].contains(document.querySelector('[aria-label="Autofill Input shortcut"]')))throw Error('global launch shortcuts must be in the Global group');
return {ready:true};
"#,
        )?;
        samples.push(evaluate_view_dom(
            app,
            "settings",
            r#"
window.clipboardSettingsProbe={done:false,stage:"shortcut"};
(async()=>{
  const invoke=(name,args)=>window.__TAURI_INTERNALS__.invoke(name,args).catch(error=>{
    window.clipboardSettingsProbe.lastRejectedCommand=name;
    throw error;
  });
  if((await invoke('app_snapshot')).clipboardControls.recordsOpenFocus!=='list')throw Error('expected the first record to be focused by default');
  await invoke('records_open_focus_set',{focus:'list'});
  if((await invoke('app_snapshot')).clipboardControls.recordsOpenFocus!=='list')throw Error('failed to change initial focus');
  await invoke('records_open_focus_set',{focus:'search'});
  const binding={code:'KeyJ',modifiers:['control','alt','shift']};
  const set=binding=>invoke('clipboard_shortcut_set',{binding});
  await set({code:'F6',modifiers:[]});
  if((await invoke('app_snapshot')).clipboardBinding.code!=='F6')throw Error('clipboard did not save a plain function key');
  const selection=binding=>invoke('translation_shortcut_set',{action:'selection',binding});
  await selection({code:'F7',modifiers:[]});
  let bareGlobal;
  try {await selection({code:'Escape',modifiers:[]});} catch(error) {bareGlobal=String(error);}
  if(bareGlobal!=='shortcut_global_modifier')throw Error('global shortcut accepted bare Escape: '+bareGlobal);
  let registration;
  try {await selection({code:'ShiftLeft',modifiers:['meta']});} catch(error) {registration=String(error);}
  const keys=(await invoke('app_snapshot')).translationPreferences.shortcuts, selected=keys.selection;
  if(keys.openTranslation?.code!=='KeyT')throw Error('remapping Autofill Input also changed Open Translation');
  if(registration!=='shortcut_registration'||selected.code!=='F7')throw Error('global registration did not preserve the previous binding: '+JSON.stringify({registration,selected}));
  await selection({code:'KeyT',modifiers:['meta']});
  await set(binding);
  let conflict;
  try {await set({code:'KeyT',modifiers:['meta']});} catch(error) {conflict=String(error);}
  const snapshot=await invoke('app_snapshot');
  const local=(action,binding,enabled)=>invoke('clipboard_record_shortcut_set',{action,binding,enabled});
  let localConflict;
  try {await local('pin',{code:'KeyD',modifiers:['meta']});} catch(error) {localConflict=String(error);}
  if(localConflict!=='shortcut_clipboard_panel')throw Error('local shortcut accepted a duplicate favorite binding');
  await local('pin',null,false);
  await local('pin',{code:'KeyG',modifiers:['alt']});
  for (const action of ['copy','paste','copyRecord','saveImage']) {
    let accepted=false;
    try {await local(action,null,false);accepted=true;} catch (_) {}
    if(accepted)throw Error('retired shortcut is writable: '+action);
  }
  const current=await invoke('app_snapshot'), controls=current.clipboardControls;
  if('activation' in controls||'copyRecord' in controls.shortcuts||'saveImage' in controls.shortcuts||'clipboardImageSave' in current.capabilities)throw Error('retired clipboard controls are still exposed');
  if(controls.shortcuts.pin.enabled||controls.shortcuts.pin.binding.code!=='KeyG')throw Error('local shortcut edit unexpectedly enabled or lost the binding');
  for (const code of ['Space','F6']) {
    await local('preview',{code,modifiers:[]});
    const saved=(await invoke('app_snapshot')).clipboardControls.shortcuts.preview.binding;
    if(saved.code!==code||saved.modifiers.length)throw Error('recorder did not keep a bare '+code);
  }
  for (const [action,code] of [['preview','F6'],['note','KeyN'],['openTarget','KeyO'],['translate','KeyT'],['favorite','KeyH'],['delete','KeyM'],['pastePlain','KeyI']]) {
    await local(action,null,false);
    await local(action,{code,modifiers:['alt']});
    const saved=(await invoke('app_snapshot')).clipboardControls.shortcuts[action];
    if(saved.enabled||saved.binding.code!==code)throw Error('settings failed to save '+action+' while disabled');
  }
  window.clipboardSettingsProbe.stage='options';
  const defaults=await invoke('clipboard_options_get');
  if('activation' in defaults||defaults.pasteAsPlainText!==false||defaults.historyPolicy.limit!==500||defaults.maxTextSizeMb!==4||defaults.maxImageSizeMb!==32||!defaults.excludedApps.some(app=>app.bundleId==='com.apple.Passwords'))throw Error('unexpected default options');
  for (const invalid of [{},{maxTextSizeMb:0},{maxTextSizeMb:17},{maxImageSizeMb:0},{maxImageSizeMb:65}]) {
    let rejected=false;
    try {await invoke('clipboard_capture_limits_set',invalid);} catch (_) {rejected=true;}
    if(!rejected)throw Error('invalid capture size limit was accepted: '+JSON.stringify(invalid));
  }
  await invoke('clipboard_capture_limits_set',{maxTextSizeMb:8,maxImageSizeMb:48});
  const updatedLimits=await invoke('clipboard_options_get');
  if(updatedLimits.maxTextSizeMb!==8||updatedLimits.maxImageSizeMb!==48)throw Error('capture size limits did not persist');
  await invoke('clipboard_capture_limits_set',{maxTextSizeMb:1,maxImageSizeMb:64});
  const boundLimits=await invoke('clipboard_options_get');
  if(boundLimits.maxTextSizeMb!==1||boundLimits.maxImageSizeMb!==64)throw Error('boundary capture size limits did not persist');
  await invoke('clipboard_capture_limits_set',{maxTextSizeMb:4,maxImageSizeMb:32});
  if('autoImageIndex' in defaults)throw Error('retired image index option is still exposed');
  let retiredImageIndex=false;
  try {await invoke('clipboard_auto_image_index_set',{enabled:false});} catch (_) {retiredImageIndex=true;}
  if(!retiredImageIndex)throw Error('retired image index command is still callable');
  await invoke('clipboard_capture_set',{enabled:true});
  if(!(await invoke('app_snapshot')).clipboardCaptureEnabled)throw Error('clipboard_capture_set did not enable capture');
  await invoke('clipboard_capture_set',{enabled:false});
  if((await invoke('app_snapshot')).clipboardCaptureEnabled)throw Error('clipboard_capture_set did not disable capture');
  let badType=false;
  try {await invoke('clipboard_ignored_type_add',{pasteboardType:'bad\ntype'});} catch (_) {badType=true;}
  if(!badType)throw Error('invalid pasteboard type was accepted');
  const addedTypes=await invoke('clipboard_ignored_type_add',{pasteboardType:'org.example.SecretType'});
  if(!addedTypes.includes('org.example.SecretType'))throw Error('custom pasteboard type was not saved');
  const updatedTypes=await invoke('clipboard_ignored_type_update',{oldPasteboardType:'org.example.SecretType',newPasteboardType:'org.example.UpdatedType'});
  if(!updatedTypes.includes('org.example.UpdatedType')||updatedTypes.includes('org.example.SecretType'))throw Error('custom pasteboard type was not updated');
  const removedTypes=await invoke('clipboard_ignored_type_remove',{pasteboardType:'org.example.UpdatedType'});
  if(removedTypes.includes('org.example.UpdatedType'))throw Error('custom pasteboard type was not removed');
  const secretsOn=await invoke('clipboard_ignore_secrets_set',{enabled:true});
  if(secretsOn!==true)throw Error('ignore secrets was not enabled');
  const secretsOff=await invoke('clipboard_ignore_secrets_set',{enabled:false});
  if(secretsOff!==false)throw Error('ignore secrets was not disabled');
  let badRegex=false;
  try {await invoke('clipboard_ignored_regex_add',{pattern:'[unclosed'});} catch (_) {badRegex=true;}
  if(!badRegex)throw Error('invalid regex was accepted');
  const addedRegex=await invoke('clipboard_ignored_regex_add',{pattern:'^sk-[0-9]{4}$'});
  if(!addedRegex.includes('^sk-[0-9]{4}$'))throw Error('ignored regex was not saved');
  const removedRegex=await invoke('clipboard_ignored_regex_remove',{pattern:'^sk-[0-9]{4}$'});
  if(removedRegex.includes('^sk-[0-9]{4}$'))throw Error('ignored regex was not removed');
  const loginOn=await invoke('launch_at_login_set',{enabled:true});
  if(loginOn!==true||!(await invoke('app_snapshot')).launchAtLogin)throw Error('launch_at_login_set did not enable');
  const loginOff=await invoke('launch_at_login_set',{enabled:false});
  if(loginOff!==false||(await invoke('app_snapshot')).launchAtLogin)throw Error('launch_at_login_set did not disable');
  await invoke('clipboard_behavior_set',{pasteAsPlainText:true});
  if(!(await invoke('clipboard_options_get')).pasteAsPlainText)throw Error('paste format did not update');
  const excluded=await invoke('clipboard_excluded_app_remove',{bundleId:'com.apple.Passwords'});
  if(excluded.some(app=>app.bundleId==='com.apple.Passwords'))throw Error('exclusion was not removed');
  window.clipboardSettingsProbe.stage='storage';
  const storage=await invoke('records_storage_info');
  if(!storage.breakdown||storage.bytes!==storage.breakdown.text.bytes+storage.breakdown.image.bytes+storage.breakdown.files.bytes+(storage.cacheBytes??0))throw Error('storage breakdown does not match total bytes');
  const loc=await invoke('storage_location_info');
  if(!loc.dataDir||!loc.logDir||loc.isCustomDataDir!==false)throw Error('unexpected storage_location_info');
  const policy={limit:1,maxStorageMb:256};
  window.clipboardSettingsProbe.stage='preview';
  const preview=await invoke('records_cleanup_preview',{policy});
  if(preview.count!==0||storage.limit!==500||storage.bytes<1)throw Error('clipboard count-only default or old row is missing');
  let stale;
  try {await invoke('records_cleanup_apply',{policy,token:'0'.repeat(64)});} catch(error) {stale=String(error);}
  if(stale!=='clipboard_cleanup_changed')throw Error('cleanup accepted a mismatched preview');
  window.clipboardSettingsProbe.stage='apply';
  const result=await invoke('records_cleanup_apply',{policy,token:preview.token});
  if(result.removed!==preview.count||typeof result.reclaimedBytes!=='number'||result.mediaCleanupFailed)throw Error('cleanup did not match the preview');
  const saved=await invoke('clipboard_options_get');
  if(saved.historyPolicy.limit!==1||saved.historyPolicy.maxStorageMb!==256)throw Error('confirmed retention policy was not saved');
  window.clipboardSettingsProbe={done:true,conflict,afterConflict:snapshot.clipboardBinding,removed:result.removed};
})().catch(error=>window.clipboardSettingsProbe={...window.clipboardSettingsProbe,done:true,error:String(error)});
return {paused:true};
"#,
        )?);
        let mut probe = serde_json::Value::Null;
        for _ in 0..80 {
            probe = evaluate_view_dom(app, "settings", "return window.clipboardSettingsProbe;")?;
            if probe["done"] == true {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if probe["conflict"] != "shortcut_conflict:openTranslation"
            || probe["afterConflict"]["code"] != "KeyJ"
        {
            return Err(format!("settings IPC or shortcut probe failed: {probe}"));
        }
        let was_visible = on_main(app, |app| {
            let window = app.get_window("settings").ok_or("settings window")?;
            let visible = window.is_visible().map_err(|error| error.to_string())?;
            if !visible {
                window.show().map_err(|error| error.to_string())?;
            }
            Ok(visible)
        })?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
window.__excludePickResult='pending';
window.__TAURI_INTERNALS__.invoke('clipboard_excluded_app_pick').then(v=>window.__excludePickResult=v,e=>window.__excludePickResult='err:'+String(e));
return true;
"#,
        )?;
        let mut sheet_dismissed = false;
        for _ in 0..120 {
            let dismissed = on_main(app, |app| {
                let window = app.get_window("settings").ok_or("settings window")?;
                let native = window
                    .ns_window()
                    .map_err(|_| "settings window")?
                    .cast::<AnyObject>();
                unsafe {
                    let sheet: *mut AnyObject = objc2::msg_send![native, attachedSheet];
                    if sheet.is_null() {
                        return Ok(false);
                    }
                    let is_open: bool =
                        objc2::msg_send![sheet, isKindOfClass: objc2::class!(NSOpenPanel)];
                    if !is_open {
                        return Err("excluded app sheet is not NSOpenPanel".into());
                    }
                    let _: () = objc2::msg_send![sheet, cancel: std::ptr::null::<AnyObject>()];
                    Ok(true)
                }
            })?;
            if dismissed {
                sheet_dismissed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !sheet_dismissed {
            let probe = evaluate_view_dom(app, "settings", "return window.__excludePickResult;")
                .unwrap_or(serde_json::Value::Null);
            return Err(format!("clipboard_excluded_app_pick did not attach an async sheet without blocking main thread: {probe}"));
        }
        wait_view_dom(
            app,
            "settings",
            "if(typeof window.__excludePickResult==='string'&&window.__excludePickResult!=='pending')throw Error(window.__excludePickResult);return {ready:window.__excludePickResult===null};",
        )?;
        if !was_visible {
            on_main(app, |app| {
                if let Some(window) = app.get_window("settings") {
                    let _ = window.hide();
                }
                Ok(())
            })?;
        }
        samples.push(serde_json::json!({"excludedAppPickerAsyncSheet":true}));
        on_main(app, |app| {
            use tauri_plugin_global_shortcut::GlobalShortcutExt;
            let expected = crate::binding_shortcut(&nami::shortcuts::KeyBinding::new(
                "KeyJ",
                &["control", "alt", "shift"],
            ))?;
            if !app.global_shortcut().is_registered(expected)
                || app.global_shortcut().is_registered(crate::binding_shortcut(
                    &nami::shortcuts::clipboard_binding(),
                )?)
            {
                return Err("the native registry did not replace the previous shortcut".into());
            }
            Ok(())
        })?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
const row=document.querySelector('[aria-label="Open Clipboard History shortcut"]').closest('.settings-shortcut-row');
window.__shortcutGeometry=()=>[...row.querySelectorAll('.settings-recorder, kbd, .settings-clear svg, input')].map(node=>{
  const {x,y,width,height}=node.getBoundingClientRect(); return [x,y,width,height];
});
window.__shortcutGeometryBefore=window.__shortcutGeometry();
return true;
"#,
        )?;
        for enabled in [false, true] {
            let key = if enabled { "K" } else { "J" };
            evaluate_view_dom(app, "settings", "document.querySelector('[aria-label=\"Open Clipboard History shortcut\"]').closest('.settings-shortcut-row').querySelector('input[type=checkbox]').click();return true;")?;
            let script = format!(
                r#"
const box=document.querySelector('[aria-label="Open Clipboard History shortcut"]').closest('.settings-shortcut-row').querySelector('input[type=checkbox]');
const row=box.closest('.settings-shortcut-row'), recorder=row.querySelector('.settings-recorder');
if(box.checked!=={enabled}||box.getAttribute('aria-disabled'))return {{ready:false}};
const before=window.__shortcutGeometryBefore, after=window.__shortcutGeometry();
const stable=after.length===before.length&&after.every((rect,i)=>rect.every((n,j)=>Math.abs(n-before[i][j])<.1));
if(!stable||recorder.disabled||!recorder.querySelector('.keycaps')?.textContent.endsWith('{key}'))throw Error('changing enabled state moved the shortcut or disabled its recorder');
return {{ready:true,stable,opacity:Number(getComputedStyle(row).opacity)}};
"#
            );
            let sample = wait_view_dom(app, "settings", &script)?;
            if (sample["opacity"] == 1) != enabled {
                return Err("only disabled shortcut rows should be dimmed".into());
            }
            let stored = state
                .database
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("missing_test_database")?
                .preference("clipboard_shortcut_enabled")?;
            if stored.as_deref() != Some(if enabled { "true" } else { "false" }) {
                return Err("clipboard shortcut enabled state did not persist".into());
            }
            if !enabled {
                evaluate_view_dom(app, "settings", "document.querySelector('[aria-label=\"Open Clipboard History shortcut\"]').click();return true;")?;
                wait_view_dom(
                    app,
                    "settings",
                    r#"
const prompt=document.querySelector('[aria-label="Open Clipboard History shortcut"] .settings-recorder-prompt');
if(!prompt)return {ready:false};
prompt.dispatchEvent(new KeyboardEvent('keydown',{key:'K',code:'KeyK',ctrlKey:true,altKey:true,shiftKey:true,bubbles:true}));
return {ready:true};
"#,
                )?;
                samples.push(wait_view_dom(app, "settings", r#"
const row=document.querySelector('[aria-label="Open Clipboard History shortcut"]').closest('.settings-shortcut-row');
if(!row.querySelector('.keycaps')?.textContent.endsWith('K'))return {ready:false};
if(row.querySelector('input').checked)throw Error('editing unexpectedly enabled the shortcut');
window.__shortcutGeometryBefore=window.__shortcutGeometry();
return {ready:true,editedWhileUnchecked:true};
"#)?);
            }
            on_main(app, move |app| {
                use tauri_plugin_global_shortcut::GlobalShortcutExt;
                let registered = |code| -> Result<bool, String> {
                    let binding =
                        nami::shortcuts::KeyBinding::new(code, &["control", "alt", "shift"]);
                    Ok(app
                        .global_shortcut()
                        .is_registered(crate::binding_shortcut(&binding)?))
                };
                if registered("KeyJ")? || registered("KeyK")? != enabled {
                    return Err("checkbox and edited global shortcut registry diverged".into());
                }
                Ok(())
            })?;
            samples.push(sample);
        }
        {
            let database = state.database.lock().unwrap();
            let database = database.as_ref().ok_or("missing_test_database")?;
            if database.clipboard_record("settings-regular").is_err()
                || database.clipboard_record("settings-both").is_ok()
                || !database.clipboard_record("settings-favorite")?.is_favorite
                || database.clipboard_record("settings-pinned").is_ok()
                || database
                    .preference("clipboard_excluded_apps")?
                    .is_none_or(|stored| stored.contains("iconDataUrl"))
                || !database
                    .preference("clipboard_record_shortcuts")?
                    .is_some_and(|value| value.contains("KeyG"))
                || database
                    .preference("clipboard_paste_as_plain_text")?
                    .as_deref()
                    != Some("true")
            {
                return Err(
                    "cleanup, exclusion or paste format violated durable clipboard state".into(),
                );
            }
        }
        evaluate_view_dom(
            app,
            "settings",
            r#"
document.querySelector('#global-shortcuts-heading').parentElement.querySelector('button').click();return true;
"#,
        )?;
        samples.push(wait_view_dom(
            app,
            "settings",
            r#"
const group=document.querySelector('[role=group][aria-labelledby=global-shortcuts-heading]');
const bindings=[...group.querySelectorAll('.settings-recorder')].map(button=>button.textContent);
const enabled=[...group.querySelectorAll('input[type=checkbox]')].every(input=>input.checked);
const records=document.querySelector('[role=group][aria-labelledby=record-shortcuts-heading]');
const kept=[...records.querySelectorAll('.settings-recorder')].some(button=>button.textContent==='⌥G'&&!button.closest('.settings-shortcut-row').querySelector('input').checked);
const preview=records.querySelector('[aria-label="Preview shortcut"]');
return {ready:enabled&&kept&&preview?.textContent==='⌥F6'&&!preview.closest('.settings-shortcut-row').querySelector('input').checked&&bindings.join()===['⌃`','⌘T','⌘T'].join(),bindings,kept};
"#,
        )?);
        {
            let database = state.database.lock().unwrap();
            let database = database.as_ref().ok_or("missing_test_database")?;
            if database
                .preference("clipboard_shortcut_enabled")?
                .as_deref()
                != Some("true")
                || database
                    .preference("clipboard_shortcut")?
                    .is_none_or(|stored| !stored.contains("Backquote"))
                || database
                    .preference("clipboard_record_shortcuts")?
                    .is_none_or(|stored| !stored.contains("KeyM") || !stored.contains("KeyG"))
            {
                return Err("global shortcut defaults were not saved".into());
            }
        }
        evaluate_view_dom(
            app,
            "settings",
            r#"
window.__customSelection = false;
window.__TAURI_INTERNALS__.invoke('translation_shortcut_set',{action:'selection',binding:{code:'F7',modifiers:[]}})
  .then(()=>window.__TAURI_INTERNALS__.invoke('translation_shortcut_set',{action:'openTranslation',binding:{code:'F8',modifiers:[]}}))
  .then(()=>window.__customSelection=true,error=>window.__customSelection=String(error));return true;
"#,
        )?;
        wait_view_dom(app, "settings", "if(typeof window.__customSelection==='string')throw Error(window.__customSelection);return {ready:window.__customSelection===true};")?;
        let default_claim = on_main(app, |_| {
            let mut reference = std::ptr::null_mut();
            let code = unsafe {
                RegisterEventHotKey(
                    17,
                    1 << 8,
                    TestHotKeyId {
                        signature: u32::from_be_bytes(*b"NAMI"),
                        id: 991,
                    },
                    GetApplicationEventTarget(),
                    0,
                    &mut reference,
                )
            };
            if code != 0 || reference.is_null() {
                return Err(format!("cannot claim test shortcut: {code}"));
            }
            Ok(reference as usize)
        })?;
        let rejected_restore = (|| {
            evaluate_view_dom(
                app,
                "settings",
                r#"
const invoke=window.__TAURI_INTERNALS__.invoke;
window.__occupiedRestore=null;
(async()=>{
  let error;try {await invoke('translation_shortcuts_restore',{group:'global'});} catch(value) {error=String(value);}
  const preferences=(await invoke('app_snapshot')).translationPreferences;
  window.__occupiedRestore={error,selection:preferences.shortcuts.selection?.code,open:preferences.shortcuts.openTranslation?.code};
})();return true;
"#,
            )?;
            let observed = wait_view_dom(
                app,
                "settings",
                "return {ready:!!window.__occupiedRestore,...window.__occupiedRestore};",
            )?;
            if observed["error"] != "shortcut_registration"
                || observed["selection"] != "F7"
                || observed["open"] != "F8"
            {
                return Err(format!("occupied default changed selection: {observed}"));
            }
            on_main(app, |app| {
                use tauri_plugin_global_shortcut::GlobalShortcutExt;
                if !app.global_shortcut().is_registered(crate::binding_shortcut(
                    &nami::shortcuts::KeyBinding::new("F7", &[]),
                )?) {
                    return Err("occupied default unregistered the previous shortcut".into());
                }
                Ok(())
            })?;
            let database = state.database.lock().unwrap();
            let stored = database
                .as_ref()
                .ok_or("missing_test_database")?
                .preference("translation_shortcuts")?;
            if !stored.is_some_and(|value| value.contains("F7")) {
                return Err("occupied default replaced the saved shortcut".into());
            }
            Ok(observed)
        })();
        on_main(app, move |_| {
            let code = unsafe { UnregisterEventHotKey(default_claim as *mut std::ffi::c_void) };
            if code != 0 {
                return Err(format!("cannot release test shortcut: {code}"));
            }
            Ok(())
        })?;
        samples.push(rejected_restore?);
        evaluate_view_dom(
            app,
            "settings",
            r#"
const invoke=window.__TAURI_INTERNALS__.invoke;
window.__groupRestore=null;
(async()=>{
  const local=(action,binding,enabled)=>invoke('clipboard_record_shortcut_set',{action,binding,enabled});
  const set=(action,binding,enabled)=>invoke('translation_shortcut_set',{action,binding,enabled});
  const rejected=async request=>{try{await request();}catch(error){if(String(error)==='shortcut_clipboard_panel')return;throw error;}throw Error('same-scope record shortcut conflict accepted');};
  const initial=await invoke('app_snapshot');
  await rejected(()=>set('pin',initial.clipboardControls.shortcuts.preview.binding));
  await rejected(()=>local('preview',initial.translationPreferences.shortcuts.pin));
  const reuse={code:'KeyB',modifiers:['alt']};
  await local('openTarget',reuse);
  await rejected(()=>local('preview',reuse));
  await rejected(()=>set('focusSearch',reuse));
  await local('openTarget',initial.clipboardControls.shortcuts.openTarget.binding);
  await set('focusSearch',{code:'KeyU',modifiers:['meta']});
  await set('openTranslation',{code:'F8',modifiers:[]});
  await set('openTranslation',null,false);
  await set('focusSearch',null,false);
  await set('selection',null,false);
  await local('openTarget',{code:'KeyF',modifiers:['meta']});
  let conflict;
  try {await invoke('translation_shortcuts_restore',{group:'window'});} catch(error) {conflict=String(error);}
  const read=()=>invoke('app_snapshot');
  let p=await read();
  if(conflict!=='shortcut_clipboard_panel'||p.translationPreferences.shortcuts.focusSearch.code!=='KeyU'||p.clipboardControls.shortcuts.pin.binding.code!=='KeyG')throw Error('conflicting restore changed saved shortcuts');
  await local('openTarget',{code:'KeyO',modifiers:['meta']});
  await local('preview',{code:'KeyY',modifiers:['alt']});
  const waitRestored=async(predicate)=>{
    for(let i=0;i<60;i++){
      const snapshot=await read();
      if(predicate(snapshot))return snapshot;
      const alert=document.querySelector('[role=alertdialog]');if(alert)throw Error(alert.textContent);
      await new Promise(r=>setTimeout(r,10));
    }
    throw Error('restore did not publish new bindings');
  };
  document.querySelector('#window-shortcuts-heading').parentElement.querySelector('button').click();
  p=await waitRestored(snapshot=>snapshot.translationPreferences.shortcuts.focusSearch.code==='KeyF');
  let t=p.translationPreferences,c=p.clipboardControls.shortcuts;
  if(t.shortcuts.focusSearch.code!=='KeyF'||t.disabledShortcuts.includes('focusSearch'))throw Error('window defaults were not restored');
  if(c.pin.binding.code!=='KeyG'||c.preview.binding.code!=='KeyY'||t.selectionEnabled)throw Error('window restore changed another section');
  await set('focusSearch',{code:'KeyU',modifiers:['meta']});
  document.querySelector('#record-shortcuts-heading').parentElement.querySelector('button').click();
  p=await waitRestored(snapshot=>snapshot.clipboardControls.shortcuts.preview.binding?.code==='Space');
  t=p.translationPreferences;c=p.clipboardControls.shortcuts;
  if(c.pin.binding.code!=='KeyP'||!c.pin.enabled||c.preview.binding.code!=='Space'||c.preview.binding.modifiers.length!==0||!c.preview.enabled)throw Error('record action defaults were not restored');
  if(t.shortcuts.focusSearch.code!=='KeyU'||t.selectionEnabled)throw Error('record action restore changed another section');
  if(document.querySelector('#translation-shortcuts-heading'))throw Error('retired translation shortcuts section still rendered');
  document.querySelector('#global-shortcuts-heading').parentElement.querySelector('button').click();
  p=await waitRestored(snapshot=>snapshot.translationPreferences.selectionEnabled&&snapshot.translationPreferences.shortcuts.openTranslation?.code==='F1');t=p.translationPreferences;
  if(t.shortcuts.focusSearch.code!=='KeyU'||!t.selectionEnabled||t.shortcuts.openTranslation?.code!=='F1'||t.disabledShortcuts.includes('openTranslation')||p.clipboardBinding?.code!=='Backquote'||!p.clipboardShortcutEnabled)throw Error('global restore changed another section or missed a global default');
  window.__groupRestore={done:true};
})().catch(error=>window.__groupRestore={done:true,error:String(error)});
return true;
"#,
        )?;
        samples.push(wait_view_dom(app, "settings", "if(window.__groupRestore?.error)throw Error(window.__groupRestore.error);return {ready:window.__groupRestore?.done===true,shortcutGroupsRestored:true};")?);
        samples.push(probe);
        Ok::<(), String>(())
    })();
    DomCase {
        name: "clipboard settings: recording, shortcuts, storage and protected cleanup through real WebView IPC",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn verify_record_beam_motion(
    app: &AppHandle,
    samples: &mut Vec<serde_json::Value>,
) -> Result<(), String> {
    let sample = evaluate_view_dom(
        app,
        "clipboard",
        r#"
const idleGlowCount = document.querySelectorAll('.clipboard-panel .activity-beam[data-visible=false] .activity-beam-glow').length;
const values=[];
for(const width of [300,900]) {
 const track=document.createElement('div');
 track.className='activity-beam';
 track.dataset.visible='true';
 track.style.left='0px';
 track.style.right='auto';
 track.style.width=width+'px';
 const sweep=document.createElement('span');
 sweep.className='activity-beam-sweep';
 for(let i=0;i<6;i++){const glow=document.createElement('span');glow.className='activity-beam-glow';sweep.append(glow);}
 track.append(sweep);
 document.body.append(track);
 const glows=[...track.querySelectorAll('.activity-beam-glow')];
 const trackStyle=getComputedStyle(track),style=getComputedStyle(sweep),animations=sweep.getAnimations();
 const filters=glows.map(node=>getComputedStyle(node).filter),heights=glows.map(node=>getComputedStyle(node).height);
 const hasEdgeMask=(trackStyle.maskImage||trackStyle.webkitMaskImage||'none').includes('linear-gradient');
 const trackHeight=trackStyle.height;
 if(matchMedia('(prefers-reduced-motion: reduce)').matches){values.push({width,reduced:true,stopped:animations.length===0,opacity:Number(trackStyle.opacity),layerCount:glows.length,filters,heights,overflowX:trackStyle.overflowX,overflowY:trackStyle.overflowY,hasEdgeMask,trackHeight});track.remove();continue;}
 const animation=animations[0];if(!animation){track.remove();return {error:'missing animation'};}animation.pause();
 const enterDuration=trackStyle.transitionDuration,enterTiming=trackStyle.transitionTimingFunction;
 const frames=[0,375,750].map(time=>{animation.currentTime=time;const box=sweep.getBoundingClientRect();return {left:box.left,width:box.width};});
 getComputedStyle(track).opacity;track.dataset.visible='false';getComputedStyle(track).opacity;
 const exitPlayState=getComputedStyle(sweep).animationPlayState;
 const transition=track.getAnimations().find(value=>value.transitionProperty==='opacity');if(!transition){track.remove();return {error:'missing exit transition'};}transition.pause();
 const fade=[0,350,700].map(time=>{transition.currentTime=time;return Number(getComputedStyle(track).opacity);});
 values.push({width,count:animations.length,name:style.animationName,timing:style.animationTimingFunction,duration:style.animationDuration,transformOnly:animation.effect.getKeyframes().every(frame=>!('left' in frame)&&!('width' in frame)&&!('backgroundPosition' in frame)&&!('filter' in frame)&&'transform' in frame),layerCount:glows.length,heights,filters,overflowX:trackStyle.overflowX,overflowY:trackStyle.overflowY,hasEdgeMask,trackHeight,enterDuration,enterTiming,exitTransition:getComputedStyle(track).transitionDuration,exitTiming:getComputedStyle(track).transitionTimingFunction,exitPlayState,frames,fade});
 track.remove();
}
return {idleGlowCount,values};
"#,
    )?;
    if sample["idleGlowCount"].as_u64() != Some(0) {
        return Err(format!("idle activity beam leaked glow nodes: {sample}"));
    }
    let expected_filters = serde_json::json!([
        "blur(10px)",
        "blur(8px)",
        "blur(6px)",
        "blur(4px)",
        "blur(2px)",
        "none"
    ]);
    for value in sample["values"].as_array().ok_or("beam samples")? {
        if value["layerCount"] != 6
            || value["filters"] != expected_filters
            || value["overflowX"] != "clip"
            || value["overflowY"] != "clip"
            || value["hasEdgeMask"] != true
            || value["trackHeight"] != "56px"
            || value["heights"]
                .as_array()
                .is_none_or(|heights| heights.iter().any(|h| h != "1px"))
        {
            return Err(format!("top-edge glow layers or clip: {sample}"));
        }
        if value["reduced"] == true {
            if value["stopped"] != true
                || (value["opacity"].as_f64().unwrap_or(0.0) - 0.6).abs() > 0.02
            {
                return Err(format!("reduced motion beam: {sample}"));
            }
        } else {
            let width = value["width"].as_f64().unwrap_or(0.0);
            let frames = value["frames"].as_array().ok_or("glow frames")?;
            let fade = value["fade"].as_array().ok_or("glow fade")?;
            let left0 = frames[0]["left"].as_f64().unwrap_or(f64::NAN);
            let left1 = frames[1]["left"].as_f64().unwrap_or(f64::NAN);
            let left2 = frames[2]["left"].as_f64().unwrap_or(f64::NAN);
            if value["count"] != 1
                || value["name"] != "activity-beam-sweep"
                || value["timing"] != "cubic-bezier(0.45, 0, 0.55, 1)"
                || value["duration"] != "1.5s"
                || value["transformOnly"] != true
                || value["enterDuration"] != "0.3s"
                || value["enterTiming"] != "ease-in"
                || value["exitTransition"] != "0.7s"
                || value["exitTiming"] != "ease-out"
                || value["exitPlayState"] != "paused"
                || frames
                    .iter()
                    .any(|frame| (frame["width"].as_f64().unwrap_or(0.0) - width).abs() > 0.5)
                || (left0 + width * 0.35).abs() > 1.0
                || left1.abs() > 1.0
                || (left2 - width * 0.35).abs() > 1.0
                || fade[0].as_f64() != Some(1.0)
                || fade[1]
                    .as_f64()
                    .is_none_or(|opacity| opacity <= 0.0 || opacity >= 1.0)
                || fade[2].as_f64() != Some(0.0)
            {
                return Err(format!("glow sweep continuity or fade: {sample}"));
            }
        }
    }
    samples.push(sample);
    Ok(())
}

fn verify_clipboard_action_feedback(
    app: &AppHandle,
    samples: &mut Vec<serde_json::Value>,
) -> Result<(), String> {
    let record = nami::clipboard::ClipboardRecord {
        id: "action-feedback".into(),
        kind: "text".into(),
        text: "Synthetic action feedback".into(),
        date: "2099-01-01T00:00:00Z".into(),
        is_favorite: false,
        is_pinned: false,
        source_app: None,
        image_path: None,
        fingerprint: "action-feedback".into(),
    };
    let action_feedback_bookmark_groups = {
        let state = app.state::<AppState>();
        let mut database = state.database.lock().unwrap();
        let db = database.as_mut().ok_or("test database")?;
        db.clipboard_insert(&record)?;
        let _group = db.bookmark_group_create("Tag 1", "amber")?;
        db.bookmark_groups()?
    };
    let feedback_bookmark_filter = format!("bookmark:{}", action_feedback_bookmark_groups[0].id);
    crate::clipboard_runtime::sync_bookmark_groups(app, action_feedback_bookmark_groups)?;
    crate::clipboard_runtime::changed(app)?;
    records_mode(app, "clipboard")?;
    wait_records(
        app,
        "return {ready:!!document.querySelector('[data-record-id=action-feedback]')};",
    )?;
    samples.push(wait_records(app, r#"
const search=document.querySelector('.clipboard-panel input[type=search]'), row=document.querySelector('[data-record-id=action-feedback][data-keyboard-current]');
if(!row)return {ready:false};
const button=row.querySelector('.history-row-select');
const probe=row.cloneNode(false);delete probe.dataset.keyboardCurrent;probe.dataset.recordTarget='true';row.after(probe);
const hoverBackground=getComputedStyle(probe).backgroundColor;probe.remove();
const sameHighlight=()=>getComputedStyle(row).backgroundColor===hoverBackground&&getComputedStyle(row).boxShadow==='none';
if(!window.__clipboardActionFocusProbe){
  if(document.activeElement!==search)return {ready:false};
  if(hoverBackground==='rgba(0, 0, 0, 0)'||row.hasAttribute('data-record-target')||getComputedStyle(row).backgroundColor!=='rgba(0, 0, 0, 0)')throw Error('search focus must not highlight the initial keyboard target');
  window.__clipboardActionFocusProbe=true;
  button.focus();
}
if(document.activeElement!==button||getComputedStyle(button).outlineStyle!=='none')throw Error('record button must receive focus without a frame');
if(!sameHighlight())return {ready:false};
delete window.__clipboardActionFocusProbe;
search.focus({preventScroll:true});
if(!search.dispatchEvent(new KeyboardEvent('keydown',{key:' ',code:'Space',bubbles:true,cancelable:true})))throw Error('search cannot type a space');
return {ready:true,keyboardTarget:row.dataset.recordId};
"#)?);
    on_main(app, |app| {
        app.state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_pinned = false;
        apply_translation(app)
    })?;
    samples.push(evaluate_view_dom(app, "clipboard", r#"
const row=document.querySelector('[data-record-id=action-feedback] .history-row-select');
row.focus();
const handled=!row.dispatchEvent(new KeyboardEvent('keydown',{code:'KeyC',key:'c',metaKey:true,bubbles:true,cancelable:true}));
if(!handled)throw Error('list must handle the built-in record copy shortcut');
return {copyShortcutHandled:true};
"#)?);
    verify_record_beam_motion(app, samples)?;
    for (label, active) in [("Tag", true), ("Remove tag", false)] {
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id=action-feedback]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:40,clientY:100}));return true;"#,
        )?;
        wait_records(
            app,
            &format!(
                r#"const item=[...document.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==={label:?});if(!item)return {{ready:false}};item.click();return {{ready:true}};"#
            ),
        )?;
        let favorite = wait_records(
            app,
            &format!(
                r#"const row=document.querySelector('[data-record-id=action-feedback]'),select=row?.querySelector('.history-row-select'),desc=select?.getAttribute('aria-description')??'',hasFav=desc.includes('Tagged');return {{ready:!document.querySelector('[role=menu]')&&hasFav==={active},favorite:hasFav,beams:document.querySelectorAll('[role=progressbar]').length}};"#
            ),
        )?;
        if favorite["beams"] != 0 {
            return Err(format!("favorite feedback: {favorite}"));
        }
        samples.push(favorite);
        if active {
            evaluate_view_dom(
                app,
                "clipboard",
                r#"document.querySelector('.clipboard-panel .history-filter-trigger').click();return true;"#,
            )?;
            wait_records(
                app,
                &format!(
                    r#"return {{ready:!!document.querySelector('.history-filter-popover [data-filter-option="{feedback_bookmark_filter}"]')}};"#
                ),
            )?;
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"document.querySelector('.history-filter-popover [data-filter-option="{feedback_bookmark_filter}"]').click();return true;"#
                ),
            )?;
            let footer = wait_records(
                app,
                &format!(
                    r#"const b=document.querySelector('.clipboard-panel .history-filter-trigger'),i=b?.querySelector('.history-symbol'),color=i&&getComputedStyle(i).color,dark=document.documentElement.dataset.appearance==='dark'||(document.documentElement.dataset.appearance!=='light'&&matchMedia('(prefers-color-scheme: dark)').matches),amber=dark?'rgb(242, 194, 0)':'rgb(178, 133, 0)';return {{ready:b?.dataset.filter==={feedback_bookmark_filter:?}&&color===amber,symbol:i?.dataset.symbol,color}};"#
                ),
            )?;
            if footer["symbol"] != "bookmark" {
                return Err(format!("footer favorite: {footer}"));
            }
            samples.push(footer);
            wait_records(
                app,
                "return {ready:!!document.querySelector('[data-record-id=action-feedback]')};",
            )?;
            evaluate_view_dom(app,"clipboard","document.querySelector('[data-record-id=action-feedback]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:40,clientY:100}));return true;")?;
            let menu = wait_records(
                app,
                r#"const b=[...document.querySelectorAll('[role=menuitem]')].find(b=>b.querySelector('.record-menu-label')?.textContent==='Remove bookmark'),i=b?.querySelector('.history-symbol'),color=i&&getComputedStyle(i).color,dark=document.documentElement.dataset.appearance==='dark'||(document.documentElement.dataset.appearance!=='light'&&matchMedia('(prefers-color-scheme: dark)').matches),amber=dark?'rgb(242, 194, 0)':'rgb(178, 133, 0)';return {ready:!!i&&color===amber,symbol:i?.dataset.symbol,color};"#,
            )?;
            if menu["symbol"] != "bookmark" {
                return Err(format!("menu favorite: {menu}"));
            }
            samples.push(menu);
            evaluate_view_dom(app,"clipboard","document.querySelector('[role=menu]').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));document.querySelector('.clipboard-panel .history-filter-trigger').click();return true;")?;
            wait_records(
                app,
                r#"return {ready:!document.querySelector('[role=menu]')&&!!document.querySelector('.history-filter-popover [data-filter-option="all"]')};"#,
            )?;
            evaluate_view_dom(
                app,
                "clipboard",
                r#"document.querySelector('.history-filter-popover [data-filter-option="all"]').click();return true;"#,
            )?;
            wait_records(app,"return {ready:!document.querySelector('.history-filter-popover')&&!!document.querySelector('.clipboard-panel[data-focus-ready] [data-record-id=action-feedback]')&&document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==='all'};")?;
        }
    }
    for active in [true, false] {
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const row=document.querySelector('[data-record-id=action-feedback] .history-row-select');
row.focus();
if(row.dispatchEvent(new KeyboardEvent('keydown',{code:'KeyD',key:'d',metaKey:true,bubbles:true,cancelable:true})))throw Error('default favorite shortcut was not handled');
return true;
"#,
        )?;
        samples.push(wait_records(
            app,
            &format!(
                r#"
const select=document.querySelector('[data-record-id=action-feedback] .history-row-select');
const hasFav=(select?.getAttribute('aria-description')??'').includes('Tagged');
return {{ready:hasFav==={active},keyboardFavorite:{active}}};
"#
            ),
        )?);
    }
    verify_direct_delete(app, "clipboard", samples)?;
    Ok(())
}

fn run_clipboard_action_timing(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |app| {
            let window = clipboard_host(app)?;
            window.show().map_err(|_| "window_show")?;
            window.set_focus().map_err(|_| "window_focus")?;
            activate_application();
            app.get_webview("clipboard")
                .ok_or("missing clipboard view")?
                .set_focus()
                .map_err(|_| "window_focus")?;
            Ok(())
        })?;
        for _ in 0..100 {
            let sample = evaluate_view_dom(
                app,
                "clipboard",
                r#"
const panel=document.querySelector('.clipboard-panel');if(!panel)return {ready:false};
const rows=[...panel.querySelectorAll('.history-row:not([hidden])')];
return {ready:true,headerless:rows.every(row=>!row.querySelector('.history-row-heading')&&!row.querySelector('.history-row-actions')&&!row.querySelector('time')),rowCount:rows.length};
"#,
            )?;
            if sample["ready"] == true {
                if sample["headerless"] != true {
                    return Err(format!(
                        "clipboard rows must omit headers and inline actions: {sample}"
                    ));
                }
                samples.push(sample);
                verify_clipboard_action_feedback(app, &mut samples)?;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("clipboard action test did not load".into())
    })();
    DomCase {
        name: "clipboard action timing",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_media_layout(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let root = std::env::temp_dir().join(format!("nami-media-ui-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let folder = root.join("Folder");
        let folder_two = root.join("FolderTwo");
        let notes = root.join("Notes.txt");
        std::fs::create_dir_all(&folder).map_err(|_| "fixture")?;
        std::fs::create_dir_all(&folder_two).map_err(|_| "fixture")?;
        std::fs::write(&notes, b"synthetic notes").map_err(|_| "fixture")?;
        let image = root.join("Preview.JPG");
        std::fs::write(
            &image,
            include_bytes!("../../tests/fixtures/clipboard-preview.jpg"),
        )
        .map_err(|_| "fixture")?;
        let wide_bytes = include_bytes!("../../tests/fixtures/clipboard-wide.png");
        let image_root = crate::clipboard_runtime::image_root(app)?;
        let (wide_rel, _) =
            nami::clipboard::store_image_with_status(&image_root, wide_bytes, "png")
                .map_err(|_| "fixture")?;
        app.state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("missing test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "media-wide".into(),
                kind: "image".into(),
                text: String::new(),
                date: "2099-01-01T00:00:07Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(wide_rel),
                fingerprint: nami::clipboard::fingerprint("image", wide_bytes),
            })?;
        for (id, date, paths) in [
            ("media-image", "2099-01-01T00:00:06Z", vec![image.clone()]),
            (
                "media-files",
                "2099-01-01T00:00:05Z",
                vec![
                    image.clone(),
                    folder.clone(),
                    root.join("Missing.txt"),
                    root.join("Hidden.txt"),
                ],
            ),
            (
                "media-folders",
                "2099-01-01T00:00:04Z",
                vec![folder.clone(), folder_two],
            ),
            (
                "media-docs",
                "2099-01-01T00:00:03Z",
                vec![notes.clone(), image],
            ),
            ("media-single-folder", "2099-01-01T00:00:02Z", vec![folder]),
            ("media-single-file", "2099-01-01T00:00:01Z", vec![notes]),
        ] {
            let text = serde_json::to_string(&paths).map_err(|_| "fixture")?;
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .as_mut()
                .ok_or("missing test database")?
                .clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "files".into(),
                    text: text.clone(),
                    date: date.into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: nami::clipboard::fingerprint("files", text.as_bytes()),
                })?;
        }
        on_main(app, |app| {
            clipboard_host(app)?.show().map_err(|_| "window_show")?;
            Ok(())
        })?;
        let mut loaded = false;
        for _ in 0..150 {
            let sample = evaluate_view_dom(
                app,
                "clipboard",
                r#"
if(!window.__TAURI_INTERNALS__?.invoke)return {ready:false};
if(!window.__namiPreviewBudgetCheck){
  window.__namiPreviewBudgetCheck={done:false};
  Promise.all([0,2049].map(maxPixels=>window.__TAURI_INTERNALS__.invoke('clipboard_image',{recordId:'media-wide',maxPixels}).then(()=>false,error=>error==='invalid_argument'))).then(results=>{window.__namiPreviewBudgetCheck={done:true,rejected:results.every(Boolean)};});
}
if(!window.__namiPreviewBudgetCheck.done)return {ready:false};
const imageThumb=document.querySelector('[data-record-id="media-image"] .clipboard-file-thumb > img');
const imageThumbBox=document.querySelector('[data-record-id="media-image"] .clipboard-file-thumb');
const imageRow=document.querySelector('[data-record-id="media-image"] .clipboard-file');
const wide=document.querySelector('[data-record-id="media-wide"] .clipboard-image-preview > img');
const fileIds=['media-files','media-folders','media-docs','media-single-folder','media-single-file'];
const fileEls=fileIds.map(id=>document.querySelector(`[data-record-id="${id}"] .clipboard-files`));
if(!imageThumb?.naturalWidth||!wide?.naturalWidth||fileEls.some((el,idx)=>{
  if(!el)return true;
  if(idx>=3){const img=el.querySelector('img.clipboard-file-icon-img');return !img||!img.naturalWidth;}
  return !el.querySelector('.clipboard-file-count-badge');
}))return {ready:false};
const wideRect=wide.getBoundingClientRect();
const thumbRect=imageThumb.getBoundingClientRect();
const thumbBoxStyle=imageThumbBox?getComputedStyle(imageThumbBox):null;
const thumbAfterStyle=imageThumbBox?getComputedStyle(imageThumbBox,'::after'):null;
const imageName=imageRow?.querySelector('.clipboard-file-name')?.textContent??'';
const summaries=Object.fromEntries(fileIds.map((id,idx)=>{
  const rows=[...fileEls[idx].querySelectorAll('.clipboard-file')];
  const row=rows[0],slot=row.querySelector('.clipboard-row-icon'),slotRect=slot.getBoundingClientRect(),name=row.querySelector('.clipboard-file-name'),nameStyle=getComputedStyle(name);
  const img=slot.querySelector('img.clipboard-file-icon-img');
  const badge=slot.querySelector('.clipboard-file-count-badge');
  const items=[...name.querySelectorAll('.clipboard-file-name-item')].map(el=>({text:el.textContent,missing:el.dataset.missing??null,decoration:getComputedStyle(el).textDecorationLine}));
  return [id,{rowCount:rows.length,icon:slot.dataset.fileIcon,fileCount:slot.dataset.fileCount?Number(slot.dataset.fileCount):null,badgeText:badge?.textContent??null,imgCount:slot.querySelectorAll('img').length,naturalWidth:img?.naturalWidth??0,iconWidth:slotRect.width,iconHeight:slotRect.height,gap:getComputedStyle(row).columnGap,path:row.title,missing:row.dataset.missing,text:name.textContent,whiteSpace:nameStyle.whiteSpace,textOverflow:nameStyle.textOverflow,items}];
}));
return {ready:true,budgetRejected:window.__namiPreviewBudgetCheck.rejected,wide:{naturalWidth:wide.naturalWidth,naturalHeight:wide.naturalHeight,width:wideRect.width,height:wideRect.height,maxHeight:getComputedStyle(wide).maxHeight,dpr:devicePixelRatio},csp:document.querySelector('meta[http-equiv="Content-Security-Policy"]')?.content??null,sourceScheme:imageThumb.src.split(':')[0],image:{naturalWidth:imageThumb.naturalWidth,naturalHeight:imageThumb.naturalHeight,width:thumbRect.width,height:thumbRect.height,name:imageName,objectFit:getComputedStyle(imageThumb).objectFit,borderRadius:thumbBoxStyle?.borderRadius??'',thumbBg:thumbBoxStyle?.backgroundColor??'',thumbAfter:thumbAfterStyle?.content??'none',path:imageRow?.title??'',gap:imageRow?getComputedStyle(imageRow).columnGap:'',ratio:imageThumb.naturalWidth/imageThumb.naturalHeight},summaries};
"#,
            )?;
            if sample["ready"] == true {
                if sample["wide"]["maxHeight"] != "64px"
                    || sample["wide"]["height"].as_f64().unwrap_or(100.) > 64.1
                    || sample["sourceScheme"] != "nami-media"
                    || sample["image"]["width"] != 22
                    || sample["image"]["height"] != 22
                    || sample["image"]["naturalWidth"] != 44
                    || sample["image"]["naturalHeight"] != 44
                    || sample["image"]["name"] != "Preview.JPG"
                    || sample["image"]["objectFit"] != "cover"
                    || sample["image"]["borderRadius"] != "6px"
                    || sample["image"]["thumbBg"] != "rgba(0, 0, 0, 0)"
                    || sample["image"]["thumbAfter"] == "none"
                    || sample["image"]["gap"] != "8px"
                    || !sample["image"]["path"]
                        .as_str()
                        .unwrap_or_default()
                        .is_empty()
                    || sample["budgetRejected"] != true
                {
                    return Err(format!("media image sizing: {sample}"));
                }
                let wide = &sample["wide"];
                let required = (wide["width"].as_f64().unwrap() * wide["dpr"].as_f64().unwrap())
                    .ceil()
                    .min(2048.0);
                if wide["naturalWidth"].as_f64().unwrap() < required
                    || wide["naturalWidth"].as_f64().unwrap() > 2048.0
                    || (wide["naturalWidth"].as_f64().unwrap()
                        / wide["naturalHeight"].as_f64().unwrap()
                        - 8.0)
                        .abs()
                        > 0.02
                {
                    return Err(format!("preview resolution below display pixels: {sample}"));
                }
                let image = &sample["image"];
                if (image["ratio"].as_f64().unwrap() - 1.0).abs() > 0.02 {
                    return Err(format!("image ratio: {sample}"));
                }
                let summaries = &sample["summaries"];
                for (id, expected_icon, expected_badge, expected_img_count, expected_text) in [
                    (
                        "media-files",
                        "mixed",
                        Some("4"),
                        0u64,
                        "Preview.JPG, Folder, Missing.txt, Hidden.txt",
                    ),
                    (
                        "media-folders",
                        "folders",
                        Some("2"),
                        0u64,
                        "Folder, FolderTwo",
                    ),
                    (
                        "media-docs",
                        "files",
                        Some("2"),
                        0u64,
                        "Notes.txt, Preview.JPG",
                    ),
                    ("media-single-folder", "folder", None, 1u64, "Folder"),
                    ("media-single-file", "file", None, 1u64, "Notes.txt"),
                ] {
                    let row = &summaries[id];
                    let badge_ok = match expected_badge {
                        Some(label) => row["badgeText"] == label,
                        None => row["badgeText"].is_null() && row["naturalWidth"] == 44,
                    };
                    if row["rowCount"] != 1
                        || row["icon"] != expected_icon
                        || row["imgCount"].as_u64() != Some(expected_img_count)
                        || !badge_ok
                        || row["text"] != expected_text
                        || row["iconWidth"] != 22
                        || row["iconHeight"] != 22
                        || row["gap"] != "8px"
                        || row["whiteSpace"] != "nowrap"
                        || row["textOverflow"] != "ellipsis"
                        || !row["path"].as_str().unwrap_or_default().is_empty()
                    {
                        return Err(format!("media file summary ({id}): {sample}"));
                    }
                }
                let mixed_items = summaries["media-files"]["items"]
                    .as_array()
                    .ok_or("mixed file items")?;
                if mixed_items.len() != 4
                    || mixed_items[0]["missing"].is_string()
                    || mixed_items[1]["missing"].is_string()
                    || mixed_items[2]["missing"] != "true"
                    || mixed_items[2]["decoration"] != "line-through"
                    || mixed_items[3]["missing"] != "true"
                {
                    return Err(format!("media mixed missing items: {sample}"));
                }
                samples.push(sample);
                loaded = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if !loaded {
            return Err("clipboard media did not load".into());
        }
        records_mode(app, "clipboard")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const btn=document.querySelector('.clipboard-panel .records-details');if(btn.getAttribute('aria-expanded')!=='true')btn.click();return true;"#,
        )?;
        wait_records(
            app,
            r#"return {ready:document.querySelector('.clipboard-panel .records-details')?.getAttribute('aria-expanded')==='true'};"#,
        )?;
        wait_dom(
            app,
            r#"return {ready:!!document.querySelector('.clipboard-detail .clipboard-detail-metadata')};"#,
        )?;
        for (record_id, expected_labels, expected_count) in [
            (
                "media-docs",
                serde_json::json!(["Application", "Type", "Count", "Copied"]),
                Some("2"),
            ),
            (
                "media-files",
                serde_json::json!(["Application", "Type", "Count", "Copied"]),
                Some("4"),
            ),
            (
                "media-single-file",
                serde_json::json!(["Application", "Type", "Size", "Copied"]),
                None,
            ),
        ] {
            let id_json = serde_json::to_string(record_id).unwrap();
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    "window.__TAURI_INTERNALS__.invoke('clipboard_details_select',{{recordId:{id_json},browsing:true}});return true;"
                ),
            )?;
            let expected_count_json = serde_json::to_string(&expected_count).unwrap();
            let detail_sample = wait_dom(
                app,
                &format!(
                    r#"
const meta=document.querySelector('.clipboard-detail .clipboard-detail-metadata');
if(!meta)return {{ready:false}};
const labels=[...meta.children].map(e=>e.firstElementChild?.textContent);
const count=meta.querySelector('[data-meta="count"] > span:last-child')?.textContent??null;
const items=document.querySelectorAll('.clipboard-detail .clipboard-smart-file-item').length;
const titles=document.querySelectorAll('.clipboard-detail [title]').length;
const targetCount={expected_count_json};
const ready=targetCount===null?(count===null&&items===1):(count===targetCount&&items===Number(targetCount));
return {{ready,labels,count,items,titles}};
"#
                ),
            )?;
            if detail_sample["labels"] != expected_labels || detail_sample["titles"] != 0 {
                return Err(format!(
                    "media detail metadata ({record_id}): {detail_sample}"
                ));
            }
            samples.push(detail_sample);
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const btn=document.querySelector('.clipboard-panel .records-details');if(btn.getAttribute('aria-expanded')==='true')btn.click();return true;"#,
        )?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    DomCase {
        name: "clipboard media layout",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_editor_layout(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        let paths = serde_json::to_string(&vec![std::env::temp_dir()
            .join("nami-synthetic-layout.png")
            .to_string_lossy()
            .into_owned()])
        .map_err(|_| "fixture")?;
        app.state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("missing test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "editor-layout".into(),
                kind: "files".into(),
                text: paths.clone(),
                date: "2099-01-01T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: nami::clipboard::fingerprint("files", paths.as_bytes()),
            })?;
        on_main(app, |app| {
            clipboard_host(app)?.show().map_err(|_| "window_show")?;
            app.get_webview("clipboard")
                .ok_or("missing clipboard view")?
                .set_focus()
                .map_err(|_| "window_focus")?;
            Ok(())
        })?;
        for _ in 0..100 {
            let sample = evaluate_view_dom(
                app,
                "clipboard",
                r#"
const row=document.querySelector('[data-record-id="editor-layout"]');if(!row)return {ready:false};
const card=document.querySelector('.clipboard-editor');
if(!card){const note=[...document.querySelectorAll('.clipboard-context-menu button')].find(button=>button.querySelector('.record-menu-label')?.textContent==='Note');if(note)note.click();else row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:20,clientY:60}));return {ready:false};}
const input=card.querySelector('input'),content=card.querySelector('textarea');if(!content||input.disabled)return {ready:false};
const labels=[...card.querySelectorAll('.clipboard-editor-label')],style=getComputedStyle(content);
return {ready:true,headings:card.querySelectorAll('h1,h2,h3').length,hints:card.querySelectorAll('.clipboard-editor-hint').length,labels:labels.map(label=>label.textContent),keys:[...card.querySelectorAll('.clipboard-editor-actions kbd')].map(key=>key.textContent),weights:labels.map(label=>getComputedStyle(label).fontWeight),fontStyle:style.fontStyle,contentWeight:style.fontWeight,labelStyle:getComputedStyle(labels[1]).fontStyle,value:content.value,disabled:content.disabled,readonly:content.readOnly,color:style.color,editableColor:getComputedStyle(input).color,resize:style.resize,alignment:labels.map((label,index)=>{const a=label.getBoundingClientRect(),b=[input,content][index].getBoundingClientRect();return {left:Math.abs(a.left-b.left),right:Math.abs(a.right-b.right)};})};
"#,
            )?;
            if sample["ready"] == true {
                if sample["headings"] != 0
                    || sample["hints"] != 0
                    || sample["labels"] != serde_json::json!(["Title", "Content"])
                    || sample["keys"] != serde_json::json!(["Esc", "↵"])
                    || sample["weights"] != serde_json::json!(["600", "600"])
                    || sample["fontStyle"] != "italic"
                    || sample["contentWeight"] != "600"
                    || sample["labelStyle"] != "normal"
                    || sample["value"] != "Non-editable content"
                    || sample["disabled"] != true
                    || sample["readonly"] != true
                    || sample["color"] == sample["editableColor"]
                    || sample["resize"] != "none"
                {
                    return Err(format!("clipboard editor styling: {sample}"));
                }
                for gap in sample["alignment"]
                    .as_array()
                    .ok_or("missing editor alignment")?
                {
                    if gap["left"].as_f64().unwrap_or(99.0) > 0.5
                        || gap["right"].as_f64().unwrap_or(99.0) > 0.5
                    {
                        return Err(format!("clipboard editor label alignment: {sample}"));
                    }
                }
                samples.push(sample);
                let operation_before_blur =
                    app.state::<AppState>().operation.load(Ordering::SeqCst);
                on_main(app, |app| {
                    // Exercise the same shared-host hide used by automatic paste.
                    hide_after_clipboard_use(app)
                })?;
                for _ in 0..80 {
                    let dismissed = evaluate_view_dom(
                        app,
                        "clipboard",
                        "return !document.querySelector('.clipboard-editor');",
                    )?;
                    if dismissed == true {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                if app.state::<AppState>().operation.load(Ordering::SeqCst) != operation_before_blur
                {
                    return Err("clipboard focus loss cancelled the automatic paste token".into());
                }
                samples.push(serde_json::json!({"automaticHidePreservesPasteToken":true}));
                on_main(app, |app| {
                    clipboard_host(app)?;
                    Ok(())
                })?;
                let restored = evaluate_view_dom(app,"clipboard", "return {editor:!!document.querySelector('.clipboard-editor'),menu:!!document.querySelector('.clipboard-context-menu'),search:document.querySelector('.history-search input').value,filter:document.querySelector('.history-filter-trigger')?.dataset.filter??null};")?;
                if restored["editor"] != false
                    || restored["menu"] != false
                    || restored["search"] != ""
                    || restored["filter"] != "all"
                {
                    return Err(format!(
                        "clipboard reopen did not restore defaults: {restored}"
                    ));
                }
                samples.push(restored);
                for (title, key, expected) in [
                    ("Saved with Enter", "Enter", "Saved with Enter"),
                    ("Cancelled with Esc", "Escape", "Saved with Enter"),
                ] {
                    evaluate_view_dom(
                        app,
                        "clipboard",
                        r#"document.querySelector('[data-record-id="editor-layout"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:60,clientY:100}));return true;"#,
                    )?;
                    wait_records(
                        app,
                        r#"const item=[...document.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Note');if(!item)return {ready:false};item.click();return {ready:true};"#,
                    )?;
                    wait_records(app, "const input=document.querySelector('.clipboard-editor input');return {ready:!!input&&!input.disabled};")?;
                    let title = serde_json::to_string(title).map_err(|_| "fixture")?;
                    evaluate_view_dom(
                        app,
                        "clipboard",
                        &format!(
                            r#"
const input=document.querySelector('.clipboard-editor input');
Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,{title});
input.dispatchEvent(new Event('input',{{bubbles:true}}));
input.dispatchEvent(new KeyboardEvent('keydown',{{key:'{key}',bubbles:true,cancelable:true}}));return true;
"#
                        ),
                    )?;
                    if key == "Escape" {
                        wait_records(
                            app,
                            r#"const confirm=document.querySelector('.clipboard-navigation-confirm[role="alertdialog"]');if(!confirm)return {ready:false};const discard=[...confirm.querySelectorAll('button')].find(el=>el.textContent==='Discard');if(!discard)return {ready:false};discard.click();return {ready:true};"#,
                        )?;
                    }
                    samples.push(wait_records(app, &format!(r#"
const row=document.querySelector('[data-record-id="editor-layout"]');
return {{ready:!document.querySelector('.clipboard-editor')&&row?.textContent.includes('{expected}')&&!row?.textContent.includes('Cancelled with Esc'),key:'{key}'}};
"#))?);
                }
                // Clean Escape on an unedited editor still closes immediately without opening confirmation.
                evaluate_view_dom(
                    app,
                    "clipboard",
                    r#"document.querySelector('[data-record-id="editor-layout"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:60,clientY:100}));return true;"#,
                )?;
                wait_records(
                    app,
                    r#"const item=[...document.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Note');if(!item)return {ready:false};item.click();return {ready:true};"#,
                )?;
                wait_records(app, "const input=document.querySelector('.clipboard-editor input');return {ready:!!input&&!input.disabled};")?;
                evaluate_view_dom(
                    app,
                    "clipboard",
                    r#"const input=document.querySelector('.clipboard-editor input');input.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}));return true;"#,
                )?;
                samples.push(wait_records(
                    app,
                    r#"return {ready:!document.querySelector('.clipboard-editor')&&!document.querySelector('.clipboard-navigation-confirm[role="alertdialog"]'),cleanEscape:true};"#,
                )?);
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("clipboard editor did not load".into())
    })();
    DomCase {
        name: "clipboard editor layout",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn wait_records(app: &AppHandle, script: &str) -> Result<serde_json::Value, String> {
    wait_records_attempts(app, script, 120)
}

fn wait_records_attempts(
    app: &AppHandle,
    script: &str,
    attempts: usize,
) -> Result<serde_json::Value, String> {
    let mut last = serde_json::Value::Null;
    for _ in 0..attempts {
        last = evaluate_view_dom(app, "clipboard", script)?;
        if last["ready"] == true {
            return Ok(last);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!("records WebView did not settle: {last}"))
}

/// Arranges the opening focus for a native case. The product default opens on the first record;
/// cases that continue from the search field opt into `Search` explicitly.
fn set_opening_focus(app: &AppHandle, focus: RecordsOpenFocus) -> Result<(), String> {
    let state = app.state::<AppState>();
    state.clipboard_options.lock().unwrap().records_open_focus = focus;
    crate::clipboard_preferences::publish_controls(app, &state);
    Ok(())
}

#[derive(Clone, Copy)]
enum OpeningFocus {
    Search,
    FirstRecord,
}

fn records_mode(app: &AppHandle, _mode: &'static str) -> Result<(), String> {
    set_opening_focus(app, RecordsOpenFocus::Search)?;
    on_main(app, move |app| {
        let window = create(app, "translation")?;
        {
            let state = app.state::<AppState>();
            let mut state = state.windows.lock().unwrap();
            state.show_clipboard();
            state.records_focus += 1;
            state.clipboard_pinned = true;
            state.translation_pinned = true;
        }
        apply_translation(app)?;
        update_translation_level(app)?;
        window.show().map_err(|_| "window_show")?;
        Ok(())
    })?;
    wait_motion(app)?;
    let selector = ".clipboard-panel";
    wait_records(app, &format!("const p=document.querySelector('{selector}');return {{ready:!!p&&p.getClientRects().length>0&&!p.closest('[hidden]')&&!!p.querySelector('.history-row:not([hidden])')&&!!p.querySelector('.history-search input')}};"))?;
    // Focus the mounted child after WK startup, which can otherwise replace its native responder.
    on_main(app, |app| {
        let window = app.get_window("translation").ok_or("translation window")?;
        window.set_focus().map_err(|_| "window_focus")?;
        activate_application();
        app.get_webview("clipboard")
            .ok_or("records child")?
            .set_focus()
            .map_err(|_| "records focus")?;
        Ok(())
    })?;
    wait_records(app, &format!("const p=document.querySelector('{selector}'),visible=!!p&&p.getClientRects().length>0&&!p.closest('[hidden]'),rows=p?.querySelectorAll('.history-row:not([hidden])').length??0,focused=document.hasFocus(),searchFocused=!!p&&document.activeElement===p.querySelector('.history-search input');return {{ready:visible&&rows>0&&focused&&searchFocused,panel:!!p,visible,rows,focused,searchFocused,activeElement:document.activeElement?.className,error:p?.querySelector('[role=alert]')?.textContent,loading:!!p?.querySelector('[role=progressbar]')}};"))?;
    evaluate_view_dom(app,"clipboard","window.__recordsPresented=false;requestAnimationFrame(()=>requestAnimationFrame(()=>{window.__recordsPresented=true;}));return true;")?;
    wait_records(
        app,
        "return {ready:window.__recordsPresented&&document.fonts.status==='loaded',presented:window.__recordsPresented,fonts:document.fonts.status};",
    )?;
    Ok(())
}

const RECORDS_SNAPSHOT: &str = r#"
const p=[...document.querySelectorAll('.history-panel')].find(p=>p.getClientRects().length&&!p.closest('[hidden]'));
if(!p||!p.querySelector('.history-row'))return {ready:false};
window.__recordNodeIds??=new WeakMap();window.__recordNodeSequence??=0;
const nodeId=node=>{if(!window.__recordNodeIds.has(node))window.__recordNodeIds.set(node,++window.__recordNodeSequence);return window.__recordNodeIds.get(node);};
const box=e=>{const r=e.getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height};};
const icon=e=>{const s=getComputedStyle(e),i=e.querySelector('.history-symbol, .history-filter-svg')||e;return {symbol:i.dataset?.symbol??null,mask:getComputedStyle(i).webkitMaskImage,color:s.color,opacity:s.opacity,...box(i)};};
const row=p.querySelector('.history-items .history-row:not([hidden])')||p.querySelector('.history-row:not([hidden])');
const search=p.querySelector('.history-search'),input=search.querySelector('input'),footer=p.querySelector('.history-footer'),scroller=p.querySelector('[role=scrollbar]');
const probe=row.cloneNode(true);probe.classList.remove('selected','context-target');probe.removeAttribute('data-record-target');p.append(probe);const ordinaryBackground=getComputedStyle(probe).backgroundColor;probe.classList.add('selected');const detailBackground=getComputedStyle(probe).backgroundColor;probe.setAttribute('data-record-target','true');const targetBackground=getComputedStyle(probe).backgroundColor;probe.remove();
return {ready:true,kind:p.id==='translation-history'?'translation':'clipboard',panel:nodeId(p),width:p.getBoundingClientRect().width,
rows:[...p.querySelectorAll('.history-row:not([hidden])')].map(r=>({id:r.dataset.recordId,node:nodeId(r),selected:r.classList.contains('selected'),pinned:r.classList.contains('pinned')})),
search:{...box(search),border:getComputedStyle(search).borderTopWidth,radius:getComputedStyle(search).borderRadius,shadow:getComputedStyle(search).boxShadow,font:getComputedStyle(input).fontSize,caret:getComputedStyle(input).caretColor},query:input.value,
toolbar:[...p.querySelectorAll('.history-toolbar > button')].map(b=>({...box(b),...icon(b),pressed:b.getAttribute('aria-pressed'),expanded:b.getAttribute('aria-expanded'),disabled:b.disabled})),
hasRowHeading:!!row.querySelector('.history-row-heading'),hasRowActions:!!row.querySelector('.history-row-actions'),hasRowTime:!!row.querySelector('time'),
targetBackground,detailBackground,ordinaryBackground,
previewFont:getComputedStyle(row.querySelector('.history-preview')).fontSize,
footer:{...box(footer),keyboard:icon(footer.querySelector('.history-shortcuts')),count:footer.querySelector('.history-record-count').textContent},
scrollbar:scroller?{...box(scroller),visible:scroller.classList.contains('visible'),transition:getComputedStyle(scroller.firstElementChild).transitionDuration}:null,
mask:getComputedStyle(p.querySelector('.history-list')).webkitMaskImage,error:document.querySelector('.global-error')?.textContent};
"#;

fn verify_direct_delete(
    app: &AppHandle,
    mode: &str,
    samples: &mut Vec<serde_json::Value>,
) -> Result<(), String> {
    let selector = if mode == "clipboard" {
        ".clipboard-panel"
    } else {
        "#translation-history"
    };
    evaluate_view_dom(
        app,
        "clipboard",
        &format!(
            r#"const p=document.querySelector('{selector}'),row=p.querySelector('.history-items .history-row:not([hidden])');if(!row)throw Error('missing row');window.__deleteRecord=row.dataset.recordId;row.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:60,clientY:100}}));return true;"#
        ),
    )?;
    let before = wait_records(
        app,
        r#"const menu=document.querySelector('.record-context-menu'),b=menu?.querySelector('.clipboard-menu-delete:not(:disabled)');if(!b)return {ready:false};const red=document.createElement('span');red.style.color='var(--history-red)';menu.append(red);const expected=getComputedStyle(red).color;red.remove();const color=getComputedStyle(b).color;b.click();return {ready:true,color,expected};"#,
    )?;
    if before["color"] != before["expected"] {
        return Err(format!(
            "{mode} delete is not red before clicking: {before}"
        ));
    }
    samples.push(before);
    samples.push(wait_records(app, r#"return {ready:!document.querySelector(`[data-record-id="${window.__deleteRecord}"]`),deleted:window.__deleteRecord};"#)?);
    Ok(())
}

fn run_records_geometry(app: &AppHandle) -> DomCase {
    if let Err(error) = on_main(app, |app| {
        let window = create(app, "translation")?;
        if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
            let app_state = app.state::<AppState>();
            let mut state = app_state.windows.lock().unwrap();
            state.clipboard_pinned = true;
            state.translation_pinned = true;
            drop(state);
            window.show().map_err(|_| "window_show")?;
            window.set_always_on_top(true).map_err(|_| "window_pin")?;
        }
        Ok(())
    }) {
        return DomCase {
            name: "records geometry",
            passed: false,
            error: Some(error),
            samples: Vec::new(),
        };
    }
    let mut cases = run(app);
    if std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1") {
        cases.extend(run_visible_paced(app));
    }
    let hits = run_resize_hit_targets(app);
    record_case(
        &mut cases,
        "detail open and close use matching native timing",
        |samples| {
            on_main(app, |app| {
                reset(app, 360.0, 700.0)?;
                let state = app.state::<AppState>();
                state.windows.lock().unwrap().clipboard_detail_visible = false;
                layout_clipboard(app, false)?;
                let window = app.get_window("translation").ok_or("window")?;
                window.show().map_err(|_| "window_show")?;
                Ok(())
            })?;
            for visible in [true, false, true, false] {
                on_main(app, move |app| {
                    app.state::<AppState>()
                        .windows
                        .lock()
                        .unwrap()
                        .clipboard_detail_visible = visible;
                    apply_translation(app)
                })?;
                std::thread::sleep(Duration::from_millis(320));
                let frame = on_main(app, move |app| {
                    let state = app.state::<AppState>();
                    let state = state.windows.lock().unwrap();
                    if state.motion_anchor.is_some() {
                        return Err("detail motion exceeded 280ms plus two frame allowance".into());
                    }
                    equal(
                        state.right_extent,
                        if visible { 700.0 } else { 0.0 },
                        "detail final extent",
                    )?;
                    drop(state);
                    geometry(app)
                })?;
                equal(
                    frame.window_width,
                    if visible { 1060.0 } else { 360.0 },
                    "detail final native width",
                )?;
                samples.push(frame);
            }
            Ok(())
        },
    );
    let error = cases
        .iter()
        .find(|case| !case.passed)
        .map(|case| format!("{}: {:?}", case.name, case.error))
        .or(hits.error.clone());
    DomCase {
        name: "records geometry",
        passed: error.is_none(),
        error,
        samples: vec![serde_json::json!({"geometry":cases,"hitTargets":hits})],
    }
}

fn run_records_pinned(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let root = std::env::temp_dir().join(format!("nami-pinned-ui-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        std::fs::create_dir_all(&root).map_err(|_| "fixture")?;
        let image = root.join("Preview.jpg");
        std::fs::write(
            &image,
            include_bytes!("../../tests/fixtures/clipboard-preview.jpg"),
        )
        .map_err(|_| "fixture")?;
        for index in 0..24 {
            let kind = if index == 2 { "files" } else { "text" };
            let text = if kind == "files" {
                serde_json::to_string(&[&image]).map_err(|_| "fixture")?
            } else {
                format!("Synthetic pinned boundary record {index}\n").repeat(5)
            };
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .as_mut()
                .ok_or("isolated database")?
                .clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: format!("pinned-boundary-{index}"),
                    kind: kind.into(),
                    text: text.clone(),
                    date: format!("2099-01-01T00:00:{:02}Z", 24 - index),
                    is_favorite: false,
                    is_pinned: index < 2,
                    source_app: None,
                    image_path: None,
                    fingerprint: nami::clipboard::fingerprint(kind, text.as_bytes()),
                })?;
        }
        for mode in ["clipboard"] {
            records_mode(app, mode)?;
            if mode == "clipboard" {
                wait_records(app, "return {ready:!!document.querySelector('[data-record-id=\"pinned-boundary-2\"] img')?.naturalWidth};")?;
            }
            evaluate_view_dom(
                app,
                "clipboard",
                r#"window.__pinOrder={done:false};(async()=>{try{const p=document.querySelector('.record-view:not([hidden]) .history-panel'),command=p.id==='translation-history'?'history_record_update':'clipboard_record_update',rows=[...p.querySelectorAll('.history-items .history-row:not([hidden])')],ids=rows.slice(-2).map(r=>r.dataset.recordId),dates=rows.slice(-2).map(r=>r.querySelector('time').dateTime);for(const recordId of ids)await window.__TAURI_INTERNALS__.invoke(command,{recordId,action:'pin'});window.__pinOrder={done:true,ids,dates,command};}catch(error){window.__pinOrder={done:true,error:String(error)};}})();return true;"#,
            )?;
            let order = wait_records(
                app,
                r#"const test=window.__pinOrder,p=document.querySelector('.record-view:not([hidden]) .history-panel'),rows=[...p.querySelectorAll('.history-pinned .history-row:not([hidden])')],ids=rows.map(r=>r.dataset.recordId);return {ready:test?.done&&ids[0]===test.ids?.[1]&&ids[1]===test.ids?.[0],ids:ids.slice(0,2),dates:test.ids?.map(id=>p.querySelector(`[data-record-id="${id}"] time`).dateTime),originalDates:test.dates,error:test.error};"#,
            )?;
            if order["dates"] != order["originalDates"] {
                return Err(format!("pin changed display dates: {order}"));
            }
            samples.push(order);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"window.__pinOrderRestored=false;(async()=>{for(const recordId of window.__pinOrder.ids)await window.__TAURI_INTERNALS__.invoke(window.__pinOrder.command,{recordId,action:'pin'});window.__pinOrderRestored=true;})();return true;"#,
            )?;
            wait_records(app,"return {ready:window.__pinOrderRestored&&document.querySelectorAll('.record-view:not([hidden]) .history-pinned .history-row:not([hidden])').length===2};")?;
            for top in [0, 80, 160, 100_000] {
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"
const p=[...document.querySelectorAll('.record-view:not([hidden]) .history-panel')][0];
p.querySelector('.history-list').scrollTop={top};
window.__pinnedFrame=false;requestAnimationFrame(()=>requestAnimationFrame(()=>window.__pinnedFrame=true));return true;
"#
                    ),
                )?;
                let sample = wait_records(
                    app,
                    r#"
if(!window.__pinnedFrame)return {ready:false};
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),list=p.querySelector('.history-list'),pinned=p.querySelector('.history-pinned'),items=p.querySelector('.history-items');
const a=p.querySelector('.history-viewport').getBoundingClientRect(),b=pinned.getBoundingClientRect(),c=list.getBoundingClientRect(),style=getComputedStyle(pinned),line=getComputedStyle(pinned,'::after');
const rows=[...pinned.querySelectorAll('.history-row:not([hidden])')],first=rows[0].getBoundingClientRect(),last=rows.at(-1).getBoundingClientRect();
const ys=[a.top+1,first.bottom+1,last.bottom+1,b.bottom-1];
const sb=p.querySelector('.history-scrollbar').getBoundingClientRect(),contentTop=c.top+parseFloat(getComputedStyle(list).paddingTop||0);
return {ready:rows.length>1,mode:p.id==='translation-history'?'translation':'clipboard',scroll:list.scrollTop,maximum:list.scrollHeight-list.clientHeight,topGap:b.top-a.top,leftGap:b.left-a.left,rightGap:a.right-b.right,
covered:ys.map(y=>pinned.contains(document.elementFromPoint(a.left+a.width/2,y))),
position:style.position,background:style.backgroundColor,ordinaryBackground:getComputedStyle(items.querySelector('.history-row')).backgroundColor,opacity:style.opacity,blur:style.webkitBackdropFilter,clipped:c.top>=b.bottom&&getComputedStyle(list).overflowY==='auto',
borders:rows.map(row=>getComputedStyle(row).borderTopColor),line:{content:line.content,height:line.height,bottom:line.bottom,gradient:line.backgroundImage},
singleOwner:pinned.parentElement===list.parentElement&&items.parentElement===list,unpinnedTrack:Math.abs(sb.top-contentTop)<1&&Math.abs(sb.bottom-a.bottom)<1&&sb.top>=b.bottom-0.5};
"#,
                )?;
                samples.push(sample.clone());
                if sample["topGap"].as_f64().unwrap_or(100.0) > 0.5
                    || sample["leftGap"].as_f64().unwrap_or(100.0) > 0.5
                    || sample["rightGap"].as_f64().unwrap_or(100.0) > 0.5
                    || sample["covered"]
                        .as_array()
                        .is_none_or(|hits| hits.iter().any(|hit| hit != true))
                {
                    return Err(format!(
                        "{mode}: ordinary text or images can escape around pinned rows: {sample}"
                    ));
                }
                if sample["opacity"] != "1"
                    || sample["blur"] != "none"
                    || sample["background"] != "rgba(0, 0, 0, 0)"
                    || sample["ordinaryBackground"] != sample["background"]
                {
                    return Err(format!(
                        "{mode}: pinned region no longer shares the ordinary glass background: {sample}"
                    ));
                }
                if sample["position"] != "relative"
                    || sample["clipped"] != true
                    || sample["singleOwner"] != true
                    || sample["unpinnedTrack"] != true
                {
                    return Err(format!(
                        "{mode}: pinned or scrollbar geometry changed: {sample}"
                    ));
                }
                if sample["borders"]
                    .as_array()
                    .is_none_or(|colors| colors.iter().any(|color| color != "rgba(0, 0, 0, 0)"))
                {
                    return Err(format!(
                        "{mode}: pinned row still has a visible border: {sample}"
                    ));
                }
                if sample["line"]["height"] != "1px"
                    || sample["line"]["bottom"] != "0px"
                    || !sample["line"]["gradient"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("linear-gradient(to right,")
                    || !sample["line"]["gradient"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("0.28) 25%")
                    || !sample["line"]["gradient"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("0.28) 75%")
                {
                    return Err(format!(
                        "{mode}: pinned divider is missing or misplaced: {sample}"
                    ));
                }
            }
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),list=p.querySelector('.history-list');
list.scrollTop=80;requestAnimationFrame(()=>requestAnimationFrame(()=>p.querySelector('.history-pinned').style.height=`${p.querySelector('.history-viewport').clientHeight+100}px`));return true;
"#,
            )?;
            let overflow = wait_records(
                app,
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),list=p.querySelector('.history-list'),pinned=p.querySelector('.history-pinned');
return {ready:pinned.dataset.overflow==='true',scroll:list.scrollTop,position:getComputedStyle(pinned).position,singleOwner:list.contains(pinned)&&p.querySelectorAll('.history-list').length===1};
"#,
            )?;
            if overflow["position"] != "relative"
                || overflow["singleOwner"] != true
                || overflow["scroll"] != 80
            {
                return Err(format!("oversized pins became inaccessible: {overflow}"));
            }
            samples.push(overflow);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel');p.querySelector('.history-pinned').style.height=`${p.querySelector('.history-viewport').clientHeight-1}px`;return true;
"#,
            )?;
            let narrow = wait_records(
                app,
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),list=p.querySelector('.history-list');
return {ready:p.querySelector('.history-pinned').dataset.overflow==='true',singleOwner:list.contains(p.querySelector('.history-pinned'))};
"#,
            )?;
            if narrow["singleOwner"] != true {
                return Err(format!(
                    "near-full pins clipped the ordinary viewport: {narrow}"
                ));
            }
            samples.push(narrow);
            evaluate_view_dom(app, "clipboard", "document.querySelector('.record-view:not([hidden]) .history-pinned').style.height='';return true;")?;
            let restored = wait_records(
                app,
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),list=p.querySelector('.history-list');
return {ready:p.querySelector('.history-pinned').dataset.overflow==='false',scroll:list.scrollTop};
"#,
            )?;
            if restored["scroll"] != 80 {
                return Err(format!("scroll owner change lost position: {restored}"));
            }
            samples.push(restored);

            evaluate_view_dom(
                app,
                "clipboard",
                r#"
window.__unpinnedAll=false;(async()=>{
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),translation=p.id==='translation-history';
p.querySelector('.history-list').scrollTop=0;await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
const ids=[...p.querySelectorAll('.history-pinned .history-row:not([hidden])')].map(row=>row.dataset.recordId);
for(const recordId of ids)await window.__TAURI_INTERNALS__.invoke(translation?'history_record_update':'clipboard_record_update',{recordId,action:'pin'});
window.__unpinnedAll=true;})();return true;
"#,
            )?;
            let empty = wait_records(
                app,
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),pinned=p.querySelector('.history-pinned');
return {ready:window.__unpinnedAll&&pinned.classList.contains('empty'),divider:getComputedStyle(pinned,'::after').content,height:pinned.offsetHeight};
"#,
            )?;
            if empty["divider"] != "none" || empty["height"] != 0 {
                return Err(format!(
                    "{mode}: empty pinned section left a divider or gap: {empty}"
                ));
            }
            samples.push(empty);
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(root);
    DomCase {
        name: "shared pinned boundary coverage",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_unified_records(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        let shortcut_columns = |selector: &str| {
            wait_records(
                app,
                &format!(
                    r#"
const groups=[...document.querySelectorAll({selector:?})];
const rights=groups.map(group=>group.getBoundingClientRect().right);
const chords=groups.flatMap(group=>{{
  if(group.querySelector('.history-shortcut-sep'))return [];
  const caps=[...group.querySelectorAll('.history-shortcut-keycap')];
  if(caps.length<2)return [];
  const prev=caps[caps.length-2], last=caps[caps.length-1];
  if(prev.dataset.single!=='true'||last.dataset.single!=='true')return [];
  const a=prev.getBoundingClientRect(), b=last.getBoundingClientRect();
  return [{{command:a.left,key:b.left,gap:b.left-a.right}}];
}});
return {{ready:chords.length>=3&&rights.every(Number.isFinite),chords,rights}};
"#
                ),
            )
        };
        let record = nami::clipboard::ClipboardRecord {
            id: "unified-clipboard-one".into(),
            kind: "text".into(),
            text: "Synthetic shared record input".into(),
            date: "2099-01-01T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: nami::clipboard::fingerprint("text", b"Synthetic shared record input"),
        };
        app.state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("isolated database")?
            .clipboard_insert(&record)?;
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        let clipboard = wait_records(app, RECORDS_SNAPSHOT)?;
        if clipboard["error"].is_string() {
            return Err(format!("clipboard IPC failed: {clipboard}"));
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__recordsPermission={done:false};(async()=>{try{await window.__TAURI_INTERNALS__.invoke('locale_set',{locale:'zh-CN'});window.__recordsPermission={done:true,denied:false};}catch(error){window.__recordsPermission={done:true,denied:true};}})();return true;"#,
        )?;
        let permission = wait_records(
            app,
            "return {ready:window.__recordsPermission?.done,...window.__recordsPermission};",
        )?;
        if permission["denied"] != true {
            return Err("record child gained settings command permission".into());
        }
        samples.push(permission);
        if clipboard["targetBackground"] == clipboard["ordinaryBackground"]
            || clipboard["detailBackground"] != clipboard["ordinaryBackground"]
        {
            return Err("only the interaction target should have a row background".into());
        }
        samples.push(clipboard);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const p=[...document.querySelectorAll('.history-panel')].find(p=>p.getClientRects().length&&!p.closest('[hidden]'));const row=p.querySelector('.history-items .history-row:not([hidden])');row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:100,clientY:120}));return true;"#,
        )?;
        let menu = wait_records(
            app,
            r#"const menu=document.querySelector('.record-context-menu');if(!menu)return {ready:false};
const style=getComputedStyle(menu),label=b=>b.querySelector('.record-menu-label').textContent;
const nodes=[...menu.querySelectorAll('[role=menuitem],[role=separator]')],separator=menu.querySelector('[role=separator]');
return {ready:true,contextTarget:!!document.querySelector('.record-view:not([hidden]) .history-row.context-target'),labels:nodes.map(b=>b.getAttribute('role')==='separator'?'/':label(b)),keys:nodes.filter(b=>b.getAttribute('role')==='menuitem').map(b=>b.querySelector('kbd')?.textContent),width:menu.getBoundingClientRect().width,divider:separator&&[getComputedStyle(separator).height,getComputedStyle(separator).backgroundImage],background:style.backgroundColor,blur:style.webkitBackdropFilter,radius:style.borderRadius,shadow:style.boxShadow,items:[...menu.querySelectorAll('button')].filter(b=>['Tag','Pin','Delete'].includes(label(b))).map(b=>{const s=getComputedStyle(b),i=b.querySelector('.history-symbol');return {label:label(b),color:s.color,height:s.height,opacity:s.opacity,symbol:i.dataset.symbol,mask:getComputedStyle(i).webkitMaskImage,width:getComputedStyle(i).width};})};"#,
        )?;
        if menu["contextTarget"] != true {
            return Err(format!(
                "clipboard: right-click target is not highlighted: {menu}"
            ));
        }
        if menu["labels"]
            != serde_json::json!([
                "Paste",
                "Paste as Plain Text",
                "/",
                "Translate",
                "/",
                "Tag",
                "Pin",
                "Note",
                "/",
                "Delete"
            ])
        {
            return Err(format!("clipboard text menu order: {menu}"));
        }
        if menu["keys"][0] != "↵" {
            return Err(format!(
                "clipboard: Paste is missing the Return key hint: {menu}"
            ));
        }
        samples.push(serde_json::json!({"mode":"clipboard","menuLabels":menu["labels"],"pasteKey":menu["keys"][0],"contextTarget":true}));
        let menu_columns = shortcut_columns(".record-context-menu kbd")?;
        evaluate_view_dom(app,"clipboard","document.querySelector('.record-context-menu').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));return true;")?;
        wait_records(
            app,
            r#"
const panel=document.querySelector('.clipboard-panel');
if(document.querySelector('.record-context-menu, .record-view:not([hidden]) .history-row.context-target'))return {ready:false};
if(panel.querySelector('[data-action=copy], button[aria-label^="Copy"]'))throw Error('clipboard list contains a Copy button');
return {ready:true};
"#,
        )?;
        let toggle_help = || {
            evaluate_view_dom(app, "clipboard", "document.querySelector('.clipboard-panel .history-shortcuts').click();return true;")
        };
        toggle_help()?;
        let help_columns = shortcut_columns(".history-shortcuts-panel .history-shortcut-keys")?;
        wait_records(
            app,
            r#"
const panel=document.querySelector('.history-shortcuts-panel');
const rows=[...panel?.querySelectorAll('.history-shortcuts-row')??[]];
const headerCaps=[...panel?.querySelectorAll('.history-shortcuts-header .history-shortcut-keycap')??[]].map(el=>el.textContent);
const hide=rows.find(row=>row.firstElementChild?.textContent==='Hide Window');
const dupShow=rows.some(row=>row.firstElementChild?.textContent==='Show Shortcuts');
return {ready:headerCaps.join(' ')==='⌘ K'&&hide?.lastElementChild?.textContent==='Esc'&&!dupShow&&!panel?.querySelector('.history-shortcuts-group-title')};
"#,
        )?;
        toggle_help()?;
        for (surface, layout) in [("menu", menu_columns), ("help", help_columns)] {
            let rights = layout["rights"].as_array().unwrap();
            let right_anchor = rights[0].as_f64().unwrap();
            if rights
                .iter()
                .any(|right| (right.as_f64().unwrap() - right_anchor).abs() > 0.5)
            {
                return Err(format!("{surface}: misaligned right edge: {layout}"));
            }
            let chords = layout["chords"].as_array().unwrap();
            for column in ["command", "key"] {
                let anchor = chords[0][column].as_f64().unwrap();
                if chords
                    .iter()
                    .any(|chord| (chord[column].as_f64().unwrap() - anchor).abs() > 0.5)
                {
                    return Err(format!("{surface}: misaligned {column} column: {layout}"));
                }
            }
            if chords
                .iter()
                .any(|chord| (chord["gap"].as_f64().unwrap() - 3.0).abs() > 0.5)
            {
                return Err(format!(
                    "{surface}: inconsistent shortcut spacing: {layout}"
                ));
            }
            samples.push(serde_json::json!({"shortcutSurface": surface, "layout": layout}));
        }
        evaluate_view_dom(
            app,
            "clipboard",
            "void window.__TAURI_INTERNALS__.invoke('records_details_toggle',{recordId:'unified-clipboard-one'});return true;",
        )?;
        samples.push(wait_dom(app, r#"
const detail=document.querySelector('.clipboard-detail');
if(!detail?.getClientRects().length||detail.closest('[hidden]')||detail.querySelector('.clipboard-detail-text')?.textContent!=='Synthetic shared record input')return {ready:false};
if(detail.querySelector('[data-action=copy], button[aria-label^="Copy"]'))throw Error('clipboard detail contains a Copy button');
return {ready:true,noCopyButtonsInListAndDetail:true};
"#)?);
        evaluate_view_dom(
            app,
            "clipboard",
            "document.querySelector('.clipboard-panel .records-details').click();return true;",
        )?;
        wait_records(app, "return {ready:document.querySelector('.clipboard-panel .records-details')?.getAttribute('aria-expanded')==='false'};")?;
        wait_motion(app)?;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__retiredRecordUse=null;
const invoke=window.__TAURI_INTERNALS__.invoke;
const retired=['copy','copyPlain','activateAlternate'].map(action=>invoke('clipboard_record_use',{recordId:'unified-clipboard-one',action}).then(()=>null,error=>String(error)));
retired.push(invoke('clipboard_image_save',{recordId:'unified-clipboard-one'}).then(()=>false,error=>/not found|not allowed/i.test(String(error))));
Promise.all(retired).then(errors=>window.__retiredRecordUse=errors);
return true;
"#,
        )?;
        let retired = wait_records(
            app,
            "return {ready:!!window.__retiredRecordUse,errors:window.__retiredRecordUse};",
        )?;
        if retired["errors"]
            != serde_json::json!([
                "invalid_argument",
                "invalid_argument",
                "invalid_argument",
                true
            ])
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
        {
            return Err(format!(
                "retired record actions must reject without writing: {retired}"
            ));
        }
        samples.push(retired);
        for width in [280.0, 320.0, 454.0, 380.0] {
            on_main(app, move |app| {
                let app_state = app.state::<AppState>();
                let mut state = app_state.windows.lock().unwrap();
                state.clipboard_width = width;
                state.clipboard_extent = width;
                drop(state);
                layout_clipboard(app, false)?;
                let child = view_frame(app, "history")?;
                equal(child.size.width, width, "native record child width")?;
                Ok(())
            })?;
            let state = wait_records(app, &format!("const p=document.querySelector('.clipboard-panel');return {{ready:Math.abs(p.getBoundingClientRect().width-{width})<.1,width:p.getBoundingClientRect().width}};"))?;
            samples.push(state);
            let footer = wait_records(
                app,
                r#"
const p=document.querySelector('.record-view:not([hidden]) .history-panel'),bounds=p.getBoundingClientRect(),toolbar=p.querySelector('.history-toolbar'),footer=p.querySelector('.history-footer');
const search=toolbar.querySelector('.history-search').getBoundingClientRect(),filterBtn=toolbar.querySelector('.history-filter-trigger').getBoundingClientRect(),pinBtn=toolbar.querySelector('.history-pin').getBoundingClientRect(),detailsBtn=toolbar.querySelector('.records-details').getBoundingClientRect();
const count=footer.querySelector('.history-record-count').getBoundingClientRect(),keyboard=footer.querySelector('.history-shortcuts').getBoundingClientRect();
const controls=[...footer.querySelectorAll('button')].map(button=>({label:button.getAttribute('aria-label'),rect:button.getBoundingClientRect()}));
const overlap=(a,b)=>Math.min(a.right,b.right)-Math.max(a.left,b.left)>.5&&Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top)>.5;
return {ready:true,width:bounds.width,footerHasFilters:!!footer.querySelector('.history-filters'),toolbarOrdered:search.right<=filterBtn.left+.5&&filterBtn.right<=pinBtn.left+.5&&pinBtn.right<=detailsBtn.left+.5&&detailsBtn.right<=bounds.right+.5,overlaps:controls.flatMap((a,i)=>controls.slice(i+1).filter(b=>overlap(a.rect,b.rect)).map(b=>[a.label,b.label])),countOverlap:controls.some(a=>overlap(a.rect,count)),within:controls.every(a=>a.rect.left>=bounds.left&&a.rect.right<=bounds.right),keyboardAtEdge:keyboard.right<=bounds.right};
"#,
            )?;
            if footer["footerHasFilters"] != false
                || footer["toolbarOrdered"] != true
                || footer["overlaps"]
                    .as_array()
                    .is_none_or(|values| !values.is_empty())
                || footer["countOverlap"] != false
                || footer["within"] != true
            {
                return Err(format!(
                    "clipboard: toolbar filter or footer layout overlaps at {width}px: {footer}"
                ));
            }
            samples.push(footer);
        }
        {
            let token_before = app.state::<AppState>().operation.load(Ordering::SeqCst);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"window.__explicitNavigation={done:false};window.__TAURI_INTERNALS__.invoke("window_hide",{"region":"clipboard"}).then(()=>window.__explicitNavigation={done:true},error=>window.__explicitNavigation={done:true,error:String(error)});return true;"#,
            )?;
            let navigation = wait_records(
                app,
                "return {ready:window.__explicitNavigation?.done,...window.__explicitNavigation};",
            )?;
            let token_after = app.state::<AppState>().operation.load(Ordering::SeqCst);
            if navigation["error"].is_string() || token_after <= token_before {
                return Err(format!("explicit window_hide retained stale paste token {token_before}->{token_after}: {navigation}"));
            }
            samples.push(serde_json::json!({"navigation":"window_hide","tokenBefore":token_before,"tokenAfter":token_after}));
        }
        records_mode(app, "clipboard")?;
        {
            let state = app.state::<AppState>();
            crate::clipboard_runtime::persist_capture(
                state
                    .database
                    .lock()
                    .unwrap()
                    .as_mut()
                    .ok_or("isolated database")?,
                &std::env::temp_dir(),
                crate::platform::ClipboardCapture {
                    version: 123,
                    payload: crate::platform::ClipboardPayload::Text(
                        "Synthetic newly captured shared clipboard record".into(),
                    ),
                    source_app: None,
                },
            )?;
        }
        crate::clipboard_runtime::changed(app)?;
        wait_records(app,"return {ready:[...document.querySelectorAll('.clipboard-panel .history-preview')].some(p=>p.textContent==='Synthetic newly captured shared clipboard record')};")?;
        let token = app.state::<AppState>().operation.load(Ordering::SeqCst);
        on_main(app, hide_after_clipboard_use)?;
        wait_motion(app)?;
        on_main(app, reveal_clipboard_failure)?;
        wait_motion(app)?;
        let recovery = on_main(app, move |app| {
            let state = app.state::<AppState>().windows.lock().unwrap().clone();
            if !state.clipboard_visible
                || state.standalone_translation_visible
                || app.state::<AppState>().operation.load(Ordering::SeqCst) != token
            {
                return Err(
                    "clipboard failure recovery changed paste token or failed to restore view"
                        .into(),
                );
            }
            let view = app.get_webview("clipboard").ok_or("clipboard view")?;
            let (send, receive) = mpsc::sync_channel(1);
            view.with_webview(move |view| unsafe {
                let hidden: bool = objc2::msg_send![view.inner().cast::<AnyObject>(), isHidden];
                let _ = send.send(hidden);
            })
            .map_err(|_| "clipboard hidden state")?;
            if receive
                .try_recv()
                .map_err(|_| "clipboard visibility deferred")?
            {
                return Err("clipboard failure recovery left the child hidden".into());
            }
            Ok(serde_json::json!({"failureRecovery":true,"pasteTokenPreserved":true}))
        })?;
        samples.push(recovery);
        on_main(app, |app| {
            app.get_webview("clipboard").ok_or("clipboard child")?.emit("clipboard_use_failed",serde_json::json!({"status":"failed","copyStatus":"not_written","code":"clipboard_file_missing"})).map_err(|_|"failure event".to_owned())
        })?;
        std::thread::sleep(Duration::from_millis(80));
        if evaluate_view_dom(
            app,
            "clipboard",
            "return !!document.querySelector('.record-feedback');",
        )? == serde_json::json!(true)
        {
            return Err("clipboard must not render floating record-feedback captions".into());
        }
        samples.push(serde_json::json!({"failureRemainsSilentAfterReset":true}));
        for _ in 0..100 {
            let editor = evaluate_view_dom(
                app,
                "clipboard",
                r#"
const row=document.querySelector('[data-record-id="unified-clipboard-one"]');
if(!row)return false;
const card=document.querySelector('.clipboard-editor');
if(card)return !card.querySelector('input').disabled;
const note=[...document.querySelectorAll('.clipboard-context-menu button')].find(button=>button.querySelector('.record-menu-label')?.textContent==='Note');
if(note)note.click();else row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:20,clientY:60}));
return false;
"#,
            )?;
            if editor == true {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const input=document.querySelector('.clipboard-editor input');if(!input||input.disabled)throw Error('note editor did not load');
Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'Unsaved synthetic note');
input.dispatchEvent(new Event('input',{bubbles:true}));return true;
"#,
        )?;
        let mut dirty = false;
        for _ in 0..100 {
            dirty = app.state::<AppState>().records_dirty.load(Ordering::SeqCst);
            if dirty {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !dirty {
            return Err("note editor did not protect unsaved changes".into());
        }
        for action in ["Cancel window", "Cancel", "Discard"] {
            let presentation = app
                .state::<AppState>()
                .selection_revision
                .fetch_add(1, Ordering::SeqCst)
                + 1;
            on_main(app, move |app| {
                *app.state::<AppState>().target.lock().unwrap() =
                    Some(crate::platform::Target::test_identity());
                if action == "Cancel window" {
                    crate::windows::show(app, "clipboard")
                } else {
                    crate::selection::queue_input(
                        app,
                        presentation,
                        None,
                        "Synthetic pending selected text".into(),
                        None,
                    )
                }
            })?;
            let mut confirmation = false;
            for _ in 0..100 {
                confirmation=evaluate_view_dom(app,"clipboard","return !!document.querySelector('[role=alertdialog][aria-label=\"Save changes?\"]');")?==true;
                if confirmation {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if !confirmation {
                return Err("global navigation bypassed note confirmation".into());
            }
            let guarded = on_main(app, |app| {
                Ok(app
                    .state::<AppState>()
                    .windows
                    .lock()
                    .unwrap()
                    .clipboard_visible)
            })?;
            if app.state::<AppState>().target.lock().unwrap().is_none() {
                return Err("pending navigation replaced the previous paste target".into());
            }
            if !guarded {
                return Err("navigation switched view before confirmation".into());
            }
            let decision = if action.starts_with("Cancel") {
                "Cancel"
            } else {
                action
            };
            evaluate_view_dom(app,"clipboard",&format!("const dialog=document.querySelector('[role=alertdialog]');const button=[...dialog.querySelectorAll('button')].find(b=>b.textContent==='{}');if(!button)throw Error('confirmation action missing');button.click();return true;",decision))?;
            if decision == "Cancel" {
                let mut retained = false;
                for _ in 0..100 {
                    retained=evaluate_view_dom(app,"clipboard","return !document.querySelector('[role=alertdialog]')&&document.querySelector('.clipboard-editor input')?.value==='Unsaved synthetic note';")?==true;
                    if retained {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                if app.state::<AppState>().target.lock().unwrap().is_none() {
                    return Err("Cancel changed the previous paste target".into());
                }
                if !retained {
                    return Err("Cancel did not preserve note draft".into());
                }
                if app.state::<AppState>().selection.lock().unwrap().is_some()
                    || app
                        .state::<AppState>()
                        .selection_presentation
                        .lock()
                        .unwrap()
                        .is_some()
                    || app
                        .state::<AppState>()
                        .records_navigation
                        .lock()
                        .unwrap()
                        .is_some()
                {
                    return Err("Cancel retained pending selection or navigation context".into());
                }
            } else {
                let mut navigated = false;
                for _ in 0..100 {
                    navigated = on_main(app, |app| {
                        let state = app.state::<AppState>().windows.lock().unwrap().clone();
                        Ok(state.standalone_translation_visible && !state.clipboard_visible)
                    })?;
                    if navigated {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                if !navigated {
                    return Err("Discard did not continue pending translation summon".into());
                }
                wait_dom(app, "return {ready:document.querySelector('.source-input')?.value==='Synthetic pending selected text'};")?;
                if app
                    .state::<AppState>()
                    .selection_presentation
                    .lock()
                    .unwrap()
                    .is_some()
                {
                    return Err(
                        "Discard did not complete the prepared selection presentation".into(),
                    );
                }
                if app.state::<AppState>().target.lock().unwrap().is_some() {
                    return Err("Discard did not commit the pending paste target".into());
                }
                let note = app
                    .state::<AppState>()
                    .database
                    .lock()
                    .unwrap()
                    .as_ref()
                    .ok_or("database")?
                    .clipboard_detail("unified-clipboard-one")?;
                if !note.title.is_empty() {
                    return Err("Discard unexpectedly persisted note title".into());
                }
            }
            samples.push(serde_json::json!({"noteNavigationAction":action,"guarded":true}));
        }
        records_mode(app, "clipboard")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const p=[...document.querySelectorAll('.history-panel')].find(p=>p.getClientRects().length&&!p.closest('[hidden]'));p.querySelector('.history-search input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',isComposing:true,bubbles:true}));return true;"#,
        )?;
        on_main(app, |app| {
            if !app
                .state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .clipboard_visible
            {
                return Err("composition Escape hid workspace".into());
            }
            Ok(())
        })?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const p=[...document.querySelectorAll('.history-panel')].find(p=>p.getClientRects().length&&!p.closest('[hidden]'));p.querySelector('.history-search input').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));return true;"#,
        )?;
        for _ in 0..100 {
            if on_main(app, |app| {
                let app_state = app.state::<AppState>();
                let s = app_state.windows.lock().unwrap();
                Ok(!s.clipboard_visible && !s.standalone_translation_visible)
            })? {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        on_main(app, |app| {
            let app_state = app.state::<AppState>();
            let s = app_state.windows.lock().unwrap();
            if s.clipboard_visible || s.standalone_translation_visible {
                return Err("Escape failed to hide fixed workspace".into());
            }
            Ok(())
        })?;
        samples.push(serde_json::json!({"sameRenderer":true,"menus":true,"nativeResizeChild":true,"escapePinnedAndComposition":true}));
        Ok(())
    })();
    DomCase {
        name: "unified records panel",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn records_open_runtime_state(app: &AppHandle) -> serde_json::Value {
    let state = app.state::<AppState>();
    let regions = state.windows.lock().unwrap();
    serde_json::json!({"clipboardVisible":regions.clipboard_visible,"standaloneTranslationVisible":regions.standalone_translation_visible,"clipboardDetailVisible":regions.clipboard_detail_visible,"clipboardDetailTranslate":regions.clipboard_detail_translate,"recordsSession":regions.records_session,
        "captureEnabled":state.clipboard_enabled.load(Ordering::SeqCst),"clipboardVersion":state.clipboard_version.load(Ordering::SeqCst),"operation":state.operation.load(Ordering::SeqCst),
        "hasTarget":state.target.lock().unwrap().is_some(),"hasSelection":state.selection.lock().unwrap().is_some(),"selectionBusy":state.selection_busy.load(Ordering::SeqCst),"hasSelectionOrigin":state.selection_origin.lock().unwrap().is_some()})
}

fn records_open_native_visibility(app: &AppHandle) -> Result<serde_json::Value, String> {
    on_main(app, |app| {
        let window = app
            .get_window("translation")
            .ok_or("records host missing")?;
        let host = window.ns_window().map_err(|_| "native records host")? as usize;
        let (send, receive) = mpsc::sync_channel(1);
        app.get_webview("clipboard").ok_or("records view missing")?.with_webview(move |view| unsafe {
            let mut pointer=view.inner().cast::<AnyObject>();
            let attached_window:*mut AnyObject=objc2::msg_send![pointer,window];
            let hidden_ancestor:bool=objc2::msg_send![pointer,isHiddenOrHasHiddenAncestor];
            let mut ancestors=Vec::new();
            while !pointer.is_null()&&ancestors.len()<12 {
                let hidden:bool=objc2::msg_send![pointer,isHidden];
                let alpha:f64=objc2::msg_send![pointer,alphaValue];
                let frame:objc2_foundation::NSRect=objc2::msg_send![pointer,frame];
                let bounds:objc2_foundation::NSRect=objc2::msg_send![pointer,bounds];
                let visible:objc2_foundation::NSRect=objc2::msg_send![pointer,visibleRect];
                ancestors.push(serde_json::json!({"class":(&*pointer).class().name().to_string_lossy(),"hidden":hidden,"alpha":alpha,"frame":LayerFrame::from(frame),"bounds":LayerFrame::from(bounds),"visibleRect":LayerFrame::from(visible)}));
                pointer=objc2::msg_send![pointer,superview];
            }
            let _=send.send(serde_json::json!({"webviewWindowMatchesHost":attached_window as usize==host,"hiddenAncestor":hidden_ancestor,"ancestors":ancestors}));
        }).map_err(|_|"records visibility read")?;
        let view = receive
            .try_recv()
            .map_err(|_| "records visibility read deferred")?;
        let native = host as *mut AnyObject;
        let (occlusion, key, frame) = unsafe {
            let occlusion: usize = objc2::msg_send![native, occlusionState];
            let key: bool = objc2::msg_send![native, isKeyWindow];
            let frame: objc2_foundation::NSRect = objc2::msg_send![native, frame];
            (occlusion, key, frame)
        };
        Ok(
            serde_json::json!({"visible":window.is_visible().map_err(|_|"window visibility")?,"focused":window.is_focused().map_err(|_|"window focus")?,"keyWindow":key,"occlusionState":occlusion,"occlusionVisible":occlusion&(1<<13)!=0,"windowFrame":LayerFrame::from(frame),"webview":view,"state":records_open_runtime_state(app)}),
        )
    })
}

fn records_hide_handoff(app: &AppHandle) -> Result<serde_json::Value, String> {
    let (send, receive) = mpsc::sync_channel(1);
    let was_focused = on_main(app, move |app| {
        let window = app
            .get_window("translation")
            .ok_or("records host missing")?;
        let focused = window.is_focused().map_err(|_| "window focus")?;
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Focused(false)) {
                let _ = send.try_send(());
            }
        });
        hide(app, "clipboard")?;
        Ok(focused)
    })?;
    if was_focused {
        receive
            .recv_timeout(Duration::from_secs(2))
            .map_err(|error| {
                format!(
                    "records hide did not deliver blur: {error}; state={}",
                    records_open_runtime_state(app)
                )
            })?;
    }
    let handoff = on_main(app, |app| {
        let window = app
            .get_window("translation")
            .ok_or("records host missing")?;
        let visible = window.is_visible().map_err(|_| "window visibility")?;
        let focused = window.is_focused().map_err(|_| "window focus")?;
        let state = records_open_runtime_state(app);
        if visible
            || focused
            || state["clipboardVisible"] != false
            || state["standaloneTranslationVisible"] != false
        {
            return Err(format!("records hide did not settle before next summon: visible={visible},focused={focused},state={state}"));
        }
        Ok(serde_json::json!({"nativeVisible":visible,"nativeFocused":focused,"state":state}))
    })?;
    Ok(handoff)
}

fn records_open_measurement(
    app: &AppHandle,
    label: &'static str,
    reopen: bool,
    focus: OpeningFocus,
) -> Result<serde_json::Value, String> {
    let hide_handoff = if reopen {
        Some(records_hide_handoff(app)?)
    } else {
        None
    };
    let target = match focus {
        OpeningFocus::Search => {
            set_opening_focus(app, RecordsOpenFocus::Search)?;
            "document.activeElement===input"
        }
        OpeningFocus::FirstRecord => {
            set_opening_focus(app, RecordsOpenFocus::List)?;
            "document.activeElement===(rows.find(row=>!row.classList.contains('pinned'))??rows[0])?.querySelector('.history-row-select')"
        }
    };
    let started = std::time::Instant::now();
    on_main(app, |app| resume_navigation(app, "clipboard"))?;
    let script = format!(
        r#"
const token={};
const pageReady=(p,rows)=>p?.querySelector('.history-items[data-virtualized=true]')?.dataset.loadedCount==='100'&&rows.length>0&&rows.length<100;
window.__recordsOpenVisibilityLog??=[];
if(!window.__recordsOpenVisibilityBound){{
  window.__recordsOpenVisibilityBound=true;
  const record=event=>{{const log=window.__recordsOpenVisibilityLog;log.push({{event,at:performance.now(),visibility:document.visibilityState,focused:document.hasFocus()}});if(log.length>24)log.shift();}};
  document.addEventListener('visibilitychange',()=>record('visibilitychange'));
  window.addEventListener('focus',()=>record('focus'));
  window.addEventListener('blur',()=>record('blur'));
}}
if(window.__recordsOpenProbe?.token!==token){{
  const probe=window.__recordsOpenProbe={{token,frames:0,staleFilteredFrames:0,loadingFrames:0,firstObserved:null,presented:false}};
  const sample=()=>{{
    if(window.__recordsOpenProbe!==probe||probe.presented)return;
    const p=document.querySelector('.clipboard-panel'),input=p?.querySelector('.history-search input'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]],count=p?.querySelector('.history-record-count')?.textContent;
    const visible=!!p?.getClientRects().length&&!p.closest('[hidden]'),query=input?.value,filter=p?.querySelector('.history-filter-trigger')?.dataset.filter??null,loading=!!p?.querySelector('[role=progressbar]');
    if(visible){{
      probe.frames++;probe.staleFilteredFrames+=Number(!!query||filter!=='all');probe.loadingFrames+=Number(loading);
      probe.firstObserved??={{rows:rows.length,count,query,filter,loading}};
    }}
    if(visible&&pageReady(p,rows)&&count==='100 records'&&query===''&&filter==='all'&&input&&!input.disabled&&!input.readOnly&&{target}&&document.hasFocus()&&document.fonts.status==='loaded'){{
      requestAnimationFrame(()=>{{probe.presented=true;}});
    }}else requestAnimationFrame(sample);
  }};
  requestAnimationFrame(sample);
}}
const p=document.querySelector('.clipboard-panel'),input=p?.querySelector('.history-search input'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]],probe=window.__recordsOpenProbe;
if(p&&!window.__recordsOpenPanel)window.__recordsOpenPanel=p;
return {{ready:probe.presented&&pageReady(p,rows)&&p?.querySelector('.history-record-count')?.textContent==='100 records'&&input?.value===''&&p?.querySelector('.history-filter-trigger')?.dataset.filter==='all',rows:rows.length,total:p?.querySelector('.history-record-count')?.textContent,query:input?.value,filter:p?.querySelector('.history-filter-trigger')?.dataset.filter??null,samePanel:!!p&&window.__recordsOpenPanel===p,openingTargetFocused:!!input&&!input.disabled&&!input.readOnly&&{target},activeRecord:document.activeElement?.closest('[data-record-id]')?.dataset.recordId??null,openingRecord:(rows.find(row=>!row.classList.contains('pinned'))??rows[0])?.dataset.recordId??null,hoveredRows:p?.querySelectorAll('.history-row:hover').length??0,syntheticOnly:rows.every(row=>row.dataset.recordId.startsWith('open-record-')),visible:!!p?.getClientRects().length&&!p.closest('[hidden]'),documentFocused:document.hasFocus(),activeElement:document.activeElement?.className,documentVisibility:document.visibilityState,visibilityEvents:window.__recordsOpenVisibilityLog,fonts:document.fonts.status,error:p?.querySelector('[role=alert]')?.textContent,...probe}};
"#,
        serde_json::to_string(label).unwrap()
    );
    let mut sample = wait_records(app, &script).map_err(|error| {
        let native = records_open_native_visibility(app);
        format!("{error}; native={native:?}")
    })?;
    let native_visible = on_main(app, |app| {
        app.get_window("translation")
            .ok_or_else(|| "records host missing".to_owned())?
            .is_visible()
            .map_err(|_| "window visibility".to_owned())
    })?;
    if sample["samePanel"] != true
        || sample["syntheticOnly"] != true
        || sample["openingTargetFocused"] != true
        || !native_visible
    {
        return Err(format!(
            "records open functional state: {sample}; nativeVisible={native_visible}"
        ));
    }
    sample["elapsedMs"] = serde_json::json!(started.elapsed().as_secs_f64() * 1000.0);
    sample["phase"] = label.into();
    sample["functionalChecksOnly"] = true.into();
    sample["performanceGateApplied"] = false.into();
    sample["nativeVisible"] = native_visible.into();
    if let Some(handoff) = hide_handoff {
        sample["hideHandoff"] = handoff;
    }
    Ok(sample)
}

fn post_records_key(
    app: &AppHandle,
    code: u16,
    flags: usize,
    characters: &'static str,
    unmodified: &'static str,
    repeat: bool,
) -> Result<(), String> {
    post_window_key(
        app,
        "translation",
        code,
        flags,
        characters,
        unmodified,
        repeat,
    )
}

fn post_window_key(
    app: &AppHandle,
    label: &'static str,
    code: u16,
    flags: usize,
    characters: &'static str,
    unmodified: &'static str,
    repeat: bool,
) -> Result<(), String> {
    on_main(app, move |app| {
        let window = app.get_window(label).ok_or("records host missing")?;
        let native = window
            .ns_window()
            .map_err(|_| "records native host")?
            .cast::<AnyObject>();
        unsafe {
            let application: *mut AnyObject =
                objc2::msg_send![objc2::class!(NSApplication), sharedApplication];
            let number: isize = objc2::msg_send![native, windowNumber];
            let is_key: bool = objc2::msg_send![native, isKeyWindow];
            if !is_key {
                return Err("records window is not key".into());
            }
            let character = objc2_foundation::NSString::from_str(characters);
            let unmodified = objc2_foundation::NSString::from_str(unmodified);
            for kind in [10usize, 11] {
                let event: *mut AnyObject = objc2::msg_send![objc2::class!(NSEvent), keyEventWithType: kind, location: objc2_foundation::NSPoint::new(0.0, 0.0), modifierFlags: flags, timestamp: 0.0f64, windowNumber: number, context: std::ptr::null::<AnyObject>(), characters: &*character, charactersIgnoringModifiers: &*unmodified, isARepeat: repeat && kind == 10, keyCode: code];
                if event.is_null() {
                    return Err("cannot create native key event".into());
                }
                let _: () = objc2::msg_send![application, postEvent: event, atStart: false];
            }
        }
        Ok(())
    })
}

#[repr(C)]
struct TestHotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: TestHotKeyId,
        target: *mut std::ffi::c_void,
        options: u32,
        reference: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn UnregisterEventHotKey(reference: *mut std::ffi::c_void) -> i32;
    fn GetApplicationEventTarget() -> *mut std::ffi::c_void;
    fn CreateEvent(
        allocator: *const std::ffi::c_void,
        class: u32,
        kind: u32,
        time: f64,
        attributes: u32,
        event: *mut *mut std::ffi::c_void,
    ) -> i32;
    fn SetEventParameter(
        event: *mut std::ffi::c_void,
        name: u32,
        kind: u32,
        size: u32,
        data: *const std::ffi::c_void,
    ) -> i32;
    fn SendEventToEventTarget(event: *mut std::ffi::c_void, target: *mut std::ffi::c_void) -> i32;
    fn ReleaseEvent(event: *mut std::ffi::c_void);
}

fn summon_with_clipboard_hotkey(app: &AppHandle) -> Result<(), String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    on_main(app, |app| {
        let shortcut = crate::binding_shortcut(&nami::shortcuts::clipboard_binding())?;
        app.global_shortcut()
            .register(shortcut)
            .map_err(|error| error.to_string())?;
        send_registered_hotkey(app, nami::shortcuts::clipboard_binding(), 5)?;
        *app.state::<AppState>().target.lock().unwrap() = None;
        Ok(())
    })
}

fn send_registered_hotkey(
    app: &AppHandle,
    binding: crate::shortcuts::KeyBinding,
    kind: u32,
) -> Result<(), String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let shortcut = crate::binding_shortcut(&binding)?;
    if !app.global_shortcut().is_registered(shortcut) {
        return Err("global hotkey not registered".into());
    }
    // Deliver at the registered Carbon handler without posting to the global input stream.
    let hotkey = [u32::from_be_bytes(*b"htrs"), shortcut.id()];
    let mut event = std::ptr::null_mut();
    unsafe {
        let created = CreateEvent(
            std::ptr::null(),
            u32::from_be_bytes(*b"keyb"),
            kind,
            0.0,
            0,
            &mut event,
        );
        if created != 0 || event.is_null() {
            return Err(format!("create clipboard global hotkey event: {created}"));
        }
        let param = SetEventParameter(
            event,
            u32::from_be_bytes(*b"----"),
            u32::from_be_bytes(*b"hkid"),
            8,
            hotkey.as_ptr().cast(),
        );
        let result = if param == 0 {
            SendEventToEventTarget(event, GetApplicationEventTarget())
        } else {
            param
        };
        ReleaseEvent(event);
        if result != 0 {
            return Err(format!("dispatch global hotkey event: {result}"));
        }
    }
    Ok(())
}

fn set_test_paste_format(app: &AppHandle, plain: bool) -> Result<(), String> {
    on_main(app, |app| {
        create(app, "settings")?;
        Ok(())
    })?;
    wait_view_dom(
        app,
        "settings",
        "return {ready:!!window.__TAURI_INTERNALS__};",
    )?;
    evaluate_view_dom(
        app,
        "settings",
        &format!(
            r#"
window.__pasteFormat=null;
const invoke=window.__TAURI_INTERNALS__.invoke;
invoke('clipboard_behavior_set',{{pasteAsPlainText:{plain}}}).then(async()=>{{
  const options=await invoke('clipboard_options_get');
  return options.pasteAsPlainText;
}}).then(value=>window.__pasteFormat={{value}},error=>window.__pasteFormat={{error:String(error)}});
return true;
"#
        ),
    )?;
    let result = wait_view_dom(
        app,
        "settings",
        "return {ready:!!window.__pasteFormat,...window.__pasteFormat};",
    )?;
    if result["value"] != plain {
        return Err(format!("could not save paste format: {result}"));
    }
    let state = app.state::<AppState>();
    let database = state.database.lock().unwrap();
    if crate::clipboard_preferences::ClipboardOptions::load(
        database.as_ref().ok_or("missing_test_database")?,
    )?
    .paste_as_plain_text
        != plain
    {
        return Err("paste format was not restored from the database".into());
    }
    Ok(())
}

fn run_clipboard_quick_paste(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| -> Result<(), String> {
        let state = app.state::<AppState>();
        *state.target.lock().unwrap() = None;
        let now = chrono::Utc::now().to_rfc3339();
        let formatting = nami::clipboard::ClipboardTextFormatting {
            html: Some(b"<b>Synthetic p1-favorite</b>".to_vec()),
            rtf: Some(br"{\rtf1\b Synthetic p1-favorite}".to_vec()),
        };
        let plain = "Synthetic p1-favorite";
        let path = std::env::temp_dir()
            .canonicalize()
            .map_err(|error| error.to_string())?
            .to_string_lossy()
            .into_owned();
        let p1_bookmark_groups = {
            let mut database = state.database.lock().unwrap();
            let db = database.as_mut().ok_or("isolated test database")?;
            let group = db.bookmark_group_create("Tag 1", "amber")?;
            for (id, pinned, favorite, bundle) in [
                ("p1-favorite", false, true, "test.browser"),
                ("p1-pinned", true, true, "test.browser"),
                ("p1-other", false, false, "test.other"),
            ] {
                db.clipboard_insert_capture(
                    &nami::clipboard::ClipboardRecord {
                        id: id.into(),
                        kind: if id == "p1-other" { "files" } else { "text" }.into(),
                        text: if id == "p1-other" {
                            serde_json::json!([path]).to_string()
                        } else {
                            format!("Synthetic {id}")
                        },
                        date: now.clone(),
                        is_favorite: favorite,
                        is_pinned: pinned,
                        image_path: None,
                        fingerprint: id.into(),
                        source_app: Some(serde_json::json!({"bundleId": bundle, "name": bundle})),
                    },
                    None,
                    (id == "p1-favorite").then_some(&formatting),
                )?;
                if favorite {
                    db.clipboard_set_bookmark(id, Some(&group.id))?;
                }
            }
            db.bookmark_groups()?
        };
        let p1_bookmark_filter = format!("bookmark:{}", p1_bookmark_groups[0].id);
        crate::clipboard_runtime::sync_bookmark_groups(app, p1_bookmark_groups)?;
        records_mode(app, "clipboard")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('.clipboard-panel .history-filter-trigger').click();return true;"#,
        )?;
        wait_records(
            app,
            &format!(
                r#"return {{ready:!!document.querySelector('.history-filter-popover [data-filter-option="{p1_bookmark_filter}"]')}};"#
            ),
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            &format!(
                r#"
const panel=document.querySelector('.clipboard-panel');
document.querySelector('.history-filter-popover [data-filter-option="{p1_bookmark_filter}"]').click();
panel.querySelector('input[type=search]').focus();
return true;
"#
            ),
        )?;
        samples.push(wait_records(app, r#"
const panel=document.querySelector('.clipboard-panel'), rows=[...panel.querySelectorAll('.history-row:not([hidden])')];
return {ready:rows.length===2&&rows.some(row=>row.dataset.recordId==='p1-pinned'&&row.querySelector('[aria-keyshortcuts="Meta+B"]'))&&rows.some(row=>row.dataset.recordId==='p1-favorite'&&row.querySelector('[aria-keyshortcuts="Meta+1"]')), action:'Favorites group real IPC', rows:rows.map(row=>row.dataset.recordId)};
"#)?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const favRow=document.querySelector('[data-record-id="p1-favorite"]');
if(favRow.querySelector('.history-row-heading')||favRow.querySelector('.history-row-actions'))throw Error('row must omit header and actions');
window.__quickPasteRowHeight=favRow.getBoundingClientRect().height;
document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'Meta',code:'MetaLeft',metaKey:true,bubbles:true}));
return true;
"#,
        )?;
        samples.push(wait_records(app, r#"
const hints=[...document.querySelectorAll('.clipboard-quick-paste-hint')];
const pinnedHint=hints.find(node=>node.closest('[data-record-id]')?.dataset.recordId==='p1-pinned');
const favHint=hints.find(node=>node.closest('[data-record-id]')?.dataset.recordId==='p1-favorite');
const favRow=document.querySelector('[data-record-id="p1-favorite"]');
const favIcon=favRow?.querySelector('.clipboard-row-icon');
const rowBox=favRow.getBoundingClientRect();
const iconBox=favIcon?.getBoundingClientRect();
const hintBox=favHint?.getBoundingClientRect();
const sized=hintBox&&Math.abs(hintBox.width-18)<=0.5&&Math.abs(hintBox.height-18)<=0.5;
const iconAligned=hintBox&&iconBox&&Math.abs((hintBox.left+hintBox.width/2)-(iconBox.left+iconBox.width/2))<=1&&Math.abs((hintBox.top+hintBox.height/2)-(iconBox.top+iconBox.height/2))<=1;
const iconHidden=favIcon&&getComputedStyle(favIcon).opacity==='0';
const flatBadge=favHint&&getComputedStyle(favHint).boxShadow==='none';
return {ready:hints.length===2&&pinnedHint?.textContent==='B'&&favHint?.textContent==='1'&&favRow.dataset.quickHint==='replace'&&sized&&iconAligned&&iconHidden&&flatBadge&&Math.abs(rowBox.height-window.__quickPasteRowHeight)<=0.5, action:'Command badges replace row icons without shifting row height'};
"#)?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
document.activeElement.dispatchEvent(new KeyboardEvent('keyup',{key:'Meta',code:'MetaLeft',bubbles:true}));return true;
"#,
        )?;
        samples.push(wait_records(app, r#"const favIcon=document.querySelector('[data-record-id="p1-favorite"] .clipboard-row-icon');return {ready:!document.querySelector('.clipboard-quick-paste-hint')&&favIcon&&getComputedStyle(favIcon).opacity==='1',action:'Command release clears quick-paste badges and restores row icon'};"#)?);
        for plain_mode in [false, true] {
            if plain_mode {
                set_test_paste_format(app, true)?;
            }
            let expected = if plain_mode {
                crate::platform::ClipboardPayload::Text(plain.into())
            } else {
                crate::platform::ClipboardPayload::RichText {
                    text: plain.into(),
                    formatting: formatting.clone(),
                }
            };
            let prepared = tauri::async_runtime::block_on(async {
                let state = app.state::<AppState>();
                let _write = state.clipboard_writes.lock().await;
                crate::clipboard_runtime::payload(
                    app,
                    "p1-favorite".into(),
                    crate::clipboard_runtime::PayloadMode::Restore {
                        plain_text: plain_mode,
                    },
                )
                .await
            })?;
            if prepared != expected {
                return Err(format!(
                    "resolved payload did not match expected format (plain={plain_mode}): {prepared:?}"
                ));
            }
            for entry in ["number", "menu", "click"] {
                let (send, receive) = mpsc::sync_channel(1);
                let view = app.get_webview("clipboard").ok_or("clipboard view")?;
                let listener = view.listen("clipboard_use_failed", move |event| {
                    let _ = send.try_send(event.payload().to_owned());
                });
                let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
                match entry {
                    "number" => {
                        evaluate_view_dom(app, "clipboard", "document.querySelector('.clipboard-panel input[type=search]').focus();return true;")?;
                        post_records_key(app, 18, 1 << 20, "1", "1", false)?;
                    }
                    "menu" => {
                        evaluate_view_dom(
                            app,
                            "clipboard",
                            r#"document.querySelector('[data-record-id="p1-favorite"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));return true;"#,
                        )?;
                        wait_records(
                            app,
                            r#"
const items=[...document.querySelectorAll('[role=menuitem]')];
const label=item=>item.querySelector('.record-menu-label')?.textContent??item.textContent;
const paste=items.find(item=>label(item)==='Paste');
if(!paste)return {ready:false};
paste.click();return {ready:true};
"#,
                        )?;
                    }
                    _ => {
                        evaluate_view_dom(
                            app,
                            "clipboard",
                            r#"document.querySelector('[data-record-id="p1-favorite"] .history-row-select').click();return true;"#,
                        )?;
                    }
                }
                let failure = receive.recv_timeout(Duration::from_secs(2));
                view.unlisten(listener);
                let failure: serde_json::Value = serde_json::from_str(&failure.map_err(|_| {
                    format!(
                        "{entry} did not reach the no-target safety boundary (plain={plain_mode})"
                    )
                })?)
                .map_err(|error| error.to_string())?;
                if failure["code"] != "target_unavailable"
                    || failure["copyStatus"] != "not_written"
                    || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
                {
                    return Err(format!(
                        "{entry} violated silent no-target protection (plain={plain_mode}): {failure}"
                    ));
                }
                samples.push(wait_records(app, &format!(r#"return {{ready:!document.querySelector('.clipboard-panel .record-feedback'),entry:{entry:?},plain:{plain_mode}}};"#))?);
            }
            on_main(app, move |app| {
                let version = crate::platform::write_clipboard(&expected)
                    .map_err(|(code, _)| code.to_owned())?;
                app.state::<AppState>()
                    .clipboard_version
                    .store(version, Ordering::SeqCst);
                crate::platform::test_paste_into_editor(plain, !plain_mode)
            })?;
            samples.push(serde_json::json!({"nativeEditorReceived":true,"plain":plain_mode}));
        }
        let before_file_use = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__pasteFormatUse=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'p1-other',action:'paste'})
  .then(result=>window.__pasteFormatUse=result,error=>window.__pasteFormatUse={error:String(error)});
return true;
"#,
        )?;
        let result = wait_records(
            app,
            "return {ready:!!window.__pasteFormatUse,...window.__pasteFormatUse};",
        )?;
        let file_payload = tauri::async_runtime::block_on(async {
            let state = app.state::<AppState>();
            let _write = state.clipboard_writes.lock().await;
            crate::clipboard_runtime::payload(
                app,
                "p1-other".into(),
                crate::clipboard_runtime::PayloadMode::Restore { plain_text: true },
            )
            .await
        })?;
        if result["code"] != "target_unavailable"
            || result["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_file_use
            || file_payload != crate::platform::ClipboardPayload::Files(vec![path])
        {
            return Err(format!(
                "plain-paste preference affected file paste or overwrote pasteboard: {result}, {file_payload:?}"
            ));
        }
        samples.push(serde_json::json!({"record":"p1-other","action":"paste","originalFormatPreserved":true}));
        Ok(())
    })();
    DomCase {
        name: "scoped numbered clipboard paste",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_translate_shortcut(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        let record = nami::clipboard::ClipboardRecord {
            id: "translate-hotkey".into(),
            kind: "text".into(),
            text: "Synthetic clipboard Command-T".into(),
            date: "2099-01-01T00:00:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
            fingerprint: "translate-hotkey".into(),
        };
        app.state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("isolated test database")?
            .clipboard_insert(&record)?;
        on_main(app, |app| {
            crate::sync_global_shortcuts(app);
            show(app, "clipboard")
        })?;
        wait_records(
            app,
            r#"const row=document.querySelector('[data-keyboard-current]');return {ready:document.hasFocus()&&row?.dataset.recordId==='translate-hotkey',focused:document.hasFocus(),record:row?.dataset.recordId};"#,
        )?;
        let command_t = || {
            on_main(app, |app| {
                for event in [5, 6] {
                    send_registered_hotkey(
                        app,
                        nami::shortcuts::KeyBinding::new("KeyT", &["meta"]),
                        event,
                    )?;
                }
                Ok(())
            })
        };
        command_t()?;
        samples.push(wait_dom(app, r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.textContent.includes('Synthetic translation en'),action:'Command-T translated the clipboard record in detail card'};
"#)?);
        samples.push(wait_records(app, r#"
const row=document.querySelector('.clipboard-panel [data-record-id="translate-hotkey"]');
return {ready:!!row&&!row.querySelector('.history-row-actions')&&row.dataset.translating===undefined,action:'Clipboard row stays headerless and stateless during active detail translation',record:row?.dataset.recordId};
"#)?);
        // Clicking/focusing the Detail pane must still route Command-T to clipboard translation.
        on_main(app, |app| {
            close_clipboard_translation(app)?;
            app.get_webview("translation")
                .ok_or("translation webview")?
                .set_focus()
                .map_err(|_| "translation focus")?;
            Ok(())
        })?;
        wait_dom(
            app,
            r#"
const detail=document.querySelector('.clipboard-detail');
if(detail&&document.activeElement!==detail)detail.focus();
return {ready:document.hasFocus()&&!!detail&&detail.dataset.translateView!=='true'};
"#,
        )?;
        command_t()?;
        samples.push(wait_dom(app, r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.textContent.includes('Synthetic translation en'),action:'Command-T with detail pane focused translated clipboard record'};
"#)?);
        // Right-clicking a text record exposes Translate (⌘T) and opens detail translation when clicked.
        on_main(app, |app| {
            close_clipboard_translation(app)?;
            app.get_webview("clipboard")
                .ok_or("clipboard webview")?
                .set_focus()
                .map_err(|_| "clipboard focus")?;
            Ok(())
        })?;
        wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'};"#,
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="translate-hotkey"]');row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:120}));return true;"#,
        )?;
        samples.push(wait_records(
            app,
            r#"
const menu=document.querySelector('.clipboard-context-menu');if(!menu)return {ready:false};
const item=[...menu.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Translate');
if(!item)throw Error('text context menu is missing Translate');
const key=item.querySelector('kbd')?.textContent ?? '';
if(key!=='⌘T')throw Error('text context menu Translate shortcut mismatch: '+key);
item.click();
return {ready:true,action:'Clicked Translate from text context menu',key};
"#,
        )?);
        samples.push(wait_dom(app, r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.textContent.includes('Synthetic translation en'),action:'Context menu Translate opened detail translation'};
"#)?);
        // Close detail pane so right pane is hidden, then verify global Command-T fallback.
        on_main(app, |app| {
            toggle_record_details(app, None)?;
            app.state::<AppState>()
                .translation_preferences
                .lock()
                .unwrap()
                .autofill_selected_text = false;
            app.get_webview("translation")
                .ok_or("translation webview")?
                .set_focus()
                .map_err(|_| "translation focus")?;
            Ok(())
        })?;
        wait_dom(app, "return {ready:document.hasFocus()};")?;
        command_t()?;
        samples.push(wait_dom(app, r#"
const input=document.querySelector('.source-input');return {ready:input?.value==='',action:'Command-T with right pane focused opened blank translation'};
"#)?);
        Ok::<(), String>(())
    })();
    DomCase {
        name: "clipboard Command-T focus routing",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_shortcuts_smoke(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut owned_image = None;
    let result = (|| {
        const CMD: usize = 1 << 20;
        const ALT: usize = 1 << 19;
        const SHIFT: usize = 1 << 17;
        let press = |code, flags, chars, unmodified| {
            post_records_key(app, code, flags, chars, unmodified, false)
        };
        on_main(app, |_| crate::platform::test_clipboard_history())?;
        samples.push(
            serde_json::json!({"privateClipboardExcluded":true,"independentNamedPasteboard":true}),
        );
        let check = |action: &str, predicate: &str| {
            wait_records(
                app,
                &format!(
                    r#"
const panel=document.querySelector('.clipboard-panel'),search=panel?.querySelector('input[type=search]'),row=panel?.querySelector('[data-keyboard-current]'),
    marked=(name)=>name==='pin'?!!row?.classList.contains('pinned'):(row?.querySelector('.history-row-select')?.getAttribute('aria-description')??'').includes('Tagged'),
    focused=document.activeElement===search,keys=window.__smokeKeys,count=panel?.querySelector('.history-record-count')?.textContent;
return {{ready:({predicate}),action:{action:?},record:row?.dataset.recordId,focused,activeTag:document.activeElement?.tagName,activeRow:document.activeElement?.closest('[data-record-id]')?.dataset.recordId,editor:!!document.querySelector('.clipboard-editor'),keys:keys?.slice(-2),count}};
"#
                ),
            )
        };
        {
            let state = app.state::<AppState>();
            let mut db = state.database.lock().unwrap();
            let db = db.as_mut().ok_or("isolated test database")?;
            for (id, text) in [
                ("smoke-keep", "Synthetic shortcut smoke keep"),
                ("smoke-normal", "Synthetic shortcut smoke normal"),
                ("smoke-first", "Synthetic shortcut smoke first"),
                ("smoke-second", "Synthetic shortcut smoke second"),
            ] {
                db.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "text".into(),
                    text: text.into(),
                    date: "2099-01-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: id.into(),
                })?;
            }
        }
        summon_with_clipboard_hotkey(app)?;
        // The default opening focus is the first record, reached through the registered global hotkey.
        samples.push(check("Open Clipboard History", "!focused&&document.hasFocus()&&document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-second'&&count==='4 records'")?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__smokeKeys=[];
document.addEventListener('keydown',event=>window.__smokeKeys.push({key:event.key,code:event.code,trusted:event.isTrusted,repeat:event.repeat}),true);
document.addEventListener('copy',event=>window.__smokeKeys.push({key:'Copy',trusted:event.isTrusted}),true);
return true;
"#,
        )?;
        press(40, CMD, "k", "k")?;
        samples.push(check("Show Shortcuts", "panel?.querySelector('.history-shortcuts-panel')?.textContent.includes('Focus Input')&&panel.querySelector('.history-shortcuts-panel').textContent.includes('↵')&&!panel.querySelector('.history-shortcuts-panel').textContent.includes('Open Translation')&&keys.at(-1)?.trusted")?);
        press(3, CMD, "f", "f")?;
        samples.push(check("Focus Input", "focused&&!panel?.querySelector('.history-shortcuts-panel')&&keys.at(-1)?.code==='KeyF'&&keys.at(-1)?.trusted")?);
        for pinned in [true, false] {
            press(35, CMD, "p", "p")?;
            samples.push(check("Pin / Unpin Window", &format!("panel?.querySelector('.history-pin')?.getAttribute('aria-pressed')==='{pinned}'&&keys.at(-1)?.trusted"))?);
        }
        press(40, CMD, "k", "k")?;
        check(
            "Keep the running record view open",
            "!!panel?.querySelector('.history-shortcuts-panel')&&!focused",
        )?;
        on_main(app, |app| {
            create(app, "settings")?;
            Ok(())
        })?;
        wait_view_dom(
            app,
            "settings",
            "return {ready:!!document.querySelector('.settings-sidebar')};",
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
window.__focusShortcutSaved=false;
window.__TAURI_INTERNALS__.invoke('translation_shortcut_set', {action:'focusSearch',binding:{code:'KeyF',modifiers:['meta','shift']}}).then(
  ()=>{window.__focusShortcutSaved=true;},error=>{window.__focusShortcutSaved=String(error);}
);
return true;
"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"
if(typeof window.__focusShortcutSaved==='string')throw Error(window.__focusShortcutSaved);
return {ready:window.__focusShortcutSaved===true};
"#,
        )?;
        check("Receive changed hotkey in the open record view", "panel?.querySelector('.history-shortcuts-panel')?.textContent.includes('Focus Input⇧ ⌘ F')")?;
        press(3, CMD | SHIFT, "F", "F")?;
        samples.push(check("Focus Input after remapping", "focused&&!panel?.querySelector('.history-shortcuts-panel')&&keys.at(-1)?.code==='KeyF'&&keys.at(-1)?.trusted")?);
        press(125, 0, "\u{f701}", "\u{f701}")?;
        samples.push(check("Down focuses the record list", "document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-second'&&keys.at(-1)?.trusted")?);
        press(125, 0, "\u{f701}", "\u{f701}")?;
        samples.push(check("Down", "document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-first'&&keys.at(-1)?.trusted")?);
        press(126, 0, "\u{f700}", "\u{f700}")?;
        samples.push(check("Up", "document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-second'&&keys.at(-1)?.trusted")?);
        press(124, 0, "\u{f703}", "\u{f703}")?;
        samples.push(check("Next category", "panel?.querySelector('.history-filter-trigger')?.dataset.filter==='favorites'&&keys.at(-1)?.trusted")?);
        press(123, 0, "\u{f702}", "\u{f702}")?;
        check("Previous category", "panel?.querySelector('.history-filter-trigger')?.dataset.filter==='all'&&keys.at(-1)?.trusted")?;
        press(45, CMD, "n", "n")?;
        samples.push(check("Note", "keys.at(-1)?.trusted&&document.querySelector('.clipboard-editor textarea')?.value==='Synthetic shortcut smoke second'")?);
        press(53, 0, "\u{1b}", "\u{1b}")?;
        check(
            "Close note",
            "!document.querySelector('.clipboard-editor')&&document.activeElement===row?.querySelector('.history-row-select')",
        )?;
        press(3, CMD | SHIFT, "F", "F")?;
        check(
            "Return to search",
            "focused&&keys.at(-1)?.code==='KeyF'&&keys.at(-1)?.trusted",
        )?;
        press(49, 0, " ", " ")?;
        samples.push(check("Space types in search", "focused&&search.value===' '&&panel?.querySelector('.records-details')?.getAttribute('aria-expanded')==='false'")?);
        press(51, 0, "\u{7f}", "\u{7f}")?;
        check(
            "Clear search",
            "focused&&search.value===''&&row?.dataset.recordId==='smoke-second'",
        )?;
        press(125, 0, "\u{f701}", "\u{f701}")?;
        check(
            "Focus record for Preview",
            "document.activeElement===row?.querySelector('.history-row-select')",
        )?;
        press(49, 0, " ", " ")?;
        samples.push(check("Space previews", "panel?.querySelector('.records-details')?.getAttribute('aria-expanded')==='true'&&keys.at(-1)?.trusted")?);
        press(49, 0, " ", " ")?;
        check("Space closes Preview", "document.activeElement===row?.querySelector('.history-row-select')&&panel?.querySelector('.records-details')?.getAttribute('aria-expanded')==='false'")?;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        let operation = app.state::<AppState>().operation.load(Ordering::SeqCst);
        press(8, CMD, "c", "c")?;
        samples.push(check(
            "Command-C copies the focused record",
            "keys.slice(-2).some(key=>key.trusted&&(key.code==='KeyC'||key.key==='Copy'))&&document.activeElement===row?.querySelector('.history-row-select')",
        )?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? == version
            || app.state::<AppState>().operation.load(Ordering::SeqCst) == operation
        {
            return Err("Command-C did not copy the focused clipboard record".into());
        }
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        let operation = app.state::<AppState>().operation.load(Ordering::SeqCst);
        press(36, 1 << 19, "\r", "\r")?;
        samples.push(check(
            "Option-Return does not use the focused record",
            "keys.at(-1)?.code==='Enter'&&keys.at(-1)?.trusted&&document.activeElement===row?.querySelector('.history-row-select')",
        )?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
            || app.state::<AppState>().operation.load(Ordering::SeqCst) != operation
        {
            return Err("a retired shortcut used the focused clipboard record".into());
        }
        press(3, CMD | SHIFT, "F", "F")?;
        check("Focus search before native copy", "focused")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const input=document.querySelector('.clipboard-panel input[type=search]');
Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'Synthetic');input.dispatchEvent(new Event('input',{bubbles:true}));input.focus();input.setSelectionRange(0,4);
window.__nativeSearchCopy=null;
window.addEventListener('copy',event=>{if(event.target!==input)return;window.__nativeSearchCopy={text:input.value.slice(input.selectionStart,input.selectionEnd),trusted:event.isTrusted,handled:event.defaultPrevented};event.preventDefault();},{once:true});
return true;
"#,
        )?;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        press(8, CMD, "c", "c")?;
        samples.push(check("Command-C preserves search selection", "window.__nativeSearchCopy?.text==='Synt'&&window.__nativeSearchCopy?.trusted&&!window.__nativeSearchCopy?.handled")?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version {
            return Err(
                "selected search copy unexpectedly overwrote the clipboard via record copy".into(),
            );
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const input=document.querySelector('.clipboard-panel input[type=search]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'');input.dispatchEvent(new Event('input',{bubbles:true}));return true;
"#,
        )?;
        check(
            "Clear synthetic search",
            "focused&&search.value===''&&row?.dataset.recordId==='smoke-second'",
        )?;
        // Without a previous application, exercise Paste up to its explicit target check.
        let (send, receive) = mpsc::sync_channel(1);
        let view = app.get_webview("clipboard").ok_or("clipboard view")?;
        let listener = view.listen("clipboard_use_failed", move |event| {
            let _ = send.try_send(event.payload().to_owned());
        });
        *app.state::<AppState>().target.lock().unwrap() = None;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        press(36, 0, "\r", "\r")?;
        let failure = receive
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "Paste did not attempt the previous-app path")?;
        view.unlisten(listener);
        let failure: serde_json::Value =
            serde_json::from_str(&failure).map_err(|error| error.to_string())?;
        if failure["code"] != "target_unavailable"
            || failure["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
        {
            return Err(format!(
                "Paste did not reach the expected silent safety boundary: {failure}"
            ));
        }
        let prepared = tauri::async_runtime::block_on(async {
            let state = app.state::<AppState>();
            let _write = state.clipboard_writes.lock().await;
            crate::clipboard_runtime::payload(
                app,
                "smoke-second".into(),
                crate::clipboard_runtime::PayloadMode::Restore { plain_text: false },
            )
            .await
        })?;
        if prepared
            != crate::platform::ClipboardPayload::Text("Synthetic shortcut smoke second".into())
        {
            return Err("Return did not resolve the intended synthetic record for paste".into());
        }
        samples.push(check("Return pastes", "keys.at(-1)?.code==='Enter'&&keys.at(-1)?.trusted&&panel?.getClientRects().length>0&&row?.dataset.recordId==='smoke-second'")?);
        press(2, CMD, "d", "d")?;
        samples.push(check(
            "Favorite",
            "marked('favorite')&&keys.at(-1)?.trusted",
        )?);
        let search_for = |query: &str| {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
const search=document.querySelector('.clipboard-panel input[type=search]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(search,{query:?});search.dispatchEvent(new Event('input',{{bubbles:true}}));return true;
"#
                ),
            )
        };
        search_for("smoke first")?;
        check(
            "Find record to pin",
            "focused&&row?.dataset.recordId==='smoke-first'&&count==='1 record'",
        )?;
        press(35, CMD | ALT, "p", "p")?;
        samples.push(check("Pin", "marked('pin')&&keys.at(-1)?.trusted")?);
        for (kind, label) in [
            ("normal", "regular"),
            ("second", "favorite"),
            ("first", "pinned"),
        ] {
            let query = format!("smoke {kind}");
            let id = format!("smoke-{kind}");
            search_for(&query)?;
            let marked = match kind {
                "second" => "&&marked('favorite')",
                "first" => "&&marked('pin')",
                _ => "",
            };
            let (before, after) = ("1 record", "0 records");
            check(
                "Search loaded",
                &format!("focused&&row?.dataset.recordId==={id:?}&&count==={before:?}{marked}"),
            )?;
            if kind == "normal" {
                post_records_key(app, 51, CMD, "\u{7f}", "\u{7f}", true)?;
                check(
                    "Delete repeat ignored",
                    "keys.at(-1)?.repeat&&count==='1 record'",
                )?;
            }
            press(51, CMD, "\u{7f}", "\u{7f}")?;
            if kind != "normal" {
                check(
                    &format!("Delete confirmation opens on Cancel for {label}"),
                    &format!(
                        "!!document.querySelector('.clipboard-delete-confirm')&&document.activeElement===document.querySelector('.clipboard-delete-confirm-actions button:not(.clipboard-delete-confirm-action)')&&count==={before:?}"
                    ),
                )?;
                press(36, 0, "\r", "\r")?;
                check(
                    &format!("Immediate Return cancels delete confirmation for {label}"),
                    &format!(
                        "!document.querySelector('.clipboard-delete-confirm')&&focused&&count==={before:?}"
                    ),
                )?;
                press(51, CMD, "\u{7f}", "\u{7f}")?;
                check(
                    &format!("Delete confirmation reopens on Cancel for {label}"),
                    &format!(
                        "!!document.querySelector('.clipboard-delete-confirm')&&document.activeElement===document.querySelector('.clipboard-delete-confirm-actions button:not(.clipboard-delete-confirm-action)')&&count==={before:?}"
                    ),
                )?;
                press(48, 0, "\t", "\t")?;
                check(
                    &format!("Tab focuses Delete button for {label}"),
                    "document.activeElement===document.querySelector('.clipboard-delete-confirm-action')",
                )?;
                press(36, 0, "\r", "\r")?;
            }
            samples.push(check(
                &format!("Delete: {label}"),
                &format!(
                    "!document.querySelector('.clipboard-delete-confirm')&&focused&&count==={after:?}&&search?.value==={query:?}&&keys.at(-1)?.trusted"
                ),
            )?);
            let state = app.state::<AppState>();
            let database = state.database.lock().unwrap();
            let db = database.as_ref().ok_or("isolated test database")?;
            if db.clipboard_record(&id).is_ok() || db.clipboard_record("smoke-keep").is_err() {
                return Err(format!("Delete changed the wrong stored records: {id}"));
            }
        }
        press(53, 0, "\u{1b}", "\u{1b}")?;
        samples.push(check(
            "Escape hides history",
            "!panel?.getClientRects().length||panel.closest('[inert]')!==null",
        )?);
        let image = on_main(app, |_| clipboard_text_fixture(true))?;
        let root = crate::clipboard_runtime::image_root(app)?;
        let (path, created) = nami::clipboard::store_image_with_status(&root, &image, "png")?;
        if created {
            owned_image = Some(root.join(&path));
        }
        app.state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("isolated test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "smoke-ocr".into(),
                kind: "image".into(),
                text: "Synthetic shortcut image".into(),
                date: "2099-01-02T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(path),
                fingerprint: "smoke-ocr".into(),
            })?;
        // Prepare the real Vision result before checking interactive shortcut readiness.
        if !tauri::async_runtime::block_on(crate::clipboard_text::has_text(
            app,
            "smoke-ocr".into(),
        ))? {
            return Err("Vision found no text in the synthetic shortcut image".into());
        }
        crate::clipboard_runtime::changed(app)?;
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        let image_ready = check(
            "Image record omits inline Translate and OCR buttons",
            "!focused&&document.hasFocus()&&document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-ocr'
             &&!row.querySelector('[data-action=ocr]')
             &&!row.querySelector('[data-action=translate]')",
        )?;
        samples.push(image_ready);
        press(17, CMD, "t", "t")?;
        std::thread::sleep(Duration::from_millis(180));
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.clipboard_visible
                || windows.clipboard_detail_translate
                || windows.standalone_translation_visible
            {
                return Err(format!(
                    "Cmd+T on image record must stay silent: clipboard_visible={} detail_translate={} standalone={}",
                    windows.clipboard_visible,
                    windows.clipboard_detail_translate,
                    windows.standalone_translation_visible
                ));
            }
        }
        samples.push(check(
            "Image record ignores Cmd+T",
            "!focused&&document.hasFocus()&&document.activeElement===row?.querySelector('.history-row-select')&&row?.dataset.recordId==='smoke-ocr'",
        )?);
        // The query is typed from the search field, as a user would after the remapped focus key (Shift-Command-F).
        press(3, CMD | SHIFT, "F", "F")?;
        search_for("smoke keep")?;
        check(
            "Translate text ready",
            "focused&&row?.dataset.recordId==='smoke-keep'&&count==='1 record'",
        )?;
        press(17, CMD, "t", "t")?;
        samples.push(wait_dom(app, r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),source=pane?.querySelector('[data-tab=source]');
if(source&&source.getAttribute('aria-selected')!=='true'){source.click();return {ready:false};}
return {ready:pane?.querySelector('.clipboard-detail-text')?.textContent==='Synthetic shortcut smoke keep',action:'Translate'};
"#)?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version {
            return Err("Translate unexpectedly changed the isolated pasteboard".into());
        }
        on_main(app, |app| hide(app, "clipboard"))?;
        wait_motion(app)?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
window.__listFocusSaved=false;
window.__TAURI_INTERNALS__.invoke('records_open_focus_set',{focus:'list'}).then(()=>window.__listFocusSaved=true,error=>window.__listFocusSaved=String(error));
return true;
"#,
        )?;
        wait_view_dom(app,"settings", "if(typeof window.__listFocusSaved==='string')throw Error(window.__listFocusSaved);return {ready:window.__listFocusSaved===true};")?;
        {
            let db = app.state::<AppState>();
            let db = db.database.lock().unwrap();
            let persisted = db
                .as_ref()
                .ok_or("isolated test database")?
                .preference("records_open_focus")?;
            if persisted.as_deref() != Some(r#""list""#) {
                return Err("opening focus was not saved".into());
            }
        }
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        samples.push(check("Open with record list focus", "document.hasFocus()&&!!row&&document.activeElement===row.querySelector('.history-row-select')&&!focused")?);

        Ok(())
    })();
    if let Some(path) = owned_image {
        let _ = std::fs::remove_file(path);
    }
    DomCase {
        name: "clipboard shortcut smoke through macOS and WebView",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_menu_paste(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |_| crate::platform::test_rich_text_capture_limit())?;
        let rich = crate::platform::ClipboardPayload::RichText {
            text: "Synthetic rich clipboard smoke".into(),
            formatting: nami::clipboard::ClipboardTextFormatting {
                html: Some(b"<b>Synthetic rich clipboard smoke</b>".to_vec()),
                rtf: Some(br"{\rtf1\b Synthetic rich clipboard smoke}".to_vec()),
            },
        };
        let capture = on_main(app, {
            let rich = rich.clone();
            move |app| {
                let version = crate::platform::write_clipboard(&rich).map_err(|(code, _)| code)?;
                app.state::<AppState>()
                    .clipboard_version
                    .store(version, Ordering::SeqCst);
                crate::platform::read_clipboard(|_| false)?
                    .ok_or_else(|| "missing synthetic rich clipboard capture".into())
            }
        })?;
        if capture.payload != rich {
            return Err("HTML/RTF did not round-trip AppKit capture".into());
        }
        let root = crate::clipboard_runtime::image_root(app)?;
        let rich_id = {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("isolated test database")?;
            crate::clipboard_runtime::persist_capture(database, &root, capture)?;
            database
                .clipboard_page("Synthetic rich clipboard smoke", false, None, 10)?
                .records
                .into_iter()
                .next()
                .ok_or("rich capture not searchable as plaintext")?
                .id
        };
        records_mode(app, "clipboard")?;
        *app.state::<AppState>().target.lock().unwrap() = None;
        let paste_record = |id: &str, action: &str| {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
window.__smokePaste=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{{recordId:{id:?},action:{action:?}}})
  .then(result=>window.__smokePaste=result,error=>window.__smokePaste={{error:String(error)}});
return true;
"#
                ),
            )?;
            wait_records(
                app,
                "return {ready:!!window.__smokePaste,...window.__smokePaste};",
            )
        };
        let resolve_payload = |id: &str, action: &str| {
            let mode = match action {
                "pastePlain" => crate::clipboard_runtime::PayloadMode::PlainText,
                "pastePaths" => crate::clipboard_runtime::PayloadMode::FilePaths,
                _ => crate::clipboard_runtime::PayloadMode::Restore {
                    plain_text: app
                        .state::<AppState>()
                        .clipboard_options
                        .lock()
                        .unwrap()
                        .paste_as_plain_text,
                },
            };
            tauri::async_runtime::block_on(async {
                let state = app.state::<AppState>();
                let _write = state.clipboard_writes.lock().await;
                crate::clipboard_runtime::payload(app, id.to_owned(), mode).await
            })
        };
        let check_paste = |id: &str, action: &str, expected| {
            let before = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
            let result = paste_record(id, action)?;
            if result["code"] != "target_unavailable"
                || result["copyStatus"] != "not_written"
                || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before
            {
                return Err(format!("{action} safety boundary: {result}"));
            }
            let actual = resolve_payload(id, action)?;
            if actual != expected {
                return Err(format!("resolved payload did not match {action}"));
            }
            Ok(())
        };
        set_test_paste_format(app, false)?;
        for (action, plain) in [("pastePlain", true), ("paste", false), ("paste", true)] {
            if action == "paste" && plain {
                set_test_paste_format(app, true)?;
            }
            let expected = if plain {
                crate::platform::ClipboardPayload::Text("Synthetic rich clipboard smoke".into())
            } else {
                rich.clone()
            };
            if action == "paste" && plain {
                check_paste(&rich_id, action, expected.clone())?;
            } else {
                wait_records(
                    app,
                    &format!(
                        r#"
const row=document.querySelector('.clipboard-panel [data-record-id='+CSS.escape({rich_id:?})+']');
if(!row||!document.hasFocus())return {{ready:false}};
row.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:100,clientY:100}}));
return {{ready:true}};
"#
                    ),
                )?;
                wait_records(app, "return {ready:!!document.activeElement?.closest('.record-context-menu-keys')};")?;
                let (send, receive) = mpsc::sync_channel(1);
                let view = app.get_webview("clipboard").ok_or("clipboard view")?;
                let listener = view.listen("clipboard_use_failed", move |event| {
                    let _ = send.try_send(event.payload().to_owned());
                });
                let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
                post_records_key(app, 36, if plain { 1 << 20 } else { 0 }, "\r", "\r", false)?;
                samples.push(wait_records(
                    app,
                    r#"
const menuOpen=!!document.querySelector('.record-context-menu');
const message=document.querySelector('.clipboard-panel .record-feedback')?.textContent ?? null;
return {ready:!menuOpen&&message===null,message,menuOpen};
"#,
                )?);
                let failure = receive.recv_timeout(Duration::from_secs(2));
                view.unlisten(listener);
                let failure: serde_json::Value = serde_json::from_str(&failure.map_err(|_| {
                    format!("menu shortcut did not reach no-target safety boundary for {action}")
                })?)
                .map_err(|error| error.to_string())?;
                if failure["code"] != "target_unavailable"
                    || failure["copyStatus"] != "not_written"
                    || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
                {
                    return Err(format!(
                        "menu shortcut violated silent no-target protection for {action}: {failure}"
                    ));
                }
                if resolve_payload(&rich_id, action)? != expected {
                    return Err(format!(
                        "menu shortcut resolved unexpected payload for {action}"
                    ));
                }
                if evaluate_view_dom(
                    app,
                    "clipboard",
                    "return !!document.querySelector('.clipboard-panel .record-feedback');",
                )? == serde_json::json!(true)
                {
                    return Err(
                        "manual-paste fallback must not display a bottom feedback prompt".into(),
                    );
                }
            }
            on_main(app, move |app| {
                let version = crate::platform::write_clipboard(&expected)
                    .map_err(|(code, _)| code.to_owned())?;
                app.state::<AppState>()
                    .clipboard_version
                    .store(version, Ordering::SeqCst);
                crate::platform::test_paste_into_editor("Synthetic rich clipboard smoke", !plain)
            })?;
            samples.push(serde_json::json!({"pasteAction":action,"plainPaste":plain,"noTarget":true,"bytesMatch":true,"nativeEditorReceived":true}));
        }
        set_test_paste_format(app, false)?;
        samples.push(serde_json::json!({"oversizedHtmlFallsBack":true}));
        let fixture =
            std::env::temp_dir().join(format!("nami-open-smoke-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&fixture).map_err(|error| error.to_string())?;
        let first = fixture.join("first.txt");
        let second = fixture.join("second file.txt");
        let open_targets = (|| {
            for path in [&first, &second] {
                std::fs::write(path, "Synthetic clipboard open smoke")
                    .map_err(|error| error.to_string())?;
            }
            {
                let state = app.state::<AppState>();
                let mut database = state.database.lock().unwrap();
                let database = database.as_mut().ok_or("isolated test database")?;
                for (id, kind, text, title) in [
                    (
                        "smoke-open-url",
                        "text",
                        format!("www.example.test/{}", "a".repeat(2200)),
                        "Open smoke web",
                    ),
                    (
                        "smoke-open-mail",
                        "text",
                        "test+tag@example.test".into(),
                        "Open smoke mail",
                    ),
                    (
                        "smoke-open-plain",
                        "text",
                        format!(
                            "https://example.test/{}\nNot a standalone link",
                            "a".repeat(2200)
                        ),
                        "Open smoke plain",
                    ),
                    (
                        "smoke-open-files",
                        "files",
                        serde_json::to_string(&[&first, &second]).unwrap(),
                        "Open smoke group",
                    ),
                    (
                        "smoke-open-file",
                        "files",
                        serde_json::to_string(&[&first]).unwrap(),
                        "Open smoke single",
                    ),
                ] {
                    database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                        id: id.into(),
                        kind: kind.into(),
                        text,
                        date: "2099-01-01T00:00:00Z".into(),
                        is_favorite: false,
                        is_pinned: false,
                        source_app: None,
                        image_path: None,
                        fingerprint: id.into(),
                    })?;
                    database.clipboard_edit(id, title, None)?;
                }
            }
            for (id, query, paths) in [
                ("smoke-open-file", "Open smoke single", vec![&first]),
                (
                    "smoke-open-files",
                    "Open smoke group",
                    vec![&first, &second],
                ),
            ] {
                let paths: Vec<_> = paths
                    .iter()
                    .map(|path| path.to_str().unwrap().to_owned())
                    .collect();
                check_paste(
                    id,
                    "pastePaths",
                    crate::platform::ClipboardPayload::Text(paths.join("\n")),
                )?;
                check_paste(id, "paste", crate::platform::ClipboardPayload::Files(paths))?;
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"
const search=document.querySelector('.clipboard-panel input[type=search]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(search,{query:?});search.dispatchEvent(new Event('input',{{bubbles:true}}));return true;
"#
                    ),
                )?;
                wait_records(app, &format!("return {{ready:document.querySelector('.clipboard-panel [data-keyboard-current]')?.dataset.recordId==={id:?}&&document.querySelector('.clipboard-panel .history-record-count')?.textContent==='1 record'}};"))?;
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"
const row=document.querySelector('[data-record-id='+{id:?}+']');row.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:40,clientY:100}}));return true;
"#
                    ),
                )?;
                samples.push(wait_records(
                    app,
                    r#"
const menu=document.querySelector('.clipboard-context-menu');if(!menu)return {ready:false};
const items=[...menu.querySelectorAll('[role=menuitem],[role=separator]')].map(el=>el.getAttribute('role')==='separator'?'/':el.querySelector('.record-menu-label').textContent);
const expected=['Paste','Paste as Path','Copy','/','Open','/','Tag','Pin','Note','/','Delete'];
if(JSON.stringify(items)!==JSON.stringify(expected))throw Error('file menu order: '+items);
return {ready:true,fileMenu:items,pathPaste:true,ordinaryFilePaste:true};
"#,
                )?);
                if id == "smoke-open-files" {
                    let reveals_before_group =
                        crate::platform::FINDER_REVEALS.load(Ordering::SeqCst);
                    let detail_before_group = app
                        .state::<AppState>()
                        .windows
                        .lock()
                        .unwrap()
                        .clipboard_detail_visible;
                    evaluate_view_dom(app, "clipboard", "[...document.querySelectorAll('.clipboard-context-menu .record-menu-label')].find(el=>el.textContent==='Open').closest('button').click();return true;")?;
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    while crate::platform::FINDER_REVEALS.load(Ordering::SeqCst)
                        == reveals_before_group
                    {
                        if std::time::Instant::now() >= deadline {
                            return Err("multi-file context menu reveal did not dispatch directly to Finder".into());
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let detail_after_group = app
                        .state::<AppState>()
                        .windows
                        .lock()
                        .unwrap()
                        .clipboard_detail_visible;
                    if detail_after_group != detail_before_group {
                        return Err("multi-file reveal must not toggle the detail pane".into());
                    }
                    samples.push(
                        serde_json::json!({"multiFileDirectReveal":true,"detailToggled":false}),
                    );
                } else {
                    evaluate_view_dom(app, "clipboard", "document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));return true;")?;
                }
            }
            let before = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
            if paste_record(&rich_id, "pastePaths")?["error"] != "invalid_argument"
                || paste_record("smoke-open-files", "pastePlain")?["error"] != "invalid_argument"
                || paste_record("smoke-open-files", "pasteOcr")?["error"] != "invalid_argument"
                || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before
            {
                return Err(
                    "wrong-kind paste must be rejected without changing the pasteboard".into(),
                );
            }
            samples.push(serde_json::json!({"wrongKindPasteRejected":true}));
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
const invoke=window.__TAURI_INTERNALS__.invoke;
window.__openTypes=null;Promise.all(['web','mail','plain'].map(id=>invoke('clipboard_open_target',{recordId:'smoke-open-'+(id==='web'?'url':id),execute:false}))).then(value=>window.__openTypes=value,error=>window.__openTypes=String(error));return true;
"#,
            )?;
            samples.push(wait_records(app, r#"return {ready:JSON.stringify(window.__openTypes)===JSON.stringify(['link','email',null]),openTypes:window.__openTypes};"#)?);
            // Explicitly open details for smoke-open-files to verify per-file reveal buttons.
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
const button=document.querySelector('[aria-controls=clipboard-detail]');
if(button?.getAttribute('aria-expanded')==='true')window.__TAURI_INTERNALS__.invoke('clipboard_details_select',{recordId:'smoke-open-files',browsing:true});
else window.__TAURI_INTERNALS__.invoke('records_details_toggle',{recordId:'smoke-open-files'});
return true;
"#,
            )?;
            let choose = r#"
const detail=document.querySelector('.clipboard-detail'),buttons=[...detail?.querySelectorAll('button[data-action=open-file]')??[]];
if(detail?.querySelector('.clipboard-detail-toolbar [data-action=copy]'))throw Error('file detail toolbar contains a Copy button');
return {ready:buttons.length===2&&buttons[1].getAttribute('aria-label')==='Open: second file.txt'&&!buttons[1].disabled,action:'Choose either file in details'};
"#;
            samples.push(wait_dom(app, choose)?);
            // Removing the second file after details load catches routing to the wrong index,
            // displays copyFileMissing toast in the main clipboard list window, keeps detail free of captions,
            // and still allows Paste as Path to deliver all recorded path strings.
            std::fs::remove_file(&second).map_err(|error| error.to_string())?;
            let missing_paths = paste_record("smoke-open-files", "pastePaths")?;
            if missing_paths["status"] != "dispatched" || missing_paths["copyStatus"] != "current" {
                return Err(format!(
                    "partial-missing file pastePaths should still paste all recorded paths: {missing_paths}"
                ));
            }
            let opens_before_missing = crate::platform::FILE_OPENS.load(Ordering::SeqCst);
            let reveals_before_missing = crate::platform::FINDER_REVEALS.load(Ordering::SeqCst);
            evaluate_view_dom(app, "translation", "document.querySelectorAll('.clipboard-detail button[data-action=open-file]')[1].click();return true;")?;
            samples.push(wait_records(
                app,
                r#"const toast=document.querySelector('.clipboard-feedback-toast[data-feedback-kind="copyFileMissing"]');return {ready:!!toast&&toast.getAttribute('data-tone')==='error',missingFileOpenToast:true};"#,
            )?);
            if crate::platform::FILE_OPENS.load(Ordering::SeqCst) != opens_before_missing
                || crate::platform::FINDER_REVEALS.load(Ordering::SeqCst) != reveals_before_missing
            {
                return Err("missing file open unexpectedly dispatched to OS".into());
            }
            if evaluate_view_dom(
                app,
                "translation",
                "return !!document.querySelector('.clipboard-detail .record-feedback');",
            )? == serde_json::json!(true)
            {
                return Err(
                    "missing file open must not display a floating feedback caption inside detail"
                        .into(),
                );
            }
            samples.push(serde_json::json!({"missingFileOpenDetailSilent":true}));
            let opens = crate::platform::FILE_OPENS.load(Ordering::SeqCst);
            evaluate_view_dom(
                app,
                "translation",
                r#"
window.__fileOpenDispatch='pending';window.__TAURI_INTERNALS__.invoke('clipboard_open_target',{recordId:'smoke-open-files',fileIndex:0,execute:true}).then(value=>window.__fileOpenDispatch=value,error=>window.__fileOpenDispatch=String(error));return true;
"#,
            )?;
            samples.push(wait_dom(app, r#"return {ready:window.__fileOpenDispatch==='file',action:'Open the remaining synthetic file directly',result:window.__fileOpenDispatch};"#)?);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while crate::platform::FILE_OPENS.load(Ordering::SeqCst) == opens {
                if std::time::Instant::now() >= deadline {
                    return Err("Direct file open did not complete on the main queue".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            on_main(app, |_| Ok(()))?;
            samples.push(serde_json::json!({"action":"Direct file open finished outside the event handler callback","fileOpenCompleted":true,"mainThreadServicedTask":true}));
            // Multi-file reveal selects remaining existing files when one is missing, and rejects only when all are missing.
            std::fs::write(&second, "restored second").map_err(|error| error.to_string())?;
            std::fs::remove_file(&first).map_err(|error| error.to_string())?;
            let reveals_before_partial = crate::platform::FINDER_REVEALS.load(Ordering::SeqCst);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
window.__partialReveal='pending';window.__TAURI_INTERNALS__.invoke('clipboard_open_target',{recordId:'smoke-open-files',execute:true}).then(value=>window.__partialReveal={ok:value},error=>window.__partialReveal={error:String(error)});return true;
"#,
            )?;
            samples.push(wait_records(
                app,
                r#"return {ready:window.__partialReveal!=='pending'&&window.__partialReveal?.ok==='file',partialReveal:window.__partialReveal};"#,
            )?);
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while crate::platform::FINDER_REVEALS.load(Ordering::SeqCst) == reveals_before_partial {
                if std::time::Instant::now() >= deadline {
                    return Err(
                        "Partial multi-file reveal did not complete on the main queue".into(),
                    );
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            std::fs::remove_file(&second).map_err(|error| error.to_string())?;
            let reveals_before_all_missing = crate::platform::FINDER_REVEALS.load(Ordering::SeqCst);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
window.__allMissingReveal='pending';window.__TAURI_INTERNALS__.invoke('clipboard_open_target',{recordId:'smoke-open-files',execute:true}).then(value=>window.__allMissingReveal={ok:value},error=>window.__allMissingReveal={error:String(error)});return true;
"#,
            )?;
            samples.push(wait_records(
                app,
                r#"return {ready:window.__allMissingReveal!=='pending'&&window.__allMissingReveal?.error==='clipboard_file_missing',allMissingReveal:window.__allMissingReveal};"#,
            )?);
            std::thread::sleep(Duration::from_millis(120));
            if crate::platform::FINDER_REVEALS.load(Ordering::SeqCst) != reveals_before_all_missing
            {
                return Err(
                    "all-missing multi-file group unexpectedly dispatched to Finder".into(),
                );
            }
            samples.push(serde_json::json!({"allMissingRejected":true}));
            Ok::<(), String>(())
        })();
        let _ = std::fs::remove_dir_all(fixture);
        open_targets?;

        Ok(())
    })();
    DomCase {
        name: "clipboard menu formats and file reveal",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_record_display_shortcuts(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        const CMD: usize = 1 << 20;
        let press = |label, code, chars| {
            on_main(app, move |app| {
                let window = app.get_window(label).ok_or("shortcut window")?;
                let native = window
                    .ns_window()
                    .map_err(|_| "shortcut window")?
                    .cast::<AnyObject>();
                activate_application();
                unsafe {
                    let _: () = objc2::msg_send![native, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
                }
                Ok(())
            })?;
            post_window_key(app, label, code, CMD, chars, chars, false)
        };
        let wait_visible = |label: &'static str, expected: bool| {
            for _ in 0..50 {
                let ready = on_main(app, move |app| match app.get_window(label) {
                    Some(window) => match window.is_visible() {
                        Ok(visible) => Ok(if label == "settings" && !expected {
                            false
                        } else {
                            visible == expected
                        }),
                        Err(_) if label == "settings" => Ok(false),
                        Err(error) => Err(error.to_string()),
                    },
                    None => Ok(!expected),
                })?;
                if ready {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(format!(
                "Shortcut did not set {label} visibility to {expected}"
            ))
        };
        on_main(app, |app| {
            let state = app.state::<AppState>();
            let mut regions = state.windows.lock().unwrap();
            regions.clipboard_pinned = true;
            regions.translation_pinned = true;
            drop(regions);
            create(app, "settings")?;
            Ok(())
        })?;
        let source =
            "First preview line\nSecond preview line\nThird preview line\nFourth preview line";
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let db = database.as_mut().ok_or("isolated database")?;
            db.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "smoke-preview-text".into(),
                kind: "text".into(),
                text: source.into(),
                date: "2099-01-01T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: "smoke-preview-text".into(),
            })?;
        }
        crate::clipboard_runtime::changed(app)?;
        let measure_compact = |id: &str| {
            format!(
                r#"
const row=document.querySelector('[data-record-id={id}]');
const node=row?.querySelector('.history-text-preview');
const icon=row?.querySelector('.clipboard-row-icon');
const style=node&&getComputedStyle(node);
const iconRect=icon?.getBoundingClientRect();
return {{ready:!!node&&style?.whiteSpace==='nowrap'&&node.scrollWidth>node.clientWidth&&!!iconRect&&Math.round(iconRect.width)===22&&Math.round(iconRect.height)===22,action:'Compact single-line preview with 22px icon',id:{id:?},whiteSpace:style?.whiteSpace,scrollWidth:node?.scrollWidth,clientWidth:node?.clientWidth,iconW:iconRect?.width,iconH:iconRect?.height}};
"#
            )
        };
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        let baseline = wait_records(app, &measure_compact("smoke-preview-text"))?;
        samples.push(baseline);
        press("translation", 43, ",")?;
        wait_visible("settings", true)?;
        samples.push(serde_json::json!({"action":"Command-comma from Clipboard"}));
        wait_view_dom(
            app,
            "settings",
            "return {ready:!!document.querySelector('.settings-content')};",
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"
window.__previewPreferences='pending';
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke;
  const controls=(await invoke('app_snapshot')).clipboardControls;
  if(controls.imageHeight!==64)throw Error(`incorrect default image height: ${controls.imageHeight}`);
  if(controls.linkPreviewEnabled!==true)throw Error(`incorrect default linkPreviewEnabled: ${controls.linkPreviewEnabled}`);
  for(const height of [0,31,201]){
    const error=await invoke('records_image_height_set',{height}).then(()=>null,String);
    if(error!=='invalid_argument')throw Error(`out-of-range image height ${height} was accepted`);
  }
  await invoke('records_image_height_set',{height:120});
  await invoke('clipboard_link_preview_set',{enabled:false});
})().then(()=>window.__previewPreferences='saved',error=>window.__previewPreferences=String(error));return true;
"#,
        )?;
        samples.push(wait_view_dom(app,"settings",r#"return {ready:window.__previewPreferences==='saved',action:'Save preview preferences and reject out-of-range values',status:window.__previewPreferences};"#)?);
        {
            let state = app.state::<AppState>();
            let database = state.database.lock().unwrap();
            let reloaded = crate::clipboard_preferences::ClipboardOptions::load(
                database.as_ref().ok_or("isolated database")?,
            )?;
            let controls =
                serde_json::to_value(reloaded.controls()).map_err(|error| error.to_string())?;
            if controls["imageHeight"] != serde_json::json!(120)
                || controls["linkPreviewEnabled"] != serde_json::json!(false)
            {
                return Err("Preview preferences did not survive reload".into());
            }
        }
        press("settings", 13, "w")?;
        wait_visible("settings", false)?;
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        let image_height_var = wait_records(
            app,
            r#"const v=document.querySelector('.clipboard-panel')?.style.getPropertyValue('--clipboard-image-height');return {ready:v==='120px',imageHeightVar:v};"#,
        )?;
        samples.push(image_height_var);

        for target in ["clipboard", "translation"] {
            on_main(app, move |app| resume_navigation(app, target))?;
            wait_visible("translation", true)?;
            if target == "translation" {
                press("translation", 43, ",")?;
                wait_visible("settings", true)?;
                wait_view_dom(
                    app,
                    "settings",
                    "return {ready:!!document.querySelector('.settings-content')};",
                )?;
                samples.push(serde_json::json!({"action":"Command-comma from Translation"}));
                // Rapid Stage-0 reopen: cancel in-flight graceful close (⌘W -> immediate ⌘,) before JS replies.
                on_main(app, |app| {
                    request_settings_close(app)?;
                    resume_navigation(app, "settings")
                })?;
                std::thread::sleep(Duration::from_millis(250));
                wait_visible("settings", true)?;
                wait_view_dom(
                    app,
                    "settings",
                    "return {ready:!!document.querySelector('.settings-content')};",
                )?;
                samples.push(
                    serde_json::json!({"action":"Rapid reopen cancels graceful Settings close"}),
                );
                // Rapid Stage-1 reopen: reopen immediately after hide("settings") queues async destroy.
                on_main(app, |app| {
                    hide(app, "settings")?;
                    resume_navigation(app, "settings")
                })?;
                std::thread::sleep(Duration::from_millis(150));
                wait_visible("settings", true)?;
                wait_view_dom(
                    app,
                    "settings",
                    "return {ready:!!document.querySelector('.settings-content')};",
                )?;
                samples.push(
                    serde_json::json!({"action":"Rapid reopen survives async Settings destroy"}),
                );
                // Rapid Stage-1 storage deep-link: tray Storage click right after hide("settings") lands on Storage page.
                on_main(app, |app| {
                    hide(app, "settings")?;
                    crate::tray_menu::open_storage_settings(app)
                })?;
                std::thread::sleep(Duration::from_millis(150));
                wait_visible("settings", true)?;
                wait_view_dom(
                    app,
                    "settings",
                    r#"const active=document.querySelector('.settings-sidebar nav button[aria-current="page"]')?.textContent?.trim()??'';return {ready:active==='Storage'||active==='存储',active};"#,
                )?;
                samples.push(serde_json::json!({"action":"Rapid Storage settings open during teardown lands on Storage"}));
                press("settings", 13, "w")?;
                wait_visible("settings", false)?;
                on_main(app, |app| resume_navigation(app, "translation"))?;
            }
            press("translation", 13, "w")?;
            if target == "clipboard" {
                wait_motion(app)?;
                wait_visible("translation", true)?;
                post_records_key(app, 53, 0, "\u{1b}", "\u{1b}", false)?;
                wait_visible("translation", false)?;
                samples.push(
                    serde_json::json!({"action":"Command-W blocked; Escape hides Clipboard"}),
                );
            } else {
                wait_visible("translation", false)?;
                samples
                    .push(serde_json::json!({"action":"Command-W hides standalone Translation"}));
            }
        }

        Ok(())
    })();
    DomCase {
        name: "record previews and macOS window shortcuts",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

/// The real pointer rests on one record while the keyboard moves to another; each view keeps one action strip.
fn run_records_pointer(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests"
            || app.get_window("translation").is_some()
        {
            return Err("records-pointer requires a fresh isolated host process".into());
        }
        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        for index in 0..3 {
            let text = format!("Synthetic pointer record {index}");
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("pointer-record-{index}"),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
                text,
                // Distinct times keep the list order: equal times reorder when the list refreshes.
                date: format!("2099-01-0{}T00:00:00Z", 3 - index),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })?;
        }
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        {
            let state = app.state::<AppState>();
            let mut regions = state.windows.lock().unwrap();
            regions.dismiss();
            regions.sync_records_session();
        }
        // The pointer belongs to the person at the machine. It goes back only while it still rests where the
        // case put it: one moved since is in use.
        let placed = Placed::default();
        let pointer = crate::platform::test_pointer_location()?;
        let outcome = (|| {
            records_mode(app, "clipboard")?;
            records_pointer_view(app, "clipboard", ".clipboard-panel", &mut samples, &placed)
        })();
        let placed = *placed.lock().unwrap();
        match (outcome, return_pointer(pointer, placed)) {
            (Ok(()), Ok(PointerReturn::PutBack | PointerReturn::NeverPlaced)) => Ok(()),
            (Ok(()), Ok(PointerReturn::InUse)) => {
                samples.push(serde_json::json!({
                    "phase": "pointer not put back",
                    "reason": "it was moved after the case put it",
                }));
                Ok(())
            }
            (Err(error), Ok(PointerReturn::InUse)) => Err(format!(
                "{error}; the pointer was moved after the case put it, so it was left where it is"
            )),
            (outcome, returned) => outcome.and(returned).map(|_| ()),
        }
    })();
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    DomCase {
        name: "record pointer and keyboard action strip",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn records_pointer_view(
    app: &AppHandle,
    view: &'static str,
    panel: &'static str,
    samples: &mut Vec<serde_json::Value>,
    placed: &Placed,
) -> Result<(), String> {
    const STATE: &str = r#"
const rows=[...p.querySelectorAll('.history-row:not([hidden])')];
const headerless=rows.every(row=>!row.querySelector('.history-row-heading')&&!row.querySelector('.history-row-actions')&&!row.querySelector('time'));
const hovered=rows.filter(row=>row.matches(':hover')).map(row=>row.dataset.recordId);
const target=[...p.querySelectorAll('[data-record-target]')].map(row=>row.dataset.recordId);
const focus=document.activeElement?.closest('.history-row')?.dataset.recordId??null;
const focusReady=p.hasAttribute('data-focus-ready');
const state={focusReady,headerless,order:rows.map(row=>row.dataset.recordId),target,hovered,focus};
"#;
    let mut read = |phase: &str, ready: &str| -> Result<serde_json::Value, String> {
        let script = format!(
            "const p=document.querySelector('{panel}');{STATE}return {{...state,ready:rows.length>=3&&({ready})}};"
        );
        let mut state = wait_records(app, &script)?;
        if let Some(object) = state.as_object_mut() {
            object.remove("ready");
            object.insert("view".into(), view.into());
            object.insert("phase".into(), phase.into());
        }
        samples.push(state.clone());
        Ok(state)
    };
    let require = |condition: bool, state: &serde_json::Value, message: &str| {
        condition
            .then_some(())
            .ok_or_else(|| format!("{message}: {state}"))
    };
    // Park the pointer off the records first, so the move onto a record is a real one.
    let parked = move_pointer_to(
        app,
        &format!("document.querySelector('{panel} .history-search input')"),
        placed,
    )?;
    read(
        "pointer leaves the records",
        "hovered.length===0&&headerless",
    )?;
    require_pointer_at(parked)?;
    let resting = move_pointer_to(
        app,
        &format!("document.querySelectorAll('{panel} .history-row:not([hidden])')[1]"),
        placed,
    )?;
    let state = read(
        "pointer rests on the second record",
        "hovered.length===1&&headerless&&focusReady",
    )?;
    require_pointer_at(resting)?;
    require(
        state["focus"].is_null(),
        &state,
        "hover must leave the focus in the search field",
    )?;
    let state = read(
        "the record under the pointer takes the target",
        "hovered.length===1&&target.length===1&&target[0]===hovered[0]",
    )?;
    require_pointer_at(resting)?;
    let rested = state["hovered"].clone();
    post_records_key(app, 125, 0, "\u{f701}", "\u{f701}", false)?;
    read(
        "ArrowDown moves from search to the record under the pointer",
        "focus!==null&&focus===hovered[0]&&target.length===1&&target[0]===focus",
    )?;
    require_pointer_at(resting)?;
    post_records_key(app, 125, 0, "\u{f701}", "\u{f701}", false)?;
    let state = read(
        "ArrowDown moves to the next record while the pointer rests",
        "focus!==null&&focus!==hovered[0]&&target.length===1&&target[0]===focus",
    )?;
    require_pointer_at(resting)?;
    require(
        state["hovered"] == rested,
        &state,
        "the pointer must still rest on the previous record",
    )?;
    post_records_key(app, 126, 0, "\u{f700}", "\u{f700}", false)?;
    let state = read(
        "ArrowUp returns to the record under the pointer",
        "focus!==null&&focus===hovered[0]&&target.length===1&&target[0]===focus",
    )?;
    require_pointer_at(resting)?;
    require(
        state["headerless"] == true,
        &state,
        "clipboard rows must stay headerless during keyboard and pointer navigation",
    )
}

fn run_records_open(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests"
            || app.get_window("translation").is_some()
        {
            return Err("records-open requires a fresh isolated host process".into());
        }
        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        for index in 0..100 {
            let text = if index == 0 {
                "Synthetic opening open-target".to_owned()
            } else {
                format!("Synthetic opening record {index}")
            };
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("open-record-{index}"),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
                text,
                date: "2099-01-01T00:00:00Z".into(),
                is_favorite: index % 4 == 0,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })?;
        }
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        {
            let state = app.state::<AppState>();
            let mut regions = state.windows.lock().unwrap();
            regions.dismiss();
            regions.sync_records_session();
        }
        let prewarm = std::env::var("NAMI_UI_TEST_OPEN_PREWARM").as_deref() == Ok("1");
        if prewarm {
            let before = records_open_runtime_state(app);
            let started = std::time::Instant::now();
            on_main(app, |app| {
                prewarm_records(app)?;
                let window = app.get_window("translation").ok_or("prewarm host")?;
                if window.is_visible().map_err(|_| "window visibility")? {
                    return Err("prewarm showed the hidden host".into());
                }
                Ok(())
            })?;
            let ready = wait_records(
                app,
                r#"const p=document.querySelector('.clipboard-panel'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]];const loaded=p?.querySelector('.history-items[data-virtualized=true]')?.dataset.loadedCount;return {ready:loaded==='100'&&rows.length>0&&rows.length<100&&p?.querySelector('.history-record-count')?.textContent==='100 records',loaded,rows:rows.length,error:p?.querySelector('[role=alert]')?.textContent};"#,
            )?;
            let after = records_open_runtime_state(app);
            if before != after
                || app
                    .get_window("translation")
                    .ok_or("prewarm host")?
                    .is_visible()
                    .map_err(|_| "window visibility")?
            {
                return Err(format!("prewarm changed visibility, regions, capture or selection: before={before}, after={after}"));
            }
            samples.push(serde_json::json!({"phase":"hidden-prewarm","elapsedMs":started.elapsed().as_secs_f64()*1000.0,"hidden":true,"runtimeUnchanged":true,"ready":ready,"functionalChecksOnly":true,"performanceGateApplied":false}));
        }
        let mut first = records_open_measurement(
            app,
            if prewarm {
                "prewarmed-first-open"
            } else {
                "cold-first-open"
            },
            false,
            OpeningFocus::Search,
        )?;
        let (first_backing, first_surfaces, first_cgimages) =
            wait_webview_backing_layers(app, "clipboard")?;
        first["prewarmed"] = prewarm.into();
        first["backingLayers"] = first_backing.into();
        first["caiosurfaceLayers"] = first_surfaces.into();
        first["cgimageLayers"] = first_cgimages.into();
        samples.push(first);
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),input=p.querySelector('.history-search input');
const rows=[...p.querySelectorAll('.history-row:not([hidden])')];
if(rows.length<2||document.activeElement!==input)return {ready:false};
const [first,second]=rows, bg=row=>getComputedStyle(row).backgroundColor, base=bg(first);
if(rows.some(row=>bg(row)!==base)||p.querySelector('[data-record-target]'))throw Error('search opening has a highlighted record');
second.dispatchEvent(new MouseEvent('mousemove',{clientX:18,clientY:60,bubbles:true}));
return {ready:true,phase:'search opening before pointer move'};
"#)?);
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];
const [first,second]=rows, bg=row=>getComputedStyle(row).backgroundColor;
return {ready:document.activeElement===p.querySelector('.history-search input')&&p.querySelector('[data-record-target]')===second&&rows.filter(row=>bg(row)!==bg(first)).length===1,phase:'one mouse target without stealing search focus'};
"#)?);
        for phase in ["immediate-reopen-1", "immediate-reopen-2"] {
            samples.push(records_open_measurement(
                app,
                phase,
                true,
                OpeningFocus::Search,
            )?);
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const p=document.querySelector('.clipboard-panel'),input=p.querySelector('.history-search input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'open-target');input.dispatchEvent(new Event('input',{bubbles:true}));return true;"#,
        )?;
        samples.push(wait_records(app,r#"const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];return {ready:rows.length===1&&rows[0].dataset.recordId==='open-record-0'&&p.querySelector('.history-search input').value==='open-target',phase:'established-search',rows:rows.length,total:p.querySelector('.history-record-count').textContent};"#)?);
        samples.push(records_open_measurement(
            app,
            "immediate-reopen-reset-filters",
            true,
            OpeningFocus::Search,
        )?);
        // The product default: a reopened panel enters on the first record and reaches search from it.
        samples.push(records_open_measurement(
            app,
            "reopen-first-record-open",
            true,
            OpeningFocus::FirstRecord,
        )?);
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];
if(document.activeElement!==rows[0].querySelector('.history-row-select'))return {ready:false};
const targets=[...p.querySelectorAll('[data-record-target]')].map(row=>row.dataset.recordId);
if(targets.length!==1||targets[0]!==rows[0].dataset.recordId)throw Error('first-record opening target mismatch: '+JSON.stringify(targets));
return {ready:true,phase:'default opening focuses the first record',record:rows[0].dataset.recordId};
"#)?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__recordsNavigationKey=null;
window.addEventListener('keydown',event=>{
  if(event.key==='Tab'||event.key==='F10') window.__recordsNavigationKey={key:event.key,shift:event.shiftKey,trusted:event.isTrusted,blocked:event.defaultPrevented};
});return true;
"#,
        )?;
        post_records_key(app, 48, 0, "\t", "\t", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),first=p.querySelector('.history-row:not([hidden]) .history-row-select'),k=window.__recordsNavigationKey;
return {ready:document.hasFocus()&&k?.key==='Tab'&&!k.shift&&k.trusted&&!k.blocked&&document.activeElement!==first&&p.contains(document.activeElement)&&p.querySelector('.history-filter-trigger')?.dataset.filter==='all',phase:'Native Tab moves focus out of first row without switching category'};
"#)?);
        post_records_key(app, 48, 1 << 17, "\u{19}", "\t", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),first=p.querySelector('.history-row:not([hidden]) .history-row-select'),k=window.__recordsNavigationKey;
return {ready:document.hasFocus()&&k?.key==='Tab'&&k.shift&&k.trusted&&!k.blocked&&document.activeElement===first,phase:'Native Shift-Tab returns focus to the active record'};
"#)?);
        post_records_key(app, 125, 0, "\u{f701}", "\u{f701}", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];
return {ready:rows.length>1&&document.activeElement===rows[1].querySelector('.history-row-select')&&rows[1].hasAttribute('data-record-target'),phase:'ArrowDown after Tab round-trip advances exactly one record'};
"#)?);
        post_records_key(app, 109, 1 << 17, "\u{f70d}", "\u{f70d}", false)?;
        samples.push(wait_records(app, r#"
const rows=[...document.querySelectorAll('.clipboard-panel .history-row:not([hidden])')],k=window.__recordsNavigationKey;
return {ready:k?.key==='F10'&&k.shift&&k.trusted&&k.blocked&&document.activeElement===rows[1]?.querySelector('.history-row-select')&&!document.querySelector('.clipboard-context-menu'),phase:'Unbound native Shift-F10 does not open the row menu'};
"#)?);
        post_records_key(app, 126, 0, "\u{f700}", "\u{f700}", false)?;
        samples.push(wait_records(app, r#"
const first=document.querySelector('.clipboard-panel .history-row:not([hidden]) .history-row-select');
return {ready:document.activeElement===first,phase:'ArrowUp returns to the previous record'};
"#)?);
        post_records_key(app, 126, 0, "\u{f700}", "\u{f700}", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel');
return {ready:document.hasFocus()&&document.activeElement===p.querySelector('.history-search input'),phase:'ArrowUp moves from the first record to search'};
"#)?);
        post_records_key(app, 125, 0, "\u{f701}", "\u{f701}", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];
return {ready:document.hasFocus()&&document.activeElement===rows[0].querySelector('.history-row-select'),phase:'ArrowDown returns from search to the first record'};
"#)?);
        post_records_key(app, 3, 1 << 20, "f", "f", false)?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel');
return {ready:document.hasFocus()&&document.activeElement===p.querySelector('.history-search input'),phase:'Command-F moves from the first record to search'};
"#)?);
        Ok(())
    })();
    let _ = on_main(app, |_| {
        crate::platform::test_set_app_appearance(None);
        crate::platform::hide_enlarged_qr();
        Ok(())
    });
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    DomCase {
        name: "records open and reopen readiness",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

struct CrossAppFixture {
    app: AppHandle,
    bundle: std::path::PathBuf,
    report: std::path::PathBuf,
    next_line: std::cell::Cell<usize>,
    pid: u32,
}

impl Drop for CrossAppFixture {
    fn drop(&mut self) {
        let bundle = self.bundle.clone();
        let _ = on_main(&self.app, move |_| {
            crate::platform::test_close_fixture(&bundle);
            Ok(())
        });
    }
}

impl CrossAppFixture {
    fn start(app: &AppHandle, executable: &std::path::Path, mode: &str) -> Result<Self, String> {
        let bundle = executable
            .ancestors()
            .nth(3)
            .ok_or("missing fixture bundle")?
            .to_owned();
        let report = bundle.with_file_name(format!("fixture-{mode}-{}.log", uuid::Uuid::new_v4()));
        std::fs::File::create_new(&report).map_err(|error| error.to_string())?;
        let mut fixture = Self {
            app: app.clone(),
            bundle,
            report,
            next_line: std::cell::Cell::new(0),
            pid: 0,
        };
        // LaunchServices assigns the launch identity that production target checks require.
        let status = std::process::Command::new("/usr/bin/open")
            .args(["-n", "--stdout"])
            .arg(&fixture.report)
            .arg(&fixture.bundle)
            .args(["--args", "--smoke", mode])
            .status()
            .map_err(|error| error.to_string())?;
        if !status.success() {
            return Err("LaunchServices could not open the synthetic target".into());
        }
        fixture.pid = fixture
            .wait_event()?
            .strip_prefix("READY ")
            .and_then(|pid| pid.parse().ok())
            .filter(|pid| *pid > 0)
            .ok_or("invalid synthetic READY marker")?;
        Ok(fixture)
    }

    fn next_event(&self) -> Result<Option<String>, String> {
        let data = std::fs::read_to_string(&self.report).map_err(|error| error.to_string())?;
        let line = data
            .split_inclusive('\n')
            .nth(self.next_line.get())
            .and_then(|line| line.strip_suffix('\n'));
        if line.is_some() {
            self.next_line.set(self.next_line.get() + 1);
        }
        Ok(line.map(str::to_owned))
    }

    fn wait_event(&self) -> Result<String, String> {
        for _ in 0..200 {
            if let Some(event) = self.next_event()? {
                return Ok(event);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("timed out waiting for synthetic target response".into())
    }

    fn expect(&self, expected: &str) -> Result<(), String> {
        if self.wait_event()? == expected {
            Ok(())
        } else {
            Err(format!("synthetic target did not report {expected}"))
        }
    }

    fn focused(&self, app: &AppHandle) -> Result<crate::platform::Target, String> {
        let pid = self.pid;
        let bundle = self.bundle.clone();
        let target = on_main(app, move |_| {
            crate::platform::test_activate_fixture(pid, &bundle).map_err(str::to_owned)
        })?;
        for _ in 0..100 {
            if on_main(app, move |_| Ok(crate::platform::target_focused(target)))? {
                return Ok(target);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err("the synthetic target never became frontmost; no keys sent".into())
    }
}

fn run_cross_app(app: &AppHandle) -> DomCase {
    const TEXT: &str = "NAMI synthetic selection";
    const MARKER: &str = "NAMI synthetic clipboard baseline";
    let mut samples = Vec::new();
    let result = (|| {
        let mode = std::env::var("NAMI_UI_TEST_CROSS_APP").unwrap_or_default();
        let expected_identity = if mode == "denied-fresh" {
            "dev.local.nami.ui-tests.denial"
        } else {
            "dev.local.nami.ui-tests"
        };
        if app.config().identifier != expected_identity {
            return Err("cross-app smoke needs the matching isolated Nami identity".into());
        }
        if !matches!(
            mode.as_str(),
            "selection" | "full" | "denied" | "denied-fresh"
        ) {
            return Err("set NAMI_UI_TEST_CROSS_APP=selection, full (dedicated test session only), denied, or denied-fresh".into());
        }
        let denied = matches!(mode.as_str(), "denied" | "denied-fresh");
        let path =
            std::env::var_os("NAMI_UI_TEST_FIXTURE").ok_or("missing synthetic target bundle")?;
        let path = std::path::Path::new(&path);
        if !path.ends_with("Nami Cross-App Fixture.app/Contents/MacOS/cross-app-fixture") {
            return Err("invalid synthetic target bundle path".into());
        }
        let trusted = on_main(app, |_| Ok(crate::platform::accessibility()))?;
        if trusted == denied {
            return Err("isolated Nami's current Accessibility permission does not match the requested mode; permission is changed only by the user".into());
        }
        let buffer = |text: &'static str| {
            on_main(app, move |app| {
                let version = crate::platform::write_text(text).map_err(|(code, _)| code)?;
                app.state::<AppState>()
                    .clipboard_version
                    .store(version, Ordering::SeqCst);
                Ok(version)
            })
        };
        let is_buffer = |text: &'static str| {
            on_main(app, move |_| {
                Ok(crate::platform::test_selection_buffer_text().as_deref() == Some(text))
            })
        };
        let mut previous = None;
        let fixture_modes: &[&str] = if trusted {
            &["ax", "manual-ax", "copy", "copy-delayed", "empty"]
        } else {
            &["ax"]
        };
        let expect_event = |fixture: &CrossAppFixture, expected: &str| -> Result<(), String> {
            for _ in 0..120 {
                if let Some(event) = fixture.next_event()? {
                    if event == expected {
                        return Ok(());
                    }
                    if event == "AX ENABLED" {
                        continue;
                    }
                    return Err(format!("unexpected synthetic target event: {event}"));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(format!("timed out waiting for {expected}"))
        };
        let expect_no_copy = |fixture: &CrossAppFixture| -> Result<(), String> {
            for _ in 0..12 {
                if let Some(event) = fixture.next_event()? {
                    if event.starts_with("COPY ") || event.starts_with("PASTE ") {
                        return Err(format!("unexpected synthetic clipboard action: {event}"));
                    }
                    if event != "AX ENABLED" {
                        return Err(format!("unexpected synthetic target event: {event}"));
                    }
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Ok(())
        };
        for &fixture_mode in fixture_modes {
            if app.get_window("translation").is_some() {
                on_main(app, |app| crate::windows::hide(app, "translation"))?;
                wait_motion(app)?;
            }
            let version = buffer(MARKER)?;
            crate::platform::test_set_last_foreign(None);
            let fixture = CrossAppFixture::start(app, path, fixture_mode)?;
            let target = fixture.focused(app)?;
            let mut tracked = false;
            for _ in 0..40 {
                if crate::platform::test_last_foreign().map(|target| target.pid())
                    == Some(fixture.pid as i32)
                {
                    tracked = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if !tracked {
                return Err("the frontmost activation tracker missed the synthetic target".into());
            }
            // Regression: a previous shortcut target must not outrank the
            // application that is frontmost when this shortcut fires. The
            // stale entry is a live process, so it survives liveness checks.
            if let Some(stale) = crate::platform::test_self_target() {
                crate::platform::test_set_last_foreign(Some(stale));
                let captured = [
                    crate::platform::capture_target(),
                    crate::platform::capture_selection_target(),
                ];
                crate::platform::test_set_last_foreign(None);
                if captured
                    .into_iter()
                    .any(|target| target.map(|target| target.pid()) != Some(fixture.pid as i32))
                {
                    return Err(format!(
                        "target resolution ignored the frontmost synthetic {fixture_mode} target"
                    ));
                }
            }
            let expected = if trusted && fixture_mode != "empty" {
                TEXT
            } else {
                ""
            };
            if trusted {
                let direct = crate::platform::selected_text(Some(target));
                let matches = match fixture_mode {
                    "ax" => direct.as_deref() == Ok(TEXT),
                    "empty" => direct.as_deref() == Ok(""),
                    _ => {
                        direct.as_deref() == Ok("")
                            || matches!(
                                direct,
                                Err("selection_unavailable" | "selection_focus_unavailable")
                            )
                    }
                };
                if !matches {
                    return Err(format!(
                        "unexpected AX status from synthetic {fixture_mode} target: {:?}",
                        direct.as_ref().map(|_| "text")
                    ));
                }
            }
            let start = std::time::Instant::now();
            on_main(app, move |app| {
                crate::selection::test_summon_from(app, Some(target), true)
            })?;
            if matches!(fixture_mode, "copy" | "copy-delayed") {
                expect_event(&fixture, &format!("COPY {TEXT}")).map_err(|error| {
                    let running = app
                        .state::<AppState>()
                        .selection_busy
                        .load(Ordering::SeqCst);
                    format!("{error}; selection still running: {running}")
                })?;
            } else if fixture_mode == "manual-ax" {
                expect_event(&fixture, "AX ENABLED")?;
            }
            wait_dom(
                app,
                &format!(
                    r#"
const input=document.querySelector('.source-input'),alert=document.querySelector('.translation-status [role=alert]');
return {{ready:input?.value==={expected:?}&&!input.closest('[inert]')&&({trusted}||alert?.textContent.includes('Accessibility')),hasInput:!!input,sourceMatches:input?.value==={expected:?},inert:!!input?.closest('[inert]'),alert:alert?.textContent}};
"#
                ),
            )?;
            let elapsed = start.elapsed().as_millis();
            if !matches!(fixture_mode, "copy" | "copy-delayed") {
                expect_no_copy(&fixture)?;
            }
            if !is_buffer(MARKER)? {
                return Err(
                    "selection changed the isolated baseline instead of preserving it".into(),
                );
            }
            if (!matches!(fixture_mode, "copy" | "copy-delayed") && trusted)
                && on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
            {
                return Err(
                    "selection changed the isolated baseline instead of preserving it".into(),
                );
            }
            samples.push(serde_json::json!({"process":fixture_mode,"axAuthorized":trusted,"clipboardPreserved":true,"copyReceived":matches!(fixture_mode, "copy" | "copy-delayed"),"elapsedMs":elapsed}));
            previous = Some(target);
        }
        if trusted {
            const EXCLUDED: &str = "dev.local.nami.cross-app-fixture";
            let fixture = CrossAppFixture::start(app, path, "copy")?;
            let target = fixture.focused(app)?;
            on_main(app, move |_| {
                Ok(crate::platform::test_copy_from_fixture(target)?)
            })?;
            fixture.expect(&format!("COPY {TEXT}"))?;
            on_main(app, |app| {
                crate::windows::resume_navigation(app, "clipboard")
            })?;
            let host = crate::platform::test_self_target().ok_or("isolated host identity")?;
            for _ in 0..50 {
                if on_main(app, move |_| Ok(crate::platform::target_focused(host)))? {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            on_main(app, move |_| {
                if !crate::platform::target_focused(host) {
                    return Err("isolated host did not take focus from excluded fixture".into());
                }
                if crate::platform::read_clipboard(|bundle| bundle == EXCLUDED)?.is_some() {
                    return Err(
                        "unmarked copy from the excluded fixture was accepted after switching apps"
                            .into(),
                    );
                }
                let allowed =
                    crate::platform::read_clipboard(|_| false)?.ok_or("missing control copy")?;
                if allowed.source_app.is_some()
                    || allowed.payload != crate::platform::ClipboardPayload::Text(TEXT.into())
                {
                    return Err("ambiguous control copy was lost or assigned a source".into());
                }
                crate::platform::write_text(MARKER).map_err(|(code, _)| code)?;
                let fresh = crate::platform::read_clipboard(|bundle| bundle == EXCLUDED)?;
                if fresh.map(|capture| capture.payload)
                    != Some(crate::platform::ClipboardPayload::Text(MARKER.into()))
                {
                    return Err("old exclusion suppressed the next clipboard version".into());
                }
                Ok(())
            })?;
            samples.push(serde_json::json!({"excludedCopyAfterFocusSwitchRejected":true,"ambiguousAllowedCopyUnlabelled":true,"freshCopyAllowed":true}));
        }
        let previous = previous.ok_or("no synthetic target ran")?;
        for _ in 0..100 {
            if !on_main(app, move |_| Ok(crate::platform::target_alive(previous)))? {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if on_main(app, move |_| Ok(crate::platform::target_alive(previous)))? {
            return Err("synthetic target did not terminate".into());
        }
        {
            let state = app.state::<AppState>();
            state
                .database
                .lock()
                .unwrap()
                .as_mut()
                .ok_or("test database")?
                .clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "cross-app-paste".into(),
                    kind: "text".into(),
                    text: TEXT.into(),
                    date: "2099-01-01T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "cross-app-paste".into(),
                })?;
        }
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        let paste = || -> Result<serde_json::Value, String> {
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
window.__fixturePaste=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'cross-app-paste',action:'paste'})
    .then(value=>window.__fixturePaste=value,error=>window.__fixturePaste={error:String(error)});
return true;
"#,
            )?;
            wait_records(
                app,
                "return {ready:!!window.__fixturePaste,...window.__fixturePaste};",
            )
        };
        let fixture = CrossAppFixture::start(app, path, "paste")?;
        let target = fixture.focused(app)?;
        if trusted {
            // A stale version guarantees this preflight can never dispatch a key, even if focus races.
            let old_version = buffer(MARKER)?;
            let current = buffer("NAMI synthetic replacement copy")?;
            if current == old_version {
                return Err("isolated clipboard version did not advance".into());
            }
            let changed = on_main(app, move |_| {
                Ok(crate::platform::paste_keys_down(target, old_version))
            })?;
            if changed != Err("clipboard_changed") || !is_buffer("NAMI synthetic replacement copy")?
            {
                return Err("paste preflight accepted an overwritten clipboard".into());
            }
            on_main(app, |app| {
                crate::windows::resume_navigation(app, "clipboard")
            })?;
            for _ in 0..50 {
                if on_main(app, move |_| Ok(!crate::platform::target_focused(target)))? {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let lost = on_main(app, move |_| {
                if !crate::platform::target_alive(target) {
                    return Err("live focus test target terminated".into());
                }
                Ok(crate::platform::paste_keys_down(target, old_version))
            })?;
            if lost != Err("target_unavailable") || fixture.next_event()?.is_some() {
                return Err(
                    "paste preflight did not reject a live target after focus moved".into(),
                );
            }
            samples.push(serde_json::json!({"changedVersionRejected":true,"liveUnfocusedTargetRejected":true}));
        }
        if denied || mode == "full" {
            *app.state::<AppState>().target.lock().unwrap() = Some(target);
            let result = paste()?;
            if mode == "full" {
                fixture.expect(&format!("PASTE [{TEXT}]"))?;
                if result["status"] != "dispatched" {
                    return Err(format!(
                        "paste was received but host reported failure: {result}"
                    ));
                }
                const SECOND_TEXT: &str = "NAMI pinned sequential paste two";
                {
                    let state = app.state::<AppState>();
                    state
                        .database
                        .lock()
                        .unwrap()
                        .as_mut()
                        .ok_or("test database")?
                        .clipboard_insert(&nami::clipboard::ClipboardRecord {
                            id: "cross-app-paste-two".into(),
                            kind: "text".into(),
                            text: SECOND_TEXT.into(),
                            date: "2099-01-01T00:00:01Z".into(),
                            is_favorite: false,
                            is_pinned: false,
                            source_app: None,
                            image_path: None,
                            fingerprint: "cross-app-paste-two".into(),
                        })?;
                }
                crate::clipboard_runtime::changed(app)?;
                on_main(app, move |app| {
                    {
                        let state = app.state::<AppState>();
                        let mut regions = state.windows.lock().unwrap();
                        regions.clipboard_pinned = true;
                    }
                    crate::windows::resume_navigation(app, "clipboard")?;
                    *app.state::<AppState>().target.lock().unwrap() = Some(target);
                    Ok(())
                })?;
                evaluate_view_dom(
                    app,
                    "clipboard",
                    r#"
window.__fixturePasteTwo=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'cross-app-paste-two',action:'paste'})
    .then(value=>window.__fixturePasteTwo=value,error=>window.__fixturePasteTwo={error:String(error)});
return true;
"#,
                )?;
                let second = wait_records(
                    app,
                    "return {ready:!!window.__fixturePasteTwo,...window.__fixturePasteTwo};",
                )?;
                fixture.expect(&format!("PASTE [{TEXT}{SECOND_TEXT}]"))?;
                if second["status"] != "dispatched" {
                    return Err(format!(
                        "pinned sequential paste reported failure: {second}"
                    ));
                }
                let mut returned_focus = false;
                for _ in 0..40 {
                    if on_main(app, |app| Ok(crate::windows::clipboard_has_focus(app)))? {
                        returned_focus = true;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                if !returned_focus {
                    return Err(
                        "pinned clipboard panel did not reclaim focus after sequential paste"
                            .into(),
                    );
                }
                on_main(app, |app| {
                    let state = app.state::<AppState>();
                    let mut regions = state.windows.lock().unwrap();
                    regions.clipboard_pinned = false;
                    Ok(())
                })?;
                samples.push(serde_json::json!({"actualExternalPasteReceived":true,"pinnedSequentialPasteReceived":true,"pinnedFocusReturned":true}));
            } else {
                if result["code"] != "permission_required"
                    || result["copyStatus"] != "not_written"
                    || fixture.next_event()?.is_some()
                {
                    return Err(format!(
                        "permission denial did not protect target: {result}"
                    ));
                }
                samples
                    .push(serde_json::json!({"pastePermissionDenied":true,"noPasteReceived":true,"freshIdentity":mode=="denied-fresh"}));
            }
        }
        if trusted {
            *app.state::<AppState>().target.lock().unwrap() = Some(previous);
            let version_before = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
            let result = paste()?;
            let version_after = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
            if result["code"] != "target_unavailable"
                || result["copyStatus"] != "not_written"
                || version_after != version_before
                || fixture.next_event()?.is_some()
            {
                return Err(format!("dead target protection failed: {result}"));
            }
            wait_records(
                app,
                "return {ready:!document.querySelector('.record-feedback')};",
            )?;
            samples.push(
                serde_json::json!({"exitedPasteTargetRejected":true,"manualPasteHintHidden":true}),
            );
        }
        Ok(())
    })();
    DomCase {
        name: "cross-process selection and clipboard safety",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_selection_open(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let result = (|| {
        on_main(app, |_| crate::platform::test_selection_clipboard())?;
        if app.config().identifier != "dev.local.nami.ui-tests"
            || app.get_window("translation").is_some()
        {
            return Err("selection-open requires a fresh isolated host process".into());
        }
        let clipboard_version = app
            .state::<AppState>()
            .clipboard_version
            .load(Ordering::SeqCst);
        on_main(app, |app| {
            {
                let state = app.state::<AppState>();
                let mut regions = state.windows.lock().unwrap();
                regions.dismiss();
                regions.sync_records_session();
            }
            prewarm_records(app)
        })?;
        wait_dom(
            app,
            r#"const input=document.querySelector('.source-input'),connected=document.documentElement.dataset.nativeHistory==='true';if(input&&connected&&!window.__selectionInitialProbe){window.__selectionInitialProbe={done:false};(async()=>{try{const context=await window.__TAURI_INTERNALS__.invoke('selection_take');await window.__TAURI_INTERNALS__.invoke('selection_present',{presentationId:0});await window.__TAURI_INTERNALS__.invoke('translation_cancel');window.__selectionInitialProbe={done:true,empty:context===null};}catch(error){window.__selectionInitialProbe={done:true,error:String(error)};}})();}return {ready:!!input&&connected&&window.__selectionInitialProbe?.done&&window.__selectionInitialProbe.empty,probe:window.__selectionInitialProbe,input:!!input,connected};"#,
        )?;
        if app
            .get_window("translation")
            .ok_or("prewarm host")?
            .is_visible()
            .map_err(|_| "window visibility")?
        {
            return Err("selection prewarm showed the host".into());
        }
        for (index, phase) in [
            "selection-first-open",
            "selection-reopen-clear-draft",
            "selection-reopen-empty",
        ]
        .into_iter()
        .enumerate()
        {
            let handoff = if index > 0 {
                if index == 1 {
                    evaluate_dom(
                        app,
                        r#"const input=document.querySelector('.source-input');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,'Synthetic stale draft');input.dispatchEvent(new Event('input',{bubbles:true}));return true;"#,
                    )?;
                    wait_dom(
                        app,
                        r#"const input=document.querySelector('.source-input');return {ready:input?.value==='Synthetic stale draft',draft:input?.value};"#,
                    )?;
                }
                Some(records_hide_handoff(app)?)
            } else {
                None
            };
            evaluate_dom(
                app,
                r#"window.__selectionOpenProbe={presented:false,scheduled:false,staleOnFocus:false};window.addEventListener('focus',()=>{window.__selectionOpenProbe.staleOnFocus=!!document.querySelector('.source-input')?.value;},{once:true});window.__selectionOpenPanel??=document.querySelector('.translation-clip');window.__selectionOpenInput??=document.querySelector('.source-input');return true;"#,
            )?;
            let revision = app
                .state::<AppState>()
                .standalone_translation
                .revision
                .load(Ordering::SeqCst);
            let started = std::time::Instant::now();
            on_main(app, move |app| {
                activate_application();
                if index == 1 {
                    crate::selection::show_blank(app)
                } else {
                    crate::selection::test_empty_summon(app, true)
                }
            })?;
            let script = r#"
const input=document.querySelector('.source-input'),panel=document.querySelector('.translation-clip'),probe=window.__selectionOpenProbe;
const ready=!!input&&input.value===''&&panel?.getAttribute('aria-hidden')==='false'&&document.activeElement===input&&document.hasFocus()&&document.visibilityState==='visible';
if(ready&&!probe.scheduled){probe.scheduled=true;requestAnimationFrame(()=>requestAnimationFrame(()=>{if(window.__selectionOpenProbe===probe)probe.presented=true;}));}
return {ready:ready&&probe.presented,empty:input?.value==='',focused:document.activeElement===input,documentFocused:document.hasFocus(),visibility:document.visibilityState,panelShown:panel?.getAttribute('aria-hidden')==='false',samePanel:panel===window.__selectionOpenPanel,sameInput:input===window.__selectionOpenInput,staleOnFocus:probe.staleOnFocus,emptyStateVisible:!!document.querySelector('.translation-empty'),emptyResults:[...document.querySelectorAll('.translation-result-preview')].every(n=>!n.textContent),presented:probe.presented,error:document.querySelector('[role=alert]')?.textContent};
"#;
            let mut sample = wait_dom(app, script).map_err(|error| {
                format!(
                    "{phase}: {error}; native={:?}",
                    records_open_native_visibility(app)
                )
            })?;
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.standalone_translation_visible
                || windows.clipboard_visible
                || state.selection_busy.load(Ordering::SeqCst)
                || state.selection.lock().unwrap().is_some()
                || state.selection_presentation.lock().unwrap().is_some()
                || state.standalone_translation.revision.load(Ordering::SeqCst) <= revision
                || state.clipboard_version.load(Ordering::SeqCst) != clipboard_version
                || sample["samePanel"] != true
                || sample["sameInput"] != true
                || sample["staleOnFocus"] != false
                || sample["emptyStateVisible"] != true
                || sample["emptyResults"] != true
            {
                return Err(format!(
                    "selection-open did not finish blank summon: {sample}"
                ));
            }
            drop(windows);
            let visible = app
                .get_window("translation")
                .ok_or("selection host")?
                .is_visible()
                .map_err(|_| "window visibility")?;
            if !visible {
                return Err("selection-open host remained hidden".into());
            }
            sample["phase"] = phase.into();
            sample["elapsedMs"] = serde_json::json!(started.elapsed().as_secs_f64() * 1000.0);
            sample["functionalChecksOnly"] = true.into();
            sample["performanceGateApplied"] = false.into();
            sample["nativeVisible"] = true.into();
            sample["clipboardVersionUnchanged"] = true.into();
            if index == 0 {
                sample["isolatedAccessibilityGranted"] =
                    on_main(app, |_| Ok(crate::platform::accessibility()))?.into();
            }
            if let Some(handoff) = handoff {
                sample["hideHandoff"] = handoff;
            }
            samples.push(sample);
        }
        let state = app.state::<AppState>();
        let before = state.standalone_translation.revision.load(Ordering::SeqCst);
        on_main(app, |app| crate::selection::test_empty_summon(app, false))?;
        for _ in 0..100 {
            if !state.selection_busy.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if state.selection_busy.load(Ordering::SeqCst)
            || state.standalone_translation.revision.load(Ordering::SeqCst) != before
            || state.selection.lock().unwrap().is_some()
        {
            return Err("selection-only shortcut without text interrupted a translation".into());
        }
        samples.push(serde_json::json!({"phase":"selection-only-empty-preserves-translation"}));
        Ok(())
    })();
    DomCase {
        name: "selection empty summon and clipboard protection",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn clipboard_text_fixture(text: bool) -> Result<Vec<u8>, String> {
    clipboard_text_image(640.0, 160.0, text.then_some("HELLO NAMI"), None)
}

fn clipboard_text_image(
    width: f64,
    height: f64,
    text: Option<&str>,
    stamp: Option<&str>,
) -> Result<Vec<u8>, String> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{ns_string, NSData, NSPoint, NSRect, NSSize, NSString};
    unsafe {
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let image: *mut AnyObject = msg_send![image, initWithSize: NSSize::new(width,height)];
        let image = Retained::from_raw(image).ok_or("synthetic image allocation")?;
        let _: () = msg_send![&*image, lockFocus];
        let white: Retained<AnyObject> = msg_send![class!(NSColor), whiteColor];
        let _: () = msg_send![&*white, setFill];
        let _: () = msg_send![class!(NSBezierPath), fillRect: NSRect::new(NSPoint::new(0.0,0.0),NSSize::new(width,height))];
        if let Some(text) = text {
            let attributes: Retained<AnyObject> =
                msg_send![class!(NSMutableDictionary), dictionary];
            let font: Retained<AnyObject> = msg_send![class!(NSFont), boldSystemFontOfSize: 48f64];
            let color: Retained<AnyObject> = msg_send![class!(NSColor), blackColor];
            let _: () = msg_send![&*attributes, setObject: &*font, forKey: ns_string!("NSFont")];
            let _: () = msg_send![&*attributes, setObject: &*color, forKey: ns_string!("NSColor")];
            let label = NSString::from_str(text);
            let _: () = msg_send![&*label, drawAtPoint: NSPoint::new(48.0,48.0), withAttributes: &*attributes];
            if let Some(stamp) = stamp {
                let stamp = NSString::from_str(stamp);
                let _: () = msg_send![&*stamp, drawAtPoint: NSPoint::new(48.0,125.0), withAttributes: &*attributes];
            }
        }
        let _: () = msg_send![&*image, unlockFocus];
        let tiff: Retained<NSData> = msg_send![&*image, TIFFRepresentation];
        let bitmap: Retained<AnyObject> =
            msg_send![class!(NSBitmapImageRep), imageRepWithData: &*tiff];
        let properties: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let png: Retained<NSData> =
            msg_send![&*bitmap, representationUsingType: 4usize, properties: &*properties];
        Ok(png.to_vec())
    }
}

// The probe uses the same named pasteboard and production capture loop as the OCR case.
fn run_clipboard_capture_burst(app: &AppHandle) -> DomCase {
    use std::time::Instant;

    unsafe extern "C" {
        fn clock() -> std::ffi::c_ulong;
    }
    let mut samples = Vec::new();
    let result = (|| -> Result<(), String> {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("capture burst requires the isolated native host".into());
        }
        let baseline = std::env::var("NAMI_UI_TEST_CAPTURE_BASELINE").as_deref() == Ok("1");
        let state = app.state::<AppState>();
        *state.database.lock().unwrap() = Some(crate::database::HistoryDatabase::open(
            std::path::Path::new(":memory:"),
        )?);
        on_main(app, move |app| {
            if baseline {
                crate::clipboard_runtime::start_with_poll_interval(app, Duration::from_millis(350));
            } else {
                crate::clipboard_runtime::start(app);
            }
            app.state::<AppState>()
                .clipboard_enabled
                .store(true, Ordering::SeqCst);
            Ok(())
        })?;
        std::thread::sleep(Duration::from_millis(500));
        let started = Instant::now();
        let cpu_started = unsafe { clock() };
        std::thread::sleep(Duration::from_secs(4));
        let cpu_ms = unsafe { clock() }.saturating_sub(cpu_started) as f64 / 1000.0;
        samples.push(serde_json::json!({"phase":"idle", "baseline":baseline, "wallMs":started.elapsed().as_millis(), "processCpuMs":cpu_ms}));

        // Hold the production write gate as if A has just committed. B arrives on the
        // named pasteboard before A's retention pass, while the sampler cannot run.
        let pending_copy = format!("Synthetic pending retention {}", uuid::Uuid::new_v4());
        tauri::async_runtime::block_on(async {
            let _write = state.clipboard_writes.lock().await;
            {
                let mut guard = state.database.lock().unwrap();
                let db = guard.as_mut().ok_or("test database")?;
                db.clipboard_insert_text_copy("Synthetic old record".into())?;
                db.clipboard_insert_text_copy("Synthetic committed A".into())?;
            }
            let handled = state.clipboard_version.load(Ordering::SeqCst);
            let payload = pending_copy.clone();
            let pending_version = on_main(app, move |_| {
                crate::platform::write_text(&payload).map_err(|(code, _)| code.to_owned())
            })?;
            crate::clipboard_preferences::cleanup_locked(
                app,
                Some(nami::clipboard::HistoryPolicy {
                    limit: 1,
                    ..Default::default()
                }),
                0,
                false,
                None,
                false,
            )
            .await?;
            let survivors = state
                .database
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("test database")?
                .clipboard_page("", false, None, 10)?;
            if survivors.total_records != 1
                || pending_version == handled
                || state.clipboard_version.load(Ordering::SeqCst) != handled
            {
                return Err::<(), String>(
                    "retention acknowledged an uncaptured pasteboard change".into(),
                );
            }
            Ok(())
        })?;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let page = state
                .database
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("test database")?
                .clipboard_page("", false, None, 10)?;
            if page
                .records
                .iter()
                .filter(|r| r.text == pending_copy)
                .count()
                == 1
            {
                break;
            }
            if Instant::now() >= deadline {
                return Err("copy arriving during retention never became queryable".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        samples.push(serde_json::json!({"phase":"retention-pending-copy", "captured":1}));

        let nonce = uuid::Uuid::new_v4();
        let mut observed = std::collections::HashMap::new();
        let observe =
            |observed: &mut std::collections::HashMap<String, Instant>| -> Result<(), String> {
                let database = state.database.lock().unwrap();
                let page = database
                    .as_ref()
                    .ok_or("test database")?
                    .clipboard_page("", false, None, 100)?;
                for record in page.records {
                    observed.entry(record.text).or_insert_with(Instant::now);
                }
                Ok(())
            };
        for (spacing, request_poll) in [(70, false), (220, false), (450, false), (70, true)] {
            let mut writes = Vec::new();
            for index in 0..10 {
                let text = format!(
                    "Synthetic capture {nonce} {spacing} {request_poll} {} {index}",
                    if index % 2 == 0 { "alpha" } else { "beta" }
                );
                let payload = text.clone();
                let started = on_main(app, move |_| {
                    crate::platform::write_text(&payload).map_err(|(code, _)| code)?;
                    Ok(Instant::now())
                })?;
                if request_poll {
                    state.capture_suspend.request_poll();
                }
                writes.push((text, started));
                let dwell = if index == 9 { 650 } else { spacing };
                while started.elapsed() < Duration::from_millis(dwell) {
                    observe(&mut observed)?;
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            let latencies: Vec<_> = writes
                .iter()
                .map(|(text, started)| {
                    observed
                        .get(text)
                        .map(|time| time.duration_since(*started).as_millis())
                })
                .collect();
            let captured = latencies.iter().flatten().count();
            let gaps = writes
                .windows(2)
                .map(|pair| pair[1].1.duration_since(pair[0].1).as_millis())
                .collect::<Vec<_>>();
            samples.push(serde_json::json!({"phase":"capture-to-queryable", "panelWake":request_poll, "requestedSpacingMs":spacing,"actualSpacingMs":gaps,"captured":captured,"written":writes.len(),"latencyMs":latencies}));
            if latencies.last().is_none_or(Option::is_none)
                || ((spacing == 450 || request_poll) && captured < 9)
            {
                return Err(
                    "sustained capture missed its final settled write or lost spaced copies".into(),
                );
            }
        }
        // Exercise the real multi-turn AppKit dispatch, not just the synchronous test reader.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons/icon.png");
        let paths = vec![path.to_string_lossy().into_owned(); 257];
        let files = crate::platform::ClipboardPayload::Files(paths.clone());
        let version = on_main(app, move |_| {
            crate::platform::write_clipboard(&files).map_err(|(code, _)| code.into())
        })?;
        let start = Instant::now();
        state.capture_suspend.request_poll();
        while state.clipboard_version.load(Ordering::SeqCst) != version {
            if start.elapsed() > Duration::from_secs(3) {
                return Err("file batch timed out".into());
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        let guard = state.database.lock().unwrap();
        let db = guard.as_ref().ok_or("test database")?;
        let page = db.clipboard_page_filtered("", false, Some("files"), None, 2)?;
        if page.records.len() != 1
            || db.clipboard_record(&page.records[0].id)?.text
                != serde_json::to_string(&paths).unwrap()
        {
            return Err("file batch was split or truncated".into());
        }
        samples.push(serde_json::json!({"phase":"multi-turn-files", "paths":paths.len(), "queryableMs":start.elapsed().as_millis()}));
        Ok(())
    })();
    app.state::<AppState>()
        .clipboard_enabled
        .store(false, Ordering::SeqCst);
    DomCase {
        name: "clipboard burst sampling and idle cost",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_image_index(app: &AppHandle) -> DomCase {
    use std::time::Instant;

    use crate::clipboard_text::VISION_CALLS;
    let mut samples = Vec::new();
    let mut media = Vec::new();
    let directory = std::env::temp_dir().join(format!("nami-index-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let state = app.state::<AppState>();
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        let path = directory.join("history.sqlite3");
        let database = crate::database::HistoryDatabase::open(&path)?;
        *state.database.lock().unwrap() = Some(database);
        let baseline = std::env::var("NAMI_UI_TEST_CAPTURE_BASELINE").as_deref() == Ok("1");
        on_main(app, move |app| {
            if baseline {
                crate::clipboard_runtime::start_with_poll_interval(app, Duration::from_millis(350));
            } else {
                crate::clipboard_runtime::start(app);
            }
            app.state::<AppState>()
                .clipboard_enabled
                .store(true, Ordering::SeqCst);
            Ok(())
        })?;
        let nonce = directory
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let mut expected_count = 0;
        let mut pending = Vec::new();
        let mut capture = |payload| -> Result<_, String> {
            let started = Instant::now();
            let version = on_main(app, move |_| {
                crate::platform::write_clipboard(&payload).map_err(|(code, _)| code.into())
            })?;
            expected_count += 1;
            loop {
                let observed = {
                    let locked = state.database.lock().unwrap();
                    let db = locked.as_ref().ok_or("test database")?;
                    let page = db.clipboard_page("", false, None, 1)?;
                    if page.total_records == expected_count
                        && state.clipboard_version.load(Ordering::SeqCst) == version
                    {
                        let summary = page.records.first().ok_or("missing captured image")?;
                        Some(db.clipboard_record(&summary.id)?)
                    } else {
                        None
                    }
                };
                if let Some(record) = observed {
                    if record.kind == "image" {
                        media.push(record.image_path.clone().ok_or("missing image path")?);
                    } else if record.image_path.is_some() {
                        return Err(
                            "path-only file capture must not create an image snapshot".into()
                        );
                    }
                    return Ok((record, started, version));
                }
                if started.elapsed() > Duration::from_secs(5) {
                    return Err("capture timed out".into());
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        };
        let fixture = |label: String, stamp: String| {
            on_main(app, move |_| {
                clipboard_text_image(1920.0, 1080.0, Some(&label), Some(&stamp))
            })
        };
        let mut last_version = 0;
        let inputs = (0..8)
            .map(|index| {
                let label = format!("Error E247: 海浪剪贴板自动索引测试 {index}");
                fixture(label, format!("{nonce} {index}")).map(|bytes| {
                    crate::platform::ClipboardPayload::Image {
                        bytes,
                        extension: "png".into(),
                    }
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for payload in inputs {
            let (record, started, version) = capture(payload)?;
            last_version = version;
            let capture_ms = started.elapsed().as_secs_f64() * 1000.0;
            samples.push(serde_json::json!({"phase":"capture", "ms":capture_ms}));
            // Observe each job concurrently with the next capture, not after the whole burst.
            let app = app.clone();
            pending.push(std::thread::spawn(move || -> Result<_, String> {
                loop {
                    let lock = app.state::<AppState>();
                    let db = lock.database.lock().unwrap();
                    if let Some(text) = db
                        .as_ref()
                        .ok_or("test database")?
                        .clipboard_ocr_text(&record.id)?
                    {
                        return Ok((record.id, text, started.elapsed().as_secs_f64() * 1000.0));
                    }
                    drop(db);
                    if started.elapsed() > Duration::from_secs(10) {
                        return Err("automatic OCR timed out".into());
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
            }));
        }
        let mut ids = Vec::new();
        let mut chinese_hits = 0;
        for pending in pending {
            let (id, text, ms) = pending.join().map_err(|_| "OCR observer panicked")??;
            if !text.contains("E247") || !text.contains('\n') {
                return Err("automatic OCR did not preserve fixture text".into());
            }
            chinese_hits += usize::from(text.contains("海浪"));
            ids.push(id);
            samples.push(serde_json::json!({"phase":"capture-to-searchable", "ms":ms}));
        }
        if chinese_hits != ids.len() {
            return Err(format!(
                "Vision missed the mixed Chinese fixture: {chinese_hits}/{}",
                ids.len()
            ));
        }
        let photo = directory.join("Fixture E247 海浪.png");
        let photo_bytes = fixture("Error E247: 海浪图片文件自动索引测试".into(), nonce.clone())?;
        let dimensions = crate::platform::image_dimensions(&photo_bytes)?;
        std::fs::write(&photo, &photo_bytes).map_err(|error| error.to_string())?;
        let (file, _, _) = capture(crate::platform::ClipboardPayload::Files(vec![photo
            .to_string_lossy()
            .into_owned()]))?;
        if file.kind != "files" || file.image_path.is_some() {
            return Err("local image file capture must stay path-only".into());
        }
        let blank = on_main(app, |_| clipboard_text_fixture(false))?;
        let (blank, _, version) = capture(crate::platform::ClipboardPayload::Image {
            bytes: blank,
            extension: "png".into(),
        })?;
        if tauri::async_runtime::block_on(crate::clipboard_text::has_text(app, blank.id.clone()))? {
            return Err("blank image probe unexpectedly found text".into());
        }
        let indexed_id = ids
            .first()
            .cloned()
            .ok_or("missing captured text image id")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let original = loop {
            {
                let lock = state.database.lock().unwrap();
                let db = lock.as_ref().ok_or("test database")?;
                if let (Some(text), Some(blank_text)) = (
                    db.clipboard_ocr_text(&indexed_id)?,
                    db.clipboard_ocr_text(&blank.id)?,
                ) {
                    if !blank_text.is_empty() || !text.contains("E247") {
                        return Err("unexpected OCR result".into());
                    }
                    if db.clipboard_ocr_text(&file.id)?.is_some() {
                        return Err("path-only file capture must not run automatic OCR".into());
                    }
                    break text;
                }
            }
            if Instant::now() >= deadline {
                return Err("empty OCR did not complete".into());
            }
            std::thread::sleep(Duration::from_millis(8));
        };
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
            || last_version >= version
        {
            return Err("automatic OCR modified the pasteboard".into());
        }
        state.clipboard_enabled.store(false, Ordering::SeqCst);
        {
            let mut lock = state.database.lock().unwrap();
            drop(lock.take());
            let db = crate::database::HistoryDatabase::open(&path)?;
            let all = db.clipboard_page("", false, None, 100)?;
            let image_records = all
                .records
                .iter()
                .filter(|record| record.kind == "image")
                .count();
            let file_records = all
                .records
                .iter()
                .filter(|record| record.kind == "files")
                .count();
            if all.total_records != 10 || image_records != 9 || file_records != 1 {
                return Err(
                    "automatic OCR inserted a derived text record or lost a capture".into(),
                );
            }
            for (term, count, expected_id) in [
                ("fixture e247 海浪.png", 1, file.id.as_str()),
                ("e247", 9, indexed_id.as_str()),
            ] {
                let result = db.clipboard_page(term, false, None, 100)?;
                if result.total_records != count
                    || result
                        .records
                        .iter()
                        .filter(|row| row.id == expected_id)
                        .count()
                        != 1
                {
                    return Err(format!(
                        "search did not return the expected record exactly once: {term}"
                    ));
                }
            }
            for (term, min_count) in [
                ("E247", 9),
                ("海浪", 9),
                ("海", 9),
                ("fixture e247 海浪.png", 1),
            ] {
                let timings: Vec<f64> = (0..50)
                    .map(|_| {
                        let start = Instant::now();
                        let page = db.clipboard_page(term, false, None, 100)?;
                        if page.total_records < min_count {
                            return Err("search missed fixture".to_owned());
                        }
                        Ok(start.elapsed().as_secs_f64() * 1000.0)
                    })
                    .collect::<Result<_, _>>()?;
                samples.push(
                    serde_json::json!({"phase":"database-search", "term":term, "ms":timings}),
                );
            }
            *lock = Some(db);
        }
        tauri::async_runtime::block_on(async {
            *state.vision_work.lock().await = Default::default();
        });
        let calls = VISION_CALLS.load(Ordering::SeqCst);
        if calls != 9 {
            return Err(format!(
                "expected one Vision call per raw image (8 text + 1 blank, 0 for path-only file), got {calls}"
            ));
        }
        let started = Instant::now();
        let results = tauri::async_runtime::block_on(async {
            tokio::join!(
                crate::clipboard_text::has_text(app, indexed_id.clone()),
                crate::clipboard_text::has_text(app, blank.id.clone())
            )
        });
        if results != (Ok(true), Ok(false)) || VISION_CALLS.load(Ordering::SeqCst) != calls {
            return Err("reopened OCR results started new Vision work".into());
        }
        samples.push(serde_json::json!({"phase":"cold-cache-reuse-two-records","ms":started.elapsed().as_secs_f64()*1000.0, "visionCalls":calls,"additionalVisionCalls":0,"chineseHits":chinese_hits,"chineseSamples":8,"dimensions":dimensions}));
        // Translate after reopen reuses the persisted original (case and newlines) without running Vision,
        // and the retired standalone `ocr` process action is rejected.
        on_main(app, |app| {
            create(app, "translation")?;
            let state = app.state::<AppState>();
            state.windows.lock().unwrap().clipboard_visible = true;
            Ok(())
        })?;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        if tauri::async_runtime::block_on(crate::clipboard_text::process(
            app,
            indexed_id.clone(),
            "ocr".into(),
        )) != Err("invalid_argument".into())
        {
            return Err("retired ocr process action must return invalid_argument".into());
        }
        tauri::async_runtime::block_on(crate::clipboard_text::process(
            app,
            indexed_id,
            "translate".into(),
        ))?;
        let pending = state.clipboard_translation.lock().unwrap().take();
        if pending.as_ref().map(|ctx| ctx.text.as_str()) != Some(original.as_str())
            || VISION_CALLS.load(Ordering::SeqCst) != calls
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
        {
            return Err(
                "image translate after reopen must reuse the exact persisted original with 0 Vision calls"
                    .into(),
            );
        }
        samples.push(serde_json::json!({"phase":"translate-reuse-after-reopen","additionalVisionCalls":0,"pasteboardUnchanged":true}));
        let text_fixture = state
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("synthetic-text-{nonce}"),
                kind: "text".into(),
                text: original.clone(),
                date: "2026-11-20T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: nami::clipboard::fingerprint("text", original.as_bytes()),
            })?;
        if tauri::async_runtime::block_on(crate::clipboard_text::process(
            app,
            text_fixture.id,
            "index".into(),
        )) != Err("invalid_argument".into())
        {
            return Err("single-image indexing accepted a text record".into());
        }
        let root = crate::clipboard_runtime::image_root(app)?;
        let retry_bytes = fixture(
            "Nami Error E247 海浪 Retry".into(),
            format!("{nonce} retry"),
        )?;
        let retry_image = nami::clipboard::store_image(&root, &retry_bytes, "png")?;
        media.push(retry_image.clone());
        let retry = state
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("synthetic-retry-{nonce}"),
                kind: "image".into(),
                text: String::new(),
                date: "2026-11-20T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(retry_image),
                fingerprint: nami::clipboard::fingerprint("image", &retry_bytes),
            })?;
        let image = root.join(
            retry
                .image_path
                .clone()
                .ok_or("missing retry fixture image")?,
        );
        let saved = directory.join("retry-image.png");
        // Exercise an unindexed historical image through the real IPC.
        on_main(app, |app| show(app, "translation"))?;
        wait_dom(app, "return {ready:!!window.__TAURI_INTERNALS__?.invoke};")?;
        let index = |key: &str| -> Result<serde_json::Value, String> {
            evaluate_dom(
                app,
                &format!(
                    r#"
window.__indexProbe=null;
(async()=>{{
  const invoke=window.__TAURI_INTERNALS__.invoke, recordId={id:?};
  try {{
    const before=(await invoke('clipboard_record_detail',{{recordId}})).imageIndexStatus;
    let error;
    try {{await invoke('clipboard_record_process',{{recordId,action:'index'}});}} catch(e) {{error=String(e);}}
    const after=(await invoke('clipboard_record_detail',{{recordId}})).imageIndexStatus;
    window.__indexProbe={{key:{key:?},before,after,error}};
  }} catch(e) {{window.__indexProbe={{key:{key:?},probeError:String(e)}};}}
}})();return true;
"#,
                    id = retry.id
                ),
            )?;
            wait_dom(
                app,
                &format!(
                    "return {{ready:window.__indexProbe?.key==={key:?},...window.__indexProbe}};"
                ),
            )
        };
        let before = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        std::fs::rename(&image, &saved).map_err(|error| error.to_string())?;
        let missing = index("missing");
        std::fs::rename(&saved, &image).map_err(|error| error.to_string())?;
        let missing = missing?;
        if missing["before"] != "unindexed"
            || missing["after"] != "failed"
            || missing["error"] != "clipboard_image_missing"
            || VISION_CALLS.load(Ordering::SeqCst) != calls
        {
            return Err(format!("missing image lacked retriable status: {missing}"));
        }
        let completed = index("restored")?;
        {
            let db = state.database.lock().unwrap();
            let db = db.as_ref().ok_or("test database")?;
            if completed["before"] != "failed"
                || completed["after"] != "indexed"
                || !db
                    .clipboard_page("E247", false, None, 100)?
                    .records
                    .iter()
                    .any(|record| record.id == retry.id)
                || db.clipboard_page("", false, None, 100)?.total_records != 12
                || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before
                || VISION_CALLS.load(Ordering::SeqCst) != calls + 1
            {
                return Err(format!("single-image retry changed the clipboard or lost its searchable original: {completed}"));
            }
            samples.push(serde_json::json!({"phase":"single-image-retry-through-ipc","retryVisionCalls":1,"clipboardPreserved":true,"noDerivedRecord":true}));
        }
        let recopy_bytes = fixture(
            "Nami Error E247 海浪 Recopy".into(),
            format!("{nonce} recopy"),
        )?;
        let recopy_image = nami::clipboard::store_image(&root, &recopy_bytes, "png")?;
        media.push(recopy_image.clone());
        let recopy = state
            .database
            .lock()
            .unwrap()
            .as_mut()
            .ok_or("test database")?
            .clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("synthetic-recopy-{nonce}"),
                kind: "image".into(),
                text: String::new(),
                date: "2026-11-20T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(recopy_image),
                fingerprint: nami::clipboard::fingerprint("image", &recopy_bytes),
            })?;
        on_main(app, |app| {
            let state = app.state::<AppState>();
            state
                .clipboard_version
                .store(crate::platform::clipboard_version(), Ordering::SeqCst);
            state.clipboard_enabled.store(true, Ordering::SeqCst);
            Ok(())
        })?;
        let (retry, retry_text) = {
            let database = state.database.lock().unwrap();
            let database = database.as_ref().ok_or("test database")?;
            (
                database.clipboard_record(&retry.id)?,
                database
                    .clipboard_ocr_text(&retry.id)?
                    .ok_or("missing retry OCR text")?,
            )
        };
        for (record, expected, additional_calls) in [
            (recopy, "E247", 1),
            (blank, "", 0),
            (retry, retry_text.as_str(), 0),
        ] {
            let path = record.image_path.as_deref().ok_or("missing recopy image")?;
            let bytes = nami::clipboard::read_image(&root, path)?;
            let calls = VISION_CALLS.load(Ordering::SeqCst);
            let version = on_main(app, move |_| {
                crate::platform::write_clipboard(&crate::platform::ClipboardPayload::Image {
                    bytes,
                    extension: "png".into(),
                })
                .map_err(|(code, _)| code.into())
            })?;
            let started = Instant::now();
            loop {
                if state.clipboard_version.load(Ordering::SeqCst) == version {
                    let lock = state.database.lock().unwrap();
                    let db = lock.as_ref().ok_or("test database")?;
                    if db.clipboard_page("", false, None, 1)?.total_records != 13 {
                        return Err("recopy created a duplicate or derived text record".into());
                    }
                    if let Some(text) = db.clipboard_ocr_text(&record.id)? {
                        let matches = if additional_calls == 0 {
                            text == expected
                        } else {
                            text.contains(expected)
                        };
                        if !matches
                            || VISION_CALLS.load(Ordering::SeqCst) != calls + additional_calls
                        {
                            return Err(
                                "recopy did not preserve or index the original OCR result".into()
                            );
                        }
                        break;
                    }
                }
                if started.elapsed() > Duration::from_secs(10) {
                    return Err("recopied image was not indexed".into());
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        samples.push(serde_json::json!({"phase":"recopy-image-index","additionalVisionCalls":1,"noDuplicates":true,"preservedEmptyAndIndexed":true}));
        Ok(())
    })();
    let state = app.state::<AppState>();
    state.clipboard_enabled.store(false, Ordering::SeqCst);
    drop(state.database.lock().unwrap().take());
    if let Ok(root) = crate::clipboard_runtime::image_root(app) {
        for path in media {
            let _ = nami::clipboard::remove_image(&root, &path);
        }
    }
    let _ = std::fs::remove_dir_all(directory);
    DomCase {
        name: "clipboard local image indexing and performance",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_details(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("clipboard details tests require the isolated application identity".into());
        }
        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        let full_text = "Synthetic complete clipboard text 👋\n".repeat(120);
        let application = "Synthetic Application With A Complete Untruncated Name";
        for (id, text, pinned, date) in [
            (
                "detail-pinned",
                "Pinned synthetic text".to_string(),
                true,
                "2099-01-03T00:00:00Z",
            ),
            (
                "detail-first",
                full_text.clone(),
                false,
                "2099-01-02T00:00:00Z",
            ),
            (
                "detail-second",
                "Second synthetic detail".to_string(),
                false,
                "2099-01-01T00:00:00Z",
            ),
        ] {
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
                text,
                date: date.into(),
                is_favorite: false,
                is_pinned: pinned,
                source_app: Some(serde_json::json!({"name":application})),
                image_path: None,
            })?;
        }
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        app.state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .records_session += 1;
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        wait_records(app, "return {ready:document.querySelectorAll('.clipboard-panel .history-row:not([hidden])').length===3};")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__detailList=document.querySelector('.clipboard-panel');document.querySelector('.clipboard-panel .records-details').click();return true;"#,
        )?;
        let expected = serde_json::to_string(&full_text).unwrap();
        let application_json = serde_json::to_string(application).unwrap();
        let first = wait_dom(
            app,
            &format!(
                r#"
const p=document.querySelector('.clipboard-detail'),text=p?.querySelector('.clipboard-detail-text')?.textContent;
const metadata=p?.querySelector('.clipboard-detail-metadata'),actions=[...p?.querySelectorAll('.history-action:not([aria-hidden=true])')??[]].map(e=>e.dataset.action);
const chars=metadata&&[...metadata.children].find(e=>e.firstElementChild?.textContent==='Characters')?.lastElementChild?.textContent;
const type=metadata&&[...metadata.children].find(e=>e.firstElementChild?.textContent==='Type')?.lastElementChild?.textContent;
const copiedEl=metadata?.querySelector('[data-meta="copied"] > time');
const copied=copiedEl?.textContent??'';
const copiedVisible=!!copiedEl&&getComputedStyle(copiedEl).display!=='none';
const headingTimeEl=metadata?.querySelector('.history-row-heading time');
const headingTimeHidden=!headingTimeEl||getComputedStyle(headingTimeEl).display==='none';
const app=p?.querySelector('.clipboard-detail-metadata .history-languages')?.textContent;
const scroller=p?.querySelector('.history-list'),scrollbar=p?.querySelector('[role=scrollbar]');
const footerBounds=metadata?.getBoundingClientRect(),viewportBounds=p?.querySelector('.history-viewport')?.getBoundingClientRect();
window.__detailInput??=document.querySelector('.source-input');window.__detailPane??=p;
return {{ready:text==={expected}&&!!scrollbar&&actions.includes('note'),length:text?.length,application:app,characters:Number(chars?.replaceAll(',','')),formattedCharacters:chars,type,copied,copiedFormatValid:/^\d{{4}}-\d{{2}}-\d{{2}} \d{{2}}:\d{{2}}:\d{{2}}$/.test(copied),copiedVisible,headingTimeHidden,actions,translationHidden:document.querySelector('.translation-panel')?.hidden,scrollbarHidden:!!scrollbar&&!scrollbar.classList.contains('visible'),overflow:scroller?.scrollHeight>scroller?.clientHeight,metadata:[...metadata?.children??[]].map(e=>e.firstElementChild?.textContent),icons:[...p?.querySelectorAll('.history-row-actions .history-symbol')??[]].map(e=>{{const r=e.getBoundingClientRect();return {{width:r.width,height:r.height}};}}),completeApplication:app==={application_json},footerBounds:footerBounds&&{{top:footerBounds.top,bottom:footerBounds.bottom}},viewportBottom:viewportBounds?.bottom,footerAligned:footerBounds?.bottom>innerHeight-80&&footerBounds.bottom<=innerHeight&&viewportBounds?.bottom<=footerBounds.top}};
"#
            ),
        )?;
        if first["characters"] != full_text.chars().count()
            || first["type"] != "Text"
            || first["copiedFormatValid"] != true
            || first["copiedVisible"] != true
            || first["headingTimeHidden"] != true
            || first["translationHidden"] != true
            || first["scrollbarHidden"] != true
            || first["overflow"] != true
            || first["footerAligned"] != true
            || first["completeApplication"] != true
            || first["metadata"]
                != serde_json::json!(["Application", "Type", "Characters", "Copied"])
            || first["actions"]
                != serde_json::json!(["translate", "copy", "note", "favorite", "pin", "delete"])
            || first["icons"].as_array().is_none_or(|icons| {
                icons.len() != 6
                    || icons
                        .iter()
                        .any(|icon| icon["width"] != 14 || icon["height"] != 14)
            })
        {
            return Err(format!("clipboard detail contents or layout: {first}"));
        }
        samples.push(first);
        samples.push(evaluate_dom(app, r#"
const detail=document.querySelector('.clipboard-detail'),text=detail.querySelector('.clipboard-detail-text');
const toolbarActions=[...detail.querySelectorAll('.clipboard-detail-toolbar [data-action]')].map(el=>el.dataset.action);
if(toolbarActions.indexOf('copy')===-1||toolbarActions.indexOf('paste')!==toolbarActions.indexOf('copy')-1||toolbarActions.indexOf('note')!==toolbarActions.indexOf('copy')+1)throw Error('clipboard detail toolbar must keep Paste directly left of Copy and Copy directly left of Note');
const range=document.createRange(),selection=document.getSelection();
range.selectNodeContents(text);selection.removeAllRanges();selection.addRange(range);
const style=getComputedStyle(text),selectable=(style.userSelect==='text'||style.webkitUserSelect==='text')&&selection.toString().startsWith('Synthetic complete clipboard text');
const key=new KeyboardEvent('keydown',{code:'KeyC',key:'c',metaKey:true,bubbles:true,cancelable:true});
const nativeCopyAllowed=text.dispatchEvent(key);
const nativeCopyEventAllowed=text.dispatchEvent(new Event('copy',{bubbles:true,cancelable:true}));
selection.removeAllRanges();
if(!selectable||!nativeCopyAllowed||!nativeCopyEventAllowed)throw Error('clipboard detail must support native text selection and copy');
return {selectable,nativeCopyAllowed,nativeCopyEventAllowed};
"#)?);
        let version_before_detail_copy =
            on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_dom(
            app,
            "document.querySelector('.clipboard-detail [data-action=copy] button').click();return true;",
        )?;
        samples.push(wait_dom(
            app,
            r#"const btn=document.querySelector('.clipboard-detail [data-action=copy] button');return {ready:!!btn?.classList.contains('record-copied')&&!!btn?.querySelector('.copy-success'),detailCopyDone:true};"#,
        )?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? == version_before_detail_copy
        {
            return Err("detail toolbar Copy button did not write the isolated pasteboard".into());
        }
        // Real macOS Command-C in the list (dispatched via WKWebView copy event) copies the focused record and shows the top feedback toast in the list window.
        let version_before_cmd_c = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            "document.querySelector('[data-record-id=\"detail-first\"] .history-row-select')?.focus();return true;",
        )?;
        on_main(app, |app| {
            crate::windows::focus_records_view(app, Some("clipboard"))?;
            Ok(())
        })?;
        post_records_key(app, 8, 1 << 20, "c", "c", false)?;
        let mut cmd_c_copied = false;
        let cmd_c_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < cmd_c_deadline {
            if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version_before_cmd_c {
                cmd_c_copied = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if !cmd_c_copied {
            return Err("real macOS Command-C in list did not copy the focused record".into());
        }
        samples.push(wait_view_dom(
            app,
            "clipboard",
            r#"const toast=document.querySelector('.clipboard-feedback-toast[data-feedback-kind="copied"]');return {ready:!!toast&&toast.getAttribute('data-tone')==='success',listCmdCFeedbackToast:true};"#,
        )?);

        for (action, pressed) in [("favorite", "Remove bookmark"), ("pin", "Unpin record")] {
            evaluate_dom(app, &format!("document.querySelector('.clipboard-detail [data-action={action}] button').click();return true;"))?;
            samples.push(wait_dom(app, &format!(r#"
const detail=document.querySelector('.clipboard-detail'), mark=detail?.querySelector('[data-action={action}] button'), button=detail?.querySelector('[data-action=delete] button');
if(mark?.getAttribute('aria-label')!=='{pressed}')return {{ready:false}};
if(!button||button.disabled)throw Error('marked records must allow explicit deletion');
return {{ready:true,deleteAvailableWith:{action:?}}};
"#))?);
            if action == "pin" {
                wait_records(
                    app,
                    r#"return {ready:!!document.querySelector('.clipboard-panel .history-pinned [data-record-id="detail-first"]')};"#,
                )?;
            }
            evaluate_dom(app, &format!("document.querySelector('.clipboard-detail [data-action={action}] button').click();return true;"))?;
            wait_dom(app, &format!("return {{ready:document.querySelector('.clipboard-detail [data-action={action}] button')?.getAttribute('aria-pressed')==='false'}};"))?;
            if action == "pin" {
                wait_records(
                    app,
                    r#"return {ready:!document.querySelector('.clipboard-panel .history-pinned [data-record-id="detail-first"]')};"#,
                )?;
            }
        }
        let standalone_hidden = evaluate_dom(
            app,
            "return { standaloneHidden: document.querySelector('.translation-panel')?.hidden === true };",
        )?;
        if standalone_hidden["standaloneHidden"] != true {
            return Err(format!(
                "standalone translation panel remained visible in clipboard details: {standalone_hidden}"
            ));
        }
        samples.push(standalone_hidden);
        let list = wait_records(
            app,
            r#"const b=document.querySelector('.clipboard-panel .history-toolbar > button'),r=b?.getBoundingClientRect(),id=document.querySelector('.clipboard-panel .history-row.selected')?.dataset.recordId;return {ready:id==='detail-first',selected:id,toolbarCenter:r.y+r.height/2,sameList:window.__detailList===document.querySelector('.clipboard-panel')};"#,
        )?;
        let retained_before = evaluate_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail'),buttons=['note','favorite','pin','delete'].map(a=>detail.querySelector(`[data-action=${a}] button`));detail.setAttribute('data-switching','true');buttons.forEach(b=>b.disabled=true);const switchingOpacity=buttons.map(b=>getComputedStyle(b).opacity);detail.removeAttribute('data-switching');buttons.forEach(b=>b.disabled=false);return {rects:buttons.map(b=>{const r=b.getBoundingClientRect();return [r.left,r.top,r.width,r.height];}),switchingOpacity};"#,
        )?;
        if retained_before["switchingOpacity"] != serde_json::json!(["1", "1", "1", "1"]) {
            return Err(format!(
                "detail retained buttons dimmed during switching: {retained_before}"
            ));
        }
        let toolbar = evaluate_dom(
            app,
            r#"const b=document.querySelector('.clipboard-detail-toolbar button'),r=b.getBoundingClientRect();return {toolbarCenter:r.y+r.height/2};"#,
        )?;
        if (list["toolbarCenter"]
            .as_f64()
            .ok_or("left toolbar center")?
            - toolbar["toolbarCenter"]
                .as_f64()
                .ok_or("detail toolbar center")?)
        .abs()
            > 1.0
            || list["sameList"] != true
        {
            return Err(format!(
                "detail toolbar does not align with records: {list} / {toolbar}"
            ));
        }
        samples.push(serde_json::json!({"records":list,"details":toolbar}));
        evaluate_dom(
            app,
            r#"window.__detailPointerSettled=false;document.querySelector('.clipboard-detail [role=scrollbar]').dispatchEvent(new PointerEvent('pointermove',{bubbles:true,pointerId:7}));requestAnimationFrame(()=>requestAnimationFrame(()=>window.__detailPointerSettled=true));return true;"#,
        )?;
        let pointer = wait_dom(
            app,
            r#"return {ready:window.__detailPointerSettled,visible:document.querySelector('.clipboard-detail [role=scrollbar]')?.classList.contains('visible')};"#,
        )?;
        if pointer["visible"] != false {
            return Err(format!(
                "detail scrollbar appeared without scrolling: {pointer}"
            ));
        }
        samples.push(pointer);
        evaluate_dom(
            app,
            "document.querySelector('.clipboard-detail [role=scrollbar]').focus(); return true;",
        )?;
        samples.push(wait_dom(app, "const bar=document.querySelector('.clipboard-detail [role=scrollbar]');return {ready:document.activeElement===bar&&bar.classList.contains('visible'),thumb:getComputedStyle(bar.firstElementChild).opacity};")?);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail .history-list').dispatchEvent(new WheelEvent('wheel',{bubbles:true,deltaY:80}));return true;"#,
        )?;
        samples.push(wait_dom(app, r#"return {ready:document.querySelector('.clipboard-detail [role=scrollbar]')?.classList.contains('visible')===true};"#)?);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail [aria-label="Note"]').click();return true;"#,
        )?;
        let detail_editor = wait_dom(
            app,
            r#"const slot=document.querySelector('.clipboard-detail-slot'),layer=slot?.querySelector('.clipboard-editor-layer'),editor=layer?.querySelector('.clipboard-editor'),detail=document.querySelector('.clipboard-detail');if(!editor||editor.querySelector('input').disabled)return {ready:false};const slotRect=slot.getBoundingClientRect(),cardRect=editor.getBoundingClientRect();return {ready:true,scoped:layer.classList.contains('scoped'),detailInert:detail?.inert===true,insideSlot:cardRect.left>=slotRect.left&&cardRect.right<=slotRect.right&&cardRect.top>=slotRect.top&&cardRect.bottom<=slotRect.bottom,centerDelta:Math.abs((cardRect.left+cardRect.width/2)-(slotRect.left+slotRect.width/2))};"#,
        )?;
        if detail_editor["scoped"] != true
            || detail_editor["detailInert"] != true
            || detail_editor["insideSlot"] != true
            || detail_editor["centerDelta"].as_f64().unwrap_or(99.0) > 1.5
        {
            return Err(format!("detail note editor placement: {detail_editor}"));
        }
        samples.push(detail_editor);
        samples.push(wait_records(
            app,
            "return {ready:document.querySelector('.clipboard-panel')?.inert===true};",
        )?);
        if !app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .records_editor_open
        {
            return Err("detail note did not mark the shared editor open".into());
        }
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail-slot .clipboard-editor').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));return true;"#,
        )?;
        wait_dom(
            app,
            "return {ready:!document.querySelector('.clipboard-detail-slot .clipboard-editor')};",
        )?;
        samples.push(wait_dom(
            app,
            "const detail=document.querySelector('.clipboard-detail'),note=detail?.querySelector('[data-action=\"note\"] button');return {ready:detail?.inert===false&&document.activeElement===note};",
        )?);
        if app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .records_editor_open
        {
            return Err("closing detail note left the shared editor open".into());
        }
        wait_records(
            app,
            "return {ready:document.querySelector('.clipboard-panel')?.inert===false};",
        )?;
        let before_entry = app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_detail_id
            .clone();
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('.clipboard-panel [data-record-id="detail-second"]').dispatchEvent(new MouseEvent('mouseover',{bubbles:true}));return true;"#,
        )?;
        wait_records(app, "return {ready:true};")?;
        if app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_detail_id
            != before_entry
        {
            return Err("stationary pointer changed clipboard details".into());
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="detail-second"]'),rect=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:rect.left+2,clientY:rect.top+2}));return true;"#,
        )?;
        samples.push(wait_dom(app, r#"const text=document.querySelector('.clipboard-detail-text')?.textContent;return {ready:text==='Second synthetic detail',text};"#)?);
        let retained_after = evaluate_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {rects:['note','favorite','pin','delete'].map(a=>{const r=detail.querySelector(`[data-action=${a}] button`).getBoundingClientRect();return [r.left,r.top,r.width,r.height];})};"#,
        )?;
        if retained_before["rects"] != retained_after["rects"] {
            return Err(format!(
                "detail retained buttons shifted on record switch: before={retained_before}, after={retained_after}"
            ));
        }
        wait_records(
            app,
            r#"return {ready:document.querySelector('.clipboard-panel .history-row.selected')?.dataset.recordId==='detail-second'};"#,
        )?;
        wait_motion(app)?;
        let initial = on_main(app, geometry)?;
        initial.adjacent()?;
        equal(
            initial.translation_width,
            500.0,
            "detail default minimum width",
        )?;
        samples.push(on_main(app, |app| {
            let history = view_frame(app, "clipboard")?;
            let detail = view_frame(app, "clipboard-detail")?;
            equal(detail.origin.y, history.origin.y, "detail top matches records")?;
            equal(detail.size.height, history.size.height, "detail height matches records")?;
            let window = app.get_window("clipboard").ok_or("missing_test_window")?;
            let native = window.ns_window().map_err(|_| "window_geometry")?.cast::<objc2::runtime::AnyObject>();
            let minimum: objc2_foundation::NSSize = unsafe { objc2::msg_send![native, contentMinSize] };
            equal(minimum.width, history.size.width + 400.0, "detail shrink limit")?;
            let native_frame = native_window_frame(&window)?;
            native_resize::test_drag(&window, objc2_foundation::NSPoint::new(native_frame.size.width - 1.0, native_frame.size.height / 2.0), objc2_foundation::NSPoint::new(-200.0, 0.0))?;
            let resized = geometry(app)?;
            equal(resized.translation_width, 400.0, "detail cannot shrink below minimum")?;
            equal(resized.history_width, history.size.width, "minimum drag preserves records width")?;
            Ok(serde_json::json!({"detailWidth":resized.translation_width,"historyHeight":history.size.height,"detailHeight":detail.size.height,"sameTop":detail.origin.y==history.origin.y,"minimumWidth":400}))
        })?);
        let baseline_after_shrink = on_main(app, geometry)?;
        for _ in 0..3 {
            evaluate_view_dom(
                app,
                "clipboard",
                "document.querySelector('.clipboard-panel .records-details').click();return true;",
            )?;
            wait_records(app, "return {ready:document.querySelector('.clipboard-panel .records-details')?.getAttribute('aria-expanded')==='false'};")?;
            wait_motion(app)?;
            evaluate_view_dom(
                app,
                "clipboard",
                "document.querySelector('.clipboard-panel .records-details').click();return true;",
            )?;
            wait_records(app, "return {ready:document.querySelector('.clipboard-panel .records-details')?.getAttribute('aria-expanded')==='true'};")?;
            wait_motion(app)?;
            let frame = on_main(app, geometry)?;
            frame.adjacent()?;
            equal(
                frame.window_left,
                baseline_after_shrink.window_left,
                "detail reopen left anchor",
            )?;
            equal(
                frame.window_width,
                baseline_after_shrink.window_width,
                "detail reopen window width",
            )?;
            equal(
                frame.history_width,
                baseline_after_shrink.history_width,
                "detail reopen records width",
            )?;
            samples.push(wait_dom(app, r#"return {ready:document.querySelector('.clipboard-detail-text')?.textContent==='Second synthetic detail'&&document.querySelector('.clipboard-detail')===window.__detailPane,sameDetails:document.querySelector('.clipboard-detail')===window.__detailPane};"#)?);
        }
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail [aria-label="Note"]').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const slot=document.querySelector('.clipboard-detail-slot'),editor=slot?.querySelector('.clipboard-editor'),detail=document.querySelector('.clipboard-detail');return {ready:!!editor&&!editor.querySelector('input').disabled&&detail?.inert===true};"#,
        )?);
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.clipboard_visible
                || !windows.records_editor_open
                || !windows.clipboard_detail_visible
            {
                return Err("detail Note failed to reveal and protect the shared editor".into());
            }
        }
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail-slot .clipboard-editor').dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            "return {ready:!document.querySelector('.clipboard-detail-slot .clipboard-editor')&&document.querySelector('.clipboard-detail')?.inert===false};",
        )?);
        let id = app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_detail_id
            .clone()
            .ok_or("missing detail target")?;
        evaluate_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail'),button=detail.querySelector('[data-action=delete] button');
const probe=document.createElement('span');probe.style.color='var(--history-red)';detail.append(probe);
const expected=getComputedStyle(probe).color;probe.remove();if(button.disabled||getComputedStyle(button).color!==expected)throw Error('detail delete must be enabled and red');button.click();return true;"#,
        )?;
        let mut deleted = false;
        for _ in 0..120 {
            if app
                .state::<AppState>()
                .database
                .lock()
                .unwrap()
                .as_ref()
                .ok_or("database")?
                .clipboard_detail(&id)
                .is_err()
            {
                samples.push(serde_json::json!({"detailDeletedOnFirstClick": true}));
                deleted = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !deleted {
            return Err("detail record was not deleted on the first click".into());
        }
        // Verify text open-target context menu items via real macOS clipboard_open_target IPC.
        let fixture = std::env::temp_dir().join(format!("nami-text-menu-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&fixture).map_err(|error| error.to_string())?;
        let text_menu_check = (|| {
            let existing = fixture.join("sample.txt");
            std::fs::write(&existing, "synthetic open target")
                .map_err(|error| error.to_string())?;
            {
                let state = app.state::<AppState>();
                let mut database = state.database.lock().unwrap();
                let database = database.as_mut().ok_or("isolated test database")?;
                for (record_id, text, title) in [
                    (
                        "menu-open-url",
                        format!("www.example.test/{}", "a".repeat(2200)),
                        "Menu open url",
                    ),
                    (
                        "menu-open-mail",
                        "test+tag@example.test".into(),
                        "Menu open mail",
                    ),
                    (
                        "menu-open-path",
                        existing.to_string_lossy().into_owned(),
                        "Menu open path",
                    ),
                    (
                        "menu-open-missing",
                        fixture.join("missing.txt").to_string_lossy().into_owned(),
                        "Menu open missing",
                    ),
                    (
                        "menu-open-plain",
                        format!(
                            "https://example.test/{}\nNot a standalone link",
                            "a".repeat(2200)
                        ),
                        "Menu open plain",
                    ),
                ] {
                    database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                        id: record_id.into(),
                        kind: "text".into(),
                        text,
                        date: "2099-01-01T00:00:00Z".into(),
                        is_favorite: false,
                        is_pinned: false,
                        source_app: None,
                        image_path: None,
                        fingerprint: record_id.into(),
                    })?;
                    database.clipboard_edit(record_id, title, None)?;
                }
            }
            let _ = crate::clipboard_runtime::changed(app);
            for (record_id, query, expected_open_label, expect_translate) in [
                ("menu-open-url", "Menu open url", Some("Open Link"), false),
                (
                    "menu-open-mail",
                    "Menu open mail",
                    Some("Send Email"),
                    false,
                ),
                ("menu-open-path", "Menu open path", Some("Open"), true),
                ("menu-open-missing", "Menu open missing", None, true),
                ("menu-open-plain", "Menu open plain", None, true),
            ] {
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"
const search=document.querySelector('.clipboard-panel input[type=search]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(search,{query:?});search.dispatchEvent(new Event('input',{{bubbles:true}}));return true;
"#
                    ),
                )?;
                wait_records(
                    app,
                    &format!(
                        "return {{ready:document.querySelector('.clipboard-panel [data-keyboard-current]')?.dataset.recordId==={record_id:?}&&document.querySelector('.clipboard-panel .history-record-count')?.textContent==='1 record'}};"
                    ),
                )?;
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"
const row=document.querySelector('[data-record-id='+{record_id:?}+']');row.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:40,clientY:100}}));return true;
"#
                    ),
                )?;
                let mut expected: Vec<&str> = vec!["Paste", "Paste as Plain Text"];
                if expected_open_label.is_some() || expect_translate {
                    expected.push("/");
                    if let Some(label) = expected_open_label {
                        expected.push(label);
                    }
                    if expect_translate {
                        expected.push("Translate");
                    }
                }
                expected.extend(["/", "Tag", "Pin", "Note", "/", "Delete"]);
                samples.push(wait_records(
                    app,
                    &format!(
                        r#"
const menu=document.querySelector('.clipboard-context-menu');if(!menu)return {{ready:false}};
const items=[...menu.querySelectorAll('[role=menuitem],[role=separator]')].map(el=>el.getAttribute('role')==='separator'?'/':el.querySelector('.record-menu-label').textContent);
const expected={};
if(JSON.stringify(items)!==JSON.stringify(expected))throw Error('text menu order for '+{record_id:?}+': '+items);
if({record_id:?}==='menu-open-mail'){{
  const sendItem=[...menu.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Send Email');
  if(!sendItem?.querySelector('svg.lucide-send')||sendItem.querySelector('svg.lucide-mail'))throw Error('Send Email menu item must use lucide-send icon');
}}
return {{ready:true,textMenuId:{record_id:?},textMenu:items}};
"#,
                        serde_json::to_string(&expected).unwrap()
                    ),
                )?);
                evaluate_view_dom(
                    app,
                    "clipboard",
                    "document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));return true;",
                )?;
                wait_records(
                    app,
                    "return {ready:!document.querySelector('.clipboard-context-menu')};",
                )?;
            }

            // Verify real WKWebView rendering of plain-text local image path and local SVG file via nami-media://.
            let text_jpg = fixture.join("synthetic_local_photo.jpg");
            std::fs::write(
                &text_jpg,
                include_bytes!("../../tests/fixtures/clipboard-wide.jpg"),
            )
            .map_err(|e| e.to_string())?;
            let local_svg = fixture.join("vector.svg");
            std::fs::write(
                &local_svg,
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="2" y="2" width="20" height="20" rx="4" fill="#0ea5e9"/></svg>"##,
            )
            .map_err(|e| e.to_string())?;
            let local_html = fixture.join("preview.html");
            let local_html_content =
                "<!doctype html>\n<html lang=\"zh-CN\">\n<title>Nami File Preview</title>\n</html>";
            std::fs::write(&local_html, local_html_content).map_err(|e| e.to_string())?;
            let local_tall_bmp = fixture.join("tall_poster.bmp");
            {
                let (w, h) = (320u32, 1600u32);
                let row_bytes = (w * 3) as usize;
                let pixel_bytes = row_bytes * h as usize;
                let file_size = 54 + pixel_bytes;
                let mut bmp = Vec::with_capacity(file_size);
                bmp.extend_from_slice(b"BM");
                bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&54u32.to_le_bytes());
                bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&w.to_le_bytes());
                bmp.extend_from_slice(&h.to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes());
                bmp.extend_from_slice(&24u16.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
                bmp.extend_from_slice(&2835u32.to_le_bytes());
                bmp.extend_from_slice(&2835u32.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                let stripes: [[u8; 3]; 4] = [
                    [248, 189, 56],  // BGR sky
                    [182, 114, 244], // BGR pink
                    [21, 204, 250],  // BGR amber
                    [59, 41, 30],    // BGR slate
                ];
                for y in 0..h {
                    let bgr = stripes[((y / 400) as usize).min(3)];
                    for _ in 0..w {
                        bmp.extend_from_slice(&bgr);
                    }
                }
                std::fs::write(&local_tall_bmp, bmp).map_err(|e| e.to_string())?;
            }
            let text_jpg_str = text_jpg.to_string_lossy().into_owned();
            let local_wide_json = serde_json::to_string(std::slice::from_ref(&text_jpg_str))
                .map_err(|e| e.to_string())?;
            let local_tall_json =
                serde_json::to_string(&[local_tall_bmp.to_string_lossy().into_owned()])
                    .map_err(|e| e.to_string())?;
            let local_svg_json = serde_json::to_string(&[local_svg.to_string_lossy().into_owned()])
                .map_err(|e| e.to_string())?;
            let local_html_json =
                serde_json::to_string(&[local_html.to_string_lossy().into_owned()])
                    .map_err(|e| e.to_string())?;
            {
                let state = app.state::<AppState>();
                let mut database = state.database.lock().unwrap();
                let database = database.as_mut().ok_or("isolated test database")?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "text-local-jpg".into(),
                    kind: "text".into(),
                    text: text_jpg_str.clone(),
                    date: "2099-01-02T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "text-local-jpg".into(),
                })?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "file-local-svg".into(),
                    kind: "files".into(),
                    text: local_svg_json,
                    date: "2099-01-02T00:00:01Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "file-local-svg".into(),
                })?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "file-local-html".into(),
                    kind: "files".into(),
                    text: local_html_json,
                    date: "2099-01-02T00:00:02Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "file-local-html".into(),
                })?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "file-local-wide".into(),
                    kind: "files".into(),
                    text: local_wide_json,
                    date: "2099-01-02T00:00:03Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "file-local-wide".into(),
                })?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: "file-local-tall".into(),
                    kind: "files".into(),
                    text: local_tall_json,
                    date: "2099-01-02T00:00:04Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                    fingerprint: "file-local-tall".into(),
                })?;
            }
            let _ = crate::clipboard_runtime::changed(app);
            // Clear the previous text-menu search filter so the newly inserted records are visible in the list.
            evaluate_view_dom(
                app,
                "clipboard",
                r#"
const search=document.querySelector('.clipboard-panel input[type=search]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(search,'');search.dispatchEvent(new Event('input',{bubbles:true}));return true;
"#,
            )?;
            wait_records(
                app,
                r#"return {ready:Boolean(document.querySelector('[data-record-id="text-local-jpg"]')&&document.querySelector('[data-record-id="file-local-svg"]')&&document.querySelector('[data-record-id="file-local-html"]')&&document.querySelector('[data-record-id="file-local-wide"]')&&document.querySelector('[data-record-id="file-local-tall"]'))};"#,
            )?;
            evaluate_view_dom(
                app,
                "clipboard",
                r#"const row=document.querySelector('[data-record-id="text-local-jpg"] .history-row-select');row.focus();return true;"#,
            )?;
            samples.push(wait_dom(
                app,
                &format!(
                    r#"
const img=document.querySelector('.clipboard-detail .clipboard-image-preview img');
const textCard=document.querySelector('.clipboard-detail .clipboard-smart-text-card');
const text=document.querySelector('.clipboard-detail .clipboard-detail-text')?.textContent??'';
const size=document.querySelector('.clipboard-detail .clipboard-detail-metadata [data-meta="size"]');
const reveal=document.querySelector('.clipboard-detail-toolbar [data-action="openTarget"] button');
const ready=Boolean(!img&&!textCard&&!size&&reveal&&!reveal.disabled&&text==={text_jpg_str:?});
return {{ready,hasImg:Boolean(img),hasReveal:Boolean(reveal),text}};
"#
                ),
            )?);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"const row=document.querySelector('[data-record-id="file-local-svg"] .history-row-select');row.focus();return true;"#,
            )?;
            samples.push(wait_dom(
                app,
                r#"
const trigger=document.querySelector('.clipboard-detail .clipboard-image-trigger');
const img=document.querySelector('.clipboard-detail .clipboard-image-preview img');
const size=document.querySelector('.clipboard-detail .clipboard-detail-metadata [data-meta="size"] > span:last-child')?.textContent??'';
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const cardName=card?.querySelector('.clipboard-smart-file-head .clipboard-file-name')?.textContent??'';
const cardIcon=card?.querySelector('.clipboard-smart-file-head .clipboard-file > img');
const imgRect=img?.getBoundingClientRect();
const triggerAfter=trigger?getComputedStyle(trigger,'::after').content:'none';
const ready=Boolean(
  trigger?.dataset.vector==='true'
  && triggerAfter==='none'
  && img&&img.complete&&img.naturalWidth>0
  && imgRect&&Math.abs(imgRect.width-128)<2&&Math.abs(imgRect.height-128)<2
  && size.includes('24 × 24')
  && cardName==='vector.svg'
  && cardIcon?.naturalWidth>0
);
return {ready,localSvgSrc:img?.getAttribute('src')??null,displayWidth:imgRect?.width??0,displayHeight:imgRect?.height??0,triggerAfter,cardName,size};
"#,
            )?);
            // Wide vs tall image files: fixed overview stage height, proportional scale-down, and identical Y positions for palette and file card.
            evaluate_view_dom(
                app,
                "clipboard",
                r#"const row=document.querySelector('[data-record-id="file-local-wide"] .history-row-select');row.focus();return true;"#,
            )?;
            let wide_geo = wait_dom(
                app,
                r#"
const stage=document.querySelector('.clipboard-detail .clipboard-image-preview[data-overview-stage="true"]');
const img=stage?.querySelector('img');
const palette=document.querySelector('.clipboard-detail .clipboard-smart-palette[role="group"]');
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const cardName=card?.querySelector('.clipboard-smart-file-head .clipboard-file-name')?.textContent??'';
const stageRect=stage?.getBoundingClientRect();
const imgRect=img?.getBoundingClientRect();
const palRect=palette?.getBoundingClientRect();
const cardRect=card?.getBoundingClientRect();
const ready=Boolean(
  stageRect && Math.abs(stageRect.height-240)<2
  && img && img.complete && img.naturalWidth>0 && imgRect && imgRect.height<=240.5
  && palRect && palRect.height>40
  && cardRect && cardName==='synthetic_local_photo.jpg'
);
return {
  ready,
  stageHeight:stageRect?.height??0,
  imgWidth:imgRect?.width??0,
  imgHeight:imgRect?.height??0,
  paletteTop:palRect?.top??0,
  paletteHeight:palRect?.height??0,
  cardTop:cardRect?.top??0,
  src:img?.getAttribute('src')??null
};
"#,
            )?;
            evaluate_view_dom(
                app,
                "clipboard",
                r#"const row=document.querySelector('[data-record-id="file-local-tall"] .history-row-select');row.focus();return true;"#,
            )?;
            let tall_geo = wait_dom(
                app,
                r#"
const stage=document.querySelector('.clipboard-detail .clipboard-image-preview[data-overview-stage="true"]');
const img=stage?.querySelector('img');
const palette=document.querySelector('.clipboard-detail .clipboard-smart-palette[role="group"]');
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const cardName=card?.querySelector('.clipboard-smart-file-head .clipboard-file-name')?.textContent??'';
const stageRect=stage?.getBoundingClientRect();
const imgRect=img?.getBoundingClientRect();
const palRect=palette?.getBoundingClientRect();
const cardRect=card?.getBoundingClientRect();
const ready=Boolean(
  stageRect && Math.abs(stageRect.height-240)<2
  && img && img.complete && img.naturalWidth>0
  && imgRect && imgRect.height<=240.5 && imgRect.height>=238 && imgRect.width<=52
  && palRect && palRect.height>40
  && cardRect && cardName==='tall_poster.bmp'
);
return {
  ready,
  stageHeight:stageRect?.height??0,
  imgWidth:imgRect?.width??0,
  imgHeight:imgRect?.height??0,
  paletteTop:palRect?.top??0,
  paletteHeight:palRect?.height??0,
  cardTop:cardRect?.top??0,
  src:img?.getAttribute('src')??null
};
"#,
            )?;
            let delta = |key: &str| -> f64 {
                (wide_geo[key].as_f64().unwrap_or(-999.0) - tall_geo[key].as_f64().unwrap_or(999.0))
                    .abs()
            };
            if delta("stageHeight") > 1.0
                || delta("paletteTop") > 1.0
                || delta("paletteHeight") > 1.0
                || delta("cardTop") > 1.0
            {
                return Err(format!(
                    "single image file overview layout drifted between wide and tall images: wide={wide_geo} tall={tall_geo}"
                ));
            }
            samples.push(serde_json::json!({
                "wideOverview": wide_geo,
                "tallOverview": tall_geo,
            }));
            // Single text/code file: default File tab + Content tab via top-left segmented mode & cross-WebView Tab cycle.
            evaluate_view_dom(
                app,
                "clipboard",
                r#"const row=document.querySelector('[data-record-id="file-local-html"] .history-row-select');row.focus();return true;"#,
            )?;
            samples.push(wait_dom(
                app,
                r#"
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const cardName=card?.querySelector('.clipboard-smart-file-head .clipboard-file-name')?.textContent??'';
const fileTab=document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode [data-tab="file"]');
const contentTab=document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode [data-tab="content"]');
const previewBtn=document.querySelector('.clipboard-detail-toolbar [data-action="preview"] button');
const labels=[...document.querySelectorAll('.clipboard-detail .clipboard-detail-metadata > div > span:first-child')].map(el=>el.textContent);
const ready=Boolean(cardName==='preview.html'&&!previewBtn&&fileTab?.getAttribute('aria-selected')==='true'&&contentTab?.getAttribute('aria-selected')==='false'&&labels.join('|')==='Application|Type|Size|Copied');
return {ready,cardName,labels};
"#,
            )?);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"window.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab',code:'Tab',bubbles:true,cancelable:true}));return true;"#,
            )?;
            samples.push(wait_dom(
                app,
                &format!(
                    r#"
const textEl=document.querySelector('.clipboard-detail .clipboard-detail-text');
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const contentTab=document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode [data-tab="content"]');
const labels=[...document.querySelectorAll('.clipboard-detail .clipboard-detail-metadata > div > span:first-child')].map(el=>el.textContent);
const ready=Boolean(textEl&&textEl.dataset.filePreview==='code'&&textEl.textContent==={local_html_content:?}&&!card&&contentTab?.getAttribute('aria-selected')==='true'&&labels.join('|')==='Application|Type|Size|Copied');
return {{ready,filePreview:textEl?.dataset.filePreview??null,labels}};
"#
                ),
            )?);
            evaluate_view_dom(
                app,
                "clipboard",
                r#"window.dispatchEvent(new KeyboardEvent('keydown',{key:'Tab',code:'Tab',bubbles:true,cancelable:true}));return true;"#,
            )?;
            samples.push(wait_dom(
                app,
                r#"
const card=document.querySelector('.clipboard-detail .clipboard-smart-file-item');
const textEl=document.querySelector('.clipboard-detail .clipboard-detail-text');
const fileTab=document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode [data-tab="file"]');
const ready=Boolean(card&&!textEl&&fileTab?.getAttribute('aria-selected')==='true');
return {ready,hasCard:Boolean(card),hasText:Boolean(textEl)};
"#,
            )?);
            {
                let state = app.state::<AppState>();
                let windows = state.windows.lock().unwrap();
                if !windows.clipboard_visible || !windows.clipboard_detail_visible {
                    return Err("Tab cycle from list should keep clipboard detail visible".into());
                }
            }
            Ok::<(), String>(())
        })();
        let _ = std::fs::remove_dir_all(fixture);
        text_menu_check?;
        Ok(())
    })();
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    DomCase {
        name: "clipboard full details and hover navigation",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_kind_text(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let mut owned_images = Vec::new();
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("clipboard kind tests require the isolated application identity".into());
        }
        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        let root = crate::clipboard_runtime::image_root(app)?;
        let blank_png = on_main(app, |_| clipboard_text_fixture(false))?;
        let text_png = on_main(app, |_| clipboard_text_fixture(true))?;
        let mut image_paths = Vec::new();
        for bytes in [blank_png.as_slice(), text_png.as_slice()] {
            let (path, created) = nami::clipboard::store_image_with_status(&root, bytes, "png")?;
            if created {
                owned_images.push(root.join(&path));
            }
            image_paths.push(path);
        }
        let full_text = format!("Needle {}", "synthetic full text ".repeat(40));
        for (id, kind, text, favorite, image) in [
            ("kind-text-favorite", "text", full_text.clone(), true, None),
            (
                "kind-text-ordinary",
                "text",
                "Ordinary synthetic text".into(),
                false,
                None,
            ),
            (
                "kind-link",
                "text",
                "https://example.test/Needle".into(),
                false,
                None,
            ),
            (
                "kind-email",
                "text",
                "needle@example.test".into(),
                false,
                None,
            ),
            ("kind-color", "text", "#ff6b00".into(), false, None),
            (
                "kind-image-blank",
                "image",
                "Image".into(),
                true,
                Some(image_paths[0].clone()),
            ),
            (
                "kind-image-text",
                "image",
                "Needle image".into(),
                true,
                Some(image_paths[1].clone()),
            ),
            (
                "kind-files",
                "files",
                serde_json::to_string(&[root.join("Needle.txt")]).map_err(|_| "fixture")?,
                true,
                None,
            ),
        ] {
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: id.into(),
                kind: kind.into(),
                fingerprint: nami::clipboard::fingerprint(kind, text.as_bytes()),
                text,
                date: "2099-01-01T00:00:00Z".into(),
                is_favorite: favorite,
                is_pinned: false,
                source_app: None,
                image_path: image,
            })?;
        }
        let blank = database.clipboard_record("kind-image-blank")?;
        database.clipboard_index_image(&blank.id, &blank.fingerprint, "")?;
        let before_browsing = crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst);
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        app.state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .records_session += 1;
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')].map(row=>row.dataset.recordId),total=p.querySelector('.history-record-count')?.textContent;return {ready:rows.length===8&&total==='8 records',rows,total,query:p.querySelector('.history-search input')?.value,filter:p.querySelector('.history-filter-trigger')?.dataset.filter,visible:!!p.getClientRects().length&&!p.closest('[hidden]'),loading:!!p.querySelector('[role=progressbar]'),error:p.querySelector('[role=alert]')?.textContent};"#,
        )?;

        for width in [454.0, 320.0, 380.0] {
            on_main(app, move |app| {
                let state = app.state::<AppState>();
                let mut windows = state.windows.lock().unwrap();
                windows.clipboard_width = width;
                windows.clipboard_extent = width;
                drop(windows);
                layout_clipboard(app, false)
            })?;
            let sample = wait_records(
                app,
                &format!(
                    r#"
const p=document.querySelector('.clipboard-panel'),t=p.querySelector('.history-toolbar'),f=p.querySelector('.history-footer'),trigger=t.querySelector('.history-filter-trigger'),pin=t.querySelector('.history-pin'),search=t.querySelector('.history-search');
const box=e=>{{const r=e.getBoundingClientRect();return {{left:r.left,right:r.right,width:r.width,height:r.height}};}};
const icon=trigger.querySelector('.history-symbol, .history-filter-svg');
const hasTooltips=!!p.querySelector('[data-tooltip]');
return {{ready:Math.abs(p.getBoundingClientRect().width-{width})<.1,width:p.getBoundingClientRect().width,search:box(search),trigger:box(trigger),pin:box(pin),count:box(f.querySelector('.history-record-count')),keyboard:box(f.querySelector('.history-shortcuts')),footerHasFilters:!!f.querySelector('.history-filters'),triggerText:trigger.textContent,hasChevron:!!trigger.querySelector('.history-filter-chevron'),hasTooltips,triggerIcon:icon?box(icon):null,triggerSymbol:icon?.dataset?.symbol??null,triggerBg:getComputedStyle(trigger).backgroundColor,filter:trigger.dataset.filter}};
"#
                ),
            )?;
            if sample["footerHasFilters"] != false
                || sample["triggerText"] != ""
                || sample["hasChevron"] != false
                || sample["hasTooltips"] != false
                || sample["triggerSymbol"] != "list.bullet"
                || sample["triggerBg"] != "rgba(0, 0, 0, 0)"
                || sample["search"]["right"].as_f64().unwrap()
                    > sample["trigger"]["left"].as_f64().unwrap() + 0.5
                || sample["trigger"]["right"].as_f64().unwrap()
                    > sample["pin"]["left"].as_f64().unwrap() + 0.5
                || sample["count"]["right"].as_f64().unwrap()
                    > sample["keyboard"]["left"].as_f64().unwrap() + 0.5
            {
                return Err(format!(
                    "toolbar filter or footer layout invalid at {width}: {sample}"
                ));
            }
            if sample["triggerIcon"]["width"] != 14 || sample["triggerIcon"]["height"] != 14 {
                return Err(format!("toolbar filter icon sizing: {sample}"));
            }
            samples.push(sample);
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__kindLayoutQuietSince=performance.now();if(!window.__kindLayoutObserved){window.__kindLayoutObserved=true;for(const ev of ['resize','nami:window-moved','nami:window-resized'])window.addEventListener(ev,()=>{window.__kindLayoutQuietSince=performance.now();});}return true;"#,
        )?;
        wait_records(
            app,
            r#"return {ready:performance.now()-window.__kindLayoutQuietSince>=100};"#,
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('.clipboard-panel .history-filter-trigger').click();return true;"#,
        )?;
        let menu_check = wait_records(
            app,
            r#"
const popover=document.querySelector('.history-filter-popover');
if(!popover)return {ready:false};
const labels=[...popover.querySelectorAll('[role=option]')].map(b=>b.textContent);
const emailFilterIcon=!!popover.querySelector('[data-filter-option="email"] svg.lucide-mail');
const trigger=document.querySelector('.clipboard-panel .history-filter-trigger').getBoundingClientRect();
const rect=popover.getBoundingClientRect();
return {ready:true,labels,emailFilterIcon,width:rect.width,side:popover.dataset.side,belowTrigger:rect.top>=trigger.bottom};
"#,
        )?;
        if menu_check["labels"]
            != serde_json::json!([
                "All Types",
                "Tags",
                "Text",
                "Images",
                "Files",
                "Links",
                "Emails",
                "Colors"
            ])
            || menu_check["emailFilterIcon"] != true
            || menu_check["side"] != "bottom"
            || menu_check["belowTrigger"] != true
            || menu_check["width"].as_f64().unwrap_or(999.0) > 142.0
        {
            return Err(format!(
                "compact toolbar filter menu mismatch: {menu_check}"
            ));
        }
        samples.push(menu_check);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('.history-filter-popover [data-filter-option="all"]').click();return true;"#,
        )?;
        wait_records(
            app,
            r#"return {ready:!document.querySelector('.history-filter-popover')};"#,
        )?;
        let select_filter = |option_id: &str| -> Result<(), String> {
            evaluate_view_dom(
                app,
                "clipboard",
                r#"document.querySelector('.clipboard-panel .history-filter-trigger').click();return true;"#,
            )?;
            wait_records(
                app,
                &format!(
                    r#"return {{ready:!!document.querySelector('.history-filter-popover [data-filter-option={}]')}};"#,
                    serde_json::to_string(option_id).unwrap()
                ),
            )?;
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"document.querySelector('.history-filter-popover [data-filter-option={}]').click();return true;"#,
                    serde_json::to_string(option_id).unwrap()
                ),
            )?;
            Ok(())
        };
        for (option_id, expected) in [
            ("text", vec!["kind-text-favorite", "kind-text-ordinary"]),
            ("image", vec!["kind-image-blank", "kind-image-text"]),
            ("files", vec!["kind-files"]),
            ("link", vec!["kind-link"]),
            ("email", vec!["kind-email"]),
            ("color", vec!["kind-color"]),
        ] {
            select_filter(option_id)?;
            let expected = serde_json::to_string(&expected).unwrap();
            samples.push(wait_records(app,&format!(r#"const p=document.querySelector('.clipboard-panel'),t=p.querySelector('.history-filter-trigger'),ids=[...p.querySelectorAll('.history-row:not([hidden])')].map(r=>r.dataset.recordId).sort(),total=p.querySelector('.history-record-count').textContent,bg=t&&getComputedStyle(t).backgroundColor;return {{ready:JSON.stringify(ids)===JSON.stringify({expected}.sort())&&total===`${{ids.length}} ${{ids.length===1?'record':'records'}}`&&t?.dataset.filter==={option_id:?}&&bg==='rgba(0, 0, 0, 0)',ids,total,bg}};"#))?);
        }
        select_filter("favorites")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const input=document.querySelector('.clipboard-panel .history-search input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'Needle');input.dispatchEvent(new Event('input',{bubbles:true}));return true;"#,
        )?;
        for (option_id, id) in [
            ("text", "kind-text-favorite"),
            ("image", "kind-image-text"),
            ("files", "kind-files"),
            ("link", "kind-link"),
            ("email", "kind-email"),
        ] {
            select_filter(option_id)?;
            samples.push(wait_records(app,&format!(r#"const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];return {{ready:rows.length===1&&rows[0].dataset.recordId==='{id}'&&p.querySelector('.history-record-count').textContent==='1 record'&&p.querySelector('.history-filter-trigger')?.dataset.filter==={option_id:?},id:rows[0]?.dataset.recordId,total:p.querySelector('.history-record-count').textContent,filter:p.querySelector('.history-filter-trigger')?.dataset.filter,query:p.querySelector('.history-search input').value}};"#))?);
        }
        // Hide and reopen while filtered + searching: retain selected type/favorites and clear query.
        let hide_and_reopen = |label: &str| -> Result<(), String> {
            let before = app
                .state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .records_session;
            on_main(app, hide_after_clipboard_use)?;
            if app
                .state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .records_session
                == before
            {
                return Err(format!(
                    "hiding clipboard during {label} check did not advance records_session"
                ));
            }
            on_main(app, |app| resume_navigation(app, "clipboard"))
        };
        select_filter("image")?;
        wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];return {ready:rows.length===1&&rows[0].dataset.recordId==='kind-image-text'&&p.querySelector('.history-filter-trigger')?.dataset.filter==='image'&&p.querySelector('.history-search input')?.value==='Needle',phase:'before-hide-image-search',rows:rows.map(r=>r.dataset.recordId),filter:p.querySelector('.history-filter-trigger')?.dataset.filter,query:p.querySelector('.history-search input')?.value};"#,
        )?;
        hide_and_reopen("image filter")?;
        samples.push(wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),ids=[...p.querySelectorAll('.history-row:not([hidden])')].map(r=>r.dataset.recordId).sort(),total=p.querySelector('.history-record-count')?.textContent,filter=p.querySelector('.history-filter-trigger')?.dataset.filter,query=p.querySelector('.history-search input')?.value;return {ready:!!p.dataset.focusReady&&JSON.stringify(ids)==='["kind-image-blank","kind-image-text"]'&&total==='2 records'&&filter==='image'&&query==='',phase:'reopen-retains-image-filter-and-clears-query',ids,total,filter,query};"#,
        )?);
        select_filter("favorites")?;
        wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),ids=[...p.querySelectorAll('.history-row:not([hidden])')].map(r=>r.dataset.recordId).sort();return {ready:JSON.stringify(ids)==='["kind-files","kind-image-blank","kind-image-text","kind-text-favorite"]'&&p.querySelector('.history-filter-trigger')?.dataset.filter==='favorites',phase:'before-hide-favorites',ids,filter:p.querySelector('.history-filter-trigger')?.dataset.filter};"#,
        )?;
        hide_and_reopen("favorites filter")?;
        samples.push(wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),ids=[...p.querySelectorAll('.history-row:not([hidden])')].map(r=>r.dataset.recordId).sort(),total=p.querySelector('.history-record-count')?.textContent,filter=p.querySelector('.history-filter-trigger')?.dataset.filter,query=p.querySelector('.history-search input')?.value;return {ready:!!p.dataset.focusReady&&JSON.stringify(ids)==='["kind-files","kind-image-blank","kind-image-text","kind-text-favorite"]'&&total==='4 records'&&filter==='favorites'&&query==='',phase:'reopen-retains-favorites-filter',ids,total,filter,query};"#,
        )?);
        select_filter("all")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const input=document.querySelector('.clipboard-panel .history-search input');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,'');input.dispatchEvent(new Event('input',{bubbles:true}));return true;"#,
        )?;
        let rows_check = wait_records_attempts(
            app,
            r#"
const p=document.querySelector('.clipboard-panel'),rows=[...p.querySelectorAll('.history-row:not([hidden])')];
const headerless=rows.every(row=>!row.querySelector('.history-row-heading')&&!row.querySelector('.history-action'));
const icons=[...p.querySelectorAll('.history-toolbar .history-symbol, .history-footer .history-symbol')].map(i=>({width:getComputedStyle(i).width,height:getComputedStyle(i).height}));
return {ready:rows.length===8&&headerless,rowCount:rows.length,headerless,icons};
"#,
            1500,
        )?;
        if rows_check["icons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|icon| icon["width"] != "14px" || icon["height"] != "14px")
        {
            return Err(format!("record icon sizing: {rows_check}"));
        }
        samples.push(rows_check);
        for (id, expected_format) in [
            ("kind-link", "Link"),
            ("kind-email", "Email"),
            ("kind-color", "Color"),
        ] {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
const button=document.querySelector('.clipboard-panel .records-details');
const invoke=window.__TAURI_INTERNALS__.invoke,recordId={id:?};
if(button.getAttribute('aria-expanded')==='true')invoke('clipboard_details_select',{{recordId,browsing:true}});
else invoke('records_details_toggle',{{recordId}});
return true;
"#
                ),
            )?;
            samples.push(wait_dom(
                app,
                &format!(
                    r#"const pane=document.querySelector('.clipboard-detail'),type=pane?.querySelector('.clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent,hasTranslate=!!pane?.querySelector('[data-action="translate"]');return {{ready:type==={expected_format:?}&&!hasTranslate,id:{id:?},type,hasTranslate}};"#
                ),
            )?);
        }
        for id in ["kind-image-text", "kind-image-blank"] {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
const button=document.querySelector('.clipboard-panel .records-details');
const invoke=window.__TAURI_INTERNALS__.invoke,recordId={id:?};
if(button.getAttribute('aria-expanded')==='true')invoke('clipboard_details_select',{{recordId,browsing:true}});
else invoke('records_details_toggle',{{recordId}});
return true;
"#
                ),
            )?;
            let detail = wait_dom(
                app,
                r#"
const pane=document.querySelector('.clipboard-detail'),image=!!pane?.querySelector('.clipboard-detail-content .clipboard-image-preview');
const index=!!pane?.querySelector('.clipboard-image-index-action'),ocr=!!pane?.querySelector('[data-action=ocr]'),translate=!!pane?.querySelector('[data-action=translate]:not([aria-hidden=true]) button:not(:disabled)');
const status=['Image text not indexed','No text recognized','Image text is searchable'].find(text=>pane?.textContent.includes(text));
return {ready:image&&!status&&!index&&!ocr&&!translate,image,status,index,ocr,translate};
"#,
            )?;
            samples.push(detail);
        }
        evaluate_view_dom(
            app,
            "clipboard",
            "document.querySelector('.clipboard-panel .records-details').click();return true;",
        )?;
        if crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst) != before_browsing {
            return Err("opening the clipboard list or details invoked Vision".into());
        }

        let version = app
            .state::<AppState>()
            .clipboard_version
            .load(Ordering::SeqCst);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__kindIpc={done:false};(async()=>{try { const invoke=window.__TAURI_INTERNALS__.invoke;const blank=await invoke('clipboard_record_has_text',{recordId:'kind-image-blank'}),image=await invoke('clipboard_record_has_text',{recordId:'kind-image-text'});let blankTranslateRejected=false,retiredOcrRejected=false,excludedSubtypesRejected=true;try{await invoke('clipboard_record_process',{recordId:'kind-image-blank',action:'translate'});}catch(error){blankTranslateRejected=error==='ocr_no_text';}try{await invoke('clipboard_record_process',{recordId:'kind-image-text',action:'ocr'});}catch(error){retiredOcrRejected=error==='invalid_argument';}for(const id of ['kind-link','kind-email','kind-color']){try{await invoke('clipboard_record_process',{recordId:id,action:'translate'});excludedSubtypesRejected=false;}catch(error){if(error!=='invalid_argument')excludedSubtypesRejected=false;}}const emailImg=document.querySelector('.history-row[data-record-id="kind-email"] .clipboard-row-icon-email img.clipboard-email-img');const emailRowImg=!!emailImg&&emailImg.complete&&emailImg.naturalWidth>0;const linkRowSvg=!!document.querySelector('.history-row[data-record-id="kind-link"] .clipboard-row-icon-link .clipboard-link-svg');window.__kindIpc={done:true,blank,image,blankTranslateRejected,retiredOcrRejected,excludedSubtypesRejected,emailRowImg,linkRowSvg};}catch(error){window.__kindIpc={done:true,error:String(error)};}})();return true;"#,
        )?;
        let ipc = wait_records(
            app,
            "return {ready:window.__kindIpc?.done,...window.__kindIpc};",
        )?;
        let probe_only = {
            let state = app.state::<AppState>();
            let database = state.database.lock().unwrap();
            let database = database.as_ref().ok_or("test database")?;
            database
                .clipboard_page("HELLO NAMI", false, None, 100)?
                .total_records
                == 0
                && database.clipboard_page("", false, None, 100)?.total_records == 8
        };
        if ipc["blank"] != false
            || ipc["image"] != true
            || ipc["blankTranslateRejected"] != true
            || ipc["retiredOcrRejected"] != true
            || ipc["excludedSubtypesRejected"] != true
            || ipc["emailRowImg"] != true
            || ipc["linkRowSvg"] != true
            || !probe_only
            || app
                .state::<AppState>()
                .clipboard_version
                .load(Ordering::SeqCst)
                != version
        {
            return Err(format!("OCR detection or invalid-action protection: {ipc}"));
        }
        samples.push(ipc);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"(async()=>{for(const recordId of ['kind-text-favorite','kind-image-text'])await window.__TAURI_INTERNALS__.invoke('clipboard_record_update',{recordId,action:'favorite'});})();return true;"#,
        )?;
        samples.push(wait_records(app, r#"
const p=document.querySelector('.clipboard-panel');
const row=id=>p.querySelector(`[data-record-id="${id}"]`);
const ids=['kind-text-favorite','kind-text-ordinary','kind-image-text'];
const headerless=ids.every(id=>row(id)&&!row(id).querySelector('.history-row-heading')&&!row(id).querySelector('.history-row-actions'));
const textFav=(row('kind-text-favorite')?.querySelector('.history-row-select')?.getAttribute('aria-description')??'').includes('Tagged');
const imageFav=(row('kind-image-text')?.querySelector('.history-row-select')?.getAttribute('aria-description')??'').includes('Tagged');
return {ready:headerless&&textFav&&imageFav,headerless,textFav,imageFav};
"#)?);
        on_main(app, |app| {
            let state = app.state::<AppState>();
            let mut windows = state.windows.lock().unwrap();
            windows.clipboard_detail_visible = false;
            windows.clipboard_detail_translate = false;
            drop(windows);
            apply_translation(app)
        })?;
        wait_motion(app)?;
        samples.push(wait_records(
            app,
            r#"const items=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].map(el=>el.querySelector('.record-menu-label')?.textContent?.trim());if(items.length>0){const ok=items.includes('Paste as Image Text')&&!items.includes('Translate');document.activeElement?.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',code:'Escape',bubbles:true,cancelable:true}));return {ready:ok,imageMenuItems:items};}const row=document.querySelector('.clipboard-panel [data-record-id="kind-image-text"]');row?.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:120,clientY:120}));return {ready:false,hasRow:!!row};"#,
        )?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__TAURI_INTERNALS__.invoke('records_details_toggle',{recordId:'kind-image-text'});return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail');return {ready:!!pane?.querySelector('.clipboard-image-preview')&&!!pane.querySelector('.clipboard-detail-mode [data-tab=text]')&&!pane.querySelector('[data-action="translate"]'),unindexedImageHasNoTranslate:true};"#,
        )?);
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('.clipboard-panel [data-record-id="kind-text-favorite"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:100,clientY:120}));return true;"#,
        )?;
        wait_records(
            app,
            r#"const item=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent?.trim()==='Translate');if(!item)return {ready:false};item.click();return {ready:true};"#,
        )?;
        samples.push(wait_dom(app, r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),error=pane?.querySelector('[role=alert]')?.textContent,tabs=[...(pane?.querySelectorAll('.clipboard-translate-tabs button')??[])].map(b=>b.dataset.tab);return {ready:!!pane&&error==='translation_network_disabled_in_tests'&&tabs.join(',')==='primary,secondary,source',error,tabs};"#)?);
        let translated = wait_dom(
            app,
            &format!(
                r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),source=pane?.querySelector('[data-tab=source]');if(source&&source.getAttribute('aria-selected')!=='true'){{source.click();return {{ready:false}};}}const value=pane?.querySelector('.clipboard-detail-text')?.textContent;return {{ready:value==={},length:value?.length}};"#,
                serde_json::to_string(&full_text).unwrap()
            ),
        )?;
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.clipboard_visible
                || !windows.clipboard_detail_visible
                || !windows.clipboard_detail_translate
                || windows.standalone_translation_visible
            {
                return Err("clipboard Translate failed to open detail translate view".into());
            }
        }
        samples.push(translated);
        wait_motion(app)?;
        // Hovering another clipboard record exits detail translate view and previews that record (aligned with OCR).
        evaluate_view_dom(app, "clipboard", "document.querySelector('.clipboard-panel [data-record-id=\"kind-text-ordinary\"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:60,clientY:160}));return true;")?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detail.querySelector('.clipboard-detail-text')?.textContent==='Ordinary synthetic text',exitedTranslateOnHover:true};"#,
        )?);
        let file_image = root.join(format!("ocr-file-{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&file_image, &text_png).map_err(|_| "fixture image file")?;
        owned_images.push(file_image.clone());
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("test database")?;
            for (id, paths) in [
                ("kind-image-file", vec![file_image.clone()]),
                (
                    "kind-multiple-files",
                    vec![file_image.clone(), root.join("other.png")],
                ),
            ] {
                let text = serde_json::to_string(&paths).map_err(|_| "fixture file list")?;
                database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                    id: id.into(),
                    kind: "files".into(),
                    fingerprint: nami::clipboard::fingerprint("files", text.as_bytes()),
                    text,
                    date: "2099-01-02T00:00:00Z".into(),
                    is_favorite: false,
                    is_pinned: false,
                    source_app: None,
                    image_path: None,
                })?;
            }
        }
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        for id in ["kind-image-file", "kind-multiple-files"] {
            samples.push(wait_records_attempts(
                app,
                &format!(
                    r#"const row=document.querySelector('.clipboard-panel [data-record-id="{id}"]');if(!row)return {{ready:false}};if(row.querySelector('.history-row-actions'))throw Error('file row must omit inline actions');const items=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].map(el=>el.querySelector('.record-menu-label')?.textContent?.trim());if(items.length>0){{const ok=items.includes('Note')&&items.includes('Tag')&&!items.includes('Copy')&&!items.includes('Translate')&&!items.includes('Extract Text');document.activeElement?.dispatchEvent(new KeyboardEvent('keydown',{{key:'Escape',code:'Escape',bubbles:true,cancelable:true}}));return {{ready:ok,id:'{id}',items}};}}row.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:120,clientY:120}}));return {{ready:false}};"#
                ),
                1500,
            )?);
            wait_records(
                app,
                "return {ready:!document.querySelector('.record-context-menu')};",
            )?;
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__fileOcr={done:false};
(async()=>{
  const invoke=window.__TAURI_INTERNALS__.invoke;
  let ocrError=null,translateError=null;
  try { await invoke('clipboard_record_process',{recordId:'kind-image-file',action:'ocr'}); } catch(error) { ocrError=String(error); }
  try { await invoke('clipboard_record_process',{recordId:'kind-image-file',action:'translate'}); } catch(error) { translateError=String(error); }
  const qr=await invoke('clipboard_image_qr_codes',{recordId:'kind-image-file'});
  window.__fileOcr={done:true,ocrError,translateError,qr};
})();
return true;
"#,
        )?;
        let file_ocr = wait_records(
            app,
            "return {ready:window.__fileOcr?.done,...window.__fileOcr};",
        )?;
        if file_ocr["ocrError"] != "invalid_argument"
            || file_ocr["translateError"] != "invalid_argument"
            || file_ocr["qr"] != serde_json::json!([])
        {
            return Err(format!(
                "file records must reject OCR/Translate and skip QR detection: {file_ocr}"
            ));
        }
        samples.push(file_ocr);
        let handle = app.clone();
        let (locked_send, locked_receive) = mpsc::channel();
        let (release_send, release_receive) = tokio::sync::oneshot::channel();
        tauri::async_runtime::spawn(async move {
            let state = handle.state::<AppState>();
            let _lock = state.vision_work.lock().await;
            let _ = locked_send.send(());
            let _ = release_receive.await;
        });
        locked_receive
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "OCR worker lock timeout")?;
        on_main(app, |app| {
            app.state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .records_browsing = true;
            emit_state(app)
        })?;
        let handle = app.clone();
        let (finished_send, finished_receive) = mpsc::channel();
        let before_ocr = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        tauri::async_runtime::spawn(async move {
            let result =
                crate::clipboard_text::process(&handle, "kind-image-text".into(), "index".into())
                    .await;
            let _ = finished_send.send(result);
        });
        wait_records(app, "return {ready:true};")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__ocrBrowse=false;window.__TAURI_INTERNALS__.invoke('clipboard_details_select',{recordId:'kind-text-ordinary',browsing:true}).then(()=>window.__ocrBrowse=true);return true;"#,
        )?;
        wait_records(app, "return {ready:window.__ocrBrowse};")?;
        let _ = release_send.send(());
        finished_receive
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "background OCR timeout")??;
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_ocr {
            return Err("background OCR unexpectedly changed the isolated pasteboard".into());
        }
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if windows.clipboard_detail_id.as_deref() != Some("kind-text-ordinary")
                || windows.clipboard_detail_translate
            {
                return Err("background OCR replaced explicit clipboard navigation".into());
            }
        }
        let saved = app
            .state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("test database")?
            .clipboard_page("HELLO NAMI", false, None, 100)?;
        if saved.total_records != 1
            || !saved
                .records
                .iter()
                .any(|record| record.id == "kind-image-text" && record.text == "Needle image")
        {
            return Err(format!(
                "explicit OCR must not create an automatic text record; got {} records",
                saved.total_records
            ));
        }
        samples.push(serde_json::json!({"backgroundOcrIndexed":true,"browsedRecordRetained":true,"originalImageSearchable":true,"fileExcludedFromOcrSearch":true,"noAutoTextInserted":true}));
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const row=document.querySelector('.clipboard-panel [data-record-id="kind-image-text"]');
row?.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:100,clientY:100}));
return true;
"#,
        )?;
        samples.push(wait_records(app, r#"
const panel=document.querySelector('.record-context-menu');if(!panel)return {ready:false};
const nodes=[...panel.querySelectorAll('[role=menuitem],[role=separator]')];
const width=panel.getBoundingClientRect().width;
const menu=nodes.map(el=>el.getAttribute('role')==='separator'?'/':`${el.querySelector('.record-menu-label')?.textContent.trim()} ${el.querySelector('kbd')?.textContent}`);
const expected=['Paste ↵','Paste as Image Text ⌘↵','/','Tag ⌘D','Pin ⌘I','Note ⌘N','/','Delete ⌘⌫'];
const pinned=document.querySelector('.clipboard-panel .history-pinned');
if(!pinned)return {ready:false};
const empty=pinned.classList.contains('empty');pinned.classList.remove('empty');
const style=getComputedStyle(pinned,'::after'),gradient=style.backgroundImage,height=style.height;
pinned.classList.toggle('empty',empty);
const separators=nodes.filter(el=>el.getAttribute('role')==='separator').map(el=>{const css=getComputedStyle(el);return [css.backgroundImage,css.height]});
return {ready:width===220&&JSON.stringify(menu)===JSON.stringify(expected)&&height==='1px'&&gradient.startsWith('linear-gradient(to right,')&&separators.length===2&&separators.every(([background,size])=>background===gradient&&size===height),imageMenu:menu,menuWidth:width,dividerGradient:gradient,separators};
"#)?);
        // With no external target, Paste can write only the isolated named pasteboard.
        *app.state::<AppState>().target.lock().unwrap() = None;
        let before_paste = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__imageMenuFocus=document.activeElement;
window.__retiredImageSaveKey=false;
window.addEventListener('keydown',e=>{window.__retiredImageSaveKey=e.isTrusted&&e.metaKey&&e.code==='KeyS';},{capture:true,once:true});
return true;
"#,
        )?;
        post_records_key(app, 1, 1 << 20, "s", "s", false)?;
        samples.push(wait_records(app, r#"
const unchanged=document.hasFocus()&&document.activeElement===window.__imageMenuFocus&&!!document.activeElement?.closest('.record-context-menu-keys');
return {ready:window.__retiredImageSaveKey&&unchanged,retiredImageSaveKeyIgnored:unchanged};
"#)?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_paste {
            return Err("retired image save shortcut changed the named pasteboard".into());
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__imageMenuKey=null;
window.addEventListener('keydown',e=>{window.__imageMenuKey=[e.code,e.key,e.metaKey,e.shiftKey];},{capture:true,once:true});
return true;
"#,
        )?;
        let (send, receive) = mpsc::sync_channel(1);
        let view = app.get_webview("clipboard").ok_or("clipboard view")?;
        let listener = view.listen("clipboard_use_failed", move |event| {
            let _ = send.try_send(event.payload().to_owned());
        });
        post_records_key(app, 36, 0, "\r", "\r", false)?;
        samples.push(wait_records(app, r#"
const message=document.querySelector('.clipboard-panel .record-feedback')?.textContent ?? null;
const menuOpen=!!document.querySelector('.record-context-menu');
return {ready:message===null&&!menuOpen,message,menuOpen,key:window.__imageMenuKey,pasteMenuShortcutWithoutExternalTarget:true};
"#)?);
        let failure = receive.recv_timeout(Duration::from_secs(2));
        view.unlisten(listener);
        let failure: serde_json::Value = serde_json::from_str(
            &failure.map_err(|_| "menu Paste did not reach the no-target safety boundary")?,
        )
        .map_err(|error| error.to_string())?;
        if failure["code"] != "target_unavailable"
            || failure["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_paste
        {
            return Err(format!(
                "menu Paste without external target must stay silent without changing pasteboard: {failure}"
            ));
        }
        if evaluate_view_dom(
            app,
            "clipboard",
            "return !!document.querySelector('.clipboard-panel .record-feedback');",
        )? == serde_json::json!(true)
        {
            return Err("menu Paste fallback must not display manual paste notice".into());
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__removedOcrEdit=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_update',{recordId:'kind-image-text',action:'correct_ocr',text:'synthetic replacement'}).then(()=>window.__removedOcrEdit=false,()=>window.__removedOcrEdit=true);
return true;
"#,
        )?;
        samples.push(wait_records(app, "return {ready:window.__removedOcrEdit===true,removedOcrEditRejected:window.__removedOcrEdit};")?);
        let calls = crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst);
        let before_cached_ocr = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const button=document.querySelector('.clipboard-panel .records-details');
const invoke=window.__TAURI_INTERNALS__.invoke;
if(button.getAttribute('aria-expanded')==='true')invoke('clipboard_details_select',{recordId:'kind-image-text',browsing:true});
else invoke('records_details_toggle',{recordId:'kind-image-text'});
return true;
"#,
        )?;
        // Indexed image opens directly into the default Image preview with Image / Text tabs and omits Translate until Text is chosen.
        let image_tabs_ready = wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail');
const preview=pane?.querySelector('.clipboard-image-preview');
const tabs=[...(pane?.querySelectorAll('.clipboard-detail-mode button')??[])];
return {ready:!!preview&&tabs.map(b=>b.dataset.tab).join(',')==='image,text'&&tabs[0]?.getAttribute('aria-selected')==='true'&&!pane?.querySelector('[data-action=ocr]')&&!pane?.querySelector('[data-action=copy]')&&!pane?.querySelector('[data-action=translate]'),tabs:tabs.map(b=>b.textContent)};
"#,
        )?;
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-detail-mode [data-tab=text]').click();return true;"#,
        )?;
        let ocr_detail = wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail');
const text=pane?.querySelector('.clipboard-detail-text')?.textContent;
const preview=pane?.querySelector('.clipboard-image-preview');
const copy=pane?.querySelector('[data-action=copy] button');
const paste=pane?.querySelector('[data-action=paste] button');
const actions=[...(pane?.querySelectorAll('.clipboard-detail-toolbar [data-action]')??[])].map(el=>el.dataset.action);
const meta=pane?.querySelector('.clipboard-detail-metadata')?.textContent??'';
const leadOk=actions.slice(0,3).join(',')==='translate,paste,copy';
return {ready:text==='HELLO NAMI'&&!preview&&!!copy&&!!paste&&leadOk&&meta.includes('Characters')&&!meta.includes('Dimensions'),text,actions};
"#,
        )?;
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_cached_ocr {
            return Err(
                "switching detail image tab to Text unexpectedly changed the isolated pasteboard"
                    .into(),
            );
        }
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail [data-action=copy] button').click();return true;"#,
        )?;
        let copied_ocr = wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail');
const copy=pane?.querySelector('[data-action=copy] button');
const text=pane?.querySelector('.clipboard-detail-text')?.textContent;
return {ready:!!copy?.classList.contains('record-copied')&&text==='HELLO NAMI'};
"#,
        )?;
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? == before_cached_ocr {
            return Err(
                "detail image Text Copy button did not write the isolated pasteboard".into(),
            );
        }
        let saved = app
            .state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("test database")?
            .clipboard_page_filtered("HELLO NAMI", false, Some("text"), None, 10)?;
        if saved.total_records != 1
            || saved
                .records
                .first()
                .is_none_or(|record| record.text != "HELLO NAMI")
        {
            return Err(
                "detail image Text Copy button did not persist the copied text record".into(),
            );
        }
        if crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst) != calls {
            return Err(
                "switching detail image tabs on an indexed image unexpectedly reran Vision".into(),
            );
        }
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-detail-mode [data-tab=image]').click();return true;"#,
        )?;
        let returned_preview = wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail');
const preview=pane?.querySelector('.clipboard-image-preview');
const trigger=pane?.querySelector('.clipboard-image-trigger');
const copy=pane?.querySelector('[data-action=copy] button');
const paste=pane?.querySelector('[data-action=paste] button');
const imgTab=pane?.querySelector('.clipboard-detail-mode [data-tab=image]');
return {ready:!!preview&&!!trigger&&!copy&&!paste&&imgTab?.getAttribute('aria-selected')==='true'};
"#,
        )?;
        samples.push(serde_json::json!({"imageTabsReady":image_tabs_ready,"ocrDetail":ocr_detail,"copiedOcr":copied_ocr,"returnedPreview":returned_preview}));
        // Real macOS WebView + Tauri ACL + AppKit floating preview verification for detail image records.
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-image-trigger')?.click();return true;"#,
        )?;
        let save_shot = |name: &str, bytes: &[u8]| {
            if let Ok(dir) = std::env::var("NAMI_UI_TEST_SCREENSHOT_DIR") {
                let path = std::path::PathBuf::from(dir).join(name);
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(path, bytes);
            }
        };
        let wait_enlarged = |expected: bool| -> bool {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                if crate::platform::enlarged_qr_visible() == expected {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        let image_enlarged = wait_enlarged(true);
        if !image_enlarged {
            let feedback = evaluate_view_dom(
                app,
                "translation",
                r#"return document.querySelector('.clipboard-detail .record-feedback')?.textContent ?? null;"#,
            )?;
            return Err(format!(
                "clicking detail image preview did not open floating preview window (feedback: {feedback})"
            ));
        }
        // Verify Retina logical bitmap sizing, Space dismiss, host-click keep-open, and external-dismiss hide while UNPINNED.
        let previous_pinned = on_main(app, |app| {
            let state = app.state::<AppState>();
            let mut windows = state.windows.lock().unwrap();
            let prev = windows.clipboard_pinned;
            windows.clipboard_pinned = false;
            drop(windows);
            emit_state(app)?;
            Ok(prev)
        })?;
        let (bitmap_w, bitmap_h, display_scale) = on_main(app, |_| {
            crate::platform::test_enlarged_preview_metrics()
                .ok_or_else(|| "missing enlarged bitmap preview metrics".into())
        })?;
        if let Some((png, _)) = on_main(app, |_| {
            Ok(crate::platform::test_snapshot_enlarged_preview_png())
        })? {
            save_shot("01_enlarged_bitmap_dark.png", &png);
        }
        // 1) Space key dismisses enlarged preview cleanly without hiding unpinned clipboard window.
        on_main(app, |_| {
            if !crate::platform::test_send_enlarged_preview_key(49, " ") {
                return Err("failed to send Space key to enlarged preview window".into());
            }
            Ok(())
        })?;
        if !wait_enlarged(false) {
            return Err("Space key did not dismiss enlarged image window".into());
        }
        std::thread::sleep(Duration::from_millis(120));
        if !app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_visible
        {
            return Err("Space key dismiss unexpectedly hid unpinned clipboard window".into());
        }
        // 2) Clicking back onto Nami's own main window while unpinned closes only the preview card, keeping clipboard open.
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-image-trigger')?.click();return true;"#,
        )?;
        if !wait_enlarged(true) {
            let diag = evaluate_view_dom(
                app,
                "translation",
                r#"return {hasTrigger:!!document.querySelector('.clipboard-detail .clipboard-image-trigger'),busy:document.querySelector('.clipboard-detail')?.getAttribute('aria-busy'),feedback:document.querySelector('.clipboard-detail .record-feedback')?.textContent??null};"#,
            )?;
            let regions = app.state::<AppState>().windows.lock().unwrap().clone();
            return Err(format!(
                "re-opening enlarged image preview for host-click check failed (diag={diag}, visible={}, detail={}, id={:?}, translate={})",
                regions.clipboard_visible,
                regions.clipboard_detail_visible,
                regions.clipboard_detail_id,
                regions.clipboard_detail_translate
            ));
        }
        on_main(app, |app| {
            let win = app.get_window("translation").ok_or("translation window")?;
            let _ = win.set_focus();
            Ok(())
        })?;
        if !wait_enlarged(false) {
            return Err("focusing main window did not close enlarged image window".into());
        }
        std::thread::sleep(Duration::from_millis(150));
        if !app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_visible
        {
            return Err("clicking Nami main window hid the unpinned clipboard window".into());
        }
        // 3) Resigning key externally (without main window becoming key) closes preview AND hides unpinned clipboard window.
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-image-trigger')?.click();return true;"#,
        )?;
        if !wait_enlarged(true) {
            let diag = evaluate_view_dom(
                app,
                "translation",
                r#"return {hasTrigger:!!document.querySelector('.clipboard-detail .clipboard-image-trigger'),busy:document.querySelector('.clipboard-detail')?.getAttribute('aria-busy'),feedback:document.querySelector('.clipboard-detail .record-feedback')?.textContent??null};"#,
            )?;
            let regions = app.state::<AppState>().windows.lock().unwrap().clone();
            return Err(format!(
                "re-opening enlarged image preview for external-dismiss check failed (diag={diag}, visible={}, detail={}, id={:?}, translate={})",
                regions.clipboard_visible,
                regions.clipboard_detail_visible,
                regions.clipboard_detail_id,
                regions.clipboard_detail_translate
            ));
        }
        on_main(app, |_| {
            if !crate::platform::test_resign_enlarged_preview_external() {
                return Err(
                    "failed to simulate external resignKeyWindow on enlarged preview".into(),
                );
            }
            Ok(())
        })?;
        if !wait_enlarged(false) {
            return Err("external resignKeyWindow did not close enlarged preview".into());
        }
        let external_hid = {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if !app
                    .state::<AppState>()
                    .windows
                    .lock()
                    .unwrap()
                    .clipboard_visible
                {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        if !external_hid {
            return Err(
                "external dismiss of enlarged preview did not hide unpinned clipboard window"
                    .into(),
            );
        }
        // Hide Nami UI Tests briefly so macOS hands menuBarOwningApplication back to the
        // existing external Regular app, then verify live NSWorkspace + screencaptureui
        // screenshot attribution & exclusion blocking (#4) without touching personal apps.
        on_main(app, |_| {
            crate::platform::test_hide_self_for_external_owner();
            Ok(())
        })?;
        let external_owner_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < external_owner_deadline {
            if on_main(app, |_| {
                Ok(crate::platform::test_has_external_menu_bar_owner())
            })? {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let live_screenshot_exclusion = on_main(app, |_| {
            let result = crate::platform::test_verify_excluded_screenshot_capture();
            crate::platform::test_unhide_self();
            result
        })?;
        samples.push(live_screenshot_exclusion);
        // Re-open clipboard + detail and restore previous pin state for subsequent checks.
        on_main(app, move |app| {
            show(app, "clipboard")?;
            {
                let state = app.state::<AppState>();
                state.windows.lock().unwrap().clipboard_pinned = previous_pinned;
            }
            toggle_record_details(app, Some("kind-image-text".into()))
        })?;
        wait_motion(app)?;
        // Inline SVG smart preview: verify 1:1 viewBox sizing (not 300x150 distortion) and live Dark <-> Light appearance refresh.
        let svg_source =
            r##"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="#0ea5e9"/></svg>"##;
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("test database")?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-svg-text".into(),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint("text", svg_source.as_bytes()),
                text: svg_source.into(),
                date: "2099-01-03T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: Some(serde_json::json!({ "name": "Figma" })),
                image_path: None,
            })?;
        }
        crate::clipboard_runtime::changed(app)?;
        on_main(app, |app| {
            let state = app.state::<AppState>();
            let mut windows = state.windows.lock().unwrap();
            windows.records_browsing = true;
            windows.select_clipboard_detail(Some("kind-svg-text".into()));
            drop(windows);
            emit_state(app)
        })?;
        let svg_meta = wait_dom(
            app,
            r#"
const previewBtn=document.querySelector('.clipboard-detail-toolbar [data-action="preview"] button');
const toolbarMode=document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode');
const rawTab=toolbarMode?.querySelector('[data-tab="raw"]');
const previewTab=toolbarMode?.querySelector('[data-tab="preview"]');
const bodyMode=document.querySelector('.clipboard-detail-content .clipboard-detail-mode');
const textCard=document.querySelector('.clipboard-detail .clipboard-smart-text-card');
const eagerImg=document.querySelector('.clipboard-detail .clipboard-smart-image-trigger');
const sourceText=document.querySelector('.clipboard-detail .clipboard-detail-text')?.textContent??'';
const sizeRow=document.querySelector('.clipboard-detail .clipboard-detail-metadata [data-meta="size"]');
const labels=[...document.querySelectorAll('.clipboard-detail .clipboard-detail-metadata > div > span:first-child')].map(el=>el.textContent??'');
const type=document.querySelector('.clipboard-detail .clipboard-detail-metadata [data-meta="type"] > span:last-child')?.textContent??'';
return {ready:!previewBtn&&!!toolbarMode&&rawTab?.getAttribute('aria-selected')==='true'&&previewTab?.getAttribute('aria-selected')==='false'&&!bodyMode&&!textCard&&!eagerImg&&sourceText.startsWith('<svg')&&!sizeRow&&labels.join('|')==='Application|Type|Characters|Copied'&&type==='Text',labels,type};
"#,
        )?;
        samples.push(serde_json::json!({"svgDetailLabels": svg_meta["labels"]}));
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail-toolbar > .clipboard-detail-mode [data-tab="preview"]')?.click();return true;"#,
        )?;
        wait_dom(
            app,
            r#"
const trigger=document.querySelector('.clipboard-detail .clipboard-smart-image-trigger');
const img=trigger?.querySelector('img');
const sizeRow=document.querySelector('.clipboard-detail .clipboard-detail-metadata [data-meta="size"]');
return {ready:!!trigger&&!!img&&img.complete&&img.naturalWidth>0&&!sizeRow};
"#,
        )?;
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("04_main_window_detail_svg.png", &png);
            }
        }
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail .clipboard-smart-image-trigger')?.click();return true;"#,
        )?;
        let svg_enlarged = wait_enlarged(true);
        if !svg_enlarged {
            let feedback = evaluate_view_dom(
                app,
                "translation",
                r#"return document.querySelector('.clipboard-detail .record-feedback')?.textContent ?? null;"#,
            )?;
            return Err(format!(
                "clicking detail SVG preview did not open floating preview window (feedback: {feedback})"
            ));
        }
        let (svg_w, svg_h, _) = on_main(app, |_| {
            crate::platform::test_enlarged_preview_metrics()
                .ok_or_else(|| "missing enlarged SVG preview metrics".into())
        })?;
        if (svg_w - svg_h).abs() > 1.5 || svg_w < 360.0 {
            return Err(format!(
                "SVG viewBox 24x24 preview distorted or undersized: {svg_w}x{svg_h} pt"
            ));
        }
        // Verify live Dark -> Light checkerboard refresh on the open NamiQrWindow.
        on_main(app, |_| {
            crate::platform::test_set_app_appearance(Some("dark"));
            Ok(())
        })?;
        std::thread::sleep(Duration::from_millis(80));
        let (dark_png, dark_luma) = on_main(app, |_| {
            crate::platform::test_snapshot_enlarged_preview_png()
                .ok_or_else(|| "dark SVG preview snapshot failed".into())
        })?;
        save_shot("02_enlarged_svg_dark.png", &dark_png);
        on_main(app, |_| {
            crate::platform::test_set_app_appearance(Some("light"));
            Ok(())
        })?;
        std::thread::sleep(Duration::from_millis(120));
        let (light_png, light_luma) = on_main(app, |_| {
            crate::platform::test_snapshot_enlarged_preview_png()
                .ok_or_else(|| "light SVG preview snapshot failed".into())
        })?;
        save_shot("03_enlarged_svg_light.png", &light_png);
        on_main(app, |_| {
            crate::platform::test_set_app_appearance(None);
            crate::platform::hide_enlarged_qr();
            Ok(())
        })?;
        if light_luma <= dark_luma.saturating_add(60) {
            return Err(format!(
                "live appearance switch did not refresh enlarged preview backdrop (dark_luma={dark_luma}, light_luma={light_luma})"
            ));
        }
        samples.push(serde_json::json!({
            "enlargedBitmapSizePt": [bitmap_w, bitmap_h],
            "displayScale": display_scale,
            "enlargedSvgSizePt": [svg_w, svg_h],
            "svgDarkLuma": dark_luma,
            "svgLightLuma": light_luma,
            "spaceDismissKeptClipboardOpen": true,
            "hostClickKeptUnpinnedClipboardOpen": true,
            "externalDismissHidUnpinnedClipboard": true,
        }));
        let svg_has_extra_actions = evaluate_view_dom(
            app,
            "translation",
            r#"return !!document.querySelector('.clipboard-detail .clipboard-detail-content [aria-label="Copy"], .clipboard-detail .clipboard-detail-content [aria-label="Download"]');"#,
        )?;
        if svg_has_extra_actions != serde_json::json!(false) {
            return Err("SVG preview must not render Copy or Download buttons".into());
        }
        samples.push(
            serde_json::json!({"imageEnlarged":true,"svgEnlarged":true,"svgNoExtraActions":true}),
        );
        // Verify shortcuts remain functional after focusing the Detail WebView, and that arrow
        // category switching lands on the first unpinned record (or first pinned if only pinned exist).
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("test database")?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-pinned-fav".into(),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint(
                    "text",
                    b"Pinned favorite for arrow test",
                ),
                text: "Pinned favorite for arrow test".into(),
                date: "2099-01-04T00:00:00Z".into(),
                is_favorite: true,
                is_pinned: true,
                source_app: None,
                image_path: None,
            })?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-unpinned-fav".into(),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint(
                    "text",
                    b"Newest unpinned favorite for arrow test",
                ),
                text: "Newest unpinned favorite for arrow test".into(),
                date: "2099-01-05T00:00:00Z".into(),
                is_favorite: true,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })?;
            database.clipboard_update("kind-files", "pin")?;
            database.clipboard_update("kind-image-file", "pin")?;
            database.clipboard_update("kind-multiple-files", "pin")?;
        }
        crate::clipboard_runtime::changed(app)?;
        wait_records(
            app,
            r#"return {ready:!!document.querySelector('.clipboard-panel [data-record-id="kind-unpinned-fav"]')};"#,
        )?;
        on_main(app, |app| {
            app.get_webview("translation")
                .ok_or("translation webview")?
                .set_focus()
                .map_err(|_| "translation focus")?;
            Ok(())
        })?;
        wait_dom(
            app,
            r#"
const detail=document.querySelector('.clipboard-detail');
if(detail&&document.activeElement!==detail)detail.focus();
return {ready:document.hasFocus()&&!!detail&&detail.getAttribute('aria-busy')==='false'};
"#,
        )?;
        // ⌘P from Detail pane toggles clipboard pin via clipboard_key_forward.
        let pinned_before = evaluate_view_dom(
            app,
            "clipboard",
            r#"return document.querySelector('.clipboard-panel .history-pin')?.getAttribute('aria-pressed')==='true';"#,
        )? == serde_json::json!(true);
        let toggled_state = if pinned_before { "false" } else { "true" };
        let restored_state = if pinned_before { "true" } else { "false" };
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail').dispatchEvent(new KeyboardEvent('keydown',{key:'p',code:'KeyP',metaKey:true,bubbles:true,cancelable:true}));return true;"#,
        )?;
        wait_records(
            app,
            &format!(
                r#"return {{ready:document.querySelector('.clipboard-panel .history-pin')?.getAttribute('aria-pressed')==='{toggled_state}'}};"#
            ),
        )?;
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail').dispatchEvent(new KeyboardEvent('keydown',{key:'p',code:'KeyP',metaKey:true,bubbles:true,cancelable:true}));return true;"#,
        )?;
        wait_records(
            app,
            &format!(
                r#"return {{ready:document.querySelector('.clipboard-panel .history-pin')?.getAttribute('aria-pressed')==='{restored_state}'}};"#
            ),
        )?;
        // Hold Meta then press ⌘N from Detail pane: Note editor opens scoped inside .clipboard-detail-slot
        // and left-pane quick-paste ⌘ badges are immediately suppressed (never stuck).
        evaluate_view_dom(
            app,
            "translation",
            r#"
const detail=document.querySelector('.clipboard-detail');
detail.dispatchEvent(new KeyboardEvent('keydown',{key:'Meta',code:'MetaLeft',metaKey:true,bubbles:true,cancelable:true}));
detail.dispatchEvent(new KeyboardEvent('keydown',{key:'n',code:'KeyN',metaKey:true,bubbles:true,cancelable:true}));
return true;
"#,
        )?;
        wait_dom(
            app,
            r#"return {ready:!!document.querySelector('.clipboard-detail-slot .clipboard-editor-layer [role=dialog]')};"#,
        )?;
        std::thread::sleep(Duration::from_millis(220));
        let stuck_badges = evaluate_view_dom(
            app,
            "clipboard",
            r#"return document.querySelectorAll('.clipboard-panel .clipboard-quick-paste-hint').length;"#,
        )?;
        if stuck_badges != serde_json::json!(0) {
            return Err(format!("left pane kept stuck ⌘ quick-paste badges while Detail Note modal was open: {stuck_badges}"));
        }
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("05_main_window_detail_note_modal.png", &png);
            }
        }
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail-slot .clipboard-editor-layer [role=dialog]')?.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',code:'Escape',bubbles:true,cancelable:true}));return true;"#,
        )?;
        wait_dom(
            app,
            r#"return {ready:!document.querySelector('.clipboard-detail-slot .clipboard-editor-layer')};"#,
        )?;
        // ArrowRight from Detail pane switches to Favorites, returns focus to clipboard list, and focuses first UNPINNED favorite.
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail').dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',code:'ArrowRight',bubbles:true,cancelable:true}));return true;"#,
        )?;
        let fav_arrow = wait_records(
            app,
            r#"
const fav=document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==='favorites';
const active=document.activeElement?.closest('[data-record-id]')?.dataset.recordId??null;
return {ready:fav&&document.hasFocus()&&active==='kind-unpinned-fav',fav,active,focused:document.hasFocus()};
"#,
        )?;
        // ArrowLeft back to All -> first unpinned (kind-unpinned-fav), then ArrowLeft across Colors/Emails/Links to Files (pinned-only -> kind-files).
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowLeft',code:'ArrowLeft',bubbles:true,cancelable:true}));return true;"#,
        )?;
        let all_arrow = wait_records(
            app,
            r#"
const all=document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==='all';
const active=document.activeElement?.closest('[data-record-id]')?.dataset.recordId??null;
return {ready:all&&active==='kind-unpinned-fav',all,active};
"#,
        )?;
        for expected_filter in ["color", "email", "link", "files"] {
            evaluate_view_dom(
                app,
                "clipboard",
                r#"document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowLeft',code:'ArrowLeft',bubbles:true,cancelable:true}));return true;"#,
            )?;
            wait_records(
                app,
                &format!(
                    r#"return {{ready:document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==={expected_filter:?}&&!!document.activeElement?.closest('[data-record-id]')}};"#
                ),
            )?;
        }
        let files_arrow = wait_records(
            app,
            r#"
const files=document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==='files';
const firstPinned=document.querySelector('.clipboard-panel .history-pinned [data-record-id]')?.dataset.recordId??null;
const active=document.activeElement?.closest('[data-record-id]')?.dataset.recordId??null;
return {ready:files&&!!firstPinned&&active===firstPinned,files,firstPinned,active};
"#,
        )?;
        // Return to All via the footer filter dropdown and verify ⌘F from Detail pane focuses the search box.
        select_filter("all")?;
        wait_records(
            app,
            r#"return {ready:document.querySelector('.clipboard-panel .history-filter-trigger')?.dataset.filter==='all'};"#,
        )?;
        on_main(app, |app| {
            app.get_webview("translation")
                .ok_or("translation webview")?
                .set_focus()
                .map_err(|_| "translation focus")?;
            Ok(())
        })?;
        wait_dom(
            app,
            r#"
const detail=document.querySelector('.clipboard-detail');
if(detail&&document.activeElement!==detail)detail.focus();
return {ready:document.hasFocus()&&!!detail&&detail.getAttribute('aria-busy')==='false'};
"#,
        )?;
        evaluate_view_dom(
            app,
            "translation",
            r#"document.querySelector('.clipboard-detail').dispatchEvent(new KeyboardEvent('keydown',{key:'f',code:'KeyF',metaKey:true,bubbles:true,cancelable:true}));return true;"#,
        )?;
        let detail_cmd_f = wait_records(
            app,
            r#"
const search=document.querySelector('.clipboard-panel .history-search input');
return {ready:document.hasFocus()&&document.activeElement===search,focused:document.hasFocus()};
"#,
        )?;
        samples.push(serde_json::json!({
            "detailShortcutsForwarded": true,
            "favArrow": fav_arrow,
            "allArrow": all_arrow,
            "filesArrow": files_arrow,
            "detailCmdF": detail_cmd_f,
        }));
        // Restore detail selection back to kind-image-text for subsequent Translate assertion.
        on_main(app, |app| {
            let state = app.state::<AppState>();
            let mut windows = state.windows.lock().unwrap();
            windows.records_browsing = true;
            windows.select_clipboard_detail(Some("kind-image-text".into()));
            drop(windows);
            emit_state(app)
        })?;
        records_mode(app, "clipboard")?;
        wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail');
const textTab=pane?.querySelector('.clipboard-detail-mode [data-tab=text]');
if(!pane||!textTab)return {ready:false};
if(textTab.getAttribute('aria-selected')!=='true'){
  if(pane.querySelector('[data-action="translate"]'))return {ready:false,unexpectedImageTranslate:true};
  textTab.click();
  return {ready:false};
}
const btn=pane.querySelector('[data-action="translate"] button:not(:disabled)');
if(btn){btn.click();return {ready:true};}
return {ready:false};
"#,
        )?;
        wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');
const dispatched=pane?.querySelector('[role=alert]')?.textContent==='translation_network_disabled_in_tests';
const retry=[...pane?.querySelectorAll('button')??[]].some(b=>b.textContent==='Retry');
return {ready:dispatched&&retry,translationAttempted:dispatched,hasRetry:retry};
"#,
        )?;
        wait_motion(app)?;
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("09_translate_pane_error_retry.png", &png);
            }
        }
        samples.push(wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');
const tab=pane?.querySelector('[data-tab=source]');
if(tab&&tab.getAttribute('aria-selected')!=='true'){tab.click();return {ready:false};}
const source=pane?.querySelector('.clipboard-detail-text')?.textContent;
return {ready:source==='HELLO NAMI',cachedTranslationSource:source,translationAttempted:true};
"#,
        )?);
        if crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst) != calls {
            return Err("extracting or translating cached text reran Vision".into());
        }
        samples.push(serde_json::json!({"extractedIndexedText":true,"additionalVisionCalls":0}));
        // End-to-end polymorphic ⌘↵ smoke: unindexed OCR image, QR-only image, blank image,
        // single image file (path only, never OCR), missing file (silent no-op), and zero floating captions.
        let ocr_cmd_png = on_main(app, |_| {
            clipboard_text_image(760.0, 180.0, Some("CMD RETURN OCR 42"), None)
        })?;
        let qr_cmd_png = on_main(app, |_| {
            Ok(crate::platform::synthetic_qr_png(
                "https://example.test/cmd-return-qr",
            ))
        })?;
        let (ocr_cmd_path, ocr_created) =
            nami::clipboard::store_image_with_status(&root, &ocr_cmd_png, "png")?;
        if ocr_created {
            owned_images.push(root.join(&ocr_cmd_path));
        }
        let (qr_cmd_path, qr_created) =
            nami::clipboard::store_image_with_status(&root, &qr_cmd_png, "png")?;
        if qr_created {
            owned_images.push(root.join(&qr_cmd_path));
        }
        let missing_file_path = root.join(format!("missing-cmd-file-{}.txt", uuid::Uuid::new_v4()));
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("test database")?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-cmd-ocr-image".into(),
                kind: "image".into(),
                fingerprint: nami::clipboard::fingerprint("image", &ocr_cmd_png),
                text: String::new(),
                date: "2099-02-01T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(ocr_cmd_path),
            })?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-cmd-qr-image".into(),
                kind: "image".into(),
                fingerprint: nami::clipboard::fingerprint("image", &qr_cmd_png),
                text: String::new(),
                date: "2099-02-02T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(qr_cmd_path),
            })?;
            let missing_json =
                serde_json::to_string(&[&missing_file_path]).map_err(|_| "missing fixture")?;
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "kind-cmd-missing-file".into(),
                kind: "files".into(),
                fingerprint: nami::clipboard::fingerprint("files", missing_json.as_bytes()),
                text: missing_json,
                date: "2099-02-03T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })?;
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const list=document.querySelector('.clipboard-panel .history-list');if(list)list.scrollTop=0;return true;"#,
        )?;
        crate::clipboard_runtime::changed(app)?;
        // Close attached translate pane and clear target so paste stops cleanly after writing isolated pasteboard.
        on_main(app, |app| {
            *app.state::<AppState>().target.lock().unwrap() = None;
            close_clipboard_translation(app)
        })?;
        records_mode(app, "clipboard")?;
        wait_records(
            app,
            r#"const list=document.querySelector('.clipboard-panel .history-list');return {ready:!!document.querySelector('.clipboard-panel [data-record-id="kind-cmd-missing-file"]'),scrollTop:list?.scrollTop??null,rows:[...document.querySelectorAll('.clipboard-panel [data-record-id]')].map(el=>el.dataset.recordId)};"#,
        )?;
        let dispatch_cmd_return_no_target = |record_id: &str| -> Result<(), String> {
            let (send, receive) = mpsc::sync_channel(1);
            let view = app.get_webview("clipboard").ok_or("clipboard view")?;
            let listener = view.listen("clipboard_use_failed", move |event| {
                let _ = send.try_send(event.payload().to_owned());
            });
            let before_ver = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
const btn=document.querySelector('.clipboard-panel [data-record-id='+CSS.escape({record_id:?})+'] .history-row-select');
if(!btn)throw Error('missing row '+{record_id:?});
btn.focus();
btn.dispatchEvent(new KeyboardEvent('keydown',{{key:'Enter',code:'Enter',metaKey:true,bubbles:true,cancelable:true}}));
return true;
"#
                ),
            )?;
            let failure = receive.recv_timeout(Duration::from_secs(10));
            view.unlisten(listener);
            let failure: serde_json::Value = serde_json::from_str(&failure.map_err(|_| {
                format!("⌘↵ on {record_id} did not reach no-target safety boundary")
            })?)
            .map_err(|error| error.to_string())?;
            if failure["code"] != "target_unavailable"
                || failure["copyStatus"] != "not_written"
                || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != before_ver
            {
                return Err(format!(
                    "⌘↵ on {record_id} violated silent no-target protection: {failure}"
                ));
            }
            Ok(())
        };
        let dispatch_cmd_return = |record_id: &str| -> Result<(), String> {
            evaluate_view_dom(
                app,
                "clipboard",
                &format!(
                    r#"
const btn=document.querySelector('.clipboard-panel [data-record-id='+CSS.escape({record_id:?})+'] .history-row-select');
if(!btn)throw Error('missing row '+{record_id:?});
btn.focus();
btn.dispatchEvent(new KeyboardEvent('keydown',{{key:'Enter',code:'Enter',metaKey:true,bubbles:true,cancelable:true}}));
return true;
"#
                ),
            )?;
            Ok(())
        };
        // 1) Unindexed OCR image -> ⌘↵ runs Vision OCR, persists index, stays silent without target.
        let vision_before_cmd = crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst);
        dispatch_cmd_return_no_target("kind-cmd-ocr-image")?;
        let vision_after_first = crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst);
        if vision_after_first != vision_before_cmd + 1 {
            return Err(format!(
                "expected 1 Vision call for unindexed OCR paste, got {}",
                vision_after_first - vision_before_cmd
            ));
        }
        let ocr_pasted = app
            .state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("test database")?
            .clipboard_ocr_text("kind-cmd-ocr-image")?
            .ok_or("missing persisted OCR text after ⌘↵")?;
        if !ocr_pasted.contains("CMD RETURN OCR 42") {
            return Err(format!(
                "unexpected OCR text {ocr_pasted:?}, expected substring \"CMD RETURN OCR 42\""
            ));
        }
        // Second ⌘↵ hits DB cache with 0 additional Vision calls.
        dispatch_cmd_return_no_target("kind-cmd-ocr-image")?;
        if crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst) != vision_after_first {
            return Err("second ⌘↵ on indexed OCR image unexpectedly reran Vision".into());
        }
        // 2) QR-only image (no OCR text) -> ⌘↵ must not fall back to QR payload; returns ocr_no_text without modifying clipboard, while detail QR detection still works.
        let ver_before_qr = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__cmdQr=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'kind-cmd-qr-image',action:'pasteOcr'})
  .then(r=>window.__cmdQr=r,e=>window.__cmdQr={error:String(e)});
return true;
"#,
        )?;
        let qr_res = wait_records(app, "return {ready:!!window.__cmdQr,...window.__cmdQr};")?;
        if qr_res["code"] != "ocr_no_text"
            || qr_res["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != ver_before_qr
        {
            return Err(format!(
                "QR-only image pasteOcr unexpectedly pasted or modified pasteboard: {qr_res}"
            ));
        }
        let qr_extracted = {
            let (operation, session, started_visible) = {
                let state = app.state::<AppState>();
                let op = state.operation.load(Ordering::SeqCst);
                let regions = state.windows.lock().unwrap();
                (op, regions.records_session, regions.clipboard_visible)
            };
            tauri::async_runtime::block_on(crate::clipboard_text::extract_for_paste(
                app,
                "kind-cmd-qr-image".into(),
                operation,
                session,
                started_visible,
            ))?
        };
        if qr_extracted.is_some() {
            return Err(format!(
                "QR-only image extract_for_paste should return None, got {qr_extracted:?}"
            ));
        }
        let qr_detail_codes = tauri::async_runtime::block_on(
            crate::clipboard_text::detail_qr_codes(app, "kind-cmd-qr-image".into()),
        )?;
        if !qr_detail_codes
            .iter()
            .any(|code| code.contains("https://example.test/cmd-return-qr"))
        {
            return Err(format!(
                "QR detail detection broke for kind-cmd-qr-image: {qr_detail_codes:?}"
            ));
        }
        // 3) Single image file (kind=files) -> ⌘↵ resolves path only, never OCR text.
        let vision_before_file = crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst);
        let expected_file_path = file_image.to_string_lossy().into_owned();
        dispatch_cmd_return_no_target("kind-image-file")?;
        if crate::clipboard_text::VISION_CALLS.load(Ordering::SeqCst) != vision_before_file {
            return Err("single image file ⌘↵ unexpectedly invoked Vision".into());
        }
        let file_pasted = tauri::async_runtime::block_on(async {
            let state = app.state::<AppState>();
            let _write = state.clipboard_writes.lock().await;
            crate::clipboard_runtime::payload(
                app,
                "kind-image-file".into(),
                crate::clipboard_runtime::PayloadMode::FilePaths,
            )
            .await
        })?;
        let file_pasted = match file_pasted {
            crate::platform::ClipboardPayload::Text(text) => text,
            other => return Err(format!("unexpected file path payload: {other:?}")),
        };
        if file_pasted != expected_file_path {
            return Err(format!(
                "single image file ⌘↵ resolved {file_pasted:?}, expected exact path {expected_file_path:?}"
            ));
        }
        // 4) Blank image (no OCR, no QR) -> ⌘↵ leaves pasteboard unchanged and shows no feedback.
        let ver_before_blank = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__cmdBlank=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'kind-image-blank',action:'pasteOcr'})
  .then(r=>window.__cmdBlank=r,e=>window.__cmdBlank={error:String(e)});
return true;
"#,
        )?;
        let blank_res = wait_records(
            app,
            "return {ready:!!window.__cmdBlank,...window.__cmdBlank};",
        )?;
        if blank_res["code"] != "ocr_no_text"
            || blank_res["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != ver_before_blank
        {
            return Err(format!(
                "blank image pasteOcr did not stay silent: {blank_res}"
            ));
        }
        // 5) Missing file -> Enter (paste) fails without modifying pasteboard; ⌘↵ (pastePaths) still pastes path text.
        let ver_before_missing = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__cmdMissing=null;
window.__TAURI_INTERNALS__.invoke('clipboard_record_use',{recordId:'kind-cmd-missing-file',action:'paste'})
  .then(r=>window.__cmdMissing=r,e=>window.__cmdMissing={error:String(e)});
return true;
"#,
        )?;
        let missing_res = wait_records(
            app,
            "return {ready:!!window.__cmdMissing,res:window.__cmdMissing};",
        )?;
        if missing_res["res"]["code"] != "clipboard_file_missing"
            || missing_res["res"]["copyStatus"] != "not_written"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != ver_before_missing
        {
            return Err(format!(
                "missing file paste did not keep pasteboard unchanged: {missing_res}"
            ));
        }
        dispatch_cmd_return("kind-cmd-missing-file")?;
        std::thread::sleep(Duration::from_millis(120));
        let no_captions = evaluate_view_dom(
            app,
            "clipboard",
            "return !document.querySelector('.record-feedback') && !document.querySelector('.record-feedback-live');",
        )? == serde_json::json!(true)
            && evaluate_view_dom(
                app,
                "translation",
                "return !document.querySelector('.record-feedback') && !document.querySelector('.record-feedback-live');",
            )? == serde_json::json!(true);
        if !no_captions {
            return Err("floating record-feedback caption unexpectedly rendered".into());
        }
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("08_missing_file_silent.png", &png);
            }
        }
        // 6) Verify image & file context menus show ⌘↵ on Paste as Image Text / Paste as Path.
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="kind-cmd-ocr-image"]');row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:120}));return true;"#,
        )?;
        let img_menu = wait_records(
            app,
            r#"
const menu=document.querySelector('.clipboard-context-menu');
if(!menu)return {ready:false};
const item=[...menu.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Paste as Image Text');
const iconRect=item?.querySelector('svg, .history-symbol')?.getBoundingClientRect();
const labelRect=item?.querySelector('.record-menu-label')?.getBoundingClientRect();
const iconGap=iconRect&&labelRect?(labelRect.left-iconRect.right):-999;
return {ready:!!item&&item.querySelector('kbd')?.textContent==='⌘↵'&&iconGap>=3.5,shortcut:item?.querySelector('kbd')?.textContent??null,iconGap};
"#,
        )?;
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("06_image_context_menu.png", &png);
            }
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));return true;"#,
        )?;
        wait_records(
            app,
            "return {ready:!document.querySelector('.clipboard-context-menu')};",
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="kind-image-file"]');row.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:120}));return true;"#,
        )?;
        let file_menu = wait_records(
            app,
            r#"
const menu=document.querySelector('.clipboard-context-menu');
if(!menu)return {ready:false};
const item=[...menu.querySelectorAll('[role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent==='Paste as Path');
return {ready:!!item&&item.querySelector('kbd')?.textContent==='⌘↵',shortcut:item?.querySelector('kbd')?.textContent??null};
"#,
        )?;
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("07_file_context_menu.png", &png);
            }
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));document.querySelector('.clipboard-panel .history-list')?.scrollTo(0,0);return true;"#,
        )?;
        wait_records(
            app,
            "return {ready:!document.querySelector('.clipboard-context-menu')};",
        )?;
        // 7) Rich text dark-mode contrast verification + live screenshot.
        {
            let state = app.state::<AppState>();
            let mut database = state.database.lock().unwrap();
            let database = database.as_mut().ok_or("test database")?;
            let formatting = nami::clipboard::ClipboardTextFormatting {
                html: Some(
                    br#"<p style="color:#000000">Dark-mode readable rich text paragraph</p><p><span style="background-color:#fef08a;color:#000000">Preserved yellow highlight</span></p><p><span style="background-color:#ffff00">Yellow highlight without explicit color</span></p>"#
                        .to_vec(),
                ),
                rtf: None,
            };
            let rich_record = nami::clipboard::ClipboardRecord {
                id: "kind-rich-dark".into(),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint(
                    "text",
                    b"Dark-mode readable rich text paragraph",
                ),
                text: "Dark-mode readable rich text paragraph\nPreserved yellow highlight".into(),
                date: "2099-02-04T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: Some(serde_json::json!({ "name": "Notes" })),
                image_path: None,
            };
            database.clipboard_insert_capture(&rich_record, None, Some(&formatting))?;
        }
        crate::clipboard_runtime::changed(app)?;
        wait_records(
            app,
            r#"return {ready:!!document.querySelector('.clipboard-panel [data-record-id="kind-rich-dark"]')};"#,
        )?;
        on_main(app, |app| {
            crate::platform::test_set_app_appearance(Some("dark"));
            let state = app.state::<AppState>();
            let mut windows = state.windows.lock().unwrap();
            windows.clipboard_detail_visible = true;
            windows.records_browsing = true;
            windows.select_clipboard_detail(Some("kind-rich-dark".into()));
            drop(windows);
            emit_state(app)
        })?;
        let rich_dark = wait_dom(
            app,
            r#"
const text=document.querySelector('.clipboard-detail .clipboard-detail-text');
const rich=document.querySelector('.clipboard-detail .clipboard-detail-rich');
if(!text||rich)return {ready:false};
const textColor=getComputedStyle(text).color;
return {ready:!!textColor&&textColor!=='rgb(0, 0, 0)',textColor};
"#,
        )?;
        let detail_list_highlight = wait_records(
            app,
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="kind-rich-dark"]');return {ready:!!row&&row.hasAttribute('data-record-target'),highlighted:row?.hasAttribute('data-record-target')??false};"#,
        )?;
        samples.push(detail_list_highlight);
        std::thread::sleep(Duration::from_millis(120));
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("10_detail_richtext_dark.png", &png);
            }
        }
        // 8) Light-mode image context menu visual check.
        on_main(app, |_| {
            crate::platform::test_set_app_appearance(Some("light"));
            Ok(())
        })?;
        std::thread::sleep(Duration::from_millis(150));
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="kind-cmd-ocr-image"]');row?.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:120}));return true;"#,
        )?;
        wait_records(
            app,
            "return {ready:!!document.querySelector('.clipboard-context-menu')};",
        )?;
        std::thread::sleep(Duration::from_millis(120));
        if let Some(win) = app.get_window("translation") {
            if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                save_shot("16_image_context_menu_light.png", &png);
            }
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.body.dispatchEvent(new PointerEvent('pointerdown',{bubbles:true}));return true;"#,
        )?;
        // 9) Settings window live walkthrough (Clipboard, Storage, HotKey, Privacy, and zh-CN switch).
        on_main(app, |app| {
            crate::platform::test_set_app_appearance(Some("dark"));
            show(app, "settings")
        })?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!!document.querySelector('.settings-sidebar button[aria-label="Clipboard"]')};"#,
        )?;
        let snapshot_settings = |name: &str| {
            std::thread::sleep(Duration::from_millis(160));
            if let Some(win) = app.get_window("settings") {
                if let Some(png) = crate::platform::test_snapshot_window_png(&win) {
                    save_shot(name, &png);
                }
            }
        };
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="Clipboard"]').click();return true;"#,
        )?;
        let clip_settings = wait_view_dom(
            app,
            "settings",
            r#"
const heading=document.querySelector('#settings-page-title')?.textContent;
const noImagesInfo=!document.querySelector('button[aria-label="Images info"]');
const noPaused=!document.body.textContent.includes('Clipboard recording is paused. Resume from the menu bar or Settings');
return {ready:heading==='Clipboard'&&noImagesInfo&&noPaused,heading,noImagesInfo,noPaused};
"#,
        )?;
        snapshot_settings("11_settings_clipboard_en.png");
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.clipboard-rule-edit-trigger[data-rule-value="de.petermaurer.TransientPasteboardType"]')?.click();return true;"#,
        )?;
        let chip_edit_geom = wait_view_dom(
            app,
            "settings",
            r#"
const chip=document.querySelector('.clipboard-ignore-chip-editing');
const input=chip?.querySelector('input');
const inputWidth=input?input.getBoundingClientRect().width:0;
const chipHeight=chip?chip.getBoundingClientRect().height:0;
return {ready:!!input&&inputWidth>=240&&chipHeight<=36,inputWidth,chipHeight};
"#,
        )?;
        samples.push(chip_edit_geom);
        snapshot_settings("19_settings_clipboard_chip_edit.png");
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.clipboard-ignore-chip-editing input')?.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',code:'Escape',bubbles:true,cancelable:true}));return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            "return {ready:!document.querySelector('.clipboard-ignore-chip-editing')};",
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="Storage"]').click();return true;"#,
        )?;
        let storage_alignment = wait_view_dom(
            app,
            "settings",
            r#"
const title=document.querySelector('#settings-page-title')?.textContent;
const total=document.querySelector('.storage-usage-total')?.textContent;
const counts=[...document.querySelectorAll('.storage-usage-count')].map(el=>el.getBoundingClientRect().right);
const spread=counts.length===4?(Math.max(...counts)-Math.min(...counts)):999;
return {ready:title==='Storage'&&total&&total!=='—'&&spread<1.5,total,spread};
"#,
        )?;
        samples.push(storage_alignment);
        snapshot_settings("12_settings_storage_en.png");
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="HotKey"]').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:document.querySelector('#settings-page-title')?.textContent==='HotKey'};"#,
        )?;
        snapshot_settings("13_settings_hotkey_en.png");
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="Privacy & data"]').click();return true;"#,
        )?;
        let privacy_version = wait_view_dom(
            app,
            "settings",
            r#"
const title=document.querySelector('#settings-page-title')?.textContent;
const ver=document.querySelector('.version-row')?.lastElementChild?.textContent??'';
return {ready:title==='Privacy & data'&&ver==='0.1.0',ver};
"#,
        )?;
        snapshot_settings("14_settings_privacy_en.png");
        // Switch locale to zh-CN and verify localized Settings title & HotKey tab ("快捷键"), then restore en.
        evaluate_view_dom(
            app,
            "settings",
            r#"window.__TAURI_INTERNALS__.invoke('locale_set',{locale:'zh-CN'});return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!!document.querySelector('.settings-sidebar button[aria-label="快捷键"]')};"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="快捷键"]').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:document.querySelector('#settings-page-title')?.textContent==='快捷键'};"#,
        )?;
        let zh_title = on_main(app, |app| {
            app.get_window("settings")
                .ok_or("settings window")?
                .title()
                .map_err(|_| "settings title".into())
        })?;
        if zh_title != "Nami · 设置" {
            return Err(format!(
                "Settings native window title was not localized for zh-CN: {zh_title}"
            ));
        }
        snapshot_settings("15_settings_hotkey_zh.png");
        // Verify General tab shows autonym "简体中文" in zh-CN.
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="通用"]').click();return true;"#,
        )?;
        let zh_general = wait_view_dom(
            app,
            "settings",
            r#"const btn=document.querySelector('#interface-language');return {ready:!!btn&&btn.textContent.includes('简体中文'),text:btn?.textContent??''};"#,
        )?;
        samples.push(zh_general);
        snapshot_settings("17_settings_general_zh.png");
        // Verify Record Actions shortcut conflict opens centered SettingsDialog visibly above fold.
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('.settings-sidebar button[aria-label="快捷键"]').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!!document.querySelector('button[aria-label="预览 快捷键"]')};"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('button[aria-label="预览 快捷键"]').click();return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:document.querySelector('button[aria-label="预览 快捷键"]')?.getAttribute('aria-pressed')==='true'};"#,
        )?;
        evaluate_view_dom(
            app,
            "settings",
            r#"window.dispatchEvent(new KeyboardEvent('keydown',{key:'f',code:'KeyF',metaKey:true,bubbles:true,cancelable:true}));return true;"#,
        )?;
        let conflict_dlg = wait_view_dom(
            app,
            "settings",
            r#"const dlg=document.querySelector('dialog[open].settings-dialog');return {ready:!!dlg&&dlg.textContent.includes('快捷键不可用'),text:dlg?.textContent??''};"#,
        )?;
        samples.push(conflict_dlg);
        snapshot_settings("18_settings_hotkey_conflict.png");
        evaluate_view_dom(
            app,
            "settings",
            r#"document.querySelector('dialog[open].settings-dialog button')?.click();window.__TAURI_INTERNALS__.invoke('locale_set',{locale:'en'});return true;"#,
        )?;
        wait_view_dom(
            app,
            "settings",
            r#"return {ready:!!document.querySelector('.settings-sidebar button[aria-label="HotKey"]')};"#,
        )?;
        let _ = on_main(app, |app| hide(app, "settings"));
        samples.push(serde_json::json!({
            "cmdReturnOcrPasted": ocr_pasted,
            "cmdReturnQrNoText": true,
            "cmdReturnFilePathPasted": file_pasted,
            "cmdReturnBlankSilent": true,
            "cmdReturnMissingFileSilent": true,
            "noFloatingFeedbackCaptions": no_captions,
            "imgMenuPasteAsText": img_menu,
            "fileMenuPasteAsPath": file_menu,
            "richDark": rich_dark,
            "clipSettings": clip_settings,
            "privacyVersion": privacy_version,
            "zhSettingsTitle": zh_title,
        }));
        Ok(())
    })();
    let _ = on_main(app, |_| {
        crate::platform::test_set_app_appearance(None);
        crate::platform::hide_enlarged_qr();
        Ok(())
    });
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    for path in owned_images {
        let _ = std::fs::remove_file(path);
    }
    DomCase {
        name: "clipboard kind filters and text actions",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn run_clipboard_translate(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err(
                "clipboard-translate requires the isolated test application identity".into(),
            );
        }
        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        for (id, text, date) in [
            (
                "translate-first",
                "Synthetic clipboard translate first",
                "2099-01-02T00:00:00Z",
            ),
            (
                "translate-second",
                "Synthetic clipboard translate second",
                "2099-01-01T00:00:00Z",
            ),
        ] {
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: id.into(),
                kind: "text".into(),
                text: text.into(),
                date: date.into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: None,
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
            })?;
        }
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        crate::clipboard_runtime::changed(app)?;
        records_mode(app, "clipboard")?;
        wait_records(
            app,
            r#"return {ready:!!document.querySelector('[data-record-id="translate-first"]')&&!!document.querySelector('[data-record-id="translate-second"]')&&!document.querySelector('.history-toolbar [aria-label="Translations"]')&&!document.querySelector('.history-toolbar [aria-label="Clipboard"]')};"#,
        )?;
        // 1. Open detail translate view directly from list-only: [List | Detail(translate)]
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-first"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:100}));return true;"#,
        )?;
        wait_records(
            app,
            r#"const item=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent?.trim()==='Translate');if(!item)return {ready:false};item.click();return {ready:true};"#,
        )?;
        wait_motion(app)?;
        samples.push(wait_dom(
            app,
            r#"
const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');
const actions=[...(pane?.querySelectorAll('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')??[])].map(el=>el.dataset.action);
if(document.querySelector('.clipboard-pane-divider')||document.querySelector('.clipboard-translate-slot'))throw Error('third-pane elements must not exist');
return {ready:!!pane&&pane.getBoundingClientRect().width>=360&&actions.join(',')==='paste,copy,translate,language,engine',width:pane?.getBoundingClientRect().width,actions,mode:'detail-translate'};
"#,
        )?);
        samples.push(wait_records(
            app,
            r#"const row=document.querySelector('[data-record-id="translate-first"]');return {ready:!!row&&!row.querySelector('.history-row-actions')&&row.dataset.translating===undefined,statelessListRow:true};"#,
        )?);
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.clipboard_visible
                || !windows.clipboard_detail_visible
                || !windows.clipboard_detail_translate
                || windows.clipboard_detail_id.as_deref() != Some("translate-first")
                || windows.standalone_translation_visible
            {
                return Err(format!(
                    "expected [List | Detail(translate)] state, got: {windows:?}"
                ));
            }
        }
        // Accidental hover immediately after right-click Translate stays locked before any click/focus change.
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-second"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:40,clientY:120}));return true;"#,
        )?;
        std::thread::sleep(Duration::from_millis(80));
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if !windows.clipboard_detail_translate
                || windows.clipboard_detail_id.as_deref() != Some("translate-first")
            {
                return Err(format!(
                    "hovering right after menu Translate must keep translate-first locked before user click/blur: {windows:?}"
                ));
            }
        }
        // 2. Verify ⌘1 is unhandled in translate view, standalone translation_copy rejects clipboard scope,
        //    and toolbar Copy/Paste buttons work (Copy writes pasteboard, Paste without target stays silent).
        on_main(app, |app| {
            *app.state::<AppState>().target.lock().unwrap() = None;
            app.get_webview("translation")
                .ok_or("missing translation view")?
                .set_focus()
                .map_err(|error| error.to_string())
        })?;
        let version = on_main(app, |_| Ok(crate::platform::clipboard_version()))?;
        samples.push(evaluate_dom(app, r#"
const tab=document.querySelector('.clipboard-detail[data-translate-view="true"] [data-tab="primary"]');
tab.focus();
const key=new KeyboardEvent('keydown',{key:'1',code:'Digit1',metaKey:true,bubbles:true,cancelable:true});
if(!tab.dispatchEvent(key))throw Error('detail translate view must not handle standalone copy shortcut');
window.__attachedCopy=null;
window.__TAURI_INTERNALS__.invoke('translation_copy',{scope:'clipboard',part:'source',sourceText:'Synthetic attached source'}).then(()=>window.__attachedCopy='accepted',error=>window.__attachedCopy=String(error));
return {attachedCopyShortcutUnhandled:true};
"#)?);
        let copy = wait_dom(
            app,
            "return {ready:window.__attachedCopy!==null,error:window.__attachedCopy};",
        )?;
        if copy["error"] != "invalid_argument"
            || on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version
        {
            return Err(format!(
                "clipboard-scope translation_copy must reject without writing: {copy}"
            ));
        }
        samples.push(copy);
        // Switch to Original tab so text is present offline, verify dynamic single-line hover tooltips,
        // silent Paste without target, then Copy.
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),src=pane?.querySelector('[data-tab="source"]');if(src&&src.getAttribute('aria-selected')!=='true'){src.click();return {ready:false};}const actions=[...(pane?.querySelectorAll('.clipboard-detail-toolbar .history-action:not([aria-hidden="true"])')??[])].map(el=>el.dataset.action);const paste=pane?.querySelector('[data-action="paste"] button');return {ready:!!paste&&!paste.disabled&&actions.join(',')==='paste,copy,translate,language,engine',actions};"#,
        )?);
        // Native resize/move notifications arrive asynchronously in WebKit; wait for them to settle
        // past WINDOW_MOVE_SETTLE_MS before dispatching synthetic mouseover without pointermove.
        evaluate_dom(
            app,
            r#"window.__namiTestDetailQuietSince=performance.now();if(!window.__namiTestDetailObserved){window.__namiTestDetailObserved=true;for(const ev of ['resize','nami:window-moving','nami:window-moved','nami:window-resized']){window.addEventListener(ev,()=>{window.__namiTestDetailQuietSince=performance.now();});}}return true;"#,
        )?;
        wait_dom(
            app,
            r#"return {ready:performance.now()-window.__namiTestDetailQuietSince>=100};"#,
        )?;
        evaluate_dom(
            app,
            r#"
window.__tooltipAudit=null;
(async ()=>{
  const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');
  const copy=pane.querySelector('[data-action="copy"] button');
  const paste=pane.querySelector('[data-action="paste"] button');
  if(copy.getAttribute('aria-label')!=='Copy source'||paste.getAttribute('aria-label')!=='Paste source'){
    window.__tooltipAudit={error:`unexpected Source copy/paste labels: ${copy.getAttribute('aria-label')} / ${paste.getAttribute('aria-label')}`};
    return;
  }
  const waitFrame=()=>new Promise(r=>setTimeout(r,20));
  const buttons=[...pane.querySelectorAll('button:not(:disabled)')];
  for(const btn of buttons){
    if(btn.hasAttribute('data-tooltip')){window.__tooltipAudit={error:`unexpected clipboard tooltip attribute on ${btn.getAttribute('aria-label')}`};return;}
    btn.dispatchEvent(new MouseEvent('mouseover',{bubbles:true}));
    await waitFrame();
    if(document.querySelector('.action-tooltip')){window.__tooltipAudit={error:`unexpected clipboard tooltip bubble for ${btn.getAttribute('aria-label')}`};return;}
    btn.dispatchEvent(new MouseEvent('mouseout',{bubbles:true,relatedTarget:document.body}));
    await waitFrame();
  }
  window.__tooltipAudit={checkedButtons:buttons.length,noClipboardTooltips:true};
})().catch(e=>{window.__tooltipAudit={error:String(e)};});
return true;
"#,
        )?;
        let tooltip_audit = wait_dom(
            app,
            r#"return {ready:window.__tooltipAudit!==null,audit:window.__tooltipAudit};"#,
        )?;
        if let Some(error) = tooltip_audit["audit"]["error"].as_str() {
            return Err(format!("detail translate tooltip audit failed: {error}"));
        }
        samples.push(tooltip_audit);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="paste"] button').click();return true;"#,
        )?;
        std::thread::sleep(Duration::from_millis(80));
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? != version {
            return Err(
                "Paste without target unexpectedly modified the isolated pasteboard".into(),
            );
        }
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="copy"] button').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const copyBtn=document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="copy"] button');return {ready:!!copyBtn&&copyBtn.classList.contains('record-copied'),copiedDone:true};"#,
        )?);
        if on_main(app, |_| Ok(crate::platform::clipboard_version()))? == version {
            return Err(
                "Copy button in detail translate view did not write to isolated pasteboard".into(),
            );
        }
        // Copying Original text of an already-stored plain-text record deduplicates instead of creating a 3rd row.
        let total_after_copy = app
            .state::<AppState>()
            .database
            .lock()
            .unwrap()
            .as_ref()
            .ok_or("test database")?
            .clipboard_page("", false, None, 10)?
            .total_records;
        if total_after_copy != 2 {
            return Err(format!(
                "Copy original of existing latest plain-text record must deduplicate (expected 2 records, got {total_after_copy})"
            ));
        }
        // 3. After interacting/clicking in the detail translate view (step 2), hover-browsing another record
        //    automatically works again without losing translate-first's remembered translate view or cached result;
        //    hovering back restores translate-first on Original tab with 0 extra translation requests.
        let revision_before_hover_roundtrip = app
            .state::<AppState>()
            .clipboard_side_translation
            .revision();
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-second"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:50,clientY:130}));return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail'),detailText=detail?.querySelector('.clipboard-detail-text')?.textContent,detailBtn=detail?.querySelector('[aria-label="Translate"]');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detailText==='Synthetic clipboard translate second'&&!!detailBtn&&detailBtn.getAttribute('aria-pressed')===null,detailText,browsedOtherRecordNormally:true};"#,
        )?);
        {
            let state = app.state::<AppState>();
            let windows = state.windows.lock().unwrap();
            if windows.clipboard_detail_translate
                || windows.clipboard_detail_id.as_deref() != Some("translate-second")
            {
                return Err(format!(
                    "hover-browsing another record must show that record's normal preview: {windows:?}"
                ));
            }
        }
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-first"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:40,clientY:60}));return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.querySelector('[data-tab="source"]')?.getAttribute('aria-selected')==='true'&&pane.querySelector('.clipboard-detail-text')?.textContent==='Synthetic clipboard translate first',restoredTranslateOnReturn:true};"#,
        )?);
        let revision_after_hover_roundtrip = app
            .state::<AppState>()
            .clipboard_side_translation
            .revision();
        if revision_after_hover_roundtrip != revision_before_hover_roundtrip {
            return Err(format!(
                "hovering away and back to translate-first must reuse cached translation without re-running (before={revision_before_hover_roundtrip}, after={revision_after_hover_roundtrip})"
            ));
        }
        // 4. Open Engine menu on restored translate-first (Original tab), then click the same list row's
        //    Translate button again -> forces fresh re-translation (stays in translate view, closes menu,
        //    returns to Primary tab, bumps revision); then click detail's Back button to return to preview.
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="engine"] button').click();return true;"#,
        )?;
        wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.querySelector('[data-tab="source"]')?.getAttribute('aria-selected')==='true'&&!!document.querySelector('.language-popover')};"#,
        )?;
        let revision_before_retranslate = app
            .state::<AppState>()
            .clipboard_side_translation
            .revision();
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-first"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:80,clientY:100}));return true;"#,
        )?;
        wait_records(
            app,
            r#"const item=[...document.querySelectorAll('.record-context-menu [role=menuitem]')].find(el=>el.querySelector('.record-menu-label')?.textContent?.trim()==='Translate');if(!item)return {ready:false};item.click();return {ready:true};"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&pane.querySelector('[data-tab="primary"]')?.getAttribute('aria-selected')==='true'&&!document.querySelector('.language-popover')&&!!pane.querySelector('[role=alert]'),listReclickRetranslated:true};"#,
        )?);
        let revision_after_retranslate = app
            .state::<AppState>()
            .clipboard_side_translation
            .revision();
        if revision_after_retranslate <= revision_before_retranslate {
            return Err(format!(
                "re-clicking list Translate must trigger a fresh translation revision (before={revision_before_retranslate}, after={revision_after_retranslate})"
            ));
        }
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="translate"] button').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detail.querySelector('.clipboard-detail-text')?.textContent==='Synthetic clipboard translate first',toggledBackToPreview:true};"#,
        )?);
        samples.push(wait_records(
            app,
            r#"const row=document.querySelector('[data-record-id="translate-first"]');return {ready:!!row&&!row.querySelector('.history-row-actions')&&row.dataset.translating===undefined,closedByBackButton:true};"#,
        )?);
        // 5. Reopen Translate from detail toolbar (verifying direct clean Back icon without green checkmark),
        //    open engine dropdown, verify Cmd+W preserved, 1st Esc closes dropdown, 2nd Esc exits Translate to preview,
        //    then verify Translate persists across hover round-trip and cross-webview Esc from list exits Translate -> next Esc hides clipboard.
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail [data-action="translate"] button').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),btn=pane?.querySelector('[data-action="translate"] button');return {ready:!!pane&&!!btn&&btn.getAttribute('aria-label')==='Back'&&!btn.hasAttribute('data-tooltip')&&!btn.classList.contains('record-copied')&&!btn.classList.contains('record-active')&&!!btn.querySelector('.lucide-undo-2'),detailTranslateBackIcon:true};"#,
        )?);
        wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!pane&&!!pane.querySelector('[role=alert]')};"#,
        )?;
        on_main(app, |app| {
            app.get_webview("translation")
                .ok_or("missing translation view")?
                .set_focus()
                .map_err(|error| error.to_string())
        })?;
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action=engine] button').click();return true;"#,
        )?;
        wait_dom(
            app,
            r#"return {ready:!!document.activeElement?.closest('[role=dialog]')};"#,
        )?;
        post_records_key(app, 13, 1 << 20, "w", "w", false)?;
        wait_motion(app)?;
        samples.push(wait_dom(app, r#"return {ready:!!document.activeElement?.closest('.language-popover')&&!!document.querySelector('.clipboard-detail[data-translate-view="true"]'),commandWPreservedMenu:true};"#)?);
        // 1st Esc closes only engine dropdown
        post_records_key(app, 53, 0, "\u{1b}", "\u{1b}", false)?;
        samples.push(wait_dom(app, r#"const trigger=document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action=engine] button');return {ready:!!trigger&&!document.querySelector('.language-popover')&&document.activeElement===trigger,escapeClosedOnlyMenu:true};"#)?);
        // 2nd Esc exits Translate back to normal detail preview without hiding clipboard
        post_records_key(app, 53, 0, "\u{1b}", "\u{1b}", false)?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detail.querySelector('.clipboard-detail-text')?.textContent==='Synthetic clipboard translate first',escapeExitedTranslate:true};"#,
        )?);
        // Reopen Translate -> verify persistence across hover round-trip + cross-webview Esc from list webview exits Translate
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail [data-action="translate"] button').click();return true;"#,
        )?;
        wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!detail};"#,
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-second"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:44,clientY:124}));return true;"#,
        )?;
        wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detail.querySelector('.clipboard-detail-text')?.textContent==='Synthetic clipboard translate second'};"#,
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"document.querySelector('[data-record-id="translate-first"]').dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:44,clientY:64}));return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail[data-translate-view="true"]');return {ready:!!detail,translatePersistedAcrossHover:true};"#,
        )?);
        on_main(app, |app| {
            app.get_webview("clipboard")
                .ok_or("missing clipboard view")?
                .set_focus()
                .map_err(|error| error.to_string())
        })?;
        post_records_key(app, 53, 0, "\u{1b}", "\u{1b}", false)?;
        samples.push(wait_dom(
            app,
            r#"const detail=document.querySelector('.clipboard-detail');return {ready:!!detail&&detail.dataset.translateView!=='true'&&detail.querySelector('.clipboard-detail-text')?.textContent==='Synthetic clipboard translate first',escapeFromListExitedTranslate:true};"#,
        )?);
        // 6. Image record end-to-end: Image/Text tabs in normal detail + 3-tab image translate returning to default Image preview.
        let root = crate::clipboard_runtime::image_root(app)?;
        let img_png = on_main(app, |_| clipboard_text_fixture(true))?;
        let (img_path, img_created) =
            nami::clipboard::store_image_with_status(&root, &img_png, "png")?;
        let img_fingerprint = nami::clipboard::fingerprint("image", &img_png);
        {
            let state = app.state::<AppState>();
            let mut db = state.database.lock().unwrap();
            let db = db.as_mut().ok_or("test database")?;
            db.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: "translate-image".into(),
                kind: "image".into(),
                text: String::new(),
                date: "2099-01-03T00:00:00Z".into(),
                is_favorite: false,
                is_pinned: false,
                source_app: None,
                image_path: Some(img_path.clone()),
                fingerprint: img_fingerprint.clone(),
            })?;
            db.clipboard_index_image("translate-image", &img_fingerprint, "HELLO NAMI")?;
        }
        crate::clipboard_runtime::changed(app)?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"window.__TAURI_INTERNALS__.invoke('clipboard_details_select',{recordId:'translate-image',browsing:true});return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail');const tabs=[...(pane?.querySelectorAll('.clipboard-detail-mode button')??[])];return {ready:!!pane?.querySelector('.clipboard-image-preview')&&tabs.map(b=>b.dataset.tab).join(',')==='image,text'&&tabs[0]?.getAttribute('aria-selected')==='true'&&!pane?.querySelector('[data-action=copy]')&&!pane?.querySelector('[data-action=translate]'),imageDetailTabs:tabs.map(b=>b.textContent)};"#,
        )?);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail .clipboard-detail-mode [data-tab=text]').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail'),actions=[...(pane?.querySelectorAll('.clipboard-detail-toolbar [data-action]')??[])].map(el=>el.dataset.action),meta=pane?.querySelector('.clipboard-detail-metadata')?.textContent??'';return {ready:pane?.querySelector('.clipboard-detail-text')?.textContent==='HELLO NAMI'&&actions.slice(0,3).join(',')==='translate,paste,copy'&&meta.includes('Characters')&&!meta.includes('Dimensions'),imageTextTabActions:actions};"#,
        )?);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail [data-action="translate"] button').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail[data-translate-view="true"]'),back=pane?.querySelector('[data-action="translate"] button'),tabs=[...(pane?.querySelectorAll('.clipboard-translate-tabs button')??[])].map(b=>b.dataset.tab);return {ready:!!pane&&!!back&&!back.disabled&&tabs.join(',')==='primary,secondary,source'&&pane.querySelector('[data-tab=primary]')?.getAttribute('aria-selected')==='true',imageTranslateTabs:tabs};"#,
        )?);
        evaluate_dom(
            app,
            r#"document.querySelector('.clipboard-detail[data-translate-view="true"] [data-action="translate"] button').click();return true;"#,
        )?;
        samples.push(wait_dom(
            app,
            r#"const pane=document.querySelector('.clipboard-detail');return {ready:!!pane&&pane.dataset.translateView!=='true'&&pane.querySelector('.clipboard-detail-text')?.textContent==='HELLO NAMI'&&pane.querySelector('.clipboard-detail-mode [data-tab=text]')?.getAttribute('aria-selected')==='true',returnedToImageTextTab:true};"#,
        )?);
        if img_created {
            let _ = std::fs::remove_file(root.join(&img_path));
        }
        on_main(app, |app| {
            app.get_webview("clipboard")
                .ok_or("missing clipboard view")?
                .set_focus()
                .map_err(|error| error.to_string())
        })?;
        // Final Esc hides clipboard window
        post_records_key(app, 53, 0, "\u{1b}", "\u{1b}", false)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let visible = app
                .state::<AppState>()
                .windows
                .lock()
                .unwrap()
                .clipboard_visible;
            if !visible {
                break;
            }
            if std::time::Instant::now() >= deadline {
                let windows = app.state::<AppState>().windows.lock().unwrap().clone();
                return Err(format!(
                    "Final Escape after exiting detail modes should hide clipboard window, got: {windows:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        wait_motion(app)?;
        samples.push(serde_json::json!({"escapeHidClipboard":true}));
        Ok(())
    })();
    let _ = on_main(app, |_| {
        crate::platform::test_set_app_appearance(None);
        crate::platform::hide_enlarged_qr();
        Ok(())
    });
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    DomCase {
        name: "clipboard detail translate view",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

fn log_ui_test_phase(phase: &str) {
    if let Ok(path) = std::env::var("NAMI_UI_TEST_PHASE_LOG") {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = writeln!(file, "{{\"phase\":\"{phase}\"}}");
        }
    }
}

fn percentile_ms(values: &[f64], percentile: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = (((sorted.len() - 1) as f64) * percentile).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn count_layer_backings(
    layer: *mut AnyObject,
    total_backing: &mut usize,
    caiosurface_count: &mut usize,
    cgimage_count: &mut usize,
) {
    if layer.is_null() {
        return;
    }
    unsafe {
        unsafe extern "C" {
            fn CFGetTypeID(cf: *const std::ffi::c_void) -> usize;
            fn CFCopyTypeIDDescription(type_id: usize) -> *const std::ffi::c_void;
            fn CFStringGetCStringPtr(
                the_string: *const std::ffi::c_void,
                encoding: u32,
            ) -> *const std::ffi::c_char;
            fn CFStringGetCString(
                the_string: *const std::ffi::c_void,
                buffer: *mut std::ffi::c_char,
                buffer_size: isize,
                encoding: u32,
            ) -> u8;
            fn CFRelease(cf: *const std::ffi::c_void);
        }
        const UTF8: u32 = 0x0800_0100;
        let contents: *mut AnyObject = objc2::msg_send![layer, contents];
        if !contents.is_null() {
            let bounds: objc2_foundation::NSRect = objc2::msg_send![layer, bounds];
            if bounds.size.width > 0.0 && bounds.size.height > 0.0 {
                *total_backing += 1;
                let desc = CFCopyTypeIDDescription(CFGetTypeID(contents.cast()));
                if !desc.is_null() {
                    let direct = CFStringGetCStringPtr(desc, UTF8);
                    let mut buf = [0i8; 64];
                    let ptr = if !direct.is_null() {
                        direct
                    } else if CFStringGetCString(desc, buf.as_mut_ptr(), buf.len() as isize, UTF8)
                        != 0
                    {
                        buf.as_ptr()
                    } else {
                        std::ptr::null()
                    };
                    if !ptr.is_null() {
                        if let Ok(name) = std::ffi::CStr::from_ptr(ptr).to_str() {
                            if name == "CAIOSurface" {
                                *caiosurface_count += 1;
                            } else if name == "CGImage" {
                                *cgimage_count += 1;
                            }
                        }
                    }
                    CFRelease(desc);
                }
            }
        }
        let sublayers: *mut AnyObject = objc2::msg_send![layer, sublayers];
        if !sublayers.is_null() {
            let count: usize = objc2::msg_send![sublayers, count];
            for idx in 0..count {
                let sub: *mut AnyObject = objc2::msg_send![sublayers, objectAtIndex: idx];
                count_layer_backings(sub, total_backing, caiosurface_count, cgimage_count);
            }
        }
    }
}

unsafe fn count_webview_backing_layers(wk: *mut AnyObject) -> (usize, usize, usize) {
    if wk.is_null() {
        return (0, 0, 0);
    }
    let layer: *mut AnyObject = objc2::msg_send![wk, layer];
    let mut total_backing = 0usize;
    let mut caiosurface_count = 0usize;
    let mut cgimage_count = 0usize;
    count_layer_backings(
        layer,
        &mut total_backing,
        &mut caiosurface_count,
        &mut cgimage_count,
    );
    (total_backing, caiosurface_count, cgimage_count)
}

fn wait_webview_backing_layers(
    app: &AppHandle,
    label: &str,
) -> Result<(usize, usize, usize), String> {
    let owned_label = label.to_owned();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        let label_for_main = owned_label.clone();
        let counts = on_main(app, move |app| {
            let view = app
                .get_webview(&label_for_main)
                .ok_or_else(|| format!("missing_webview:{label_for_main}"))?;
            let (tx, rx) = mpsc::sync_channel(1);
            view.with_webview(move |webview| unsafe {
                let wk = webview.inner().cast::<AnyObject>();
                let _ = tx.send(count_webview_backing_layers(wk));
            })
            .map_err(|_| format!("inspect_backing:{label_for_main}"))?;
            rx.try_recv()
                .map_err(|_| format!("inspect_backing_deferred:{label_for_main}"))
        })?;
        if counts.0 > 0 {
            return Ok(counts);
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "webview '{owned_label}' rendered blank (0 backing layers with CAIOSurface/CGImage)"
            ));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn run_memory_reclaim(app: &AppHandle) -> DomCase {
    let mut samples = Vec::new();
    let mut original_database = None;
    let root = std::env::temp_dir().join(format!("nami-reclaim-ui-{}", uuid::Uuid::new_v4()));
    let mut stored_image_path: Option<std::path::PathBuf> = None;
    let result = (|| {
        if app.config().identifier != "dev.local.nami.ui-tests" {
            return Err("memory-reclaim requires an isolated test application identity".into());
        }
        std::fs::create_dir_all(&root).map_err(|_| "fixture")?;
        let local_jpg = root.join("ReclaimPreview.jpg");
        std::fs::write(
            &local_jpg,
            include_bytes!("../../tests/fixtures/clipboard-preview.jpg"),
        )
        .map_err(|_| "fixture")?;
        let wide_bytes = include_bytes!("../../tests/fixtures/clipboard-wide.png");
        let image_root = crate::clipboard_runtime::image_root(app)?;
        let (wide_rel, _) =
            nami::clipboard::store_image_with_status(&image_root, wide_bytes, "png")
                .map_err(|_| "fixture")?;
        stored_image_path = Some(image_root.join(&wide_rel));

        let mut database =
            crate::database::HistoryDatabase::open(std::path::Path::new(":memory:"))?;
        database.clipboard_insert(&nami::clipboard::ClipboardRecord {
            id: "reclaim-image".into(),
            kind: "image".into(),
            text: String::new(),
            date: "2099-01-01T00:05:00Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: Some(wide_rel),
            fingerprint: nami::clipboard::fingerprint("image", wide_bytes),
        })?;
        let file_text = serde_json::to_string(&[&local_jpg]).map_err(|_| "fixture")?;
        database.clipboard_insert(&nami::clipboard::ClipboardRecord {
            id: "reclaim-file-image".into(),
            kind: "files".into(),
            fingerprint: nami::clipboard::fingerprint("files", file_text.as_bytes()),
            text: file_text,
            date: "2099-01-01T00:04:59Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
        })?;
        let json_text = r#"{"reclaim_token":"reclaim-json-token","nested":{"count":42,"items":["alpha","beta","gamma"]}}"#.to_owned();
        database.clipboard_insert(&nami::clipboard::ClipboardRecord {
            id: "reclaim-json".into(),
            kind: "text".into(),
            fingerprint: nami::clipboard::fingerprint("text", json_text.as_bytes()),
            text: json_text,
            date: "2099-01-01T00:04:58Z".into(),
            is_favorite: false,
            is_pinned: false,
            source_app: None,
            image_path: None,
        })?;
        for index in 0..149 {
            let text = if index % 5 == 0 {
                format!(
                    "Synthetic reclaim text {index}\nline 2 for virtualized scroll\nhttps://example.com/item/{index}"
                )
            } else {
                format!("Synthetic reclaim text {index} payload for scroll and cache verification")
            };
            let mins = 4 - (index / 60);
            let secs = 57 - (index % 58);
            database.clipboard_insert(&nami::clipboard::ClipboardRecord {
                id: format!("reclaim-text-{index}"),
                kind: "text".into(),
                fingerprint: nami::clipboard::fingerprint("text", text.as_bytes()),
                text,
                date: format!("2099-01-01T00:{mins:02}:{secs:02}Z"),
                is_favorite: index % 17 == 0,
                is_pinned: false,
                source_app: None,
                image_path: None,
            })?;
        }
        let detail_bookmark_groups = {
            database.bookmark_group_create("Tag 1", "amber")?;
            database.bookmark_groups()?
        };
        crate::clipboard_runtime::sync_bookmark_groups(app, detail_bookmark_groups)?;
        original_database = Some(
            app.state::<AppState>()
                .database
                .lock()
                .unwrap()
                .replace(database),
        );
        app.state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .records_session += 1;
        crate::clipboard_runtime::changed(app)?;

        log_ui_test_phase("boot_ready");
        on_main(app, |app| {
            let _ = create(app, "clipboard")?;
            let state = app.state::<AppState>();
            {
                let mut windows = state.windows.lock().unwrap();
                windows.clipboard_pinned = true;
                windows.translation_pinned = true;
            }
            resume_navigation(app, "clipboard")
        })?;
        wait_records(
            app,
            "const p=document.querySelector('.clipboard-panel');return {ready:p?.querySelector('.history-record-count')?.textContent==='152 records'&&p.querySelectorAll('.history-row:not([hidden])').length>0};",
        )?;

        // Stage 1: Continuous 10x Settings open & close.
        let mut settings_open_ms = Vec::with_capacity(10);
        let mut settings_close_ms = Vec::with_capacity(10);
        let mut settings_backing = (0usize, 0usize, 0usize);
        for round in 1..=10 {
            log_ui_test_phase(&format!("settings_open_{round}"));
            let open_started = std::time::Instant::now();
            on_main(app, |app| resume_navigation(app, "settings"))?;
            wait_view_dom(
                app,
                "settings",
                "const nav=document.querySelectorAll('.settings-sidebar nav button');return {ready:nav.length>=4&&!!document.querySelector('.settings-content')&&document.fonts.status==='loaded',tabs:nav.length};",
            )?;
            settings_open_ms.push(open_started.elapsed().as_secs_f64() * 1000.0);
            if round == 1 {
                on_main(app, |app| {
                    let inspect = |label: &str| -> Result<(usize, usize, bool, i32, i32), String> {
                        let view = app.get_webview(label).ok_or("missing_webview")?;
                        let (tx, rx) = mpsc::sync_channel(1);
                        view.with_webview(move |webview| unsafe {
                            let wk = webview.inner().cast::<AnyObject>();
                            let cfg: *mut AnyObject = objc2::msg_send![wk, configuration];
                            let pool: *mut AnyObject = objc2::msg_send![cfg, processPool];
                            let store: *mut AnyObject = objc2::msg_send![cfg, websiteDataStore];
                            let persistent: bool = objc2::msg_send![store, isPersistent];
                            let wc_pid: i32 = if objc2::msg_send![
                                wk,
                                respondsToSelector: objc2::sel!(_webProcessIdentifier)
                            ] {
                                objc2::msg_send![wk, _webProcessIdentifier]
                            } else {
                                0
                            };
                            let gpu_pid: i32 = if objc2::msg_send![
                                wk,
                                respondsToSelector: objc2::sel!(_gpuProcessIdentifier)
                            ] {
                                objc2::msg_send![wk, _gpuProcessIdentifier]
                            } else {
                                0
                            };
                            let _ = tx.send((
                                pool as usize,
                                store as usize,
                                persistent,
                                wc_pid,
                                gpu_pid,
                            ));
                        })
                        .map_err(|_| "inspect_webview")?;
                        rx.try_recv().map_err(|_| "inspect_webview_deferred".into())
                    };
                    let active_labels: Vec<&str> =
                        ["translation", "clipboard", "clipboard-detail", "settings"]
                            .into_iter()
                            .filter(|label| app.get_webview(label).is_some())
                            .collect();
                    if active_labels.len() < 2 {
                        return Err(format!(
                            "expected at least 2 active webviews during settings open, got {:?}",
                            active_labels
                        ));
                    }
                    let mut inspected = Vec::new();
                    for label in &active_labels {
                        inspected.push((*label, inspect(label)?));
                    }
                    for (label, (_, _, pers, _, _)) in &inspected {
                        if *pers {
                            return Err(format!("expected nonPersistentDataStore for {label}"));
                        }
                    }
                    let (base_pool, base_store, _, base_wc, base_gpu) = inspected[0].1;
                    for (label, (pool, store, _, wc, gpu)) in &inspected {
                        if *gpu <= 0 || *gpu != base_gpu {
                            return Err(format!("expected single shared GPU process across webviews: {label}={gpu} vs {base_gpu}"));
                        }
                        if *wc <= 0 || *wc != base_wc {
                            return Err(format!("expected single shared WebContent PID across webviews: {label}={wc} vs {base_wc}"));
                        }
                        if *pool == 0 || *pool != base_pool {
                            return Err(format!("expected shared WKProcessPool across webviews: {label}={pool:#x} vs {base_pool:#x}"));
                        }
                        if *store == 0 || *store != base_store {
                            return Err(format!("expected shared WKWebsiteDataStore across webviews: {label}={store:#x} vs {base_store:#x}"));
                        }
                    }
                    Ok(())
                })?;
                settings_backing = wait_webview_backing_layers(app, "settings")?;
            }

            log_ui_test_phase(&format!("settings_close_{round}"));
            let close_started = std::time::Instant::now();
            on_main(app, request_settings_close)?;
            let mut destroyed = false;
            for _ in 0..200 {
                let gone = on_main(app, |app| {
                    let destroying = app
                        .state::<AppState>()
                        .settings_destroying
                        .load(std::sync::atomic::Ordering::SeqCst);
                    Ok(app.get_window("settings").is_none() && !destroying)
                })?;
                if gone {
                    destroyed = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            if !destroyed {
                return Err(format!("settings window did not close on round {round}"));
            }
            settings_close_ms.push(close_started.elapsed().as_secs_f64() * 1000.0);
            std::thread::sleep(Duration::from_millis(120));
        }
        log_ui_test_phase("settings_after_10x");
        std::thread::sleep(Duration::from_millis(1200));
        samples.push(serde_json::json!({
            "phase": "settings-10x",
            "rounds": 10,
            "openMs": settings_open_ms,
            "closeMs": settings_close_ms,
            "openP50Ms": percentile_ms(&settings_open_ms, 0.50),
            "openP95Ms": percentile_ms(&settings_open_ms, 0.95),
            "closeP50Ms": percentile_ms(&settings_close_ms, 0.50),
            "closeP95Ms": percentile_ms(&settings_close_ms, 0.95),
            "settingsBacking": {
                "total": settings_backing.0,
                "caiosurface": settings_backing.1,
                "cgimage": settings_backing.2,
            },
        }));

        // Stage 2a: Window summon latency (5 hide -> show cycles).
        log_ui_test_phase("interactive_perf");
        on_main(app, |app| hide(app, "clipboard"))?;
        std::thread::sleep(Duration::from_millis(150));
        let mut summon_ms = Vec::with_capacity(5);
        let mut show_dispatch_ms = Vec::with_capacity(5);
        for _ in 0..5 {
            let started = std::time::Instant::now();
            on_main(app, |app| resume_navigation(app, "clipboard"))?;
            show_dispatch_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            let ready = wait_records(
                app,
                r#"const p=document.querySelector('.clipboard-panel'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]];return {ready:!!p&&rows.length>0&&p.querySelector('.history-record-count')?.textContent==='152 records',rows:rows.length};"#,
            )?;
            if ready["rows"].as_u64().unwrap_or(0) == 0 {
                return Err("blank clipboard list on summon".into());
            }
            summon_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            on_main(app, |app| hide(app, "clipboard"))?;
            std::thread::sleep(Duration::from_millis(150));
        }

        // Measure JS-to-Rust query round trips separately, not as part of a summon.
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__namiIpcProbe={ready:false};
(async()=>{const ms=[];try{for(let i=0;i<30;i++){
 const start=performance.now();
 const {page}=await window.__TAURI_INTERNALS__.invoke('clipboard_query',{query:'',favoritesOnly:false,cursor:null});
 ms.push(performance.now()-start);
 if(page.records.length!==50||page.totalRecords!==152) throw Error('unexpected synthetic page');
}window.__namiIpcProbe={ready:true,ms};}catch(e){window.__namiIpcProbe={ready:true,error:String(e)};}})();return true;"#,
        )?;
        let ipc = wait_records(app, "return window.__namiIpcProbe;")?;
        if ipc["ms"].as_array().map(Vec::len) != Some(30) {
            return Err(format!("query round-trip probe failed: {}", ipc["error"]));
        }

        // Stage 2b: 90-frame virtualized list scroll smoothness in real WKWebView.
        wait_records(
            app,
            "return {ready:!!document.querySelector('.clipboard-panel .history-list')};",
        )?;
        let clipboard_backing = wait_webview_backing_layers(app, "clipboard")?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
window.__scrollBench={done:false,deltas:[],mountedAtMid:0,maxScrollTop:0};
const list=document.querySelector('.clipboard-panel .history-list');
list.scrollTop=0;
let step=0, prev=null;
function tick(now){
  if(prev!==null)window.__scrollBench.deltas.push(now-prev);
  prev=now;
  if(step<45){
    list.scrollTop+=36;
    if(step===44){
      window.__scrollBench.maxScrollTop=list.scrollTop;
      window.__scrollBench.mountedAtMid=document.querySelectorAll('.clipboard-panel .history-row:not([hidden])').length;
    }
  } else if(step<90){
    list.scrollTop=Math.max(0,list.scrollTop-36);
  }
  step+=1;
  if(step<=90){
    requestAnimationFrame(tick);
  } else {
    list.scrollTop=0;
    window.__scrollBench.done=true;
  }
}
requestAnimationFrame(tick);
return true;
"#,
        )?;
        let scroll_bench = wait_records(
            app,
            r#"
const b=window.__scrollBench;
if(!b?.done)return {ready:false};
const sorted=[...b.deltas].sort((a,c)=>a-c);
const p50=sorted[Math.round((sorted.length-1)*0.5)]??0;
const p95=sorted[Math.round((sorted.length-1)*0.95)]??0;
const max=sorted.at(-1)??0;
const mean=b.deltas.reduce((s,v)=>s+v,0)/(b.deltas.length||1);
const dropped=b.deltas.filter(v=>v>25).length;
return {ready:true,frames:b.deltas.length,p50Ms:p50,p95Ms:p95,maxMs:max,meanMs:mean,fps:mean>0?1000/mean:0,droppedOver25Ms:dropped,maxScrollTop:b.maxScrollTop,mountedAtMid:b.mountedAtMid};
"#,
        )?;

        // Stage 2c: 20x detail switches (image <-> json <-> file-image <-> text).
        evaluate_view_dom(
            app,
            "clipboard",
            "document.querySelector('.clipboard-panel .records-details')?.click();return true;",
        )?;
        wait_view_dom(
            app,
            "clipboard-detail",
            "return {ready:!!document.querySelector('.clipboard-detail')};",
        )?;
        wait_motion(app)?;
        let detail_backing = wait_webview_backing_layers(app, "clipboard-detail")?;
        let mut text_switch_ms = Vec::new();
        let mut image_switch_ms = Vec::new();
        let targets = [
            ("reclaim-image", true, ""),
            ("reclaim-json", false, "reclaim-json-token"),
            ("reclaim-file-image", true, ""),
            ("reclaim-text-0", false, "Synthetic reclaim text 0"),
        ];
        let mut move_tick = 1usize;
        for _ in 0..5 {
            for (record_id, is_image, expected_text) in targets {
                move_tick += 1;
                let started = std::time::Instant::now();
                evaluate_view_dom(
                    app,
                    "clipboard",
                    &format!(
                        r#"const row=document.querySelector('.clipboard-panel [data-record-id="{record_id}"]');if(!row)throw Error('missing row {record_id}');const r=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{{bubbles:true,clientX:r.left+4+({move_tick}%7),clientY:r.top+4}}));return true;"#
                    ),
                )?;
                if is_image {
                    wait_view_dom(
                        app,
                        "clipboard-detail",
                        r#"const img=document.querySelector('.clipboard-detail .clipboard-image-preview img');return {ready:!!img&&img.complete&&img.naturalWidth>0&&img.getBoundingClientRect().width>20,w:img?.naturalWidth??0,h:img?.naturalHeight??0};"#,
                    )?;
                    image_switch_ms.push(started.elapsed().as_secs_f64() * 1000.0);
                } else {
                    wait_view_dom(
                        app,
                        "clipboard-detail",
                        &format!(
                            r#"const text=document.querySelector('.clipboard-detail')?.textContent??'';return {{ready:text.includes({:?})}};"#,
                            expected_text
                        ),
                    )?;
                    text_switch_ms.push(started.elapsed().as_secs_f64() * 1000.0);
                }
            }
        }

        // Stage 2d: Standalone Translation summon & input check.
        let trans_started = std::time::Instant::now();
        on_main(app, |app| resume_navigation(app, "translation"))?;
        wait_dom(
            app,
            r#"const input=document.querySelector('.source-input');return {ready:!!document.querySelector('.translation-panel:not([hidden])')&&!!input&&!input.disabled&&!!document.querySelector('.translation-footer')&&document.fonts.status==='loaded'};"#,
        )?;
        let translation_open_ms = trans_started.elapsed().as_secs_f64() * 1000.0;
        let standalone_translation_backing = wait_webview_backing_layers(app, "translation")?;
        evaluate_view_dom(
            app,
            "translation",
            r#"
const input=document.querySelector('.source-input');
const proto=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value')||Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');
proto.set.call(input,'Hello Nami reclaim check');
input.dispatchEvent(new Event('input',{bubbles:true}));
return {value:input.value};
"#,
        )?;
        wait_dom(
            app,
            "return {ready:document.querySelector('.source-input')?.value==='Hello Nami reclaim check'};",
        )?;

        samples.push(serde_json::json!({
            "phase": "interactive-perf",
            "summonMs": summon_ms,
            "showDispatchMs": show_dispatch_ms,
            "queryRoundTripMs": ipc["ms"],
            "summonP50Ms": percentile_ms(&summon_ms, 0.50),
            "summonP95Ms": percentile_ms(&summon_ms, 0.95),
            "scroll": scroll_bench,
            "detailTextSwitchP50Ms": percentile_ms(&text_switch_ms, 0.50),
            "detailTextSwitchP95Ms": percentile_ms(&text_switch_ms, 0.95),
            "detailImageSwitchP50Ms": percentile_ms(&image_switch_ms, 0.50),
            "detailImageSwitchP95Ms": percentile_ms(&image_switch_ms, 0.95),
            "translationOpenMs": translation_open_ms,
            "backingLayers": {
                "clipboard": {"total": clipboard_backing.0, "caiosurface": clipboard_backing.1, "cgimage": clipboard_backing.2},
                "detailPane": {"total": detail_backing.0, "caiosurface": detail_backing.1, "cgimage": detail_backing.2},
                "standaloneTranslation": {"total": standalone_translation_backing.0, "caiosurface": standalone_translation_backing.1, "cgimage": standalone_translation_backing.2},
            },
        }));

        // Return to Clipboard with detail showing reclaim-image to establish warm active baseline.
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        wait_records(
            app,
            "const p=document.querySelector('.clipboard-panel');return {ready:!!p&&p.getClientRects().length>0&&!p.closest('[hidden]')&&!!p.querySelector('[data-record-id=\"reclaim-image\"]')};",
        )?;
        if !app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_detail_visible
        {
            evaluate_view_dom(
                app,
                "clipboard",
                "document.querySelector('.clipboard-panel .records-details')?.click();return true;",
            )?;
        }
        wait_view_dom(
            app,
            "clipboard-detail",
            "return {ready:!!document.querySelector('.clipboard-detail')};",
        )?;
        wait_motion(app)?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="reclaim-image"]'),r=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+2,clientY:r.top+2}));row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+12,clientY:r.top+8}));return true;"#,
        )?;
        wait_view_dom(
            app,
            "clipboard-detail",
            r#"const img=document.querySelector('.clipboard-detail .clipboard-image-preview img');return {ready:!!img&&img.complete&&img.naturalWidth>0};"#,
        )?;
        log_ui_test_phase("active_warm");
        std::thread::sleep(Duration::from_millis(1500));

        // Stage 3: Hide all floating windows and wait past the 20-second idle reclaim timer.
        on_main(app, |app| {
            hide(app, "translation")?;
            hide(app, "clipboard")
        })?;
        if app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .any_visible()
        {
            return Err("main window remained visible after hide".into());
        }
        log_ui_test_phase("hidden_0s");
        std::thread::sleep(Duration::from_secs(3));
        log_ui_test_phase("hidden_3s");
        std::thread::sleep(Duration::from_secs(15));
        log_ui_test_phase("hidden_18s");
        std::thread::sleep(Duration::from_secs(5));
        log_ui_test_phase("hidden_23s");
        std::thread::sleep(Duration::from_millis(1500));

        // Stage 4: Reopen after 20s reclaim and verify list, search, detail, images, and translation.
        log_ui_test_phase("reopen_after_20s");
        let reopen_started = std::time::Instant::now();
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        let reopened_list = wait_records(
            app,
            r#"const p=document.querySelector('.clipboard-panel'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]];return {ready:!!p&&rows.length>0&&p.querySelector('.history-record-count')?.textContent==='152 records',rows:rows.length,count:p?.querySelector('.history-record-count')?.textContent};"#,
        )?;
        let reopen_after_20s_ms = reopen_started.elapsed().as_secs_f64() * 1000.0;
        let post_reclaim_clipboard_backing = wait_webview_backing_layers(app, "clipboard")?;

        // Verify search works after 20s reclaim.
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const input=document.querySelector('.clipboard-panel input[type=search], .clipboard-panel .history-search input');
const proto=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');
proto.set.call(input,'reclaim-json-token');
input.dispatchEvent(new Event('input',{bubbles:true}));
return true;
"#,
        )?;
        wait_records(
            app,
            r#"const rows=[...document.querySelectorAll('.clipboard-panel .history-row:not([hidden])')];return {ready:rows.length===1&&rows[0].dataset.recordId==='reclaim-json'};"#,
        )?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"
const input=document.querySelector('.clipboard-panel input[type=search], .clipboard-panel .history-search input');
const proto=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');
proto.set.call(input,'');
input.dispatchEvent(new Event('input',{bubbles:true}));
return true;
"#,
        )?;
        wait_records(
            app,
            r#"return {ready:document.querySelector('.clipboard-panel .history-record-count')?.textContent==='152 records'&&!!document.querySelector('.clipboard-panel [data-record-id="reclaim-json"]')&&!!document.querySelector('.clipboard-panel [data-record-id="reclaim-image"]')};"#,
        )?;

        // Verify detail & private PNG image reload cleanly after WKWebsiteDataTypeMemoryCache purge.
        if !app
            .state::<AppState>()
            .windows
            .lock()
            .unwrap()
            .clipboard_detail_visible
        {
            evaluate_view_dom(
                app,
                "clipboard",
                "document.querySelector('.clipboard-panel .records-details')?.click();return true;",
            )?;
        }
        wait_view_dom(
            app,
            "clipboard-detail",
            "return {ready:!!document.querySelector('.clipboard-detail')};",
        )?;
        wait_motion(app)?;
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="reclaim-json"]'),r=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+2,clientY:r.top+2}));row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+12,clientY:r.top+8}));return true;"#,
        )?;
        wait_view_dom(
            app,
            "clipboard-detail",
            r#"return {ready:(document.querySelector('.clipboard-detail')?.textContent??'').includes('reclaim-json-token')};"#,
        )?;

        let img_reload_started = std::time::Instant::now();
        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="reclaim-image"]'),r=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+2,clientY:r.top+2}));row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+14,clientY:r.top+8}));return true;"#,
        )?;
        let reloaded_png = wait_view_dom(
            app,
            "clipboard-detail",
            r#"const img=document.querySelector('.clipboard-detail .clipboard-image-preview img');return {ready:!!img&&img.complete&&img.naturalWidth>0&&img.getBoundingClientRect().width>20,naturalWidth:img?.naturalWidth??0,naturalHeight:img?.naturalHeight??0};"#,
        )?;
        let image_reload_after_20s_ms = img_reload_started.elapsed().as_secs_f64() * 1000.0;

        evaluate_view_dom(
            app,
            "clipboard",
            r#"const row=document.querySelector('.clipboard-panel [data-record-id="reclaim-file-image"]'),r=row.getBoundingClientRect();row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+2,clientY:r.top+2}));row.dispatchEvent(new MouseEvent('mousemove',{bubbles:true,clientX:r.left+16,clientY:r.top+8}));return true;"#,
        )?;
        let reloaded_jpg = wait_view_dom(
            app,
            "clipboard-detail",
            r#"const img=document.querySelector('.clipboard-detail .clipboard-image-preview[data-overview-stage="true"] img');return {ready:!!img&&img.complete&&img.naturalWidth>0&&img.getBoundingClientRect().width>20,naturalWidth:img?.naturalWidth??0,naturalHeight:img?.naturalHeight??0};"#,
        )?;

        // Verify standalone Translation window works cleanly after 20s reclaim.
        on_main(app, |app| resume_navigation(app, "translation"))?;
        wait_dom(
            app,
            r#"const input=document.querySelector('.source-input');return {ready:!!document.querySelector('.translation-panel:not([hidden])')&&!!input&&!input.disabled&&!!document.querySelector('.translation-footer')};"#,
        )?;
        evaluate_view_dom(
            app,
            "translation",
            r#"
const input=document.querySelector('.source-input');
const proto=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value')||Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');
proto.set.call(input,'Post reclaim translation ok');
input.dispatchEvent(new Event('input',{bubbles:true}));
return {value:input.value};
"#,
        )?;
        wait_dom(
            app,
            "return {ready:document.querySelector('.source-input')?.value==='Post reclaim translation ok'};",
        )?;
        let post_reclaim_translation_backing = wait_webview_backing_layers(app, "translation")?;

        // Stage 5: SIGKILL the single shared WebContent process and verify both translation and
        // clipboard WebViews self-heal via on_web_content_process_terminate and restore IPC.
        log_ui_test_phase("crash_recovery");
        let crash_started = std::time::Instant::now();
        let wc_pid = on_main(app, |app| {
            let view = app
                .get_webview("translation")
                .ok_or("missing_translation")?;
            let (tx, rx) = mpsc::sync_channel(1);
            view.with_webview(move |webview| unsafe {
                let wk = webview.inner().cast::<AnyObject>();
                let pid: i32 = if objc2::msg_send![
                    wk,
                    respondsToSelector: objc2::sel!(_webProcessIdentifier)
                ] {
                    objc2::msg_send![wk, _webProcessIdentifier]
                } else {
                    0
                };
                let _ = tx.send(pid);
            })
            .map_err(|_| "read_web_content_pid")?;
            rx.try_recv()
                .map_err(|_| "read_web_content_pid_deferred".into())
        })?;
        if wc_pid <= 0 {
            return Err(format!(
                "invalid WebContent PID before crash test: {wc_pid}"
            ));
        }
        let status = std::process::Command::new("/bin/kill")
            .args(["-9", &wc_pid.to_string()])
            .status()
            .map_err(|error| format!("failed to SIGKILL WebContent {wc_pid}: {error}"))?;
        if !status.success() {
            return Err(format!("kill -9 {wc_pid} exited with {status}"));
        }
        std::thread::sleep(Duration::from_millis(200));
        // Wait for translation WebView to reload cleanly (old draft is cleared on fresh reload).
        let mut translation_reloaded = false;
        let mut last_translation_err = String::new();
        for _ in 0..80 {
            match evaluate_view_dom(
                app,
                "translation",
                r#"const input=document.querySelector('.source-input');return {ready:!!document.querySelector('.translation-panel:not([hidden])')&&!!input&&!input.disabled&&input.value===''&&!!document.querySelector('.translation-footer'),href:location.href,html:(document.body?.innerHTML??'').slice(0,180)};"#,
            ) {
                Ok(value) if value["ready"] == true => {
                    translation_reloaded = true;
                    break;
                }
                Ok(value) => last_translation_err = value.to_string(),
                Err(error) => last_translation_err = error,
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !translation_reloaded {
            return Err(format!(
                "translation WebView failed to recover after WebContent SIGKILL ({wc_pid}): {last_translation_err}"
            ));
        }
        // Switch back to clipboard and verify child clipboard WebView also self-healed & restored IPC.
        on_main(app, |app| resume_navigation(app, "clipboard"))?;
        let mut recovered_clipboard = serde_json::Value::Null;
        let mut last_clipboard_err = String::new();
        for _ in 0..80 {
            match evaluate_view_dom(
                app,
                "clipboard",
                r#"const p=document.querySelector('.clipboard-panel'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]];return {ready:!!p&&rows.length>0&&p.querySelector('.history-record-count')?.textContent==='152 records',rows:rows.length,href:location.href,html:(document.body?.innerHTML??'').slice(0,180)};"#,
            ) {
                Ok(value) if value["ready"] == true => {
                    recovered_clipboard = value;
                    break;
                }
                Ok(value) => last_clipboard_err = value.to_string(),
                Err(error) => last_clipboard_err = error,
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if recovered_clipboard["ready"] != true {
            return Err(format!(
                "clipboard WebView failed to recover after WebContent SIGKILL ({wc_pid}): {last_clipboard_err}"
            ));
        }
        // Confirm both views share a single fresh WebContent PID after crash recovery.
        let (new_t_wc, new_c_wc) = on_main(app, |app| {
            let pid_of = |label: &str| -> Result<i32, String> {
                let view = app.get_webview(label).ok_or("missing_webview")?;
                let (tx, rx) = mpsc::sync_channel(1);
                view.with_webview(move |webview| unsafe {
                    let wk = webview.inner().cast::<AnyObject>();
                    let pid: i32 = objc2::msg_send![wk, _webProcessIdentifier];
                    let _ = tx.send(pid);
                })
                .map_err(|_| "read_recovered_pid")?;
                rx.try_recv()
                    .map_err(|_| "read_recovered_pid_deferred".into())
            };
            Ok((pid_of("translation")?, pid_of("clipboard")?))
        })?;
        if new_t_wc <= 0 || new_t_wc == wc_pid || new_t_wc != new_c_wc {
            return Err(format!(
                "expected single fresh shared WebContent PID after crash recovery (old={wc_pid}, translation={new_t_wc}, clipboard={new_c_wc})"
            ));
        }
        let crash_recovery_clipboard_backing = wait_webview_backing_layers(app, "clipboard")?;
        on_main(app, |app| resume_navigation(app, "translation"))?;
        wait_dom(
            app,
            "return {ready:!!document.querySelector('.translation-panel:not([hidden]) .source-input')};",
        )?;
        let crash_recovery_translation_backing = wait_webview_backing_layers(app, "translation")?;
        let crash_recovery_ms = crash_started.elapsed().as_secs_f64() * 1000.0;

        // Stage 6 (optional via NAMI_IDLE_SLEEP_SECS): verify deep sleep destroys all WebViews
        // and cold reopen restores clipboard cleanly with bounded latency.
        let mut deep_sleep_verified = false;
        let mut deep_sleep_reopen_ms: Option<f64> = None;
        if let Ok(raw) = std::env::var("NAMI_IDLE_SLEEP_SECS") {
            if let Ok(total_secs) = raw.trim().parse::<u64>() {
                on_main(app, |app| {
                    hide(app, "translation")?;
                    hide(app, "clipboard")
                })?;
                log_ui_test_phase("deep_sleep_wait");
                let deadline =
                    std::time::Instant::now() + Duration::from_secs(total_secs.saturating_add(12));
                loop {
                    let all_gone = on_main(app, |app| {
                        Ok(app.get_window("clipboard").is_none()
                            && app.get_window("translation").is_none()
                            && app.get_webview("clipboard-detail").is_none())
                    })?;
                    if all_gone {
                        deep_sleep_verified = true;
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(format!(
                            "deep sleep did not destroy floating windows within {}s",
                            total_secs + 12
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                log_ui_test_phase("deep_sleep_active");
                std::thread::sleep(Duration::from_secs(4));
                log_ui_test_phase("deep_sleep_reopen");
                let cold_reopen_started = std::time::Instant::now();
                on_main(app, |app| resume_navigation(app, "clipboard"))?;
                let cold_list = wait_records(
                    app,
                    r#"const p=document.querySelector('.clipboard-panel'),rows=[...p?.querySelectorAll('.history-row:not([hidden])')??[]];return {ready:!!p&&rows.length>0&&p.querySelector('.history-record-count')?.textContent==='152 records',rows:rows.length};"#,
                )?;
                if cold_list["rows"].as_u64().unwrap_or(0) == 0 {
                    return Err("blank clipboard list after deep sleep cold reopen".into());
                }
                deep_sleep_reopen_ms = Some(cold_reopen_started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        log_ui_test_phase("done");

        samples.push(serde_json::json!({
            "phase": "post-20s-reclaim-recovery",
            "reopenAfter20sMs": reopen_after_20s_ms,
            "reopenedList": reopened_list,
            "imageReloadAfter20sMs": image_reload_after_20s_ms,
            "reloadedPng": reloaded_png,
            "reloadedJpg": reloaded_jpg,
            "translationRecovered": true,
            "crashRecoveryMs": crash_recovery_ms,
            "crashRecoveredClipboard": recovered_clipboard,
            "deepSleepVerified": deep_sleep_verified,
            "deepSleepReopenMs": deep_sleep_reopen_ms,
            "backingLayers": {
                "postReclaimClipboard": {"total": post_reclaim_clipboard_backing.0, "caiosurface": post_reclaim_clipboard_backing.1, "cgimage": post_reclaim_clipboard_backing.2},
                "postReclaimTranslation": {"total": post_reclaim_translation_backing.0, "caiosurface": post_reclaim_translation_backing.1, "cgimage": post_reclaim_translation_backing.2},
                "crashRecoveryClipboard": {"total": crash_recovery_clipboard_backing.0, "caiosurface": crash_recovery_clipboard_backing.1, "cgimage": crash_recovery_clipboard_backing.2},
                "crashRecoveryTranslation": {"total": crash_recovery_translation_backing.0, "caiosurface": crash_recovery_translation_backing.1, "cgimage": crash_recovery_translation_backing.2},
            },
        }));
        Ok(())
    })();
    if let Some(path) = stored_image_path {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir_all(&root);
    if let Some(database) = original_database {
        *app.state::<AppState>().database.lock().unwrap() = database;
        let _ = crate::clipboard_runtime::changed(app);
    }
    DomCase {
        name: "idle 20s memory reclaim, 10x settings lifecycle, and interactive performance",
        passed: result.is_ok(),
        error: result.err(),
        samples,
    }
}

#[path = "ui_tests/deep_scroll.rs"]
mod deep_scroll;

pub fn start(app: &AppHandle) -> Result<(), String> {
    let identity = app.config().identifier.as_str();
    let fresh_denial = identity == "dev.local.nami.ui-tests.denial"
        && std::env::var("NAMI_UI_TEST_CASE").as_deref() == Ok("cross-app")
        && std::env::var("NAMI_UI_TEST_CROSS_APP").as_deref() == Ok("denied-fresh");
    if identity != "dev.local.nami.ui-tests" && !fresh_denial {
        return Err("native UI tests require an isolated test application identity".into());
    }
    let path = std::env::var_os("NAMI_UI_TEST_REPORT").ok_or("test_report_path_missing")?;
    let run_id = std::env::var("NAMI_UI_TEST_RUN_ID").unwrap_or_default();
    app.state::<AppState>()
        .windows
        .lock()
        .unwrap()
        .clipboard_width_initialized = true;
    if let Ok(case) = std::env::var("NAMI_UI_TEST_CASE") {
        if ![
            "clipboard-actions",
            "clipboard-shortcuts",
            "clipboard-translate-shortcut",
            "clipboard-menu-paste",
            "clipboard-quick-paste",
            "record-display-shortcuts",
            "clipboard-settings",
            "clipboard-editor",
            "clipboard-media",
            "clipboard-kind-text",
            "clipboard-translate",
            "clipboard-image-index",
            "clipboard-capture-burst",
            "clipboard-details",
            "translation-controls",
            "translation-partial",
            "apple-translate",
            "translation-settings",
            "unified-records",
            "records-geometry",
            "records-pinned",
            "records-open",
            "records-pointer",
            "selection-open",
            "cross-app",
            "memory-reclaim",
            "clipboard-deep-scroll",
        ]
        .contains(&case.as_str())
        {
            return Err("unknown native test case".into());
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let result = if case == "selection-open" {
                run_selection_open(&app)
            } else if case == "memory-reclaim" {
                run_memory_reclaim(&app)
            } else if case == "clipboard-deep-scroll" {
                deep_scroll::run(&app)
            } else if case == "cross-app" {
                run_cross_app(&app)
            } else if case == "records-open" {
                run_records_open(&app)
            } else if case == "records-pointer" {
                run_records_pointer(&app)
            } else if case == "clipboard-quick-paste" {
                run_clipboard_quick_paste(&app)
            } else if case == "clipboard-capture-burst" {
                run_clipboard_capture_burst(&app)
            } else if case == "clipboard-image-index" {
                run_clipboard_image_index(&app)
            } else if case == "clipboard-kind-text" {
                run_clipboard_kind_text(&app)
            } else if case == "clipboard-translate" {
                run_clipboard_translate(&app)
            } else if case == "clipboard-details" {
                run_clipboard_details(&app)
            } else if case == "records-geometry" {
                run_records_geometry(&app)
            } else if case == "records-pinned" {
                run_records_pinned(&app)
            } else if case == "unified-records" {
                run_unified_records(&app)
            } else if case == "translation-controls" {
                run_right_control_dom(&app)
            } else if case == "apple-translate" {
                run_apple_translate(&app)
            } else if case == "translation-partial" {
                run_translation_partial(&app)
            } else if case == "translation-settings" {
                run_translation_settings(&app)
            } else if case == "clipboard-settings" {
                run_clipboard_capture_setting(&app)
            } else if case == "record-display-shortcuts" {
                run_record_display_shortcuts(&app)
            } else if case == "clipboard-translate-shortcut" {
                run_clipboard_translate_shortcut(&app)
            } else if case == "clipboard-shortcuts" {
                run_clipboard_shortcuts_smoke(&app)
            } else if case == "clipboard-menu-paste" {
                run_clipboard_menu_paste(&app)
            } else if case == "clipboard-actions" {
                run_clipboard_action_timing(&app)
            } else if case == "clipboard-media" {
                run_clipboard_media_layout(&app)
            } else {
                run_clipboard_editor_layout(&app)
            };
            let passed = result.passed;
            let report = serde_json::json!({"runId":run_id,"testCase":case,"passed":passed,"cases":[],"domCases":[result],"scope":"selected synthetic records or native host case; no OS mouse or material pixel verification"});
            let saved = std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap());
            app.exit(if passed && saved.is_ok() { 0 } else { 1 });
        });
        return Ok(());
    }
    let window = create(app, "translation")?;
    let visible = std::env::var("NAMI_UI_TEST_VISIBLE").as_deref() == Ok("1");
    if visible {
        let state = app.state::<AppState>();
        let mut state = state.windows.lock().unwrap();
        state.clipboard_pinned = true;
        state.translation_pinned = true;
        drop(state);
        window.show().map_err(|_| "window_show")?;
        window.set_always_on_top(true).map_err(|_| "window_pin")?;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // Allow the two local WebViews to finish their initial subscription/width setup.
        std::thread::sleep(Duration::from_millis(800));
        let mut cases = run(&app);
        if visible {
            cases.extend(run_visible_paced(&app));
        }
        let mut dom_cases = vec![run_right_control_dom(&app)];
        dom_cases.push(run_source_editing(&app));
        dom_cases.push(run_resize_hit_targets(&app));
        dom_cases.push(run_unified_records(&app));
        dom_cases.push(run_clipboard_action_timing(&app));
        dom_cases.push(run_clipboard_media_layout(&app));
        dom_cases.push(run_clipboard_editor_layout(&app));
        dom_cases.push(run_clipboard_kind_text(&app));
        dom_cases.push(run_clipboard_translate(&app));
        dom_cases.push(run_clipboard_details(&app));
        dom_cases.push(run_clipboard_capture_setting(&app));
        dom_cases.push(run_translation_settings(&app));
        dom_cases.push(run_records_pinned(&app));
        let clipboard_history = on_main(&app, |_| crate::platform::test_clipboard_history());
        dom_cases.push(DomCase {
            name: "clipboard history: text, image, files, private exclusion, PNG thumbnail and missing-file protection",
            passed: clipboard_history.is_ok(),
            error: clipboard_history.err(),
            samples: Vec::new(),
        });
        let passed =
            cases.iter().all(|case| case.passed) && dom_cases.iter().all(|case| case.passed);
        let mut observed = 0usize;
        let mut missing = 0usize;
        let mut max_delta = 0.0_f64;
        let mut animated = 0usize;
        for geometry in cases.iter().flat_map(|case| &case.samples) {
            for layer in [geometry.history_layer, geometry.translation_layer] {
                match layer.and_then(LayerSample::presentation_delta) {
                    Some(delta) => {
                        observed += 1;
                        max_delta = max_delta.max(delta);
                    }
                    None => missing += 1,
                }
                if layer.is_some_and(|layer| layer.animation_count > 0) {
                    animated += 1;
                }
            }
        }
        let presentation_status = if missing > 0 {
            "unverified_missing_presentation_layers"
        } else if max_delta > 0.01 {
            "observed_model_presentation_difference"
        } else {
            "observed_no_model_presentation_difference"
        };
        eprintln!("Presentation-layer coverage: {presentation_status}; observed={observed}, missing={missing}, maxDelta={max_delta:.4}, animated={animated}. Immediate samples do not establish visible live-resize stability; next-frame observations are reported separately.");
        let paced_samples: Vec<_> = cases
            .iter()
            .flat_map(|case| &case.samples)
            .filter(|sample| sample.stage == "post_presentation")
            .collect();
        let paced_deltas: Vec<_> = paced_samples
            .iter()
            .flat_map(|sample| [sample.history_layer, sample.translation_layer])
            .flatten()
            .filter_map(LayerSample::presentation_delta)
            .collect();
        let paced_max_delta = paced_deltas.iter().copied().fold(0.0_f64, f64::max);
        let report = serde_json::json!({
            "runId": run_id,
            "passed": passed,
            "cases": cases,
            "domCases": dom_cases,
            "scope": if visible { "actual visible paced NSWindow/WKView programmatic geometry and next-frame presentation; no OS mouse drag" } else { "actual hidden NSWindow/WKView programmatic model geometry; no OS mouse drag or visual assertions" },
            "visiblePacedPresentation": {
                "enabled": visible,
                "programmaticVisibleResizeObserved": visible && !paced_samples.is_empty(),
                "postPresentationSamples": paced_samples.len(),
                "observedLayerSamples": paced_deltas.len(),
                "maxModelPresentationDelta": paced_max_delta,
                "visibleLiveResizeVerified": false,
            },
            "presentationCoverage": {
                "status": presentation_status,
                "observedLayerSamples": observed,
                "missingLayerSamples": missing,
                "maxModelPresentationDelta": max_delta,
                "animatedLayerSamples": animated,
                "visibleLiveResizeVerified": false,
            },
            "coverageGaps": [
                "OS mouse live-resize notifications and actual pointer event sequence are not simulated",
                "Hidden windows may have nil presentation layers; nil is unverified, never a presentation pass",
                "Visible WebKit remote content, material, shadow and frame pacing need visible capture tests",
            ],
        });
        let written = std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap());
        if let Err(error) = &written {
            eprintln!("Native UI report write failed: {error}");
        }
        app.exit(if passed && written.is_ok() { 0 } else { 1 });
    });
    Ok(())
}
