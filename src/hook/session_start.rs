//! `yaadgaar hook session-start` — the open tasks, in front of the agent before
//! its first prompt (ADR-0992).
//!
//! ADR-0992 moves task tracking for `yadgarhq/*` projects to yaadgaar, and makes
//! a SessionStart hook that prints the open tasks a precondition of the cutover:
//! the memory engine stops seeding its own task list for those projects, and
//! without this hook a session would start knowing of no tasks at all.
//!
//! ## Which sessions it speaks in
//!
//! `yaadgaar install` registers this hook for EVERY session, while ADR-0992
//! moves only the projects yaadgaar holds; every other project keeps its own
//! ledger. THE GATEWAY'S PROJECT REGISTRY IS THE SCOPE: a session whose
//! directory names no project, or names one the gateway answers is not
//! registered (`error.data.reason` `PROJECT_UNRESOLVABLE` or
//! `PROJECT_UNREGISTERED_ORG` on a 400), gets NO OUTPUT AT ALL. One exception:
//! `PROJECT_UNREGISTERED_PERSONAL` means the session sent a private `local/`
//! path, so it gets ONE line naming `yaadgaar project create` (ADR-1767), and
//! still no list. Only a registered project gets the list and the line saying
//! its tasks live in yaadgaar.
//!
//! ## What reaches the agent
//!
//! In scope, ONE JSON OBJECT ON STDOUT, exit 0:
//! `{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":…}}`.
//! Claude Code adds `additionalContext` to the session's context (Claude Code
//! hooks reference, "SessionStart" decision control). Stderr on exit 0 is shown
//! to nobody, so the failure notice goes through the same channel as the list:
//! a notice the agent never sees cannot tell it to ask the user.
//!
//! ## It never stops a session
//!
//! This handler cannot refuse anything. Not logged in, a gateway that is down,
//! slow, refusing or answering garbage, and a panic all end in the same place:
//! a NEUTRAL notice that the tasks could not be loaded. Neutral because the
//! scope is unknown then — it tells the agent to ask the user if this
//! project's tasks are tracked in yaadgaar, and claims neither that they are
//! nor that no other ledger may be used. The exit status is 0 in every case.
//!
//! **THE CREDENTIAL NEVER APPEARS IN THE OUTPUT.** It travels in the
//! `Authorization` header via [`crate::proxy::ToolCaller`] and nowhere else, and
//! a config that cannot be read is reported by its existence, not its contents.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::config::{Config, ConfigError};
use crate::printable::printable;
use crate::proxy::{Outcome, ToolCaller};

/// The handler name, as `settings.json` invokes it and `MANAGED_HOOKS` lists it.
pub const NAME: &str = "session-start";

/// How long the whole listing may take, every page included.
///
/// TWELVE SECONDS, and the floor is the gateway's own cold path, not a guess:
/// an attestation cache miss costs up to 5 s and the task dial up to 4 s (see
/// the arithmetic beside `proxy::REQUEST_TIMEOUT`), so anything under ~9 s fails
/// the first session after the gateway's cache goes cold — on a healthy
/// gateway. The 3 s above that covers the TLS handshake and task's own answer.
/// It stays far below Claude Code's own timeout for a command hook, and it is
/// paid only when the gateway is slow: a refused connection fails at once.
pub const DEADLINE: Duration = Duration::from_secs(12); // ADR-0569-EXCEPTION(CC): bounds the session-start wait; coupled to the gateway's cold tools/call path, stated above.

/// task-db's own maximum page (D56), so the count takes as few calls as it can.
const PAGE_SIZE: u64 = 500;

/// Pages read before the count is reported as a lower bound instead.
const MAX_PAGES: usize = 20;

/// The gateway's `error.data.reason` tokens that mean its registry names no
/// project for this workspace (`gateway/src/project.rs`, `Reason::token`), and
/// so that this session is outside yaadgaar's scope.
///
/// NOT EVERY `PROJECT_` TOKEN. `PROJECT_REGISTRY_UNAVAILABLE` is an outage
/// (503) and says nothing about scope; `PROJECT_NOT_MEMBER`, `PROJECT_INVALID`
/// and `PROJECT_ARCHIVED` refuse a project that may well be in scope. Those get
/// the neutral notice.
const OUT_OF_SCOPE: [&str; 3] = [
    "PROJECT_UNRESOLVABLE",
    "PROJECT_UNREGISTERED_ORG",
    "PROJECT_UNREGISTERED_PERSONAL",
];

