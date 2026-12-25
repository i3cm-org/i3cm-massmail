//! The module's schedule, `watch`: once an hour, as the module's carrier, it does what no hook
//! sees happen:
//!
//! - an approved mailing whose hand-over is done and none of whose mails still carries the order
//!   to send (`mail:SendOrder`) is closed (`massmail:Closed`, with its numbers);
//! - an approved mailing (sending or stopped) whose campaign was cancelled or deleted at `mail`
//!   without the module (by an account that may write campaigns there) ends as if it was stopped
//!   with `final`: with mails still carrying the order, `massmail:Stopping` gets `final` and the
//!   operations drone withdraws them (`stepCancel`); without, it is closed at once. Nothing is
//!   sent. A cancelled campaign is read as the carrier. A campaign the carrier does not find is
//!   never taken as deleted on that read alone (it may lie where the carrier's rights do not
//!   reach): `mail` itself is asked (`mail:deleteCampaign` with `probe: true`, which only looks),
//!   and only its answer `campaign: null` ends the mailing; else the mailing stays as it is
//!   (counted in `unconfirmed`). A mailing with no mail at `mail` never had a campaign, and a
//!   sending one with no mail carrying the order closes by its mails alone: neither is asked;
//! - the reason of a close follows from the mails alone, the same in every case: `ended` when a
//!   mail was withdrawn (or a hand-over stopped half-way left mails without the order), else
//!   `sent`;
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
//! it, filter `freezable`) is skipped and counted as `unfreezable`. A call that fails aborts the
//! whole order, so `mail` is asked about a campaign only after the other work, only in a run
//! that wrote nothing else and within [`BUDGET_MS`], only where `mail`'s rights for the call hold
//! ([`may_probe`], asked as `mail` asks them), at most [`MAX_PROBES`] calls and no more once one
//! mailing was ended on its answer; the others wait for the next run. The list of mailings to
//! confirm starts at another place every hour ([`probe_start`]), so that mailings that are never
//! confirmed do not block the others. A run that writes something else asks nothing: an
//! installation whose watch writes in every run never confirms a missing campaign. A read of a
//! campaign that fails decides nothing.
//! Answers `{visited, closed, frozen, tasks, ended, left, unfreezable, unconfirmed}` (`ended`:
//! mailings set ending or closed with reason `ended`; those closed count in `closed` too;
//! `unconfirmed`: mailings whose campaign the carrier did not find and `mail` did not confirm
//! gone in this run).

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
/// The most campaigns one run asks `mail` about (`mail:deleteCampaign` with `probe`).
pub const MAX_PROBES: usize = 3;
/// The marker of sending from a mailbox at `mail` (profile `sender`).
const SEND_RIGHT: &str = "create@mail:SendRight";

/// Where in the list of `len` mailings to confirm a run starts asking: [`MAX_PROBES`] places on
/// every hour (`(hours since the epoch × MAX_PROBES) mod len`), so that with a run every hour each
/// mailing is among the first asked within `ceil(len / MAX_PROBES)` runs.
fn probe_start(host: &dyn Host, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let hours = host.now().timestamp().max(0) as u64 / 3600;
    ((hours % len as u64) as usize * MAX_PROBES) % len
}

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Campaign {
    /// There and not cancelled, or nothing to judge by: the mailing names no mailbox, the read
    /// failed, or the mailing has no mail at `mail` (so no campaign was ever made for it).
    Running,
    /// Read cancelled.
    Cancelled,
    /// Not found by the carrier's read: deleted at `mail`, or out of the carrier's sight. Only
    /// `mail` itself confirms it ([`gone_at_mail`]).
    Unseen,
    /// Not there, as `mail` confirmed.
    Missing,
}

/// The campaign of the mailing `view` from its mailbox, read as the carrier (one query). A read
/// that fails counts as `Running`: nothing is decided on it.
fn campaign(host: &dyn Host, view: &Value) -> Campaign {
    let id = id_of(view);
    let Some(mb) = refs(view, "mailbox").into_iter().next() else {
        return Campaign::Running;
    };
    if [&id, &mb].iter().any(|s| s.contains('\'')) {
        return Campaign::Running;
    }
    let w = format!("mailing = '{id}' and queueMailbox = '{mb}'");
    let Ok(found) = host.query_as_system(CAMPAIGN, &json!({ "where": w, "limit": 1 })) else {
        return Campaign::Running;
    };
    match items(&found).0.first() {
        None => Campaign::Unseen,
        Some(c) if part(c, CAMPAIGN).and_then(|a| a.get("cancelled")) == Some(&json!(true)) => {
            Campaign::Cancelled
        }
        Some(_) => Campaign::Running,
    }
}

