//! The legal names `create` derives or accepts: a folder name or `--name`.

use std::path::Path;

use super::ProjectError;
use crate::printable::printable;

/// The name of a plain folder: `local/<folder name, lowercased>`, refused
/// with a suggested `--name` when that is not one legal segment (OQ9).
pub(super) fn folder_name(path: &Path) -> Result<String, ProjectError> {
    let raw = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let segment = raw.to_lowercase();
    if legal(&segment) {
        return Ok(format!("local/{segment}"));
    }
    Err(ProjectError::Refused(format!(
        "the folder name `{}` is not a legal project name (one segment of a-z, 0-9, \
         `.`, `_` and `-`); run again with {}",
        printable(&raw),
        suggestion(&raw)
    )))
}

/// A `--name`, as `<segment>` or `local/<segment>`.
pub(super) fn local_name(given: &str) -> Result<String, ProjectError> {
    let lowered = given.trim().to_lowercase();
    let segment = lowered.strip_prefix("local/").unwrap_or(&lowered);
    if legal(segment) {
        return Ok(format!("local/{segment}"));
    }
    Err(ProjectError::Refused(format!(
        "`{}` is not a legal project name (one segment of a-z, 0-9, `.`, `_` and `-`); \
         run again with {}",
        printable(given),
        suggestion(segment)
    )))
}

/// One legal name segment: `[a-z0-9._-]+`, neither `.` nor `..`.
fn legal(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// `--name <s>`: *raw* lowercased, each run of illegal characters one `-`,
/// leading and trailing `-` trimmed (`My Notes` gives `my-notes`).
fn suggestion(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if legal(out) {
        format!("`--name {out}`")
    } else {
        "`--name <name>`".to_string()
    }
}
