//! A refusal for the PROJECT is not a refusal of the CREDENTIAL (task 635).
//!
//! The gateway answers 403 with `PROJECT_NOT_MEMBER` or `PROJECT_READ_ONLY` for
//! a credential it accepted. Telling the person the credential was rejected
//! sends them to log in again, which cannot help.

use super::*;
use crate::config::Config;

async fn message_for(status_line: &'static str, body: serde_json::Value) -> String {
    let (addr, _served) =
        crate::testserver::answer_once(status_line, Box::leak(body.to_string().into_boxed_str()))
            .await;
    let dir = crate::testserver::scratch_dir("refusal-project");
    let config = Config::new(&dir, format!("http://{addr}/"), "tok".into());
    let context = Context {
        project: Some("sentinel-org/some-repo".to_string()),
        instance: None,
        directory: None,
    };
    let reply = super::forwarded(
        &reqwest::Client::new(),
        &config,
        &context,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"recall"}}"#,
    )
    .await
    .expect("a request with an id is answered");
    std::fs::remove_dir_all(&dir).ok();
    let v: serde_json::Value = serde_json::from_str(&reply).unwrap();
    v["error"]["message"].as_str().unwrap().to_string()
}

fn refusal(message: &str, reason: Option<&str>) -> serde_json::Value {
    let mut error = json!({"code": -32003, "message": message});
    if let Some(reason) = reason {
        error["data"] = json!({"reason": reason});
    }
    json!({"jsonrpc": "2.0", "id": 1, "error": error})
}

#[tokio::test]
async fn a_project_refusal_on_a_valid_credential_does_not_blame_the_credential() {
    for (reason, detail) in [
        ("PROJECT_NOT_MEMBER", "you are not a member of project q"),
        ("PROJECT_READ_ONLY", "project q is read-only for your team"),
    ] {
        let message = message_for("403 Forbidden", refusal(detail, Some(reason))).await;
        assert!(
            message.contains("refused the project"),
            "{reason}: not named a project refusal: {message}"
        );
        assert!(message.contains("403"), "{reason}: {message}");
        assert!(message.contains(detail), "{reason}: detail lost: {message}");
        assert!(message.contains(reason), "{reason}: reason lost: {message}");
        assert!(
            !message.contains("rejected the credential"),
            "{reason}: blamed the credential: {message}"
        );
        assert!(
            !message.contains("login"),
            "{reason}: offered a login that cannot help: {message}"
        );
    }
}

#[tokio::test]
async fn a_project_refusal_without_a_sentence_still_names_the_reason() {
    let body = json!({"jsonrpc":"2.0","id":1,"error":{"code":-32003,"data":{"reason":"PROJECT_NOT_MEMBER"}}});
    let message = message_for("403 Forbidden", body).await;
    assert!(message.contains("refused the project"), "{message}");
    assert!(message.contains("PROJECT_NOT_MEMBER"), "{message}");
}

#[tokio::test]
async fn a_plain_401_still_says_the_credential_was_rejected() {
    let with_detail = message_for("401 Unauthorized", refusal("token expired", None)).await;
    assert_eq!(
        with_detail,
        "yadgar gateway rejected the credential (401 Unauthorized): token expired"
    );
    let bare = message_for("401 Unauthorized", json!({"unrelated": true})).await;
    assert_eq!(
        bare,
        "yadgar gateway rejected the credential (401 Unauthorized); run `yaadgaar login` again"
    );
}

#[tokio::test]
async fn a_403_with_a_non_project_reason_still_says_the_credential_was_rejected() {
    let message = message_for(
        "403 Forbidden",
        refusal("verb refused", Some("SCOPE_DENIED")),
    )
    .await;
    assert!(message.contains("rejected the credential"), "{message}");
}
