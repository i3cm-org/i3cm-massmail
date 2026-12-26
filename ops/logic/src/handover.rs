//! Approving a mailing and handing its mails over to `mail`.
//!
//! `approve {id, count}` is the confirmation of a person: a `massmail:Approval` created in the
//! caller's identity (so the right to create it is the right to approve), with the fingerprint of
//! the preparation and the number of mails. In the same order the module attaches
//! `massmail:Approved` (linked to the approval) and `massmail:HandOver`, and freezes the list.
//!
//! `stepHandOver` (operations drone, profile `handover`) gives every mail of the mailing (rows
//! left out or not built have none) the order `mail:SendOrder`, a portion of at most [`PORTION`]
//! mails per call, one order per mail, and no further mail once
//! [`STEP_MS`](crate::mailing::STEP_MS) have passed since the call started (at least one), going
//! by id from where the last portion ended (`HandOver.after`). It checks first
//! that the approval still fits the preparation (`massmail.approval_mismatch`, final). With
//! `Stopping` and `final` it ends without handing anything further over. The last portion detaches `HandOver`.

use serde_json::{Value, json};

use crate::mailing::{self, order_expecting, progress_ops, version_of};
use crate::prepare::may_work;
use crate::state::{self, State};
use crate::*;

/// Mails handed over per call at most.
pub const PORTION: usize = 50;

fn human_required(id: &str) -> String {
    error(
        "massmail.human_required",
        "only a person can approve a mailing",
        json!({ "id": id, "hint": "let a person with the profile massmail:approver approve it" }),
    )
}

