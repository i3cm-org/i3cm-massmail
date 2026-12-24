//! The module's schedule, `watch`: once an hour, as the module's carrier, it does what no hook
//! sees happen:
//!
//! - an approved mailing whose hand-over is done and none of whose mails still carries the order
//!   to send (`mail:SendOrder`) is closed (`massmail:Closed`, reason `sent`, with its numbers);
//! - a closed mailing gets its closing task, and once that task is done, the task is detached and
//!   the mailing frozen;
//! - a prepared mailing that is not approved, and one with an error of its list, get the task that
//!   fits their state now: a change of the letterhead or of an asset makes a checked mailing
//!   "changed" without any write on the mailing itself.
//!
//! Each mailing is read afresh and written in an order of its own. The run lists the mailings
//! that are not frozen, page by page, and works them oldest first (by the time of the subtype it
//! found them by). It writes at most [`MAX_PER_RUN`] of them (or `max`, if smaller) and reads on
//! only while [`BUDGET_MS`] have not passed since it started; the others wait for the next run. More than
//! [`MAX_LISTED`] open mailings of one kind are an error (`massmail.too_many_open`), not an empty
//! list. Answers `{visited, closed, frozen, tasks, left}`.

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
        for v in &list {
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
    for (_, id) in &found {
        if (closed + frozen_n + tasks) as usize >= max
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
            // approved mailings whose mails are all out
            State::Sending => {
                let n = counts(host, id)?;
                if n.get("open").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    continue;
                }
                let ops = close_ops(host, &view, "sent", &n);
                crate::mailing::order_expecting(host, id, &crate::mailing::version_of(&view), ops)?;
                closed += 1;
            }
            // closed mailings: the closing task, then the freeze
            State::Closed => {
                if task::closing_done(&view) {
                    let mut ops = Vec::new();
                    if !refs(&view, "assignees").is_empty() {
                        ops.push(json!({ "op": "unlink", "id": id, "end": "assignees" }));
                    }
                    ops.push(json!({ "op": "detach", "id": id, "type": task::TASK }));
                    ops.push(json!({ "op": "freeze", "id": id }));
                    crate::mailing::order_expecting(
                        host,
                        id,
                        &crate::mailing::version_of(&view),
                        ops,
                    )?;
                    frozen_n += 1;
                } else if task::sync(host, id)? {
                    tasks += 1;
                }
            }
            // prepared mailings not approved, and errors of the list
            s if !s.approved() => {
                if task::sync(host, id)? {
                    tasks += 1;
                }
            }
            _ => {}
        }
    }
    let left = found.len() as u64 - visited;
    Ok(
        json!({ "visited": visited, "closed": closed, "frozen": frozen_n, "tasks": tasks, "left": left }),
    )
}
