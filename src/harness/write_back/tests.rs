use super::*;

use serde_json::json;

use crate::harness::record::{self, Desired};

fn desired(status: &str) -> Desired {
    Desired {
        urn: "yadgar:task:a".into(),
        number: 7,
        title: "Cut over".into(),
        status: status.into(),
        version: 3,
    }
}

fn entry(status: &str) -> Entry {
    let d = desired(status);
    Entry {
        harness_id: 4,
        number: d.number,
        version: d.version,
        status: d.status.clone(),
        title: d.title.clone(),
        written: record::record(4, &d),
    }
}

fn apply(status: &str, input: Value) -> Change {
    let e = entry(status);
    match decide(&e, &e.written, &input) {
        Verdict::Apply(c) => c,
        Verdict::Refuse(r) => panic!("refused: {r}"),
    }
}

fn refuse(input: Value) -> String {
    let e = entry("open");
    match decide(&e, &e.written, &input) {
        Verdict::Refuse(r) => r,
        Verdict::Apply(c) => panic!("allowed: {c:?}"),
    }
}

#[test]
fn a_subject_edit_sends_the_title_with_the_mirror_prefix_stripped() {
    let c = apply(
        "open",
        json!({"taskId": "4", "subject": "#7 Cut over at noon"}),
    );
    assert_eq!(c.title.as_deref(), Some("Cut over at noon"));
    assert_eq!(c.to, None);
    assert_eq!(c.expected["subject"], "#7 Cut over at noon");
    let c = apply(
        "blocked",
        json!({"taskId": "4", "subject": "#7 [blocked] New"}),
    );
    assert_eq!(c.title.as_deref(), Some("New"));
    let c = apply("open", json!({"taskId": "4", "subject": "  bare title "}));
    assert_eq!(c.title.as_deref(), Some("bare title"));
}

#[test]
fn only_this_tasks_own_number_is_stripped() {
    assert_eq!(strip("#5 keep me", 7), "#5 keep me");
    assert_eq!(strip("#7 #5 keep me", 7), "#5 keep me");
}

#[test]
fn the_subject_as_written_sends_nothing_even_when_it_is_cut() {
    let mut d = desired("open");
    d.title = "x".repeat(200);
    let e = Entry {
        title: d.title.clone(),
        written: record::record(4, &d),
        ..entry("open")
    };
    let subject = e.written["subject"].as_str().unwrap().to_string();
    let Verdict::Apply(c) = decide(&e, &e.written, &json!({"taskId": "4", "subject": subject}))
    else {
        panic!("refused the subject it wrote itself");
    };
    assert_eq!(c.title, None);
    // And a stripped title equal to the one last seen sends nothing either.
    let c = apply("open", json!({"taskId": "4", "subject": "Cut over"}));
    assert_eq!(c.title, None);
}

#[test]
fn an_edit_of_a_subject_that_shows_the_title_only_in_part_is_refused() {
    // A 125-character title is cut at 120 in the subject; a title with a line
    // break shows it escaped. Editing either subject would save the shown
    // text, not the title, and both fit the 128 cap.
    for title in ["y".repeat(125), "two\nlines".to_string()] {
        let mut d = desired("open");
        d.title.clone_from(&title);
        let e = Entry {
            title,
            written: record::record(4, &d),
            ..entry("open")
        };
        let shown = e.written["subject"].as_str().unwrap();
        let edited = format!("{shown} more");
        let Verdict::Refuse(reason) =
            decide(&e, &e.written, &json!({"taskId": "4", "subject": edited}))
        else {
            panic!("allowed an edit of a lossy subject");
        };
        assert!(reason.contains("only in part"), "{reason}");
        assert!(reason.contains("edit_task"), "{reason}");
    }
    assert!(!record::lossy("Cut over"));
    assert!(record::lossy(&"z".repeat(121)));
    assert!(!record::lossy(&"z".repeat(120)));
}

#[test]
fn an_empty_title_and_one_over_128_characters_are_refused_locally() {
    assert!(refuse(json!({"taskId": "4", "subject": "#7 "})).contains("empty title"));
    let long = format!("#7 {}", "é".repeat(129));
    let reason = refuse(json!({"taskId": "4", "subject": long}));
    assert_eq!(reason, too_long(7, 129));
    // 128 CHARACTERS fit, whatever their byte length.
    let c = apply("open", json!({"taskId": "4", "subject": "é".repeat(128)}));
    assert_eq!(c.title.map(|t| t.chars().count()), Some(128));
}

