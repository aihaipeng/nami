use std::path::{Path, PathBuf};

use reqwest::Url;

use super::{classify, MAX_FILE_COUNT};

const MAX_LOCAL_PATH_BYTES: usize = 4096;
const WINDOWS_RESERVED_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, PartialEq, Eq)]
pub enum OpenTarget {
    Link(Url),
    Email(Url),
    File(PathBuf),
}

impl OpenTarget {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Email(_) => "email",
            Self::File(_) => "file",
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
    let path = paths
        .get(file_index.unwrap_or(0))
        .ok_or("invalid_argument")?;
    let path = PathBuf::from(path);
    if is_safe_local_file_path(&path) {
        Ok(Some(OpenTarget::File(path)))
    } else {
        Err("storage_corrupt".into())
    }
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
    if let Some(path) = resolve_local_file_path(text) {
        return Ok(Some(OpenTarget::File(path)));
    }
    let value = classify::trim_classify_noise(text);
    if value.is_empty()
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Ok(None);
    }
    if let Some(link) = classify::parse_link(value) {
        return Ok(Some(OpenTarget::Link(link.url)));
    }
    if let Some(email) = classify::parse_email(value) {
        return Ok(Some(OpenTarget::Email(email.mailto_url)));
    }
    Ok(None)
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
            text("github.com/aihaipeng/nami"),
            Some(OpenTarget::Link(
                Url::parse("https://github.com/aihaipeng/nami").unwrap()
            ))
        );
        assert_eq!(
            text("ftp://ftp.example.com/pub"),
            Some(OpenTarget::Link(
                Url::parse("ftp://ftp.example.com/pub").unwrap()
            ))
        );
        assert_eq!(
            text("a+b?c%0a@example.test"),
            Some(OpenTarget::Email(
                Url::parse("mailto:a%2Bb%3Fc%250a@example.test").unwrap()
            ))
        );
        assert_eq!(
            text("mailto:team@example.com"),
            Some(OpenTarget::Email(
                Url::parse("mailto:team@example.com").unwrap()
            ))
        );
        for value in [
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
            "a..b@example.test",
        ] {
            assert_eq!(text(value), None, "{value}");
        }
    }

    #[test]
    fn file_groups_default_to_first_path_and_never_accept_caller_paths() {
        let root = std::env::temp_dir();
        let first = root.join("first.txt").to_string_lossy().into_owned();
        let second = root.join("second file.txt").to_string_lossy().into_owned();
        let photo = root.join("photo.png").to_string_lossy().into_owned();
        let bad = root.join("bad\0.png").to_string_lossy().into_owned();
        let files = serde_json::to_string(&[&first, &second]).unwrap();
        assert_eq!(
            resolve("files", &files, None).unwrap(),
            Some(OpenTarget::File(first.clone().into()))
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
            resolve_paths(&[first.clone(), second], None).unwrap(),
            Some(OpenTarget::File(first.into()))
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
        // POSIX rejections: UNC-style double slash, /dev special devices, multiline, file://
        for rejected in [
            "//server/share/photo.png",
            "/dev/zero",
            "/dev/urandom",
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
}
