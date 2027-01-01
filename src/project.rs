//! `x-yadgar-project` — which workspace the person is sitting in.
//!
//! CONTEXT, not identity (ADR-0511). The gateway resolves WHO the caller is
//! from the bearer token via `iam.ResolveCredential` and mints the `Scope`
//! itself; it cannot resolve WHERE they are, because no credential can carry a
//! working directory. So this half stays caller-supplied, and this module is
//! how the caller supplies it. The gateway turns the name into the caller's
//! project id (ADR-1781).
//!
//! **THE ORDER IS ADR-1784 R5/R6, and the first two steps are the Python
//! client's, transcribed rather than invented.** Both clients write into the
//! same namespace, so a repository must get the same name from both. The
//! source is `yadgar/core/hooks/_identity_mint.py::mint_project_id` and the
//! pure readers it composes in `yadgar/core/identity.py`:
//!
//! 1. `.yadgar/project-id`, walked UP from the working directory to the
//!    filesystem root, hand-written and never written by a tool. Its trimmed
//!    contents win outright. A file that exists and cannot be read names NO
//!    project and the warning names the file (#1069 item 1): reading past it
//!    would send a plausible wrong key.
//! 2. Otherwise `git config remote.origin.url` at the repository root, with
//!    `insteadOf` rewrites applied to a fixed point, the scheme and host
//!    stripped, ONE trailing `.git` stripped, and the result lowercased. The
//!    origin beats every map line, so a repository inside a mapped folder is
//!    still named by its origin.
//! 3. RUST ONLY: the longest folder in `project-map.json` that contains the
//!    working directory ([`map`]). That is a plain folder, or a repository
//!    with no origin (R6 (5)), after `yaadgaar project create` ran there.
//!
//! **THE HOST IS EXCLUDED AND NESTED NAMESPACES ARE NOT COLLAPSED** (§16.9):
//! `group/sub/repo` stays one opaque path. Splitting on the last `/` would
//! collapse every subproject of a group into one key, so a group with thirty
//! repositories would all collide.
//!
//! **A REPOSITORY NAMED `yadgar.io` KEEPS ITS `.io`.** Only a trailing `.git`
//! is stripped, never a suffix mid-path.
//!
//! **NOTHING IS GUESSED WHEN NO SOURCE RESOLVES.** ADR-0227 deleted every
//! fallback in the Python client — no `local/<basename>`, no `"global"` — for
//! the reason it gives: "a fallback that cannot fail is worse than an error,
//! because it manufactures a plausible-looking wrong answer". Here that means
//! `None`, and `None` means the header is OMITTED rather than sent empty. The
//! proxy still serves: a directory with no identity is a real place to run an
//! agent, and the gateway is entitled to decide what a call without a project
//! may do. What this module must never do is send a key it made up.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// What resolution found for a directory.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolution {
    /// A name, from the marker file, the origin or the map.
    Named(String),
    /// A `.yadgar/project-id` exists and cannot be read: no project.
    Unreadable(PathBuf),
    /// The project map would decide, and it cannot be read: no project.
    MapUnreadable(String),
    /// A `.yadgar/project-id` whose value names no project (a `.` or `..`
    /// segment): no project, and neither the origin nor the map is read.
    Refused(String),
    /// A plain folder no map line covers: `yaadgaar project create` names it.
    Unmapped,
}

/// The project key for *cwd*, or `None` when nothing resolves it.
///
/// *config_dir* holds the project map; it is HANDED IN, never read here, so a
/// test points it at a scratch directory rather than at the real config.
/// Every reason for `None` that a person can fix is logged, naming the file.
pub fn derive(cwd: &Path, config_dir: &Path) -> Option<String> {
    name_of(resolve(cwd, config_dir))
}

