//! `admin list-tags`, `promote-tag`, `alias-tag` and `retire-tag` (tag S9,
//! plan § S9): what goes on the wire, what each answer prints, and what each
//! refusal says. One test group per plan criterion.

use super::super::{execute, AdminCommand, AdminError, Gateway};

const BEARER: &str = "adm1n-t0ken-qq";
const TAG: &str = "yadgar:tag:0192f3c1-8a4e-7c2d-9b11-5f0e7a3d84c6";
const CANON: &str = "yadgar:tag:0192f3c1-8a4e-7c2d-9b11-5f0e7a3d84c7";

fn parse(args: &[&str]) -> AdminCommand {
    use clap::Parser as _;
    #[derive(clap::Parser)]
    struct Probe {
        #[command(subcommand)]
        command: AdminCommand,
    }
    let mut all = vec!["probe"];
    all.extend_from_slice(args);
    Probe::try_parse_from(all).unwrap().command
}

struct Run {
    result: Result<(), AdminError>,
    sent: Vec<String>,
    out: String,
    err: String,
}

async fn run(args: &[&str], answers: Vec<(&'static str, &'static str)>) -> Run {
    let (addr, served) = crate::testserver::answer_each(answers).await;
    let client = crate::trust::client(None, None).unwrap();
    let url = format!("http://{addr}/");
    let gateway = Gateway {
        url: &url,
        bearer: BEARER,
        instance: None,
        expires_at: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = execute(parse(args), &client, &gateway, &mut out, &mut err).await;
    let sent = match tokio::time::timeout(std::time::Duration::from_millis(500), served).await {
        Ok(s) => s.unwrap(),
        Err(_) => Vec::new(),
    };
    Run {
        result,
        sent,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn body_of(request: &str) -> serde_json::Value {
    serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap()
}

const META: &str =
    r#"{"meta":{"id":"yadgar:tag:0192f3c1-8a4e-7c2d-9b11-5f0e7a3d84c6","version":4}}"#;

// ---- criterion 1: list-tags -------------------------------------------

const ONE_PAGE: &str = r#"{"tags":[
 {"id":"yadgar:tag:0192f3c1-8a4e-7c2d-9b11-5f0e7a3d84c6","name":"new-thing","status":"PROPOSED","version":7,"usage_count":3,"is_prefix":false,"is_reserved":false}
],"next_page_token":""}"#;

#[tokio::test]
async fn list_tags_posts_the_upper_cased_status_and_prints_name_status_count_id() {
    let r = run(
        &["list-tags", "--status", "proposed"],
        vec![("200 OK", ONE_PAGE)],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert!(
        r.sent[0].starts_with("POST /admin/list-tags "),
        "{}",
        r.sent[0]
    );
    assert_eq!(
        body_of(&r.sent[0]),
        serde_json::json!({ "status": "PROPOSED" })
    );
    assert_eq!(r.out, format!("new-thing\tPROPOSED\t3\t7\t{TAG}\n"));
}

#[tokio::test]
async fn list_tags_without_a_status_sends_an_empty_object() {
    let r = run(&["list-tags"], vec![("200 OK", ONE_PAGE)]).await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(body_of(&r.sent[0]), serde_json::json!({}));
}

#[tokio::test]
async fn list_tags_follows_next_page_token_until_it_is_empty() {
    let r = run(
        &["list-tags", "--status", "proposed"],
        vec![
            (
                "200 OK",
                r#"{"tags":[{"id":"i1","name":"a","status":"PROPOSED","usage_count":1,"version":1}],"next_page_token":"p2"}"#,
            ),
            (
                "200 OK",
                r#"{"tags":[{"id":"i2","name":"b","status":"PROPOSED","usage_count":2,"version":2}],"next_page_token":""}"#,
            ),
        ],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(r.out, "a\tPROPOSED\t1\t1\ti1\nb\tPROPOSED\t2\t2\ti2\n");
    assert_eq!(
        body_of(&r.sent[1]),
        serde_json::json!({ "status": "PROPOSED", "page_token": "p2" })
    );
}

#[tokio::test]
async fn a_repeated_page_token_is_refused() {
    let page = r#"{"tags":[],"next_page_token":"same"}"#;
    let r = run(&["list-tags"], vec![("200 OK", page), ("200 OK", page)]).await;
    assert!(
        matches!(r.result, Err(AdminError::RepeatedPageToken)),
        "{:?}",
        r.result
    );
}

#[tokio::test]
async fn every_gateway_written_field_passes_through_printable() {
    let r = run(
        &["list-tags"],
        vec![(
            "200 OK",
            r#"{"tags":[{"id":"i\u001b[2J","name":"evil\u001b[2J\tx","status":"PRO\u001bPOSED","usage_count":1}],"next_page_token":""}"#,
        )],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert!(!r.out.contains('\u{1b}'), "{:?}", r.out);
    assert_eq!(r.out.lines().count(), 1, "{:?}", r.out);
    assert!(r.out.contains(r"evil\u{1b}[2J\tx"), "{:?}", r.out);
}

#[tokio::test]
async fn an_unknown_status_value_is_refused_before_anything_is_sent() {
    use clap::Parser as _;
    #[derive(clap::Parser)]
    struct Probe {
        #[command(subcommand)]
        command: AdminCommand,
    }
    assert!(Probe::try_parse_from(["probe", "list-tags", "--status", "bogus"]).is_err());
}

// ---- criteria 2 and 3: the three curation verbs ------------------------

fn idempotency_key(request: &str) -> String {
    body_of(request)["idempotency_key"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn promote_posts_id_version_and_a_fresh_key() {
    let a = run(
        &["promote-tag", TAG, "--expect-version", "3"],
        vec![("200 OK", META)],
    )
    .await;
    let b = run(
        &["promote-tag", TAG, "--expect-version", "3"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(a.result.is_ok(), "{:?}", a.result);
    assert!(
        a.sent[0].starts_with("POST /admin/promote-tag "),
        "{}",
        a.sent[0]
    );
    let mut body = body_of(&a.sent[0]);
    let key = body["idempotency_key"].as_str().unwrap().to_string();
    assert!(!key.is_empty());
    body.as_object_mut().unwrap().remove("idempotency_key");
    assert_eq!(body, serde_json::json!({ "id": TAG, "expect_version": 3 }));
    assert_ne!(
        key,
        idempotency_key(&b.sent[0]),
        "the key is fresh per invocation"
    );
    assert!(a.out.contains(TAG), "{}", a.out);
}

#[tokio::test]
async fn alias_posts_the_canonical_urn() {
    let r = run(
        &["alias-tag", TAG, "--to", CANON, "--expect-version", "4"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert!(
        r.sent[0].starts_with("POST /admin/alias-tag "),
        "{}",
        r.sent[0]
    );
    let mut body = body_of(&r.sent[0]);
    assert!(!body["idempotency_key"].as_str().unwrap().is_empty());
    body.as_object_mut().unwrap().remove("idempotency_key");
    assert_eq!(
        body,
        serde_json::json!({ "id": TAG, "canonical_urn": CANON, "expect_version": 4 })
    );
}

#[tokio::test]
async fn retire_posts_id_version_and_a_fresh_key() {
    let r = run(
        &["retire-tag", TAG, "--expect-version", "4"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert!(
        r.sent[0].starts_with("POST /admin/retire-tag "),
        "{}",
        r.sent[0]
    );
    let mut body = body_of(&r.sent[0]);
    assert!(!body["idempotency_key"].as_str().unwrap().is_empty());
    body.as_object_mut().unwrap().remove("idempotency_key");
    assert_eq!(body, serde_json::json!({ "id": TAG, "expect_version": 4 }));
}

#[tokio::test]
async fn the_callers_bearer_is_sent() {
    let r = run(
        &["retire-tag", TAG, "--expect-version", "4"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(
        r.sent[0]
            .to_ascii_lowercase()
            .contains(&format!("authorization: bearer {BEARER}")),
        "{}",
        r.sent[0]
    );
}

// ---- criteria 4-7: refusals --------------------------------------------

const VERBS: [&[&str]; 3] = [
    &["promote-tag", TAG, "--expect-version", "3"],
    &["alias-tag", TAG, "--to", CANON, "--expect-version", "3"],
    &["retire-tag", TAG, "--expect-version", "3"],
];

#[tokio::test]
async fn a_403_says_the_caller_is_not_an_administrator() {
    let mut all: Vec<&[&str]> = VERBS.to_vec();
    all.push(&["list-tags"]);
    for args in all {
        let r = run(args, vec![("403 Forbidden", r#"{"error":"forbidden"}"#)]).await;
        let e = r.result.unwrap_err();
        assert!(e.to_string().contains("not an administrator"), "{e}");
    }
}

#[tokio::test]
async fn a_409_version_mismatch_prints_the_token_and_says_to_re_read() {
    for args in VERBS {
        let r = run(
            args,
            vec![(
                "409 Conflict",
                r#"{"error":"VERSION_MISMATCH: expected 3, found 5","reason":"VERSION_MISMATCH"}"#,
            )],
        )
        .await;
        let e = r.result.unwrap_err();
        let said = e.to_string();
        assert!(said.contains("VERSION_MISMATCH"), "{said}");
        assert!(said.contains("stale"), "{said}");
        assert!(said.contains("list-tags"), "{said}");
        assert!(said.contains("current version"), "{said}");
    }
}

#[tokio::test]
async fn a_404_unknown_tag_prints_the_token_and_says_id_or_target_unknown() {
    for args in VERBS {
        let r = run(
            args,
            vec![(
                "404 Not Found",
                r#"{"error":"UNKNOWN_TAG: no such tag","reason":"UNKNOWN_TAG"}"#,
            )],
        )
        .await;
        let e = r.result.unwrap_err();
        let said = e.to_string();
        assert!(said.contains("UNKNOWN_TAG"), "{said}");
        assert!(said.contains("id or the alias target is unknown"), "{said}");
    }
}

#[tokio::test]
async fn a_404_without_the_reason_is_an_older_gateway_not_an_unknown_tag() {
    let r = run(VERBS[0], vec![("404 Not Found", "not found")]).await;
    let e = r.result.unwrap_err();
    assert!(matches!(e, AdminError::RouteAbsent(_)), "{e:?}");
    assert!(e.to_string().contains("/admin/promote-tag"), "{e}");
}

#[tokio::test]
async fn a_503_says_refused_or_unavailable_and_to_re_read() {
    for args in VERBS {
        let r = run(
            args,
            vec![("503 Service Unavailable", r#"{"error":"unavailable"}"#)],
        )
        .await;
        let said = r.result.unwrap_err().to_string();
        assert!(said.contains("refused"), "{said}");
        assert!(said.contains("`tag` is unavailable"), "{said}");
        assert!(said.contains("list-tags"), "{said}");
    }
}

#[tokio::test]
async fn a_401_asks_for_a_new_login() {
    let r = run(VERBS[2], vec![("401 Unauthorized", r#"{"error":"no"}"#)]).await;
    assert!(
        matches!(r.result, Err(AdminError::Refused)),
        "{:?}",
        r.result
    );
}

#[tokio::test]
async fn a_refusal_prints_nothing_on_stdout() {
    let r = run(
        VERBS[0],
        vec![(
            "409 Conflict",
            r#"{"error":"VERSION_MISMATCH: x","reason":"VERSION_MISMATCH"}"#,
        )],
    )
    .await;
    assert_eq!(r.out, "");
    assert_eq!(r.err, "");
}

#[tokio::test]
async fn an_answer_without_meta_is_refused() {
    let r = run(VERBS[0], vec![("200 OK", "{}")]).await;
    assert!(
        matches!(r.result, Err(AdminError::MalformedAnswer(..))),
        "{:?}",
        r.result
    );
}

#[tokio::test]
async fn an_empty_id_is_refused_before_anything_is_sent() {
    let r = run(
        &["promote-tag", " ", "--expect-version", "3"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(
        matches!(r.result, Err(AdminError::EmptyTagId)),
        "{:?}",
        r.result
    );
    assert!(r.sent.is_empty());
}

#[tokio::test]
async fn list_tags_stops_after_the_page_cap_when_every_token_is_fresh() {
    let pages: Vec<(&'static str, &'static str)> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|t| {
            let body: &'static str =
                Box::leak(format!(r#"{{"tags":[],"next_page_token":"{t}"}}"#).into_boxed_str());
            ("200 OK", body)
        })
        .collect();
    let r = run(&["list-tags"], pages).await;
    assert!(
        matches!(r.result, Err(AdminError::TooManyPages(_))),
        "{:?}",
        r.result
    );
    assert!(r.sent.len() <= 5, "{}", r.sent.len());
}

#[tokio::test]
async fn a_later_page_that_fails_keeps_the_earlier_rows_and_errors() {
    let r = run(
        &["list-tags"],
        vec![
            (
                "200 OK",
                r#"{"tags":[{"id":"i1","name":"a","status":"PROPOSED","usage_count":1,"version":1}],"next_page_token":"p2"}"#,
            ),
            ("503 Service Unavailable", r#"{"error":"x"}"#),
        ],
    )
    .await;
    assert!(r.result.is_err());
    assert_eq!(r.out, "a\tPROPOSED\t1\t1\ti1\n");
}

#[tokio::test]
async fn a_malformed_tag_id_is_refused_before_anything_is_sent() {
    let upper = TAG.to_uppercase().replace("YADGAR:TAG:", "yadgar:tag:");
    let bad = [
        "new-thing",
        "yadgar:tag:not-a-uuid",
        "yadgar:user:0192f3c1-8a4e-7c2d-9b11-5f0e7a3d84c6",
        upper.as_str(),
    ];
    for id in bad {
        let r = run(
            &["promote-tag", id, "--expect-version", "3"],
            vec![("200 OK", META)],
        )
        .await;
        assert!(
            matches!(r.result, Err(AdminError::NotCanonicalTagId)),
            "{id}: {:?}",
            r.result
        );
        assert!(r.sent.is_empty(), "{id}");
    }
    let r = run(
        &[
            "alias-tag",
            TAG,
            "--to",
            "canonical-name",
            "--expect-version",
            "3",
        ],
        vec![("200 OK", META)],
    )
    .await;
    assert!(
        matches!(r.result, Err(AdminError::NotCanonicalTagId)),
        "{:?}",
        r.result
    );
    assert!(r.sent.is_empty());
}

/// A reserved seed tag's id, uuidv5 under tag-db's namespace (src/schema.rs).
const SEED: &str = "yadgar:tag:adec7a3d-c61b-5cf3-8740-a5de7d98fcf0";

#[tokio::test]
async fn a_v5_seed_id_is_accepted_for_the_id_and_for_to() {
    let r = run(
        &["promote-tag", SEED, "--expect-version", "1"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(body_of(&r.sent[0])["id"], SEED);
    let r = run(
        &["alias-tag", TAG, "--to", SEED, "--expect-version", "1"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(r.result.is_ok(), "{:?}", r.result);
    assert_eq!(body_of(&r.sent[0])["canonical_urn"], SEED);
}

#[tokio::test]
async fn a_v4_id_is_still_refused() {
    let v4 = "yadgar:tag:9b2e7c1a-4d3f-4a8b-8c5d-1e2f3a4b5c6d";
    let r = run(
        &["retire-tag", v4, "--expect-version", "1"],
        vec![("200 OK", META)],
    )
    .await;
    assert!(
        matches!(r.result, Err(AdminError::NotCanonicalTagId)),
        "{:?}",
        r.result
    );
    assert!(r.sent.is_empty());
}
