//! AC3: a refusal that must not retry still refreshes and denies as before.
//! One `read_task`, no second write.

use super::*;

/// `VERSION_MISMATCH` refusal text; the client adds the `<tool>: ` prefix.
fn vm(n: u64) -> &'static str {
    refused(&format!(
        "VERSION_MISMATCH: the task was at version {n} when read, not the expect_version you \
         sent; nothing was written."
    ))
}

/// A `read_task` answer for the mirrored task.
fn fresh(title: &str, status: &str, version: u64) -> &'static str {
    ok(json!({"id": URN, "number": 7, "title": title, "status": status, "version": version}))
}

/// One request as `(tool, expect_version, to or title)`; a `read_task` has
/// no version and no payload.
type Sent = (String, Option<u64>, Option<String>);

fn t(version: u64, to: &str) -> Sent {
    ("transition_task".into(), Some(version), Some(to.into()))
}

fn e(version: u64, title: &str) -> Sent {
    ("edit_task".into(), Some(version), Some(title.into()))
}

fn r() -> Sent {
    ("read_task".into(), None, None)
}

fn sent(requests: &[Value]) -> Vec<Sent> {
    requests
        .iter()
        .map(|req| {
            let (tool, a) = args(req);
            assert_eq!(a["id"], URN, "every request names the mirrored task");
            let extra = match tool {
                "transition_task" => a["to"].as_str().map(str::to_string),
                "edit_task" => a["title"].as_str().map(str::to_string),
                _ => None,
            };
            (tool.to_string(), a["expect_version"].as_u64(), extra)
        })
        .collect()
}

/// [`Home::converse`], but a handler that sends fewer requests than answers
/// were queued fails after 20 s instead of hanging.
fn talk(
    home: &Home,
    name: &str,
    payload: &Value,
    answers: Vec<&'static str>,
) -> (Decision, Vec<Value>) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let queued = answers.len();
    let answers = answers.into_iter().map(|a| ("200 OK", a)).collect();
    let (addr, served) = rt.block_on(crate::testserver::answer_each(answers));
    let decision = home.run(name, payload, Some(format!("http://{addr}/")));
    let requests =
        match rt.block_on(async { tokio::time::timeout(Duration::from_secs(20), served).await }) {
            Ok(requests) => requests.unwrap(),
            Err(_) => panic!("the handler sent fewer than the {queued} requests the test queued"),
        };
    (decision, requests.iter().map(|q| body(q)).collect())
}

#[test]
fn refusal_status_moved_upstream_refreshes_and_sends_no_second_transition() {
    let home = Home::mirrored("rf-status", "open");
    let payload = home.update(json!({"taskId": "4", "status": "in_progress"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![vm(9), fresh("Cut over", "blocked", 9)],
    );
    let reason = denied(decision);
    // AC3: (a) the status moved upstream
    assert!(reason.contains("VERSION_MISMATCH"), "{reason}");
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "in_progress"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (9, "blocked"));
    assert_eq!(home.file(4)["subject"], "#7 [blocked] Cut over");
}

#[test]
fn refusal_status_moved_upstream_triangulated_on_a_pending_move() {
    let home = Home::mirrored("rf-status-tri", "in_progress");
    let payload = home.update(json!({"taskId": "4", "status": "pending"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![vm(12), fresh("Cut over", "blocked", 12)],
    );
    let reason = denied(decision);
    // AC3: (a) a changed status never retries, whichever way it was asked
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "open"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (12, "blocked"));
    assert_eq!(home.file(4)["subject"], "#7 [blocked] Cut over");
}

#[test]
fn refusal_title_moved_upstream_refreshes_and_sends_no_second_edit() {
    let home = Home::mirrored("rf-title", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Mine"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![vm(9), fresh("Theirs", "open", 9)],
    );
    let reason = denied(decision);
    // AC3: (a) the title moved upstream
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Mine"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.title.as_str()), (9, "Theirs"));
    assert_eq!(home.file(4)["subject"], "#7 Theirs");
}

#[test]
fn refusal_title_moved_upstream_triangulated_with_another_title() {
    let home = Home::mirrored("rf-title-tri", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Ours"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![vm(11), fresh("Theirs elsewhere", "open", 11)],
    );
    let reason = denied(decision);
    // AC3: (a) any changed title never retries
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Ours"), r()]);
    let entry = home.entry();
    assert_eq!(
        (entry.version, entry.title.as_str()),
        (11, "Theirs elsewhere")
    );
    assert_eq!(home.file(4)["subject"], "#7 Theirs elsewhere");
}

#[test]
fn refusal_completion_with_status_moved_refreshes_and_sends_no_second_transition() {
    let home = Home::mirrored("rf-complete", "in_progress");
    home.mark_completion();
    let (decision, requests) = talk(
        &home,
        TASK_COMPLETED,
        &home.completed("4"),
        vec![vm(6), fresh("Cut over", "blocked", 6)],
    );
    let reason = denied(decision);
    // AC3: (a) completed path, status moved
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "done"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (6, "blocked"));
    assert!(home.state().pending_completions.is_empty());
}

#[test]
fn refusal_completion_with_status_moved_triangulated_to_open() {
    let home = Home::mirrored("rf-complete-tri", "in_progress");
    home.mark_completion();
    let (decision, requests) = talk(
        &home,
        TASK_COMPLETED,
        &home.completed("4"),
        vec![vm(8), fresh("Cut over", "open", 8)],
    );
    let reason = denied(decision);
    // AC3: (a) completed path, status moved to another open state
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "done"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (8, "open"));
    assert!(home.state().pending_completions.is_empty());
}

