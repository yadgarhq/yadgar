//! `yaadgaar call`: what leaves on the wire, what reaches stdout and stderr,
//! and the exit status (adr S8, ADR-1648).
//!
//! The wire tests read bytes off a socket (see `proxy/tests/identity.rs` for
//! why a built request proves nothing). No test reads the real config or
//! calls a real gateway.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Parser as _;
use serde_json::{json, Value};

use super::*;

/// A credential no output may ever contain.
const SENTINEL_TOKEN: &str = "sentinel-token-must-never-print";

const PROJECT: &str = "sentinel-org/no-such-repo";

/// How long to wait for a request that must never arrive.
const SILENCE: Duration = Duration::from_millis(300);

const ANSWER: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"…"}],"structuredContent":{"adrs":[{"number":7,"title":"A \"quoted\" title"}],"next_page_token":""}}}"#;

/// A directory whose `.yadgar/project-id` names [`PROJECT`].
fn workspace(label: &str) -> PathBuf {
    let dir = crate::testserver::scratch_dir(label);
    std::fs::create_dir_all(dir.join(".yadgar")).unwrap();
    std::fs::write(dir.join(".yadgar/project-id"), PROJECT).unwrap();
    dir
}

fn args(tool: &str, arguments: Option<&str>, project: Option<&str>) -> Args {
    Args {
        tool: tool.to_string(),
        arguments: arguments.map(str::to_string),
        project: project.map(str::to_string),
    }
}

/// What one run produced.
struct Run {
    code: i32,
    out: String,
    err: String,
}

/// Run [`execute`] against the gateway at *addr*, from *dir*.
async fn run_at(addr: std::net::SocketAddr, dir: &Path, args: &Args) -> Run {
    let config = Config::new(dir, format!("http://{addr}/"), SENTINEL_TOKEN.into());
    run_with(dir, args, Ok(config)).await
}

async fn run_with(dir: &Path, args: &Args, config: Result<Config, ConfigError>) -> Run {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = execute(args, dir, move || config, &mut out, &mut err).await;
    let run = Run {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    };
    assert!(!run.out.contains(SENTINEL_TOKEN) && !run.err.contains(SENTINEL_TOKEN));
    run
}

/// The request body, after the blank line that ends the head.
fn body_of(request: &str) -> Value {
    let (_, body) = request.split_once("\r\n\r\n").expect("a request body");
    serde_json::from_str(body).expect("a JSON body")
}

