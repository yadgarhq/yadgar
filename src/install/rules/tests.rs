//! Unit tests for the rules file and the `CLAUDE.md` reference line.

use super::*;

/// The tools the gateway serves, as `tools/list` names them.
///
/// **A TEST FIXTURE, NOT A REGISTRY.** This client holds no per-tool code
/// (D75): `tools/list` is forwarded and answered by the gateway alone. The
/// rules file is the one place this repository NAMES tools, in prose for
/// the agent, and that prose has to name tools that exist. So the names
/// live here, inside `#[cfg(test)]`, and nowhere in the shipped binary.
///
/// **IT PINS `assets/rules.md` TO A HAND-COPIED LIST, NOT TO THE LIVE
/// GATEWAY.** Nothing here can see what a deployment serves; a gateway that
/// renames a tool leaves this green. The rules therefore point the agent at
/// the `tools/list` descriptions as the authority and name these sixteen as
/// the current set.
///
/// The list mirrors `yadgarhq/gateway` `src/tools.rs` `SERVED` at v0.19.0 (11
/// names, in that order): the five task tools, `list_projects`, and the five
/// memory tools of memory stage M6. Block stage B7 appends the five block
/// tools in `SERVED`'s order at gateway v0.23.0 (block B6, `212994a`). The
/// wiki tools of ADR-1671 sit in `SERVED` between the memory and block names;
/// wiki stage W7 appends them last here, in `SERVED`'s relative order. They
/// are OPTIONAL per deployment until the wiki module is configured. Agent-prompt stage AP7 appends the seven
/// agent-prompt tools in `SERVED`'s order at gateway `b39867f` (agent-prompt
/// AP6, gateway#287). They are OPTIONAL per deployment (ADR-1851): the fixture
/// pins the prose to the names, and the prose says they may be absent.
/// Adr stage S8 appends the five adr tools last, in `SERVED`'s order at
/// gateway `ce73466` (adr S7, gateway#326, v0.24.10). They are OPTIONAL per
/// deployment too (ADR-1851), and they refuse every create until the estate
/// cutover (ADR-1651), so the prose keeps the engine's `adr_add` as the write
/// path until then.
/// Recall stage R6 appends `recall` last, as `SERVED` does at gateway
/// `ebeaf1b` (recall R5, gateway#358, v0.24.34). It is OPTIONAL per deployment
/// too: the gateway offers it only when the recall module is configured.
///
/// Earlier source: `yadgarhq/gateway` `src/tools.rs` `SERVED` at `2b970b7`, and the
/// `tools/list` measured on a VM against chart v0.24.17 on 2026-10-17
/// (ledger 1543), which returned exactly these five; gateway v0.16.41 added
/// `create_project` and v0.17.0 removed it again (ADR-1784 R4: only the
/// `yaadgaar project create` command creates a project). When the gateway
/// grows a tool, this list and `assets/rules.md` change together.
const GATEWAY_TOOLS: [&str; 35] = [
    "create_task",
    "read_task",
    "find_tasks",
    "edit_task",
    "transition_task",
    "list_projects",
    "create_memory",
    "read_memory",
    "find_memories",
    "edit_memory",
    "remove_memory",
    "create_block",
    "read_blocks",
    "find_blocks",
    "edit_block",
    "remove_block",
    "create_agent_prompt",
    "read_agent_prompt",
    "find_agent_prompts",
    "find_agent_prompt_versions",
    "edit_agent_prompt",
    "remove_agent_prompt",
    "compose_agent_prelude",
    "create_wiki_page",
    "read_wiki_page",
    "find_wiki_pages",
    "find_wiki_page_versions",
    "edit_wiki_page",
    "remove_wiki_page",
    "create_adr",
    "read_adr",
    "find_adrs",
    "edit_adr",
    "transition_adr",
    "recall",
];

/// Every `backticked` span in *text*.
fn backticked(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

#[test]
fn the_rules_name_every_tool_the_gateway_serves() {
    // Ledger 1543: the rules told the agent to call `task_list`,
    // `task_get` and `task_write` — none of which the gateway serves — so
    // an agent following its own instructions failed on every call.
    let spans = backticked(RULES_BODY);
    for tool in GATEWAY_TOOLS {
        assert!(
            spans.contains(&tool),
            "the rules never name `{tool}`, which the gateway serves"
        );
    }
}

#[test]
fn the_rules_name_no_tool_the_gateway_does_not_serve() {
    // A backticked identifier that LOOKS like a tool — about tasks,
    // memories, the wiki, or recall — and is not served is an instruction
    // the agent cannot follow. Status names and argument names
    // (`in_progress`, `expect_version`) carry none of these words.
    const TOOL_WORDS: [&str; 8] = [
        "task", "tasks", "memory", "memorize", "wiki", "recall", "block", "blocks",
    ];
    for span in backticked(RULES_BODY) {
        let identifier =
            !span.is_empty() && span.chars().all(|c| c.is_ascii_lowercase() || c == '_');
        let tool_like = span.split('_').any(|w| TOOL_WORDS.contains(&w));
        if identifier && tool_like {
            assert!(
                GATEWAY_TOOLS.contains(&span),
                "the rules name `{span}`, which the gateway does not serve"
            );
        }
    }
}

#[test]
fn the_rules_name_the_command_that_writes_them() {
    // The executable is `yaadgaar`; `yadgar` on PATH is the Python client
    // this one coexists with (ADR-0505), so naming it sends a reader to the
    // wrong program.
    assert!(RULES_BODY.contains("`yaadgaar install`"));
    assert!(!RULES_BODY.contains("`yadgar install`"));
}

#[test]
fn the_reference_goes_first_and_the_rest_survives_byte_for_byte() {
    let dir = crate::install::tests::scratch("rules-reference");
    let path = dir.join("CLAUDE.md");
    std::fs::write(&path, "# Mine\r\n\r\nprose with no trailing newline").unwrap();
    assert!(ensure_reference(&path, "@/opt/yadgar-rules.md").unwrap());
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        "@/opt/yadgar-rules.md\n# Mine\r\n\r\nprose with no trailing newline"
    );
}

