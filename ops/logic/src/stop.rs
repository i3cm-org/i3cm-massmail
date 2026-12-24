//! Stopping, resuming and ending an approved mailing, and its close.
//!
//! Stopping is attaching `massmail:Stopping` to the mailing, by `stop` or directly (author or
//! approver); the hook `onStopping` then pauses the campaign at `mail` as the module's carrier
//! (`mail:pauseCampaign`), so nothing more goes out. Detaching it (by `resume` or directly)
//! resumes the campaign (`mail:resumeCampaign`). With `final: true` the mailing ends: the
//! operations drone calls `stepCancel`, which cancels the campaign at `mail` in sections
//! (`mail:cancelCampaign`, one call per step, until `more` is false), and then closes the mailing
//! (`massmail:Closed` with reason `ended`), detaching `HandOver` and `Stopping`.
//!
//! A mailing whose mails are all out is closed by the schedule `watch` (reason `sent`).
//! [`counts`] reads the numbers of a close from the mails, page by page.

use serde_json::{Map, Value, json};

use crate::mailing::{self, order_expecting, version_of};
use crate::prepare::may_work;
use crate::state::{self, State};
use crate::*;

fn not_stoppable(id: &str, s: State) -> String {
    error(
        "massmail.not_stoppable",
        "only an approved mailing that is not closed is stopped, resumed or ended",
        json!({ "id": id, "state": s.key(), "hint": "follow the mailing with progress" }),
    )
}

/// `stop {id, final?}`: by the author or an approver (who may attach `massmail:Stopping`), at an
/// approved mailing that is not closed. Attaches `Stopping` (`at`, `final`) in the caller's
/// identity, or sets `final` at one that hangs. Answers `{mailing, state}`.
pub fn stop(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let fin = params
        .get("final")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let m = mailing::load(host, &id, false)?;
    let s = state::state(&m.view, None);
    if !s.approved() || s == State::Closed {
        return Err(not_stoppable(&m.id, s));
    }
    let op = match part(&m.view, STOPPING) {
        None => {
            if !host.may(&m.id, &format!("create@{STOPPING}"))? {
                return Err(mailing::denied(&m.id));
            }
            json!({ "op": "attach", "id": m.id, "type": STOPPING, "values": { "at": stamp(host.now()), "final": fin } })
        }
        Some(a) if fin && a.get("final").and_then(Value::as_bool) != Some(true) => {
            if !host.may(&m.id, &format!("write@{STOPPING}"))? {
                return Err(mailing::denied(&m.id));
            }
            json!({ "op": "update", "id": m.id, "types": { STOPPING: { "final": true } } })
        }
        Some(_) => return Ok(json!({ "mailing": m.id, "state": s.key() })),
    };
    host.order(&json!([op]))?;
    let after = if fin { State::Ending } else { State::Stopped };
    Ok(json!({ "mailing": m.id, "state": after.key() }))
}

/// `resume {id}`: detaches `Stopping` (not one with `final`) in the caller's identity; the hook
/// resumes the campaign. Answers `{mailing, state}`.
pub fn resume(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = mailing::load(host, &id, false)?;
    let s = state::state(&m.view, None);
    if s != State::Stopped {
        return Err(not_stoppable(&m.id, s));
    }
    host.order(&json!([{ "op": "detach", "id": m.id, "type": STOPPING }]))?;
    let view = host.get_as_system(&m.id)?;
    Ok(json!({ "mailing": m.id, "state": state::state(&view, None).key() }))
}

