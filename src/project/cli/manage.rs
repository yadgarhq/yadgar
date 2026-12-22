//! `yaadgaar project list|forget|rename|archive|unarchive`.

use std::path::Path;

use serde_json::json;

use super::gateway::{self, field};
use super::{load_map, same_name, Conn, ProjectError};
use crate::printable::printable;
use crate::project::{canonical, map};

/// The caller's own projects (kinds `private` and `local`) with their status,
/// then this machine's map lines, each marked when its name is not owned.
pub(super) async fn list(
    conn: &Conn,
    dir: &Path,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    let map = load_map(dir, err)?;
    let rows = gateway::list_projects(conn).await?;
    let owned: Vec<_> = rows
        .iter()
        .filter(|row| matches!(field(row, "kind"), "private" | "local"))
        .collect();
    writeln!(out, "your projects:")?;
    if owned.is_empty() {
        writeln!(out, "  (none)")?;
    }
    for row in &owned {
        writeln!(
            out,
            "  {}  {}  {}",
            printable(field(row, "name")),
            printable(field(row, "kind")),
            printable(field(row, "status"))
        )?;
    }
    writeln!(out, "this machine's map:")?;
    if map.folders.is_empty() {
        writeln!(out, "  (none)")?;
    }
    for (folder, name) in &map.folders {
        let mine = owned.iter().any(|row| same_name(field(row, "name"), name));
        let mark = if mine {
            ""
        } else {
            "  (not one of your projects)"
        };
        writeln!(out, "  {} -> {}{mark}", printable(folder), printable(name))?;
    }
    Ok(())
}

/// Remove the map line for *path*. Nothing is sent.
pub(super) fn forget(
    dir: &Path,
    path: &Path,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    load_map(dir, err)?;
    let key = canonical(path).display().to_string();
    let (removed, _) =
        map::update(dir, |folders| folders.remove(&key)).map_err(ProjectError::Map)?;
    match removed {
        Some(name) => {
            writeln!(out, "forgot {} -> {}", printable(&key), printable(&name))?;
            Ok(())
        }
        None => Err(ProjectError::Map(format!(
            "no map line for {}; `yaadgaar project list` shows the mapped folders",
            printable(&key)
        ))),
    }
}

/// `POST /project/rename`, then rewrite each map line that named *from*.
pub(super) async fn rename(
    conn: &Conn,
    dir: &Path,
    from: &str,
    to: &str,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    load_map(dir, err)?;
    let row = gateway::post(conn, "project/rename", &json!({ "from": from, "to": to })).await?;
    let (rewritten, _) = map::update(dir, |folders| {
        let mut rewritten = Vec::new();
        for (folder, name) in folders.iter_mut() {
            if same_name(name, from) {
                name.clone_from(&row.name);
                rewritten.push(folder.clone());
            }
        }
        rewritten
    })
    .map_err(ProjectError::Map)?;
    for folder in rewritten {
        writeln!(err, "remapped {} to `{}`", printable(&folder), row.name)?;
    }
    writeln!(out, "{}", row.name)?;
    Ok(())
}

/// Which status route to post.
#[derive(Clone, Copy)]
pub(super) enum Verb {
    Archive,
    Unarchive,
}

/// `POST /project/archive` or `/project/unarchive`. The map is unchanged.
pub(super) async fn status(
    conn: &Conn,
    dir: &Path,
    verb: Verb,
    name: &str,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    load_map(dir, err)?;
    let route = match verb {
        Verb::Archive => "project/archive",
        Verb::Unarchive => "project/unarchive",
    };
    let row = gateway::post(conn, route, &json!({ "name": name })).await?;
    writeln!(out, "{}  {}", row.name, printable(&row.status))?;
    Ok(())
}
