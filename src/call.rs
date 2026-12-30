//! `yaadgaar call <tool> [<json-object>] [--project <id>]`: send one
//! `tools/call` to the gateway and print the tool's JSON answer (ADR-1648).
//!
//! **IT KNOWS NO TOOL** (D75). The name and the argument object pass through
//! as given, and the answer comes back as the gateway sent it. ADR-1648: "It
//! carries no adr-specific logic." A test reads this file and refuses any
//! served tool name in it, comments included.
//!
//! **NO SECOND HTTP PATH.** The call goes through [`ToolCaller`], the one-shot
//! caller the hooks already use, so it carries the same `_meta`, the same
//! mirrored headers and the same project derivation as `serve`.
//!
//! **THE JSON ANSWER IS `structuredContent`**, written compactly on one line
//! with one newline after it, and nothing else reaches stdout. Every failure
//! writes nothing to stdout, so a script that reads stdout never reads half an
//! answer. Exit 0 is an answer; exit 2 is an argument that is not a JSON
//! object, and no request is sent; exit 1 is every other failure.

use std::io::Write;
use std::path::Path;

use serde_json::Value;

use crate::config::{Config, ConfigError};
use crate::printable::printable;
use crate::proxy::{structured, CallFault, Outcome, ToolCaller};

/// The exit status of an argument that is not a JSON object.
const USAGE: i32 = 2;
/// The exit status of every other failure.
const FAILED: i32 = 1;

/// The arguments of `yaadgaar call`.
#[derive(clap::Args)]
pub(crate) struct Args {
    /// The tool's name, as `tools/list` names it.
    tool: String,

    /// The tool's arguments: one JSON object. `{}` when left out.
    arguments: Option<String>,

    /// Call for this project, not for the one the working directory names.
    #[arg(long)]
    project: Option<String>,
}

/// Run `yaadgaar call` from the process's working directory, with the saved
/// login, and return the exit status.
pub(crate) async fn run(args: Args) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_default();
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    let code = execute(&args, &cwd, Config::load, &mut out, &mut err).await;
    let _ = out.flush();
    code
}

/// [`run`], given its working directory, config and streams, so every path
/// is reachable from a test.
///
/// The argument is checked FIRST: a bad argument sends no request and reads no
/// config. The config is read SECOND: with no saved login there is no
/// gateway to send a request to.
pub(crate) async fn execute(
    args: &Args,
    cwd: &Path,
    config: impl FnOnce() -> Result<Config, ConfigError>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> i32 {
    let arguments = match object(args.arguments.as_deref()) {
        Ok(arguments) => arguments,
        Err(raw) => {
            let _ = writeln!(
                err,
                "yaadgaar call: the argument `{}` is not a JSON object",
                printable(raw)
            );
            return USAGE;
        }
    };
    let caller = match caller(args, cwd, config) {
        Ok(caller) => caller,
        Err(message) => return fail(err, &message),
    };
    match answer(caller.call(&args.tool, arguments).await) {
        Ok(value) => match writeln!(out, "{value}") {
            Ok(()) => 0,
            Err(e) => fail(err, &format!("cannot write the answer: {e}")),
        },
        Err(message) => fail(err, &message),
    }
}

/// The argument object, `{}` when there is none; or the raw text when it is
/// not a JSON object.
fn object(raw: Option<&str>) -> Result<Value, &str> {
    let Some(raw) = raw else {
        return Ok(Value::Object(serde_json::Map::new()));
    };
    match serde_json::from_str::<Value>(raw) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(raw),
    }
}

/// A caller from the saved login: for `--project` when it is given, else for
/// the project the working directory names, as `serve` resolves it.
fn caller(
    args: &Args,
    cwd: &Path,
    config: impl FnOnce() -> Result<Config, ConfigError>,
) -> Result<ToolCaller, String> {
    let config = match config() {
        Ok(config) => config,
        // Its message already names `yaadgaar login`.
        Err(e @ ConfigError::Missing) => return Err(e.to_string()),
        Err(e) => return Err(format!("{e}; run `yaadgaar login` to store a new login")),
    };
    let client = crate::trust::client(config.ca_pem(), Some(crate::proxy::REQUEST_TIMEOUT))
        .map_err(|e| e.to_string())?;
    Ok(match &args.project {
        Some(project) => ToolCaller::for_project(client, config, cwd, project),
        None => ToolCaller::new(client, config, cwd),
    })
}

/// The tool's JSON answer, or what to say on stderr. Gateway text is escaped
/// with [`printable`]: it is not this client's to trust.
fn answer(outcome: Outcome) -> Result<Value, String> {
    let body = match outcome {
        Outcome::Rejected(status, detail, reason) => {
            return Err(rejected(status, detail.as_deref(), reason.as_deref()))
        }
        Outcome::Unreachable(why) => {
            return Err(format!("could not reach the gateway: {}", printable(&why)))
        }
        Outcome::Answered(body) => body,
    };
    // A JSON-RPC error can also arrive with a success status; its reason
    // token is read here, because `structured` keeps only the sentence.
    let reason = serde_json::from_str::<Value>(&body).ok().and_then(|v| {
        v.pointer("/error/data/reason")?
            .as_str()
            .map(str::to_string)
    });
    structured(Outcome::Answered(body)).map_err(|fault| match fault {
        CallFault::Refused(text) => format!("the tool refused the call: {}", printable(&text)),
        CallFault::Protocol(code, message) => format!(
            "the gateway refused the call (code {}): {}{}",
            code.map_or_else(|| "none".to_string(), |c| c.to_string()),
            printable(&message),
            reason.map_or_else(String::new, |r| format!(" (reason {})", printable(&r)))
        ),
        CallFault::Malformed => "the gateway's answer carried no structuredContent".to_string(),
        // An answered outcome is never either of these.
        CallFault::Unreachable | CallFault::Rejected(..) => {
            "the gateway could not be reached".to_string()
        }
    })
}

/// A refusal at the HTTP level: the status, the gateway's message, and the
/// reason token when it sent one.
fn rejected(status: reqwest::StatusCode, detail: Option<&str>, reason: Option<&str>) -> String {
    let mut message = format!("the gateway answered {status}");
    if let Some(detail) = detail {
        message.push_str(&format!(": {}", printable(detail)));
    }
    if let Some(reason) = reason {
        message.push_str(&format!(" (reason {})", printable(reason)));
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        message.push_str("; run `yaadgaar login` again");
    }
    message
}

/// Write *message* to stderr and return [`FAILED`].
fn fail(err: &mut impl Write, message: &str) -> i32 {
    let _ = writeln!(err, "yaadgaar call: {message}");
    FAILED
}

#[cfg(test)]
mod tests;
