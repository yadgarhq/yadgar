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

/// AN EMPTY FILE FALLS THROUGH TO THE REMOTE, exactly as `mint_project_id`
/// does: it reads the first `.yadgar/project-id` it finds and its
/// `if override:` is falsy for `""`. The file says "nothing", not "nothing is
/// derivable".
fn source(cwd: &Path) -> Option<Source> {
    match marker(cwd) {
        Marker::Found(id) if !id.is_empty() => Some(Source::File(id)),
        Marker::Unreadable(path) => Some(Source::Unreadable(path)),
        Marker::Found(_) | Marker::Absent => origin_key(cwd).map(Source::Origin),
    }
}

/// [`canonical_origin`], unless it starts `local/`.
///
/// **AN ORIGIN UNDER `local/` NAMES NO PROJECT.** `local/<x>` is the caller's
/// own local project, so a cloned repository whose origin owner is `local`
/// (`git@host:local/notes.git`), which someone else controls, would route the
/// session's reads and writes into it. Resolution falls through as if there
/// were no origin, and the warning names the origin.
pub(crate) fn origin_key(cwd: &Path) -> Option<String> {
    let key = canonical_origin(cwd)?;
    if key.starts_with("local/") {
        tracing::warn!(
            "the `origin` remote of {} reduces to `{key}`, which would name your own \
             local project; it names no project here",
            cwd.display()
        );
        return None;
    }
    Some(key)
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

/// What the walk up for `.yadgar/project-id` found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Marker {
    Absent,
    /// The trimmed contents, which may be empty.
    Found(String),
    /// The file exists and cannot be read as text.
    Unreadable(PathBuf),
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
    for dir in canonical(start).ancestors() {
        let candidate = dir.join(".yadgar").join("project-id");
        if candidate.is_file() {
            return match std::fs::read_to_string(&candidate) {
                Ok(body) => Marker::Found(body.trim().to_string()),
                Err(_) => Marker::Unreadable(candidate),
            };
        }
    }
    Marker::Absent
}

/// Reduce a git remote URL to its `owner/repo` — or `group/sub/repo` — form.
///
/// Three shapes, and the middle one is the one a hand-written parser gets
/// wrong. `git@host:path` and a bare `alias:path` both strip up to the first
/// colon, but ONLY when nothing before that colon is a `/`: a real remote URL
/// never has a slash before the host colon, while a path such as
/// `m-agahi/yadgar.io` does — and mistaking it for an SSH remote would eat the
/// owner.
fn normalise_remote(url: &str) -> String {
    let mut s = url.trim().to_string();

    if let Some(rest) = after_scheme(&s) {
        // `scheme://host/path` — drop the host as well as the scheme.
        //
        // A URL WITH NO PATH KEEPS THE HOST, which looks wrong and is what
        // Python does: `host_end = stripped.find("/")` followed by `if host_end
        // >= 0` leaves `stripped` as the host when there is no slash. Producing
        // `""` here instead meant the header was OMITTED where Python sent a
        // key — a disagreement on a degenerate remote, but a disagreement, and
        // the whole value of transcribing this is that there are none.
        s = match rest.find('/') {
            Some(slash) => rest[slash + 1..].to_string(),
            None => rest.to_string(),
        };
    } else if let Some(rest) = after_ssh_host(&s) {
        s = rest.to_string();
    }

    // EVERY TRAILING SLASH IS STRIPPED, ALL OF THEM — not one, unlike the
    // `.git` strip below. An empty final path segment carries no content: no
    // repository is legitimately named `""`, so `docs`, `docs/` and `docs//`
    // all name the same repository and all three must canonicalise to the
    // same id (ledger 881). `.git` gets the opposite treatment because it CAN
    // be content — a repository literally named `docs.git` exists — so only
    // ONE strip there is safe; a trailing slash has no such case to protect.
    // Stripped here, BEFORE the `.git` check, so a slash outside the suffix
    // (`docs.git/`) does not block `strip_suffix(".git")` from matching.
    s = s.trim_end_matches('/').to_string();

    // A TRAILING `.git` ONLY, never mid-path.
    if let Some(stripped) = s.strip_suffix(".git") {
        s = stripped.to_string();
    }

    // Stripped AGAIN, AFTER the `.git` check: a slash INSIDE the suffix
    // (`docs/.git`) is invisible to `strip_suffix(".git")` above — it strips
    // the literal `.git`, exposing a slash the first pass never saw — so one
    // trim pass alone would leave `docs/` behind. Reachable, not hypothetical:
    // pre-fix, `normalise_remote("…/docs/.git")` already produced
    // `"…/docs/"` through this exact path (see `CANONICAL_FORM_MATRIX` in
    // `project::tests`).
    s = s.trim_end_matches('/').to_string();

    s.to_lowercase()
}

