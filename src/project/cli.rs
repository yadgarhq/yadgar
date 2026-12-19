//! `yaadgaar project create` — create the caller's own private project for
//! this repository, and remember it (ADR-1767).
//!
//! The gateway's `create_project {repo, display_name?}` creates
//! `local/<caller-uuid>/<owner>/<repo>` and answers its path; a repeat answers
//! the same row. This command derives `<owner>/<repo>` from the working
//! directory's `origin` exactly as [`super::derive`] does, calls the tool, and
//! writes the answer into the project map, so every later session in any clone
//! or worktree of the repository names that project.
//!
//! **NOTHING IS GUESSED.** No origin is a refusal before anything is sent: a
//! project created for a name this command made up is a project nobody asked
//! for (ADR-0227). A project map that will not load is refused before the call
//! too, so no project is created whose path cannot be written down. It is
//! never run automatically; a person runs it.
//!
//! **THE CALL CARRIES NO `x-yadgar-project`.** The tool is unscoped: it is how
//! a project comes to exist, so there is no project to name yet.

use std::path::Path;

use clap::Subcommand;
use serde_json::{json, Value};

use crate::config::Config;
use crate::printable::printable;
use crate::proxy::{CallFault, ToolCaller};

/// The gateway tool this command calls.
const TOOL: &str = "create_project";

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// Create your own private project for this repository, and use it.
    ///
    /// Reads the repository's `origin`, asks the gateway to create
    /// `local/<your uuid>/<owner>/<repo>` (a repeat returns the same project),
    /// and records it in `project-map.json` in the client config directory.
    /// Every clone and worktree with the same origin then uses it. A
    /// `.yadgar/project-id` file still wins over the map.
    Create {
        /// A display name for the project, sent to the gateway as is.
        #[arg(long = "display-name")]
        display_name: Option<String>,
    },
}

/// Why `project create` failed.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    #[error(transparent)]
    Trust(#[from] crate::trust::TrustError),
    #[error("cannot determine the current directory: {0}")]
    Cwd(std::io::Error),
    #[error(
        "{0} has no usable `origin` remote, so there is no repository to name; nothing \
         was sent. Run this in a checkout whose `origin` names the repository."
    )]
    NoOrigin(String),
    #[error("{0}; nothing was written")]
    Gateway(String),
    #[error("{0}")]
    Map(String),
    #[error("cannot write to the terminal: {0}")]
    Output(#[from] std::io::Error),
}

/// Run a `project` subcommand in the current directory.
pub async fn run(command: ProjectCommand) -> Result<(), ProjectError> {
    let ProjectCommand::Create { display_name } = command;
    let config = Config::load()?;
    let client = crate::trust::client(config.ca_pem(), Some(crate::proxy::REQUEST_TIMEOUT))?;
    let cwd = std::env::current_dir().map_err(ProjectError::Cwd)?;
    execute(
        &client,
        config,
        &cwd,
        display_name.as_deref(),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
    .await
}

/// [`run`], given its client, config, directory and streams, so every path is
/// reachable from a test. The map lives in `config.dir()`.
async fn execute(
    client: &reqwest::Client,
    config: Config,
    cwd: &Path,
    display_name: Option<&str>,
    stdout: &mut dyn std::io::Write,
    stderr: &mut dyn std::io::Write,
) -> Result<(), ProjectError> {
    let repo = super::canonical_origin(cwd)
        .ok_or_else(|| ProjectError::NoOrigin(printable(&cwd.display().to_string())))?;
    let mut arguments = json!({ "repo": repo });
    if let Some(name) = display_name {
        arguments["display_name"] = json!(name);
    }
    let dir = config.dir().to_path_buf();
    // A MAP THAT WILL NOT LOAD IS REFUSED BEFORE THE CALL, so nothing is sent
    // for an answer that could not be written.
    super::map::load(&dir).map_err(ProjectError::Map)?;
    let caller = ToolCaller::unscoped(client.clone(), config);
    let answer = caller
        .call_structured(TOOL, arguments)
        .await
        .map_err(|f| ProjectError::Gateway(worded(f)))?;
    let path = usable_path(&answer)?;
    let changed = super::map::insert(&dir, &repo, path).map_err(ProjectError::Map)?;

    if let Some(id) = super::project_id_file(cwd).filter(|id| !id.is_empty()) {
        writeln!(
            stderr,
            "note: a `.yadgar/project-id` above this directory names `{}`; it still wins \
             over the map here",
            printable(&id)
        )?;
    }
    let file = dir.join(super::map::FILE);
    let verb = if changed { "mapped" } else { "already mapped" };
    writeln!(
        stderr,
        "{verb} `{}` to it in {}; a new session in any checkout of it uses it",
        printable(&repo),
        printable(&file.display().to_string())
    )?;
    writeln!(stdout, "{path}")?;
    Ok(())
}

/// The project path in a success, refused unless it can be sent as a header
/// and shown as it is: the map hands it to every later session.
fn usable_path(answer: &Value) -> Result<&str, ProjectError> {
    let path = answer.get("path").and_then(Value::as_str).unwrap_or("");
    let sendable = reqwest::header::HeaderValue::from_str(path).is_ok();
    if path.is_empty() || !sendable || printable(path) != path {
        return Err(ProjectError::Gateway(format!(
            "the gateway's answer to {TOOL} named no usable project path ({:?})",
            printable(path)
        )));
    }
    Ok(path)
}

/// A fault, in words. Every gateway-written text is escaped.
fn worded(fault: CallFault) -> String {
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
        CallFault::Malformed => format!("the gateway's answer to {TOOL} was not read"),
        CallFault::Protocol(message) => {
            format!("the gateway refused {TOOL}: {}", printable(&message))
        }
        CallFault::Refused(text) => format!("{TOOL} failed: {}", printable(&text)),
    }
}

#[cfg(test)]
#[path = "cli/tests.rs"]
mod tests;
