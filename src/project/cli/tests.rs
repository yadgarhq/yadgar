//! `project create` against a real socket: what leaves on the wire, what is
//! written, and what is printed.

use std::path::PathBuf;

use super::*;

const TOKEN: &str = "sentinel-token";
const INSTANCE: &str = "sentinel-instance-id";
const PATH: &str = "local/sentinel-uuid/owner/repo";
const CREATED: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"{\"path\":\"local/sentinel-uuid/owner/repo\",\"status\":\"created\",\"kind\":\"private\",\"access\":\"owner\"}"}],"structuredContent":{"path":"local/sentinel-uuid/owner/repo","status":"created","kind":"private","access":"owner"}}}"#;

/// A checkout of `Owner/Repo` on a sentinel host, and an empty config dir.
struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    config_dir: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = crate::testserver::scratch_dir(label);
        let repo = root.join("repo");
        crate::project::tests::repo_with_origin(&repo, "git@sentinel-forge:Owner/Repo.git");
        let config_dir = root.join("config");
        Self {
            root,
            repo,
            config_dir,
        }
    }

    fn config(&self, addr: std::net::SocketAddr) -> Config {
        let mut config = Config::new(&self.config_dir, format!("http://{addr}/"), TOKEN.into());
        config.set_instance(Some(INSTANCE.into()));
        config
    }

    fn map(&self) -> Option<String> {
        std::fs::read_to_string(self.config_dir.join(crate::project::map::FILE)).ok()
    }

    async fn run(
        &self,
        addr: std::net::SocketAddr,
        display_name: Option<&str>,
    ) -> (Result<(), ProjectError>, String, String) {
        self.run_in(&self.repo, addr, display_name).await
    }

    async fn run_in(
        &self,
        cwd: &Path,
        addr: std::net::SocketAddr,
        display_name: Option<&str>,
    ) -> (Result<(), ProjectError>, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let client = reqwest::Client::new();
        let result = execute(
            &client,
            self.config(addr),
            cwd,
            display_name,
            &mut out,
            &mut err,
        )
        .await;
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (result, text(out), text(err))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).ok();
    }
}

fn body_of(request: &str) -> serde_json::Value {
    let (_, body) = request.split_once("\r\n\r\n").expect("a request body");
    serde_json::from_str(body).expect("a JSON body")
}

#[tokio::test]
async fn the_call_is_create_project_with_the_repo_and_no_project_header() {
    let f = Fixture::new("project-cli-wire");
    let (addr, served) = crate::testserver::answer_once("200 OK", CREATED).await;

    let (result, out, _) = f.run(addr, None).await;

    result.expect("a created project");
    let request = served.await.unwrap();
    let body = body_of(&request);
    assert_eq!(body["method"], "tools/call");
    assert_eq!(body["params"]["name"], "create_project");
    assert_eq!(
        body["params"]["arguments"],
        serde_json::json!({"repo": "owner/repo"})
    );
    let head = request.to_lowercase();
    assert!(!head.contains("x-yadgar-project"), "{request}");
    assert!(
        head.contains(&format!("x-yadgar-instance: {INSTANCE}")),
        "{request}"
    );
    assert!(
        head.contains(&format!("authorization: bearer {TOKEN}")),
        "{request}"
    );
    assert_eq!(out, format!("{PATH}\n"));
}

#[tokio::test]
async fn a_display_name_is_sent_beside_the_repo() {
    let f = Fixture::new("project-cli-display");
    let (addr, served) = crate::testserver::answer_once("200 OK", CREATED).await;
    f.run(addr, Some("My Repo")).await.0.unwrap();
    let body = body_of(&served.await.unwrap());
    assert_eq!(
        body["params"]["arguments"],
        serde_json::json!({"repo": "owner/repo", "display_name": "My Repo"})
    );
}

#[tokio::test]
async fn a_success_writes_the_map_and_the_repo_then_resolves_to_it() {
    let f = Fixture::new("project-cli-success");
    let (addr, _served) = crate::testserver::answer_once("200 OK", CREATED).await;

    let (result, _, err) = f.run(addr, None).await;

    result.unwrap();
    assert_eq!(
        crate::project::map::lookup(&f.config_dir, "owner/repo")
            .unwrap()
            .as_deref(),
        Some(PATH)
    );
    assert_eq!(
        crate::project::derive(&f.repo, &f.config_dir).as_deref(),
        Some(PATH)
    );
    assert!(err.contains("mapped `owner/repo`"), "{err}");
    assert!(!err.contains("project-id"), "{err}");
}

#[tokio::test]
async fn a_refusal_is_printed_escaped_and_nothing_is_written() {
    let f = Fixture::new("project-cli-refused");
    let (addr, _served) = crate::testserver::answer_once(
        "200 OK",
        r#"{"jsonrpc":"2.0","id":1,"result":{"isError":true,"content":[{"type":"text","text":"quota \u001b[31mexceeded"}]}}"#,
    )
    .await;

    let (result, out, _) = f.run(addr, None).await;

    let message = result.expect_err("a refusal").to_string();
    assert!(message.contains("quota \\u{1b}[31mexceeded"), "{message}");
    assert!(!message.contains('\u{1b}'), "{message:?}");
    assert!(message.contains("nothing was written"), "{message}");
    assert_eq!(out, "");
    assert_eq!(f.map(), None);
}

