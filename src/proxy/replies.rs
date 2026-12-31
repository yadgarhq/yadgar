//! What the proxy says when it has nothing to forward back.
//!
//! Split out of `proxy.rs` when the file passed its size ceiling. The seam is
//! real rather than a line count: `forward` and `respond` decide WHAT happened,
//! and every function here decides only how to SAY it — which is why they are
//! all pure, and why the wording rules they carry are testable at all.

use serde_json::Value;

/// Re-point a cached response at the request that asked for it.
///
/// A JSON-RPC reply is matched by `id`, so replaying yesterday's response with
/// yesterday's id would be a reply to nothing and the agent would wait forever.
pub(super) fn retarget(cached: &str, id: &Value) -> String {
    match serde_json::from_str::<Value>(cached) {
        Ok(mut v) => {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("id".into(), id.clone());
            }
            v.to_string()
        }
        Err(_) => unreachable_error(id, &"the cached tool list is unreadable"),
    }
}

pub(super) fn parse_error() -> String {
    // id is null: the request could not be parsed, so there is no id to answer.
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": serde_json::Value::Null,
        "error": { "code": -32700, "message": "invalid JSON" },
    })
    .to_string()
}

/// What the gateway said, if it said anything a person can act on.
///
/// ONE FIELD, and the narrowness is the point. A refusal body is an error page as
/// often as it is a JSON-RPC error, and an error page is what got cached and
/// served back forever — so anything that is not `error.message` of parseable
/// JSON is dropped exactly as before.
pub(super) fn gateway_message(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .get("error")?
        .get("message")?
        .as_str()
        .filter(|m| !m.is_empty())
        .map(str::to_string)
}

/// The gateway answered, and said no.
///
/// Separated from [`unreachable_error`] because the two call for different
/// actions from the person: check the network, or log in again. A 401 reported
/// as "unreachable" sends somebody to look at their wifi.
///
/// THE STATUS AND THE MESSAGE ARE BOTH KEPT. The status is what tells a request
/// that was wrong from a gateway that is down; the message is the only part that
/// says what to change.
///
/// **`run yaadgaar login again` is a GUESS, and it is only offered when the
/// gateway made none of its own.** A 401 can mean the credential expired, and it
/// can equally mean the request never carried an identity the gateway could
/// attest — for which logging in again changes nothing. Printing the gateway's
/// reason and that instruction together hands the person two answers that
/// contradict each other, and the wrong one is the one phrased as an action. So
/// a refusal that came with a reason shows the reason alone.
/// **`unsent_project` IS APPENDED ON A 4xx AND NOWHERE ELSE, and both halves of
/// that are deliberate.** A 5xx is the gateway's own failure, so naming the
/// caller's workspace there sends somebody to edit a file over an outage; and a
/// 401 or 403 already carries the one instruction this function is careful not
/// to double, so a second answer beside it is the exact failure the paragraph
/// above exists to prevent. A 4xx that is neither is a request the gateway found
/// wrong, which is the only case where what this client did or did not send is
/// worth saying.
///
/// It is gated on the CLIENT'S OWN KNOWLEDGE — whether it sent a project —
/// never on reading the gateway's prose. Matching on the refusal text would tie
/// this client to wording the gateway is free to change, and would go silent on
/// the next rephrasing without any test noticing.
pub(super) fn rejected_error(
    id: &Value,
    status: reqwest::StatusCode,
    detail: Option<&str>,
    reason: Option<&str>,
    unsent_project: Option<&str>,
) -> String {
    let credential_was_refused = matches!(
        status,
        reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
    );
    // A PROJECT_* reason on a 401 or 403 is the gateway refusing the PROJECT
    // for a credential it accepted (task 635): logging in again changes
    // nothing, so the text must not say the credential was wrong. It keys on
    // the reason TOKEN, never on the sentence beside it.
    if let Some(reason) = reason.filter(|r| credential_was_refused && is_project_reason(r)) {
        let message = match detail {
            Some(detail) => {
                format!("yadgar gateway refused the project ({status}): {detail} (reason {reason})")
            }
            None => format!("yadgar gateway refused the project ({status}) (reason {reason})"),
        };
        return error_reply(id, &message);
    }
    let message = match (credential_was_refused, detail) {
        (true, Some(detail)) => {
            format!("yadgar gateway rejected the credential ({status}): {detail}")
        }
        (true, None) => {
            format!("yadgar gateway rejected the credential ({status}); run `yaadgaar login` again")
        }
        (false, Some(detail)) => format!("yadgar gateway answered {status}: {detail}"),
        (false, None) => format!("yadgar gateway answered {status}"),
    };
    let message =
        match unsent_project.filter(|_| !credential_was_refused && status.is_client_error()) {
            Some(reason) => format!("{message} — {reason}"),
            None => message,
        };
    error_reply(id, &message)
}

