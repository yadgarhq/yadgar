//! The Python client's rule, asserted case by case.
//!
//! These are not "does it look right" tests. Each one is a shape the Python
//! derivation handles and a hand-written parser gets wrong, and a disagreement
//! on any of them files the same repository's memories under two keys.

use super::*;

#[test]
fn an_https_remote_loses_its_scheme_its_host_and_its_dot_git() {
    // The ordinary case, and the one that pins that the HOST IS EXCLUDED. A key
    // of `github.com/yadgarhq/yadgar` is well-formed, plausible, and disagrees
    // with every row the Python client ever wrote.
    assert_eq!(
        normalise_remote("https://github.com/yadgarhq/yadgar.git"),
        "yadgarhq/yadgar"
    );
    assert_eq!(
        normalise_remote("https://github.com/yadgarhq/yadgar"),
        "yadgarhq/yadgar"
    );
}

#[test]
fn an_scp_style_ssh_remote_resolves_to_the_same_key_as_its_https_twin() {
    // The same repository cloned two ways must key identically, or one person's
    // memories are invisible to the next.
    assert_eq!(
        normalise_remote("git@github.com:yadgarhq/yadgar.git"),
        normalise_remote("https://github.com/yadgarhq/yadgar.git")
    );
    assert_eq!(
        normalise_remote("ssh://git@github.com/yadgarhq/yadgar.git"),
        "yadgarhq/yadgar"
    );
}

#[test]
fn a_bare_ssh_alias_is_a_host_and_not_a_path() {
    // What this machine's git actually produces after an `insteadOf`:
    // `codeberg-agent:owner/repo`, with no `user@` at all. Reading it as a path
    // keys every codeberg repository under `codeberg-agent:owner/repo`.
    assert_eq!(
        normalise_remote("codeberg-agent:openfantasy/toaster.git"),
        "openfantasy/toaster"
    );
}

#[test]
fn a_nested_namespace_stays_one_opaque_path() {
    // §16.9. Splitting on the last `/` collapses a group with thirty
    // subprojects into thirty collisions, and the test above would still pass.
    assert_eq!(
        normalise_remote("https://gitlab.example/group/sub/repo.git"),
        "group/sub/repo"
    );
}

#[test]
fn a_repository_named_after_a_domain_keeps_its_suffix() {
    // ONLY a trailing `.git` is stripped. A `.git` anywhere else — or a
    // `.io` mistaken for one — renames somebody's repository.
    assert_eq!(
        normalise_remote("https://github.com/m-agahi/yadgar.io"),
        "m-agahi/yadgar.io"
    );
    assert_eq!(
        normalise_remote("git@github.com:m-agahi/yadgar.io"),
        "m-agahi/yadgar.io"
    );
    // A path with a slash BEFORE a colon is not an SSH remote.
    assert_eq!(normalise_remote("m-agahi/yadgar.io"), "m-agahi/yadgar.io");
}

#[test]
fn the_key_is_lowercased() {
    // Git hosts are case-insensitive on the owner and case-preserving on the
    // clone URL, so two clones of one repository differ only in casing.
    assert_eq!(
        normalise_remote("https://github.com/YadgarHQ/Yadgar.git"),
        "yadgarhq/yadgar"
    );
}

#[test]
fn insteadof_rewrites_are_applied_before_the_url_is_read() {
    // The rewrite is what makes this machine's codeberg remotes resolve at all,
    // and it is invisible to `remote.origin.url` — git applies it at transport
    // time, so a client that reads the raw value derives a different key from
    // the one the Python client derives on the same machine.
    let rules = insteadof_rules_from(
        "url.codeberg-agent:.insteadof git@codeberg.org:\nurl.https://x/.insteadof x:",
    );
    assert_eq!(
        apply_insteadof(&rules, "git@codeberg.org:openfantasy/toaster.git"),
        "codeberg-agent:openfantasy/toaster.git"
    );
    assert_eq!(
        normalise_remote(&apply_insteadof(
            &rules,
            "git@codeberg.org:openfantasy/toaster.git"
        )),
        "openfantasy/toaster"
    );
}

#[test]
fn the_registry_record_for_an_insteadof_remote_is_keyed_on_the_rewritten_key() {
    // yaadgaar #403: the engine reads the record by the key ITS mint derives,
    // which applies insteadOf, strips the host and `.git`, and lowercases. A
    // record keyed on the raw remote would fail silently to its prefix.
    let rules = insteadof_rules_from("url.github-personal:.insteadof git@github.com:");
    let remote = apply_insteadof(&rules, "git@github.com:YadgarHQ/Yadgar.git");
    assert_eq!(remote, "github-personal:YadgarHQ/Yadgar.git");
    let project = normalise_remote(&remote);
    assert_eq!(project, "yadgarhq/yadgar");
    assert_eq!(crate::registry::key(&project), "yadgarhq%2Fyadgar");
}

#[test]
fn a_rewrite_table_that_chases_its_own_tail_terminates() {
    // Legal git configuration. A client that hangs on startup is worse than one
    // that reports the wrong key, because nothing at all works and there is no
    // message to read.
    let mut rules = BTreeMap::new();
    rules.insert("alpha:".to_string(), "beta:".to_string());
    rules.insert("beta:".to_string(), "alpha:".to_string());
    let out = apply_insteadof(&rules, "alpha:owner/repo");
    assert!(out.ends_with("owner/repo"), "{out}");
}

