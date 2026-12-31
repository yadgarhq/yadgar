//! `yaadgaar project create`: deduce the name, refuse what this client can
//! refuse alone, post `/project/create`, and map a plain folder.
//!
//! TWO HALVES, so every refusal is provably before any request: [`plan`]
//! reads only the directory, the map and the terminal; [`send`] is the one
//! that talks to the gateway. `run` loads the login between them, so a
//! refusal never needs one.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::gateway::{self, Row};
use super::{load_map, same_name, Conn, Place, ProjectError};
use crate::printable::printable;
use crate::project::{canonical, first_segment_is_local, map, named, Named};

/// The flags of `create`.
pub(in crate::project) struct Args {
    pub name: Option<String>,
    pub join: bool,
    pub nested: bool,
    pub display_name: Option<String>,
}

/// What `create` will send, decided before any request.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::project) enum Plan {
    /// A repository: its marker or origin name, never mapped.
    Repo {
        name: String,
        kind: Kind,
        display_name: Option<String>,
    },
    /// A plain folder: `local/<segment>`, mapped after the create.
    Folder {
        path: String,
        name: String,
        display_name: Option<String>,
        /// Remove every other line naming *name* (`--join`, or "join").
        join: bool,
        /// Whether a line on this machine named *name* before.
        mapped_before: bool,
    },
}

/// The kind a repository create sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::project) enum Kind {
    Private,
    /// Only from a hand-written `.yadgar/project-id` naming `local/...`.
    Local,
}

/// The clash question, asked only when stdin is a terminal (OQ10).
pub(in crate::project) trait Prompt {
    fn is_terminal(&self) -> bool;
    /// One answer line, or `None` at end of input.
    fn ask(&mut self, question: &str) -> Option<String>;
}

/// The real terminal: the question on stderr, the answer from stdin.
pub(in crate::project) struct Terminal;

impl Prompt for Terminal {
    fn is_terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn ask(&mut self, question: &str) -> Option<String> {
        eprint!("{question}");
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim().to_string()),
        }
    }
}

/// Decide what to create, or refuse. Sends nothing.
pub(in crate::project) fn plan(
    args: &Args,
    place: &Place,
    dir: &Path,
    prompt: &mut dyn Prompt,
    err: &mut dyn std::io::Write,
) -> Result<Plan, ProjectError> {
    let map = load_map(dir, err)?;
    let named = match named(&place.cwd) {
        Named::Unreadable(path) => {
            return Err(ProjectError::Refused(format!(
                "{} exists and cannot be read, so it names no project; fix or delete it",
                printable(&path.display().to_string())
            )))
        }
        // NEVER THE FOLDER NAME IN ITS PLACE: a third-party checkout must not
        // join a local project by what its folder is called.
        Named::Refused { from, key, why, .. } => {
            return Err(ProjectError::Refused(format!(
                "{from} here names `{}`, which names no project: {why}. The folder \
                 name is not used in its place",
                printable(&key)
            )))
        }
        Named::File(id) => {
            let kind = if first_segment_is_local(&id) {
                Kind::Local
            } else {
                Kind::Private
            };
            Some((id, kind))
        }
        Named::Origin(origin) => Some((origin, Kind::Private)),
        Named::Nothing => None,
    };
    match named {
        Some((name, kind)) => repo(args, name, kind),
        None => folder(args, place, &map, prompt, err),
    }
}

/// A repository's plan: the name is deduced, and `--name` is refused (OQ8).
fn repo(args: &Args, name: String, kind: Kind) -> Result<Plan, ProjectError> {
    if args.name.is_some() {
        return Err(ProjectError::Refused(format!(
            "this is a repository, and its project is `{}`; `--name` is refused here. To \
             use another name, write it by hand into `.yadgar/project-id` at the \
             repository root",
            printable(&name)
        )));
    }
    Ok(Plan::Repo {
        name,
        kind,
        display_name: args.display_name.clone(),
    })
}

