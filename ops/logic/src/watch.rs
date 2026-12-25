//! The module's schedule, `watch`: once an hour, as the module's carrier, it does what no hook
//! sees happen:
//!
//! - an approved mailing whose hand-over is done and none of whose mails still carries the order
//!   to send (`mail:SendOrder`) is closed (`massmail:Closed`, reason `sent`, with its numbers);
//! - an approved mailing (sending or stopped) whose campaign was cancelled or deleted at `mail`
//!   without the module (by an account that may write campaigns there) ends as if it was stopped
//!   with `final`: with mails still carrying the order, `massmail:Stopping` gets `final` and the
//!   operations drone withdraws them (`stepCancel`); without, it is closed at once with reason
//!   `ended` (a sending mailing whose deleted campaign had no mail withdrawn: `sent`). Nothing is
//!   sent;
//! - a closed mailing gets its closing task, and once the author confirmed it (`confirmClose`) the
//!   mailing is frozen;
//! - a prepared mailing that is not approved, and one with an error of its list, get the task that
//!   fits their state now: a change of the letterhead or of an asset makes a checked mailing
//!   "changed" without any write on the mailing itself.
//!
//! Each mailing is read afresh and written in an order of its own. The run lists the mailings
//! that are not frozen, page by page, and works them oldest first (by the time of the subtype it
//! found them by). It writes at most [`MAX_PER_RUN`] of them (or `max`, if smaller) and reads on
//! only while [`BUDGET_MS`] have not passed since it started; the others wait for the next run.
//! More than [`MAX_LISTED`] open mailings of one kind are an error (`massmail.too_many_open`), not
//! an empty
//! list. Only mailings that may have work are visited ([`wants_visit`], decided from the listed
//! view). A confirmed mailing that cannot be frozen (a failure or open work of another module on
//! it, filter `freezable`) is skipped and counted as `unfreezable`. Answers `{visited, closed,
//! frozen, tasks, ended, left, unfreezable}` (`ended`: mailings ended because their campaign went
//! at `mail`, set ending or closed at once; those closed at once count in `closed` too).

use serde_json::{Value, json};

use crate::state::{self, State};
use crate::stop::{close_ops, counts};
use crate::task;
use crate::*;

/// The most mailings one run writes.
pub const MAX_PER_RUN: usize = 200;
/// The time one run works, in milliseconds, well within the time limit of an operation.
pub const BUDGET_MS: i64 = 6000;
/// The most open mailings of one kind a run lists.
pub const MAX_LISTED: usize = 20000;

pub(crate) fn module_only() -> String {
    error(
        "massmail.module_only",
        "only the module does this",
        json!({ "hint": "use the operations of the module (progress shows what is going on)" }),
    )
}

