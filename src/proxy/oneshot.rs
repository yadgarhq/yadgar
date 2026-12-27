//! One `tools/call` sent on this client's own behalf, outside `serve`.
//!
//! The `session-start` hook lists the open tasks before the agent has made a
//! single call. It must reach the gateway EXACTLY as `serve` does: the same
//! project derivation, the same `_meta` the gateway refuses a body without, and
//! the same mirrored headers it cross-checks (`-32020 HeaderMismatch`). A second
//! hand-built request would be a second copy of those rules to drift from, so
//! this goes through [`super::forward`] and [`super::session::fill_meta`].

use std::path::Path;

use serde_json::{json, Value};

use super::context::Context;
use super::Outcome;
use crate::config::Config;

/// A client, a config and a workspace, ready to call one tool at a time.
pub(crate) struct ToolCaller {
    client: reqwest::Client,
    config: Config,
    context: Context,
}

impl ToolCaller {
    /// Resolve the workspace at *cwd* the way `serve` resolves it.
    pub(crate) fn new(client: reqwest::Client, config: Config, cwd: &Path) -> Self {
        let context = Context::discover(&config, cwd);
        Self {
            client,
            config,
            context,
        }
    }

    /// A caller that sends NO project header, for a tool the gateway serves
    /// unscoped (`list_projects`). The install id is still sent.
    /// Nothing is derived from any directory, so nothing can be guessed.
    pub(crate) fn unscoped(client: reqwest::Client, config: Config) -> Self {
        let context = Context::unscoped(&config);
        Self {
            client,
            config,
            context,
        }
    }

    /// [`ToolCaller::new`], scoped to *project* rather than to whatever *cwd*
    /// derives. The write-back hooks call under the project the mirror was
    /// written for: an agent that `cd`s into another repository moves the
    /// hook's `cwd`, not the task's project.
    pub(crate) fn for_project(
        client: reqwest::Client,
        config: Config,
        cwd: &Path,
        project: &str,
    ) -> Self {
        let mut caller = Self::new(client, config, cwd);
        caller.context.project = Some(project.to_string());
        caller
    }

    /// The project key the gateway will be told, or `None` when nothing names one.
    pub(crate) fn project(&self) -> Option<&str> {
        self.context.project.as_deref()
    }

    /// Call *name* with *arguments*, and return what the gateway answered.
    ///
    /// No capabilities are declared: this caller is not an MCP host and can act
    /// on none. The empty object is a valid value meaning exactly that.
    pub(crate) async fn call(&self, name: &str, arguments: Value) -> Outcome {
        let envelope = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        });
        let body = super::session::fill_meta(&envelope, &json!({}))
            .unwrap_or_else(|| envelope.to_string());
        super::forward(&self.client, &self.config, &self.context, &body).await
    }

    /// [`ToolCaller::call`], read down to the tool's `structuredContent`.
    pub(crate) async fn call_structured(
        &self,
        name: &str,
        arguments: Value,
    ) -> Result<Value, CallFault> {
        structured(self.call(name, arguments).await)
    }
}

/// Why a tool call produced no `structuredContent`. Each text is the
/// gateway's, RAW: the caller words it and decides how to escape it.
#[derive(Debug)]
pub(crate) enum CallFault {
    /// Not reached at all.
    Unreachable,
    /// Reached and refused at the HTTP level, with the gateway's message.
    Rejected(reqwest::StatusCode, Option<String>),
    /// An answer that is not a JSON-RPC result this caller can read.
    Malformed,
    /// A JSON-RPC error: `error.code` when it is an integer, and
    /// `error.message`.
    Protocol(Option<i64>, String),
    /// `result.isError`: `content[0].text`, or a stand-in when there is none.
    Refused(String),
}

/// One tool call's outcome, read down to its `structuredContent`.
pub(crate) fn structured(outcome: Outcome) -> Result<Value, CallFault> {
    let body = match outcome {
        Outcome::Answered(body) => body,
        Outcome::Unreachable(_) => return Err(CallFault::Unreachable),
        Outcome::Rejected(status, detail, _) => return Err(CallFault::Rejected(status, detail)),
    };
    let value: Value = serde_json::from_str(&body).map_err(|_| CallFault::Malformed)?;
    if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
        let code = value.pointer("/error/code").and_then(Value::as_i64);
        return Err(CallFault::Protocol(code, message.to_string()));
    }
    let result = value.get("result").ok_or(CallFault::Malformed)?;
    if result.get("isError") == Some(&Value::Bool(true)) {
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("no reason given");
        return Err(CallFault::Refused(text.to_string()));
    }
    result
        .get("structuredContent")
        .cloned()
        .ok_or(CallFault::Malformed)
}