#[test]
fn a_second_install_does_not_rewrite_the_file() {
    // The failure this prevents: an install that appends its line again, or
    // touches a file it does not own on every run.
    let dir = crate::install::tests::scratch("rules-idempotent");
    let path = dir.join("CLAUDE.md");
    std::fs::write(&path, "existing\n").unwrap();
    assert!(ensure_reference(&path, "@/opt/rules.md").unwrap());
    assert!(!ensure_reference(&path, "@/opt/rules.md").unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "@/opt/rules.md\nexisting\n"
    );
}

/// A second install must not TOUCH `CLAUDE.md`, not merely leave it equal.
///
/// `#[cfg(unix)]` for the reason `refusals.rs` states the rule for: this
/// needs an inode, which Windows has no equivalent of. The inode is the
/// discriminator rather than the mtime because it cannot flake on a clock
/// or on a filesystem's timestamp granularity — `write_atomic_text` renames
/// a fresh temp file over the target, so a rewrite changes the inode while
/// leaving every byte the same.
///
/// That is exactly why `installing_twice_is_byte_identical` cannot see
/// this: it compares BYTES, and the property here is that a file yadgar
/// does not own is not written to at all. Deleting the
/// `if desired == existing { return Ok(false) }` early return left the
/// suite green.
#[cfg(unix)]
#[test]
fn a_second_install_does_not_touch_the_file_it_does_not_own() {
    use std::os::unix::fs::MetadataExt;
    let dir = crate::install::tests::scratch("rules-untouched");
    let path = dir.join("CLAUDE.md");
    std::fs::write(&path, "# my own instructions\n").unwrap();

    assert!(ensure_reference(&path, "@/opt/rules.md").unwrap());
    let first = std::fs::metadata(&path).unwrap().ino();

    assert!(!ensure_reference(&path, "@/opt/rules.md").unwrap());

    assert_eq!(
        std::fs::metadata(&path).unwrap().ino(),
        first,
        "a second install rewrote a file it does not own — the bytes are \
         the same, and the file is not"
    );
}

#[test]
fn a_file_left_holding_only_blank_lines_is_removed_too() {
    // The residue this module set out to remove, in its nearest neighbour
    // case. A `CLAUDE.md` created by install and holding the reference line
    // plus one blank line came out of an uninstall as a one-byte file
    // holding `"\n"` — the emptied file D76 says must not be left behind,
    // one newline short of the case that was fixed.
    //
    // Whitespace is nothing in the sense this decision needs: there is no
    // prose in it to lose. ONE WORD of somebody's writing and the file is
    // written back instead, which the second half asserts.
    let dir = crate::install::tests::scratch("rules-blank-residue");

    let residue = dir.join("CLAUDE.md");
    std::fs::write(&residue, "@/opt/rules.md\n\n").unwrap();
    assert!(remove_reference(&residue, "@/opt/rules.md").unwrap());
    assert!(
        !residue.exists(),
        "a file holding one newline was left behind: {:?}",
        std::fs::read_to_string(&residue)
    );

    let theirs = dir.join("theirs.md");
    std::fs::write(&theirs, "@/opt/rules.md\n\nmine\n").unwrap();
    assert!(remove_reference(&theirs, "@/opt/rules.md").unwrap());
    assert_eq!(
        std::fs::read_to_string(&theirs).unwrap(),
        "\nmine\n",
        "somebody's own prose was deleted with the reference line"
    );
}

/// Pins `read` itself, not the pre-flight check that also catches this.
///
/// `install` refuses an unreadable `CLAUDE.md` twice over: once in
/// `check_reference_target`, before anything is written, and once here.
/// The end-to-end test can only ever see the first of them, so removing
/// this one — going back to `unwrap_or_default()` — was invisible through
/// the public path. Two independent defenses need two independent tests,
/// or one of them is decoration.
#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_error_rather_than_an_empty_one() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::install::tests::scratch("rules-unreadable");
    let path = dir.join("CLAUDE.md");
    let theirs = "# my own instructions\n";
    std::fs::write(&path, theirs).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o200)).unwrap();
    if std::fs::read_to_string(&path).is_ok() {
        // Root, or a filesystem that ignores the mode: nothing to test.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }

    let outcome = ensure_reference(&path, "@/opt/yadgar-rules.md");

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(outcome.is_err(), "an unreadable file was treated as empty");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        theirs,
        "the person's instructions were overwritten"
    );
}

#[test]
fn a_reference_further_down_is_left_where_it_is_not_duplicated() {
    // `verify` accepts the line anywhere, and so does install: moving it
    // to the top rewrote a file this client does not own, against where
    // the person (or nix) chose to put it.
    let dir = crate::install::tests::scratch("rules-move");
    let path = dir.join("CLAUDE.md");
    std::fs::write(&path, "first\n@/opt/rules.md\nlast\n").unwrap();
    assert!(!ensure_reference(&path, "@/opt/rules.md").unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "first\n@/opt/rules.md\nlast\n"
    );
}

#[test]
fn the_rules_name_the_server_key_and_its_tool_prefix() {
    // Two servers on one machine: `yadgar` (the memory engine) and
    // `yaadgaar` (this client). Rules that say only "Yadgar" leave the
    // model to guess which server's tools they mean.
    assert!(RULES_BODY.contains("`yaadgaar`"), "server key not named");
    assert!(
        RULES_BODY.contains("`mcp__yaadgaar__"),
        "tool prefix not named"
    );
}

