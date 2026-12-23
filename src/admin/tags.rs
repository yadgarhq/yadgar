//! `admin list-tags`, `promote-tag`, `alias-tag` and `retire-tag` (tag S9,
//! yaadgaar #725): an administrator curates the estate tag vocabulary.
//!
//! **NOT MCP TOOLS** (ADR-0492): plain HTTPS routes the gateway serves outside
//! `/`, called with the caller's OWN credential. Authority is the gateway's.
//!
//! **THE CURATION VERBS TAKE TAG IDS, NEVER NAMES** (ADR-1796). `list-tags`
//! prints each name beside its id, so an operator can copy the id.
//!
//! **TWO REFUSALS PASS THROUGH WITH THEIR REASON TOKEN (ADR-1645).** A 409
//! carrying `VERSION_MISMATCH` and a 404 carrying `UNKNOWN_TAG` print the
//! token. The gateway answers every other `tag` refusal as an opaque 503.
//!
//! The client targets the contract of gateway#261.

use std::collections::HashSet;

use clap::{Subcommand, ValueEnum};
use serde::Deserialize;

use super::credentials::post;
use super::{gateway_error, AdminError, Gateway};
use crate::printable::printable;

/// A tag's status, as `--status` spells it. The wire carries it upper-case.
#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum StatusFilter {
    Canonical,
    Proposed,
    Alias,
    Retired,
}

impl StatusFilter {
    fn wire(self) -> &'static str {
        match self {
            Self::Canonical => "CANONICAL",
            Self::Proposed => "PROPOSED",
            Self::Alias => "ALIAS",
            Self::Retired => "RETIRED",
        }
    }
}

/// The four tag curation verbs, flattened into `admin`.
#[derive(Subcommand)]
pub enum TagCommand {
    /// List tags, one row each: name, status, usage count, version, id (tab-separated).
    ///
    /// Calls `/admin/list-tags` with YOUR credential, following every page, so
    /// you must be an administrator. Without `--status` every status is listed.
    /// Each row's id and version are what the other tag verbs take.
    ///
    /// Pages print as they arrive. A later page that fails leaves the rows
    /// already printed on stdout and exits non-zero (1).
    ListTags {
        /// Only tags of this status.
        #[arg(long, value_enum, ignore_case = true)]
        status: Option<StatusFilter>,
    },

    /// Promote a PROPOSED tag to CANONICAL (or an ALIAS back to CANONICAL).
    ///
    /// Calls `/admin/promote-tag` with YOUR credential. The tag must still be
    /// at `--expect-version`, else the change is refused as stale.
    PromoteTag {
        /// The tag's id, `yadgar:tag:<uuidv7>`, as `list-tags` printed it.
        id: String,
        /// The version `list-tags` showed for the tag.
        #[arg(long = "expect-version")]
        expect_version: u64,
    },

    /// Make a tag an ALIAS of a canonical tag.
    ///
    /// Calls `/admin/alias-tag` with YOUR credential. Both arguments are tag
    /// ids. Stored records are never rewritten: readers follow the alias.
    AliasTag {
        /// The id of the tag to alias.
        id: String,
        /// The id of the canonical tag it becomes an alias of.
        #[arg(long = "to")]
        to: String,
        /// The version `list-tags` showed for the tag being aliased.
        #[arg(long = "expect-version")]
        expect_version: u64,
    },

    /// Retire a tag.
    ///
    /// Calls `/admin/retire-tag` with YOUR credential.
    RetireTag {
        /// The tag's id, `yadgar:tag:<uuidv7>`, as `list-tags` printed it.
        id: String,
        /// The version `list-tags` showed for the tag.
        #[arg(long = "expect-version")]
        expect_version: u64,
    },
}

/// One page of `/admin/list-tags`.
#[derive(Debug, Deserialize)]
struct Page {
    tags: Vec<Row>,
    /// Empty on the last page.
    #[serde(default)]
    next_page_token: String,
}

#[derive(Debug, Deserialize)]
struct Row {
    id: String,
    name: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    usage_count: u64,
    /// What `--expect-version` takes (ADR-1804).
    #[serde(default)]
    version: u64,
}

/// What a curation verb answered: `{"meta": {"id", "version"}}`.
#[derive(Debug, Deserialize)]
struct Receipt {
    meta: Meta,
}

#[derive(Debug, Deserialize)]
struct Meta {
    id: String,
    version: u64,
}

pub(super) async fn run(
    command: TagCommand,
    client: &reqwest::Client,
    gateway: &Gateway<'_>,
    stdout: &mut dyn std::io::Write,
) -> Result<(), AdminError> {
    match command {
        TagCommand::ListTags { status } => list(client, gateway, status, stdout).await,
        TagCommand::PromoteTag { id, expect_version } => {
            let id = tag_id(&id)?;
            let body = change(&id, None, expect_version);
            curate(client, gateway, "promote-tag", "promoted", &body, stdout).await
        }
        TagCommand::AliasTag {
            id,
            to,
            expect_version,
        } => {
            let (id, to) = (tag_id(&id)?, tag_id(&to)?);
            let body = change(&id, Some(&to), expect_version);
            curate(client, gateway, "alias-tag", "aliased", &body, stdout).await
        }
        TagCommand::RetireTag { id, expect_version } => {
            let id = tag_id(&id)?;
            let body = change(&id, None, expect_version);
            curate(client, gateway, "retire-tag", "retired", &body, stdout).await
        }
    }
}

