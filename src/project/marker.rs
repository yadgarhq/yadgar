//! `.yadgar/project-id`: the walk up for it, and the rules that decide
//! whether a marker found there is honoured. Split out of [`super`] along the
//! seam between finding the marker and naming the project.

use std::path::{Path, PathBuf};

use super::{canonical, first_segment_is_local};

/// Why a marker at *candidate* (in *dir*) naming *id* is ignored, or `None`
/// when it is honoured.
///
/// **A `local/` MARKER IS HONOURED ONLY IN A PLAIN FOLDER, NEVER THROUGH A
/// LINK.** Inside a git work tree it may have come with a clone, so somebody
/// else wrote it, and it would route the session into the caller's own local
/// project. The checks read filesystem metadata only and run no git: git
/// would read the repository's own config, and a hostile `core.fsmonitor`
/// runs a command. Every doubt ignores the marker (fails closed). A marker
/// naming any other project is unchanged: org repositories commit them.
fn local_marker_refusal(start: &Path, dir: &Path, id: &str) -> Option<&'static str> {
    if !first_segment_is_local(id) {
        return None;
    }
    let link = |p: &Path| {
        std::fs::symlink_metadata(p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
    };
    let marker_dir = dir.join(".yadgar");
    if link(&marker_dir) || link(&marker_dir.join("project-id")) {
        return Some("it is reached through a symbolic link");
    }
    let in_work_tree = start
        .ancestors()
        .any(|d| std::fs::symlink_metadata(d.join(".git")).is_ok());
    in_work_tree.then_some("it is inside a git work tree")
}

/// What the walk up for `.yadgar/project-id` found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Marker {
    Absent,
    /// The trimmed contents, which may be empty.
    Found(String),
    /// The file exists and cannot be read as text.
    Unreadable(PathBuf),
    /// Naming a `local/` project inside a git work tree or through a link:
    /// ignored, and the walk ends as for an empty file.
    Ignored(PathBuf),
}

/// Walk UP from *start* looking for `.yadgar/project-id`.
///
/// An ancestor's file overrides remote derivation, which is what makes a
/// monorepo subproject and a fresh checkout with no remote workable at all.
///
/// **THE FIRST FILE FOUND ENDS THE WALK, EVEN WHEN IT IS EMPTY**, and the
/// caller then falls through to the git remote. That is what
/// `_walk_project_id_file` does — it returns the first file's stripped contents
/// unconditionally, and `mint_project_id`'s `if override:` is falsy for `""` —
/// so an empty file means "I have nothing to say, use the remote". While this
/// kept walking, a grandparent's file won instead, and Python and Rust named
/// one repository two ways.
///
/// **A FILE THAT CANNOT BE READ ALSO ENDS THE WALK** (#1069 item 1), and names
/// nothing: it is not the same as one that is not there, and reading past it
/// would quietly use a different key than the one somebody wrote.
pub(crate) fn marker(start: &Path) -> Marker {
    marker_as(start, effective_uid())
}

/// [`marker`], with this process's effective uid handed in: the seam that
/// lets a test see a marker another user owns without `chown`.
pub(crate) fn marker_as(start: &Path, me: Option<u32>) -> Marker {
    let start = canonical(start);
    for dir in start.ancestors() {
        let marker_dir = dir.join(".yadgar");
        let candidate = marker_dir.join("project-id");
        // OWNERSHIP BEFORE ACCESS. The owner of `.yadgar` needs no access to
        // its contents, so a foreign marker directory is skipped even when it
        // cannot be entered; only one of this user's own can be Unreadable.
        // METADATA, NOT `is_file`: `is_file` is `false` for a file this
        // process may not look at (EACCES). Only NotFound means absent.
        let dir_meta = match std::fs::symlink_metadata(&marker_dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            other => other,
        };
        // THE UID IS UNKNOWN (the probe failed): a present marker fails
        // closed, as an unreadable one does. It is never skipped, so the walk
        // cannot reach an ancestor's marker or the origin instead.
        if cfg!(unix) && me.is_none() {
            match std::fs::symlink_metadata(&candidate) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => {
                    tracing::warn!(
                        "{} is not used: this process's uid could not be found, so its \
                         owner cannot be checked",
                        candidate.display()
                    );
                    return Marker::Unreadable(candidate);
                }
            }
        }
        if let Some(owner) = foreign(dir_meta.as_ref().ok(), me) {
            skipped(&marker_dir, owner);
            continue;
        }
        let file_meta = match std::fs::symlink_metadata(&candidate) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Marker::Unreadable(candidate),
            Ok(meta) => meta,
        };
        if let Some(owner) = foreign(Some(&file_meta), me) {
            skipped(&candidate, owner);
            continue;
        }
        match std::fs::metadata(&candidate) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Marker::Unreadable(candidate),
            Ok(meta) if !meta.is_file() => continue,
            Ok(_) => {}
        }
        return read_marker(&start, dir, candidate);
    }
    Marker::Absent
}

