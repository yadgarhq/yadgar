//! `project-map.json` — which private project a repository's origin names
//! (ADR-1767).
//!
//! `yaadgaar project create` asks the gateway to create the caller's own
//! private project `local/<uuid>/<owner>/<repo>` and writes the answer here,
//! keyed on the canonical origin (`<owner>/<repo>`, see
//! [`super::canonical_origin`]). Every clone and worktree of one repository
//! has the same origin, so all of them resolve to the same project.
//!
//! ```json
//! {"version": 1, "projects": {"<owner>/<repo>": "local/<uuid>/<owner>/<repo>"}}
//! ```
//!
//! **A FILE THAT WILL NOT PARSE IS REFUSED, NEVER REPLACED**, as
//! `install::jsonfile::load` refuses a settings file: it is probably the only
//! copy of every mapping on this machine, and overwriting it would lose all of
//! them to fix one. The `version` field is checked for the same reason: a
//! newer client's file is not this one's to rewrite.
//!
//! Written through [`crate::config::write_private`]: directory 0700, file
//! 0600, atomic, never through a link.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The map's file name, in the client config directory.
pub(crate) const FILE: &str = "project-map.json";

/// The only shape this client reads and writes.
const VERSION: u64 = 1; // ADR-0569-EXCEPTION(ABS): the file format's own version number, not a tunable.

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MapFile {
    version: u64,
    projects: BTreeMap<String, String>,
}

/// Every mapping in *dir*'s map, or an empty one when there is no file.
///
/// The error names the file and says it was left alone.
pub(crate) fn load(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = dir.join(FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    // AN EMPTY FILE IS AN EMPTY MAP, as `jsonfile::load` treats one.
    if text.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let refuse = |why: String| {
        format!(
            "{} is not a project map this client can read ({why}) — refusing to touch \
             it. Fix or move the file and re-run.",
            path.display()
        )
    };
    let file: MapFile = serde_json::from_str(&text).map_err(|e| refuse(e.to_string()))?;
    if file.version != VERSION {
        return Err(refuse(format!(
            "version {}, this client reads {VERSION}",
            file.version
        )));
    }
    Ok(file.projects)
}

/// The project mapped for *origin* in *dir*, if any.
pub(crate) fn lookup(dir: &Path, origin: &str) -> Result<Option<String>, String> {
    Ok(load(dir)?.remove(origin))
}

/// Map *origin* to *project* in *dir*, keeping every other entry.
///
/// Returns whether the file changed: a repeat of the same mapping writes
/// nothing.
pub(crate) fn insert(dir: &Path, origin: &str, project: &str) -> Result<bool, String> {
    let mut projects = load(dir)?;
    if projects.get(origin).map(String::as_str) == Some(project) {
        return Ok(false);
    }
    projects.insert(origin.to_string(), project.to_string());
    let file = MapFile {
        version: VERSION,
        projects,
    };
    let mut body = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    body.push('\n');
    crate::config::write_private(dir, FILE, body.as_bytes())
        .map_err(|(path, e)| format!("cannot write {}: {e}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
#[path = "map/tests.rs"]
mod tests;