#[test]
fn a_line_that_is_not_an_insteadof_rule_is_ignored() {
    let rules = insteadof_rules_from("user.name Max\nurl..insteadof nothing\nnot a pair\n");
    assert!(rules.is_empty(), "{rules:?}");
}

#[test]
fn a_project_id_file_overrides_the_remote_outright() {
    // The documented override AND the escape hatch: a monorepo subproject and a
    // fresh checkout with no remote have no other way to name themselves.
    // `sentinel/override-not-derivable` cannot be derived from any remote this
    // tree has, so a derivation that ignored the file cannot produce it.
    let root = crate::testserver::scratch_dir("project-file");
    let deep = root.join("packages").join("inner");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join(".yadgar")).unwrap();
    std::fs::write(
        root.join(".yadgar").join("project-id"),
        "sentinel/override-not-derivable\n",
    )
    .unwrap();

    // Found by WALKING UP, from a directory two levels below the file.
    assert_eq!(
        derive(&deep, &root.join("no-config")).as_deref(),
        Some("sentinel/override-not-derivable")
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_empty_project_id_file_falls_through_to_the_remote_rather_than_being_skipped() {
    // THE DIVERGENCE THAT MATTERS. `_walk_project_id_file` returns the FIRST
    // file it finds, stripped, and `mint_project_id`'s `if override:` is falsy
    // for `""` — so Python stops walking and uses the git remote. While this
    // kept walking, an empty file was TRANSPARENT and a GRANDPARENT's file won
    // instead: two clients, two keys, one repository, reachable with `touch`.
    //
    // The ancestor below holds a key nothing else could produce, so a walk that
    // reads past the empty file lands on it and fails here.
    let root = crate::testserver::scratch_dir("project-empty-file");
    let inner = root.join("inner");
    std::fs::create_dir_all(inner.join(".yadgar")).unwrap();
    std::fs::create_dir_all(root.join(".yadgar")).unwrap();
    std::fs::write(
        root.join(".yadgar").join("project-id"),
        "sentinel/the-ancestor-must-not-win\n",
    )
    .unwrap();
    std::fs::write(inner.join(".yadgar").join("project-id"), "   \n").unwrap();

    // The walk stopped at the nearest file, which says nothing.
    assert_eq!(marker(&inner), Marker::Found(String::new()));
    // So the ancestor is never consulted, and with no git remote under the
    // temp directory the answer is nothing at all.
    assert_eq!(derive(&inner, &root.join("no-config")), None);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_remote_with_no_path_keeps_its_host_as_python_does() {
    // Degenerate, and still a disagreement: `host_end >= 0` is false in Python
    // when there is no slash, so `stripped` stays as the host. Yielding `""`
    // here omitted the header where Python sent a key.
    assert_eq!(normalise_remote("https://github.com"), "github.com");
    assert_eq!(normalise_remote("ssh://gitserver"), "gitserver");
}

#[test]
fn a_directory_with_no_file_and_no_remote_names_itself_nothing() {
    // ADR-0227: no `local/<basename>`, no `"global"`, no guess. A plausible
    // wrong key is worse than none, because nothing downstream can tell it from
    // a real one. The scratch directory has no `.yadgar/project-id`; it sits
    // under the system temp directory, which is not a git repository.
    let dir = crate::testserver::scratch_dir("project-none");
    assert_eq!(derive(&dir, &dir.join("no-config")), None);
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------
// The canonical-form matrix (`docs/plans/project-validation.md`, stage 0)
// ---------------------------------------------------------------------------

/// The canonical form for a git address, one row per shape.
///
/// **THE SPEC IS THE PLAN'S, NOT THIS TABLE'S.**
/// `plans/project-validation.md` in `yadgarhq/docs` states the derivation in
/// steps — `insteadOf` to a fixed point, strip the transport, strip ALL
/// trailing slashes, strip ONE trailing `.git`, strip trailing slashes again,
/// fold to lowercase, host EXCLUDED and nested namespaces NOT collapsed, and a
/// monorepo subpath never derived from a remote (ledger 881 adds the two
/// slash-stripping steps; see below). This table asserts that spec against
/// literal inputs. It does not restate it: a spec written twice is a spec that
/// drifts, and the plan is the copy that governs.
///
/// **EVERY EXPECTATION IS A LITERAL.** Not one is computed by the code under
/// test, and not one compares two calls of `normalise_remote` against each
/// other. A matrix whose expected column is produced by the derivation passes
/// for every derivation, including a broken one — the estate's most repeated
/// defect, and the reason the plan names fixture discipline in the same
/// paragraph as the table.
///
/// **WHY THIS MATTERS AT ALL**: `git@github.com:yadgarhq/docs.git`,
/// `https://github.com/yadgarhq/docs` and the trailing-`.git` variant are three
/// strings for one repository. Without a pinned form one repository silently
/// becomes three projects, each with its own `task_counter` sequence, and D52
/// says no later pass can merge them back.
///
/// **PYTHON PARITY IS NOT PROVED HERE AND STAYS INFERRED, which the plan asks
/// for explicitly.** Stage 0 says the matrix runs "in BOTH clients (Rust
/// `yadgar-client`, Python in `yadgarhq/yadgar`)", and that sentence cannot be
/// satisfied as written: the directory `yadgar-client` IS the repository
/// `yadgarhq/yadgar`, and this repository holds no Python source at all.
/// `pyproject.toml` says so in as many words — "There is no Python source in
/// this repository and there is no importable module" (D75) — and the Python
/// client stays on PyPI under the name `yadgar` only "for the transition"
/// (ADR-0505). The twenty repositories of `yadgarhq` hold no other client.
/// So this table asserts the SPEC, and the module header's claim to be a
/// transcription of `mint_project_id` remains a transcription rather than a
/// measurement. Anyone who can reach that Python source should run this same
/// table against it; until then the parity leg of stage 0 is open.
///
/// **THE FIRST NINE ROWS ARE THE PLAN'S OWN MINIMUM**, in its order. The rest
/// are the forge shapes it asks for — github, gitlab, bitbucket, codeberg,
/// azure; ssh and https; with and without `.git` — plus three shapes that pin a
/// boundary rather than a forge, each annotated where it sits.
const CANONICAL_FORM_MATRIX: &[(&str, &str)] = &[
    // The plan's table, rows 1-9.
    ("git@github.com:yadgarhq/docs.git", "yadgarhq/docs"),
    ("https://github.com/yadgarhq/docs", "yadgarhq/docs"),
    ("https://github.com/yadgarhq/docs.git", "yadgarhq/docs"),
    // A PORT IN AN `ssh://` URL. The host is dropped up to the first `/`, so the
    // `:22` goes with it; a parser splitting on the colon instead would keep
    // `22/yadgarhq/docs` and key the repository under a port number.
    ("ssh://git@github.com:22/yadgarhq/docs.git", "yadgarhq/docs"),
    ("https://gitlab.com/group/sub/repo.git", "group/sub/repo"),
    ("codeberg-agent:owner/repo", "owner/repo"),
    ("git@github.com:YadgarHQ/Docs.git", "yadgarhq/docs"),
    (
        "https://github.com/yadgarhq/yadgar.io",
        "yadgarhq/yadgar.io",
    ),
    (
        "https://dev.azure.com/org/project/_git/repo",
        "org/project/_git/repo",
    ),
    // Forge shapes, ssh and https, with and without `.git`.
    ("git@gitlab.com:group/sub/repo.git", "group/sub/repo"),
    ("ssh://git@gitlab.com/group/sub/repo", "group/sub/repo"),
    ("git@github.com:yadgarhq/docs", "yadgarhq/docs"),
    ("git@bitbucket.org:owner/repo.git", "owner/repo"),
    ("git@codeberg.org:owner/repo", "owner/repo"),
    ("git://github.com/yadgarhq/docs.git", "yadgarhq/docs"),
    // USERINFO AND A PORT IN AN `https://` URL, which the plan's step 2 names
    // explicitly: both belong to the transport and neither reaches the id.
    ("https://user@github.com/yadgarhq/docs.git", "yadgarhq/docs"),
    ("https://github.com:443/yadgarhq/docs.git", "yadgarhq/docs"),
    // Azure's ssh form, kept because the plan's Azure row is deliberately ugly
    // and deliberately in: the spec has NO forge-specific carve-outs, because
    // each carve-out is a divergence two clients must then keep in step for
    // ever. `v3` is part of the id, and an installation on Azure registers what
    // the derivation yields or places marker files.
    (
        "git@ssh.dev.azure.com:v3/org/project/repo",
        "v3/org/project/repo",
    ),
    // ONE TRAILING `.git`, NEVER TWO. A repository really named `docs.git` keeps
    // the name; a loop stripping the suffix until it stops matching renames it.
    (
        "https://github.com/yadgarhq/docs.git.git",
        "yadgarhq/docs.git",
    ),
    // OUTSIDE THE SEGMENT ALPHABET, PASSED THROUGH RATHER THAN COERCED. The plan
    // says a remote path with characters outside `[A-Za-z0-9._-]` does not
    // canonicalise: the client sends what it derives and `project-db`'s
    // `validate` refuses it at registration, which is the correct loud failure.
    // A client that folded such a path into something registrable would be
    // minting an id nobody wrote.
    ("https://forge.example/Ünïcode/Repo", "ünïcode/repo"),
    // A TRAILING SLASH IS STRIPPED — ALL OF THEM, not one. Without this,
    // `git remote set-url origin https://github.com/yadgarhq/docs/` keys the
    // same repository under a second id: the exact "one repo becomes N
    // projects" failure the whole spec exists to prevent, one character wide.
    // Ledger 881 closes the gap the previous version of this row stated rather
    // than hid; the plan's six steps now carry a seventh.
    ("https://github.com/yadgarhq/docs/", "yadgarhq/docs"),
    // MULTIPLE TRAILING SLASHES, all stripped. Unlike a trailing `.git` — where
    // a repository can legitimately be named `docs.git`, so only ONE strip is
    // safe — an empty path segment never carries content. `docs`, `docs/` and
    // `docs//` name the same repository, so every one of them collapses.
    ("https://github.com/yadgarhq/docs//", "yadgarhq/docs"),
    // TRAILING SLASH OUTSIDE `.git`. The slash must be stripped BEFORE the
    // `.git` suffix is checked, or `docs.git/` never matches `strip_suffix(
    // ".git")` at all and keeps both the suffix and the slash.
    ("https://github.com/yadgarhq/docs.git/", "yadgarhq/docs"),
    // TRAILING SLASH INSIDE `.git` — REACHABLE, not hypothetical: pre-fix,
    // `normalise_remote` already turns this into `yadgarhq/docs/` (the `.git`
    // suffix strips clean, exposing the slash the `.git`-strip does not know to
    // remove), so this shape hit the pre-fix bug through a second path. Closing
    // it requires trimming trailing slashes AFTER the `.git` strip too, not only
    // before.
    ("https://github.com/yadgarhq/docs/.git", "yadgarhq/docs"),
    // A BARE-SLASH-ONLY REMOTE. The grammar permits it: an `insteadOf` alias
    // with nothing after the colon (`after_ssh_host`) yields exactly `"/"`.
    // Stripped to `""`, which `project-db`'s `validate` refuses at registration
    // — the correct loud failure, same shape as the out-of-alphabet row above.
    ("codeberg-agent:/", ""),
];

/// Every row of [`CANONICAL_FORM_MATRIX`], asserted one at a time.
///
/// **THE LENGTH IS ASSERTED FIRST, and that is not ceremony.** A loop over a
/// table is a check that cannot fail when the table is empty, and a row deleted
/// by a careless edit is a shape nothing checks any more with no test turning
/// red. The estate has met the empty-collection form of this four times in a
/// week — a glob matching nothing, a shallow-clone guard, an `&&`-chained hook —
/// so a table-driven test states its own size.
#[test]
fn the_canonical_form_matrix_holds_row_by_row() {
    assert_eq!(
        CANONICAL_FORM_MATRIX.len(),
        25,
        "the table is the test: a row lost to an edit is a shape nobody checks any more"
    );
    for (input, expected) in CANONICAL_FORM_MATRIX {
        assert_eq!(
            normalise_remote(input),
            *expected,
            "canonical form of {input:?}"
        );
    }
}

/// A MONOREPO SUBPATH IS NEVER DERIVED FROM THE REMOTE — it enters only through
/// a `.yadgar/project-id` marker, whose trimmed contents win outright (D53, and
/// step 6 of the spec).
///
/// This is the row of the matrix that cannot be a string pair, because the claim
/// is about PRECEDENCE between two sources rather than about one input. So the
/// fixture is a real repository with a real `origin`, and the two values are
/// both asserted: the marker's, which `derive` answers, and the remote's, which
/// it does not.
///
/// **THE REMOTE'S HOST IS A SENTINEL nothing on any machine rewrites.** `derive`
/// consults the machine's own `insteadOf` table on the remote path, so a
/// fixture naming a real forge would assert a different value on a machine
/// carrying a rewrite for it. `sentinel-forge` matches no rule anywhere, and the
/// marker short-circuits ahead of the remote in any case — belt and braces,
/// because the braces are what make the test hermetic and the belt is what makes
/// it true.
///
/// Correcting the brief that commissioned the plan, and worth keeping asserted:
/// the fallback is the origin of the repository ROOT, so the cwd's own subpath
/// never enters remote derivation. `yadgarhq/docs/plans` reaches the wire ONLY
/// the way it does here.
#[test]
fn a_monorepo_subpath_comes_from_the_marker_file_and_never_from_the_remote() {
    let root = crate::testserver::scratch_dir("project-monorepo-subpath");
    let deep = root.join("plans").join("drafts");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::create_dir_all(root.join(".yadgar")).unwrap();
    std::fs::write(
        root.join(".yadgar").join("project-id"),
        "yadgarhq/docs/plans\n",
    )
    .unwrap();

    let remote = "git@sentinel-forge:yadgarhq/docs.git";
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "fixture@example.invalid"],
        &["config", "user.name", "fixture"],
        &["remote", "add", "origin", remote],
    ] {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(args)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    // THE REMOTE IS REACHABLE AND SAYS SOMETHING ELSE. Without this the test
    // would pass against a fixture with no remote at all, which is the
    // single-source case another test already covers.
    assert_eq!(
        origin_remote(&repository_root(&deep)).as_deref(),
        Some(remote),
        "the fixture's own origin"
    );
    assert_eq!(
        normalise_remote(remote),
        "yadgarhq/docs",
        "the remote alone yields the repository, never the subpath"
    );

    // And the marker wins, from two levels below it.
    assert_eq!(
        derive(&deep, &root.join("no-config")).as_deref(),
        Some("yadgarhq/docs/plans")
    );

    std::fs::remove_dir_all(&root).ok();
}

// ---------------------------------------------------------------------------
// The project map (ADR-1767, yaadgaar #1062)
// ---------------------------------------------------------------------------

/// The map key for an origin, one row per shape the map must fold together.
///
/// Every expectation is a literal. The rewrite table is handed in, so the row
/// that needs an `insteadOf` does not depend on this machine's gitconfig.
#[test]
fn the_map_key_is_the_canonical_origin_for_every_shape() {
    let none = BTreeMap::new();
    let personal = insteadof_rules_from("url.github-personal:.insteadof git@github.com:");
    let rows: [(&str, &BTreeMap<String, String>, &str); 8] = [
        ("git@github.com:O/R.git", &none, "o/r"),
        ("git@github.com:O/R.git", &personal, "o/r"),
        ("github-personal:o/r.git", &none, "o/r"),
        ("https://max@github.com/O/R.git", &none, "o/r"),
        ("https://github.com/o/r.git/", &none, "o/r"),
        ("https://github.com/o/r/", &none, "o/r"),
        ("HTTPS://GitHub.com/Owner/Repo", &none, "owner/repo"),
        ("ssh://git@github.com/o/r", &none, "o/r"),
    ];
    assert_eq!(rows.len(), 8, "a lost row is a shape nobody checks");
    for (remote, rules, expected) in rows {
        assert_eq!(canonical_from(remote, rules), expected, "{remote:?}");
    }
}

/// Run git in *dir* with no global or system config, so a fixture never
/// depends on the machine's own rewrites.
fn fixture_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repository at *dir* whose origin is *remote*, with one commit.
///
/// THE HOST IS A SENTINEL nothing on any machine rewrites, so `derive`'s own
/// read of the real `insteadOf` table cannot change the key.
pub(crate) fn repo_with_origin(dir: &Path, remote: &str) {
    std::fs::create_dir_all(dir).unwrap();
    fixture_git(dir, &["init", "-q"]);
    fixture_git(dir, &["config", "user.email", "fixture@example.invalid"]);
    fixture_git(dir, &["config", "user.name", "fixture"]);
    fixture_git(dir, &["remote", "add", "origin", remote]);
    fixture_git(dir, &["commit", "-q", "--allow-empty", "-m", "fixture"]);
}

/// Map *folder* to *name* in *config*, as `project create` does.
fn map_folder(config: &Path, folder: &Path, name: &str) {
    let folder = canonical(folder).display().to_string();
    map::update(config, |folders| {
        folders.insert(folder, name.to_string());
    })
    .unwrap();
}

#[test]
fn the_origin_beats_a_mapped_folder_that_contains_the_repository() {
    // R6: `git@github.com:Torvalds/Linux.git` is `torvalds/linux`, even when
    // a map line covers the folder the checkout sits in.
    let root = crate::testserver::scratch_dir("project-origin-beats-map");
    let config = root.join("config");
    let repo = root.join("work").join("linux");
    repo_with_origin(&repo, "git@sentinel-forge:Torvalds/Linux.git");
    map_folder(&config, &root.join("work"), "local/work");

    assert_eq!(derive(&repo, &config).as_deref(), Some("torvalds/linux"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn the_project_id_file_beats_the_origin() {
    let root = crate::testserver::scratch_dir("project-marker-order");
    let repo = root.join("repo");
    let config = root.join("config");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    assert_eq!(derive(&repo, &config).as_deref(), Some("owner/repo"));

    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "sentinel/marker\n").unwrap();
    assert_eq!(derive(&repo, &config).as_deref(), Some("sentinel/marker"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_unreadable_project_id_file_names_nothing_rather_than_falling_through() {
    // #1069 item 1. Bytes that are not UTF-8, not a mode: a test run as root
    // reads a mode-000 file, and would pass without the fix.
    let root = crate::testserver::scratch_dir("project-marker-unreadable");
    let repo = root.join("repo");
    let config = root.join("config");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    map_folder(&config, &root, "local/root");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), [0xff, 0xfe, b'x']).unwrap();

    let file = canonical(&repo).join(".yadgar").join("project-id");
    assert_eq!(resolve(&repo, &config), Resolution::Unreadable(file));
    assert_eq!(derive(&repo, &config), None);
    assert_eq!(engine_key(&repo), None);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_plain_folder_resolves_to_the_longest_mapped_folder_that_contains_it() {
    let root = crate::testserver::scratch_dir("project-map-longest");
    let config = root.join("config");
    let work = root.join("aws-work");
    let sub = work.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    map_folder(&config, &work, "local/aws-work");
    assert_eq!(derive(&sub, &config).as_deref(), Some("local/aws-work"));

    map_folder(&config, &sub, "local/sub");
    assert_eq!(derive(&sub, &config).as_deref(), Some("local/sub"));
    assert_eq!(derive(&work, &config).as_deref(), Some("local/aws-work"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_repository_with_no_origin_inside_a_mapped_folder_uses_the_folder_name() {
    // R6 (5): a git repository with no origin is a plain folder.
    let root = crate::testserver::scratch_dir("project-map-no-origin");
    let config = root.join("config");
    let work = root.join("notes");
    let repo = work.join("drafts");
    std::fs::create_dir_all(&repo).unwrap();
    fixture_git(&repo, &["init", "-q"]);
    map_folder(&config, &work, "local/notes");

    assert_eq!(canonical_origin(&repo), None);
    assert_eq!(derive(&repo, &config).as_deref(), Some("local/notes"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn an_unmapped_plain_folder_says_so_and_names_nothing() {
    let root = crate::testserver::scratch_dir("project-unmapped");
    let config = root.join("config");
    assert_eq!(resolve(&root, &config), Resolution::Unmapped);
    assert_eq!(derive(&root, &config), None);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_version_1_map_entry_is_never_used() {
    let root = crate::testserver::scratch_dir("project-map-v1-unused");
    let repo = root.join("repo");
    let config = root.join("config");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join(map::FILE),
        r#"{"version": 1, "projects": {"owner/repo": "local/u/owner/repo"}}"#,
    )
    .unwrap();
    assert_eq!(derive(&repo, &config).as_deref(), Some("owner/repo"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_map_that_cannot_be_read_no_longer_blocks_a_repository() {
    // The map is only read for a plain folder now; a repository's origin
    // answers before it.
    let root = crate::testserver::scratch_dir("project-map-unreadable");
    let repo = root.join("repo");
    let plain = root.join("plain");
    let config = root.join("config");
    repo_with_origin(&repo, "git@sentinel-forge:owner/repo.git");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join(map::FILE), "not json").unwrap();

    assert_eq!(derive(&repo, &config).as_deref(), Some("owner/repo"));
    assert!(matches!(
        resolve(&plain, &config),
        Resolution::MapUnreadable(_)
    ));
    assert_eq!(derive(&plain, &config), None);
    assert_eq!(
        std::fs::read_to_string(config.join(map::FILE)).unwrap(),
        "not json"
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_directory_with_no_origin_has_no_canonical_origin() {
    let dir = crate::testserver::scratch_dir("project-no-origin");
    assert_eq!(canonical_origin(&dir), None);
    std::fs::remove_dir_all(&dir).ok();
}

/// THE ENGINE'S KEY IS THE MARKER, ELSE THE ORIGIN, and never a map line.
#[test]
fn the_engine_key_is_the_marker_else_the_origin() {
    let root = crate::testserver::scratch_dir("project-engine-key");
    let repo = root.join("repo");
    let config = root.join("config");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    assert_eq!(engine_key(&repo).as_deref(), Some("owner/repo"));

    // An empty marker falls through, as in `derive`.
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), " \n").unwrap();
    assert_eq!(engine_key(&repo).as_deref(), Some("owner/repo"));

    std::fs::write(repo.join(".yadgar/project-id"), "Sentinel/Marker\n").unwrap();
    assert_eq!(engine_key(&repo).as_deref(), Some("Sentinel/Marker"));
    assert_eq!(derive(&repo, &config), engine_key(&repo));

    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    map_folder(&config, &bare, "local/bare");
    assert_eq!(derive(&bare, &config).as_deref(), Some("local/bare"));
    assert_eq!(engine_key(&bare), None);
    std::fs::remove_dir_all(&root).ok();
}

/// SECURITY: an origin whose owner is `local` would name the caller's own
/// `local/<x>` project, so a cloned repository someone else controls could
/// route the session into it. Such an origin names no project; resolution
/// falls through to the map as if there were no origin.
#[test]
fn an_origin_under_local_names_no_project_and_falls_through_to_the_map() {
    let root = crate::testserver::scratch_dir("project-origin-local");
    let config = root.join("config");
    let work = root.join("work");
    let repo = work.join("checkout");
    repo_with_origin(&repo, "git@sentinel-forge:Local/Notes.git");

    assert_eq!(resolve(&repo, &config), Resolution::Unmapped);
    assert_eq!(derive(&repo, &config), None);
    assert_eq!(engine_key(&repo), None);

    map_folder(&config, &work, "local/work");
    assert_eq!(derive(&repo, &config).as_deref(), Some("local/work"));
    std::fs::remove_dir_all(&root).ok();
}

/// Rule 1: an origin-derived key with surrounding whitespace, an empty path
/// segment, or a first segment `local` (any case, after leading slashes)
/// names no project, and resolution falls through to the map.
#[test]
fn a_disguised_local_origin_names_no_project() {
    for (label, remote) in [
        ("space", "git@sentinel-forge: local/x.git"),
        ("slash", "git@sentinel-forge:/local/x.git"),
        ("double-slash", "https://sentinel-forge//local/x"),
        ("case", "git@sentinel-forge:Local/x.git"),
    ] {
        let root = crate::testserver::scratch_dir(&format!("project-origin-{label}"));
        let config = root.join("config");
        let repo = root.join("checkout");
        repo_with_origin(&repo, remote);
        assert_eq!(resolve(&repo, &config), Resolution::Unmapped, "{remote}");
        assert_eq!(engine_key(&repo), None, "{remote}");
        std::fs::remove_dir_all(&root).ok();
    }
}

#[test]
fn the_origin_rule_refuses_whitespace_empty_segments_and_local() {
    for key in [
        " local/x",
        "local/x ",
        "/local/x",
        "a//b",
        "LOCAL/x",
        "//local/x",
        "local",
    ] {
        assert!(origin_refusal(key).is_some(), "{key:?}");
    }
    for key in ["owner/repo", "group/sub/repo", "localhost/x", "o/local"] {
        assert_eq!(origin_refusal(key), None, "{key:?}");
    }
}

/// Rule 2: a `.yadgar/project-id` naming a `local/` project is honoured
/// only outside a git work tree, found by filesystem metadata alone.
#[test]
fn a_local_marker_inside_a_git_work_tree_is_ignored() {
    let root = crate::testserver::scratch_dir("project-marker-local-git");
    let config = root.join("config");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    let sub = repo.join("sub");
    std::fs::create_dir_all(sub.join(".yadgar")).unwrap();
    for value in ["local/notes\n", "Local/Notes\n", " /local/x\n"] {
        std::fs::write(sub.join(".yadgar/project-id"), value).unwrap();
        assert_eq!(
            derive(&sub, &config).as_deref(),
            Some("owner/repo"),
            "{value:?}"
        );
        assert_eq!(engine_key(&sub).as_deref(), Some("owner/repo"), "{value:?}");
    }
    // A non-local marker in a repository is unchanged.
    std::fs::write(sub.join(".yadgar/project-id"), "yadgarhq/docs\n").unwrap();
    assert_eq!(derive(&sub, &config).as_deref(), Some("yadgarhq/docs"));
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn a_local_marker_in_a_plain_folder_is_honoured() {
    let root = crate::testserver::scratch_dir("project-marker-local-plain");
    let config = root.join("config");
    let folder = root.join("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    std::fs::write(folder.join(".yadgar/project-id"), "local/notes\n").unwrap();
    assert_eq!(derive(&folder, &config).as_deref(), Some("local/notes"));
    std::fs::remove_dir_all(&root).ok();
}

#[cfg(unix)]
#[test]
fn a_symlinked_local_marker_is_ignored() {
    let root = crate::testserver::scratch_dir("project-marker-local-symlink");
    let config = root.join("config");
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join(".yadgar")).unwrap();
    std::fs::write(elsewhere.join(".yadgar/project-id"), "local/notes\n").unwrap();

    // The directory `.yadgar` is a link.
    let a = root.join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::os::unix::fs::symlink(elsewhere.join(".yadgar"), a.join(".yadgar")).unwrap();
    assert_eq!(derive(&a, &config), None);

    // The file `project-id` is a link.
    let b = root.join("b");
    std::fs::create_dir_all(b.join(".yadgar")).unwrap();
    std::os::unix::fs::symlink(
        elsewhere.join(".yadgar/project-id"),
        b.join(".yadgar/project-id"),
    )
    .unwrap();
    assert_eq!(derive(&b, &config), None);
    std::fs::remove_dir_all(&root).ok();
}

/// Every git invocation turns off `core.fsmonitor` and hooks, hardened or
/// not: the argv `git_with` builds carries both `-c` flags.
#[test]
fn every_git_command_turns_off_fsmonitor_and_hooks() {
    for hardening in [Hardening::On, Hardening::Off] {
        let command = git_command(&["config", "remote.origin.url"], None, hardening);
        let argv: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        for flag in ["core.fsmonitor=false", "core.hooksPath=/dev/null"] {
            let at = argv.iter().position(|a| a == flag);
            assert!(
                at.is_some_and(|i| i > 0 && argv[i - 1] == "-c"),
                "{flag} missing: {argv:?}"
            );
        }
    }
}

/// Review fix 1: a marker the walk cannot inspect stops the walk and names
/// no project, rather than being passed over for an ancestor's or the origin.
#[cfg(unix)]
#[test]
fn a_marker_directory_that_cannot_be_entered_stops_the_walk() {
    use std::os::unix::fs::PermissionsExt;
    let root = crate::testserver::scratch_dir("project-marker-eacces");
    let config = root.join("config");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "owner/other\n").unwrap();
    std::fs::set_permissions(repo.join(".yadgar"), std::fs::Permissions::from_mode(0o000)).unwrap();

    let found = resolve(&repo, &config);

    std::fs::set_permissions(repo.join(".yadgar"), std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = canonical(&repo).join(".yadgar").join("project-id");
    assert_eq!(found, Resolution::Unreadable(file));
    std::fs::remove_dir_all(&root).ok();
}

#[cfg(unix)]
#[test]
fn a_marker_file_that_cannot_be_read_stops_the_walk() {
    use std::os::unix::fs::PermissionsExt;
    let root = crate::testserver::scratch_dir("project-marker-mode-000");
    let config = root.join("config");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    let file = repo.join(".yadgar/project-id");
    std::fs::write(&file, "owner/other\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();

    let found = resolve(&repo, &config);

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(found, Resolution::Unreadable(canonical(&file)));
    std::fs::remove_dir_all(&root).ok();
}

/// Review fix 2: a marker another user owns is skipped, as if absent. The
/// effective uid is the seam: the test cannot chown.
#[cfg(unix)]
#[test]
fn a_marker_another_user_owns_is_skipped() {
    let root = crate::testserver::scratch_dir("project-marker-owner");
    let folder = root.join("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    std::fs::write(folder.join(".yadgar/project-id"), "owner/repo\n").unwrap();
    let me = effective_uid().expect("this process's uid");

    assert_eq!(
        marker_as(&folder, Some(me)),
        Marker::Found("owner/repo".into())
    );
    assert_eq!(marker_as(&folder, Some(me.wrapping_add(1))), Marker::Absent);
    std::fs::remove_dir_all(&root).ok();
}

/// Review fix 3: a key with a `.` or `..` segment names no project, from a
/// marker or from an origin.
#[test]
fn a_key_with_a_dot_segment_names_no_project() {
    let root = crate::testserver::scratch_dir("project-dot-segments");
    let config = root.join("config");
    let folder = root.join("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    for value in ["./local/x", "x/../local/x", "a/./b"] {
        std::fs::write(folder.join(".yadgar/project-id"), format!("{value}\n")).unwrap();
        assert!(
            matches!(named(&folder), Named::Refused { .. }),
            "{value:?}: {:?}",
            named(&folder)
        );
        assert_eq!(derive(&folder, &config), None, "{value:?}");
    }
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:./local/x.git");
    assert!(
        matches!(named(&repo), Named::Refused { .. }),
        "{:?}",
        named(&repo)
    );
    assert_eq!(derive(&repo, &config), None);
    assert_eq!(engine_key(&repo), None);
    std::fs::remove_dir_all(&root).ok();
}

/// A marker refused for a dot segment ends resolution as an unreadable one
/// does: neither the origin nor the map is consulted.
#[test]
fn a_refused_marker_is_terminal_even_inside_a_mapped_folder() {
    let root = crate::testserver::scratch_dir("project-refused-marker-terminal");
    let config = root.join("config");
    let work = root.join("work");
    let repo = work.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    map_folder(&config, &work, "local/work");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "x/../local/x\n").unwrap();

    assert!(
        matches!(resolve(&repo, &config), Resolution::Refused(_)),
        "{:?}",
        resolve(&repo, &config)
    );
    assert_eq!(derive(&repo, &config), None);
    assert_eq!(engine_key(&repo), None);
    std::fs::remove_dir_all(&root).ok();
}

/// Ownership is read before access: a foreign `.yadgar` that cannot be
/// entered is skipped, not reported as unreadable.
#[cfg(unix)]
#[test]
fn a_foreign_marker_directory_that_cannot_be_entered_is_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let root = crate::testserver::scratch_dir("project-foreign-eacces");
    let folder = root.join("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    std::fs::write(folder.join(".yadgar/project-id"), "owner/repo\n").unwrap();
    std::fs::set_permissions(
        folder.join(".yadgar"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let me = effective_uid().expect("this process's uid");

    let foreign = marker_as(&folder, Some(me.wrapping_add(1)));
    let own = marker_as(&folder, Some(me));

    std::fs::set_permissions(
        folder.join(".yadgar"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert_eq!(foreign, Marker::Absent);
    assert!(matches!(own, Marker::Unreadable(_)), "{own:?}");
    std::fs::remove_dir_all(&root).ok();
}

/// The uid probe failed: a present marker fails closed, as an unreadable one
/// does. No project is named and the walk does not reach the origin.
#[cfg(unix)]
#[test]
fn an_unknown_uid_makes_a_present_marker_unreadable() {
    let root = crate::testserver::scratch_dir("project-uid-unknown");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
    std::fs::create_dir_all(repo.join(".yadgar")).unwrap();
    std::fs::write(repo.join(".yadgar/project-id"), "owner/other\n").unwrap();
    let file = canonical(&repo).join(".yadgar").join("project-id");

    assert_eq!(marker_as(&repo, None), Marker::Unreadable(file));
    // With no marker, an unknown uid changes nothing.
    let bare = root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    assert_eq!(marker_as(&bare, None), Marker::Absent);
    std::fs::remove_dir_all(&root).ok();
}

#[cfg(windows)]
#[test]
fn a_missing_folder_directly_under_a_drive_root_keys_like_an_existing_one() {
    // `canonicalize` of an existing folder answers the verbatim `\\?\C:\..`
    // form; the fallback must reach the same form for a missing child of the
    // drive root, or forget and the home guard compare unlike spellings.
    let here = std::env::current_dir().unwrap();
    let mut root = PathBuf::new();
    for part in here.components().take(2) {
        root.push(part);
    }
    let missing = root.join("yadgar-no-such-folder-1484");
    assert!(!missing.exists());
    assert_eq!(
        canonical(&missing),
        root.canonicalize()
            .unwrap()
            .join("yadgar-no-such-folder-1484")
    );
    assert!(
        canonical(&missing).starts_with(root.canonicalize().unwrap()),
        "{}",
        canonical(&missing).display()
    );
}

/// #1483 N6 (c): `insteadOf` is read from the user's global git config only. A
/// repository's own config (a tarball's `.git/config`) must not rewrite the
/// remote that names the project.
#[test]
fn a_repositorys_own_insteadof_rule_is_not_read() {
    let root = crate::testserver::scratch_dir("project-insteadof-local");
    let repo = root.join("repo");
    repo_with_origin(&repo, "git@sentinel-forge:owner/repo.git");
    fixture_git(
        &repo,
        &[
            "config",
            "url.hostile-sentinel:.insteadOf",
            "git@sentinel-forge:",
        ],
    );

    let rules = insteadof_rules_in(Some(&repo));

    assert!(
        !rules.contains_key("hostile-sentinel:"),
        "a repo-local rule was read: {rules:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// #1483 N6 (c): a non-local marker that is a symlink is not honoured. The
/// file it points at could hold any one-line key; the walk ends and the
/// origin names the project, as for a `local/` marker.
#[cfg(unix)]
#[test]
fn a_non_local_marker_that_is_a_symlink_is_ignored() {
    let root = crate::testserver::scratch_dir("project-marker-symlink");
    let folder = root.join("notes");
    std::fs::create_dir_all(folder.join(".yadgar")).unwrap();
    let target = root.join("elsewhere");
    std::fs::write(&target, "owner/victim\n").unwrap();
    let file = folder.join(".yadgar/project-id");
    std::os::unix::fs::symlink(&target, &file).unwrap();

    let found = marker(&folder);

    assert_eq!(
        found,
        Marker::Ignored(canonical(&folder).join(".yadgar/project-id"))
    );
    std::fs::remove_dir_all(&root).ok();
}
