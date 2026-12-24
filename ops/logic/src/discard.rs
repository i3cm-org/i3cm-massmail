//! Discarding the prepared mails of a mailing: back to a draft, prepared anew, or deleted.
//!
//! `discard {id, then}` (or the author attaching `massmail:Discarding` with `then` directly)
//! starts it; the operations drone calls `stepDiscard` until `more` is false. The steps, each
//! repeatable, go by `Discarding.phase`:
//!
//! 1. `cancel`: `mail:cancelCampaign` until it answers `more: false` (nothing of an unapproved
//!    mailing is queued, so this is one call as a rule);
//! 2. `release`: while mails of the mailing are still counted in the send window of their mailbox
//!    (`mail:Mail.inWindow`, only mails queued by older versions of `mail`), `mail:deleteCampaign`
//!    until it answers `more: false`: it releases
//!    them. The module asks first, since a call `mail` refuses (`mail.campaign_in_use` while the
//!    prepared mails are there) fails the whole step;
//! 3. `mails`: the mails of the mailing (those carrying `massmail:Recipient`) are deleted, a
//!    portion of [`PORTION`] per call;
//! 4. `campaign`: once no mail of the campaign from the mailbox is open any more (asked first; else
//!    `massmail.campaign_open`, and the drone tries again later), `mail:deleteCampaign` until it
//!    answers `more: false`; the campaign is gone then;
//! 5. then `Prepared` and `Discarding` are detached, and `then` is done: `draft` leaves a draft,
//!    `prepare` attaches `Preparing`, `delete` deletes the mailing (its list and progress go with
//!    it, see the hook `onDeleted`).
//!
//! An error of `mail` (`lock.held` or `version.changed` while the drone of `mail` holds the mails)
//! is passed on: the step writes nothing, and the drone tries it again later from the phase
//! written.
//!
//! An approved mailing is never discarded (`massmail.approved`). Every write of the module is
//! bound to the version of the mailing it read, so an approval in between makes it fail; a step
//! that finds the mailing approved only detaches `Discarding` and touches neither mails nor
//! campaign.

use serde_json::{Value, json};

use crate::mailing::{self, order_expecting, progress_ops, version_of};
use crate::prepare::{fresh, may_work};
use crate::state::{self, State};
use crate::*;

/// Mails deleted per call.
pub const PORTION: usize = 25;

const THEN: [&str; 3] = ["draft", "prepare", "delete"];

/// `discard {id, then?}`: by a writer of the mailing (with `then: "delete"`, one who may delete it
/// as well); `then` is `draft` (default), `prepare` or `delete`. Stops a running preparation.
/// Refused for an approved mailing (`massmail.approved`); a mailing already being discarded
/// answers as it is. Answers `{mailing, state}`.
pub fn discard(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let then = str_param(params, "then").unwrap_or_else(|| "draft".into());
    if !THEN.contains(&then.as_str()) {
        return Err(bad(
            "then",
            "then is draft, prepare or delete",
            "give then draft, prepare or delete",
        ));
    }
    let m = mailing::load(host, &id, false)?;
    if !host.may(&m.id, &format!("write@{MAILING}"))?
        || (then == "delete" && !host.may(&m.id, &format!("delete@{MAILING}"))?)
    {
        return Err(mailing::denied(&m.id));
    }
    let s = state::state(&m.view, None);
    if s.approved() {
        return Err(error(
            "massmail.approved",
            "an approved mailing is not discarded",
            json!({ "id": m.id, "hint": "stop it with stop and final true" }),
        ));
    }
    if matches!(s, State::Discarding | State::DiscardFailed) {
        return Ok(json!({ "mailing": m.id, "state": s.key() }));
    }
    let mut ops = Vec::new();
    if has(&m.view, PREPARING) {
        ops.push(json!({ "op": "detach", "id": m.id, "type": PREPARING }));
    }
    ops.push(
        json!({ "op": "attach", "id": m.id, "type": DISCARDING, "values": {
        "then": then, "since": stamp(host.now()), "phase": "cancel", "tx": "", "portion": 0, "runBase": 0 } }),
    );
    order_expecting(host, &m.id, &version_of(&m.view), ops)?;
    Ok(json!({ "mailing": m.id, "state": State::Discarding.key() }))
}