/// The owner in *meta* when it is not *me*. Fails closed: an unknown uid,
/// or metadata that could not be read, counts as foreign (`u32::MAX`).
/// Windows has no uid, and keeps the earlier behaviour.
#[cfg(unix)]
fn foreign(meta: Option<&std::fs::Metadata>, me: Option<u32>) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    match (meta.map(MetadataExt::uid), me) {
        (Some(owner), Some(me)) if owner == me => None,
        (Some(owner), _) => Some(owner),
        (None, _) => Some(u32::MAX),
    }
}

#[cfg(not(unix))]
fn foreign(_: Option<&std::fs::Metadata>, _: Option<u32>) -> Option<u32> {
    None
}

/// Say on stderr that *path* is skipped for its owner.
fn skipped(path: &Path, owner: u32) {
    tracing::warn!(
        "{} is owned by uid {owner}, not by this user, so it is skipped",
        path.display()
    );
}

/// Read the marker at *candidate*, in *dir*, found walking up from *start*.
fn read_marker(start: &Path, dir: &Path, candidate: PathBuf) -> Marker {
    let body = match std::fs::read_to_string(&candidate) {
        Ok(body) => body,
        Err(_) => return Marker::Unreadable(candidate),
    };
    // #1483 N6 (c): a marker FILE that is a symbolic link is never honoured,
    // whatever it names: the file it points at could hold any one-line key.
    // The walk ends and the origin names the project, as for a `local/` marker.
    if std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_symlink()) {
        tracing::warn!(
            "{} is a symbolic link, so it is ignored. Write the project key into \
             the file itself",
            candidate.display()
        );
        return Marker::Ignored(candidate);
    }
    if let Some(why) = local_marker_refusal(start, dir, &body) {
        tracing::warn!(
            "{} names the local project `{}`, and {why}, so it is ignored. To give \
             a plain folder a project, run `yaadgaar project create` there",
            candidate.display(),
            body.trim()
        );
        return Marker::Ignored(candidate);
    }
    Marker::Found(body.trim().to_string())
}

/// This process's effective uid, read from a probe file it creates in the
/// temporary directory: `libc::geteuid` is `unsafe`, and `unsafe_code` is
/// forbidden (as in `config::private::check_owner`). Read once. `None` when
/// the probe cannot be made; [`marker`] then reports a present marker as
/// unreadable (fails closed). Neither `rustix` nor an `unsafe` `geteuid` is
/// used: no new dependency, and `unsafe_code` stays forbidden.
#[cfg(unix)]
pub(crate) fn effective_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    static UID: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *UID.get_or_init(|| {
        let dir = std::env::temp_dir();
        let names = crate::config::temp_names(&dir, ".yaadgaar-uid-probe");
        let (path, file) = crate::config::create_first_free(names).ok()?;
        let uid = file.metadata().ok().map(|m| m.uid());
        let _ = std::fs::remove_file(&path);
        uid
    })
}

#[cfg(not(unix))]
pub(crate) fn effective_uid() -> Option<u32> {
    None
}