/// The name in *resolution*, logging each reason for none a person can fix.
pub fn name_of(resolution: Resolution) -> Option<String> {
    match resolution {
        // WHETHER IT CAN BE SENT IS NOT DECIDED HERE. This module answers
        // "what is this workspace called"; `Context::discover` decides what
        // may go in a header, and it applies the same rule to the install id.
        Resolution::Named(key) => (!key.is_empty()).then_some(key),
        Resolution::Unreadable(path) => {
            tracing::warn!(
                "{} exists and cannot be read, so no project is named here; fix or \
                 delete it",
                display::shown(&path)
            );
            None
        }
        Resolution::MapUnreadable(why) | Resolution::Refused(why) => {
            tracing::warn!("{why}");
            None
        }
        Resolution::Unmapped => None,
    }
}

/// The three sources in R6's order, and why none answered when none did.
pub fn resolve(cwd: &Path, config_dir: &Path) -> Resolution {
    match source(cwd) {
        Some(Source::File(key) | Source::Origin(key)) => return Resolution::Named(key),
        Some(Source::Unreadable(path)) => return Resolution::Unreadable(path),
        Some(Source::Refused(said)) => return Resolution::Refused(said),
        None => {}
    }
    let map = match map::load(config_dir) {
        Ok(map) => map,
        Err(why) => return Resolution::MapUnreadable(why),
    };
    match map::longest(&map, &canonical(cwd)) {
        Some((_, name)) => Resolution::Named(name.to_string()),
        None => Resolution::Unmapped,
    }
}

/// *path* with symlinks resolved, or — when it cannot be, as for a deleted
/// folder — normalised without touching the disk beyond resolving what exists.
///
/// The fallback drops `.` and a trailing `/`, folds `..`, and resolves the
/// longest part that still exists, so a deleted folder under a symlinked
/// parent still names the key stored while it existed (PX7 N4).
///
/// A `..` is NEVER folded past a symlink: the part before it is resolved
/// first, so `link/../gone` names the parent of the link's TARGET, as the OS
/// reads it. The topmost head (a drive root) is resolved too, so on Windows a
/// missing child of `C:\` carries the same verbatim `\\?\C:\` prefix as the
/// key of a folder that exists.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return resolved;
    }
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(resolved) = lexical.canonicalize() {
                    lexical = resolved;
                }
                if !lexical.pop() && !lexical.has_root() {
                    lexical.push(part);
                }
            }
            other => lexical.push(other),
        }
    }
    let mut tail = Vec::new();
    let mut head = lexical.as_path();
    loop {
        if let Ok(resolved) = head.canonicalize() {
            return tail.iter().rev().fold(resolved, |acc, name| acc.join(name));
        }
        if let Some(name) = head.file_name() {
            tail.push(name);
        }
        match head.parent() {
            Some(parent) => head = parent,
            None => break,
        }
    }
    lexical
}

/// The key the MEMORY ENGINE mints for *cwd*: `.yadgar/project-id`, else the
/// canonical origin — [`derive`] without the map.
///
/// The engine reads its registry record under this key (yaadgaar #403,
/// `task_ledger_registry.record_path`), and it never sees the project map.
/// An unreadable marker names nothing here too.
pub fn engine_key(cwd: &Path) -> Option<String> {
    match source(cwd)? {
        Source::File(key) | Source::Origin(key) => Some(key),
        Source::Unreadable(_) | Source::Refused(_) => None,
    }
}

/// Where a key comes from, before the map. ONE rule for [`resolve`] and
/// [`engine_key`], so the two cannot disagree on the order.
enum Source {
    File(String),
    Origin(String),
    Unreadable(PathBuf),
    /// A marker whose value names no project: terminal, as [`Source::Unreadable`].
    Refused(String),
}

/// [`named`], as resolution reads it: a refused key names nothing, and the
/// warning names where it came from and the reason.
fn source(cwd: &Path) -> Option<Source> {
    match named(cwd) {
        Named::File(id) => Some(Source::File(id)),
        Named::Origin(key) => Some(Source::Origin(key)),
        Named::Unreadable(path) => Some(Source::Unreadable(path)),
        Named::Refused {
            from,
            key,
            why,
            terminal,
        } => {
            let said = format!(
                "{from} for {} names `{key}`, which names no project: {why}",
                cwd.display()
            );
            if terminal {
                return Some(Source::Refused(said));
            }
            tracing::warn!("{said}");
            None
        }
        Named::Nothing => None,
    }
}