/// The id, trimmed, and proven canonical (`yadgar:tag:<lowercase uuid>`, v7 for a minted tag, v5 for a reserved seed tag),
/// as `canonical_user_id` does for a user: nothing is sent for any other form.
fn tag_id(raw: &str) -> Result<String, AdminError> {
    let id = raw.trim();
    if id.is_empty() {
        return Err(AdminError::EmptyTagId);
    }
    let canonical = id
        .strip_prefix("yadgar:tag:")
        .and_then(|rest| uuid::Uuid::parse_str(rest).ok().map(|u| (rest, u)))
        .is_some_and(|(rest, u)| {
            matches!(u.get_version_num(), 5 | 7)
                && u.get_variant() == uuid::Variant::RFC4122
                && u.hyphenated().to_string() == rest
        });
    if canonical {
        Ok(id.to_string())
    } else {
        Err(AdminError::NotCanonicalTagId)
    }
}

/// Most pages `list-tags` follows (ADR-1804). A gateway that sends a fresh
/// token forever must not hold a terminal for ever.
#[cfg(not(test))]
const MAX_PAGES: usize = 10_000;
#[cfg(test)]
const MAX_PAGES: usize = 5;

/// The strict body the gateway accepts, with a FRESH idempotency key: one per
/// invocation, so a repeated command is a new change and a stale version
/// refuses it.
fn change(id: &str, canonical: Option<&str>, expect_version: u64) -> serde_json::Value {
    let mut body = serde_json::json!({
        "id": id,
        "expect_version": expect_version,
        "idempotency_key": uuid::Uuid::new_v4().to_string(),
    });
    if let Some(canonical) = canonical {
        body["canonical_urn"] = serde_json::Value::String(canonical.to_string());
    }
    body
}

async fn list(
    client: &reqwest::Client,
    gateway: &Gateway<'_>,
    status: Option<StatusFilter>,
    stdout: &mut dyn std::io::Write,
) -> Result<(), AdminError> {
    const ROUTE: &str = "list-tags";
    let mut seen = HashSet::new();
    let mut token = String::new();
    let mut pages = 0usize;
    loop {
        let mut body = serde_json::json!({});
        if let Some(status) = status {
            body["status"] = serde_json::Value::String(status.wire().to_string());
        }
        if !token.is_empty() {
            body["page_token"] = serde_json::Value::String(token.clone());
        }
        let (code, text) = post(client, gateway, ROUTE, &body).await?;
        let page: Page = match code {
            c if c.is_success() => serde_json::from_str(&text)
                .map_err(|e| AdminError::MalformedAnswer("a tag page", e.to_string()))?,
            reqwest::StatusCode::NOT_FOUND => return Err(AdminError::RouteAbsent(ROUTE)),
            _ => return Err(refusal(code, &text)),
        };
        for row in &page.tags {
            writeln!(
                stdout,
                "{}\t{}\t{}\t{}\t{}",
                printable(&row.name),
                printable(&row.status),
                row.usage_count,
                printable(&row.version.to_string()),
                printable(&row.id),
            )?;
        }
        if page.next_page_token.is_empty() {
            return Ok(());
        }
        if !seen.insert(page.next_page_token.clone()) {
            return Err(AdminError::RepeatedPageToken);
        }
        token = page.next_page_token;
        pages += 1;
        if pages >= MAX_PAGES {
            return Err(AdminError::TooManyPages(MAX_PAGES));
        }
    }
}

async fn curate(
    client: &reqwest::Client,
    gateway: &Gateway<'_>,
    route: &'static str,
    verb: &str,
    body: &serde_json::Value,
    stdout: &mut dyn std::io::Write,
) -> Result<(), AdminError> {
    let (code, text) = post(client, gateway, route, body).await?;
    if code.is_success() {
        let receipt: Receipt = serde_json::from_str(&text)
            .map_err(|e| AdminError::MalformedAnswer("a tag receipt", e.to_string()))?;
        writeln!(
            stdout,
            "{verb} tag {} (now at version {})",
            printable(&receipt.meta.id),
            receipt.meta.version
        )?;
        return Ok(());
    }
    let reason = reason_of(&text);
    Err(match (code.as_u16(), reason.as_deref()) {
        (409, Some("VERSION_MISMATCH")) => AdminError::TagVersionStale(gateway_error(&text)),
        (404, Some("UNKNOWN_TAG")) => AdminError::UnknownTag(gateway_error(&text)),
        // A 404 without the token is a gateway that does not serve the route.
        (404, _) => AdminError::RouteAbsent(route),
        (503, _) => AdminError::TagUnavailable,
        _ => refusal(code, &text),
    })
}

/// The gateway's `"reason"` token, when the body is JSON and carries one.
fn reason_of(body: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()?
        .get("reason")?
        .as_str()
        .map(str::to_string)
}

fn refusal(code: reqwest::StatusCode, body: &str) -> AdminError {
    match code {
        reqwest::StatusCode::UNAUTHORIZED => AdminError::Refused,
        reqwest::StatusCode::FORBIDDEN => AdminError::TagForbidden(gateway_error(body)),
        reqwest::StatusCode::BAD_REQUEST => AdminError::BadRequest(gateway_error(body)),
        _ => AdminError::Rejected(code, gateway_error(body)),
    }
}

#[cfg(test)]
mod tests;