/// `stepDiscard {id, tx?, portion?}`: the next step of discarding, by the operations drone
/// (profile `preparer`) or the carrier. Answers `{more, tx: "", phase}`.
pub fn step_discard(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    if !may_work(host, &id, DISCARDING)? {
        return Err(mailing::not_a_mailing(&id));
    }
    let view = host
        .get_as_system(&id)
        .map_err(|_| mailing::not_a_mailing(&id))?;
    let Some(d) = part(&view, DISCARDING).cloned() else {
        return Ok(json!({ "more": false, "tx": "" }));
    };
    if crate::prepare::repeated(params, &d) {
        return Ok(
            json!({ "more": true, "tx": "", "repeated": true, "portion": params["portion"], "phase": attr_str(&d, "phase") }),
        );
    }
    let version = version_of(&view);
    if state::state(&view, None).approved() {
        order_expecting(
            host,
            &id,
            &version,
            vec![json!({ "op": "detach", "id": id, "type": DISCARDING })],
        )?;
        return Ok(json!({ "more": false, "tx": "", "portion": 1, "phase": "approved" }));
    }
    let m = mailing::from_view(host, view, true)?;
    let campaign = json!({ "mailbox": m.mailbox, "campaign": m.id });
    let mut phase = attr_str(&d, "phase").unwrap_or_else(|| "cancel".into());
    let portion = attr_u64(&d, "portion") + 1;
    let base = crate::prepare::run_base(params, &d);
    let n = portion - base;
    let set_phase = |phase: &str| json!({ "op": "update", "id": m.id, "types": { DISCARDING: { "phase": phase, "portion": portion, "runBase": base, "tx": "" } } });
    let delete_campaign = || host.call_as_system("mail:deleteCampaign", &campaign);
    let more = |r: &Value| r.get("more").and_then(Value::as_bool) == Some(true);
    if phase == "cancel" {
        if more(&host.call_as_system("mail:cancelCampaign", &campaign)?) {
            order_expecting(host, &m.id, &version, vec![set_phase("cancel")])?;
            return Ok(json!({ "more": true, "tx": "", "portion": n, "phase": "cancel" }));
        }
        phase = "release".into();
    }
    if phase == "release" {
        // the cancelled mails still in the send window are released before they are deleted;
        // asked first, since a refused call would fail the whole step
        if in_window(host, &m.id)? && more(&delete_campaign()?) {
            order_expecting(host, &m.id, &version, vec![set_phase("release")])?;
            return Ok(json!({ "more": true, "tx": "", "portion": n, "phase": "release" }));
        }
        phase = "mails".into();
    }
    if phase == "mails" {
        let found = host.query_as_system(
            RECIPIENT,
            &json!({ "where": format!("mailingId = '{}'", m.id), "limit": PORTION }),
        )?;
        let (list, _) = items(&found);
        if !list.is_empty() {
            let mut ops: Vec<Value> = list
                .iter()
                .map(|v| json!({ "op": "delete", "id": id_of(v) }))
                .collect();
            ops.push(set_phase("mails"));
            let done = progress_done(host, &m.id)? + list.len() as u64;
            ops.extend(progress_ops(host, &m, "discard", done, 0)?);
            order_expecting(host, &m.id, &version, ops)?;
            return Ok(json!({ "more": true, "tx": "", "portion": n, "phase": "mails" }));
        }
        phase = "campaign".into();
    }
    if phase == "campaign" && !campaign_deletable(host, &m.mailbox, &m.id)? {
        return Err(error(
            "massmail.campaign_open",
            "mails of the campaign are still open at mail",
            json!({ "id": m.id, "hint": "the step is tried again later; mails of the campaign that are neither sent nor withdrawn keep it" }),
        ));
    }
    if phase == "campaign" && more(&delete_campaign()?) {
        order_expecting(host, &m.id, &version, vec![set_phase("campaign")])?;
        return Ok(json!({ "more": true, "tx": "", "portion": n, "phase": "campaign" }));
    }
    let then = attr_str(&d, "then").unwrap_or_else(|| "draft".into());
    let mut ops = Vec::new();
    if has(&m.view, PREPARED) {
        ops.push(json!({ "op": "detach", "id": m.id, "type": PREPARED }));
    }
    if has(&m.view, PREPARING) {
        ops.push(json!({ "op": "detach", "id": m.id, "type": PREPARING }));
    }
    ops.push(json!({ "op": "detach", "id": m.id, "type": DISCARDING }));
    match then.as_str() {
        "prepare" if m.list.is_some() => {
            ops.push(
                json!({ "op": "attach", "id": m.id, "type": PREPARING, "values": fresh(host) }),
            );
        }
        "delete" => ops = vec![json!({ "op": "delete", "id": m.id })],
        _ => {}
    }
    order_expecting(host, &m.id, &version, ops)?;
    Ok(json!({ "more": false, "tx": "", "portion": n, "phase": "done", "then": then }))
}

/// Whether `mail:deleteCampaign` will delete the campaign: no mail of it from the mailbox is still
/// open (neither frozen nor withdrawn). Asked first, since a refused call fails the whole step.
/// Once `mail` answers `mail:deleteCampaign {probe: true}` (never refused, with `deletable`), that
/// answer replaces this query.
fn campaign_deletable(host: &dyn Host, mailbox: &str, id: &str) -> Result<bool, String> {
    let w = format!("campaign = '{id}' and queueMailbox = '{mailbox}' and _frozen = false");
    let Some(mails) = all_as_system(host, MAIL, &w, crate::mailing::MAX_ROWS * 2)? else {
        return Ok(false);
    };
    Ok(mails.iter().all(|v| {
        part(v, SEND_LOG)
            .and_then(|l| attr_str(l, "outcome"))
            .as_deref()
            == Some("withdrawn")
            || part(v, MAIL)
                .and_then(|a| attr_str(a, "sendStatus"))
                .as_deref()
                == Some("cancelled")
    }))
}

/// Whether mails of the mailing are still counted in the send window of their mailbox.
fn in_window(host: &dyn Host, id: &str) -> Result<bool, String> {
    let found = host.query_as_system(
        MAIL,
        &json!({ "where": format!("campaign = '{id}' and inWindow = true"), "limit": 1 }),
    )?;
    Ok(!items(&found).0.is_empty())
}

fn progress_done(host: &dyn Host, id: &str) -> Result<u64, String> {
    Ok(mailing::progress_of(host, id)?
        .and_then(|p| part(&p, PROGRESS).cloned())
        .filter(|a| attr_str(a, "job").as_deref() == Some("discard"))
        .map_or(0, |a| attr_u64(&a, "done")))
}