#[test]
fn a_status_change_follows_the_asymmetric_table() {
    for (harness, now, sent) in [
        ("in_progress", "open", Some("in_progress")),
        ("in_progress", "blocked", Some("in_progress")),
        ("in_progress", "in_progress", None),
        ("pending", "in_progress", Some("open")),
        ("pending", "open", None),
        ("pending", "blocked", None),
    ] {
        let c = apply(now, json!({"taskId": "4", "status": harness}));
        assert_eq!(c.to, sent, "{harness} on {now}");
        assert_eq!(c.expected["status"], harness, "{harness} on {now}");
        assert!(!c.complete);
    }
}

#[test]
fn a_completion_sends_nothing_and_leaves_the_expected_status_alone() {
    let c = apply("in_progress", json!({"taskId": "4", "status": "completed"}));
    assert!(c.complete);
    assert_eq!(c.to, None);
    assert_eq!(c.title, None);
    assert_eq!(c.expected["status"], "in_progress");
}

#[test]
fn a_delete_a_description_metadata_or_an_edge_is_refused() {
    assert!(refuse(json!({"taskId": "4", "status": "deleted"})).contains("cannot be deleted"));
    assert!(refuse(json!({"taskId": "4", "description": "mine now"})).contains("edit_task"));
    assert!(refuse(json!({"taskId": "4", "metadata": {"k": 1}})).contains("metadata"));
    assert!(refuse(json!({"taskId": "4", "addBlocks": ["9"]})).contains("dependency"));
    assert!(refuse(json!({"taskId": "4", "addBlockedBy": ["9"]})).contains("dependency"));
}

#[test]
fn an_unchanged_description_and_empty_extras_are_allowed() {
    let e = entry("open");
    let input = json!({
        "taskId": "4",
        "description": e.written["description"],
        "metadata": {},
        "addBlocks": [],
        "activeForm": "Cutting over",
        "owner": "me"
    });
    let Verdict::Apply(c) = decide(&e, &e.written, &input) else {
        panic!("refused a call that changes nothing that is carried");
    };
    assert_eq!(c.expected["activeForm"], "Cutting over");
    assert_eq!(c.expected["owner"], "me");
    assert_eq!((c.title, c.to, c.complete), (None, None, false));
}

#[test]
fn a_refusal_never_says_a_file_is_missing() {
    // Claude Code reads exit 2 from TaskCompleted with "No such file or
    // directory" on stderr as a NON-blocking error (hooks reference).
    for input in [
        json!({"taskId": "4", "status": "deleted"}),
        json!({"taskId": "4", "description": "x"}),
        json!({"taskId": "4", "addBlocks": ["1"]}),
        json!({"taskId": "4", "subject": "#7 "}),
    ] {
        assert!(!refuse(input).contains("No such file"));
    }
}

#[test]
fn a_same_status_task_update_sends_nothing_to_yaadgaar() {
    // The no-op the SessionStart line asks for (it makes Claude Code's task
    // panel re-read its list): the harness status a mirrored task already has.
    for (yaadgaar, harness) in [
        ("open", "pending"),
        ("blocked", "pending"),
        ("in_progress", "in_progress"),
    ] {
        let c = apply(yaadgaar, json!({"taskId": "4", "status": harness}));
        assert_eq!(
            (c.title, c.to, c.complete),
            (None, None, false),
            "{yaadgaar}"
        );
    }
    let c = apply("open", json!({"taskId": "4", "activeForm": "Looking"}));
    assert_eq!((c.title, c.to, c.complete), (None, None, false));
}

// ---- AC1: version_mismatch and after_mismatch (yaadgaar #579 item 3) ----

const STALE_URN: &str = "yadgar:task:a";

fn stale_fresh(title: &str, status: &str, version: u64) -> Value {
    json!({
        "id": STALE_URN,
        "number": 7,
        "title": title,
        "status": status,
        "version": version,
    })
}

fn stale_verdict(stale_status: &str, fresh: &Value, tool: &str, args: Value) -> Stale {
    after_mismatch(&entry(stale_status), STALE_URN, fresh, tool, &args)
}

#[test]
fn stale_version_mismatch_true_for_the_leading_token_after_the_tool_prefix() {
    // AC1: the gateway's own VERSION_MISMATCH text on a transition is true.
    assert!(version_mismatch(
        "transition_task: VERSION_MISMATCH: the task was at version 4 when read, not the \
         expect_version 1 this transition names; nothing was written."
    ));
    // AC1: edit_task: VERSION_MISMATCH: x is true.
    assert!(version_mismatch("edit_task: VERSION_MISMATCH: x"));
    // AC1 triangulation: any other tool prefix with the token is true too.
    assert!(version_mismatch("read_task: VERSION_MISMATCH: other"));
}