/// A plain folder's plan: the guards, the name, and the clash.
fn folder(
    args: &Args,
    place: &Place,
    map: &map::Map,
    prompt: &mut dyn Prompt,
    err: &mut dyn std::io::Write,
) -> Result<Plan, ProjectError> {
    let path = canonical(&place.cwd);
    guard(&path, place)?;
    let shown = path.display().to_string();
    let Some(path_text) = path.to_str().map(str::to_string) else {
        return Err(ProjectError::Refused(format!(
            "{} is not a UTF-8 path, so it cannot be mapped",
            printable(&shown)
        )));
    };
    if let Some((outer, name)) = map::longest(map, &path) {
        if outer != path_text && !args.nested {
            return Err(ProjectError::Refused(format!(
                "{} is inside {}, which is mapped to `{}`; run `yaadgaar project create \
                 --nested` to give it a project of its own",
                printable(&shown),
                printable(outer),
                printable(name)
            )));
        }
    }
    let mut name = match &args.name {
        Some(given) => local_name(given)?,
        None => folder_name(&path)?,
    };
    let mut join = args.join;
    while !join {
        let others = others(map, &path_text, &name);
        if others.is_empty() {
            break;
        }
        match clash(&name, &path_text, &others, prompt, err)? {
            Answer::Join => join = true,
            Answer::Name(other) => name = local_name(&other)?,
        }
    }
    let mapped_before = map.folders.values().any(|n| same_name(n, &name));
    Ok(Plan::Folder {
        path: path_text,
        name,
        display_name: args.display_name.clone(),
        join,
        mapped_before,
    })
}

/// Refuse `/`, `$HOME` and the temporary directories, compared canonically.
fn guard(path: &Path, place: &Place) -> Result<(), ProjectError> {
    let home = place.home.as_deref().map(canonical);
    let temp: Vec<PathBuf> = place.temp.iter().map(|t| canonical(t)).collect();
    let what = if path.parent().is_none() {
        Some("the filesystem root")
    } else if home.as_deref() == Some(path) {
        Some("your home directory")
    } else if temp.iter().any(|t| t == path) {
        Some("a temporary directory")
    } else {
        None
    };
    match what {
        Some(what) => Err(ProjectError::Refused(format!(
            "{} is {what}; run `yaadgaar project create` in a folder of its own",
            printable(&path.display().to_string())
        ))),
        None => Ok(()),
    }
}

/// Whether the folder *path* must be refused by the create guards; the
/// SessionStart hint is not shown there either.
pub(crate) fn refused_folder(path: &Path, home: Option<&Path>) -> bool {
    let place = Place {
        cwd: path.to_path_buf(),
        home: home.map(Path::to_path_buf),
        temp: vec![PathBuf::from("/tmp"), std::env::temp_dir()],
    };
    guard(&canonical(path), &place).is_err()
}

/// Every other folder on this machine mapped to *name*.
fn others(map: &map::Map, path: &str, name: &str) -> Vec<String> {
    map.folders
        .iter()
        .filter(|(folder, mapped)| folder.as_str() != path && same_name(mapped, name))
        .map(|(folder, _)| folder.clone())
        .collect()
}

enum Answer {
    Join,
    Name(String),
}

/// The same own name is mapped elsewhere on this machine: say so, then ask
/// (with a terminal) or refuse with the two ways forward (without one).
fn clash(
    name: &str,
    path: &str,
    others: &[String],
    prompt: &mut dyn Prompt,
    err: &mut dyn std::io::Write,
) -> Result<Answer, ProjectError> {
    for other in others {
        writeln!(
            err,
            "`{}` is already mapped on this machine to {}",
            printable(name),
            printable(other)
        )?;
    }
    writeln!(err, "this folder is {}", printable(path))?;
    if !prompt.is_terminal() {
        return Err(ProjectError::Refused(format!(
            "`{}` is mapped to another folder on this machine. Run again with `--join` to \
             move the name here, or `--name <other>`",
            printable(name)
        )));
    }
    let question = "Type `join` to move the name here, a new name to use instead, or `stop`: ";
    match prompt.ask(question).as_deref().map(str::trim) {
        Some("join") => Ok(Answer::Join),
        None | Some("" | "stop") => Err(ProjectError::Refused("stopped".to_string())),
        Some(other) => Ok(Answer::Name(other.to_string())),
    }
}

