//! The `## Blocks` section of `session-start` (block B7): the block read, the
//! ONE concurrent join of the session-start reads, and the cut.
//!
//! ## One join, under one deadline
//!
//! `read_blocks` runs CONCURRENTLY with the task listing, under the hook's
//! one [`super::DEADLINE`]. Run after the listing, it would get what the
//! listing left, and on a cold gateway the listing alone can take about 9 s.
//! After the listing answers, the block read gets [`GRACE`] more and no more:
//! a hung read prints the neutral line instead of holding the hook (#1293).
//! [`read`] holds the only concurrent join of the session-start reads: a
//! later read (the checkpoint) adds its arm here rather than a second join.
//!
//! ## The cut
//!
//! Claude Code caps a SessionStart hook's `additionalContext` at 10,000
//! characters, and past it shows a 2,000-character preview of a file the
//! agent is never asked to read. A resolved set can hold `(3 + k) × 16 KiB`,
//! so the section is cut to [`SHARE`] UTF-8 bytes (checkpoint CQ10 (a)), a
//! bound no character count exceeds. The cut is measured on the RENDERED
//! section, after [`printable`] and the `> ` prefix: `printable` turns one
//! control byte into five or more characters. EVERY CUT FALLS ON A CHARACTER
//! BOUNDARY: one inside a code point panics, and the hook's panic containment
//! then replaces the whole output, the task list included.
//!
//! Whole lines are kept while they fit. The first line that does not fit is
//! dropped whole when it is a block's heading or an ambiguous name, and kept
//! up to the last character boundary that fits when it is a content line,
//! so a block larger than the share still shows its start. Blocks come
//! SYSTEM first, so the cut drops USER blocks first.
//!
//! ## It never stops a session
//!
//! A block read that fails, is refused, answers garbage or misses the
//! deadline is ONE neutral line after the task list. A gateway that does not
//! offer the block tools at all answers "unknown tool", and that prints
//! nothing, as an empty set does (see [`parse`]).

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{block_on_bounded, list, Failure, Listing};
use crate::printable::printable;
use crate::proxy::{CallFault, ToolCaller};

/// The section's share of the 10,000-character cap, in UTF-8 bytes, heading
/// and cut line included (checkpoint CQ10 (a)).
pub(super) const SHARE: usize = 2_000;

/// The last line of a cut section. It names the tool that reads every block.
pub(super) const CUT_LINE: &str = "(cut at 2,000 bytes; call read_blocks for every block)";

const HEADING: &str = "## Blocks";

/// The one line, and no heading, when the blocks could not be loaded.
pub(super) const UNLOADED: &str = "Blocks could not be loaded from yaadgaar at session start.";

/// How long the block read may run on after the listing has answered (#1293).
pub(super) const GRACE: Duration = Duration::from_secs(2);

/// One block, as `read_blocks` answers it (gateway `tools/block/view.rs`).
#[derive(Deserialize)]
struct Block {
    name: String,
    #[serde(default)]
    level: String,
    #[serde(default)]
    content: String,
}

/// A name more than one team defines: not injected (ADR-1691).
#[derive(Deserialize)]
struct Ambiguous {
    name: String,
    #[serde(default)]
    team_ids: Vec<String>,
}

/// The resolved set: the blocks in the module's order, then the ambiguous names.
#[derive(Default, Deserialize)]
pub(super) struct Resolved {
    #[serde(default)]
    blocks: Vec<Block>,
    #[serde(default)]
    ambiguous: Vec<Ambiguous>,
}

/// What the block read came to.
pub(super) enum Read {
    Loaded(Resolved),
    Failed,
}

/// One `read_blocks` answer, read down to its `structuredContent`.
///
/// A gateway that does not offer the block tools (0.22 and earlier, or a
/// deployment with no block module) answers `read_blocks` with JSON-RPC
/// `-32602` `unknown tool: read_blocks`. That is not a failure: there are no
/// blocks to load, so it reads as an empty set and prints nothing. Every other
/// fault, a tool error included, is [`Read::Failed`].
pub(super) fn parse(answer: Result<Value, CallFault>) -> Read {
    match answer {
        Err(CallFault::Protocol(Some(INVALID_PARAMS), message)) if not_offered(&message) => {
            Read::Loaded(Resolved::default())
        }
        answer => answer
            .ok()
            .and_then(|content| serde_json::from_value(content).ok())
            .map_or(Read::Failed, Read::Loaded),
    }
}

/// JSON-RPC "invalid params", the code the gateway gives an unknown tool.
const INVALID_PARAMS: i64 = -32602;

/// Whether *message* is the gateway's unknown-tool refusal for `read_blocks`.
fn not_offered(message: &str) -> bool {
    message.trim().strip_prefix("unknown tool:").map(str::trim) == Some("read_blocks")
}