/// The value of header *name* in *request*, when it carries one.
fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request.split("\r\n\r\n").next()?.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// The request the stub served, or a failure rather than a hang when none came.
async fn received(served: tokio::task::JoinHandle<String>) -> String {
    tokio::time::timeout(Duration::from_secs(10), served)
        .await
        .expect("the stub received no request")
        .unwrap()
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

// ---- the answer -------------------------------------------------------------

#[tokio::test]
async fn the_tool_and_its_object_go_out_and_the_json_answer_comes_back() {
    let dir = workspace("call-answer");
    let (addr, served) = crate::testserver::answer_once("200 OK", ANSWER).await;
    let run = run_at(
        addr,
        &dir,
        &args("find_adrs", Some(r#"{"statuses":["accepted"]}"#), None),
    )
    .await;

    assert_eq!(run.code, 0, "{}", run.err);
    let request = received(served).await;
    let body = body_of(&request);
    assert_eq!(body["method"], "tools/call");
    assert_eq!(body["params"]["name"], "find_adrs");
    assert_eq!(
        body["params"]["arguments"],
        json!({"statuses":["accepted"]})
    );
    // The tool's JSON answer, followed by ONE newline and nothing else.
    let want: Value =
        serde_json::from_str::<Value>(ANSWER).unwrap()["result"]["structuredContent"].clone();
    assert_eq!(run.out, format!("{want}\n"));
    assert_eq!(run.err, "");
}

#[tokio::test]
async fn exactly_one_request_is_sent() {
    let dir = workspace("call-once");
    let (addr, mut served) =
        crate::testserver::answer_each(vec![("200 OK", ANSWER), ("200 OK", ANSWER)]).await;
    let run = run_at(addr, &dir, &args("find_adrs", Some("{}"), None)).await;

    assert_eq!(run.code, 0, "{}", run.err);
    // The script holds two answers; a second request would finish it.
    assert!(
        tokio::time::timeout(SILENCE, &mut served).await.is_err(),
        "a second request reached the gateway"
    );
}

#[tokio::test]
async fn no_argument_object_sends_the_empty_object() {
    let dir = workspace("call-empty");
    let (addr, served) = crate::testserver::answer_once("200 OK", ANSWER).await;
    let run = run_at(addr, &dir, &args("read_task", None, None)).await;

    assert_eq!(run.code, 0, "{}", run.err);
    let body = body_of(&received(served).await);
    assert_eq!(body["params"]["name"], "read_task");
    assert_eq!(body["params"]["arguments"], json!({}));
}

#[tokio::test]
async fn an_argument_that_is_not_an_object_exits_2_and_sends_nothing() {
    for raw in ["[1]", "x", "\"text\"", "7"] {
        let dir = workspace("call-not-object");
        let (addr, mut served) = crate::testserver::answer_once("200 OK", ANSWER).await;
        let run = run_at(addr, &dir, &args("find_adrs", Some(raw), None)).await;

        assert_eq!(run.code, 2, "{raw}: {}", run.err);
        assert_eq!(run.out, "", "{raw}");
        assert!(
            run.err.contains(raw),
            "{raw}: stderr does not name it: {}",
            run.err
        );
        assert!(
            tokio::time::timeout(SILENCE, &mut served).await.is_err(),
            "{raw}: a request was sent"
        );
    }
}

// ---- the project ------------------------------------------------------------

#[tokio::test]
async fn the_project_flag_names_the_project() {
    let dir = workspace("call-project-flag");
    let (addr, served) = crate::testserver::answer_once("200 OK", ANSWER).await;
    let run = run_at(addr, &dir, &args("find_adrs", None, Some("q"))).await;

    assert_eq!(run.code, 0, "{}", run.err);
    let request = received(served).await;
    assert_eq!(header(&request, "x-yadgar-project"), Some("q"));
}

#[tokio::test]
async fn without_the_flag_the_working_directory_names_the_project() {
    let dir = workspace("call-project-cwd");
    let (addr, served) = crate::testserver::answer_once("200 OK", ANSWER).await;
    let run = run_at(addr, &dir, &args("find_adrs", None, None)).await;

    assert_eq!(run.code, 0, "{}", run.err);
    let request = received(served).await;
    assert_eq!(header(&request, "x-yadgar-project"), Some(PROJECT));
}

// ---- failures ---------------------------------------------------------------

#[tokio::test]
async fn a_tool_error_exits_non_zero_with_its_message_on_stderr() {
    let dir = workspace("call-is-error");
    let answer = r#"{"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"VERSION_MISMATCH: the record moved"}]}}"#;
    let (addr, _served) = crate::testserver::answer_once("200 OK", answer).await;
    let run = run_at(addr, &dir, &args("edit_adr", Some("{}"), None)).await;

    assert_ne!(run.code, 0);
    assert_ne!(run.code, 2, "a refusal is not a usage error");
    assert_eq!(run.out, "");
    assert!(
        run.err.contains("VERSION_MISMATCH: the record moved"),
        "{}",
        run.err
    );
}

#[tokio::test]
async fn a_gateway_refusal_exits_non_zero_with_its_message_and_reason() {
    let dir = workspace("call-refused");
    let body = json!({"jsonrpc":"2.0","id":1,"error":{
        "code":-32003,
        "message":"you are not a member of project q",
        "data":{"reason":"PROJECT_NOT_MEMBER"}
    }})
    .to_string();
    let (addr, _served) = crate::testserver::answer_once("403 Forbidden", leak(body)).await;
    let run = run_at(addr, &dir, &args("find_adrs", None, Some("q"))).await;

    assert_ne!(run.code, 0);
    assert_eq!(run.out, "");
    assert!(
        run.err.contains("you are not a member of project q"),
        "{}",
        run.err
    );
    assert!(run.err.contains("PROJECT_NOT_MEMBER"), "{}", run.err);
}

#[tokio::test]
async fn a_json_rpc_error_with_a_success_status_carries_its_reason_too() {
    let dir = workspace("call-protocol");
    let body = json!({"jsonrpc":"2.0","id":1,"error":{
        "code":-32602,
        "message":"the arguments do not match the schema",
        "data":{"reason":"INVALID_ARGUMENT"}
    }})
    .to_string();
    let (addr, _served) = crate::testserver::answer_once("200 OK", leak(body)).await;
    let run = run_at(addr, &dir, &args("find_adrs", None, None)).await;

    assert_ne!(run.code, 0);
    assert_eq!(run.out, "");
    assert!(
        run.err.contains("the arguments do not match the schema"),
        "{}",
        run.err
    );
    assert!(run.err.contains("INVALID_ARGUMENT"), "{}", run.err);
}

#[tokio::test]
async fn no_answer_exits_non_zero_and_writes_nothing_to_stdout() {
    let dir = workspace("call-no-answer");
    // A port that was bound and released: nothing listens there now.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let run = run_at(addr, &dir, &args("find_adrs", None, None)).await;

    assert_ne!(run.code, 0);
    assert_eq!(run.out, "");
    assert!(run.err.contains("could not reach"), "{}", run.err);
}

#[tokio::test]
async fn an_answer_with_no_json_exits_non_zero() {
    let dir = workspace("call-malformed");
    let answer =
        r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"only text"}]}}"#;
    let (addr, _served) = crate::testserver::answer_once("200 OK", answer).await;
    let run = run_at(addr, &dir, &args("find_adrs", None, None)).await;

    assert_ne!(run.code, 0);
    assert_eq!(run.out, "");
    assert!(run.err.contains("structuredContent"), "{}", run.err);
}