/// The open mailings carrying `t`, with the time of `t` (`at`, or `since`), page by page.
fn listed(host: &dyn Host, t: &str, out: &mut Vec<(String, String)>) -> Result<(), String> {
    let mut after: Option<String> = None;
    let mut n = 0usize;
    loop {
        let mut f = json!({ "where": "_frozen = false", "limit": 200 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query_as_system(t, &f)?);
        n += list.len();
        if n > MAX_LISTED {
            return Err(error(
                "massmail.too_many_open",
                "more open mailings than the module watches",
                json!({ "type": t, "max": MAX_LISTED, "hint": "close or delete old mailings" }),
            ));
        }
        for v in list.iter().filter(|v| wants_visit(v)) {
            let at = part(v, t)
                .and_then(|a| attr_str(a, "at").or_else(|| attr_str(a, "since")))
                .unwrap_or_default();
            out.push((at, id_of(v)));
        }
        match next {
            Some(nx) if !list.is_empty() => after = Some(nx),
            _ => return Ok(()),
        }
    }
}

/// The campaign of a mailing at `mail`, as `watch` finds it.
#[derive(Debug, PartialEq, Eq)]
enum Campaign {
    /// There and not cancelled (or nothing to judge by: the mailing names no mailbox).
    Running,
    /// Cancelled at `mail`.
    Cancelled,
    /// Not there: deleted at `mail`.
    Missing,
}

/// The campaign of the mailing `view` from its mailbox, read as the carrier (one query).
fn campaign(host: &dyn Host, view: &Value) -> Result<Campaign, String> {
    let id = id_of(view);
    let Some(mb) = refs(view, "mailbox").into_iter().next() else {
        return Ok(Campaign::Running);
    };
    if [&id, &mb].iter().any(|s| s.contains('\'')) {
        return Ok(Campaign::Running);
    }
    let w = format!("mailing = '{id}' and queueMailbox = '{mb}'");
    let found = host.query_as_system(CAMPAIGN, &json!({ "where": w, "limit": 1 }))?;
    Ok(match items(&found).0.first() {
        None => Campaign::Missing,
        Some(c) if part(c, CAMPAIGN).and_then(|a| a.get("cancelled")) == Some(&json!(true)) => {
            Campaign::Cancelled
        }
        Some(_) => Campaign::Running,
    })
}

/// Whether a mailing as listed may have work for `watch`: one sending (its mails may be out), a
/// stopped one (its campaign may have gone at `mail`), a closed one confirmed (to freeze) or whose
/// task is not in step, a checked one (the fingerprint of its inputs is read on the visit), and
/// any other not approved whose task is not in step.
fn wants_visit(view: &Value) -> bool {
    if view.get("frozen").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    let id = id_of(view);
    let out_of_step = |s: State| !task::plan(&id, view, task::wanted(view, s).as_ref()).is_empty();
    match state::state(view, None) {
        State::Sending | State::Stopped | State::Checked | State::CheckedWithErrors => true,
        State::Closed => task::confirmed(view) || out_of_step(State::Closed),
        s if !s.approved() => out_of_step(s),
        _ => false,
    }
}

/// The confirmed closed mailings nothing keeps from freezing (filter `freezable`).
fn freezable(host: &dyn Host) -> Result<std::collections::BTreeSet<String>, String> {
    let mut out = std::collections::BTreeSet::new();
    let mut after: Option<String> = None;
    loop {
        let mut f = json!({ "where": "@massmail:freezable", "limit": 200 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query_as_system(CLOSED, &f)?);
        out.extend(list.iter().map(id_of));
        match next {
            Some(nx) if !list.is_empty() && out.len() <= MAX_LISTED => after = Some(nx),
            _ => return Ok(out),
        }
    }
}

/// `watch {}`: the schedule; only the module's carrier runs it (`massmail.module_only`).
pub fn watch(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    let max = params
        .get("max")
        .and_then(Value::as_u64)
        .map_or(MAX_PER_RUN, |m| (m as usize).min(MAX_PER_RUN));
    let start = host.now();
    let mut found = Vec::new();
    for t in [APPROVED, CLOSED, PREPARED, PREPARING] {
        listed(host, t, &mut found)?;
    }
    found.sort();
    let mut seen = std::collections::BTreeSet::new();
    found.retain(|(_, id)| seen.insert(id.clone()));
    let (mut visited, mut closed, mut frozen_n, mut tasks) = (0u64, 0u64, 0u64, 0u64);
    // set ending (`ending`) and closed at once with reason `ended` (`ended_now`, also in `closed`)
    let (mut ending, mut ended_now) = (0u64, 0u64);
    let mut unfreezable = 0u64;
    let mut can_freeze: Option<std::collections::BTreeSet<String>> = None;
    for (_, id) in &found {
        if (closed + frozen_n + tasks + ending) as usize >= max
            || (host.now() - start).num_milliseconds() >= BUDGET_MS
        {
            break;
        }
        visited += 1;
        let view = host.get_as_system(id)?;
        if view.get("frozen").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        match state::state(&view, None) {
            // approved mailings whose mails are all out, or whose campaign went at `mail`
            s @ (State::Sending | State::Stopped) => {
                let c = campaign(host, &view)?;
                if s == State::Stopped && c == Campaign::Running {
                    continue;
                }
                let n = counts(host, id)?;
                let version = crate::mailing::version_of(&view);
                if n.get("open").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    if c == Campaign::Running {
                        continue;
                    }
                    // as if stopped with `final`: the drone withdraws the rest and closes
                    let op = if has(&view, STOPPING) {
                        json!({ "op": "update", "id": id, "types": { STOPPING: { "final": true } } })
                    } else {
                        json!({ "op": "attach", "id": id, "type": STOPPING, "values": { "at": stamp(host.now()), "final": true } })
                    };
                    crate::mailing::order_expecting(host, id, &version, vec![op])?;
                    ending += 1;
                    continue;
                }
                let withdrawn = n.get("cancelled").and_then(Value::as_u64).unwrap_or(0) > 0;
                // a stopped mailing here lost its campaign; a sending one without its campaign
                // ended at `mail` if a mail of it was withdrawn, else its mails all went out
                let reason = match c {
                    Campaign::Running => "sent",
                    Campaign::Missing if s == State::Sending && !withdrawn => "sent",
                    _ => "ended",
                };
                let ops = close_ops(host, &view, reason, &n);
                crate::mailing::order_expecting(host, id, &version, ops)?;
                closed += 1;
                if reason == "ended" {
                    ended_now += 1;
                }
            }
            // closed mailings: the closing task, then the freeze
            State::Closed => {
                if task::confirmed(&view) {
                    let version = crate::mailing::version_of(&view);
                    if task::held(&view).is_some_and(|(a, _)| task::is_own(&a)) {
                        // a task left over: detached first, frozen at the next run
                        crate::mailing::order_expecting(host, id, &version, task::detach_ops(id))?;
                        tasks += 1;
                        continue;
                    }
                    if can_freeze.is_none() {
                        can_freeze = Some(freezable(host)?);
                    }
                    // something of another kind on it (a failure, open work of another module)
                    // keeps it from freezing: skipped, so that the others go on
                    if !can_freeze.as_ref().is_some_and(|f| f.contains(id)) {
                        unfreezable += 1;
                        continue;
                    }
                    crate::mailing::order_expecting(
                        host,
                        id,
                        &version,
                        vec![json!({ "op": "freeze", "id": id })],
                    )?;
                    frozen_n += 1;
                } else if task::sync(host, id)? {
                    tasks += 1;
                }
            }
            // prepared mailings not approved, and errors of the list
            s if !s.approved() && task::sync(host, id)? => tasks += 1,
            _ => {}
        }
    }
    let left = found.len() as u64 - visited;
    Ok(
        json!({ "visited": visited, "closed": closed, "frozen": frozen_n, "tasks": tasks, "ended": ending + ended_now, "left": left, "unfreezable": unfreezable }),
    )
}