/// A value `mail` takes into a filter literal, as `mail` checks the ids of a call: printable
/// ASCII without quotes and backslashes, at most 200 characters.
fn literal_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 200
        && v.chars()
            .all(|c| c.is_ascii_graphic() && c != '\'' && c != '\\')
}

/// The rooms at which `mail` may ask its rights for the mailbox `mbv` (read as the carrier): the
/// room the mailbox points to (`references.room`), as `mail` asks there first; else the rooms the
/// mailbox lies in. Without a room link `mail` takes the first of them that is none of its work
/// rooms, which the module does not know: then the rights must hold at every one of them.
fn mailbox_rooms(mbv: &Value) -> Vec<String> {
    if let Some(r) = refs(mbv, "room").into_iter().next() {
        return vec![r];
    }
    let listed: Vec<String> = mbv
        .get("rooms")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    if listed.is_empty() {
        return room_of(mbv).into_iter().collect();
    }
    listed
}

/// Whether the carrier may call `mail:deleteCampaign` for the mailing `view` from the mailbox
/// `mb`, asked as `mail` asks it: the mailbox reads as a mailbox, both ids stand in a filter, and
/// at the room of the mailbox ([`mailbox_rooms`]) the carrier may create mails and either writes
/// for the mailing module (`create@mail:CampaignWrite`, the mailing reading as a mailing), is the
/// mailing's dispatcher, or may send from the mailbox (`create@mail:SendRight`).
fn may_probe(host: &dyn Host, view: &Value, mb: &str) -> Result<bool, String> {
    let id = id_of(view);
    if !literal_ok(mb) || !literal_ok(id.trim()) {
        return Ok(false);
    }
    let Ok(mbv) = host.get_as_system(mb) else {
        return Ok(false);
    };
    if !has(&mbv, MAILBOX) {
        return Ok(false);
    }
    let rooms = mailbox_rooms(&mbv);
    if rooms.is_empty() {
        return Ok(false);
    }
    let me = host.carrier()?;
    let dispatcher = part(view, MAILING)
        .and_then(|a| a.get("dispatcher"))
        .and_then(Value::as_str)
        == Some(me.as_str());
    for room in &rooms {
        if !host.may(room, &format!("create@{MAIL}"))? {
            return Ok(false);
        }
        let writer = host.may(room, CAMPAIGN_WRITE)? && has(view, MAILING);
        if !writer && !dispatcher && !host.may(room, SEND_RIGHT)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `mail` itself says the campaign of the mailing `view` is gone: `mail:deleteCampaign`
/// with `probe: true` (it only looks, writes nothing and reads the campaign as `mail`'s carrier)
/// answers `campaign: null`. `None` when the carrier may not ask ([`may_probe`]: a call that fails
/// aborts the whole order, so it is asked only where `mail`'s rights hold) or the answer is no
/// probe; `Some` once the call was made.
fn gone_at_mail(host: &dyn Host, view: &Value) -> Result<Option<bool>, String> {
    let Some(mb) = refs(view, "mailbox").into_iter().next() else {
        return Ok(None);
    };
    if !may_probe(host, view, &mb)? {
        return Ok(None);
    }
    let p = host.call_as_system(
        "mail:deleteCampaign",
        &json!({ "mailbox": mb, "campaign": id_of(view).trim(), "probe": true }),
    )?;
    let answered = p.get("probe") == Some(&json!(true))
        && p.get("campaign")
            .is_some_and(|c| c.is_null() || c.is_string());
    Ok(Some(answered && p["campaign"].is_null()))
}

/// What settling a sending or stopped mailing did.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    Nothing,
    /// `Stopping` with `final` set: the drone withdraws the rest.
    Ending,
    /// Closed, with reason `ended` (`true`) or `sent`.
    Closed(bool),
}

/// A sending or stopped mailing with its campaign `c` (`Running`, or gone: `Cancelled`,
/// `Missing`) and its numbers `n`. Its campaign gone and mails still carrying the order, it ends
/// as if stopped with `final`. Without such mails it is closed, a stopped one only when its
/// campaign is gone; the reason follows from its mails alone: `ended` when a mail was withdrawn
/// or never handed over, else `sent`.
fn settle(
    host: &dyn Host,
    view: &Value,
    s: State,
    c: Campaign,
    n: &serde_json::Map<String, Value>,
) -> Result<Settled, String> {
    let id = id_of(view);
    let version = crate::mailing::version_of(view);
    let num = |k: &str| n.get(k).and_then(Value::as_u64).unwrap_or(0);
    let gone = matches!(c, Campaign::Cancelled | Campaign::Missing);
    if num("open") > 0 {
        if !gone {
            return Ok(Settled::Nothing);
        }
        // as if stopped with `final`: the drone withdraws the rest and closes
        let op = if has(view, STOPPING) {
            json!({ "op": "update", "id": id, "types": { STOPPING: { "final": true } } })
        } else {
            json!({ "op": "attach", "id": id, "type": STOPPING, "values": { "at": stamp(host.now()), "final": true } })
        };
        crate::mailing::order_expecting(host, &id, &version, vec![op])?;
        return Ok(Settled::Ending);
    }
    if s == State::Stopped && !gone {
        return Ok(Settled::Nothing);
    }
    // withdrawn mails, or mails a hand-over stopped half-way never gave the order
    let ended = num("cancelled") > 0 || (has(view, HANDOVER) && num("handed") < num("mails"));
    let ops = close_ops(host, view, if ended { "ended" } else { "sent" }, n);
    crate::mailing::order_expecting(host, &id, &version, ops)?;
    Ok(Settled::Closed(ended))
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
    // sending and stopped mailings whose campaign the carrier did not find
    let mut unseen = Vec::new();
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
                let mut c = campaign(host, &view);
                if s == State::Stopped && c == Campaign::Running {
                    continue;
                }
                let n = counts(host, id)?;
                let num = |k: &str| n.get(k).and_then(Value::as_u64).unwrap_or(0);
                // without a mail at `mail` no campaign was made; a sending mailing with no mail
                // carrying the order closes by its mails alone: neither needs the campaign
                if c == Campaign::Unseen
                    && (num("mails") == 0 || (s == State::Sending && num("open") == 0))
                {
                    c = Campaign::Running;
                }
                if c == Campaign::Unseen {
                    // only `mail` confirms it, after the other work of the run
                    unseen.push((view, s, n));
                    continue;
                }
                match settle(host, &view, s, c, &n)? {
                    Settled::Nothing => {}
                    Settled::Ending => ending += 1,
                    Settled::Closed(ended) => {
                        closed += 1;
                        ended_now += u64::from(ended);
                    }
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
    // A campaign the carrier did not find is asked of `mail` (at most [`MAX_PROBES`] calls), and
    // only in a run that wrote nothing else: a call that fails aborts the whole order, and so
    // undoes nothing but the probe. Once one mailing is settled on a probe, no further probe is
    // asked. The list starts at another place every hour ([`probe_start`]), so that mailings that
    // are never confirmed do not keep the others from being asked.
    let mut unconfirmed = 0u64;
    let quiet = closed + frozen_n + tasks + ending == 0;
    let mut probes = 0usize;
    let from = probe_start(host, unseen.len());
    for (view, s, n) in unseen[from..].iter().chain(&unseen[..from]) {
        let wrote = closed + ending > 0;
        if !quiet
            || wrote
            || probes >= MAX_PROBES
            || (host.now() - start).num_milliseconds() >= BUDGET_MS
        {
            unconfirmed += 1;
            continue;
        }
        let gone = gone_at_mail(host, view)?;
        // only a call made counts: one the carrier may not make spends nothing
        probes += usize::from(gone.is_some());
        if gone != Some(true) {
            unconfirmed += 1;
            continue;
        }
        match settle(host, view, *s, Campaign::Missing, n)? {
            Settled::Nothing => {}
            Settled::Ending => ending += 1,
            Settled::Closed(ended) => {
                closed += 1;
                ended_now += u64::from(ended);
            }
        }
    }
    let left = found.len() as u64 - visited;
    Ok(
        json!({ "visited": visited, "closed": closed, "frozen": frozen_n, "tasks": tasks, "ended": ending + ended_now, "left": left, "unfreezable": unfreezable, "unconfirmed": unconfirmed }),
    )
}
