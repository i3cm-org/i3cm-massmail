//! Discarding the prepared mails of a mailing: back to a draft, prepared anew, or deleted.
//!
//! `discard {id, then}` (or the author attaching `massmail:Discarding` with `then` directly)
//! starts it; the operations drone calls `stepDiscard` until `more` is false. The steps, each
//! repeatable, go by `Discarding.phase` and work every mailbox of the campaign: the one linked (if
//! any) and every one an unfrozen mail of the campaign names, kept at `Discarding.mailboxes` from
//! the first step on (the mailbox may have changed or been unlinked since the mails were stored):
//!
//! 1. `cancel`: `mail:cancelCampaign` per mailbox until it answers `more: false` (nothing of an
//!    unapproved mailing is queued, so this is one call as a rule);
//! 2. `release`: `mail` is asked first (`mail:deleteCampaign` with `probe: true`, which writes
//!    nothing): while it counts cancelled mails of the campaign in the send window of the mailbox
//!    (`releasable`, only mails queued by older versions of `mail`), `mail:deleteCampaign` releases
//!    them, 50 per call. A call that releases the last of them goes on to delete the campaign,
//!    which `mail` refuses while other mails are open, so the module makes it only when more than
//!    50 are left or no other mail is open; else it deletes the other mails first;
//! 3. `mails`: the mails of the mailing's campaign that are not frozen, whatever mailbox they
//!    name (also one stored without its row; while some are counted in the window only the
//!    others), and then its rows without a mail (`massmail:Row`) are deleted, a portion of
//!    [`PORTION`] per call at most, one order each, and no further one once
//!    [`STEP_MS`](mailing::STEP_MS) have passed since the call started (at least one); mails left
//!    in the window are released then, once no other mail of the mailbox is open (else
//!    `massmail.campaign_open`);
//! 4. `campaign`: once the probe says the campaign can be deleted (`deletable`; else
//!    `massmail.campaign_open`, and the drone tries again later), `mail:deleteCampaign` until it
//!    answers `more: false`; the campaign is gone then (without a campaign there is nothing to do);
//! 5. then `Prepared` and `Discarding` are detached, and `then` is done: `draft` leaves a draft,
//!    `prepare` attaches `Preparing`, `delete` deletes the mailing (its list and progress go with
//!    it, see the hook `onDeleted`).
//!
//! An error of `mail` (`lock.held` or `version.changed` while the drone of `mail` holds the mails)
//! is passed on: the step writes nothing, and the drone tries it again later from the phase
//! written.
//!
//! **Nothing is deleted while a live reference from outside points to it** (a link from a
//! document to one of the mails, say, or a clone of the mailing). The module asks the kernel
//! first, as the carrier ([`crate::references`]): `discard` for a bounded sample of what it would
//! delete (the first [`SAMPLE`] mails of the campaign that are neither frozen nor sent, then the
//! rows without a mail, and with `then: "delete"` the mailing; its probe says `more: true` when
//! there is more than that), the first step (`cancel`) once more for the same, every step of
//! `mails` for its portion, and the step that deletes the mailing for that. With references in
//! the way it writes nothing and answers `massmail.referenced` with them (`discard` names those
//! the caller may read; a step, whose error stays at the mailing for everyone who reads it, names
//! none: `moreHidden` only); they are resolved
//! (unlinked, or what holds them deleted), and then it is tried again. References from frozen
//! objects hold nothing. With `then: "draft"` and `"prepare"` the mailing stays, and references
//! to it do not matter.
//!
//! An approved mailing is never discarded (`massmail.approved`). Every write of the module is
//! bound to the version of the mailing it read, so an approval in between makes it fail; a step
//! that finds the mailing approved only detaches `Discarding` and touches neither mails nor
//! campaign.

use serde_json::{Value, json};

use crate::mailing::{self, Loaded, order_expecting, progress_ops, version_of};
use crate::prepare::{may_work, start_ops};
use crate::state::{self, State};
use crate::*;

/// Mails deleted per call.
pub const PORTION: usize = 25;

const THEN: [&str; 3] = ["draft", "prepare", "delete"];