/// One task, in the summary shape the gateway answers with.
///
/// `id` and `version` are OPTIONAL and loosely typed on purpose: the banner is
/// rendered from `number`, `status` and `title` alone, and a row whose id or
/// version is missing or of an unexpected type must still render. The harness
/// sync skips such a row instead (see [`Row::task`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Row {
    pub number: i64,
    pub status: String,
    pub title: String,
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub version: Option<Value>,
}

impl Row {
    /// This row as the harness sync reads it.
    pub fn task(&self) -> crate::harness::sync::Task {
        crate::harness::sync::Task {
            urn: self.id.as_ref().and_then(Value::as_str).map(str::to_string),
            number: self.number,
            title: self.title.clone(),
            status: self.status.clone(),
            version: self.version.as_ref().and_then(Value::as_u64),
        }
    }
}

/// Every open task the listing reached.
#[derive(Debug, PartialEq, Eq)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// `false` when [`MAX_PAGES`] stopped the paging: the count is then a floor.
    pub complete: bool,
}

/// Why the tasks could not be loaded. Each says so in words a person can act on.
#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("not logged in (run `yaadgaar login`)")]
    NotLoggedIn,
    /// The path only: the file's contents may hold the credential.
    #[error("the saved login in {0} could not be read (run `yaadgaar login` again)")]
    BadConfig(String),
    #[error("{0}")]
    Gateway(String),
    #[error("the gateway did not answer within {0} s")]
    TimedOut(u64),
    /// Not a failure to report: the gateway's registry names no project here,
    /// so the session is out of scope and the hook prints nothing.
    #[error("the gateway registers no project for this workspace")]
    Unregistered,
    /// [`Failure::Unregistered`] for a private path: the one hint line instead.
    #[error("the gateway holds no private project for this workspace")]
    UnregisteredPersonal,
}

/// The JSON object Claude Code reads from a SessionStart hook's stdout.
pub fn hook_output(context: &str) -> String {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": context,
        }
    })
    .to_string()
}

/// The context text when the tasks could not be loaded and the scope is unknown.
///
/// NEUTRAL: no ledger line and no "use no other ledger". Whether this project's
/// tasks live in yaadgaar is exactly what could not be found out. The reason's
/// own full stop is trimmed, so the sentence does not end in two.
pub fn notice(failure: &Failure) -> String {
    let reason = failure.to_string();
    format!(
        "Open tasks could not be loaded from yaadgaar: {}. If this project's tasks are \
         tracked in yaadgaar, ask the user before tracking work; do not move them to \
         another ledger.",
        reason.trim_end_matches('.')
    )
}

/// Every open task for the caller's project, within *deadline*.
pub async fn list(caller: &ToolCaller, deadline: Duration) -> Result<Listing, Failure> {
    let open = pages(caller, &["in_progress", "open", "blocked"]);
    tokio::time::timeout(deadline, open)
        .await
        .unwrap_or(Err(Failure::TimedOut(deadline.as_secs())))
        .map(|(rows, complete)| Listing { rows, complete })
}

/// Follow `next_page_token` until it runs out or [`MAX_PAGES`] is reached.
/// The rows, and `false` when [`MAX_PAGES`] stopped the paging.
async fn pages<R: serde::de::DeserializeOwned>(
    caller: &ToolCaller,
    statuses: &[&str],
) -> Result<(Vec<R>, bool), Failure> {
    let mut rows = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut arguments = json!({
            "statuses": statuses,
            "fields": "summary",
            "page_size": PAGE_SIZE,
        });
        if let Some(t) = &token {
            arguments["page_token"] = json!(t);
        }
        let (mut page, next) = page(caller.call("find_tasks", arguments).await)?;
        rows.append(&mut page);
        match next {
            Some(next) => token = Some(next),
            None => return Ok((rows, true)),
        }
    }
    Ok((rows, false))
}

