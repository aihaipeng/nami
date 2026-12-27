#[cfg(unix)]
use std::io::Read;
use std::path::{Path, PathBuf};

use reqwest::Url;

use super::{classify, MAX_FILE_COUNT};

const MAX_LOCAL_PATH_BYTES: usize = 4096;
const MACOS_ROOT_DIRS: &[&str] = &[
    "Applications",
    "Library",
    "System",
    "Users",
    "Volumes",
    "bin",
    "cores",
    "etc",
    "home",
    "nix",
    "opt",
    "private",
    "sbin",
    "tmp",
    "usr",
    "var",
];
const WINDOWS_RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
const REVEAL_FALLBACK_EXTENSIONS: &[&str] = &[
    "action",
    "appimage",
    "appinstaller",
    "applescript",
    "application",
    "appref-ms",
    "appx",
    "bash",
    "bat",
    "bin",
    "chm",
    "cmd",
    "com",
    "command",
    "component",
    "cpl",
    "csh",
    "deb",
    "desktop",
    "diagcab",
    "dmg",
    "dylib",
    "exe",
    "fileloc",
    "fish",
    "framework",
    "ftploc",
    "hta",
    "img",
    "inetloc",
    "inf",
    "iso",
    "jar",
    "jnlp",
    "js",
    "jse",
    "kext",
    "ksh",
    "library-ms",
    "lnk",
    "mailloc",
    "mobileconfig",
    "mpkg",
    "msc",
    "msi",
    "msix",
    "msp",
    "osa",
    "osax",
    "pif",
    "pkg",
    "plugin",
    "prefpane",
    "ps1",
    "psd1",
    "psm1",
    "py",
    "pyw",
    "qlgenerator",
    "reg",
    "rpm",
    "run",
    "saver",
    "scf",
    "scpt",
    "scptd",
    "scr",
    "searchconnector-ms",
    "settingcontent-ms",
    "sh",
    "shortcut",
    "so",
    "sparsebundle",
    "sparseimage",
    "tcsh",
    "terminal",
    "tool",
    "url",
    "vb",
    "vbe",
    "vbs",
    "vhd",
    "vhdx",
    "webloc",
    "website",
    "workflow",
    "ws",
    "wsf",
    "wsh",
    "xip",
    "zsh",
];

#[derive(Debug, PartialEq, Eq)]
pub enum OpenTarget {
    Link(Url),
    Email(Url),
    File(PathBuf),
    Files(Vec<PathBuf>),
}

impl OpenTarget {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Email(_) => "email",
            Self::File(_) | Self::Files(_) => "file",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum OpenExecution {
    Link(Url),
    Email(Url),
    OpenFile(PathBuf),
    RevealFiles(Vec<PathBuf>),
}

impl OpenExecution {
    pub fn ui_kind(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Email(_) => "email",
            Self::OpenFile(_) | Self::RevealFiles(_) => "file",
        }
    }
}

fn has_reveal_fallback_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return false;
    };
    REVEAL_FALLBACK_EXTENSIONS
        .iter()
        .any(|blocked| ext.eq_ignore_ascii_case(blocked))
}

#[cfg(unix)]
fn has_executable_binary_magic(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    let mut read = 0usize;
    while read < magic.len() {
        match file.read(&mut magic[read..]) {
            Ok(0) => break,
            Ok(n) => read += n,
            Err(_) => return false,
        }
    }
    if read >= 2 && &magic[..2] == b"#!" {
        return true;
    }
    if read < 4 {
        return false;
    }
    matches!(
        magic,
        [0xfe, 0xed, 0xfa, 0xce]
            | [0xce, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xca, 0xfe, 0xba, 0xbe]
            | [0xbe, 0xba, 0xfe, 0xca]
            | [0x7f, b'E', b'L', b'F']
    )
}

/// Returns true when opening a local file directly via the OS could execute an arbitrary
/// script, binary, installer, or disk image rather than opening a normal document, folder,
/// or `.app` bundle. Callers fall back to revealing such targets in Finder/File Manager.
pub fn should_fallback_to_reveal(path: &Path) -> bool {
    if has_reveal_fallback_extension(path) {
        return true;
    }
    let canonical = std::fs::canonicalize(path).ok();
    if let Some(target) = canonical.as_deref() {
        if target != path && has_reveal_fallback_extension(target) {
            return true;
        }
    }
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (metadata.permissions().mode() & 0o111) != 0 {
            let no_extension = path.extension().is_none()
                || canonical
                    .as_deref()
                    .is_some_and(|target| target.extension().is_none());
            if no_extension || has_executable_binary_magic(path) {
                return true;
            }
        }
    }
    false
}

