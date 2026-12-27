//! Windows selection capture: UI Automation (`IUIAutomationTextPattern`) direct read
//! with automatic `Ctrl+C` clipboard snapshot-and-restore fallback.

use std::time::Duration;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{
    CF_BITMAP, CF_DIB, CF_DIBV5, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT,
    CF_ENHMETAFILE, CF_HDROP, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_UNICODETEXT,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation6, IUIAutomationTextPattern,
    IUIAutomationTextPattern2, UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, VK_C};

use super::super::unsupported::ManualAccessibility;
use super::clipboard::clipboard_version;
use super::target_and_paste::{
    activate, build_ctrl_chord_inputs, key_is_down, target_alive, target_blocked_by_uipi,
    target_focused, Target,
};

pub(crate) const MAX_SELECTION_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
const MAX_SELECTION_TEXT_BYTES: usize = 4 * 1024 * 1024;
const OPEN_CLIPBOARD_RETRIES: usize = 8;
const OPEN_CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(12);
const MAX_UIA_RANGES: i32 = 64;
const MAX_UIA_RANGE_CHARS: i32 = 65_536;

pub struct CopySnapshot {
    pub version: i64,
    formats: Vec<(u32, Vec<u8>)>,
    pub initial_text: Option<String>,
    pub initial_has_items: bool,
    pub initial_utf8_fingerprint: Option<(usize, u64)>,
    pub degraded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionRead {
    pub version: i64,
    pub text: Option<String>,
    pub has_items: bool,
}

struct ComMtaGuard {
    should_uninit: bool,
}

impl ComMtaGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, &'static str> {
        for attempt in 0..OPEN_CLIPBOARD_RETRIES {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if attempt + 1 < OPEN_CLIPBOARD_RETRIES {
                std::thread::sleep(OPEN_CLIPBOARD_RETRY_DELAY);
            }
        }
        Err("clipboard_busy")
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn utf8_edge_fingerprint(bytes: &[u8]) -> (usize, u64) {
    const EDGE: usize = 64;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |slice: &[u8]| {
        for &byte in slice {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    if bytes.len() <= EDGE * 2 {
        mix(bytes);
    } else {
        mix(&bytes[..EDGE]);
        mix(&bytes[bytes.len() - EDGE..]);
    }
    (bytes.len(), hash)
}

fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
}

fn format_exclude_monitor() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| register_format("ExcludeClipboardContentFromMonitorProcessing"))
}

fn format_can_include_history() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| register_format("CanIncludeInClipboardHistory"))
}

fn format_html() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| register_format("HTML Format"))
}

fn format_rtf() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| register_format("Rich Text Format"))
}

fn format_png() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| register_format("PNG"))
}

/// Returns true for clipboard formats backed by GDI/owner handles rather than `HGLOBAL` memory.
fn is_non_hglobal_clipboard_format(fmt: u32) -> bool {
    matches!(
        fmt,
        x if x == u32::from(CF_BITMAP.0)
            || x == u32::from(CF_ENHMETAFILE.0)
            || x == u32::from(CF_METAFILEPICT.0)
            || x == u32::from(CF_PALETTE.0)
            || x == u32::from(CF_DSPBITMAP.0)
            || x == u32::from(CF_DSPENHMETAFILE.0)
            || x == u32::from(CF_DSPMETAFILEPICT.0)
            || x == u32::from(CF_OWNERDISPLAY.0)
    )
}

fn is_essential_snapshot_format(fmt: u32) -> bool {
    fmt == u32::from(CF_UNICODETEXT.0)
        || fmt == u32::from(CF_HDROP.0)
        || fmt == format_html()
        || fmt == format_rtf()
        || fmt == format_png()
        || fmt == u32::from(CF_DIB.0)
        || fmt == u32::from(CF_DIBV5.0)
}