/// One `find_tasks` answer: its rows, and the token for the next page if any.
fn page<R: serde::de::DeserializeOwned>(
    outcome: Outcome,
) -> Result<(Vec<R>, Option<String>), Failure> {
    let body = match outcome {
        Outcome::Answered(body) => body,
        // reqwest's text names the full gateway URL and nothing more useful, so
        // none of it reaches the model.
        Outcome::Unreachable(_) => {
            return Err(Failure::Gateway("the gateway could not be reached".into()))
        }
        Outcome::Rejected(reqwest::StatusCode::BAD_REQUEST, _, Some(reason))
            if OUT_OF_SCOPE.contains(&reason.as_str()) =>
        {
            return Err(match reason.as_str() {
                "PROJECT_UNREGISTERED_PERSONAL" => Failure::UnregisteredPersonal,
                _ => Failure::Unregistered,
            })
        }
        Outcome::Rejected(reqwest::StatusCode::UNAUTHORIZED, ..) => {
            return Err(Failure::Gateway(
                "the gateway refused the saved credential (run `yaadgaar login` again)".into(),
            ))
        }
        Outcome::Rejected(status, detail, _) => {
            let detail = detail.map(|d| format!(": {}", printable(&d)));
            return Err(Failure::Gateway(format!(
                "the gateway answered {status}{}",
                detail.unwrap_or_default()
            )));
        }
    };
    let malformed = || Failure::Gateway("the gateway's answer was not a task list".into());
    let value: Value = serde_json::from_str(&body).map_err(|_| malformed())?;
    if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
        return Err(Failure::Gateway(format!(
            "the gateway refused find_tasks: {}",
            printable(message)
        )));
    }
    let result = value.get("result").ok_or_else(malformed)?;
    if result.get("isError") == Some(&Value::Bool(true)) {
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("no reason given");
        return Err(Failure::Gateway(format!(
            "find_tasks failed: {}",
            printable(text)
        )));
    }
    let content = result.get("structuredContent").ok_or_else(malformed)?;
    let rows: Vec<R> = serde_json::from_value(content.get("tasks").cloned().unwrap_or_default())
        .map_err(|_| malformed())?;
    let next = content
        .get("next_page_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    Ok((rows, next))
}

/// The context text, from everything the process read, or `None` when this
/// session is out of scope and the hook prints nothing.
///
/// Every input is a PARAMETER — the payload, the config, the process's working
/// directory — so no test reads the real config or calls the live gateway.
/// The working directory is the payload's `cwd` (the session's directory, per
/// the hook contract), falling back to the process's own.
///
/// THE PROJECT IS RESOLVED BEFORE THE LOGIN IS LOOKED AT, so a person who never
/// logged in gets no notice in a directory that names no project.
pub fn context_text(
    payload: Result<Value, String>,
    config: Result<Config, ConfigError>,
    process_cwd: Option<PathBuf>,
    deadline: Duration,
) -> Option<String> {
    context_text_in(
        payload,
        config,
        process_cwd,
        deadline,
        &crate::harness::Env::from_process(),
    )
}

/// [`context_text`], with the process environment the harness adapter reads
/// handed in, so a test never reads the real one (or the real `~/.claude`).
///
/// A listing that loaded gets the banner, then AT MOST ONE harness part
/// ([`crate::harness::adapter::session_line`]): one line, or two when the
/// sync wrote entries and asks for a no-op `TaskUpdate`. Every other harness, and every
/// notice, is exactly what it was before the adapter existed.
pub fn context_text_in(
    payload: Result<Value, String>,
    config: Result<Config, ConfigError>,
    process_cwd: Option<PathBuf>,
    deadline: Duration,
    env: &crate::harness::Env,
) -> Option<String> {
    let payload = payload.ok();
    let cwd = payload
        .as_ref()
        .and_then(|p| p.get("cwd").and_then(Value::as_str).map(PathBuf::from))
        .or(process_cwd)
        .unwrap_or_default();
    crate::project::derive(&cwd, &crate::config::base_dir())?;
    let config = match config {
        Ok(config) => config,
        Err(ConfigError::Missing) => return Some(notice(&Failure::NotLoggedIn)),
        Err(_) => {
            let dir = shown(&crate::config::base_dir());
            return Some(notice(&Failure::BadConfig(dir)));
        }
    };
    // TWICE THE DEADLINE, so the listing's own deadline always fires first and
    // a blackholed gateway reads as "did not answer", not as "unreachable".
    let client = match crate::trust::client(config.ca_pem(), Some(deadline * 2)) {
        Ok(client) => client,
        Err(e) => return Some(notice(&Failure::Gateway(printable(&e.to_string())))),
    };
    let (scope, completion_ttl) = match crate::harness::scope::Settings::from_dir(config.dir()) {
        Ok(s) => (Ok(s.scope), s.completion_ttl),
        Err(e) => (Err(e), crate::harness::scope::COMPLETION_TTL),
    };
    let closed_config = config.clone();
    let caller = ToolCaller::new(client, config, &cwd);
    let project = caller.project()?.to_string();
    let lookup = || {
        closed(
            &closed_config,
            &cwd,
            &project,
            deadline.min(CLOSED_DEADLINE),
        )
    };
    let listed = block_on_bounded(list(&caller, deadline));
    // The registry record (yaadgaar #403), BEFORE the out-of-scope return so
    // an explicit "no such project" lands too. A fault is not an answer, and
    // writes nothing. Independent of the harness kill switch: it is the
    // engine's input, not a write to the harness list.
    let answer = match &listed {
        Ok(_) => Some(crate::registry::Answer::Registered),
        Err(Failure::Unregistered | Failure::UnregisteredPersonal) => {
            Some(crate::registry::Answer::NotRegistered)
        }
        Err(_) => None,
    };
    crate::registry::record(env, &project, answer);
    match listed {
        Ok(listing) => {
            let tasks: Vec<_> = listing.rows.iter().map(Row::task).collect();
            let report = crate::harness::adapter::Report {
                scope,
                project: &project,
                tasks: &tasks,
                complete: listing.complete,
                completion_ttl,
                closed: Some(&lookup),
            };
            let line = crate::harness::adapter::session_report(payload.as_ref(), &report, env);
            let mirrored = line.as_ref().map_or(0, |l| l.mirrored);
            let mut text = render_with(&project, &listing, mirrored);
            if let Some(line) = line {
                text.push('\n');
                text.push_str(&line.text);
            }
            Some(text)
        }
        Err(Failure::Unregistered) => None,
        Err(Failure::UnregisteredPersonal) => Some(render::PERSONAL_HINT.to_string()),
        Err(failure) => Some(notice(&failure)),
    }
}