pub fn resolve_execution(
    target: OpenTarget,
    record_kind: &str,
    execute: bool,
) -> Result<Option<OpenExecution>, String> {
    match target {
        OpenTarget::Link(url) => Ok(Some(OpenExecution::Link(url))),
        OpenTarget::Email(url) => Ok(Some(OpenExecution::Email(url))),
        OpenTarget::File(path) => {
            if execute || record_kind == "text" {
                let err = match super::probe_local_path_availability(&path) {
                    super::LocalPathAvailability::Exists => None,
                    super::LocalPathAvailability::AccessDenied => Some("clipboard_file_denied"),
                    super::LocalPathAvailability::Missing => Some("clipboard_file_missing"),
                };
                if let Some(code) = err {
                    return if execute { Err(code.into()) } else { Ok(None) };
                }
            }
            if should_fallback_to_reveal(&path) {
                Ok(Some(OpenExecution::RevealFiles(vec![path])))
            } else {
                let target = std::fs::canonicalize(&path).unwrap_or(path);
                Ok(Some(OpenExecution::OpenFile(target)))
            }
        }
        OpenTarget::Files(paths) => {
            if execute {
                let (existing, _) = super::retain_accessible_paths(paths, PathBuf::as_path)
                    .map_err(str::to_owned)?;
                Ok(Some(OpenExecution::RevealFiles(existing)))
            } else {
                Ok(Some(OpenExecution::RevealFiles(paths)))
            }
        }
    }
}

fn is_windows_drive_prefix(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn strip_windows_extended_local_prefix(value: &str) -> Option<&str> {
    let rest = value.strip_prefix(r"\\?\")?;
    is_windows_drive_prefix(rest).then_some(rest)
}

fn is_windows_reserved_component(segment: &str) -> bool {
    let stem = segment
        .split('.')
        .next()
        .unwrap_or(segment)
        .trim_end_matches([' ', '.']);
    !stem.is_empty()
        && WINDOWS_RESERVED_DEVICE_NAMES
            .iter()
            .any(|name| stem.eq_ignore_ascii_case(name))
}

fn has_unsafe_windows_components(drive_path: &str) -> bool {
    // Reject alternate data streams or stray colons beyond the drive letter (`C:`).
    let rest = &drive_path[2..];
    if rest.contains(':') {
        return true;
    }
    rest.split(['\\', '/'])
        .filter(|segment| !segment.is_empty())
        .any(is_windows_reserved_component)
}

fn is_posix_device_path(value: &str) -> bool {
    value == "/dev" || value.starts_with("/dev/")
}

fn has_macos_root_dir(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('/') else {
        return false;
    };
    let first_segment = rest.split('/').next().unwrap_or("");
    MACOS_ROOT_DIRS.contains(&first_segment)
}

fn is_safe_local_path_str(raw: &str, windows_syntax: bool) -> bool {
    if raw.is_empty() || raw.len() > MAX_LOCAL_PATH_BYTES || raw.contains('\0') {
        return false;
    }
    if raw.starts_with("//") {
        return false;
    }
    if windows_syntax {
        if let Some(local) = strip_windows_extended_local_prefix(raw) {
            return !has_unsafe_windows_components(local);
        }
        if raw.starts_with(r"\\") {
            return false;
        }
        is_windows_drive_prefix(raw) && !has_unsafe_windows_components(raw)
    } else {
        if raw.starts_with(r"\\") || is_posix_device_path(raw) {
            return false;
        }
        raw.starts_with('/')
    }
}

/// Guards filesystem probes (`metadata`, `File::open`, previews) against UNC network shares
/// (which block and risk SMB/NTLM leaks on Windows), Windows device namespaces/reserved names,
/// and POSIX `/dev/*` special files.
pub fn is_safe_local_file_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    is_safe_local_path_str(raw, cfg!(windows)) && path.is_absolute()
}

fn current_home_dir() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("USERPROFILE")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                let drive = std::env::var("HOMEDRIVE").ok()?;
                let path = std::env::var("HOMEPATH").ok()?;
                let combined = format!("{drive}{path}");
                (!combined.trim().is_empty()).then_some(combined)
            })
    }
    #[cfg(not(windows))]
    {
        std::env::var("HOME")
            .ok()
            .filter(|value| !value.trim().is_empty())
    }
}