/// What the marker file and the origin name, before the map: THE ONE RULE
/// that [`resolve`], [`engine_key`] and `project create` share.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Named {
    /// A non-empty `.yadgar/project-id`.
    File(String),
    /// The canonical origin, which [`origin_refusal`] admitted.
    Origin(String),
    /// A `.yadgar/project-id` that exists and cannot be read.
    Unreadable(PathBuf),
    /// A key that names no project: an origin [`origin_refusal`] refused,
    /// or a marker with a `.` or `..` segment. *from* says which, in words.
    /// A refused MARKER is *terminal*: resolution reads neither the origin
    /// nor the map after it, as for an unreadable one.
    Refused {
        from: String,
        key: String,
        why: &'static str,
        terminal: bool,
    },
    /// Neither: a plain folder, or a repository with no origin.
    Nothing,
}

/// AN EMPTY FILE FALLS THROUGH TO THE REMOTE, exactly as `mint_project_id`
/// does: it reads the first `.yadgar/project-id` it finds and its
/// `if override:` is falsy for `""`. The file says "nothing", not "nothing is
/// derivable". So does an ignored `local/` marker ([`marker`]).
pub(crate) fn named(cwd: &Path) -> Named {
    match marker(cwd) {
        Marker::Found(id) if !id.is_empty() => {
            return match dot_segment(&id) {
                Some(why) => Named::Refused {
                    from: "`.yadgar/project-id`".to_string(),
                    key: id,
                    why,
                    terminal: true,
                },
                None => Named::File(id),
            };
        }
        Marker::Unreadable(path) => return Named::Unreadable(path),
        Marker::Found(_) | Marker::Absent | Marker::Ignored(_) => {}
    }
    match canonical_origin(cwd) {
        None => Named::Nothing,
        Some(key) => match origin_refusal(&key) {
            Some(why) => Named::Refused {
                from: "the `origin` remote".to_string(),
                key,
                why,
                terminal: false,
            },
            None => Named::Origin(key),
        },
    }
}

/// Why an origin-derived *key* names no project, or `None` when it may.
///
/// **SECURITY.** `local/<x>` is the caller's own local project, so a cloned
/// repository whose origin someone else controls must never reduce to one:
/// that would route the session's reads and writes into the caller's own
/// project. The check runs on the key as derived, before anything trims it,
/// so `git@host: local/x`, `git@host:/local/x`, `https://host//local/x` and
/// `Local/x` are all refused.
pub(crate) fn origin_refusal(key: &str) -> Option<&'static str> {
    if key.trim() != key {
        return Some("it has leading or trailing whitespace");
    }
    if key.split('/').any(str::is_empty) {
        return Some("it has an empty path segment");
    }
    if let Some(why) = dot_segment(key) {
        return Some(why);
    }
    if first_segment_is_local(key) {
        return Some("its first segment is `local`, which names your own local projects");
    }
    None
}

/// Why *key* names no project for a `.` or `..` path segment, or `None`.
fn dot_segment(key: &str) -> Option<&'static str> {
    key.split('/')
        .any(|segment| matches!(segment.trim(), "." | ".."))
        .then_some("it has a `.` or `..` path segment")
}

/// Whether *key*'s first segment, after trimming and leading slashes, is
/// `local` in any letter case. THE ONE RULE for "this names a local
/// project": resolution's marker check and `project create`'s kind use it.
pub(crate) fn first_segment_is_local(key: &str) -> bool {
    let first = key.trim().trim_start_matches('/').split('/').next();
    first.is_some_and(|f| f.eq_ignore_ascii_case("local"))
}

/// The canonical form of *cwd*'s `origin` remote — `<owner>/<repo>`, host
/// dropped — or `None` when there is no origin or it reduces to nothing.
pub fn canonical_origin(cwd: &Path) -> Option<String> {
    let remote = origin_remote(&repository_root(cwd))?;
    let key = canonical_from(&remote, &insteadof_rules());
    (!key.is_empty()).then_some(key)
}

