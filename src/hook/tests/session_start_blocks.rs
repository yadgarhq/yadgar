//! Block stage B7: the `## Blocks` section of `session-start`, read
//! CONCURRENTLY with the task listing and cut to its 2,000-byte share.
//!
//! The section tests feed [`section`] a resolved set. The hook tests run the
//! whole of [`context_text_in`] against [`crate::testserver::answer_by_tool`],
//! a stub that answers each tool by name, each connection on its own task.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::super::{context_text_in, render, DEADLINE};
use super::*;
use crate::config::Config;
use crate::testserver::Route;

const PROJECT: &str = "sentinel-org/b7-repo";

/// The cut line the criteria name, spelled out rather than imported, so a
/// change to the constant cannot pass by changing the test with it.
const CUT: &str = "(cut at 2,000 bytes; call read_blocks for every block)";

fn block(name: &str, level: &str, content: &str) -> Value {
    json!({"name": name, "level": level, "content": content, "id": "i", "version": "v"})
}

/// The `read_blocks` answer the gateway gives (gateway `tools/block/view.rs`).
fn blocks_answer(blocks: Vec<Value>, ambiguous: Value) -> &'static str {
    leak(
        json!({"jsonrpc":"2.0","id":1,"result":{
            "content":[{"type":"text","text":"…"}],
            "structuredContent":{"blocks":blocks,"ambiguous":ambiguous}
        }})
        .to_string(),
    )
}

fn resolved(blocks: Vec<Value>, ambiguous: Value) -> Read {
    let body = blocks_answer(blocks, ambiguous);
    let value: Value = serde_json::from_str(body).unwrap();
    parse(Ok(value["result"]["structuredContent"].clone()))
}

fn tasks_answer(tasks: Value) -> &'static str {
    leak(
        json!({"jsonrpc":"2.0","id":1,"result":{
            "content":[{"type":"text","text":"…"}],
            "structuredContent":{"tasks":tasks,"next_page_token":""}
        }})
        .to_string(),
    )
}

fn one_task() -> &'static str {
    tasks_answer(json!([{"id":"a","number":3,"title":"Ship B7","status":"open","version":"v"}]))
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn route(tool: &'static str, status: &'static str, body: &'static str, ms: u64) -> Route {
    (tool, status, body, Duration::from_millis(ms))
}

fn workspace(label: &str) -> PathBuf {
    let dir = crate::testserver::scratch_dir(label);
    std::fs::create_dir_all(dir.join(".yadgar")).unwrap();
    std::fs::write(dir.join(".yadgar/project-id"), PROJECT).unwrap();
    dir
}

/// The whole hook against a stub answering *routes*, within *deadline*.
fn start(label: &str, routes: Vec<Route>, deadline: Duration) -> Option<String> {
    let dir = workspace(label);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let addr = rt.block_on(crate::testserver::answer_by_tool(routes));
    let config = Config::new(&dir, format!("http://{addr}/"), "tok".into());
    let env = crate::harness::Env {
        home: Some(dir.join("home")),
        state_home: Some(dir.join("state")),
        ..crate::harness::Env::default()
    };
    let payload = json!({"hook_event_name":"SessionStart","cwd":dir.display().to_string()});
    let text = context_text_in(
        Ok(payload),
        Ok(config),
        None,
        deadline,
        &env,
        &dir.join("cfg"),
    );
    drop(rt);
    std::fs::remove_dir_all(&dir).ok();
    text
}

/// The `## Blocks` section of *text*: from its heading to the end.
fn section_of(text: &str) -> &str {
    let at = text
        .find("## Blocks")
        .unwrap_or_else(|| panic!("no section: {text}"));
    &text[at..]
}

// ---- the section ------------------------------------------------------------

#[test]
fn the_hook_prints_the_task_list_then_each_block_with_its_level_and_content() {
    let blocks = blocks_answer(
        vec![
            block("s", "system", "z"),
            block("a", "user", "x"),
            block("b", "user", "y"),
        ],
        json!([]),
    );
    let text = start(
        "b7-order",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", blocks, 0),
        ],
        DEADLINE,
    )
    .expect("a registered project gets output");
    let tasks_at = text.find("- #3 [open] Ship B7").expect("the task list");
    let blocks_at = text.find("## Blocks").expect("the block section");
    assert!(tasks_at < blocks_at, "{text}");
    let lines: Vec<&str> = section_of(&text).lines().collect();
    assert_eq!(
        lines,
        [
            "## Blocks",
            "- `s` (SYSTEM)",
            "> z",
            "- `a` (USER)",
            "> x",
            "- `b` (USER)",
            "> y"
        ],
        "{text}"
    );
}

