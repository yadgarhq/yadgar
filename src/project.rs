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
use std::path::{Path, PathBuf};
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
                path.display()
            );
            None
        }
        Resolution::MapUnreadable(why) => {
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

/// *path* with symlinks resolved, or as given when it cannot be.
pub(crate) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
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
        Source::Unreadable(_) => None,
    }
}

/// Where a key comes from, before the map. ONE rule for [`resolve`] and
/// [`engine_key`], so the two cannot disagree on the order.
enum Source {
    File(String),
    Origin(String),
    Unreadable(PathBuf),
}

/// [`named`], as resolution reads it: a refused origin names nothing, and
/// the warning names the origin and the reason.
fn source(cwd: &Path) -> Option<Source> {
    match named(cwd) {
        Named::File(id) => Some(Source::File(id)),
        Named::Origin(key) => Some(Source::Origin(key)),
        Named::Unreadable(path) => Some(Source::Unreadable(path)),
        Named::RefusedOrigin { origin, why } => {
            tracing::warn!(
                "the `origin` remote of {} reduces to `{origin}`, which names no project: \
                 {why}",
                cwd.display()
            );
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
    /// An origin [`origin_refusal`] refused: it names no project.
    RefusedOrigin { origin: String, why: &'static str },
    /// Neither: a plain folder, or a repository with no origin.
    Nothing,
}

/// AN EMPTY FILE FALLS THROUGH TO THE REMOTE, exactly as `mint_project_id`
/// does: it reads the first `.yadgar/project-id` it finds and its
/// `if override:` is falsy for `""`. The file says "nothing", not "nothing is
/// derivable". So does an ignored `local/` marker ([`marker`]).
pub(crate) fn named(cwd: &Path) -> Named {
    match marker(cwd) {
        Marker::Found(id) if !id.is_empty() => return Named::File(id),
        Marker::Unreadable(path) => return Named::Unreadable(path),
        Marker::Found(_) | Marker::Absent | Marker::Ignored(_) => {}
    }
    match canonical_origin(cwd) {
        None => Named::Nothing,
        Some(key) => match origin_refusal(&key) {
            Some(why) => Named::RefusedOrigin { origin: key, why },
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
    let first = key.trim_start_matches('/').split('/').next().unwrap_or("");
    if first.eq_ignore_ascii_case("local") {
        return Some("its first segment is `local`, which names your own local projects");
    }
    None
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
    let first = id
        .trim()
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or("");
    if !first.eq_ignore_ascii_case("local") {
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
    let start = canonical(start);
    for dir in start.ancestors() {
        let candidate = dir.join(".yadgar").join("project-id");
        if candidate.is_file() {
            let body = match std::fs::read_to_string(&candidate) {
                Ok(body) => body,
                Err(_) => return Marker::Unreadable(candidate),
            };
            if let Some(why) = local_marker_refusal(&start, dir, &body) {
                tracing::warn!(
                    "{} names the local project `{}`, and {why}, so it is ignored. To \
                     give a plain folder a project, run `yaadgaar project create` there",
                    candidate.display(),
                    body.trim()
                );
                return Marker::Ignored(candidate);
            }
            return Marker::Found(body.trim().to_string());
        }
    }
    Marker::Absent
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
    let out = command.args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub mod cli;
mod map;
mod remote;

#[cfg(test)]
use remote::insteadof_rules_from;
use remote::{apply_insteadof, insteadof_rules, normalise_remote};

pub(crate) use cli::refused_folder;

#[cfg(test)]
pub(crate) mod tests;