/// `discard {id, then?, probe?}`: by a writer of the mailing (with `then: "delete"`, one who may
/// delete it as well); `then` is `draft` (default), `prepare` or `delete`. Stops a running
/// preparation. Refused for an approved mailing (`massmail.approved`); a mailing already being
/// discarded answers as it is. Refused with `massmail.referenced` while live references from
/// outside point to what it would delete (only those the caller may read are named). Answers
/// `{mailing, state}`; with `probe: true` it writes nothing and answers `{mailing, probe: true,
/// allowed, blockers, total, moreHidden}` (with `state: "upgrade_pending"` for a mailing of an
/// older version left waiting, asked for its rows and the mails that never went out).
pub fn discard(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let then = str_param(params, "then").unwrap_or_else(|| "draft".into());
    let probe = match params.get("probe") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "probe",
                "probe is true or false",
                "give probe true or false",
            ));
        }
    };
    if !THEN.contains(&then.as_str()) {
        return Err(bad(
            "then",
            "then is draft, prepare or delete",
            "give then draft, prepare or delete",
        ));
    }
    // a mailing of an older version the upgrade left waiting: tried once more and brought over
    if let Ok(v) = host.get(&id)
        && let Some(a) = part(&v, MAILING)
        && a.get("status").is_some_and(|s| !s.is_null())
        && v.get("frozen").and_then(Value::as_bool) != Some(true)
    {
        let id = id_of(&v);
        if !host.may(&id, &format!("write@{MAILING}"))? {
            return Err(mailing::denied(&id));
        }
        if attr_str(a, "status").as_deref() == Some("approved") {
            return Err(error(
                "massmail.approved",
                "an approved mailing is not discarded",
                json!({ "id": id, "hint": "it is brought over once its mails are out" }),
            ));
        }
        if probe {
            // asked without writing: what discarding would delete is its rows and the mails that
            // never went out (the upgrade's own steps are not tried)
            let blocked = crate::upgrade::probe_waiting(host, &v)?.for_caller(host)?;
            let mut a = blocked.to_value();
            a["mailing"] = json!(id);
            a["probe"] = json!(true);
            a["state"] = json!("upgrade_pending");
            a["allowed"] = json!(blocked.is_empty());
            return Ok(a);
        }
        return crate::upgrade::discard_waiting(host, &v);
    }
    // a mailing whose mailbox was unlinked is discarded too (by the mailboxes its mails name)
    let m = mailing::load_any_mailbox(host, &id)?;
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
    if matches!(s, State::Discarding | State::DiscardFailed) && !probe {
        return Ok(json!({ "mailing": m.id, "state": s.key() }));
    }
    // refused before anything is written when its mails name too many mailboxes
    mailboxes(host, &m)?;
    // and while live references from outside point to what it would delete: the caller sees those
    // it may read
    let blocked = blockers(host, &m, then == "delete")?.for_caller(host)?;
    if probe {
        let mut a = blocked.to_value();
        a["mailing"] = json!(m.id);
        a["probe"] = json!(true);
        a["allowed"] = json!(blocked.is_empty());
        return Ok(a);
    }
    if !blocked.is_empty() {
        return Err(crate::references::referenced(&m.id, &blocked));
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
    let began = host.now();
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
    let m = mailing::from_view_any_mailbox(host, view, true)?;
    // the mailboxes worked: the one linked and every one a mail of the campaign names (the
    // mailbox may have changed since the mails were stored, or been unlinked), kept from the first
    // step on, since the mails that name one are deleted on the way
    let boxes = match d.get("mailboxes").and_then(Value::as_array) {
        Some(l) => l
            .iter()
            .filter_map(|b| b.as_str().map(String::from))
            .collect(),
        None => mailboxes(host, &m)?,
    };
    let mut phase = attr_str(&d, "phase").unwrap_or_else(|| "cancel".into());
    let portion = attr_u64(&d, "portion") + 1;
    let base = crate::prepare::run_base(params, &d);
    let n = portion - base;
    let set_phase = |phase: &str| json!({ "op": "update", "id": m.id, "types": { DISCARDING: { "phase": phase, "portion": portion, "runBase": base, "tx": "", "mailboxes": boxes } } });
    let campaign = |mb: &str| json!({ "mailbox": mb, "campaign": m.id });
    let delete_campaign = |mb: &str| host.call_as_system("mail:deleteCampaign", &campaign(mb));
    let more = |r: &Value| r.get("more").and_then(Value::as_bool) == Some(true);
    let step = |phase: &str| json!({ "more": true, "tx": "", "portion": n, "phase": phase });
    let then = attr_str(&d, "then").unwrap_or_else(|| "draft".into());
    if phase == "cancel" {
        // the first step asks once more for the sample `discard` asked about, before anything
        // is cancelled or deleted
        let blocked = blockers(host, &m, then == "delete")?;
        if !blocked.is_empty() {
            return Err(crate::references::referenced(&m.id, &blocked.unnamed()));
        }
        // one call per mailbox, while the time of the step lasts (the rest in the next step)
        let mut again = false;
        for (i, mb) in boxes.iter().enumerate() {
            if i > 0 && !mailing::in_time(host, began, mailing::STEP_MS) {
                again = true;
                break;
            }
            again |= more(&host.call_as_system("mail:cancelCampaign", &campaign(mb))?);
        }
        if again {
            order_expecting(host, &m.id, &version, vec![set_phase("cancel")])?;
            return Ok(step("cancel"));
        }
        phase = "release".into();
    }
    // `mail` is asked first (deleteCampaign with probe, which writes nothing and is never refused
    // for the campaign's state): a refused call would fail the whole step
    let mut probes = Vec::new();
    for mb in &boxes {
        probes.push((mb.clone(), probe(host, &campaign(mb))?));
    }
    let releasable: u64 = probes
        .iter()
        .map(|(_, p)| attr_u64_v(p, "releasable"))
        .sum();
    if phase == "release" {
        // the cancelled mails still counted in the send window are released before they are
        // deleted; a call that releases the last of them goes on to delete the campaign, which
        // `mail` refuses while open mails are left: those are deleted first
        if let Some((mb, _)) = probes.iter().find(|(_, p)| {
            let r = attr_u64_v(p, "releasable");
            r > RELEASE_SECTION || (r > 0 && attr_u64_v(p, "open") == 0)
        }) {
            delete_campaign(mb)?;
            order_expecting(host, &m.id, &version, vec![set_phase("release")])?;
            return Ok(step("release"));
        }
        phase = "mails".into();
    }
    if phase == "mails" {
        let list = to_delete(host, &m, releasable > 0)?;
        if !list.is_empty() {
            // nothing of the portion is deleted while a live reference points to it
            let ids: Vec<String> = list.iter().map(id_of).collect();
            let blocked = crate::references::probe_delete(host, &ids)?;
            if !blocked.is_empty() {
                return Err(crate::references::referenced(&m.id, &blocked.unnamed()));
            }
            // what is gone already is not deleted again
            let list: Vec<Value> = list
                .into_iter()
                .filter(|v| !blocked.gone.contains(&id_of(v)))
                .collect();
            // a row that carries a task is deleted with the task detached first; a mail is
            // deleted as it is (the carrier writes no tasks in the rooms of the mailboxes); one
            // order each (a mail's runs `mail`'s hooks), while the time of the step lasts
            let groups: Vec<Vec<Value>> = list
                .iter()
                .map(|v| {
                    if has(v, ROW) {
                        crate::task::delete_ops(v)
                    } else {
                        vec![json!({ "op": "delete", "id": id_of(v) })]
                    }
                })
                .collect();
            let ran = mailing::orders_in_time(host, &m.id, &version, groups, began)?;
            let mut ops = vec![set_phase("mails")];
            let done = progress_done(host, &m.id)? + ran as u64;
            ops.extend(progress_ops(host, &m, "discard", done, 0)?);
            // bound to the version read once more; a row deleted is a part of the mailing and
            // gave it a new version in this order, so then the hold of the first order binds it
            if list[..ran].iter().any(|v| has(v, ROW)) {
                host.order_as_system(&Value::Array(ops))?;
            } else {
                order_expecting(host, &m.id, &version, ops)?;
            }
            return Ok(step("mails"));
        }
        if let Some((mb, p)) = probes.iter().find(|(_, p)| attr_u64_v(p, "releasable") > 0) {
            // only mails still counted in the window are left: release them now, which deletes
            // the campaign with the last of them; `mail` refuses that while a mail is open (sent
            // and not frozen yet)
            if attr_u64_v(p, "open") > 0 {
                return Err(campaign_open(&m.id, p));
            }
            delete_campaign(mb)?;
            order_expecting(host, &m.id, &version, vec![set_phase("mails")])?;
            return Ok(step("release"));
        }
        phase = "campaign".into();
    }
    if phase == "campaign" {
        if then == "delete" {
            // the mailing itself, before its campaign goes
            let blocked =
                crate::references::probe_with_mailing(host, std::slice::from_ref(&m.id), &m.id)?;
            if !blocked.is_empty() {
                return Err(crate::references::referenced(&m.id, &blocked.unnamed()));
            }
        }
        let mut again = false;
        for (i, (mb, p)) in probes
            .iter()
            .filter(|(_, p)| !p["campaign"].is_null())
            .enumerate()
        {
            if p.get("deletable").and_then(Value::as_bool) != Some(true) {
                return Err(campaign_open(&m.id, p));
            }
            // one call per mailbox, while the time of the step lasts
            if i > 0 && !mailing::in_time(host, began, mailing::STEP_MS) {
                again = true;
                break;
            }
            again |= more(&delete_campaign(mb)?);
        }
        if again {
            order_expecting(host, &m.id, &version, vec![set_phase("campaign")])?;
            return Ok(step("campaign"));
        }
    }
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
            ops.extend(start_ops(host, &m.id)?);
        }
        // a task the mailing still carries (the module's own, or one without a role) is taken
        // off first: the kernel would ask `delete` on its marker
        "delete" => ops = crate::task::delete_ops(&m.view),
        _ => {}
    }
    order_expecting(host, &m.id, &version, ops)?;
    Ok(json!({ "more": false, "tx": "", "portion": n, "phase": "done", "then": then }))
}