/// `approve {id, count, fingerprint}`: by a person who may create a `massmail:Approval` beside the mailing
/// (profile `approver`; agents and drones: `massmail.human_required`). Only a checked mailing
/// (`massmail.render_failed_rows` with faulty rows, `massmail.changed` after a change since the
/// preparation, `massmail.loading` while it is prepared, `massmail.not_approvable` otherwise),
/// `count` the number of mails that will go out (`massmail.count_mismatch`), `fingerprint` (as
/// `progress` and `preview` show `Prepared.fingerprint`) the prepared mails seen
/// (`massmail.fingerprint_required` without it, `massmail.fingerprint_mismatch`), and with
/// `fourEyes` not by its author (`massmail.four_eyes`). Answers `{mailing, approval, state}`.
pub fn approve(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let Some(me) = mailing::person(host)? else {
        return Err(human_required(&id));
    };
    let m = mailing::load(host, &id, false)?;
    if !host.may(&m.id, &format!("create@{APPROVAL}"))? {
        return Err(error(
            "rights.denied",
            "you may not approve this mailing",
            json!({ "id": m.id, "hint": "ask for the profile massmail:approver" }),
        ));
    }
    let sys = mailing::load(host, &m.id, true)?;
    let input = mailing::input_fingerprint(host, &sys)?;
    let s = state::state(&sys.view, Some(&input));
    let refuse = |eid: &str, d: &str, hint: &str| {
        error(
            eid,
            d,
            json!({ "id": m.id, "state": s.key(), "hint": hint }),
        )
    };
    match s {
        State::Checked => {}
        State::CheckedWithErrors => {
            return Err(refuse(
                "massmail.render_failed_rows",
                "rows of the list could not be built",
                "leave the faulty rows out (skip), or take a corrected list in (discard, then acceptList)",
            ));
        }
        State::Changed => {
            return Err(refuse(
                "massmail.changed",
                "the mailing changed since it was prepared",
                "prepare it anew (discard with then prepare)",
            ));
        }
        State::Preparing => {
            return Err(refuse(
                "massmail.loading",
                "the mailing is being prepared",
                "wait until it is checked",
            ));
        }
        _ => {
            return Err(refuse(
                "massmail.not_approvable",
                "only a checked mailing is approved",
                "follow the mailing with progress",
            ));
        }
    }
    let p = part(&sys.view, PREPARED).cloned().unwrap_or_default();
    let expected = attr_u64(&p, "total").saturating_sub(attr_u64(&p, "skippedRows"));
    if params.get("count").and_then(Value::as_u64) != Some(expected) {
        return Err(error(
            "massmail.count_mismatch",
            "count is not the number of mails that go out",
            json!({ "id": m.id, "expected": expected, "hint": "look at the mailing again (progress) and give the number you saw" }),
        ));
    }
    // the fingerprint the caller saw (progress, preview): the approval is of exactly the prepared
    // mails shown, also when leaving rows out and in again kept the number
    let current = attr_str(&p, "fingerprint").unwrap_or_default();
    if current.is_empty() {
        return Err(refuse(
            "massmail.not_approvable",
            "the prepared mails have no fingerprint",
            "prepare the mailing anew (discard with then prepare)",
        ));
    }
    match params.get("fingerprint").filter(|v| !v.is_null()) {
        None => {
            return Err(error(
                "massmail.fingerprint_required",
                "fingerprint names the prepared mails approved",
                json!({ "id": m.id, "param": "fingerprint", "hint": "give Prepared.fingerprint as progress or preview showed it" }),
            ));
        }
        Some(seen) if seen.as_str() != Some(current.as_str()) => {
            return Err(error(
                "massmail.fingerprint_mismatch",
                "the prepared mails changed since they were shown",
                json!({ "id": m.id, "expected": current, "hint": "look at the mailing again (progress) and approve what you saw" }),
            ));
        }
        Some(_) => {}
    }
    let four = sys
        .attrs
        .get("fourEyes")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if four && crate::task::author(&sys.view).as_deref() == Some(me.as_str()) {
        return Err(error(
            "massmail.four_eyes",
            "the author of the mailing may not approve it",
            json!({ "id": m.id, "hint": "let another person with the profile massmail:approver approve it" }),
        ));
    }
    let now = stamp(host.now());
    let fingerprint = attr_str(&p, "fingerprint").unwrap_or_default();
    let room = mailing::room_of_mailing(host, &sys)?;
    let made = host.order(&json!([
        { "op": "create", "ref": "a", "room": room, "types": { APPROVAL: {
            "mailingId": m.id, "count": expected, "fingerprint": fingerprint, "at": now } } },
        { "op": "link", "reference": LINK_APPROVAL, "from": "a", "to": m.id },
    ]))?;
    let approval = made
        .get("a")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut ops = vec![
        json!({ "op": "attach", "id": m.id, "type": APPROVED, "values": { "at": now } }),
        json!({ "op": "link", "reference": LINK_APPROVED, "from": m.id, "to": approval }),
        json!({ "op": "attach", "id": m.id, "type": HANDOVER, "values": { "since": now, "after": null, "done": 0, "portion": 0, "tx": "" } }),
    ];
    if let Some(l) = &sys.list {
        ops.push(json!({ "op": "freeze", "id": l }));
    }
    order_expecting(host, &m.id, &version_of(&sys.view), ops)?;
    Ok(json!({ "mailing": m.id, "approval": approval, "state": State::HandingOver.key() }))
}

/// Whether the approval of a mailing (read as the carrier) fits its preparation.
pub(crate) fn approval_fits(host: &dyn Host, view: &Value) -> Result<bool, String> {
    let Some(a) = refs(view, "approval").into_iter().next() else {
        return Ok(false);
    };
    let av = host.get_as_system(&a)?;
    let want = part(view, PREPARED).and_then(|p| attr_str(p, "fingerprint"));
    let have = part(&av, APPROVAL).and_then(|p| attr_str(p, "fingerprint"));
    Ok(want.is_some() && want == have)
}