/// The task listing and the block read, CONCURRENTLY, each under *deadline*.
///
/// The block arm runs on after the listing has answered for [`GRACE`] at
/// most, and never past *deadline* (#1293): a hung `read_blocks` must not hold
/// the task list for the whole deadline. Another arm added here takes the
/// same grace.
pub(super) fn read(caller: &ToolCaller, deadline: Duration) -> (Result<Listing, Failure>, Read) {
    let (listed_tx, listed_rx) = tokio::sync::oneshot::channel::<()>();
    let listing = async {
        let listing = list(caller, deadline).await;
        let _ = listed_tx.send(());
        listing
    };
    let blocks = async {
        let call = tokio::time::timeout(deadline, caller.call_structured("read_blocks", json!({})));
        let grace = async {
            if listed_rx.await.is_ok() {
                tokio::time::sleep(GRACE).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        match first(call, grace).await {
            Some(answer) => answer.map_or(Read::Failed, parse),
            None => Read::Failed,
        }
    };
    let both = async { Ok(tokio::join!(listing, blocks)) };
    block_on_bounded(both).unwrap_or_else(|failure| (Err(failure), Read::Failed))
}

/// *work*'s output, or `None` when *stop* finishes first. *work* wins a tie.
async fn first<T>(
    work: impl std::future::Future<Output = T>,
    stop: impl std::future::Future<Output = ()>,
) -> Option<T> {
    tokio::pin!(work, stop);
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(out) = work.as_mut().poll(cx) {
            return std::task::Poll::Ready(Some(out));
        }
        stop.as_mut().poll(cx).map(|()| None)
    })
    .await
}

/// Add the block part to *text*, the task list: the section, the neutral
/// line, or nothing for an empty set.
pub(super) fn append(text: &mut String, read: &Read) {
    let part = match read {
        Read::Failed => Some(UNLOADED.to_string()),
        loaded => section(loaded),
    };
    if let Some(part) = part {
        text.push_str("\n\n");
        text.push_str(&part);
    }
}

/// The `## Blocks` section, cut to [`SHARE`]; `None` for an empty set or a
/// failed read.
pub(super) fn section(read: &Read) -> Option<String> {
    let Read::Loaded(set) = read else {
        return None;
    };
    if set.blocks.is_empty() && set.ambiguous.is_empty() {
        return None;
    }
    let mut lines = vec![HEADING.to_string()];
    for block in &set.blocks {
        lines.push(format!(
            "- `{}` ({})",
            printable(&block.name),
            printable(&block.level.to_ascii_uppercase())
        ));
        if !block.content.is_empty() {
            // Split BEFORE `printable`, which escapes a line break as text.
            for line in block.content.split('\n') {
                lines.push(format!("> {}", printable(line)));
            }
        }
    }
    for name in &set.ambiguous {
        let teams: Vec<String> = name.team_ids.iter().map(|t| printable(t)).collect();
        lines.push(format!(
            "- `{}`: not injected: defined by teams {}",
            printable(&name.name),
            teams.join(", ")
        ));
    }
    Some(cut(&lines))
}

/// *lines* joined, or, past [`SHARE`], the longest prefix that leaves room for
/// [`CUT_LINE`], then that line.
fn cut(lines: &[String]) -> String {
    let whole = lines.join("\n");
    if whole.len() <= SHARE {
        return whole;
    }
    let budget = SHARE - CUT_LINE.len() - 1;
    let mut out = String::new();
    // Where the last block heading starts, while no content line follows it.
    let mut heading: Option<usize> = None;
    for line in lines {
        let needed = out.len() + usize::from(!out.is_empty()) + line.len();
        if needed <= budget {
            let start = out.len();
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            heading = is_heading(line).then_some(start);
            continue;
        }
        let room = budget.saturating_sub(out.len() + 1);
        let end = boundary(line, room);
        if line.starts_with("> ") {
            if end > 2 {
                out.push('\n');
                out.push_str(&line[..end]);
            } else if let Some(start) = heading {
                // No room for any of its content: a heading never shows alone.
                out.truncate(start);
            }
        }
        break;
    }
    out.push('\n');
    out.push_str(CUT_LINE);
    out
}

/// Whether *line* is a block's heading, ``- `<name>` (<LEVEL>)``.
fn is_heading(line: &str) -> bool {
    line.starts_with("- `") && line.ends_with(')') && !line.contains("`: not injected")
}

/// The last character boundary of *text* at or before byte *at*.
fn boundary(text: &str, at: usize) -> usize {
    let mut end = at.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

#[cfg(test)]
#[path = "../tests/session_start_blocks.rs"]
mod tests;
