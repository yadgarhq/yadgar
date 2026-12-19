//! The done and dropped tasks, read for the harness sync (#460). Split out of
//! `session_start.rs` when it neared its size ceiling.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::{block_on_bounded, pages, Failure};
use crate::config::Config;
use crate::printable::printable;
use crate::proxy::ToolCaller;

/// How long the read of the done and dropped tasks may take (#460).
///
/// SHORT, because the sync holds its list lock while it waits, and a
/// write-back hook waits at most two seconds for that lock. The listing
/// before it has already warmed the gateway's cold path. A timeout keeps
/// every file, as any failed read does.
pub(super) const CLOSED_DEADLINE: Duration = Duration::from_secs(4); // ADR-0569-EXCEPTION(CC): bounds a read made while the sync holds its list lock; coupled to the warm gateway path, stated above.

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
pub(super) fn closed(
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
