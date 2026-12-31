//! `project-map.json` — which plain folder on this machine names which
//! `local/<folder>` project (ADR-1784 R5).
//!
//! `yaadgaar project create` in a folder that is not a repository creates the
//! caller's own `local/<folder name>` and adds one line here. Resolution uses
//! the longest mapped folder that contains the working directory, and only
//! when neither `.yadgar/project-id` nor a git `origin` names the project.
//! Repositories never use the map: their name is their origin.
//!
//! ```json
//! {"version": 2, "folders": {"/home/u/notes": "local/notes"}}
//! ```
//!
//! **A VERSION 1 FILE IS READ ONCE.** Its `projects` entries mapped a
//! repository's origin to an ADR-1767 path, which R5 drops: they are handed
//! back as [`Map::dropped`] for a project command to print, never used, and
//! the next write leaves a version 2 file.
//!
//! **A FILE THAT WILL NOT PARSE IS REFUSED, NEVER REPLACED**, as
//! `install::jsonfile::load` refuses a settings file: it is probably the only
//! copy of every line on this machine. A version above 2 is a newer client's,
//! and is refused for the same reason.
//!
//! **EVERY WRITE HOLDS `project-map.json.lock` AND RE-READS INSIDE IT**
//! (#1069 item 2), so two `project create` runs in two folders keep both
//! lines. Written through [`crate::config::write_private`]: directory 0700,
//! file 0600, atomic, never through a link.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The map's file name, in the client config directory.
pub(crate) const FILE: &str = "project-map.json";

/// The advisory lock every write holds.
pub(crate) const LOCK: &str = "project-map.json.lock";

/// The shape this client writes.
const VERSION: u64 = 2; // ADR-0569-EXCEPTION(ABS): the file format's own version number, not a tunable.

/// The ADR-1767 shape, read once and dropped.
const VERSION_1: u64 = 1; // ADR-0569-EXCEPTION(ABS): the previous file format's version number, not a tunable.

/// What is on disk: either shape, told apart by `version`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OnDisk {
    version: u64,
    #[serde(default)]
    folders: Option<BTreeMap<String, String>>,
    #[serde(default)]
    projects: Option<BTreeMap<String, String>>,
}

/// What this client writes.
#[derive(Serialize)]
struct Written<'a> {
    version: u64,
    folders: &'a BTreeMap<String, String>,
}

/// The map as read.
#[derive(Debug, Default)]
pub(crate) struct Map {
    /// Canonical absolute folder path to project name.
    pub folders: BTreeMap<String, String>,
    /// A version 1 file's repository entries, `(origin, path)`: never used.
    pub dropped: Vec<(String, String)>,
}

/// The map in *dir*, or an empty one when there is no file.
///
/// The error names the file and says it was left alone.
pub(crate) fn load(dir: &Path) -> Result<Map, String> {
    let path = dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::default()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    // AN EMPTY FILE IS AN EMPTY MAP, as `jsonfile::load` treats one.
    if text.trim().is_empty() {
        return Ok(Map::default());
    }
    let refuse = |why: String| {
        format!(
            "{} is not a project map this client can read ({why}) — refusing to touch \
             it. Fix or move the file and re-run.",
            path.display()
        )
    };
    let file: OnDisk = serde_json::from_str(&text).map_err(|e| refuse(e.to_string()))?;
    match (file.version, file.folders, file.projects) {
        (VERSION, folders, None) => Ok(Map {
            folders: folders.unwrap_or_default(),
            dropped: Vec::new(),
        }),
        (VERSION_1, None, projects) => Ok(Map {
            folders: BTreeMap::new(),
            dropped: projects.unwrap_or_default().into_iter().collect(),
        }),
        (VERSION | VERSION_1, _, _) => Err(refuse(format!(
            "version {} with the other version's field",
            file.version
        ))),
        (other, _, _) => Err(refuse(format!(
            "version {other}, this client reads {VERSION_1} and {VERSION}"
        ))),
    }
}

/// The lines a version 1 file held, one each, for a project command to print
/// on stderr. Empty when nothing was dropped.
pub(crate) fn dropped_notice(map: &Map) -> String {
    use crate::printable::printable;
    map.dropped
        .iter()
        .map(|(origin, path)| {
            format!(
                "dropped the version 1 map entry `{}` -> `{}`: a repository is named by \
                 its origin now, not by the map (ADR-1784)\n",
                printable(origin),
                printable(path)
            )
        })
        .collect()
}

/// The longest mapped folder that contains *cwd*, and its name.
///
/// WHOLE COMPONENTS ONLY: `/u/aws-work2` is not inside `/u/aws-work`.
/// *cwd* must already be canonical, as the keys are.
pub(crate) fn longest<'m>(map: &'m Map, cwd: &Path) -> Option<(&'m str, &'m str)> {
    longest_in(&map.folders, cwd)
}

/// [`longest`] over bare folder lines, as `update` hands them to its closure.
pub(crate) fn longest_in<'m>(
    folders: &'m BTreeMap<String, String>,
    cwd: &Path,
) -> Option<(&'m str, &'m str)> {
    folders
        .iter()
        .filter(|(folder, _)| cwd.starts_with(Path::new(folder.as_str())))
        .max_by_key(|(folder, _)| Path::new(folder.as_str()).components().count())
        .map(|(folder, name)| (folder.as_str(), name.as_str()))
}

/// Run *change* on the folders under the lock, re-read inside it, and write
/// the result when it changed — or when the file on disk was version 1.
///
/// Returns *change*'s answer and whether the file was written.
pub(crate) fn update<R>(
    dir: &Path,
    change: impl FnOnce(&mut BTreeMap<String, String>) -> R,
) -> Result<(R, bool), String> {
    let _held = lock(dir)?;
    let map = load(dir)?;
    let mut folders = map.folders.clone();
    let answer = change(&mut folders);
    let changed = folders != map.folders || !map.dropped.is_empty();
    if changed {
        write(dir, &folders)?;
    }
    Ok((answer, changed))
}

/// Take the map's lock, waiting for another holder. Released on drop.
pub(super) fn lock(dir: &Path) -> Result<std::fs::File, String> {
    crate::config::create_private_dir(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = dir.join(LOCK);
    let mut options = std::fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    file.lock()
        .map_err(|e| format!("cannot lock {}: {e}", path.display()))?;
    Ok(file)
}

/// Write *folders* as a version 2 file. Callers hold the lock.
pub(super) fn write(dir: &Path, folders: &BTreeMap<String, String>) -> Result<(), String> {
    let file = Written {
        version: VERSION,
        folders,
    };
    let mut body = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    body.push('\n');
    crate::config::write_private(dir, FILE, body.as_bytes())
        .map_err(|(path, e)| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
#[path = "map/tests.rs"]
mod tests;