fn decode_utf16le_trimmed(raw: &[u8]) -> Option<String> {
    if raw.len() < 2 {
        return None;
    }
    let words: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .take_while(|&w| w != 0)
        .collect();
    let text = String::from_utf16_lossy(&words).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn read_format_bytes_open(fmt: u32, max_bytes: usize) -> Option<Vec<u8>> {
    unsafe {
        if IsClipboardFormatAvailable(fmt).is_err() {
            return None;
        }
        let handle = GetClipboardData(fmt).ok()?;
        let hglobal = HGLOBAL(handle.0);
        let size = GlobalSize(hglobal);
        if size == 0 || size > max_bytes {
            return None;
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let out = slice.to_vec();
        let _ = GlobalUnlock(hglobal);
        Some(out)
    }
}

fn write_format_bytes_open(fmt: u32, bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.is_empty() {
        return Ok(());
    }
    unsafe {
        let hglobal =
            GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|_| "clipboard_restore_failed")?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return Err("clipboard_restore_failed");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(hglobal);
        if SetClipboardData(fmt, Some(HANDLE(hglobal.0))).is_err() {
            let _ = GlobalFree(Some(hglobal));
            return Err("clipboard_restore_failed");
        }
    }
    Ok(())
}

fn write_transient_markers_open() {
    let zero_dword = 0u32.to_le_bytes();
    for fmt in [format_exclude_monitor(), format_can_include_history()] {
        if fmt != 0 {
            let _ = write_format_bytes_open(fmt, &zero_dword);
        }
    }
}

fn try_reserve_budget(length: usize, remaining: &mut usize, degraded: &mut bool) -> bool {
    if length > *remaining {
        *degraded = true;
        return false;
    }
    *remaining -= length;
    true
}

fn snapshot_clipboard() -> Result<CopySnapshot, &'static str> {
    let _guard = ClipboardGuard::open()?;
    let version = clipboard_version();
    let count = unsafe { CountClipboardFormats() };
    let initial_has_items = count > 0;

    let mut degraded = false;
    let mut fmt_ids = Vec::new();
    let mut current = 0u32;
    loop {
        current = unsafe { EnumClipboardFormats(current) };
        if current == 0 {
            break;
        }
        if is_non_hglobal_clipboard_format(current) {
            // Non-HGLOBAL handles (e.g. CF_BITMAP / CF_ENHMETAFILE) cannot be losslessly
            // serialized via GlobalLock; mark degraded so restore never wipes the clipboard
            // if no HGLOBAL formats were captured.
            degraded = true;
        } else {
            fmt_ids.push(current);
        }
    }
    fmt_ids.sort_by_key(|&fmt| !is_essential_snapshot_format(fmt));

    let mut remaining = MAX_SELECTION_SNAPSHOT_BYTES;
    let mut formats = Vec::with_capacity(fmt_ids.len());
    let mut captured_unicode: Option<Vec<u8>> = None;

    for fmt in fmt_ids {
        let Some(bytes) = read_format_bytes_open(fmt, remaining) else {
            // Mark degraded whenever an existing clipboard format could not be read
            // (e.g. delayed-rendered failure or larger than remaining budget).
            degraded = true;
            continue;
        };
        if !try_reserve_budget(bytes.len(), &mut remaining, &mut degraded) {
            continue;
        }
        if fmt == u32::from(CF_UNICODETEXT.0) && captured_unicode.is_none() {
            captured_unicode = Some(bytes.clone());
        }
        formats.push((fmt, bytes));
    }

    let (initial_text, initial_utf8_fingerprint) = if let Some(raw) = captured_unicode {
        let text = decode_utf16le_trimmed(&raw);
        let fp = text.as_ref().map(|t| utf8_edge_fingerprint(t.as_bytes()));
        (text, fp)
    } else if let Some(raw) =
        read_format_bytes_open(u32::from(CF_UNICODETEXT.0), MAX_SELECTION_TEXT_BYTES)
    {
        let text = decode_utf16le_trimmed(&raw);
        let fp = text.as_ref().map(|t| utf8_edge_fingerprint(t.as_bytes()));
        (text, fp)
    } else {
        (None, None)
    };

    Ok(CopySnapshot {
        version,
        formats,
        initial_text,
        initial_has_items,
        initial_utf8_fingerprint,
        degraded,
    })
}

