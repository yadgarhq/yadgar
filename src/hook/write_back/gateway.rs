//! The gateway half of the write-back hooks: one bounded tool call, and what
//! its failure means. Split from `write_back.rs` along the seam between
//! deciding and calling.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use super::{str_at, Inputs};
use crate::config::ConfigError;
use crate::printable::printable;
use crate::proxy::{CallFault, ToolCaller};

/// Why one call did not land.
pub(super) enum Fault {
    /// yaadgaar answered and refused (`isError: true`): a stale version or an
    /// illegal move. A stale version is read once and then retried, or allowed
    /// with no refresh when the task already holds the value. Any other
    /// refusal refreshes the file from yaadgaar.
    Refused(String),
    /// No answer, or not one about the task. Nothing is refreshed.
    Unreachable(String),
}

pub(super) fn unreachable(why: &str) -> String {
    format!(
        "could not reach yaadgaar ({}); the change was not made. Retry.",
        printable(why)
    )
}

/// A caller for *project*, from the saved login.
pub(super) fn caller(
    inputs: &Inputs,
    project: &str,
    payload: &Value,
) -> Result<ToolCaller, String> {
    let config = match (inputs.config)() {
        Ok(config) => config,
        Err(ConfigError::Missing) => return Err("not logged in; run `yaadgaar login`".into()),
        Err(_) => return Err("the saved login could not be read; run `yaadgaar login`".into()),
    };
    let client = crate::trust::client(config.ca_pem(), Some(inputs.deadline * 2))
        .map_err(|e| e.to_string())?;
    let cwd = str_at(payload, "cwd")
        .map(PathBuf::from)
        .unwrap_or_default();
    Ok(ToolCaller::for_project(client, config, &cwd, project))
}

pub(super) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| unreachable(&format!("could not start: {e}")))
}

pub(super) async fn bounded(
    deadline: Duration,
    work: impl std::future::Future<Output = Result<Value, Fault>>,
) -> Result<Value, Fault> {
    tokio::time::timeout(deadline, work)
        .await
        .unwrap_or_else(|_| {
            Err(Fault::Unreachable(format!(
                "the gateway did not answer within {} s",
                deadline.as_secs()
            )))
        })
}

/// One tool call, and its `structuredContent`.
pub(super) async fn call(caller: &ToolCaller, tool: &str, args: Value) -> Result<Value, Fault> {
    caller
        .call_structured(tool, args)
        .await
        .map_err(|fault| match fault {
            CallFault::Unreachable => Fault::Unreachable("the gateway could not be reached".into()),
            CallFault::Rejected(reqwest::StatusCode::UNAUTHORIZED, _) => Fault::Unreachable(
                "the gateway refused the saved credential; run `yaadgaar login` again".into(),
            ),
            CallFault::Rejected(status, _) => {
                Fault::Unreachable(format!("the gateway answered {status}"))
            }
            CallFault::Malformed => {
                Fault::Unreachable(format!("the gateway's answer to {tool} was not read"))
            }
            CallFault::Protocol(_, message) => {
                Fault::Unreachable(format!("the gateway refused {tool}: {message}"))
            }
            CallFault::Refused(text) => Fault::Refused(format!("{tool}: {text}")),
        })
}