/// The name of a plain folder: `local/<folder name, lowercased>`, refused
/// with a suggested `--name` when that is not one legal segment (OQ9).
fn folder_name(path: &Path) -> Result<String, ProjectError> {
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
fn local_name(given: &str) -> Result<String, ProjectError> {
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

/// Post the plan, then map a folder and say what happened.
pub(in crate::project) async fn send(
    conn: &Conn,
    plan: &Plan,
    dir: &Path,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    match plan {
        Plan::Repo {
            name,
            kind,
            display_name,
        } => {
            // `local` ONLY FROM A HAND-WRITTEN MARKER: a name from an origin
            // is never sent as the caller's own local project.
            let kind = match kind {
                Kind::Local => "local",
                Kind::Private => "private",
            };
            let row = match gateway::post(conn, "project/create", &body(kind, name, display_name))
                .await
            {
                Ok(row) => row,
                Err(refusal) if refusal.token.as_deref() == Some(RESERVED) => {
                    return organisation(conn, name, refusal, out, err).await;
                }
                Err(refusal) => return Err(refusal.into()),
            };
            let verb = if row.existed == Some(true) {
                "exists"
            } else {
                "created"
            };
            writeln!(err, "{verb}: `{}`", row.name)?;
            report(&row, out, err)
        }
        Plan::Folder {
            path,
            name,
            display_name,
            join,
            mapped_before,
        } => {
            let row =
                gateway::post(conn, "project/create", &body("local", name, display_name)).await?;
            // `plan` read the map outside this lock, so the clash it checked
            // can be stale: re-check it here, against the map as it is now
            // (PX7 N5). The create above is idempotent, so a refusal leaves
            // the project in place and the map untouched.
            let (clashed, _) = map::update(dir, |folders| {
                if *join {
                    folders
                        .retain(|folder, mapped| folder == path || !same_name(mapped, &row.name));
                } else if let Some(other) = folders.iter().find(|(folder, mapped)| {
                    folder.as_str() != path && same_name(mapped, &row.name)
                }) {
                    return Some(other.0.clone());
                }
                folders.insert(path.clone(), row.name.clone());
                None
            })
            .map_err(ProjectError::Map)?;
            if let Some(other) = clashed {
                return Err(ProjectError::Map(format!(
                    "`{}` was mapped to {} while this ran, so {} is not mapped. Run again \
                     with `--join` to move the name here, or `--name <other>`",
                    printable(&row.name),
                    printable(&other),
                    printable(path)
                )));
            }
            let verb = match (row.existed == Some(true), *mapped_before) {
                (true, false) => "joined",
                (true, true) => "exists",
                (false, _) => "created",
            };
            writeln!(
                err,
                "{verb}: `{}`; mapped {} to it in {}",
                row.name,
                printable(path),
                printable(&dir.join(map::FILE).display().to_string())
            )?;
            report(&row, out, err)
        }
    }
}

/// The store's R2 refusal token.
const RESERVED: &str = "PROJECT_NAMESPACE_RESERVED";

/// The create body: `display_name` only when one was given.
fn body(kind: &str, name: &str, display_name: &Option<String>) -> Value {
    let mut body = json!({ "kind": kind, "name": name });
    if let Some(display) = display_name {
        body["display_name"] = json!(display);
    }
    body
}

/// The archived hint, then the name on stdout.
fn report(
    row: &Row,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    if row.archived() {
        writeln!(
            err,
            "`{0}` is archived: it answers reads and refuses writes. Run `yaadgaar project \
             unarchive {0}` to use it again",
            row.name
        )?;
    }
    writeln!(out, "{}", row.name)?;
    Ok(())
}

/// R2 refused the name. When the caller can reach an organisation project of
/// exactly that name, it needs no create: say so and succeed.
async fn organisation(
    conn: &Conn,
    name: &str,
    refusal: gateway::Refusal,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    let rows = gateway::list_projects(conn).await.unwrap_or_default();
    let org = rows.iter().any(|row| {
        gateway::field(row, "kind") == "project" && same_name(gateway::field(row, "name"), name)
    });
    if !org {
        return Err(refusal.into());
    }
    writeln!(
        err,
        "`{}` is an organisation project; it needs no create",
        printable(name)
    )?;
    writeln!(out, "{}", printable(name))?;
    Ok(())
}
