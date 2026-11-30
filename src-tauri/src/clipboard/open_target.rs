use std::path::{Path, PathBuf};

use reqwest::Url;

use super::{classify, MAX_FILE_COUNT};

#[derive(Debug, PartialEq, Eq)]
pub enum OpenTarget {
    Link(Url),
    Email(Url),
    File(PathBuf),
    ChooseFile,
}

impl OpenTarget {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Link(_) => "link",
            Self::Email(_) => "email",
            Self::File(_) => "file",
            Self::ChooseFile => "files",
        }
    }
}

pub fn resolve_paths(
    paths: &[String],
    file_index: Option<usize>,
) -> Result<Option<OpenTarget>, String> {
    if paths.is_empty() || paths.len() > MAX_FILE_COUNT {
        return Err("storage_corrupt".into());
    }
    if file_index.is_none() && paths.len() > 1 {
        return Ok(Some(OpenTarget::ChooseFile));
    }
    let path = paths
        .get(file_index.unwrap_or(0))
        .ok_or("invalid_argument")?;
    let path = PathBuf::from(path);
    if path.is_absolute() && !path.to_string_lossy().contains('\0') {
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
    let value = classify::trim_classify_noise(text);
    if value.is_empty()
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Ok(None);
    }
    let path = Path::new(value);
    if !value.starts_with("//") && path.is_absolute() {
        return Ok(Some(OpenTarget::File(path.into())));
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
    fn file_groups_require_a_choice_and_never_accept_a_path_from_the_caller() {
        let root = std::env::temp_dir();
        let first = root.join("first.txt").to_string_lossy().into_owned();
        let second = root.join("second file.txt").to_string_lossy().into_owned();
        let photo = root.join("photo.png").to_string_lossy().into_owned();
        let bad = root.join("bad\0.png").to_string_lossy().into_owned();
        let files = serde_json::to_string(&[&first, &second]).unwrap();
        assert_eq!(
            resolve("files", &files, None).unwrap(),
            Some(OpenTarget::ChooseFile)
        );
        assert_eq!(
            resolve("files", &files, Some(1)).unwrap(),
            Some(OpenTarget::File(second.into()))
        );
        assert!(resolve("files", &files, Some(2)).is_err());
        assert!(resolve("files", r#"["relative.txt"]"#, None).is_err());
        assert!(resolve("text", &first, Some(0)).is_err());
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
    }
}