/// `scheme://` where scheme is `[A-Za-z][A-Za-z0-9+.-]*`, and what follows it.
fn after_scheme(s: &str) -> Option<&str> {
    let (scheme, rest) = s.split_once("://")?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
    .then_some(rest)
}

/// `[user@]host:` — scp-style, and the bare-alias form an `insteadOf` produces.
///
/// A bare SSH alias matters here rather than being an edge case: this machine's
/// git rewrites codeberg remotes to `codeberg-agent:owner/repo`, which has no
/// `user@` at all, and reading that as a path would key every such repository
/// under `codeberg-agent:owner/repo`.
fn after_ssh_host(s: &str) -> Option<&str> {
    let colon = s.find(':')?;
    let prefix = &s[..colon];
    // A real remote URL never has a `/` before the host colon.
    if prefix.is_empty() || prefix.contains('/') {
        return None;
    }
    // At most one `@`, and neither half may be empty.
    match prefix.split_once('@') {
        Some((user, host)) if user.is_empty() || host.is_empty() || host.contains('@') => None,
        _ => Some(&s[colon + 1..]),
    }
}

/// Apply `insteadOf` rewrites to *url* until a fixed point.
///
/// BOUNDED at sixteen passes. A table mapping `alpha` to `beta` and `beta` back
/// to `alpha` is legal git configuration and must not spin forever — a client
/// that hangs on startup is worse than one that reports the wrong key.
///
/// **WHEN TWO RULES BOTH PREFIX-MATCH, NEITHER CLIENT IMPLEMENTS GIT'S OWN
/// RULE, AND THEY DISAGREE WITH EACH OTHER.** git picks the LONGEST matching
/// source; Python iterates a `dict` in insertion order, and this iterates a
/// `BTreeMap` in sorted order, so with an overlapping table the two can rewrite
/// to different targets and derive different keys. Left as it is deliberately:
/// matching Python here means matching a bug, and matching git means
/// diverging from Python — the one thing the transcription exists to avoid — so
/// the honest move is to write it down rather than pick silently. Overlapping
/// `insteadOf` sources are rare and a single rule is unaffected. If it ever
/// bites, BOTH clients want git's longest-match rule, in one change.
fn apply_insteadof(rules: &BTreeMap<String, String>, url: &str) -> String {
    let mut current = url.to_string();
    for _ in 0..16 {
        let mut changed = false;
        for (target, source) in rules {
            if current.starts_with(source.as_str()) && &current != target {
                current = format!("{target}{}", &current[source.len()..]);
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    current
}

/// `url.<REWRITE>.insteadOf <SOURCE>` as git reports it.
fn insteadof_rules() -> BTreeMap<String, String> {
    let raw = git(&["config", "--get-regexp", r"^url\..*\.insteadof$"], None);
    insteadof_rules_from(raw.as_deref().unwrap_or_default())
}

/// Pure, so the table can be driven without a real gitconfig.
fn insteadof_rules_from(raw: &str) -> BTreeMap<String, String> {
    let mut rules = BTreeMap::new();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        let key = key.to_lowercase();
        let Some(target) = key
            .strip_prefix("url.")
            .and_then(|k| k.strip_suffix(".insteadof"))
        else {
            continue;
        };
        if !target.is_empty() {
            // The KEY is lowercased by git itself; the VALUE is not, and must
            // not be — it is matched against a URL as a prefix.
            rules.insert(target.to_string(), value.to_string());
        }
    }
    rules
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

pub(crate) use cli::refused_folder;

#[cfg(test)]
pub(crate) mod tests;