fn campaign_open(id: &str, p: &Value) -> String {
    error(
        "massmail.campaign_open",
        "mails of the campaign are still open at mail",
        json!({ "id": id, "open": p.get("open"), "sent": p.get("sent"), "failed": p.get("failed"),
            "hint": "the step is tried again later; mails of the campaign that are neither sent nor withdrawn keep it" }),
    )
}

/// The mailboxes of a mailing's campaign: the one linked and every one an unfrozen mail of the
/// campaign names; more than [`MAILBOXES`] are refused (`massmail.too_many_mailboxes`), since
/// mails of a mailbox not worked would be deleted without their campaign being cancelled.
fn mailboxes(host: &dyn Host, m: &Loaded) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = refs(&m.view, "mailbox");
    loop {
        let mut w = format!(
            "campaign = '{}' and _frozen = false and queueMailbox.exists()",
            m.id
        );
        for b in &out {
            w.push_str(&format!(" and queueMailbox != '{b}'"));
        }
        let (list, _) = items(&host.query_as_system(MAIL, &json!({ "where": w, "limit": 1 }))?);
        match list
            .first()
            .and_then(|v| part(v, MAIL))
            .and_then(|a| attr_str(a, "queueMailbox"))
        {
            Some(b) if out.len() < MAILBOXES => out.push(b),
            Some(_) => {
                return Err(error(
                    "massmail.too_many_mailboxes",
                    "the mails of the campaign name more mailboxes than discarding works",
                    json!({ "id": m.id, "max": MAILBOXES, "hint": "withdraw and delete the mails of the other mailboxes at mail first" }),
                ));
            }
            None => break,
        }
    }
    Ok(out)
}

