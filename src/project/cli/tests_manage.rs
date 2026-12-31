//! `project list|forget|rename|archive|unarchive`, against a real socket.

use super::tests::{body_of, Fixture};
use super::*;

type Ran = (Result<(), ProjectError>, String, String);

fn texts(out: Vec<u8>, err: Vec<u8>) -> (String, String) {
    (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

async fn rename(f: &Fixture, addr: std::net::SocketAddr, from: &str, to: &str) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = manage::rename(&f.conn(addr), &f.config_dir, from, to, &mut out, &mut err).await;
    let (out, err) = texts(out, err);
    (result, out, err)
}

async fn status(f: &Fixture, addr: std::net::SocketAddr, verb: manage::Verb, name: &str) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = manage::status(&f.conn(addr), &f.config_dir, verb, name, &mut out, &mut err).await;
    let (out, err) = texts(out, err);
    (result, out, err)
}

fn forget(f: &Fixture, path: &Path) -> Ran {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = manage::forget(&f.config_dir, path, &mut out, &mut err);
    let (out, err) = texts(out, err);
    (result, out, err)
}

#[tokio::test]
async fn archive_posts_the_name_and_leaves_the_map_unchanged() {
    let f = Fixture::new("cli-archive");
    let notes = f.folder("notes");
    f.mapped(&notes, "local/notes");
    let before = f.map_text();
    let answer = r#"{"id":"x","name":"local/notes","kind":"local","status":"archived"}"#;
    let (addr, served) = crate::testserver::answer_once("200 OK", answer).await;

    let (result, out, _) = status(&f, addr, manage::Verb::Archive, "local/notes").await;

    result.unwrap();
    let request = served.await.unwrap();
    assert!(request.starts_with("POST /project/archive "), "{request}");
    assert_eq!(
        body_of(&request),
        serde_json::json!({"name": "local/notes"})
    );
    assert!(
        !request.to_lowercase().contains("x-yadgar-project"),
        "{request}"
    );
    assert_eq!(out, "local/notes  archived\n");
    assert_eq!(f.map_text(), before);
}

#[tokio::test]
async fn unarchive_posts_the_unarchive_route() {
    let f = Fixture::new("cli-unarchive");
    let answer = r#"{"id":"x","name":"local/notes","kind":"local","status":"active"}"#;
    let (addr, served) = crate::testserver::answer_once("200 OK", answer).await;

    let (result, out, _) = status(&f, addr, manage::Verb::Unarchive, "local/notes").await;

    result.unwrap();
    let request = served.await.unwrap();
    assert!(request.starts_with("POST /project/unarchive "), "{request}");
    assert_eq!(
        body_of(&request),
        serde_json::json!({"name": "local/notes"})
    );
    assert_eq!(out, "local/notes  active\n");
}

#[tokio::test]
async fn rename_posts_from_and_to_and_rewrites_the_map_line_that_named_the_old_name() {
    let f = Fixture::new("cli-rename");
    let notes = f.folder("notes");
    let other = f.folder("other");
    f.mapped(&notes, "local/notes");
    f.mapped(&other, "local/other");
    let answer = r#"{"id":"x","name":"local/journal","kind":"local","status":"active"}"#;
    let (addr, served) = crate::testserver::answer_once("200 OK", answer).await;

    let (result, out, err) = rename(&f, addr, "local/notes", "local/journal").await;

    result.unwrap();
    let request = served.await.unwrap();
    assert!(request.starts_with("POST /project/rename "), "{request}");
    assert_eq!(
        body_of(&request),
        serde_json::json!({"from": "local/notes", "to": "local/journal"})
    );
    let folders = f.map_json()["folders"].clone();
    assert_eq!(folders[notes.display().to_string()], "local/journal");
    assert_eq!(folders[other.display().to_string()], "local/other");
    assert_eq!(out, "local/journal\n");
    assert!(err.contains("remapped"), "{err}");
}

#[tokio::test]
async fn a_refused_rename_leaves_the_map_alone() {
    let f = Fixture::new("cli-rename-refused");
    let notes = f.folder("notes");
    f.mapped(&notes, "local/notes");
    let before = f.map_text();
    let (addr, _served) = crate::testserver::answer_once(
        "400 Bad Request",
        r#"{"error":"the project is archived; unarchive it first"}"#,
    )
    .await;

    let message = rename(&f, addr, "local/notes", "local/journal")
        .await
        .0
        .expect_err("refused")
        .to_string();

    assert!(message.contains("unarchive it first"), "{message}");
    assert_eq!(f.map_text(), before);
}

#[test]
fn forget_removes_only_that_line_and_sends_nothing() {
    let f = Fixture::new("cli-forget");
    let notes = f.folder("notes");
    let other = f.folder("other");
    f.mapped(&notes, "local/notes");
    f.mapped(&other, "local/other");

    let (result, out, _) = forget(&f, &notes);

    result.unwrap();
    assert!(out.contains("local/notes"), "{out}");
    assert_eq!(
        f.map_json(),
        serde_json::json!({"version": 2, "folders": {other.display().to_string(): "local/other"}})
    );
}