#[test]
fn the_rules_name_all_three_task_systems() {
    // Claude Code's own todo tools, the memory engine's task tools, and
    // this client's — all live in one session on a machine that runs both
    // servers. The engine's tools REQUIRE `project`; this client's take
    // none. Rules that name only one system tell the model the wrong
    // thing about the other two.
    for name in [
        "`TaskCreate`",
        "`TaskList`",
        "`mcp__yadgar__task_*`",
        "`mcp__yaadgaar__*`",
    ] {
        assert!(RULES_BODY.contains(name), "the rules never name {name}");
    }
    let engine = RULES_BODY
        .split("`mcp__yadgar__task_*`")
        .nth(1)
        .expect("engine tools named");
    let engine_paragraph = engine.split("\n\n").next().unwrap();
    // `project_id` is the engine's required argument; `project` is only an
    // optional override there.
    assert!(
        engine_paragraph.contains("`project_id`"),
        "the rules do not say the engine's task tools require `project_id`: {engine_paragraph}"
    );
    assert!(
        !engine_paragraph.contains("require a `project` argument"),
        "the rules still say the engine requires `project`: {engine_paragraph}"
    );
}

#[test]
fn has_reference_matches_the_exact_line_only() {
    let dir = crate::install::tests::scratch("rules-exact");
    let path = dir.join("CLAUDE.md");
    std::fs::write(
        &path,
        "<!-- @/opt/rules.md -->\n# @/opt/rules.md\n@/opt/rules.md.bak\n",
    )
    .unwrap();
    assert!(!has_reference(&path, "@/opt/rules.md").unwrap());
    std::fs::write(&path, "x\n  @/opt/rules.md  \ny\n").unwrap();
    assert!(has_reference(&path, "@/opt/rules.md").unwrap());
}

#[test]
fn the_rules_body_is_the_same_bytes_whatever_platform_built_the_binary() {
    // Yaadgaar 1498: `include_str!` reads the checkout, and a Windows checkout
    // had CRLF, so the Windows wheel installed a different rules file than the
    // Linux one, and every rule a test matched across a line end went unseen.
    assert_eq!(
        crate::testserver::checkout_eol("src/install/assets/rules.md"),
        "lf"
    );
    assert!(!RULES_BODY.contains('\r'), "the rules body has a CR");
}

#[test]
fn the_rules_say_to_ask_once_when_no_ledger_is_named_for_deferred_work() {
    // Ledger 1565: both ledgers tell the model to file deferred work, and these
    // rules say "not both" — so with both present and nothing naming one, the
    // model had no rule to pick by. "or a file it imports": the choice usually
    // lives in an `@` import (AGENTS.md), not in CLAUDE.md itself.
    let body = RULES_BODY.replace('\n', " ");
    assert!(
        body.contains(
            "If both ledgers are present and CLAUDE.md, or a file it imports, does not say which to use for deferred work, ask the person once."
        ),
        "no ask-once rule for deferred work"
    );
    // An unattended run has nobody to ask.
    assert!(
        body.contains(
            "If you cannot ask (unattended run), follow whichever loaded instructions name a ledger."
        ),
        "no fallback for an unattended run"
    );
}

