//! The workspace facts a credential cannot carry (ADR-0511).
//!
//! Split out of `proxy.rs` when the file passed its size ceiling, along the seam
//! that was already there: everything else in that module is about forwarding a
//! message, and this is about WHERE the person forwarding it is sitting.

use std::path::{Path, PathBuf};

use crate::config::Config;

/// The two CONTEXT headers `tools/call` requires (ADR-0511).
///
/// **THERE IS NO `x-yadgar-user`, AND THERE MUST NEVER BE ONE.** The gateway
/// resolves the caller from the bearer token via `iam.ResolveCredential` and
/// mints the `Scope` itself, because a self-asserted username is forgeable by
/// anyone holding any valid token — which is what ADR-0488 exists to prevent.
/// Sending the username this client stores would be the smaller diff and the
/// wrong one; it is stored for display and never leaves the machine.
///
/// These two stay caller-supplied because they are workspace facts no
/// credential can carry: which project the person is working in, and which
/// install this is. A token cannot know which directory somebody is sitting in.
pub(super) const HEADER_PROJECT: &str = "x-yadgar-project";
pub(super) const HEADER_INSTANCE: &str = "x-yadgar-instance";

/// The workspace facts, resolved once per process.
///
/// ONCE, not per request: `serve` is spawned by the agent in the directory it
/// is working in and stays there for the session, so a per-request derivation
/// would shell out to git on the latency-critical path (D25) to answer the same
/// question with the same answer. A moved directory is a new process.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Context {
    /// `owner/repo`, derived exactly as the Python client derives it.
    pub project: Option<String>,
    /// This install's UUID, minted at `install` and stored in `config.json`.
    pub instance: Option<String>,
    /// The directory the project was derived FROM, kept only to say so.
    ///
    /// **IT IS THE ONE FACT NOBODY OUTSIDE THIS PROCESS CAN RECOVER.** `serve`
    /// is spawned by the agent, so the person reading a refusal cannot run `pwd`
    /// to find out where it is sitting — and when the derivation produced
    /// nothing, where it was sitting is the whole of the answer. `None` for a
    /// `Context` that was not discovered, which is only ever a test's.
    pub directory: Option<PathBuf>,
}

impl Context {
    /// Read the project out of the working directory and the instance out of
    /// the config.
    ///
    /// **AN UNRESOLVED VALUE IS OMITTED, NEVER INVENTED.** ADR-0227 deleted
    /// every fallback in the Python client for the reason it gives: a fallback
    /// that cannot fail manufactures a plausible-looking wrong answer, and
    /// nothing downstream can tell it from a real one. A directory with no
    /// project is still a real place to run an agent, so the proxy serves and
    /// the gateway decides what a call without a project may do.
    /// **THE DIRECTORY IS HANDED IN, rather than read here**, and that is the
    /// difference between a test and a hazard. While this read
    /// `std::env::current_dir()` itself, no test could point it anywhere: every
    /// wire test built a `Context` by hand and every derivation test called
    /// `derive` with a path, so NOTHING JOINED THE TWO — deleting the whole
    /// derivation and hardcoding `None` left all 180 tests green, which is the
    /// same shape as the `.bearer_auth(...)` deletion that survived a full
    /// suite. `login::hostname_from` takes its sources as parameters for the
    /// identical reason.
    pub fn discover(config: &Config, cwd: &Path) -> Self {
        let project = sendable(HEADER_PROJECT, crate::project::derive(cwd, config.dir()));
        if project.is_none() {
            // NAMED, rather than "this directory". The warning is read out of a
            // log that may hold several servers' lines, and a message saying
            // "this directory" in a file that cannot show which one is a message
            // nobody can act on.
            tracing::warn!(
                "no project identity for {}: no readable .yadgar/project-id, `origin` \
                 remote or project map line named one (or the project map could not be \
                 read). Calls needing a project will be scoped without one.",
                cwd.display()
            );
        }
        Self {
            project,
            instance: sendable(HEADER_INSTANCE, config.instance().map(str::to_string)),
            directory: Some(cwd.to_path_buf()),
        }
    }