#[tokio::test]
async fn a_protocol_error_is_named_escaped_and_nothing_is_written() {
    let f = Fixture::new("project-cli-protocol");
    let (addr, _served) = crate::testserver::answer_once(
        "200 OK",
        r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"unknown \u001b tool"}}"#,
    )
    .await;

    let message = f.run(addr, None).await.0.expect_err("an error").to_string();

    assert!(
        message.contains("the gateway refused create_project: unknown \\u{1b} tool"),
        "{message}"
    );
    assert_eq!(f.map(), None);
}

#[tokio::test]
async fn a_success_without_a_usable_path_is_refused_and_nothing_is_written() {
    for (label, body) in [
        (
            "project-cli-no-path",
            r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"status":"created"}}}"#,
        ),
        (
            "project-cli-bad-path",
            r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"path":"local/x\u202e/y"}}}"#,
        ),
    ] {
        let f = Fixture::new(label);
        let (addr, _served) = crate::testserver::answer_once("200 OK", body).await;
        let message = f.run(addr, None).await.0.expect_err(label).to_string();
        assert!(message.contains("no usable project path"), "{message}");
        assert_eq!(f.map(), None, "{label}");
    }
}

#[tokio::test]
async fn no_origin_is_a_clear_refusal_and_nothing_is_sent() {
    // Port 1: a request would fail as unreachable, not as "no origin".
    let f = Fixture::new("project-cli-no-origin");
    let bare = f.root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    let addr: std::net::SocketAddr = "127.0.0.1:1".parse().unwrap();

    let error = f.run_in(&bare, addr, None).await.0.expect_err("no origin");

    assert!(matches!(error, ProjectError::NoOrigin(_)), "{error}");
    let message = error.to_string();
    assert!(message.contains("no usable `origin`"), "{message}");
    assert!(message.contains("nothing was sent"), "{message}");
    assert_eq!(f.map(), None);
}

#[tokio::test]
async fn a_repeat_is_idempotent() {
    let f = Fixture::new("project-cli-repeat");
    let (addr, served) =
        crate::testserver::answer_each(vec![("200 OK", CREATED), ("200 OK", CREATED)]).await;

    let (first, out1, _) = f.run(addr, None).await;
    let map1 = f.map();
    let (second, out2, err2) = f.run(addr, None).await;

    first.unwrap();
    second.unwrap();
    assert_eq!(served.await.unwrap().len(), 2);
    assert_eq!(out1, out2);
    assert_eq!(f.map(), map1);
    assert_eq!(
        crate::project::map::load(&f.config_dir).unwrap().len(),
        1,
        "{map1:?}"
    );
    assert!(err2.contains("already mapped"), "{err2}");
}

#[tokio::test]
async fn a_project_id_file_is_noted_as_still_winning() {
    let f = Fixture::new("project-cli-marker");
    std::fs::create_dir_all(f.repo.join(".yadgar")).unwrap();
    std::fs::write(f.repo.join(".yadgar/project-id"), "sentinel/marker\n").unwrap();
    let (addr, _served) = crate::testserver::answer_once("200 OK", CREATED).await;

    let (result, out, err) = f.run(addr, None).await;

    result.unwrap();
    assert_eq!(out, format!("{PATH}\n"));
    assert!(
        err.contains("`sentinel/marker`") && err.contains("still wins"),
        "{err}"
    );
}

#[tokio::test]
async fn an_empty_project_id_file_is_not_noted() {
    // An empty file falls through in `derive`, so a note would be false.
    let f = Fixture::new("project-cli-empty-marker");
    std::fs::create_dir_all(f.repo.join(".yadgar")).unwrap();
    std::fs::write(f.repo.join(".yadgar/project-id"), "  \n").unwrap();
    let (addr, _served) = crate::testserver::answer_once("200 OK", CREATED).await;

    let (result, _, err) = f.run(addr, None).await;

    result.unwrap();
    assert!(!err.contains("still wins"), "{err}");
}

#[tokio::test]
async fn a_malformed_map_is_refused_before_anything_is_sent() {
    // Port 1: a request would fail as unreachable, not as a map refusal.
    let f = Fixture::new("project-cli-bad-map");
    std::fs::create_dir_all(&f.config_dir).unwrap();
    std::fs::write(f.config_dir.join(crate::project::map::FILE), "not json").unwrap();
    let addr: std::net::SocketAddr = "127.0.0.1:1".parse().unwrap();

    let (result, out, _) = f.run(addr, None).await;

    let error = result.expect_err("a malformed map");
    assert!(matches!(error, ProjectError::Map(_)), "{error}");
    assert!(error.to_string().contains("refusing to touch"), "{error}");
    assert_eq!(out, "");
    assert_eq!(f.map().as_deref(), Some("not json"));
}

#[tokio::test]
async fn a_hostile_origin_is_printed_escaped() {
    let f = Fixture::new("project-cli-hostile-origin");
    let hostile = f.root.join("hostile");
    crate::project::tests::repo_with_origin(
        &hostile,
        "git@sentinel-forge:Owner/Re\u{1b}[31mpo.git",
    );
    let (addr, _served) = crate::testserver::answer_once("200 OK", CREATED).await;

    let (result, _, err) = f.run_in(&hostile, addr, None).await;

    result.unwrap();
    assert!(!err.contains('\u{1b}'), "{err:?}");
    assert!(err.contains("`owner/re\\u{1b}[31mpo`"), "{err}");
}
