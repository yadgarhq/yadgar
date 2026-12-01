//! The calls of one hook invocation: one bounded send, the read-and-retry
//! cycle after a stale `expect_version`, and the refresh that follows any
//! other refusal. Split from `write_back.rs` for its size.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::gateway::{bounded, call, unreachable, Fault};
use super::{str_at, Mirror};
use crate::harness::record::Desired;
use crate::harness::state::Entry;
use crate::harness::sync;
use crate::harness::write_back::{after_mismatch, Stale};
use crate::printable::printable;
use crate::proxy::ToolCaller;

/// What every call of one invocation shares.
pub(super) struct Call<'a> {
    pub rt: &'a tokio::runtime::Runtime,
    pub caller: &'a ToolCaller,
    pub deadline: Duration,
    /// When the invocation's whole budget ends.
    pub until: Instant,
}

/// The time one call may take: the per-call deadline, or what is left of the
/// budget when that is less.
pub(super) fn left(cx: &Call) -> Duration {
    cx.deadline
        .min(cx.until.saturating_duration_since(Instant::now()))
}

/// One send of *tool* with the version *entry* holds, and *extra* arguments.
pub(super) fn send_one(
    cx: &Call,
    m: &Mirror,
    entry: &Entry,
    tool: &str,
    extra: &Value,
) -> Result<Value, Fault> {
    let mut args = json!({ "id": m.urn, "expect_version": entry.version });
    if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
        args.extend(extra.clone());
    }
    cx.rt
        .block_on(bounded(left(cx), call(cx.caller, tool, args)))
}

/// A send was refused with VERSION_MISMATCH (*why*). Read the task once, then
/// retry the refused send and the later ones (*rest*) with the fresh version
/// when each still changes a field that holds the mirrored value. Any other
/// outcome refreshes the file from the answer and refuses.
pub(super) fn cycle(
    cx: &Call,
    m: &mut Mirror,
    entry: &mut Entry,
    rest: &[(&str, Value)],
    why: &str,
) -> Result<(), String> {
    let refused = |outcome: &str| {
        format!(
            "yaadgaar refused the change: {}. The change was not made, and {outcome}.",
            printable(why)
        )
    };
    let read = cx.rt.block_on(bounded(
        left(cx),
        call(cx.caller, "read_task", json!({ "id": m.urn })),
    ));
    let Ok(fresh) = read else {
        return Err(refused(
            "the task could not be refreshed from yaadgaar; retry",
        ));
    };
    let verdicts: Vec<Stale> = rest
        .iter()
        .map(|(tool, extra)| after_mismatch(entry, &m.urn, &fresh, tool, extra))
        .collect();
    let sends = verdicts.iter().filter(|v| **v != Stale::Satisfied).count();
    let affordable = cx.until.saturating_duration_since(Instant::now())
        >= cx.deadline * u32::try_from(sends + 1).unwrap_or(u32::MAX);
    let settled = !verdicts.contains(&Stale::Conflict) && (sends == 0 || affordable);
    if !settled {
        return Err(match apply_fresh(m, &fresh) {
            Ok(()) => {
                refused("the task was refreshed from yaadgaar; re-read it with TaskGet and retry")
            }
            Err(_) => refused("the task could not be refreshed from yaadgaar; retry"),
        });
    }
    // Verdicts hold only for answers apply_fresh accepts, so these reads hold.
    entry.version = fresh["version"].as_u64().unwrap_or(entry.version);
    entry.title = str_at(&fresh, "title").unwrap_or(&entry.title).to_string();
    entry.status = str_at(&fresh, "status")
        .unwrap_or(&entry.status)
        .to_string();
    resend(cx, m, entry, rest, &verdicts)
}

/// Send *rest* again in order, each with the version the last one returned,
/// skipping every send *verdicts* marks [`Stale::Satisfied`]. A failure
/// refreshes and refuses: there is never a second retry.
pub(super) fn resend(
    cx: &Call,
    m: &mut Mirror,
    entry: &mut Entry,
    rest: &[(&str, Value)],
    verdicts: &[Stale],
) -> Result<(), String> {
    for ((tool, extra), verdict) in rest.iter().zip(verdicts) {
        if *verdict == Stale::Satisfied {
            continue;
        }
        match send_one(cx, m, entry, tool, extra) {
            Ok(answer) => match answer.get("version").and_then(Value::as_u64) {
                Some(version) => entry.version = version,
                None => return Err(refresh(cx, m, "answered with no version")),
            },
            Err(Fault::Refused(why)) => return Err(refresh(cx, m, &why)),
            Err(Fault::Unreachable(why)) => return Err(unreachable(&why)),
        }
    }
    Ok(())
}

/// Rewrite the file from yaadgaar (yaadgaar wins), and say why the call was
/// refused.
pub(super) fn refresh(cx: &Call, m: &mut Mirror, why: &str) -> String {
    let refused = format!("yaadgaar refused the change: {}", printable(why));
    let read = cx.rt.block_on(bounded(
        left(cx),
        call(cx.caller, "read_task", json!({ "id": m.urn })),
    ));
    let outcome = match read.map(|task| apply_fresh(m, &task)) {
        Ok(Ok(())) => "the task was refreshed from yaadgaar; re-read it with TaskGet and retry",
        _ => "the task could not be refreshed from yaadgaar; retry",
    };
    format!("{refused}. The change was not made, and {outcome}.")
}

/// Write the task yaadgaar answered into the file and the state.
pub(super) fn apply_fresh(m: &mut Mirror, task: &Value) -> Result<(), String> {
    let d = Desired {
        urn: m.urn.clone(),
        number: task
            .get("number")
            .and_then(Value::as_i64)
            .ok_or("no number")?,
        title: str_at(task, "title").ok_or("no title")?.to_string(),
        status: str_at(task, "status").ok_or("no status")?.to_string(),
        version: task
            .get("version")
            .and_then(Value::as_u64)
            .ok_or("no version")?,
    };
    if str_at(task, "id") != Some(m.urn.as_str()) {
        return Err("a different task".into());
    }
    if m.settings.scope.holds(&d.status) && sync::rewrite(&m.dir, m.id, &d)? {
        m.state.entries.insert(m.urn.clone(), sync::entry(m.id, &d));
    } else {
        if sync::remove(&m.dir, m.id, &m.urn)? {
            sync::stamp_highwatermark(&m.dir, m.id)?;
        }
        m.state.entries.remove(&m.urn);
    }
    Ok(())
}