#[test]
fn stale_version_mismatch_false_for_other_refusals() {
    // AC1: lowercase text is not the token.
    assert!(!version_mismatch(
        "transition_task: version mismatch: expected 3, have 9"
    ));
    // AC1: another reason token with MISMATCH in it is not the token.
    assert!(!version_mismatch(
        "transition_task: PATCH_COUNT_MISMATCH: x"
    ));
    // AC1: the token not leading the text is not the token.
    assert!(!version_mismatch(
        "transition_task: illegal move (VERSION_MISMATCH)"
    ));
    // AC1 triangulation: a later ": " does not count, only the first split.
    assert!(!version_mismatch("edit_task: note: VERSION_MISMATCH: x"));
    // AC1 triangulation: case matters.
    assert!(!version_mismatch("edit_task: Version_Mismatch: x"));
}

#[test]
fn stale_version_mismatch_false_at_the_boundaries() {
    // AC1: no colon after the token.
    assert!(!version_mismatch("transition_task: VERSION_MISMATCH"));
    // AC1: no "<tool>: " prefix, so the token is not after the first ": ".
    assert!(!version_mismatch("VERSION_MISMATCH: x"));
    // AC1: empty text.
    assert!(!version_mismatch(""));
}

#[test]
fn stale_transition_retries_when_the_status_still_equals_the_stale_one() {
    let args = json!({"to": "in_progress"});
    // AC1: stale open, fresh open, v9 -> Retry.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "open", 9),
            "transition_task",
            args.clone()
        ),
        Stale::Retry
    );
    // AC1: only the status is compared; a moved title still retries.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Theirs", "open", 9),
            "transition_task",
            args
        ),
        Stale::Retry
    );
    // AC1 triangulation: a different target and stale status.
    assert_eq!(
        stale_verdict(
            "blocked",
            &stale_fresh("Cut over", "blocked", 12),
            "transition_task",
            json!({"to": "open"})
        ),
        Stale::Retry
    );
}

#[test]
fn stale_transition_is_satisfied_when_fresh_already_holds_the_target() {
    // AC1: fresh already in_progress.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "in_progress", 9),
            "transition_task",
            json!({"to": "in_progress"})
        ),
        Stale::Satisfied
    );
    // AC1 triangulation: another target value.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "blocked", 9),
            "transition_task",
            json!({"to": "blocked"})
        ),
        Stale::Satisfied
    );
}

#[test]
fn stale_transition_conflicts_when_the_status_moved_elsewhere() {
    // AC1: stale open, fresh blocked, asking in_progress.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "blocked", 9),
            "transition_task",
            json!({"to": "in_progress"})
        ),
        Stale::Conflict
    );
    // AC1 triangulation: stale open, fresh done, asking blocked.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "done", 9),
            "transition_task",
            json!({"to": "blocked"})
        ),
        Stale::Conflict
    );
}

#[test]
fn stale_transition_to_done_from_in_progress() {
    let args = json!({"to": "done"});
    // AC1: Satisfied / Retry / Conflict respectively.
    assert_eq!(
        stale_verdict(
            "in_progress",
            &stale_fresh("Cut over", "done", 9),
            "transition_task",
            args.clone()
        ),
        Stale::Satisfied
    );
    assert_eq!(
        stale_verdict(
            "in_progress",
            &stale_fresh("Cut over", "in_progress", 9),
            "transition_task",
            args.clone()
        ),
        Stale::Retry
    );
    assert_eq!(
        stale_verdict(
            "in_progress",
            &stale_fresh("Cut over", "dropped", 9),
            "transition_task",
            args
        ),
        Stale::Conflict
    );
}

#[test]
fn stale_edit_compares_only_the_title() {
    let args = json!({"title": "New"});
    // AC1: Retry / Satisfied / Conflict / Retry respectively.
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "open", 9),
            "edit_task",
            args.clone()
        ),
        Stale::Retry
    );
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("New", "open", 9),
            "edit_task",
            args.clone()
        ),
        Stale::Satisfied
    );
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Theirs", "open", 9),
            "edit_task",
            args.clone()
        ),
        Stale::Conflict
    );
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "blocked", 9),
            "edit_task",
            args
        ),
        Stale::Retry
    );
    // AC1 triangulation: another requested title.
    let other = json!({"title": "Renamed"});
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Renamed", "in_progress", 10),
            "edit_task",
            other.clone()
        ),
        Stale::Satisfied
    );
    assert_eq!(
        stale_verdict(
            "open",
            &stale_fresh("Cut over", "open", 10),
            "edit_task",
            other
        ),
        Stale::Retry
    );
}

