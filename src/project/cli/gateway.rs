//! The gateway calls behind `yaadgaar project ...`: the four attested HTTP
//! routes (`POST /project/{create,rename,archive,unarchive}`, gateway
//! v0.17.0) and the `list_projects` tool.
//!
//! Sent as `whoami` sends: the saved credential as `Authorization: Bearer`,
//! the install id as `x-yadgar-instance`, and NO `x-yadgar-project` — these
//! calls make or change a project, so there is none to name yet.

use serde::Deserialize;
use serde_json::{json, Value};

use super::{Conn, ProjectError};
use crate::printable::printable;

/// The fields of the row every route answers that this client reads
/// (`id` and `kind` are answered too).
#[derive(Debug, Clone, Deserialize)]
pub(super) struct Row {
    pub name: String,
    #[serde(default)]
    pub status: String,
    /// Only a create answers it; `true` means the row already existed.
    #[serde(default)]
    pub existed: Option<bool>,
}

impl Row {
    pub fn archived(&self) -> bool {
        self.status == "archived"
    }
}

/// A refusal from the gateway: its words, escaped, and its reason token.
#[derive(Debug)]
pub(super) struct Refusal {
    pub text: String,
    pub token: Option<String>,
}

impl From<Refusal> for ProjectError {
    fn from(refusal: Refusal) -> Self {
        ProjectError::Gateway(refusal.text)
    }
}

/// `POST <gateway><route>` with *body*, and the row it answered.
pub(super) async fn post(conn: &Conn, route: &str, body: &Value) -> Result<Row, Refusal> {
    let config = &conn.config;
    let url = format!("{}{route}", crate::login::normalise(config.gateway_url()));
    let mut builder = conn
        .client
        .post(&url)
        .bearer_auth(config.token())
        .json(body);
    if let Some(instance) = config.instance() {
        builder = builder.header("x-yadgar-instance", instance);
    }
    let response = builder.send().await.map_err(|_| Refusal {
        text: format!("cannot reach {}", printable(&url)),
        token: None,
    })?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    match status {
        s if s.is_success() => usable(&text, route),
        reqwest::StatusCode::UNAUTHORIZED => Err(Refusal {
            text: unauthorised(conn),
            token: None,
        }),
        reqwest::StatusCode::NOT_FOUND => Err(Refusal {
            text: format!("this gateway does not serve /{route} (gateway older than 0.17.0?)"),
            token: None,
        }),
        _ => {
            let words = crate::admin::gateway_error(&text);
            Err(Refusal {
                token: token(&text, &words),
                text: format!("the gateway answered {status}: {words}"),
            })
        }
    }
}

/// The 401 wording: the stored expiry when it has passed (ADR-0972 (3)).
fn unauthorised(conn: &Conn) -> String {
    let stored = conn.config.expires_at();
    match crate::expiry::expired_at(stored, crate::expiry::now()) {
        Some(at) => format!("your credential expired at {at}; run `yaadgaar login`"),
        None => "the gateway refused your saved credential; run `yaadgaar login` again".into(),
    }
}

/// The reason token of a refusal: `reason`, else the `TOKEN:` that starts
/// the store's own text (`PROJECT_NAMESPACE_RESERVED: ...`).
fn token(body: &str, words: &str) -> Option<String> {
    let reason = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_string));
    reason.or_else(|| {
        let (head, _) = words.split_once(':')?;
        let is_token = !head.is_empty()
            && head
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        is_token.then(|| head.to_string())
    })
}

/// The answered row, refused unless its name can be sent as a header and
/// shown as it is: the map hands it to every later session.
fn usable(body: &str, route: &str) -> Result<Row, Refusal> {
    let refuse = |why: String| Refusal {
        text: format!("the gateway's answer to /{route} {why}"),
        token: None,
    };
    let row: Row = serde_json::from_str(body).map_err(|e| refuse(format!("was not read: {e}")))?;
    let name = &row.name;
    let sendable = reqwest::header::HeaderValue::from_str(name).is_ok();
    if name.is_empty() || !sendable || printable(name) != *name {
        return Err(refuse(format!(
            "named no usable project ({:?})",
            printable(name)
        )));
    }
    Ok(row)
}

/// How many `list_projects` pages one listing may read.
const MAX_PAGES: usize = 64; // ADR-0569-EXCEPTION(CB): a bound on a paging loop, not a tunable.

/// Every row `list_projects` answers for the caller, every page.
pub(super) async fn list_projects(conn: &Conn) -> Result<Vec<Value>, ProjectError> {
    let caller = crate::proxy::ToolCaller::unscoped(conn.client.clone(), conn.config.clone());
    let mut rows = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let arguments = match &token {
            Some(t) => json!({ "page_token": t }),
            None => json!({}),
        };
        let page = caller
            .call_structured("list_projects", arguments)
            .await
            .map_err(|f| ProjectError::Gateway(worded(f)))?;
        if let Some(found) = page.get("projects").and_then(Value::as_array) {
            rows.extend(found.iter().cloned());
        }
        token = page
            .get("next_page_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        if token.is_none() {
            return Ok(rows);
        }
    }
    Err(ProjectError::Gateway(format!(
        "list_projects answered more than {MAX_PAGES} pages; stopped"
    )))
}

/// A `list_projects` fault, in words. Every gateway-written text is escaped.
fn worded(fault: crate::proxy::CallFault) -> String {
    use crate::proxy::CallFault;
    match fault {
        CallFault::Unreachable => "cannot reach the gateway".into(),
        CallFault::Rejected(reqwest::StatusCode::UNAUTHORIZED, _) => {
            "the gateway refused your saved credential; run `yaadgaar login` again".into()
        }
        CallFault::Rejected(status, detail) => {
            let detail = detail.map(|d| format!(": {}", printable(&d)));
            format!(
                "the gateway answered {status}{}",
                detail.unwrap_or_default()
            )
        }
        CallFault::Malformed => "the gateway's answer to list_projects was not read".into(),
        CallFault::Protocol(_, message) => {
            format!("the gateway refused list_projects: {}", printable(&message))
        }
        CallFault::Refused(text) => format!("list_projects failed: {}", printable(&text)),
    }
}

/// A row's string field, or `""`.
pub(super) fn field<'v>(row: &'v Value, key: &str) -> &'v str {
    row.get(key).and_then(Value::as_str).unwrap_or("")
}
