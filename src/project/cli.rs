//! `yaadgaar project ...` — the one way a project comes to exist, and the
//! commands that manage the caller's own projects (ADR-1784 R4/R5, ADR-1785
//! OQ7-OQ10).
//!
//! - `create` deduces the name: a repository's `.yadgar/project-id` or origin,
//!   a plain folder's `local/<folder name>`. It posts `/project/create` and,
//!   for a folder, adds one line to the project map ([`super::map`]).
//! - `list` shows the caller's own projects and this machine's map lines.
//! - `forget <path>` removes one map line. Nothing is sent.
//! - `rename`, `archive` and `unarchive` post their route; `rename` also
//!   rewrites a map line that named the old name.
//!
//! **THE CALLS ARE HTTP, NOT MCP TOOLS.** `create_project` left the gateway's
//! catalogue (R4); the four routes are attested like `/auth/whoami`, so no
//! agent's tool list names them. `list` reads the `list_projects` tool, which
//! takes no project header.
//!
//! **NOTHING IS GUESSED.** Every refusal this client can decide alone —
//! a guarded folder, an illegal name, a clash, `--name` in a repository —
//! happens before any request, and says what to run instead.

use std::path::{Path, PathBuf};

use clap::Subcommand;

use crate::config::Config;

#[path = "cli/create.rs"]
mod create;
#[path = "cli/gateway.rs"]
mod gateway;
#[path = "cli/manage.rs"]
mod manage;

pub(crate) use create::refused_folder;

#[derive(Subcommand)]
pub enum ProjectCommand {
    /// Create your own project for this repository or folder, and use it.
    ///
    /// In a repository the name is its `.yadgar/project-id`, else its
    /// `origin` (`<owner>/<repo>`). In a plain folder it is
    /// `local/<folder name>`, and the folder is added to `project-map.json`
    /// in the client config directory. A repeat returns the same project.
    Create {
        /// A plain folder's name, as `<segment>` or `local/<segment>`.
        /// Refused in a repository: write `.yadgar/project-id` there instead.
        #[arg(long)]
        name: Option<String>,
        /// Map this folder to the name even when another folder on this
        /// machine maps to it; that other line is removed (a move).
        #[arg(long)]
        join: bool,
        /// Allow a folder inside a folder that is already mapped.
        #[arg(long)]
        nested: bool,
        /// A display name for the project, sent to the gateway as is.
        #[arg(long = "display-name")]
        display_name: Option<String>,
    },
    /// List your own projects and this machine's map lines.
    List,
    /// Remove the map line for one folder. Nothing is sent to the gateway.
    Forget {
        /// The mapped folder.
        path: PathBuf,
    },
    /// Rename one of your own projects; the old name stays as an alias.
    Rename { from: String, to: String },
    /// Archive one of your own projects: reads answer, writes are refused.
    Archive { name: String },
    /// Unarchive one of your own projects.
    Unarchive { name: String },
}

/// Why a `project` command failed. The exit status is non-zero for each.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error(transparent)]
    Config(#[from] crate::config::ConfigError),
    #[error(transparent)]
    Trust(#[from] crate::trust::TrustError),
    #[error("cannot determine the current directory: {0}")]
    Cwd(std::io::Error),
    /// Decided here, before any request: nothing was sent.
    #[error("{0}; nothing was sent")]
    Refused(String),
    #[error("{0}")]
    Gateway(String),
    #[error("{0}")]
    Map(String),
    #[error("cannot write to the terminal: {0}")]
    Output(#[from] std::io::Error),
}

/// A logged-in client, ready to call the gateway.
pub(super) struct Conn {
    pub client: reqwest::Client,
    pub config: Config,
}

impl Conn {
    fn load() -> Result<Self, ProjectError> {
        let config = Config::load()?;
        let client = crate::trust::client(config.ca_pem(), Some(crate::proxy::REQUEST_TIMEOUT))?;
        Ok(Self { client, config })
    }
}

/// Where this command runs: the directory, and the folders `create` refuses.
pub(super) struct Place {
    pub cwd: PathBuf,
    /// `$HOME`, refused as a project folder.
    pub home: Option<PathBuf>,
    /// The temporary directories, refused as project folders.
    pub temp: Vec<PathBuf>,
}

impl Place {
    fn here() -> Result<Self, ProjectError> {
        Ok(Self {
            cwd: std::env::current_dir().map_err(ProjectError::Cwd)?,
            home: dirs::home_dir(),
            temp: vec![PathBuf::from("/tmp"), std::env::temp_dir()],
        })
    }
}

/// Run a `project` subcommand in the current directory.
pub async fn run(command: ProjectCommand) -> Result<(), ProjectError> {
    let dir = crate::config::base_dir();
    let out = &mut std::io::stdout().lock();
    let err = &mut std::io::stderr().lock();
    match command {
        ProjectCommand::Create {
            name,
            join,
            nested,
            display_name,
        } => {
            let args = create::Args {
                name,
                join,
                nested,
                display_name,
            };
            let place = Place::here()?;
            let plan = create::plan(&args, &place, &dir, &mut create::Terminal, err)?;
            create::send(&Conn::load()?, &plan, &dir, out, err).await
        }
        ProjectCommand::List => manage::list(&Conn::load()?, &dir, out, err).await,
        ProjectCommand::Forget { path } => {
            let cwd = std::env::current_dir().map_err(ProjectError::Cwd)?;
            manage::forget(&dir, &cwd.join(path), out, err)
        }
        ProjectCommand::Rename { from, to } => {
            manage::rename(&Conn::load()?, &dir, &from, &to, out, err).await
        }
        ProjectCommand::Archive { name } => {
            manage::status(&Conn::load()?, &dir, manage::Verb::Archive, &name, out, err).await
        }
        ProjectCommand::Unarchive { name } => {
            manage::status(
                &Conn::load()?,
                &dir,
                manage::Verb::Unarchive,
                &name,
                out,
                err,
            )
            .await
        }
    }
}

/// The map in *dir*, after printing each dropped version 1 entry on *err*.
pub(super) fn load_map(
    dir: &Path,
    err: &mut dyn std::io::Write,
) -> Result<super::map::Map, ProjectError> {
    let map = super::map::load(dir).map_err(ProjectError::Map)?;
    write!(err, "{}", super::map::dropped_notice(&map))?;
    Ok(map)
}

/// Whether two project names are the same name: names are case-insensitive.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
#[path = "cli/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cli/tests_manage.rs"]
mod tests_manage;