#[test]
fn stale_untrusted_fresh_answers_conflict() {
    let args = json!({"to": "in_progress"});
    let mut other_id = stale_fresh("Cut over", "open", 9);
    other_id["id"] = json!("yadgar:task:b");
    let mut no_status = stale_fresh("Cut over", "open", 9);
    no_status.as_object_mut().unwrap().remove("status");
    let mut no_number = stale_fresh("Cut over", "open", 9);
    no_number.as_object_mut().unwrap().remove("number");
    let mut string_version = stale_fresh("Cut over", "open", 9);
    string_version["version"] = json!("9");
    // AC1 triangulation: a negative version is not unsigned.
    let mut negative_version = stale_fresh("Cut over", "open", 9);
    negative_version["version"] = json!(-9);
    // AC1 triangulation: a string number is not an integer.
    let mut string_number = stale_fresh("Cut over", "open", 9);
    string_number["number"] = json!("7");
    // AC1 triangulation: a non-string title.
    let mut numeric_title = stale_fresh("Cut over", "open", 9);
    numeric_title["title"] = json!(5);
    // AC1 triangulation: no id at all.
    let mut no_id = stale_fresh("Cut over", "open", 9);
    no_id.as_object_mut().unwrap().remove("id");
    for (name, fresh) in [
        ("other id", other_id),
        ("no status", no_status),
        ("no number", no_number),
        ("string version", string_version),
        ("negative version", negative_version),
        ("string number", string_number),
        ("numeric title", numeric_title),
        ("no id", no_id),
        ("null", Value::Null),
        ("array", json!([])),
    ] {
        // AC1: every one of these is a Conflict.
        assert_eq!(
            stale_verdict("open", &fresh, "transition_task", args.clone()),
            Stale::Conflict,
            "{name}"
        );
    }
    // AC1 triangulation: the same checks apply to edit_task.
    assert_eq!(
        stale_verdict("open", &Value::Null, "edit_task", json!({"title": "New"})),
        Stale::Conflict
    );
}

#[test]
fn stale_unusable_tool_or_args_conflict() {
    let fresh = stale_fresh("Cut over", "open", 9);
    // AC1: read_task is not a send.
    assert_eq!(
        stale_verdict("open", &fresh, "read_task", json!({})),
        Stale::Conflict
    );
    // AC1: transition_task without "to".
    assert_eq!(
        stale_verdict("open", &fresh, "transition_task", json!({})),
        Stale::Conflict
    );
    // AC1: edit_task with a non-string title.
    assert_eq!(
        stale_verdict("open", &fresh, "edit_task", json!({"title": 5})),
        Stale::Conflict
    );
    // AC1 triangulation: transition_task with a non-string "to"; edit_task
    // without a title; an unknown tool.
    assert_eq!(
        stale_verdict("open", &fresh, "transition_task", json!({"to": 3})),
        Stale::Conflict
    );
    assert_eq!(
        stale_verdict("open", &fresh, "edit_task", json!({})),
        Stale::Conflict
    );
    assert_eq!(
        stale_verdict("open", &fresh, "create_task", json!({"title": "Cut over"})),
        Stale::Conflict
    );
}

#[test]
fn stale_a_fresh_answer_for_another_task_never_retries_or_is_satisfied() {
    // AC1 property: whatever the fresh status or title, an id other than the
    // urn gives Conflict, for both tools.
    let sends = [
        ("transition_task", json!({"to": "in_progress"})),
        ("transition_task", json!({"to": "open"})),
        ("edit_task", json!({"title": "New"})),
        ("edit_task", json!({"title": "Cut over"})),
    ];
    for (tool, args) in &sends {
        for status in ["open", "in_progress", "blocked", "done", "dropped"] {
            for title in ["Cut over", "New", "Theirs"] {
                let mut fresh = stale_fresh(title, status, 9);
                fresh["id"] = json!("yadgar:task:b");
                assert_eq!(
                    stale_verdict("open", &fresh, tool, args.clone()),
                    Stale::Conflict,
                    "{tool} {args} {status} {title}"
                );
            }
        }
    }
}