/// The rules with every run of whitespace folded to one space, so a needle
/// does not depend on where a line wraps or how a bullet indents.
fn folded() -> String {
    RULES_BODY.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_rules_teach_edit_task_patch_mode() {
    // Ledger 418: gateway 0.15.2 and task 0.8.6 serve `edit_task` patch mode
    // and the reason tokens. An agent that never reads this resends a whole
    // body for a one-line change, or puts `expect_new_sha256` at top level,
    // where the gateway refuses it.
    let body = folded();
    for needle in [
        "`patch: {old, new, expect_count}`",
        "at most 64 KiB",
        "at most 1 MiB",
        "`patch.expect_new_sha256`",
        "inside `patch`",
        "refused at top level",
        "`expect_body_sha256` is the hash of the body before the edit",
        "`VERSION_MISMATCH`",
        "`PATCH_COUNT_MISMATCH`",
        "`PATCH_RESULT_TOO_LARGE`",
        "`BODY_SHA256_MISMATCH`",
        "`PATCH_NEW_SHA256_MISMATCH`",
        "`transition_task` can also return `VERSION_MISMATCH`",
        "`unspecified` means the prior status is unknown",
        "This file describes the task, project, memory, wiki, block and agent-prompt tools of gateway version 0.23.2, the adr tools of gateway version 0.24.10, and the `project_id` on task answers of gateway version 0.24.29.",
        "The wiki and adr tools are optional",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
    for old in [
        "gateway version 0.12.27",
        "gateway version 0.15.2",
        "gateway version 0.16.41",
        "gateway version 0.17.0",
        "gateway version 0.19.0",
        "gateway version 0.23.0",
    ] {
        assert!(!body.contains(old), "the rules still describe {old}");
    }
}

#[test]
fn the_rules_teach_the_project_map_and_project_create() {
    // ADR-1784 R5/R6: the resolution order the client really uses, and the
    // one command that makes a project, which no agent runs on its own.
    let body = folded();
    let order = [
        "the first `.yadgar/project-id` file found walking up",
        "the repository's `origin` remote, as `<owner>/<repo>`",
        "the local map that `yaadgaar project create` writes",
    ];
    let at: Vec<usize> = order
        .iter()
        .map(|n| {
            body.find(n)
                .unwrap_or_else(|| panic!("the rules never say: {n}"))
        })
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "out of order: {at:?}");
    for needle in [
        "creates the caller's own project",
        "`local/<folder name>`",
        "never created automatically",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
    assert!(
        !body.contains("`create_project`"),
        "the rules still name the removed `create_project` tool"
    );
}

#[test]
fn the_rules_say_every_task_answer_names_its_project() {
    // Yaadgaar #687 (option A, gateway#352): every task answer carries
    // `project_id`, so an agent confirms its project from the answer and
    // keeps no copy of the client's derive rule.
    let body = folded();
    for needle in [
        "Every task answer carries `project_id`, the name of a project.",
        "In a `read_task` answer it is the project the task is in.",
        "In a `find_tasks` answer it is the project listed, once per answer.",
        "answer it is the project written to.",
        "Read it to confirm which project a call used.",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_do_not_promise_a_retry_key_on_edit_or_transition() {
    // `edit_task` and `transition_task` take no idempotency key; only
    // `create_task` does. The gateway mints a fresh key per call, so a retry
    // is a new request, never a replay.
    let body = folded();
    assert!(
        body.contains("`edit_task` and `transition_task` take no idempotency key"),
        "the rules do not say edit and transition take no key"
    );
    assert!(
        body.contains("a retry is a new request, not a replay"),
        "the rules do not say a retry is a new request"
    );
}

#[test]
fn the_rules_name_each_memory_tool_once() {
    // Memory stage M7: each memory tool is named once, in backticks.
    let spans = backticked(RULES_BODY);
    // `create_memory` is named twice: in the capture-routing list and in the
    // queued-writes paragraph (queue QU9).
    for (tool, want) in [
        ("create_memory", 2),
        ("read_memory", 1),
        ("find_memories", 1),
        ("edit_memory", 1),
        ("remove_memory", 1),
    ] {
        let n = spans.iter().filter(|s| **s == tool).count();
        assert_eq!(
            n, want,
            "`{tool}` appears {n} times in backticks, not {want}"
        );
    }
}

#[test]
fn the_rules_say_create_memory_answers_queued_with_a_job_id_and_its_key() {
    // Queue QU9: the gateway's queued create answers
    // `{"queued":true,"job_id","idempotency_key"}` and assigns no id yet.
    let body = folded();
    for needle in [
        "`create_memory` stores nothing before it answers",
        "`{\"queued\":true,\"job_id\",\"idempotency_key\"}`",
        "the job id and the key the write was queued under",
        "The memory has no id yet",
        "A gateway with no queue stores the memory first and answers with its id",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_a_failed_queued_write_arrives_as_a_notice_item() {
    // Queue QU9: the notice's text item and `_meta` array, field for field as
    // the gateway attaches them (`http::call::notices`).
    let body = folded();
    for needle in [
        "a `notice` item on a later tool answer in the same project",
        "Each notice is one text item appended to `content`, at most five per answer; a project-resolution note can follow them",
        "notice <reason>: <summary> (key <key>) \u{2014} <detail>",
        "`_meta[\"io.yadgarhq/notices\"]`",
        "`id`, `reason`, `summary`, `detail`, `idempotency_key`, `stage`, `collapsed_count`",
        "`collapsed_count` and, when the module names a record, `target_urn`",
        "`collapsed_count` is the number of refusals the notice stands for. Above 1, the notice names only the first write's key; the other folded writes are not named",
        "The `idempotency_key` of a notice is the key of the write it names",
        "`GAVE_UP`",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_a_notice_is_shown_once_and_may_be_from_another_session() {
    // ADR-1701 QQ4: delivered at most once. ADR-1703 QQ10: the install is the
    // notice instance.
    let body = folded();
    for needle in [
        "A notice is shown once and is not repeated",
        "Act on it in the turn it appears",
        "another session of this install made, or, after a short window, any session of yours in this project",
        "do not assume the write was yours",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_to_act_on_a_notice_and_not_to_resubmit_under_the_same_key() {
    let body = folded();
    for needle in [
        "For a notice whose `reason` is `GAVE_UP`, send the same arguments again under the same key: if an earlier attempt was applied, the write replays and nothing is stored twice",
        "For any other `reason`, nothing was stored: fix the content and create it again under a new key; if you cannot fix it, tell the person",
        "A `DIFFERENT_REQUEST` refusal means a different payload holds the key until its claim expires, so use a new key for the new request",
        "If the notice or answer names a `target_urn`, read the target by it",
        "Use the same key also to repeat a write whose answer you did not receive",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_do_not_say_a_queued_create_returns_a_tag_status() {
    // Queue QU9 supersedes the memory M7 criterion for `create_memory` (QQ3
    // (c)): a queued create answers no tag status. An edit still does.
    let body = folded();
    assert!(
        body.contains("A queued create answers no tag status"),
        "the rules do not say a queued create answers no tag status"
    );
    assert!(
        body.contains("an edit that writes tags answers each tag's status"),
        "the rules do not say an edit answers each tag's status"
    );
    assert!(
        !body.contains("returns a PROPOSED status"),
        "the rules say a write returns a PROPOSED status"
    );
}

#[test]
fn the_rules_name_no_memorize_or_forget_tool() {
    // ADR-1640: `memorize` and `forget` are user words, not tool names.
    let spans = backticked(RULES_BODY);
    for name in ["memorize", "forget", "remember", "record"] {
        assert!(!spans.contains(&name), "the rules name a `{name}` tool");
    }
}

#[test]
fn the_rules_carry_the_capture_routing_text() {
    // ADR-1640: until block B7 delivers the SYSTEM block, these rules say
    // where "memorize", "remember", "record" and "forget" content goes.
    let body = folded();
    for needle in [
        "\"memorize\", \"remember\", \"record\" and \"forget\"",
        "a durable decision goes to the ADR tool create_adr",
        "structure, conventions and how a mechanism works go to the wiki tools",
        "a working fact or gotcha goes to `create_memory`",
        "a reusable dispatch prompt goes to the agent-prompt tools",
        "deferred work goes to `create_task`",
        "forget goes to the matching remove tool",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_a_new_tag_is_proposed_and_personal_memory_is_private() {
    // ADR-1639: a new tag name becomes a PROPOSED tag that administrators
    // see; they never see the memory. ADR-1672: mark personal memories PRIVATE.
    let body = folded();
    for needle in [
        "new tag name on a PRIVATE or TEAM memory becomes a PROPOSED tag that administrators see",
        "never see the memory",
        "Mark personal or preference memories PRIVATE",
        "Pass `visibility: \"private\"` when you create the memory; an edit cannot change it",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_what_find_memories_does_and_what_the_memory_tools_need() {
    // `find_memories` lists, it does not search, and its rows carry no content.
    // `edit_memory` and `remove_memory` need `expect_version`; remove is
    // owner-only and soft. Secret refusals store nothing.
    let body = folded();
    for needle in [
        "`find_memories` lists the memories you can see, oldest first, one page at a time.",
        "It takes only `page_size` and `page_token`.",
        "Rows carry no content: read a memory by id for its content.",
        "`edit_memory` changes a memory. It needs `id` and `expect_version`.",
        "`remove_memory` removes a memory. It needs `id` and `expect_version`.",
        "Only the owner can remove a memory, and the removal is soft.",
        "`SECRET_DETECTED`",
        "`SECRET_SCAN_INCOMPLETE`",
        "Nothing is stored.",
        "Do not resend the same call.",
        "The memory edit and remove tools return it too.",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
    assert!(!body.contains("`find_memories` searches"));
}

#[test]
fn every_backticked_tool_shaped_name_is_a_served_tool() {
    // Any span that starts with a tool verb must be served, whatever words it
    // holds: `create_adr`, `save_agent_prompt` and `search_memories` are not.
    for span in backticked(RULES_BODY) {
        let verb = [
            "create",
            "read",
            "find",
            "edit",
            "remove",
            "list",
            "transition",
            "save",
            "search",
            "get",
            "update",
            "delete",
            "add",
        ]
        .iter()
        .any(|v| span.starts_with(&format!("{v}_")));
        if verb {
            assert!(
                GATEWAY_TOOLS.contains(&span),
                "the rules name `{span}`, which the gateway does not serve"
            );
        }
    }
}

#[test]
fn the_rules_name_each_block_tool_once() {
    // Block stage B7: each block tool is named once, in backticks, in
    // gateway B6's `SERVED` order.
    let spans = backticked(RULES_BODY);
    for tool in [
        "create_block",
        "read_blocks",
        "find_blocks",
        "edit_block",
        "remove_block",
    ] {
        let n = spans.iter().filter(|s| **s == tool).count();
        assert_eq!(n, 1, "`{tool}` appears {n} times in backticks, not once");
    }
}

#[test]
fn the_rules_say_how_blocks_reach_a_session_and_how_they_change() {
    // Block stage B7 (ADR-1687 to ADR-1693): injected at every session start,
    // bounded by its byte cap, refused rather than truncated, whole-replace
    // edits, `find_blocks` across projects with the shadowed ones marked, and
    // a cut session-start section that names `read_blocks`.
    let body = folded();
    for needle in [
        "is injected at the start of every session",
        "at most its byte cap",
        "is refused, not truncated",
        "replaces the whole content",
        "`find_blocks` lists your own blocks in every project and marks the shadowed ones",
        "(cut at 2,000 bytes; call read_blocks for every block)",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_create_wiki_page_answers_queued_with_a_job_id_its_key_and_warnings() {
    // Queue QU13: gateway QU12 queues `create_wiki_page` (SubmitWikiPage) and
    // answers `{"queued":true,"job_id","idempotency_key"}` plus any
    // `warnings`. The name is written WITHOUT backticks: the served-name
    // tests refuse a backticked wiki tool the gateway list does not carry
    // yet (W7, yaadgaar 787, is not a gate under ADR-1804).
    let body = folded();
    for needle in [
        "the page create tool always queues",
        "answers `{\"queued\":true,\"job_id\",\"idempotency_key\"}`, as a queued memory create does, and adds `warnings` when the module sends any, such as for a page over 65,536 bytes",
        "The page has no id or version yet",
        "On a gateway with a queue, a failed queued page create arrives later as a `notice`, as a memory create's does",
        "The same-key rule above covers a queued page create too",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_name_create_wiki_page_once_and_never_in_backticks() {
    // QU13 and W7: the create tool is named once, in backticks, in the wiki
    // tool list; the queued-writes paragraph says "the page create".
    let spans = backticked(RULES_BODY);
    let n = spans.iter().filter(|s| **s == "create_wiki_page").count();
    assert_eq!(n, 1, "`create_wiki_page` appears {n} times in backticks");
    let n = RULES_BODY.matches("create_wiki_page").count();
    assert_eq!(n, 1, "create_wiki_page appears {n} times, not 1");
}

#[test]
fn the_wiki_paragraph_never_promises_a_page_id_or_version() {
    // QU13 criterion 2: a queued page create has no id or version to return.
    // The guard reads the whole paragraph, not only sentences that name the
    // tool, so a later sentence cannot promise one.
    let body = folded();
    let start = body
        .find("Where the gateway offers the wiki")
        .expect("wiki paragraph");
    let end = start
        + body[start..]
            .find("A queued write that the module refuses")
            .expect("end of the wiki paragraph");
    for sentence in body[start..end].split(". ") {
        let s = sentence.to_lowercase();
        if s.contains("no id or version") {
            continue;
        }
        let verb = ["returns", "answers with", "gives"]
            .iter()
            .any(|v| s.contains(v));
        let object = [
            "page id",
            "page's id",
            "its id",
            "id and version",
            "and version",
        ]
        .iter()
        .any(|o| s.contains(o));
        assert!(
            !(verb && object),
            "the wiki paragraph promises an id or version: {sentence}"
        );
    }
}

const AGENT_PROMPT_TOOLS: [&str; 7] = [
    "create_agent_prompt",
    "read_agent_prompt",
    "find_agent_prompts",
    "find_agent_prompt_versions",
    "edit_agent_prompt",
    "remove_agent_prompt",
    "compose_agent_prelude",
];

#[test]
fn the_rules_name_each_agent_prompt_tool_once_in_served_order() {
    // Agent-prompt stage AP7: one name per tool, in backticks, in gateway
    // AP6's `SERVED` order.
    let spans = backticked(RULES_BODY);
    let mut last = 0;
    for tool in AGENT_PROMPT_TOOLS {
        let n = spans.iter().filter(|s| **s == tool).count();
        assert_eq!(n, 1, "`{tool}` appears {n} times in backticks, not once");
        let at = RULES_BODY.find(&format!("`{tool}`")).unwrap();
        assert!(at >= last, "`{tool}` is out of served order");
        last = at;
    }
}

#[test]
fn the_agent_prompt_names_join_the_fixture_after_the_base_names() {
    assert_eq!(GATEWAY_TOOLS.len(), 35);
    assert_eq!(&GATEWAY_TOOLS[16..23], &AGENT_PROMPT_TOOLS[..]);
}

#[test]
fn the_rules_never_name_agent_dispatch_prelude() {
    // ADR-1684: the engine's tool is not carried over and has no alias.
    assert!(!RULES_BODY.contains("agent_dispatch_prelude"));
}

#[test]
fn the_rules_say_the_agent_prompt_tools_are_optional() {
    // ADR-1851 step 1: a gateway with no agent-prompt upstream lists none of
    // the seven, and a call is the unknown-tool error.
    let body = folded();
    for needle in [
        "The seven agent-prompt tools are optional",
        "a gateway with no agent-prompt service does not list them",
        "a call of one is the unknown-tool error",
        "Use them only when `tools/list` shows them",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_how_to_read_the_composed_prelude() {
    // AP6 note: the prelude is `content[0]` byte for byte; later text items
    // are notices or the project-claim resolution note.
    let body = folded();
    for needle in [
        "returns the whole pattern: the contract, the disciplines the pattern composes, then the pattern",
        "The prelude is the first text item, `content[0]`, or `structuredContent.text`",
        "Never join all the text items",
        "Later text items can be notices or a project-claim resolution note",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_an_unknown_pattern_is_an_error_never_a_licence() {
    let body = folded();
    for needle in [
        "UNRESOLVED_NAME",
        "UNRESOLVED_DISCIPLINE",
        "AMBIGUOUS_LEVEL",
        "SEEDED_READ_ONLY",
        "An unknown pattern is an error, never a licence for a bespoke prompt",
        "do not write a dispatch prompt of your own in its place",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_which_prompt_a_read_by_name_returns() {
    // ADR-1618.
    let body = folded();
    for needle in [
        "a read by name returns the first prompt of that kind, of the system, org, team and the user's own, that holds the name",
        "a pattern when you give no `kind`",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_who_writes_each_level_and_what_shadowed_means() {
    // ADR-1618.
    let body = folded();
    for needle in [
        "Only user-level prompts are written through these tools",
        "System prompts change only with a new chart version",
        "Org and team prompts change only through the organisation's Argo CD values",
        "A user prompt whose name a system, org or team prompt holds is listed as shadowed and is never used",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_agent_prompt_section_does_not_name_create_memory() {
    // Counts only inside the section the name says: it starts at its heading
    // and ends at the capture-routing heading.
    let start = RULES_BODY.find("**The agent-prompt tools.**").unwrap();
    let end = RULES_BODY.find("**Capture routing.**").unwrap();
    assert!(start < end);
    assert!(!RULES_BODY[start..end].contains("create_memory"));
}

#[test]
fn the_rules_pin_the_agent_prompt_tool_details() {
    // Review of AP7: each needle kills a one-line mutation of the text.
    let body = folded();
    for needle in [
        "past versions of one prompt by `id`, newest first",
        "`content` replaces the whole content",
        "With or without a `kind`, a read by name returns the first prompt of that kind, of the system, org, team and the user's own, that holds the name",
        "`shadowed`: true on a user prompt whose name a system or org prompt, or a prompt of one of your teams, holds",
        "A seeded prompt cannot be edited or removed. The refusal can start with `SEEDED_READ_ONLY:`, or it can be a plain refusal",
        "the refusal can start with `VERSION_MISMATCH:`",
        "The compose tool cannot choose a team: after `AMBIGUOUS_LEVEL:` from it, tell the person",
        "Today the tools are task tools, one project tool, memory tools, wiki tools, block tools, agent-prompt tools and adr tools",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

const WIKI_TOOLS: [&str; 6] = [
    "create_wiki_page",
    "read_wiki_page",
    "find_wiki_pages",
    "find_wiki_page_versions",
    "edit_wiki_page",
    "remove_wiki_page",
];

#[test]
fn the_wiki_names_join_the_fixture_after_the_agent_prompt_names() {
    assert_eq!(GATEWAY_TOOLS.len(), 35);
    assert_eq!(&GATEWAY_TOOLS[23..29], &WIKI_TOOLS[..]);
}

#[test]
fn the_rules_name_each_wiki_tool_once_in_served_order() {
    // Wiki stage W7: one name per tool, in backticks, in gateway W6's
    // `SERVED` order.
    let spans = backticked(RULES_BODY);
    let mut last = 0;
    for tool in WIKI_TOOLS {
        let n = spans.iter().filter(|s| **s == tool).count();
        assert_eq!(n, 1, "`{tool}` appears {n} times in backticks, not once");
        let at = RULES_BODY.find(&format!("`{tool}`")).unwrap();
        assert!(at >= last, "`{tool}` is out of served order");
        last = at;
    }
}

#[test]
fn the_rules_teach_the_wiki_edit_and_read_contract() {
    let body = folded();
    for needle in [
        "`edit_wiki_page` changes a wiki page. It needs `id` and `expect_version`.",
        "`patch` is a literal replace of every occurrence of `old` by `new`",
        "refused unless `old` occurs exactly `expect_count` times",
        "A read returns the whole body of a page",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_which_wiki_write_answers_a_tag_status() {
    let body = folded();
    for needle in [
        "A wiki edit that writes tags resolves each tag and answers its status",
        "an unknown tag comes back PROPOSED",
        "The queued page create answers no tag status",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_who_reads_a_new_wiki_page_and_refuse_secrets() {
    // ADR-1672.
    let body = folded();
    for needle in [
        "In a project of an organisation, a new wiki page is readable by every team with access to the project unless you pass `visibility: \"private\"`",
        "In any other project it is PRIVATE.",
        "Mark personal or preference wiki pages PRIVATE.",
        "A wiki write that carries a secret is refused with `SECRET_DETECTED`",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_recall_name_joins_the_fixture_last() {
    // Recall stage R6: every name the fixture held at the base, then `recall`.
    assert_eq!(GATEWAY_TOOLS.len(), 35);
    assert_eq!(GATEWAY_TOOLS[34], "recall");
}

#[test]
fn the_rules_name_recall_once_in_backticks() {
    let n = backticked(RULES_BODY)
        .iter()
        .filter(|s| **s == "recall")
        .count();
    assert_eq!(n, 1, "`recall` appears {n} times in backticks, not once");
}

#[test]
fn the_rules_say_a_handle_expands_a_recall_answer() {
    let body = folded();
    for needle in [
        "A `handle` from a recall answer expands it:",
        "call recall again with that `handle` and no `query`",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_recall_returns_ranked_passages_and_what_degraded_means() {
    let body = folded();
    for needle in [
        "`recall` returns ranked passages",
        "`degraded` names a provider that did not answer",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_recall_is_optional() {
    let needle = "Recall is optional, and gateway version 0.24.34 is the first to serve it: a gateway with no recall module does not list it, and a call of it is the unknown-tool error. Use it only when `tools/list` shows it.";
    assert!(folded().contains(needle), "the rules never say: {needle}");
}

#[test]
fn the_rules_say_read_wiki_page_takes_an_anchor() {
    let needle = "Give `anchor` from a search hit, with `id`, to read only that section of the current version; not with `version` or `ids`. Gateway version 0.24.35 is the first to serve `anchor`.";
    assert!(folded().contains(needle), "the rules never say: {needle}");
}

const ADR_TOOLS: [&str; 5] = [
    "create_adr",
    "read_adr",
    "find_adrs",
    "edit_adr",
    "transition_adr",
];

#[test]
fn the_adr_names_join_the_fixture_after_the_wiki_names() {
    // Adr stage S8: every name the fixture held at the base, then the five.
    assert_eq!(GATEWAY_TOOLS.len(), 35);
    assert_eq!(&GATEWAY_TOOLS[29..34], &ADR_TOOLS[..]);
}

#[test]
fn the_rules_name_each_adr_tool_once_in_served_order() {
    // Adr stage S8: one name per tool, in backticks, in gateway S7's
    // `SERVED` order.
    let spans = backticked(RULES_BODY);
    let mut last = 0;
    for tool in ADR_TOOLS {
        let n = spans.iter().filter(|s| **s == tool).count();
        assert_eq!(n, 1, "`{tool}` appears {n} times in backticks, not once");
        let at = RULES_BODY.find(&format!("`{tool}`")).unwrap();
        assert!(at >= last, "`{tool}` is out of served order");
        last = at;
    }
}

#[test]
fn the_rules_keep_adr_add_as_the_write_path_until_the_cutover() {
    // ADR-1651: "Every agent session must switch to create_adr at the same
    // moment, through the rules update." Until X3 step 4 (yaadgaar #751)
    // flips this text, the adr tools refuse every create and the engine's
    // `adr_add` stays the write path for ADRs.
    let body = folded();
    for needle in [
        "The adr tools refuse every create until the estate cutover.",
        "Until then, the memory engine's `adr_add` stays the write path for ADRs",
        "a durable decision goes to the ADR tool create_adr after the estate cutover, and to the memory engine's `adr_add` until then;",
    ] {
        assert!(body.contains(needle), "the rules never say: {needle}");
    }
}

#[test]
fn the_rules_say_the_adr_tools_are_optional() {
    let needle = "The five adr tools are optional: a gateway with no adr module does not list them, and a call of one is the unknown-tool error. Use them only when `tools/list` shows them.";
    assert!(folded().contains(needle), "the rules never say: {needle}");
}

#[test]
fn the_rules_define_the_yask_trigger_word() {
    // ADR-1730: `yask` is a word for the USER to type. A message that starts
    // with it is a question to answer from yadgar. The gateway serves no ask
    // tool, so the rule names it in words, never in backticks (the rules' own
    // convention for a tool not yet served). Recall is served since recall
    // R6, but its one backticked name sits in its own section. The rule names
    // ask first and recall as the fallback.
    let rule = RULES_BODY
        .split("\n\n")
        .find(|para| para.contains("`yask`"))
        .expect("the rules never define the `yask` trigger word");
    let flat = rule.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("starts with `yask`"), "{flat}");
    let ask = flat.find("ask tool").expect("the rule never names ask");
    let recall = flat.find("recall").expect("the rule never names recall");
    assert!(ask < recall, "ask must come before the recall fallback");
    assert!(flat.contains("when the gateway offers it"), "{flat}");
    assert!(
        flat.contains("cite"),
        "the rule must require citing sources"
    );
    // `yask` is never a tool name; `ask` is not served, so it stays out of
    // backticks. `recall` is served since recall R6 and is named once in
    // backticks, in its own section, not in this rule.
    let spans = backticked(RULES_BODY);
    assert!(!spans.contains(&"ask"));
    assert!(!rule.contains("`recall`"), "{rule}");
}

/// The arguments each tool needs, as the gateway's `inputSchema` says. A TEST
/// FIXTURE like `GATEWAY_TOOLS`. Yaadgaar 710: a deferred tool has no schema in
/// the prompt, so the agent builds its first call from the rules prose alone,
/// and a missing name (`to` on `transition_task`) is guessed wrong.
///
/// Source: `yadgarhq/gateway` `src/tools/` at `9b275e7`. Each entry lists the
/// schema's `required` names, and BOTH names of an `id`-or-`number` (or
/// `id`-or-`ids`, `id`-or-`name`) pair, because the schema marks neither as
/// required and the call fails when neither is sent.
/// - task: `task.rs:113` (transition `to`, `expect_version`), `change.rs:399`
///   (edit `expect_version`), `create.rs:175` (`title`), `task.rs:49-50` (read).
/// - memory: `memory/schema.rs:166` (`content`), `:221`, `:234` (`id`,
///   `expect_version`); `:175-176` (read `id` or `ids`).
/// - block: `block/schema.rs:91` (`name`, `content`), `:124`, `:133`.
/// - agent prompt: `agent_prompt/schema.rs:130` (create), `:200` (`pattern`),
///   the `object(.., &["id", ..])` calls for versions, edit and remove, and
///   read's `id` or `name`.
/// - wiki: `wiki/schema.rs:168` (`title`, `content`), `:213`, `:261`, `:270`;
///   read's `id` or `ids` at `:173-190`.
/// - adr: `adr/schema.rs:144` (the eight create names), `:93-104` (`id` or
///   `number`), `:190` (edit), `:202` (transition `to`, `expect_version`).
const REQUIRED_ARGS: [(&str, &[&str]); 30] = [
    ("create_task", &["title"]),
    ("read_task", &["id", "number"]),
    ("edit_task", &["id", "number", "expect_version"]),
    ("transition_task", &["id", "number", "expect_version", "to"]),
    ("create_memory", &["content"]),
    ("read_memory", &["id", "ids"]),
    ("edit_memory", &["id", "expect_version"]),
    ("remove_memory", &["id", "expect_version"]),
    ("create_block", &["name", "content"]),
    ("edit_block", &["id", "expect_version"]),
    ("remove_block", &["id", "expect_version"]),
    (
        "create_agent_prompt",
        &["kind", "name", "purpose", "content"],
    ),
    ("read_agent_prompt", &["id", "name"]),
    ("find_agent_prompt_versions", &["id"]),
    ("edit_agent_prompt", &["id", "expect_version"]),
    ("remove_agent_prompt", &["id", "expect_version"]),
    ("compose_agent_prelude", &["pattern"]),
    ("create_wiki_page", &["title", "content"]),
    ("read_wiki_page", &["id", "ids"]),
    ("find_wiki_page_versions", &["id"]),
    ("edit_wiki_page", &["id", "expect_version"]),
    ("remove_wiki_page", &["id", "expect_version"]),
    (
        "create_adr",
        &[
            "title",
            "status",
            "decided_on",
            "context",
            "decision",
            "rationale",
            "consequences",
            "revisit_trigger",
        ],
    ),
    ("read_adr", &["id", "number"]),
    ("edit_adr", &["id", "number", "expect_version"]),
    ("transition_adr", &["id", "number", "expect_version", "to"]),
    ("recall", &["query", "handle"]),
    ("find_tasks", &[]),
    ("find_memories", &[]),
    ("list_projects", &[]),
];

/// The rules split into units: a blank line or a line that starts a `- `
/// bullet opens a new unit. A name and its argument must sit in one unit.
fn units() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut fresh = true;
    for line in RULES_BODY.lines() {
        if line.trim().is_empty() {
            fresh = true;
            continue;
        }
        if fresh || line.starts_with("- ") {
            out.push(String::new());
        }
        fresh = false;
        let last = out.last_mut().expect("a unit is open");
        last.push_str(line);
        last.push(' ');
    }
    out
}

#[test]
fn the_rules_name_the_required_arguments_of_every_tool_they_describe() {
    let units = units();
    for (tool, args) in REQUIRED_ARGS {
        for arg in args {
            let needle = format!("`{arg}`");
            assert!(
                units
                    .iter()
                    .any(|u| u.contains(tool) && u.contains(&needle)),
                "no unit names `{tool}` together with its argument `{arg}`"
            );
        }
    }
}

#[test]
fn the_required_argument_fixture_names_only_served_tools() {
    for (tool, _) in REQUIRED_ARGS {
        assert!(GATEWAY_TOOLS.contains(&tool), "{tool} is not served");
    }
}

#[test]
fn the_rules_list_every_status_transition_task_accepts() {
    let flat = folded();
    let at = flat.find("`transition_task` moves").expect("no bullet");
    let bullet = &flat[at..at + 400];
    for status in ["open", "in_progress", "blocked", "done", "dropped"] {
        assert!(bullet.contains(&format!("`{status}`")), "{bullet}");
    }
}
