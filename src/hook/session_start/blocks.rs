//! The `## Blocks` section of `session-start` (block B7): the block read, the
//! ONE concurrent join of the session-start reads, and the cut.
//!
//! ## One join, under one deadline
//!
//! `read_blocks` runs CONCURRENTLY with the task listing, under the hook's
//! one [`super::DEADLINE`]. Run after the listing, it would get what the
//! listing left, and on a cold gateway the listing alone can take about 9 s.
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
//! deadline is ONE neutral line after the task list. No block service may be
//! deployed at all: the gateway then refuses `read_blocks`, and the line says
//! only that the blocks could not be loaded.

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
#[derive(Deserialize)]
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
pub(super) fn parse(answer: Result<Value, CallFault>) -> Read {
    answer
        .ok()
        .and_then(|content| serde_json::from_value(content).ok())
        .map_or(Read::Failed, Read::Loaded)
}

/// The task listing and the block read, CONCURRENTLY, each under *deadline*.
pub(super) fn read(caller: &ToolCaller, deadline: Duration) -> (Result<Listing, Failure>, Read) {
    let blocks = async {
        tokio::time::timeout(deadline, caller.call_structured("read_blocks", json!({})))
            .await
            .map_or(Read::Failed, parse)
    };
    let both = async { Ok(tokio::join!(list(caller, deadline), blocks)) };
    block_on_bounded(both).unwrap_or_else(|failure| (Err(failure), Read::Failed))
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
    for line in lines {
        let needed = out.len() + usize::from(!out.is_empty()) + line.len();
        if needed <= budget {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            continue;
        }
        let room = budget.saturating_sub(out.len() + 1);
        let end = boundary(line, room);
        if line.starts_with("> ") && end > 2 {
            out.push('\n');
            out.push_str(&line[..end]);
        }
        break;
    }
    out.push('\n');
    out.push_str(CUT_LINE);
    out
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