#[test]
fn refusal_read_that_is_not_json_denies_unrefreshed_after_one_read() {
    let home = Home::mirrored("rf-notjson", "open");
    let payload = home.update(json!({"taskId": "4", "status": "in_progress"}));
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(9), "not json at all"]);
    let reason = denied(decision);
    // AC3: (b) the read fails
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "in_progress"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (3, "open"));
    assert_eq!(home.file(4)["status"], "pending");
}

#[test]
fn refusal_read_that_the_gateway_refuses_denies_unrefreshed_on_the_edit_path() {
    let home = Home::mirrored("rf-readrefused", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Mine"}));
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(9), refused("boom")]);
    let reason = denied(decision);
    // AC3: (b) a failed read, triangulated on the edit path
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Mine"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.title.as_str()), (3, "Cut over"));
    assert_eq!(home.file(4)["subject"], "#7 Cut over");
}

#[test]
fn refusal_read_with_no_number_denies_unrefreshed() {
    let home = Home::mirrored("rf-nonumber", "open");
    let payload = home.update(json!({"taskId": "4", "status": "in_progress"}));
    let answer = ok(json!({"id": URN, "title": "Cut over", "status": "open", "version": 9}));
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(9), answer]);
    let reason = denied(decision);
    // AC3: (b) the read answers with no number
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "in_progress"), r()]);
    assert_eq!(home.entry().version, 3);
}

#[test]
fn refusal_read_with_a_mistyped_number_denies_unrefreshed() {
    let home = Home::mirrored("rf-badnumber", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Mine"}));
    let answer =
        ok(json!({"id": URN, "number": "7", "title": "Cut over", "status": "open", "version": 9}));
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(9), answer]);
    let reason = denied(decision);
    // AC3: (b) a malformed answer, triangulated: number of the wrong type
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Mine"), r()]);
    assert_eq!(home.entry().version, 3);
}

#[test]
fn refusal_read_for_another_task_denies_unrefreshed() {
    let home = Home::mirrored("rf-othertask", "open");
    let payload = home.update(json!({"taskId": "4", "status": "in_progress"}));
    let answer = ok(
        json!({"id": "yadgar:task:other", "number": 7, "title": "Cut over", "status": "open", "version": 9}),
    );
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(9), answer]);
    let reason = denied(decision);
    // AC3: (b) the read answers for another task
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "in_progress"), r()]);
    assert_eq!(home.entry().version, 3);
}

#[test]
fn refusal_read_for_another_task_triangulated_on_the_edit_path() {
    let home = Home::mirrored("rf-othertask-tri", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Mine"}));
    let answer = ok(
        json!({"id": "yadgar:task:zzz", "number": 7, "title": "Theirs", "status": "open", "version": 14}),
    );
    let (decision, requests) = talk(&home, TASK_UPDATE, &payload, vec![vm(14), answer]);
    let reason = denied(decision);
    // AC3: (b) a foreign id never drives a refresh or a retry
    assert!(reason.contains("could not be refreshed"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Mine"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.title.as_str()), (3, "Cut over"));
}

#[test]
fn refusal_without_the_token_refreshes_and_never_retries() {
    let home = Home::mirrored("rf-notoken", "open");
    let payload = home.update(json!({"taskId": "4", "status": "in_progress"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![
            refused("version mismatch: expected 3, have 9"),
            fresh("Cut over", "open", 9),
        ],
    );
    let reason = denied(decision);
    // AC3: a refusal with no token never retries
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![t(3, "in_progress"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.status.as_str()), (9, "open"));
}

#[test]
fn refusal_without_the_token_triangulated_on_an_illegal_move_for_an_edit() {
    let home = Home::mirrored("rf-notoken-tri", "open");
    let payload = home.update(json!({"taskId": "4", "subject": "Mine"}));
    let (decision, requests) = talk(
        &home,
        TASK_UPDATE,
        &payload,
        vec![
            refused("illegal move: open to done"),
            fresh("Cut over", "open", 10),
        ],
    );
    let reason = denied(decision);
    // AC3: any other refusal never retries, even when the field is unchanged
    assert!(reason.contains("refreshed from yaadgaar"), "{reason}");
    assert_eq!(sent(&requests), vec![e(3, "Mine"), r()]);
    let entry = home.entry();
    assert_eq!((entry.version, entry.title.as_str()), (10, "Cut over"));
}
