//! A git remote URL, reduced to the `owner/repo` form the project is named
//! by, and the `insteadOf` rewrites applied first. Split out of
//! [`super`] along the seam between "what is this directory called" and
//! "what does this URL say". Transcribed from the Python client's
//! `yadgar/core/identity.py`; see [`super`] for why that matters.

use std::collections::BTreeMap;

use std::path::Path;

use super::git;

/// Reduce a git remote URL to its `owner/repo` — or `group/sub/repo` — form.
///
/// Three shapes, and the middle one is the one a hand-written parser gets
/// wrong. `git@host:path` and a bare `alias:path` both strip up to the first
/// colon, but ONLY when nothing before that colon is a `/`: a real remote URL
/// never has a slash before the host colon, while a path such as
/// `m-agahi/yadgar.io` does — and mistaking it for an SSH remote would eat the
/// owner.
pub(super) fn normalise_remote(url: &str) -> String {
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
pub(super) fn apply_insteadof(rules: &BTreeMap<String, String>, url: &str) -> String {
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
pub(super) fn insteadof_rules() -> BTreeMap<String, String> {
    insteadof_rules_in(None)
}

/// [`insteadof_rules`] run in *cwd*. **THE USER'S GLOBAL CONFIG ONLY
/// (`--global`), NEVER THE REPOSITORY'S OWN.** A `.git/config` that came in a
/// tarball or a clone could otherwise rewrite the remote, and so the key that
/// names the project (#1483 N6 (c)). `--global` reads `~/.gitconfig` and the XDG
/// file, or `GIT_CONFIG_GLOBAL` when it is set.
pub(super) fn insteadof_rules_in(cwd: Option<&Path>) -> BTreeMap<String, String> {
    let raw = git(
        &[
            "config",
            "--global",
            "--get-regexp",
            r"^url\..*\.insteadof$",
        ],
        cwd,
    );
    insteadof_rules_from(raw.as_deref().unwrap_or_default())
}

/// Pure, so the table can be driven without a real gitconfig.
pub(super) fn insteadof_rules_from(raw: &str) -> BTreeMap<String, String> {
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