    /// No project, on purpose, and the install id: for a tool the gateway
    /// serves unscoped (`list_projects`). No directory, because none was read.
    pub(super) fn unscoped(config: &Config) -> Self {
        Self {
            project: None,
            instance: sendable(HEADER_INSTANCE, config.instance().map(str::to_string)),
            directory: None,
        }
    }

    /// Why this client sent no project, when it sent none — otherwise `None`.
    ///
    /// **THE STDERR WARNING IS NOT A CHANNEL TO THE PERSON.** `serve` is a stdio
    /// MCP server the agent spawns, and an MCP host discards its stderr. So the
    /// reason above is written where nobody reads it, while the agent is handed
    /// the gateway's refusal alone — "request is missing the X-Yadgar-Project
    /// header" — which is an instruction it cannot follow, because an agent
    /// talking to a proxy sets no headers. Ledger 872 is what that costs: the
    /// refusal was read as the client sending no identity headers at all, which
    /// it does send, and a settled design was reopened on the strength of it.
    ///
    /// **IT SAYS "USABLE" RATHER THAN "NONE FOUND", and the word is load-bearing.**
    /// A project is absent here for two different reasons: nothing named one, or
    /// something named one that [`sendable`] refused. Both end as `None`, and a
    /// reason claiming "nothing named one" would be false for the second.
    ///
    /// **THE SECOND CAUSE IS A KNOWN GAP, not a case this handles well.** The
    /// remedy this offers — write the key into `.yadgar/project-id` — is the
    /// right one for the measured cause and the wrong one for an unsendable
    /// value, where the person has already written the file and the thing to fix
    /// is a line break inside it. What distinguishes them is [`sendable`]'s own
    /// warning, on the stderr this whole function exists because nobody reads.
    /// Closing it properly means carrying the cause rather than only the
    /// absence, and it is deliberately not done here: the case is rare, the
    /// wording stays true for both, and a half-guessed cause in the message
    /// would be worse than a general one.
    pub(super) fn unsent_project(&self) -> Option<String> {
        if self.project.is_some() {
            return None;
        }
        Some(match &self.directory {
            Some(dir) => format!(
                "this client sent no project header: nothing named a usable workspace for \
                 `{dir}`. Run `yaadgaar project create` there (a repository or a plain \
                 folder), or write the project name into `{dir}/.yadgar/project-id`, or \
                 start the agent in a checkout whose `origin` remote names the project.",
                dir = dir.display()
            ),
            // Unreachable from `serve`, which always discovers. Worded so it is
            // still followable rather than truncated, because a message that
            // exists only in a test is one nobody proofreads.
            None => "this client sent no project header: nothing named a usable workspace \
                     for the directory this server was started in. Run `yaadgaar project \
                     create` there (a repository or a plain folder), or write the project \
                     name into its `.yadgar/project-id`, or start the agent in a checkout \
                     whose `origin` remote names the project."
                .to_string(),
        })
    }
}

/// A value that cannot be a header value is no value at all.
///
/// **BOTH FIELDS, not only the project.** `.yadgar/project-id` is a file a
/// person writes and `config.json` is a file a person can edit, so either can
/// end up holding a line break or a null byte. `reqwest` refuses such a value
/// when the request is BUILT, so the WHOLE request fails and the agent is told
/// `yadgar gateway unreachable` — somebody then goes to look at their network
/// over a character in a file. Dropping the value costs one scope and says why,
/// which is a failure that can be diagnosed.
///
/// THE CHECK IS THE HTTP LIBRARY'S OWN, not a hand-written approximation of it.
/// A field value may legitimately carry obs-text and HTAB (RFC 9110 §5.5), so a
/// guard that "obviously" refused everything outside printable ASCII would drop
/// legitimate values — the same failure, pointing the other way.
pub(super) fn sendable(header: &str, value: Option<String>) -> Option<String> {
    let value = value.filter(|v| !v.is_empty())?;
    if reqwest::header::HeaderValue::from_str(&value).is_err() {
        tracing::warn!(
            "{header} cannot carry {value:?} — it holds a line break or a null byte. \
             Fix the file it came from; requests will be sent without that header \
             until then, rather than failing as an outage."
        );
        return None;
    }
    Some(value)
}