/// The numbers of a mailing, counted over its mails as the carrier: `mails`, `handed` (carry or
/// carried the order to send), `sent`, `failed`, `cancelled` (by the outcome in their send log:
/// `sent`, `failed`, `withdrawn`), `skippedRows`, `errorRows` (the rows without a mail, left out
/// or not built), `open` (still carry the order).
pub fn counts(host: &dyn Host, id: &str) -> Result<Map<String, Value>, String> {
    let all = all_as_system(
        host,
        RECIPIENT,
        &format!("mailingId = '{id}'"),
        mailing::MAX_ROWS * 2,
    )?
    .ok_or_else(|| {
        error(
            "massmail.too_large",
            "the mailing has more mails than the module counts",
            json!({ "id": id, "hint": "split the mailing" }),
        )
    })?;
    const KEYS: [&str; 8] = [
        "mails",
        "handed",
        "sent",
        "failed",
        "cancelled",
        "skippedRows",
        "errorRows",
        "open",
    ];
    let mut c = [0u64; 8];
    let mut add = |k: &str| {
        if let Some(i) = KEYS.iter().position(|x| *x == k) {
            c[i] += 1;
        }
    };
    for v in &all {
        add("mails");
        let log = part(v, SEND_LOG).and_then(|l| attr_str(l, "outcome"));
        if has(v, SEND_ORDER) {
            add("open");
            add("handed");
        } else if log.is_some() {
            add("handed");
        }
        match log.as_deref() {
            Some("sent") => add("sent"),
            Some("failed") => add("failed"),
            Some("withdrawn") => add("cancelled"),
            _ => {}
        }
    }
    // the rows that became no mail: left out, or their mail could not be built
    let rows = all_as_system(host, ROW, &format!("mailingId = '{id}'"), mailing::MAX_ROWS)?
        .unwrap_or_default();
    for v in &rows {
        let r = part(v, ROW).cloned().unwrap_or_default();
        if attr_str(&r, "skipped").is_some() {
            add("skippedRows");
        } else if attr_str(&r, "error").is_some() {
            add("errorRows");
        }
    }
    Ok(KEYS
        .iter()
        .zip(c)
        .map(|(k, n)| ((*k).to_string(), json!(n)))
        .collect())
}

/// The operations that close a mailing as the carrier: `Closed` with the numbers, and `HandOver`
/// and `Stopping` detached where they hang.
pub(crate) fn close_ops(
    host: &dyn Host,
    view: &Value,
    reason: &str,
    n: &Map<String, Value>,
) -> Vec<Value> {
    let id = id_of(view);
    let mut values = n.clone();
    values.remove("open");
    values.insert("at".into(), json!(stamp(host.now())));
    values.insert("reason".into(), json!(reason));
    let mut ops = Vec::new();
    for t in [HANDOVER, STOPPING] {
        if has(view, t) {
            ops.push(json!({ "op": "detach", "id": id, "type": t }));
        }
    }
    ops.push(json!({ "op": "attach", "id": id, "type": CLOSED, "values": values }));
    ops
}

/// `stepCancel {id, portion?}`: one section of ending a mailing, by the operations drone (profile
/// `handover`) or the carrier: `mail:cancelCampaign` once; when it answers `more: false`, the
/// mailing is closed with reason `ended`. Answers `{more, tx: "", portion, cancelled}`; every call
/// may be repeated.
pub fn step_cancel(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    if !may_work(host, &id, STOPPING)? {
        return Err(mailing::not_a_mailing(&id));
    }
    let view = host
        .get_as_system(&id)
        .map_err(|_| mailing::not_a_mailing(&id))?;
    // nothing of a section is written by the module (`mail` withdraws), so a repeated call is
    // harmless: the portion of the call is answered as it came, 1 for a call that starts a run
    let portion = params.get("portion").and_then(Value::as_u64).unwrap_or(1);
    if state::state(&view, None) != State::Ending {
        return Ok(json!({ "more": false, "tx": "", "portion": portion }));
    }
    let mid = id_of(&view);
    let mailbox = refs(&view, "mailbox")
        .into_iter()
        .next()
        .unwrap_or_default();
    let r = host.call_as_system(
        "mail:cancelCampaign",
        &json!({ "mailbox": mailbox, "campaign": mid }),
    )?;
    let cancelled = r.get("cancelled").cloned().unwrap_or(json!(0));
    if r.get("more").and_then(Value::as_bool) == Some(true) {
        return Ok(json!({ "more": true, "tx": "", "portion": portion, "cancelled": cancelled }));
    }
    let n = counts(host, &mid)?;
    let ops = close_ops(host, &view, "ended", &n);
    order_expecting(host, &mid, &version_of(&view), ops)?;
    Ok(json!({ "more": false, "tx": "", "portion": portion, "cancelled": cancelled }))
}