fn restore_clipboard(saved: &CopySnapshot, transient: bool) -> Result<i64, &'static str> {
    if (saved.degraded || saved.initial_has_items) && saved.formats.is_empty() {
        return Ok(clipboard_version());
    }
    {
        let _guard = ClipboardGuard::open()?;
        unsafe { EmptyClipboard() }.map_err(|_| "clipboard_restore_failed")?;
        for (fmt, bytes) in &saved.formats {
            write_format_bytes_open(*fmt, bytes)?;
        }
        if transient {
            write_transient_markers_open();
        }
    }
    // Read sequence number after CloseClipboard() so synthesized formats are included.
    Ok(clipboard_version())
}

// ---------------------------------------------------------------------------
// UI Automation direct selection read + password field detection
// ---------------------------------------------------------------------------

fn with_uia_focused<T>(
    f: impl FnOnce(&windows::Win32::UI::Accessibility::IUIAutomationElement) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let _com = ComMtaGuard::enter();
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| "selection_unavailable")?;
    if let Ok(uia6) = uia.cast::<IUIAutomation6>() {
        unsafe {
            let _ = uia6.SetConnectionTimeout(250);
            let _ = uia6.SetTransactionTimeout(250);
        }
    }
    let focused = unsafe { uia.GetFocusedElement() }.map_err(|_| "selection_focus_unavailable")?;
    f(&focused)
}

fn extract_ranges_text(
    ranges: &windows::Win32::UI::Accessibility::IUIAutomationTextRangeArray,
) -> Option<String> {
    let len = unsafe { ranges.Length() }.ok()?.clamp(0, MAX_UIA_RANGES);
    if len == 0 {
        return None;
    }
    let mut parts = Vec::with_capacity(len as usize);
    for idx in 0..len {
        let Ok(range) = (unsafe { ranges.GetElement(idx) }) else {
            continue;
        };
        let Ok(bstr) = (unsafe { range.GetText(MAX_UIA_RANGE_CHARS) }) else {
            continue;
        };
        let s = bstr.to_string();
        if !s.is_empty() {
            parts.push(s);
        }
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join("\n").trim().to_owned();
    (!joined.is_empty()).then_some(joined)
}

pub fn secure_input() -> bool {
    with_uia_focused(|focused| {
        Ok(unsafe { focused.CurrentIsPassword() }
            .map(|b| b.as_bool())
            .unwrap_or(false))
    })
    .unwrap_or(false)
}

pub fn selected_text(target: Option<Target>) -> Result<String, &'static str> {
    with_uia_focused(|focused| {
        if let Some(expected) = target {
            if let Ok(pid) = unsafe { focused.CurrentProcessId() } {
                if pid > 0 && pid as u32 != expected.pid {
                    return Err("selection_focus_unavailable");
                }
            }
        }
        if unsafe { focused.CurrentIsPassword() }
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            return Err("selection_secure");
        }
        if let Ok(pattern) =
            unsafe { focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
        {
            if let Ok(ranges) = unsafe { pattern.GetSelection() } {
                if let Some(text) = extract_ranges_text(&ranges) {
                    return Ok(text);
                }
            }
        }
        if let Ok(pattern2) =
            unsafe { focused.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id) }
        {
            if let Ok(ranges) = unsafe { pattern2.GetSelection() } {
                if let Some(text) = extract_ranges_text(&ranges) {
                    return Ok(text);
                }
            }
        }
        Ok(String::new())
    })
}

pub fn enable_selection_accessibility(
    _target: Target,
) -> Result<ManualAccessibility, &'static str> {
    Ok(ManualAccessibility::Unsupported)
}

pub fn wait_for_ax_ready(_target: Target) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Selection copy fallback (Ctrl+C + snapshot restore)
// ---------------------------------------------------------------------------

fn send_copy_keys(target: Option<Target>) -> Result<(), &'static str> {
    if let Some(target) = target {
        if !target_alive(target) {
            return Err("target_unavailable");
        }
        if target_blocked_by_uipi(target) {
            return Err("permission_required");
        }
    }
    let inputs = build_ctrl_chord_inputs(VK_C, true, key_is_down);
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err("selection_copy_failed");
    }
    Ok(())
}