/// A reason token the gateway sends for a project it refused: `PROJECT_`, then
/// upper-case letters, digits and underscores only, so the token is safe to
/// print.
fn is_project_reason(reason: &str) -> bool {
    reason.strip_prefix("PROJECT_").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

fn error_reply(id: &Value, message: &str) -> String {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": -32603, "message": message },
    })
    .to_string()
}

impl super::Outcome {
    /// Replace a 401's reason with the expiry, when the stored one has passed.
    ///
    /// *expired* is the stored expiry ONLY when it is already past
    /// ([`crate::expiry::expired_at`]); the caller reads the clock, so this
    /// stays pure. A 401 after the expiry is the expiry, whatever else the
    /// gateway said (ADR-0972 (3)). A 403 is a live credential refused a verb,
    /// and is never relabelled.
    pub(super) fn naming_expiry(self, expired: Option<&str>) -> Self {
        match (self, expired) {
            (Self::Rejected(status, _, reason), Some(at))
                if status == reqwest::StatusCode::UNAUTHORIZED =>
            {
                Self::Rejected(status, Some(crate::expiry::expired_sentence(at)), reason)
            }
            (outcome, _) => outcome,
        }
    }
}

pub(super) fn unreachable_error(id: &Value, e: &dyn std::fmt::Display) -> String {
    // -32603 internal error, and the message names the GATEWAY rather than
    // reporting a tool failure. The agent should be able to tell "yadgar is
    // unreachable" from "the tool said no", because only one of them is worth
    // telling the person about.
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": -32603,
            "message": format!("yadgar gateway unreachable: {e}"),
        },
    })
    .to_string()
}

/// The remedy for a refusal whose reason token says the gateway registers no
/// project for the key this client sent (ADR-1784), or `None`.
///
/// Keyed on the TOKEN, never the sentence, for the reason
/// [`super::outcome::gateway_reason`] gives. It names the remedy and leaves
/// running it to the person: no project is ever created automatically.
///
/// `PROJECT_UNREGISTERED_PERSONAL`: the person creates the project.
/// `PROJECT_UNREGISTERED_ORG`: the name is under a seeder root (ADR-1781), so
/// `project create` is refused; an administrator adds it to the seeder
/// registry. `PROJECT_UNRESOLVABLE`: the gateway no longer emits it; no hint.
pub(super) fn create_hint(reason: Option<&str>) -> Option<&'static str> {
    match reason? {
        "PROJECT_UNREGISTERED_PERSONAL" => Some(
            "the gateway registers no project for this workspace. To create your own \
             project for this repository or folder, run `yaadgaar project create` in it, then \
             start a new session",
        ),
        "PROJECT_UNREGISTERED_ORG" => Some(
            "the gateway registers no project for this workspace, and its name is under an \
             organisation namespace that users cannot create projects in. Ask an administrator \
             to add the project to the estate's seeder registry",
        ),
        _ => None,
    }
}