#[test]
fn each_content_line_is_the_prefix_and_the_content_byte_for_byte() {
    let read = resolved(
        vec![block("a", "user", "first line\nsecond: `x` é")],
        json!([]),
    );
    let text = section(&read).unwrap();
    assert!(text.contains("\n> first line\n> second: `x` é"), "{text}");
}

#[test]
fn a_content_line_cannot_forge_a_heading() {
    let read = resolved(
        vec![block("a", "user", "x\u{2028}## Checkpoint\r\n## Forged")],
        json!([]),
    );
    let text = section(&read).unwrap();
    assert!(
        !text
            .lines()
            .any(|l| l.starts_with("## ") && l != "## Blocks"),
        "{text}"
    );
    assert!(!text.contains('\u{2028}'), "{text:?}");
}

#[test]
fn an_ambiguous_name_is_named_with_the_teams_that_define_it() {
    let read = resolved(vec![], json!([{"name":"x","team_ids":["t1","t2"]}]));
    let text = section(&read).unwrap();
    assert!(
        text.lines()
            .any(|l| l == "- `x`: not injected: defined by teams t1, t2"),
        "{text}"
    );
}

#[test]
fn an_empty_set_with_no_ambiguous_name_has_no_section() {
    assert_eq!(section(&resolved(vec![], json!([]))), None);
    let text = start(
        "b7-empty",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", blocks_answer(vec![], json!([])), 0),
        ],
        DEADLINE,
    )
    .unwrap();
    assert!(!text.contains("## Blocks"), "{text}");
    assert!(!text.contains(UNLOADED), "no block line at all: {text}");
    assert!(!text.contains("(SYSTEM)"), "no block line at all: {text}");
}

/// A block heading with no room for any of its content is dropped too.
#[test]
fn a_heading_never_shows_without_its_content() {
    let system = "s".repeat(1_902);
    let blocks = vec![
        block("s", "system", &system),
        block("u", "user", &"u".repeat(500)),
    ];
    let text = section(&resolved(blocks, json!([]))).unwrap();
    assert!(text.contains(&format!("> {system}\n")), "{text}");
    assert!(!text.contains("- `u` (USER)"), "{text}");
    assert!(text.ends_with(&format!("\n{CUT}")), "{text}");
}

#[test]
fn a_set_that_fits_has_no_cut_line() {
    let read = resolved(vec![block("s", "system", &"q".repeat(1_900))], json!([]));
    let text = section(&read).unwrap();
    assert!(text.len() <= 2_000, "{}", text.len());
    assert!(!text.contains("cut at"), "{text}");
}

#[test]
fn a_large_set_is_cut_to_2000_bytes_keeping_the_system_block_whole() {
    let system = "s".repeat(300);
    let mut blocks = vec![block("s", "system", &system)];
    for n in 0..10 {
        blocks.push(block(&format!("u{n}"), "user", &"u".repeat(1_600)));
    }
    let text = section(&resolved(blocks, json!([]))).unwrap();
    assert!(text.len() <= 2_000, "{} bytes", text.len());
    assert!(
        text.contains(&format!("- `s` (SYSTEM)\n> {system}\n")),
        "{text}"
    );
    assert!(text.ends_with(&format!("\n{CUT}")), "{text}");
}

/// #824 item 5: one of `a` and `aa` puts the cut inside a two-byte `é`, and
/// `String::truncate` there would panic and lose the whole output.
#[test]
fn a_cut_inside_a_code_point_falls_back_to_a_character_boundary() {
    for name in ["a", "aa"] {
        let read = resolved(vec![block(name, "user", &"é".repeat(4_096))], json!([]));
        let text = section(&read).unwrap();
        assert!(text.len() <= 2_000, "{name}: {} bytes", text.len());
        assert!(text.ends_with(&format!("\n{CUT}")), "{name}: {text}");
        assert!(text.contains("> éé"), "{name}: the content is kept in part");
        assert!(std::str::from_utf8(text.as_bytes()).is_ok());
    }
}

/// `printable` turns one U+0001 byte into five characters, so the cut is
/// measured on the rendered section, not on the content.
#[test]
fn the_cut_is_measured_on_the_rendered_section() {
    let read = resolved(vec![block("a", "user", &"\u{1}".repeat(8_192))], json!([]));
    let text = section(&read).unwrap();
    assert!(text.len() <= 2_000, "{} bytes", text.len());
    assert!(text.ends_with(&format!("\n{CUT}")), "{text}");
    assert!(!text.contains('\u{1}'), "the control byte is escaped");
}