/// [`canonical_origin`] for a given *remote* and rewrite table: pure, so the
/// table of shapes runs without a real gitconfig.
fn canonical_from(remote: &str, rules: &BTreeMap<String, String>) -> String {
    normalise_remote(&apply_insteadof(rules, remote))
}

/// The repository root for *cwd*, or *cwd* itself when there is none.
///
/// THE ONE HARDENED CALL, exactly as in the Python source: it is the first git
/// invocation in an untrusted directory, and it is the one whose `.git/config`
/// has not yet been shown to be anybody's.
fn repository_root(cwd: &Path) -> PathBuf {
    git_with(&["rev-parse", "--show-toplevel"], Some(cwd), Hardening::On)
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.to_path_buf())
}

fn origin_remote(root: &Path) -> Option<String> {
    git(&["config", "remote.origin.url"], Some(root))
}

/// Run git, or return `None` for every way that can fail.
///
/// No git, no repository, no `origin` — all collapse to `None` so the caller has
/// one branch rather than three. The client runs on laptops, and a machine
/// without git in `PATH` must still serve.
///
/// **ONE DELIBERATE DIVERGENCE FROM THE PYTHON SOURCE, stated rather than
/// hidden.** `_origin_remote` and `_resolve_project_root` both pass
/// `timeout=2`; there is no timeout here. `std::process` has none, so matching
/// it means a hand-rolled polling loop on the startup path — code no test in
/// this repository could exercise without a fake `git` on `PATH`. Both commands
/// are local and touch no network, so the hang being guarded against is remote
/// enough that untested machinery is the worse trade. If a hang is ever
/// observed, the guard is the fix and this paragraph is the reason it was not
/// written first.
fn git(args: &[&str], cwd: Option<&Path>) -> Option<String> {
    git_with(args, cwd, Hardening::Off)
}

/// Whether this invocation runs with the config sources shut off.
///
/// **IT CANNOT BE ON EVERYWHERE, and that is a constraint rather than a
/// choice.** Hardening points `GIT_CONFIG_GLOBAL` at `/dev/null`, and the
/// user's global config is exactly where `url.<x>.insteadOf` lives — so
/// hardening [`insteadof_rules`] would read an empty table and silently stop
/// rewriting, changing the derived key on every machine that uses a rewrite.
/// The Python source draws the line in the same place, hardening
/// `_resolve_project_root` alone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hardening {
    On,
    Off,
}

fn git_with(args: &[&str], cwd: Option<&Path>, hardening: Hardening) -> Option<String> {
    let out = git_command(args, cwd, hardening).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The git command [`git_with`] runs, built and not run: the seam a test
/// reads the argv from.
fn git_command(args: &[&str], cwd: Option<&Path>, hardening: Hardening) -> Command {
    let mut command = Command::new("git");
    // ON EVERY CALL: no repository's `core.fsmonitor` or hooks may run. None
    // of the calls here reads the index or the work tree (`rev-parse
    // --show-toplevel`, `config`), and these flags keep it so if one ever does.
    command.args([
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
    ]);
    if hardening == Hardening::On {
        // A hostile `.git/config` in a directory somebody was handed can set
        // `core.fsmonitor` or `core.sshCommand` and get arbitrary commands run
        // on the next git invocation. `serve` runs git in whatever directory an
        // agent was started in, so that directory is exactly as trusted as
        // whatever cloned it. Transcribed from `_git_safe_env` and
        // `_GIT_SAFE_ARGS`.
        command
            .args([
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.file.allow=never",
                "-c",
                "uploadpack.allowFilter=false",
            ])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
    }
    if let Some(cwd) = cwd {
        command.arg("-C").arg(cwd);
    }
    command.args(args);
    command
}

pub mod cli;
mod display;
pub(crate) use display::{display_text, shown};
mod map;
mod marker;
mod remote;

#[cfg(test)]
use marker::{effective_uid, marker_as};
pub(crate) use marker::{marker, Marker};

use remote::{apply_insteadof, insteadof_rules, normalise_remote};
#[cfg(test)]
use remote::{insteadof_rules_from, insteadof_rules_in};

pub(crate) use cli::refused_folder;

#[cfg(test)]
pub(crate) mod tests;