/// How long the read of the done and dropped tasks may take (#460).
///
/// SHORT, because the sync holds its list lock while it waits, and a
/// write-back hook waits at most two seconds for that lock. The listing
/// before it has already warmed the gateway's cold path. A timeout keeps
/// every file, as any failed read does.
const CLOSED_DEADLINE: Duration = Duration::from_secs(4); // ADR-0569-EXCEPTION(CC): bounds a read made while the sync holds its list lock; coupled to the warm gateway path, stated above.

/// One row of the done and dropped listing: what the sync needs to delete a
/// stale record, and the status the row really carries.
#[derive(Deserialize)]
struct ClosedRow {
    number: i64,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    status: Option<String>,
}

/// The done and dropped tasks a listing for *project* holds, for the harness
/// sync (#460).
///
/// ITS OWN CLIENT AND RUNTIME: the listing's runtime is gone by now, and a
/// connection pooled on it would be dead. Keyed by URN alone: a task id is
/// unique across every project, so a URN in this set names exactly one task
/// that is done or dropped, wherever it lives. Only a row whose own status is
/// done or dropped counts, whatever `statuses` the gateway honoured. A listing
/// that stopped early is still a true answer for every row it holds.
fn closed(
    config: &Config,
    cwd: &Path,
    project: &str,
    deadline: Duration,
) -> Result<crate::harness::sync::Closed, String> {
    let client = crate::trust::client(config.ca_pem(), Some(deadline * 2))
        .map_err(|e| printable(&e.to_string()))?;
    let caller = ToolCaller::for_project(client, config.clone(), cwd, project);
    let read = async {
        tokio::time::timeout(deadline, pages::<ClosedRow>(&caller, &["done", "dropped"]))
            .await
            .unwrap_or(Err(Failure::TimedOut(deadline.as_secs())))
    };
    let (rows, _) = block_on_bounded(read).map_err(|f| f.to_string())?;
    Ok(rows
        .into_iter()
        .filter(|r| matches!(r.status.as_deref(), Some("done" | "dropped")))
        .filter_map(|r| Some((r.id?.as_str()?.to_string(), r.number)))
        .collect())
}

/// Run *work* on a runtime of its own, and leave without waiting for it.
///
/// `shutdown_background`, NOT a drop: dropping a runtime waits for every
/// blocking task, and a DNS lookup is one that nothing can cancel. A hung
/// resolver would hold the hook open after the deadline had already given up.
fn block_on_bounded<T>(
    work: impl std::future::Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::Gateway(format!("could not start: {e}")))?;
    let out = rt.block_on(work);
    rt.shutdown_background();
    out
}

fn shown(path: &Path) -> String {
    printable(&path.display().to_string())
}

/// The whole hook, as the process runs it: read everything, answer at most
/// once. `None` is an out-of-scope session, which gets no output at all.
pub fn run() -> Option<String> {
    let context = context_text(
        super::read_stdin(),
        Config::load(),
        std::env::current_dir().ok(),
        DEADLINE,
    )?;
    Some(hook_output(&context))
}

/// The answer when the hook panicked: the neutral notice, never a refusal.
pub fn panicked(what: &str) -> String {
    let failure = Failure::Gateway(format!("the hook failed ({})", printable(what)));
    hook_output(&notice(&failure))
}

#[path = "session_start/render.rs"]
mod render;
#[cfg(test)]
pub use render::render;
pub use render::render_with;
#[cfg(test)]
pub use render::FRAMING;

#[cfg(test)]
#[path = "tests/session_start.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/session_start_harness.rs"]
mod harness_tests;

#[cfg(test)]
#[path = "tests/session_start_registry.rs"]
mod registry_tests;