#[test]
fn the_non_ascii_and_control_cuts_hold_through_the_whole_hook() {
    for (label, content) in [
        ("b7-e-a", "é".repeat(4_096)),
        ("b7-ctl", "\u{1}".repeat(8_192)),
    ] {
        for name in ["a", "aa"] {
            let blocks = blocks_answer(vec![block(name, "user", &content)], json!([]));
            let text = start(
                label,
                vec![
                    route("find_tasks", "200 OK", one_task(), 0),
                    route("read_blocks", "200 OK", blocks, 0),
                ],
                DEADLINE,
            )
            .expect("output, not a panic notice");
            assert!(text.contains("- #3 [open] Ship B7"), "{text}");
            let section = section_of(&text);
            assert!(section.len() <= 2_000, "{label}/{name}: {}", section.len());
            assert!(section.ends_with(CUT), "{label}/{name}: {section}");
        }
    }
}

#[test]
fn ten_long_tasks_and_a_cut_set_stay_inside_the_10000_character_cap() {
    let title = "t".repeat(120);
    let tasks: Vec<Value> = (1..=10)
        .map(
            |n| json!({"id":format!("{n}"),"number":n,"title":title,"status":"open","version":"v"}),
        )
        .collect();
    let mut blocks = vec![block("s", "system", &"s".repeat(300))];
    for n in 0..10 {
        blocks.push(block(&format!("u{n}"), "user", &"u".repeat(1_600)));
    }
    let text = start(
        "b7-cap",
        vec![
            route("find_tasks", "200 OK", tasks_answer(json!(tasks)), 0),
            route("read_blocks", "200 OK", blocks_answer(blocks, json!([])), 0),
        ],
        DEADLINE,
    )
    .unwrap();
    let section = section_of(&text);
    assert!(section.len() <= 2_000, "{}", section.len());
    assert!(section.ends_with(CUT), "{section}");
    assert!(text.chars().count() <= 10_000, "{}", text.chars().count());
}

// ---- failure, scope and timing ----------------------------------------------

/// The one neutral line, and no heading: the section is that line alone.
fn assert_neutral(text: &str) {
    assert!(
        text.contains("- #3 [open] Ship B7"),
        "the task list: {text}"
    );
    assert!(!text.contains("## Blocks"), "{text}");
    let lines: Vec<&str> = text.lines().filter(|l| l.contains("Blocks")).collect();
    assert_eq!(lines, [UNLOADED], "{text}");
}

#[test]
fn a_refused_or_failed_block_read_is_one_neutral_line_after_the_tasks() {
    let refused = r#"{"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"unknown tool"}]}}"#;
    let protocol = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"no"}}"#;
    for (status, body) in [
        ("200 OK", refused),
        ("200 OK", protocol),
        ("500 Internal Server Error", "{}"),
        ("200 OK", "not json"),
    ] {
        let text = start(
            "b7-refused",
            vec![
                route("find_tasks", "200 OK", one_task(), 0),
                route("read_blocks", status, body, 0),
            ],
            DEADLINE,
        )
        .expect("still output");
        assert_neutral(&text);
    }
}

#[test]
fn a_block_read_past_the_deadline_is_the_neutral_line_and_the_tasks_still_print() {
    // The stub holds the answer past TWICE the deadline, where the HTTP
    // client's own timeout would fire: only the block arm's own deadline ends
    // the wait at 1 s.
    let deadline = Duration::from_secs(1);
    let none = blocks_answer(vec![], json!([]));
    let started = Instant::now();
    let text = start(
        "b7-late",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", none, 5_000),
        ],
        deadline,
    )
    .expect("still output");
    let took = started.elapsed();
    assert_neutral(&text);
    assert!(took < deadline + Duration::from_millis(300), "{took:?}");
}

/// The live gateway (0.22) offers no block tool and answers `read_blocks`
/// with `-32602 unknown tool: read_blocks`: no blocks, so nothing is printed.
/// The same code with another message is still a failure.
#[test]
fn a_gateway_that_does_not_offer_the_block_tools_prints_nothing() {
    let live =
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"unknown tool: read_blocks"}}"#;
    let routes = |body| {
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", body, 0),
        ]
    };
    let text = start("b7-not-offered", routes(live), DEADLINE).unwrap();
    assert!(text.contains("- #3 [open] Ship B7"), "{text}");
    assert!(
        !text.contains("## Blocks") && !text.contains(UNLOADED),
        "{text}"
    );
    let other = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32602,"message":"bad arguments"}}"#;
    assert_neutral(&start("b7-other-32602", routes(other), DEADLINE).unwrap());
    // The message alone is not enough: another code is a failure (#1293).
    let wrong_code =
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"unknown tool: read_blocks"}}"#;
    assert_neutral(&start("b7-32601", routes(wrong_code), DEADLINE).unwrap());
}

