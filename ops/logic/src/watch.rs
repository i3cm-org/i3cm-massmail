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
//! Each mailing is read afresh and written in an order of its own. Answers
//! `{visited, closed, frozen, tasks}`.

use serde_json::{Value, json};

use crate::state::{self, State};
use crate::stop::{close_ops, counts};
use crate::task;
use crate::*;

/// The most mailings of one kind a run visits.
pub const MAX_VISIT: usize = 2000;

pub(crate) fn module_only() -> String {
    error(
        "massmail.module_only",
        "only the module does this",
        json!({ "hint": "use the operations of the module (progress shows what is going on)" }),
    )
}

fn ids_of(host: &dyn Host, t: &str) -> Result<Vec<String>, String> {
    Ok(all_as_system(host, t, "", MAX_VISIT)?
        .map(|l| l.iter().map(id_of).collect())
        .unwrap_or_default())
}

fn frozen(view: &Value) -> bool {
    view.get("frozen").and_then(Value::as_bool) == Some(true)
}

/// `watch {}`: the schedule; only the module's carrier runs it (`massmail.module_only`).
pub fn watch(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    let (mut visited, mut closed, mut frozen_n, mut tasks) = (0u64, 0u64, 0u64, 0u64);
    // approved mailings whose mails are all out
    for id in ids_of(host, APPROVED)? {
        let view = host.get_as_system(&id)?;
        visited += 1;
        if frozen(&view) || state::state(&view, None) != State::Sending {
            continue;
        }
        let n = counts(host, &id)?;
        if n.get("open").and_then(Value::as_u64).unwrap_or(0) > 0 {
            continue;
        }
        let ops = close_ops(host, &view, "sent", &n);
        crate::mailing::order_expecting(host, &id, &crate::mailing::version_of(&view), ops)?;
        closed += 1;
    }
    // closed mailings: the closing task, then the freeze
    for id in ids_of(host, CLOSED)? {
        let view = host.get_as_system(&id)?;
        visited += 1;
        if frozen(&view) {
            continue;
        }
        if task::closing_done(&view) {
            let mut ops = Vec::new();
            if !refs(&view, "assignees").is_empty() {
                ops.push(json!({ "op": "unlink", "id": id, "end": "assignees" }));
            }
            ops.push(json!({ "op": "detach", "id": id, "type": task::TASK }));
            ops.push(json!({ "op": "freeze", "id": id }));
            crate::mailing::order_expecting(host, &id, &crate::mailing::version_of(&view), ops)?;
            frozen_n += 1;
        } else if task::sync(host, &id)? {
            tasks += 1;
        }
    }
    // prepared mailings not approved, and errors of the list
    for t in [PREPARED, PREPARING] {
        for id in ids_of(host, t)? {
            let view = host.get_as_system(&id)?;
            visited += 1;
            if frozen(&view) || has(&view, APPROVED) {
                continue;
            }
            if task::sync(host, &id)? {
                tasks += 1;
            }
        }
    }
    Ok(json!({ "visited": visited, "closed": closed, "frozen": frozen_n, "tasks": tasks }))
}