#[test]
fn forget_of_a_deleted_folder_matches_the_stored_key_after_lexical_normalising() {
    // `canonicalize` fails on a deleted folder; the raw joined path then
    // carried `..` or a trailing `/` and missed the stored key (PX7 N4).
    for (label, spelled) in [
        ("cli-forget-gone-slash", "notes/"),
        ("cli-forget-gone-dotdot", "other/../notes"),
        ("cli-forget-gone-dot", "./notes"),
    ] {
        let f = Fixture::new(label);
        let notes = f.folder("notes");
        f.mapped(&notes, "local/notes");
        std::fs::remove_dir_all(&notes).unwrap();

        let (result, out, _) = forget(&f, &f.root.join(spelled));

        result.unwrap_or_else(|e| panic!("{spelled}: {e}"));
        assert!(out.contains("local/notes"), "{spelled}: {out}");
        assert_eq!(
            f.map_json(),
            serde_json::json!({"version": 2, "folders": {}}),
            "{spelled}"
        );
    }
}

#[cfg(unix)]
#[test]
fn forget_of_a_deleted_folder_under_a_symlinked_parent_matches_the_canonical_key() {
    let f = Fixture::new("cli-forget-gone-link");
    let real = f.folder("real");
    let notes = real.join("notes");
    std::fs::create_dir_all(&notes).unwrap();
    f.mapped(&notes, "local/notes");
    std::os::unix::fs::symlink(&real, f.root.join("link")).unwrap();
    std::fs::remove_dir_all(&notes).unwrap();

    let (result, _, _) = forget(&f, &f.root.join("link/notes"));

    result.unwrap();
}

#[cfg(unix)]
#[test]
fn forget_never_folds_dotdot_past_a_symlink() {
    // `link/../gone` means `<link target's parent>/gone` to the OS. Folding
    // the `..` lexically named `<root>/gone` and removed ITS line instead.
    let f = Fixture::new("cli-forget-dotdot-link");
    let target = f.folder("x/y");
    std::os::unix::fs::symlink(&target, f.root.join("link")).unwrap();
    let gone = f.root.join("gone");
    f.mapped(&gone, "local/gone");
    let before = f.map_text();

    let (result, out, _) = forget(&f, &f.root.join("link/../gone"));

    let message = result.expect_err("a different folder").to_string();
    assert!(message.contains("no map line"), "{message}");
    assert_eq!(out, "");
    assert_eq!(f.map_text(), before);
    // The OS meaning, `<root>/x/gone`, is the folder that IS named.
    let other = f.root.join("x/gone");
    f.mapped(&other, "local/other");
    let (result, out, _) = forget(&f, &f.root.join("link/../gone"));
    result.unwrap();
    assert!(out.contains("local/other"), "{out}");
}

#[test]
fn forget_of_an_unmapped_folder_fails() {
    let f = Fixture::new("cli-forget-none");
    let notes = f.folder("notes");
    let message = forget(&f, &notes).0.expect_err("unmapped").to_string();
    assert!(message.contains("no map line"), "{message}");
}

#[test]
fn a_version_1_map_prints_each_dropped_entry_and_the_next_write_is_version_2() {
    let f = Fixture::new("cli-v1");
    let notes = f.folder("notes");
    std::fs::create_dir_all(&f.config_dir).unwrap();
    std::fs::write(
        f.config_dir.join(crate::project::map::FILE),
        r#"{"version": 1, "projects": {"o/a": "local/u/o/a", "o/b": "local/u/o/b"}}"#,
    )
    .unwrap();

    let (result, _, err) = forget(&f, &notes);

    assert!(result.is_err(), "nothing to forget");
    assert!(err.contains("`o/a` -> `local/u/o/a`"), "{err}");
    assert!(err.contains("`o/b` -> `local/u/o/b`"), "{err}");
    assert_eq!(
        f.map_json(),
        serde_json::json!({"version": 2, "folders": {}})
    );
}

#[tokio::test]
async fn list_prints_owned_rows_with_status_and_marks_a_map_line_not_owned() {
    let f = Fixture::new("cli-list");
    let notes = f.folder("notes");
    let stale = f.folder("stale");
    f.mapped(&notes, "local/notes");
    f.mapped(&stale, "local/gone");
    let page1 = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"projects":[{"name":"local/notes","id":"a","status":"active","kind":"local","access":"owner"},{"name":"yadgarhq/docs","id":"b","status":"active","kind":"project","access":"readWrite"}],"next_page_token":"p2"}}}"#;
    let page2 = r#"{"jsonrpc":"2.0","id":1,"result":{"content":[],"structuredContent":{"projects":[{"name":"m-agahi/site","id":"c","status":"archived","kind":"private","access":"owner"}]}}}"#;
    let (addr, served) =
        crate::testserver::answer_each(vec![("200 OK", page1), ("200 OK", page2)]).await;
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let result = manage::list(&f.conn(addr), &f.config_dir, &mut out, &mut err).await;

    result.unwrap();
    let (out, _) = texts(out, err);
    assert!(out.contains("local/notes  local  active"), "{out}");
    assert!(out.contains("m-agahi/site  private  archived"), "{out}");
    assert!(!out.contains("yadgarhq/docs"), "{out}");
    let notes_line = format!("{} -> local/notes\n", notes.display());
    assert!(out.contains(&notes_line), "{out}");
    let stale_line = format!(
        "{} -> local/gone  (not one of your projects)",
        stale.display()
    );
    assert!(out.contains(&stale_line), "{out}");
    let requests = served.await.unwrap();
    assert_eq!(
        body_of(&requests[1])["params"]["arguments"]["page_token"],
        "p2"
    );
    assert!(!requests[0].to_lowercase().contains("x-yadgar-project"));
}
