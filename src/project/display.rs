//! A path as a person reads it in a message (yaadgaar 1500).
//!
//! On Windows `Path::canonicalize` returns the verbatim form: `\\?\C:\repo`, or
//! `\\?\UNC\srv\share` for a share. It is a valid Win32 path, but `cmd.exe`
//! `cd` does not accept it and it is noise in a sentence. [`shown`] strips the
//! prefix for DISPLAY ONLY.
//!
//! **`canonical` AND EVERY MAP KEY STAY VERBATIM.** The key the map stores is
//! the canonical string; changing it would re-key every existing Windows map.
//! A message that prints a path for a person to read uses [`shown`]. A value
//! that is compared with, or written as, a key never does.

use std::path::Path;

/// *path* as text for a message.
pub(crate) fn shown(path: &Path) -> String {
    display_text(&path.display().to_string())
}

/// *text* without a Windows verbatim prefix: `\\?\C:\x` becomes `C:\x` and
/// `\\?\UNC\srv\share` becomes `\\srv\share`. Any other text, including a
/// verbatim form this function does not model (`\\?\Volume{..}\`, `\\.\`),
/// comes back unchanged.
///
/// A pure string function and not `cfg(windows)`: it runs, and is tested, on
/// every platform. A POSIX path may hold a backslash, so only the exact
/// prefixes below are touched.
pub(crate) fn display_text(text: &str) -> String {
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if starts_with_drive(rest) => rest.to_string(),
        _ => text.to_string(),
    }
}

/// `C:` followed by a separator or the end: a drive, not a volume GUID name.
fn starts_with_drive(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(d), Some(':'), None | Some('\\')) if d.is_ascii_alphabetic()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_drive_verbatim_prefix_is_stripped() {
        assert_eq!(display_text(r"\\?\C:\Users\max\repo"), r"C:\Users\max\repo");
        assert_eq!(
            display_text(r"\\?\d:\repo\.yadgar\project-id"),
            r"d:\repo\.yadgar\project-id"
        );
        assert_eq!(display_text(r"\\?\C:\"), r"C:\");
    }

    #[test]
    fn a_unc_verbatim_prefix_becomes_a_plain_unc_path() {
        assert_eq!(display_text(r"\\?\UNC\srv\share\repo"), r"\\srv\share\repo");
    }

    #[test]
    fn text_with_no_verbatim_prefix_is_unchanged() {
        for text in [
            r"C:\Users\max\repo",
            r"\\srv\share\repo",
            "/home/max/repo",
            "",
            r"\\?\",
            r"\\?\Volume{1234}\repo",
            r"\\?\C",
            r"\\.\C:\repo",
            r"repo\\?\C:\x",
        ] {
            assert_eq!(display_text(text), text, "{text}");
        }
    }

    #[test]
    fn a_posix_path_is_unchanged_and_shown_reads_the_path() {
        let path = PathBuf::from("/home/max/repo");
        assert_eq!(shown(&path), "/home/max/repo");
        // A backslash in a POSIX name is a name, not a prefix.
        assert_eq!(shown(Path::new("/tmp/a\\?\\b")), "/tmp/a\\?\\b");
    }

    #[test]
    fn shown_strips_a_verbatim_path_it_is_given() {
        assert_eq!(shown(Path::new(r"\\?\C:\repo")), r"C:\repo");
    }
}