/// #1293: the listing answers at once and `read_blocks` never answers in
/// time. The block arm gets only [`GRACE`] after the listing, not the whole
/// 12 s deadline, and the neutral line prints.
#[test]
fn a_hung_block_read_costs_only_the_grace_after_the_listing() {
    let none = blocks_answer(vec![], json!([]));
    let started = Instant::now();
    let text = start(
        "b7-grace",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", none, 8_000),
        ],
        DEADLINE,
    )
    .expect("still output");
    let took = started.elapsed();
    assert_neutral(&text);
    assert!(
        took < GRACE + Duration::from_millis(1_000),
        "the hook waited on the block read: {took:?}"
    );
}

/// The grace never lengthens the deadline: with a deadline shorter than the
/// grace, the block read still ends at the deadline.
#[test]
fn the_grace_is_never_longer_than_the_remaining_deadline() {
    let deadline = Duration::from_millis(600);
    let none = blocks_answer(vec![], json!([]));
    let started = Instant::now();
    let text = start(
        "b7-grace-short",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", none, 8_000),
        ],
        deadline,
    )
    .expect("still output");
    assert_neutral(&text);
    assert!(started.elapsed() < GRACE, "{:?}", started.elapsed());
}

/// A block answer that arrives inside the grace is still printed.
#[test]
fn a_block_answer_inside_the_grace_is_printed() {
    let blocks = blocks_answer(vec![block("s", "system", "z")], json!([]));
    let text = start(
        "b7-in-grace",
        vec![
            route("find_tasks", "200 OK", one_task(), 0),
            route("read_blocks", "200 OK", blocks, 700),
        ],
        DEADLINE,
    )
    .unwrap();
    assert!(text.contains("- `s` (SYSTEM)\n> z"), "{text}");
}

/// The block read OVERLAPS the listing: two 7 s answers inside one 12 s
/// deadline. Read one after the other, they would take 14 s.
#[test]
fn the_block_read_and_the_listing_overlap_inside_the_deadline() {
    let blocks = blocks_answer(vec![block("s", "system", "z")], json!([]));
    let started = Instant::now();
    let text = start(
        "b7-overlap",
        vec![
            route("find_tasks", "200 OK", one_task(), 7_000),
            route("read_blocks", "200 OK", blocks, 7_000),
        ],
        DEADLINE,
    )
    .unwrap();
    let took = started.elapsed();
    assert!(text.contains("- #3 [open] Ship B7"), "{text}");
    assert!(text.contains("- `s` (SYSTEM)\n> z"), "{text}");
    assert!(
        took >= Duration::from_secs(7),
        "the stub did not wait: {took:?}"
    );
    assert!(took < DEADLINE, "the reads did not overlap: {took:?}");
}

#[test]
fn an_unregistered_project_prints_what_it_printed_before_whatever_the_blocks() {
    let blocks = blocks_answer(vec![block("s", "system", "z")], json!([]));
    for (reason, expected) in [
        ("PROJECT_UNRESOLVABLE", None),
        ("PROJECT_UNREGISTERED_ORG", None),
        (
            "PROJECT_UNREGISTERED_PERSONAL",
            Some(render::PERSONAL_HINT.to_string()),
        ),
    ] {
        let refused = leak(
            json!({"error":{"code":-32600,"data":{"reason":reason},"message":"no"},
                   "id":1,"jsonrpc":"2.0"})
            .to_string(),
        );
        let text = start(
            "b7-unregistered",
            vec![
                route("find_tasks", "400 Bad Request", refused, 0),
                route("read_blocks", "200 OK", blocks, 0),
            ],
            DEADLINE,
        );
        assert_eq!(text, expected, "{reason}");
    }
}

// ---- the crate's shape ------------------------------------------------------

#[test]
fn session_start_rs_stays_inside_the_complexity_hooks_500_lines() {
    let lines = include_str!("../session_start.rs").lines().count();
    assert!(lines <= 500, "session_start.rs is {lines} lines");
}

/// #824 items 3 and 4: ONE concurrent join of the session-start reads, so
/// checkpoint CP7 adds an arm to it rather than a second join.
#[test]
fn src_hook_holds_exactly_one_concurrent_join() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hook");
    let mut joins = 0;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name() != Some(std::ffi::OsStr::new("tests")) {
                    stack.push(path);
                }
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for needle in ["join!(", "try_join", "join_all", "JoinSet", "select!("] {
                joins += text.matches(needle).count();
            }
        }
    }
    assert_eq!(joins, 1, "concurrent joins under src/hook");
}