pub fn resend_selection_copy(target: Option<Target>) -> Result<(), &'static str> {
    if let Some(target) = target {
        if !activate(target) {
            return Err("target_unavailable");
        }
        for _ in 0..15 {
            if target_focused(target) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    send_copy_keys(target)
}

pub fn begin_selection_copy(target: Option<Target>) -> Result<CopySnapshot, &'static str> {
    // Password-field checks already ran on the MTA worker thread in `selected_text()`;
    // avoid invoking UI Automation synchronously on the main COM STA UI thread here.
    let saved = snapshot_clipboard()?;
    resend_selection_copy(target)?;
    Ok(saved)
}

pub fn read_selection_payload() -> SelectionRead {
    let version = clipboard_version();
    let Ok(_guard) = ClipboardGuard::open() else {
        return SelectionRead {
            version,
            text: None,
            has_items: false,
        };
    };
    let has_items = unsafe { CountClipboardFormats() } > 0;
    let text = read_format_bytes_open(u32::from(CF_UNICODETEXT.0), MAX_SELECTION_TEXT_BYTES)
        .and_then(|raw| decode_utf16le_trimmed(&raw));
    SelectionRead {
        version: clipboard_version(),
        text,
        has_items,
    }
}

pub fn read_selection_payload_if_changed(
    initial_version: i64,
    _initial_has_items: bool,
    _initial_utf8_fingerprint: Option<(usize, u64)>,
) -> Option<SelectionRead> {
    // Never acquire the global Win32 `OpenClipboard` lock while the sequence number is
    // unchanged: polling OpenClipboard every 10ms contends directly with the target app's
    // Ctrl+C clipboard write. On Win32, EmptyClipboard/SetClipboardData always advances
    // `GetClipboardSequenceNumber()` even when copying identical text.
    if clipboard_version() == initial_version {
        return None;
    }
    Some(read_selection_payload())
}

pub fn finish_selection_copy(
    saved: &CopySnapshot,
    text: String,
    observed_version: i64,
) -> Result<(String, i64), &'static str> {
    if clipboard_version() != observed_version {
        return Err("selection_copy_changed");
    }
    let restored_version = restore_clipboard(saved, true)?;
    Ok((text, restored_version))
}

pub fn restore_selection_copy_if_changed(
    saved: &CopySnapshot,
    expected_version: Option<i64>,
) -> Result<Option<i64>, &'static str> {
    let current = clipboard_version();
    if current == saved.version {
        return Ok(None);
    }
    if expected_version.is_some_and(|expected| current != expected) {
        return Ok(None);
    }
    let restored = restore_clipboard(saved, true)?;
    Ok(Some(restored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16le_trimmed_decodes_and_strips_nul_and_whitespace() {
        let mut bytes = Vec::new();
        for unit in "  hello 世界 \r\n".encode_utf16().chain(std::iter::once(0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            decode_utf16le_trimmed(&bytes).as_deref(),
            Some("hello 世界")
        );
        assert_eq!(decode_utf16le_trimmed(&[0, 0]), None);
    }

    #[test]
    fn non_hglobal_formats_and_snapshot_budget_are_guarded() {
        assert!(is_non_hglobal_clipboard_format(u32::from(CF_BITMAP.0)));
        assert!(!is_non_hglobal_clipboard_format(u32::from(
            CF_UNICODETEXT.0
        )));

        let mut remaining = 100usize;
        let mut degraded = false;
        assert!(try_reserve_budget(60, &mut remaining, &mut degraded));
        assert_eq!(remaining, 40);
        assert!(!degraded);
        assert!(!try_reserve_budget(50, &mut remaining, &mut degraded));
        assert!(degraded);
    }

    #[test]
    fn edge_fingerprint_distinguishes_length_and_ends() {
        assert_ne!(utf8_edge_fingerprint(b"abc"), utf8_edge_fingerprint(b"abd"));
        let a = format!("{}X{}", "a".repeat(80), "b".repeat(80));
        let b = format!("{}Y{}", "a".repeat(80), "b".repeat(80));
        // Same length & edges produce same fast-path fingerprint; different tail differs.
        assert_eq!(
            utf8_edge_fingerprint(a.as_bytes()),
            utf8_edge_fingerprint(b.as_bytes())
        );
        let c = format!("{}X{}", "a".repeat(80), "c".repeat(80));
        assert_ne!(
            utf8_edge_fingerprint(a.as_bytes()),
            utf8_edge_fingerprint(c.as_bytes())
        );
    }
}