/// The most mailboxes discarding works for one mailing.
const MAILBOXES: usize = 20;

/// Mails `mail` releases per call of `mail:deleteCampaign`.
pub const RELEASE_SECTION: u64 = 50;

/// `mail:deleteCampaign {probe: true}` for the mailing's campaign: `{campaign, releasable, open,
/// sent, failed, more, deletable}`; writes nothing. Missing rights (`allowed` present and not `true`)
/// fail the step, as the call did with older versions of `mail`, before anything is released or
/// deleted.
fn probe(host: &dyn Host, campaign: &Value) -> Result<Value, String> {
    let mut p = campaign.clone();
    p["probe"] = json!(true);
    crate::probe_allowed(host.call_as_system("mail:deleteCampaign", &p)?)
}

fn attr_u64_v(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

/// The next objects to delete: the mails of the mailing's campaign that are neither frozen nor
/// sent, whatever mailbox they name (also a mail stored without its row; with `window`, only those
/// not counted in the send window any more), then its rows without a mail, at most [`PORTION`].
fn to_delete(host: &dyn Host, m: &Loaded, window: bool) -> Result<Vec<Value>, String> {
    let mut w = format!("campaign = '{}' and _frozen = false", m.id);
    if window {
        w.push_str(" and (inWindow.empty() or inWindow = false)");
    }
    // a mail sent already is `mail`'s until it freezes: it keeps the campaign (the step reports
    // `massmail.campaign_open` and is tried again); read past those, page by page
    let (mut mails, mut read, mut after) = (Vec::new(), 0usize, None::<String>);
    loop {
        let mut f = json!({ "where": w, "limit": 200 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query_as_system(MAIL, &f)?);
        read += list.len();
        mails.extend(
            list.iter()
                .filter(|v| {
                    part(v, SEND_LOG)
                        .and_then(|l| attr_str(l, "outcome"))
                        .as_deref()
                        != Some("sent")
                })
                .cloned(),
        );
        match next {
            Some(nx) if !list.is_empty() && mails.len() < PORTION && read < READ_MAX => {
                after = Some(nx)
            }
            _ => break,
        }
    }
    mails.truncate(PORTION);
    if !mails.is_empty() {
        return Ok(mails);
    }
    let f = json!({ "where": format!("mailingId = '{}'", m.id), "limit": PORTION });
    Ok(items(&host.query_as_system(ROW, &f)?).0)
}

/// Mails a step reads at most to find those to delete.
const READ_MAX: usize = 2000;

/// The references from outside in the way of discarding a mailing, as the carrier sees them, for
/// a bounded sample of what it would delete: the first [`SAMPLE`] mails of its campaign that are
/// neither frozen nor sent, then (with room left) its rows without a mail, and with `mailing` the
/// mailing (its rows go with it then). `sample` is set when there is more than that: the steps ask
/// about every portion before they delete it.
fn blockers(
    host: &dyn Host,
    m: &Loaded,
    mailing: bool,
) -> Result<crate::references::Blocked, String> {
    let w = format!("campaign = '{}' and _frozen = false", m.id);
    let (mails, next) =
        items(&host.query_as_system(MAIL, &json!({ "where": w, "limit": SAMPLE }))?);
    let mut more = next.is_some() && !mails.is_empty();
    let mut ids: Vec<String> = mails
        .iter()
        .filter(|v| {
            part(v, SEND_LOG)
                .and_then(|l| attr_str(l, "outcome"))
                .as_deref()
                != Some("sent")
        })
        .map(id_of)
        .collect();
    if mailing {
        ids.push(m.id.clone());
        let mut b = crate::references::probe_with_mailing(host, &ids, &m.id)?;
        b.sample = more;
        return Ok(b);
    }
    if more || mails.len() >= SAMPLE {
        more = true;
    } else {
        let f =
            json!({ "where": format!("mailingId = '{}'", m.id), "limit": SAMPLE - mails.len() });
        let (rows, next) = items(&host.query_as_system(ROW, &f)?);
        more = next.is_some() && !rows.is_empty();
        ids.extend(rows.iter().map(id_of));
    }
    let mut b = crate::references::probe_delete(host, &ids)?;
    b.sample = more;
    Ok(b)
}

/// Mails (and rows) `discard` and the first step ask about at most; the steps ask about the rest
/// portion by portion.
pub const SAMPLE: usize = 100;

fn progress_done(host: &dyn Host, id: &str) -> Result<u64, String> {
    Ok(mailing::progress_of(host, id)?
        .and_then(|p| part(&p, PROGRESS).cloned())
        .filter(|a| attr_str(a, "job").as_deref() == Some("discard"))
        .map_or(0, |a| attr_u64(&a, "done")))
}