fn strip_matching_quotes(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        let quote = bytes[0] as char;
        let inner = &value[1..value.len() - 1];
        if !inner.contains(quote) {
            return inner.trim();
        }
    }
    value
}

fn expand_tilde(value: &str, home_dir: Option<&str>, windows_syntax: bool) -> Option<String> {
    let tail = if let Some(rest) = value.strip_prefix("~/") {
        rest
    } else if windows_syntax {
        value.strip_prefix(r"~\")?
    } else {
        return None;
    };
    let home = home_dir?.trim();
    if !is_safe_local_path_str(home, windows_syntax) {
        return None;
    }
    let sep = if windows_syntax { '\\' } else { '/' };
    let trimmed_home = home.trim_end_matches(['/', '\\']);
    let mut joined = String::with_capacity(trimmed_home.len() + 1 + tail.len());
    joined.push_str(trimmed_home);
    joined.push(sep);
    if windows_syntax {
        for ch in tail.chars() {
            joined.push(if ch == '/' { '\\' } else { ch });
        }
    } else {
        joined.push_str(tail);
    }
    Some(joined)
}

/// Parses a single-line plain-text local file path for the specified OS syntax.
/// Supports symmetric surrounding quotes (e.g. Windows Explorer "Copy as path" `"C:\..."`),
/// `~/` / `~\` home expansion, and rejects UNC shares, device namespaces, and reserved device names.
pub fn parse_local_path_for(
    text: &str,
    home_dir: Option<&str>,
    windows_syntax: bool,
) -> Option<PathBuf> {
    let trimmed = classify::trim_classify_noise(text);
    if trimmed.is_empty()
        || trimmed.len() > MAX_LOCAL_PATH_BYTES + 2
        || trimmed
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    let unquoted = strip_matching_quotes(trimmed);
    if unquoted.is_empty() || unquoted.len() > MAX_LOCAL_PATH_BYTES {
        return None;
    }
    let candidate = if unquoted.starts_with("~/") || (windows_syntax && unquoted.starts_with(r"~\"))
    {
        expand_tilde(unquoted, home_dir, windows_syntax)?
    } else {
        if !windows_syntax && !has_macos_root_dir(unquoted) {
            return None;
        }
        unquoted.to_owned()
    };
    if !is_safe_local_path_str(&candidate, windows_syntax) {
        return None;
    }
    Some(PathBuf::from(candidate))
}

/// Resolves plain text representing a safe absolute local file path on the current OS.
pub fn resolve_local_file_path(text: &str) -> Option<PathBuf> {
    let home = current_home_dir();
    let path = parse_local_path_for(text, home.as_deref(), cfg!(windows))?;
    path.is_absolute().then_some(path)
}

pub fn resolve_paths(
    paths: &[String],
    file_index: Option<usize>,
) -> Result<Option<OpenTarget>, String> {
    if paths.is_empty() || paths.len() > MAX_FILE_COUNT {
        return Err("storage_corrupt".into());
    }
    if let Some(index) = file_index {
        let path = paths.get(index).ok_or("invalid_argument")?;
        let path = PathBuf::from(path);
        return if is_safe_local_file_path(&path) {
            Ok(Some(OpenTarget::File(path)))
        } else {
            Err("storage_corrupt".into())
        };
    }
    if paths.len() == 1 {
        let path = PathBuf::from(&paths[0]);
        return if is_safe_local_file_path(&path) {
            Ok(Some(OpenTarget::File(path)))
        } else {
            Err("storage_corrupt".into())
        };
    }
    let mut resolved = Vec::with_capacity(paths.len());
    for raw in paths {
        let path = PathBuf::from(raw);
        if !is_safe_local_file_path(&path) {
            return Err("storage_corrupt".into());
        }
        resolved.push(path);
    }
    Ok(Some(OpenTarget::Files(resolved)))
}

pub fn resolve(
    kind: &str,
    text: &str,
    file_index: Option<usize>,
) -> Result<Option<OpenTarget>, String> {
    if kind == "files" {
        let paths: Vec<String> = serde_json::from_str(text).map_err(|_| "storage_corrupt")?;
        return resolve_paths(&paths, file_index);
    }
    if file_index.is_some() {
        return Err("invalid_argument".into());
    }
    if kind != "text" {
        return Ok(None);
    }
    let value = classify::trim_classify_noise(text);
    if value.is_empty()
        || value.len() > (MAX_LOCAL_PATH_BYTES + 2).max(classify::MAX_LINK_OR_EMAIL_UTF8_BYTES)
    {
        return Ok(None);
    }
    if let Some(path) = resolve_local_file_path(value) {
        return Ok(Some(OpenTarget::File(path)));
    }
    if let Some(link) = classify::parse_link(value) {
        return Ok(Some(OpenTarget::Link(link.url)));
    }
    if let Some(email) = classify::parse_email(value) {
        return Ok(Some(OpenTarget::Email(email.mailto_url)));
    }
    Ok(None)
}

/// Resolves an inline URL or `mailto:` target for `clipboard_open_url` without allowing file paths.
pub fn resolve_url_execution(url: &str) -> Result<OpenExecution, String> {
    match resolve("text", url, None)? {
        Some(OpenTarget::Link(link)) => Ok(OpenExecution::Link(link)),
        Some(OpenTarget::Email(email)) => Ok(OpenExecution::Email(email)),
        _ => Err("invalid_argument".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_single_web_or_email_targets_and_encodes_recipient() {
        let text = |value| resolve("text", value, None).unwrap();
        assert_eq!(
            text("  www.example.test/abc  "),
            Some(OpenTarget::Link(
                Url::parse("https://www.example.test/abc").unwrap()
            ))
        );
        assert_eq!(
            text("a+b@example.test"),
            Some(OpenTarget::Email(
                Url::parse("mailto:a%2Bb@example.test").unwrap()
            ))
        );
        assert_eq!(
            text("mailto:team@example.com"),
            Some(OpenTarget::Email(
                Url::parse("mailto:team@example.com").unwrap()
            ))
        );
        #[cfg(not(windows))]
        {
            assert_eq!(
                text("/Users/demo/icon@2x.png"),
                Some(OpenTarget::File(PathBuf::from("/Users/demo/icon@2x.png")))
            );
            assert_eq!(
                classify::classify_text_subtype("/Users/demo/icon@2x.png"),
                None
            );
            assert_eq!(
                classify::classify_text_subtype("~/Desktop/logo@3x.png"),
                None
            );
        }
        for value in [
            "ftp://ftp.example.com/pub",
            "ftps://files.example.org/backup",
            "github.com/atheboron/nami",
            "4.现有解析器的高频边界补全",
            "www.1.中文",
            "MacBook.Pro",
            "example.test",
            "README.md",
            "main.rs",
            "user.id",
            "www.localhost",
            "www.1.2",
            "http://12345",
            "http://foo",
            "https://example.com)",
            "see https://example.test",
            "https://example.test\nappendix",
            "https:///example.test",
            "https://x@y.test",
            "file:///tmp/test",
            "javascript:alert(1)",
            "mailto:a@example.test?bcc=x",
            "react@19.3.1",
            "user@192.168.1.1",
            "a@example.test,b@example.test",
            "a@example.test?subject=x",
            "a+b?c%0a@example.test",
            "a..b@example.test",
            "icon@2x.png",
            "logo@3x.webp",
            "draft@v2.md",
            "root@server.local",
            "logo@2x.ai",
            "#channel@workspace.slack",
            "assets/icons/btn@2x.svg",
        ] {
            assert_eq!(text(value), None, "{value}");
        }
    }

    #[test]
    fn enforces_text_target_limits_after_trimming_copy_noise() {
        let prefix = "https://example.com/";
        let noise = "\u{200b}".repeat(4096);
        for ch in ['a', '界', '🎉'] {
            let tail = ch
                .to_string()
                .repeat((4096 - prefix.len()) / ch.len_utf16());
            let link = format!("{prefix}{tail}");
            assert_eq!(link.encode_utf16().count(), 4096);
            let padded = format!("{noise}{link}{noise}");
            assert!(matches!(
                resolve("text", &padded, None).unwrap(),
                Some(OpenTarget::Link(_))
            ));
            let too_long = format!("{link}a");
            assert_eq!(resolve("text", &too_long, None).unwrap(), None);
        }

        let root = if cfg!(windows) { r"C:\Temp\" } else { "/tmp/" };
        let path = format!("{root}{}", "x".repeat(4096 - root.len()));
        let quoted = format!("{noise}\"{path}\"{noise}");
        assert_eq!(
            resolve("text", &quoted, None).unwrap(),
            Some(OpenTarget::File(PathBuf::from(&path)))
        );
        let too_long = format!("\"{path}a\"");
        assert_eq!(resolve("text", &too_long, None).unwrap(), None);

        let oversized = "x".repeat(classify::MAX_LINK_OR_EMAIL_UTF8_BYTES + 1);
        let padded = format!("{noise}{oversized}{noise}");
        assert_eq!(resolve("text", &padded, None).unwrap(), None);
    }

    #[test]
    fn file_groups_resolve_multi_files_and_never_accept_caller_paths() {
        let root = std::env::temp_dir();
        let first = root.join("first.txt").to_string_lossy().into_owned();
        let second = root.join("second file.txt").to_string_lossy().into_owned();
        let photo = root.join("photo.png").to_string_lossy().into_owned();
        let bad = root.join("bad\0.png").to_string_lossy().into_owned();
        let files = serde_json::to_string(&[&first, &second]).unwrap();
        assert_eq!(
            resolve("files", &files, None).unwrap(),
            Some(OpenTarget::Files(vec![
                first.clone().into(),
                second.clone().into()
            ]))
        );
        assert_eq!(
            resolve("files", &files, Some(0)).unwrap(),
            Some(OpenTarget::File(first.clone().into()))
        );
        assert_eq!(
            resolve("files", &files, Some(1)).unwrap(),
            Some(OpenTarget::File(second.clone().into()))
        );
        assert!(resolve("files", &files, Some(2)).is_err());
        assert!(resolve("files", r#"["relative.txt"]"#, None).is_err());
        assert!(resolve("text", &first, Some(0)).is_err());
        assert_eq!(
            resolve_paths(&[first.clone(), second.clone()], None).unwrap(),
            Some(OpenTarget::Files(vec![first.into(), second.into()]))
        );
        assert_eq!(
            resolve_paths(std::slice::from_ref(&photo), None).unwrap(),
            Some(OpenTarget::File(photo.clone().into()))
        );
        assert_eq!(
            resolve_paths(std::slice::from_ref(&photo), Some(0)).unwrap(),
            Some(OpenTarget::File(photo.clone().into()))
        );
        assert!(resolve_paths(&[], None).is_err());
        assert!(resolve_paths(&["relative.png".into()], None).is_err());
        assert!(resolve_paths(&[bad], None).is_err());
        assert!(resolve_paths(&[photo], Some(1)).is_err());
        #[cfg(not(windows))]
        assert!(resolve_paths(&["/dev/zero".into()], None).is_err());
    }

    #[test]
    fn resolve_execution_opens_safe_targets_and_falls_back_for_executables_and_multi_files() {
        let dir = std::env::temp_dir().join(format!(
            "nami-open-target-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("notes.pdf");
        let folder = dir.join("folder");
        let app_bundle = dir.join("Demo.app");
        let script = dir.join("run.command");
        let shell = dir.join("deploy.sh");
        let installer = dir.join("Setup.pkg");
        let disk_image = dir.join("Archive.dmg");
        let fat_photo = dir.join("usb-photo.png");
        let unix_bin = dir.join("mytool");
        let macho_bin = dir.join("tool.dat");
        std::fs::write(&doc, b"%PDF-1.4").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&app_bundle).unwrap();
        std::fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(&shell, b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(&installer, b"pkg").unwrap();
        std::fs::write(&disk_image, b"dmg").unwrap();
        std::fs::write(&fat_photo, b"\x89PNG\r\n\x1a\n").unwrap();
        std::fs::write(&unix_bin, b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(&macho_bin, [0xcf, 0xfa, 0xed, 0xfe, 0x00, 0x00]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for file in [&fat_photo, &unix_bin, &macho_bin] {
                std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            std::os::unix::fs::symlink(&script, dir.join("alias-note.txt")).unwrap();
        }

        // Safe single targets open directly.
        for safe in [&doc, &folder, &app_bundle, &fat_photo] {
            assert!(!should_fallback_to_reveal(safe), "{safe:?}");
            assert_eq!(
                resolve_execution(OpenTarget::File(safe.clone()), "files", true).unwrap(),
                Some(OpenExecution::OpenFile(
                    std::fs::canonicalize(safe).unwrap()
                ))
            );
        }

        // Scripts, installers, disk images, extensionless +x files, Mach-O binaries, and symlinks to scripts fall back to Reveal.
        for risky in [&script, &shell, &installer, &disk_image] {
            assert!(should_fallback_to_reveal(risky), "{risky:?}");
            let exec = resolve_execution(OpenTarget::File(risky.clone()), "text", false)
                .unwrap()
                .unwrap();
            assert_eq!(exec.ui_kind(), "file");
            assert_eq!(exec, OpenExecution::RevealFiles(vec![risky.clone()]));
        }
        #[cfg(unix)]
        {
            for risky in [&unix_bin, &macho_bin, &dir.join("alias-note.txt")] {
                assert!(should_fallback_to_reveal(risky), "{risky:?}");
            }
        }

        // Multi-file groups always reveal existing files and reject only when all files are missing.
        let missing = dir.join("missing.txt");
        assert_eq!(
            resolve_execution(
                OpenTarget::Files(vec![missing.clone(), doc.clone()]),
                "files",
                true,
            )
            .unwrap(),
            Some(OpenExecution::RevealFiles(vec![doc]))
        );
        assert_eq!(
            resolve_execution(
                OpenTarget::Files(vec![missing.clone(), dir.join("missing-2.txt")]),
                "files",
                true,
            ),
            Err("clipboard_file_missing".into())
        );
        // Non-existent text paths return None on probe and clipboard_file_missing on execute.
        assert_eq!(
            resolve_execution(OpenTarget::File(missing.clone()), "text", false).unwrap(),
            None
        );
        assert_eq!(
            resolve_execution(OpenTarget::File(missing), "text", true),
            Err("clipboard_file_missing".into())
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let locked = dir.join("locked");
            let denied = locked.join("protected.txt");
            std::fs::create_dir_all(&locked).unwrap();
            std::fs::write(&denied, b"protected").unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            let enforced = matches!(
                std::fs::metadata(&denied),
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied
            );
            let single_res = resolve_execution(OpenTarget::File(denied.clone()), "files", true);
            let list_res = resolve_execution(OpenTarget::Files(vec![denied]), "files", true);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            if enforced {
                assert_eq!(single_res, Err("clipboard_file_denied".into()));
                assert_eq!(list_res, Err("clipboard_file_denied".into()));
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_posix_and_windows_local_paths_while_blocking_unc_and_device_paths() {
        // POSIX: bare, quoted, tilde-expanded
        assert_eq!(
            parse_local_path_for(
                "/Users/demo/Library/Containers/com.example.chat/Data/a.jpg",
                Some("/Users/demo"),
                false
            ),
            Some(PathBuf::from(
                "/Users/demo/Library/Containers/com.example.chat/Data/a.jpg"
            ))
        );
        assert_eq!(
            parse_local_path_for(
                "  '/Users/demo/My Photos/shot.png'  ",
                Some("/Users/demo"),
                false
            ),
            Some(PathBuf::from("/Users/demo/My Photos/shot.png"))
        );
        assert_eq!(
            parse_local_path_for("~/Desktop/shot.webp", Some("/Users/demo"), false),
            Some(PathBuf::from("/Users/demo/Desktop/shot.webp"))
        );
        for (raw, expected) in [
            ("/Applications/Nami.app", "/Applications/Nami.app"),
            ("/tmp", "/tmp"),
            ("/tmp/", "/tmp/"),
            ("/opt/homebrew/bin", "/opt/homebrew/bin"),
            ("/private/tmp/a.txt", "/private/tmp/a.txt"),
        ] {
            assert_eq!(
                parse_local_path_for(raw, Some("/Users/demo"), false),
                Some(PathBuf::from(expected)),
                "expected POSIX acceptance for {raw:?}"
            );
        }
        // POSIX rejections: UNC-style double slash, /dev special devices, non-macOS roots, multiline, file://
        for rejected in [
            "//server/share/photo.png",
            "/dev/zero",
            "/dev/urandom",
            "/learn",
            "/compact",
            "/help",
            "/api/v1/users",
            "/v1/clipboard/sync",
            "/users/123",
            "/Users apple",
            "/tmp foo",
            "/plan fix/bug",
            "/",
            r"\\server\share\a.png",
            "file:///tmp/photo.png",
            "/tmp/a.png\n/tmp/b.png",
            "relative/photo.png",
        ] {
            assert_eq!(
                parse_local_path_for(rejected, Some("/Users/demo"), false),
                None,
                "expected POSIX rejection for {rejected:?}"
            );
        }

        // Windows: drive paths, Explorer "Copy as path" quotes, forward slashes, \\?\ local prefix, tilde
        assert_eq!(
            parse_local_path_for(
                r#"  "C:\Users\Alice\Pictures\photo.jpg"  "#,
                Some(r"C:\Users\Alice"),
                true
            ),
            Some(PathBuf::from(r"C:\Users\Alice\Pictures\photo.jpg"))
        );
        assert_eq!(
            parse_local_path_for("D:/Exports/banner.png", Some(r"C:\Users\Alice"), true),
            Some(PathBuf::from("D:/Exports/banner.png"))
        );
        assert_eq!(
            parse_local_path_for(
                r"\\?\C:\Long\Path\image.webp",
                Some(r"C:\Users\Alice"),
                true
            ),
            Some(PathBuf::from(r"\\?\C:\Long\Path\image.webp"))
        );
        assert_eq!(
            parse_local_path_for(r"~\Pictures/shot.png", Some(r"C:\Users\Alice"), true),
            Some(PathBuf::from(r"C:\Users\Alice\Pictures\shot.png"))
        );
        // Windows rejections: UNC network shares (prevent SMB blocking/NTLM leaks), device namespaces, reserved names, ADS
        for rejected in [
            r"\\server\share\photo.jpg",
            r"\\?\UNC\server\share\photo.jpg",
            r"\\.\PhysicalDrive0",
            r"\\?\Volume{1234}\a.png",
            r"C:\Temp\NUL.png",
            r"C:\Temp\con",
            r"C:\Temp\COM1.jpg",
            r"C:\Temp\photo.jpg:Zone.Identifier",
            "C:relative\\photo.jpg",
            "//server/share/photo.jpg",
            "file:///C:/Temp/photo.jpg",
        ] {
            assert_eq!(
                parse_local_path_for(rejected, Some(r"C:\Users\Alice"), true),
                None,
                "expected Windows rejection for {rejected:?}"
            );
        }
    }

    #[test]
    fn resolve_url_execution_supports_links_and_mailto_and_rejects_files_or_unsafe_schemes() {
        assert_eq!(
            resolve_url_execution("https://example.test/docs").unwrap(),
            OpenExecution::Link(Url::parse("https://example.test/docs").unwrap())
        );
        assert_eq!(
            resolve_url_execution("mailto:support@example.com").unwrap(),
            OpenExecution::Email(Url::parse("mailto:support@example.com").unwrap())
        );
        for rejected in [
            "/tmp/secret.txt",
            "file:///tmp/secret.txt",
            "javascript:alert(1)",
            "ftp://ftp.example.com/pub",
        ] {
            assert_eq!(
                resolve_url_execution(rejected),
                Err("invalid_argument".into())
            );
        }
    }

    #[test]
    fn reveals_webloc_and_shebang_scripts_and_canonicalizes_opened_symlinks() {
        let root = std::env::temp_dir().join(format!("nami-open-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let webloc = root.join("evil.webloc");
        std::fs::write(&webloc, "placeholder").unwrap();
        assert!(should_fallback_to_reveal(&webloc));

        for ext in ["js", "vbe", "msc", "msix", "vhdx", "chm", "cpl"] {
            let risky = root.join(format!("payload.{ext}"));
            std::fs::write(&risky, "placeholder").unwrap();
            assert!(
                should_fallback_to_reveal(&risky),
                "expected .{ext} to fall back to reveal"
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = root.join("run.out");
            std::fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(should_fallback_to_reveal(&script));

            let real_doc = root.join("notes.txt");
            std::fs::write(&real_doc, "hello").unwrap();
            let link_doc = root.join("notes-link.txt");
            std::os::unix::fs::symlink(&real_doc, &link_doc).unwrap();
            let resolved = resolve_execution(OpenTarget::File(link_doc), "files", true)
                .unwrap()
                .unwrap();
            assert_eq!(
                resolved,
                OpenExecution::OpenFile(std::fs::canonicalize(&real_doc).unwrap())
            );
        }

        let _ = std::fs::remove_dir_all(root);
    }
}