#[tokio::test]
async fn no_saved_login_exits_non_zero_and_names_login() {
    let dir = workspace("call-no-login");
    let run = run_with(
        &dir,
        &args("find_adrs", None, None),
        Err(ConfigError::Missing),
    )
    .await;

    assert_ne!(run.code, 0);
    assert_ne!(run.code, 2, "a missing login is not a usage error");
    assert_eq!(run.out, "");
    assert!(run.err.contains("`yaadgaar login`"), "{}", run.err);
}

// ---- the subcommand knows no tool -------------------------------------------

/// The names in `GATEWAY_TOOLS`, read from the rules tests' source: the
/// fixture is private to that module, and the shipped binary holds no list.
fn gateway_tools() -> Vec<String> {
    let source = include_str!("../install/rules/tests.rs");
    let start = source.find("const GATEWAY_TOOLS").expect("the fixture");
    let list = &source[start..];
    let list = &list[list.find('[').unwrap() + 1..];
    let list = &list[list.find('[').unwrap()..list.find("];").unwrap()];
    let names: Vec<String> = list
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect();
    assert!(names.len() >= 29, "the fixture was not read: {names:?}");
    names
}

#[test]
fn call_rs_names_no_tool_the_gateway_serves() {
    // D75, ADR-1648: "It carries no adr-specific logic."
    let source = include_str!("../call.rs");
    for tool in gateway_tools() {
        assert!(!source.contains(&tool), "src/call.rs names `{tool}`");
    }
}

// ---- the command line -------------------------------------------------------

#[test]
fn the_command_line_reaches_the_call_subcommand() {
    let cli = crate::Cli::try_parse_from(["yaadgaar", "call", "t", r#"{"a":1}"#, "--project", "q"])
        .unwrap();
    let crate::Command::Call(args) = cli.command else {
        panic!("`call` did not parse to the Call subcommand");
    };
    assert_eq!(args.tool, "t");
    assert_eq!(args.arguments.as_deref(), Some(r#"{"a":1}"#));
    assert_eq!(args.project.as_deref(), Some("q"));

    let cli = crate::Cli::try_parse_from(["yaadgaar", "call", "t"]).unwrap();
    let crate::Command::Call(args) = cli.command else {
        panic!("`call` did not parse to the Call subcommand");
    };
    assert_eq!((args.arguments, args.project), (None, None));
}