/// `stepHandOver {id, tx?, portion?}`: the next portion of the hand-over, by the operations drone
/// (profile `handover`) or by the carrier. Answers `{more, tx: "", portion, progress: {done,
/// total}}`, `portion` counted as for `stepPrepare`.
pub fn step_hand_over(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let began = host.now();
    let id = id_param(params, "give the id of the mailing")?;
    if !may_work(host, &id, HANDOVER)? {
        return Err(mailing::not_a_mailing(&id));
    }
    let view = host
        .get_as_system(&id)
        .map_err(|_| mailing::not_a_mailing(&id))?;
    let Some(h) = part(&view, HANDOVER).cloned() else {
        return Ok(json!({ "more": false, "tx": "" }));
    };
    if crate::prepare::repeated(params, &h) {
        return Ok(
            json!({ "more": true, "tx": "", "repeated": true, "portion": params["portion"], "progress": { "done": attr_u64(&h, "done") } }),
        );
    }
    let n = crate::prepare::applied(params, &h);
    let version = version_of(&view);
    let mid = id_of(&view);
    if state::state(&view, None) == State::Ending {
        order_expecting(
            host,
            &mid,
            &version,
            vec![json!({ "op": "detach", "id": mid, "type": HANDOVER })],
        )?;
        return Ok(json!({ "more": false, "tx": "", "portion": n, "stopped": true }));
    }
    if !approval_fits(host, &view)? {
        return Err(error(
            "massmail.approval_mismatch",
            "the approval does not fit the prepared mails",
            json!({ "id": mid, "final": true, "hint": "stop the mailing for good; prepare and approve a new one" }),
        ));
    }
    let m = mailing::from_view(host, view, true)?;
    let mut f = json!({ "where": format!("mailingId = '{}'", m.id), "limit": PORTION });
    if let Some(after) = attr_str(&h, "after") {
        f["after"] = json!(after);
    }
    let (list, next) = items(&host.query_as_system(RECIPIENT, &f)?);
    // one order per mail (each runs `mail`'s hooks), while the time of the portion lasts
    let todo: Vec<(usize, Vec<Value>)> = list
        .iter()
        .enumerate()
        .filter(|(_, v)| {
            !(has(v, SEND_ORDER)
                || has(v, SEND_LOG)
                || v.get("frozen").and_then(Value::as_bool) == Some(true))
        })
        .map(|(i, v)| {
            (
                i,
                vec![json!({ "op": "attach", "id": id_of(v), "type": SEND_ORDER, "values": {} })],
            )
        })
        .collect();
    let at: Vec<usize> = todo.iter().map(|(i, _)| *i).collect();
    let ran = mailing::orders_in_time(
        host,
        &m.id,
        &version,
        todo.into_iter().map(|(_, g)| g).collect(),
        began,
    )?;
    let done = attr_u64(&h, "done") + ran as u64;
    // cut short: the next portion goes on after the last mail handed over
    let cut = ran < at.len();
    let more = cut || (next.is_some() && !list.is_empty());
    let mut ops = Vec::new();
    if more {
        let last = if cut {
            id_of(&list[at[ran - 1]])
        } else {
            list.last().map(id_of).unwrap_or_default()
        };
        ops.push(json!({ "op": "update", "id": m.id, "types": { HANDOVER: {
            "after": last, "done": done, "portion": attr_u64(&h, "portion") + 1,
            "runBase": crate::prepare::run_base(params, &h), "tx": "" } } }));
    } else {
        ops.push(json!({ "op": "detach", "id": m.id, "type": HANDOVER }));
    }
    let total = part(&m.view, PREPARED).map_or(0, |p| {
        attr_u64(p, "total").saturating_sub(attr_u64(p, "skippedRows"))
    });
    ops.extend(progress_ops(host, &m, "handover", done, total)?);
    if ran == 0 {
        order_expecting(host, &m.id, &version, ops)?;
    } else {
        host.order_as_system(&Value::Array(ops))?;
    }
    Ok(
        json!({ "more": more, "tx": "", "portion": n, "progress": { "done": done, "total": total } }),
    )
}

/// `failStep {id, tx?, kind, error}`: the drone reports a step of discarding, handing over or
/// cancelling that failed. As `failPrepare`: nothing to roll back, nothing counted, no task.
pub fn fail_step(host: &dyn Host, params: &Value) -> Result<Value, String> {
    crate::prepare::fail_prepare(host, params)
}
