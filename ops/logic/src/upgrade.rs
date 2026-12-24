//! `upgradeStock`: brings the mailings of an older version (0.3.0 and earlier: the state in the
//! attribute `status`, rows as `massmail:Delivery`, the list as the mailing's content) into the
//! form of this version. It runs as the lifecycle hook `upgrade`, as the module's carrier, in
//! sections: every call works on one mailing and answers `more: true` while some are left; the
//! kernel calls again, and answers `module.upgrade_pending` for the module meanwhile.
//!
//! 1. **Nothing may be on its way.** An approved mailing whose rows are not all handed over
//!    (`handedSeq` below `rows`) refuses the upgrade (`massmail.upgrade_pending`) before anything
//!    is written: let it finish, or cancel it, with the older version first.
//! 2. **Finished mailings** (`approved`, `cancelled`): the generator is removed, the mailing gets
//!    `massmail:Closed` (reason `sent` or `ended`, the numbers it kept) and is frozen; its rows
//!    stay as records.
//! 3. **Drafts**: the rows are deleted (a portion per call), the list (the mailing's content)
//!    becomes a `massmail:RecipientList` the mailing links to, the attributes of the older version
//!    are emptied, a task or preparation of the older version is detached, and a mailing with a
//!    list gets `massmail:Preparing`: the operations drone prepares it anew.
//!
//! `status` goes at every mailing, but only once nothing it holds back can go out at `mail`
//! (`mail` asks a mailing with a `status` for its approval when it sends; emptied, its held mails
//! would go out): a mailing that is not approved has its campaign cancelled
//! (`mail:cancelCampaign` per mailbox, where a campaign is or a mail of it names the mailbox). A
//! draft then has its mails that never went out deleted and, once no unfrozen mail of the campaign
//! (whatever mailbox it names, or none) may still go out, its campaign deleted
//! (`mail:deleteCampaign`), so that a preparation starts a new one; a finished mailing keeps its
//! mails as records. One that is not settled keeps its `status`, gets the reason at
//! `upgradeWaiting`, is tried again in a further round, and after [`ROUNDS`] is named in
//! `state.waiting`; the hourly `watchUpgrade` goes on with it.
//!
//! Every step goes by what the objects carry (an attribute `status` at an open mailing, the mark
//! of a try at `upgradeWaiting`), so a section can run twice. A call of `mail` that fails cannot
//! be caught: the kernel discards the section and calls it again later with the same state. So
//! every try is marked in a section of its own first, and a mark found from a try a while ago
//! leaves that mailing waiting (`error:call_failed`) for `watchUpgrade`; the others go on.

use serde_json::{Map, Value, json};

use crate::mailing::{LEGACY_ATTRS, ListOptions};
use crate::prepare::start_ops;
use crate::task;
use crate::watch::module_only;
use crate::*;

/// Rows of an older version deleted per call and mailing.
pub const ROWS: usize = 200;

fn pending(id: &str) -> String {
    error(
        "massmail.upgrade_pending",
        "an approved mailing is still being handed over",
        json!({ "id": id, "hint": "let it finish or cancel it with the older version of the module, then update again" }),
    )
}

fn remove_generator(host: &dyn Host, a: &Map<String, Value>) -> Result<(), String> {
    let Some(g) = attr_str(a, "generator") else {
        return Ok(());
    };
    match host.generator(&json!({ "action": "remove", "id": g })) {
        Ok(_) => Ok(()),
        Err(e) if error_id_of(&e).as_deref() == Some("generator.not_found") => Ok(()),
        Err(e) => Err(e),
    }
}

/// The operations that detach a task of the module and a preparation of the older version.
fn detach_old(view: &Value, id: &str) -> Vec<Value> {
    let mut ops = Vec::new();
    if let Some((a, _)) = task::held(view)
        && task::is_own(&a)
    {
        ops.extend(task::detach_ops(id));
    }
    if has(view, PREPARING) {
        ops.push(json!({ "op": "detach", "id": id, "type": PREPARING }));
    }
    ops
}

fn finish(host: &dyn Host, view: &Value, a: &Map<String, Value>) -> Result<(), String> {
    let id = id_of(view);
    remove_generator(host, a)?;
    let status = attr_str(a, "status").unwrap_or_default();
    let at = attr_str(a, "handedAt")
        .or_else(|| attr_str(a, "approvedAt"))
        .unwrap_or_else(|| stamp(host.now()));
    let mut ops = detach_old(view, &id);
    ops.push(
        json!({ "op": "attach", "id": id, "type": CLOSED, "values": {
        "at": at,
        "reason": if status == "approved" { "sent" } else { "ended" },
        "mails": attr_u64(a, "rows"),
        "handed": attr_u64(a, "handedSeq"),
        "failed": attr_u64(a, "failedRows"),
        "skippedRows": attr_u64(a, "skipped"),
        "errorRows": attr_u64(a, "checkFailed"),
        "migrated": true,
    } }),
    );
    // `status` goes, the other old attributes stay as records: `mail` asks a mailing that keeps
    // a `status` for its approval when it sends, and the module never writes one any more
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: {
        "status": null, "upgradeWaiting": null, "upgradeWaitingAt": null } } }));
    ops.push(json!({ "op": "freeze", "id": id }));
    host.order_as_system(&Value::Array(ops))?;
    Ok(())
}

/// A draft; answers whether it is done (rows left: not yet).
fn draft(host: &dyn Host, view: &Value) -> Result<bool, String> {
    let id = id_of(view);
    let rows = host.query_as_system(
        DELIVERY,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": ROWS }),
    )?;
    let (rows, _) = items(&rows);
    if !rows.is_empty() {
        let ops: Vec<Value> = rows
            .iter()
            .map(|r| json!({ "op": "delete", "id": id_of(r) }))
            .collect();
        host.order_as_system(&Value::Array(ops))?;
        return Ok(false);
    }
    let a = part(view, MAILING).cloned().unwrap_or_default();
    let mut ops = detach_old(view, &id);
    let content = view.get("content").filter(|c| c.is_object());
    let has_list = content.is_some() && refs(view, "list").is_empty();
    if has_list {
        let c = content.cloned().unwrap_or_default();
        let opts = attr_str(&a, "listOptions")
            .map(|s| ListOptions::from_json(&s))
            .unwrap_or_else(|| ListOptions::from_json("{}"));
        let ticket = host.content_ticket_as_system(&id)?;
        let filename = c
            .get("filename")
            .and_then(Value::as_str)
            .unwrap_or("recipients.csv");
        let room = room_of(view).unwrap_or_else(|| ROOM.into());
        ops.push(
            json!({ "op": "create", "ref": "list", "room": room, "types": { LIST: {
            "name": filename, "mailingId": id, "options": opts.to_json() } } }),
        );
        ops.push(
            json!({ "op": "content", "id": "list", "ticket": ticket, "filename": filename,
            "mediaType": c.get("mediaType").cloned().unwrap_or(json!("text/csv")) }),
        );
        ops.push(json!({ "op": "link", "reference": LINK_LIST, "from": id, "to": "list" }));
    }
    let prepare = has_list || !refs(view, "list").is_empty();
    // `dispatcher` is written by the preparation that starts here, not emptied first
    let cleared: Map<String, Value> = LEGACY_ATTRS
        .iter()
        .chain(UPGRADE_ATTRS)
        .filter(|k| a.contains_key(**k) && !(prepare && **k == "dispatcher"))
        .map(|k| ((*k).to_string(), Value::Null))
        .collect();
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: cleared } }));
    if prepare {
        ops.extend(start_ops(host, &id)?);
    }
    host.order_as_system(&Value::Array(ops))?;
    Ok(true)
}

/// Calls of `mail:cancelCampaign` (and of `mail:deleteCampaign`) per mailbox and mailing in one
/// call at most.
const CANCEL_CALLS: usize = 20;
/// Rounds over the mailings left waiting within one upgrade; `watchUpgrade` goes on after it.
const ROUNDS: u64 = 3;
/// Mailings left waiting `watchUpgrade` tries per run at most: one, since a call of `mail` that
/// fails discards the whole run.
pub const WATCH_MAILINGS: usize = 1;
/// Unfrozen mails of one campaign read per try at most; with more the mailing waits (`counting`).
pub const COUNT_MAX: usize = 2000;
/// Mails of a campaign never sent (drafts, failed ones) deleted per try at most, 50 per order.
const DELETE_MAX: usize = 200;

/// The attributes the upgrade writes at a mailing it left waiting: why (`upgradeWaiting`) and
/// when it last tried (`upgradeWaitingAt`). Written by the module only; emptied when the mailing is
/// brought over.
pub(crate) const UPGRADE_ATTRS: &[&str] = &["upgradeWaiting", "upgradeWaitingAt"];

fn send_status(mail: &Value) -> String {
    part(mail, MAIL)
        .and_then(|a| attr_str(a, "sendStatus"))
        .unwrap_or_default()
}

/// Whether a mail at `mail` may still go out: it has the order to send, or it is queued in the
/// way of an older version (no outcome yet, and neither a draft nor cancelled, withdrawn, sent
/// or failed).
fn queued(mail: &Value) -> bool {
    if has(mail, SEND_ORDER) {
        return true;
    }
    let done = ["withdrawn", "sent", "failed"];
    if part(mail, SEND_LOG)
        .and_then(|l| attr_str(l, "outcome"))
        .is_some_and(|o| done.contains(&o.as_str()))
    {
        return false;
    }
    !["draft", "cancelled", "withdrawn", "sent", "failed"].contains(&send_status(mail).as_str())
}

/// Whether a mail of the campaign never went out and nothing holds it: a draft or a failed one
/// without the order to send. It would keep the campaign from being deleted; the module deletes it.
fn unsent(mail: &Value) -> bool {
    !has(mail, SEND_ORDER) && ["draft", "failed"].contains(&send_status(mail).as_str())
}

/// The unfrozen mails of a mailing's campaign at `mail`, whatever mailbox they name (or none).
struct CampaignMails {
    /// The mailboxes they name.
    boxes: Vec<String>,
    /// The first that may still go out, with the mailbox it names.
    open: Option<(String, Option<String>)>,
}

/// Reads the unfrozen mails of a mailing's campaign, at most [`COUNT_MAX`]: `None` with more.
fn campaign_mails(host: &dyn Host, id: &str) -> Result<Option<CampaignMails>, String> {
    let Some(all) = all_as_system(
        host,
        MAIL,
        &format!("campaign = '{id}' and _frozen = false"),
        COUNT_MAX,
    )?
    else {
        return Ok(None);
    };
    let mut c = CampaignMails {
        boxes: Vec::new(),
        open: None,
    };
    for m in &all {
        let mb = part(m, MAIL).and_then(|a| attr_str(a, "queueMailbox"));
        if let Some(b) = &mb
            && !c.boxes.contains(b)
        {
            c.boxes.push(b.clone());
        }
        if c.open.is_none() && queued(m) {
            c.open = Some((id_of(m), mb));
        }
    }
    Ok(Some(c))
}

/// Deletes up to [`DELETE_MAX`] mails of a campaign that never went out and that nothing holds
/// ([`unsent`]), 50 per order, reading at most [`COUNT_MAX`] candidates; answers whether more of
/// them are left.
fn delete_unsent(host: &dyn Host, id: &str) -> Result<bool, String> {
    let w = format!(
        "campaign = '{id}' and _frozen = false and (sendStatus = 'draft' or sendStatus = 'failed')"
    );
    let (mut found, mut read, mut after) = (Vec::new(), 0usize, None::<String>);
    loop {
        let mut f = json!({ "where": w, "limit": 200 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query_as_system(MAIL, &f)?);
        read += list.len();
        found.extend(list.iter().filter(|m| unsent(m)).map(id_of));
        match next {
            Some(nx) if !list.is_empty() && found.len() <= DELETE_MAX && read < COUNT_MAX => {
                after = Some(nx)
            }
            _ => break,
        }
    }
    for part in found[..found.len().min(DELETE_MAX)].chunks(50) {
        let ops: Vec<Value> = part
            .iter()
            .map(|m| json!({ "op": "delete", "id": m }))
            .collect();
        host.order_as_system(&Value::Array(ops))?;
    }
    Ok(found.len() > DELETE_MAX)
}

/// Whether nothing of a mailing of an older version can go out at `mail` any more, so that its
/// `status` may go (`mail` asks a mailing with a `status` for its approval when it sends: emptied,
/// mails it held back would go out). A mailing that is not approved has its campaign cancelled
/// first, per mailbox where a campaign is or an unfrozen mail of it names the mailbox (cancelling
/// creates a cancelled campaign, which then stops any later sending of those mails). A draft,
/// which is prepared anew, has its mails that never went out deleted (before they are counted, so
/// that a large campaign shrinks try by try) and its campaign deleted after; a finished mailing
/// keeps its mails as records, and its cancelled campaign may stay. A mail sent but not frozen yet
/// keeps the campaign until `mail` freezes it. Answers `Ok(Err(reason))` while it has to wait
/// (`unsent` while mails that never went out are still being deleted).
pub(crate) fn settled(
    host: &dyn Host,
    view: &Value,
    status: &str,
) -> Result<Result<(), String>, String> {
    let approved = status == "approved";
    let renew = !approved && status != "cancelled";
    let id = id_of(view);
    let read = |host: &dyn Host| campaign_mails(host, &id);
    // with more than can be counted: the mailboxes linked only, the count waits for the deleting
    let named = read(host)?.map(|c| c.boxes).unwrap_or_default();
    let mut boxes = refs(view, "mailbox");
    for b in &named {
        if !boxes.contains(b) {
            boxes.push(b.clone());
        }
    }
    let probe = |mb: &str| -> Result<Value, String> {
        let p = host.call_as_system(
            "mail:deleteCampaign",
            &json!({ "mailbox": mb, "campaign": id, "probe": true }),
        )?;
        if p.get("deletable").and_then(Value::as_bool).is_none() {
            return Err(error(
                "massmail.bad_answer",
                "mail:deleteCampaign answered no probe",
                json!({ "hint": "update the module mail" }),
            ));
        }
        Ok(p)
    };
    let has_campaign = |p: &Value| p.get("campaign").is_some_and(|c| !c.is_null());
    if !approved {
        for mb in &boxes {
            if !named.contains(mb) && !has_campaign(&probe(mb)?) {
                continue;
            }
            let campaign = json!({ "mailbox": mb, "campaign": id });
            let mut n = 0;
            while more(&host.call_as_system("mail:cancelCampaign", &campaign)?) {
                n += 1;
                if n >= CANCEL_CALLS {
                    return Ok(Err("cancelling".into()));
                }
            }
        }
    }
    // the mails of a draft that never went out: deleted, they keep the campaign from going
    if renew && delete_unsent(host, &id)? {
        return Ok(Err(UNSENT.into()));
    }
    let Some(now) = read(host)? else {
        return Ok(Err("counting".into()));
    };
    if let Some((mail, mb)) = now.open {
        return Ok(Err(match mb {
            Some(_) => format!("queued:{mail}"),
            None => format!("no_mailbox:{mail}"),
        }));
    }
    if !approved {
        for mb in &boxes {
            let p = probe(mb)?;
            if !has_campaign(&p) {
                continue;
            }
            if p.get("deletable").and_then(Value::as_bool) == Some(true) {
                let campaign = json!({ "mailbox": mb, "campaign": id });
                let mut n = 0;
                while more(&host.call_as_system("mail:deleteCampaign", &campaign)?) {
                    n += 1;
                    if n >= CANCEL_CALLS {
                        return Ok(Err("deleting".into()));
                    }
                }
            }
            // a draft is prepared anew and needs its campaign gone (a mail sent but not frozen
            // yet keeps it); of a finished mailing a cancelled campaign may stay
            if renew && has_campaign(&probe(mb)?) {
                return Ok(Err(format!("campaign:{mb}")));
            }
        }
    }
    Ok(Ok(()))
}

/// The reason while mails of a draft that never went out are being deleted: progress, tried
/// again in the same round.
const UNSENT: &str = "unsent";

fn more(answer: &Value) -> bool {
    answer.get("more").and_then(Value::as_bool) == Some(true)
}

/// What one section did: mailings brought over, those left waiting (id, reason), and whether
/// there were any to work.
type Section = (u64, Vec<(String, String)>, bool);

/// More mailings of an older version than the upgrade reads: an error, never an empty list.
fn too_many(max: usize) -> String {
    error(
        "massmail.too_many_open",
        "more mailings of an older version than the upgrade reads",
        json!({ "type": MAILING, "max": max, "hint": "delete old mailings with the older version first" }),
    )
}

/// The most mailings of an older version the upgrade reads.
const LEGACY_MAX: usize = 100_000;

/// The mailings of an older version not brought over yet (a `status` at the mailing itself, not
/// frozen), by id.
fn legacy(host: &dyn Host) -> Result<Vec<Value>, String> {
    let all = all_as_system(
        host,
        MAILING,
        "status.exists() and _frozen = false",
        LEGACY_MAX,
    )?
    .ok_or_else(|| too_many(LEGACY_MAX))?;
    let mut list: Vec<Value> = all
        .into_iter()
        // the attribute of the mailing itself (a task beside it has a `status` of its own)
        .filter(|v| part(v, MAILING).is_some_and(|a| a.get("status").is_some_and(|s| !s.is_null())))
        .collect();
    list.sort_by_key(id_of);
    Ok(list)
}

/// What became of one mailing of an older version.
enum Outcome {
    Done,
    /// Rows of the older version, or mails that never went out, left to delete: again in this
    /// round.
    Rows,
    Waiting(String),
}

/// Brings one mailing of an older version over, once nothing it holds back can go out at `mail`.
/// A reason to wait, also an error of this module's own, is written at `upgradeWaiting` and
/// `upgradeWaitingAt`. (An `order` or `call` that fails cannot be caught: the kernel discards the
/// whole job, and nothing of it is written.)
fn one(host: &dyn Host, v: &Value) -> Result<Outcome, String> {
    let a = part(v, MAILING).cloned().unwrap_or_default();
    let status = attr_str(&a, "status").unwrap_or_default();
    let tried = settled(host, v, &status).and_then(|s| {
        if s.is_err() {
            return Ok(s);
        }
        match status.as_str() {
            "approved" | "cancelled" => finish(host, v, &a).map(|_| Ok(())),
            _ => draft(host, v).map(|d| if d { Ok(()) } else { Err("rows".into()) }),
        }
    });
    let why = match tried {
        Ok(Ok(())) => return Ok(Outcome::Done),
        Ok(Err(r)) if r == "rows" || r == UNSENT => return Ok(Outcome::Rows),
        Ok(Err(r)) => r,
        Err(e) => format!(
            "error:{}",
            error_id_of(&e).unwrap_or_else(|| "unknown".into())
        ),
    };
    wait(host, &id_of(v), &why)?;
    Ok(Outcome::Waiting(why))
}

/// Writes the reason a mailing waits, and the time.
fn wait(host: &dyn Host, id: &str, why: &str) -> Result<(), String> {
    host.order_as_system(&json!([{ "op": "update", "id": id, "types": { MAILING: {
        "upgradeWaiting": why, "upgradeWaitingAt": stamp(host.now()) } } }]))?;
    Ok(())
}

/// The reason the upgrade writes at a mailing before it calls `mail` for it, in a section of its
/// own: the mark of a try.
const TRYING: &str = "trying";
/// The reason of a mailing whose try left its mark: the section that called `mail` for it failed
/// and was discarded.
pub const CALL_FAILED: &str = "error:call_failed";
/// Seconds after which the mark of a try counts as one that failed. The section after the one
/// that marks runs at once; one discarded is tried again only at the next start of the server or
/// by the operator.
pub const TRY_STALE_SECS: i64 = 60;

/// When a try was marked at a mailing: `Some` while `upgradeWaiting` is [`TRYING`] (an
/// unreadable time counts as long ago).
fn marked(a: &Map<String, Value>) -> Option<chrono::DateTime<chrono::Utc>> {
    if attr_str(a, "upgradeWaiting").as_deref() != Some(TRYING) {
        return None;
    }
    Some(
        attr_str(a, "upgradeWaitingAt")
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
            .map(|t| t.with_timezone(&chrono::Utc))
            .unwrap_or_default(),
    )
}

/// Works one section: the first mailing of an older version not in `tried`. A call of `mail`
/// that fails cannot be caught (the kernel discards the section and calls it again with the same
/// state), so every try is marked first, in a section without a call of `mail`; the section after
/// it makes the calls. A section that finds the mark of a try made a while ago (the section that
/// made the calls was discarded) leaves the mailing waiting ([`CALL_FAILED`]) and goes on with the
/// next: one mailing whose calls keep failing blocks neither the others nor the end.
fn section(host: &dyn Host, tried: &[String]) -> Result<Section, String> {
    let Some(v) = legacy(host)?
        .into_iter()
        .find(|v| !tried.contains(&id_of(v)))
    else {
        return Ok((0, Vec::new(), false));
    };
    let id = id_of(&v);
    let a = part(&v, MAILING).cloned().unwrap_or_default();
    match marked(&a) {
        None => {
            wait(host, &id, TRYING)?;
            return Ok((0, Vec::new(), true));
        }
        Some(at) if (host.now() - at).num_seconds() >= TRY_STALE_SECS => {
            wait(host, &id, CALL_FAILED)?;
            return Ok((0, vec![(id, CALL_FAILED.into())], true));
        }
        Some(_) => {}
    }
    Ok(match one(host, &v)? {
        Outcome::Done => (1, Vec::new(), true),
        Outcome::Rows => {
            // marked afresh for the next section, which calls again
            wait(host, &id, TRYING)?;
            (0, vec![(id, "rows".into())], true)
        }
        Outcome::Waiting(why) => (0, vec![(id, why)], true),
    })
}

/// `watchUpgrade {}`: the hourly schedule for the mailings of an older version the upgrade left
/// waiting (something could still go out at `mail`); only the module's carrier runs it. It tries
/// up to [`WATCH_MAILINGS`] of them per run, in turn by the hour (so that one whose call of `mail`
/// fails, which aborts the run, keeps none of the others waiting). Answers `{migrated, waiting}`.
pub fn watch_upgrade(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    let list = legacy(host)?;
    if list.is_empty() {
        return Ok(json!({ "migrated": 0, "waiting": 0 }));
    }
    let start = (host.now().timestamp() / 3600).rem_euclid(list.len() as i64) as usize;
    let mut migrated = 0;
    for i in 0..WATCH_MAILINGS.min(list.len()) {
        if matches!(one(host, &list[(start + i) % list.len()])?, Outcome::Done) {
            migrated += 1;
        }
    }
    Ok(json!({ "migrated": migrated, "waiting": list.len() as u64 - migrated }))
}

/// `discard` of a mailing of an older version the upgrade left waiting (not approved): tries it
/// once more as the upgrade does and brings it over as the upgrade would: one with `status`
/// `cancelled` is closed (`massmail:Closed`, reason `ended`) and frozen, any other becomes a draft
/// (its campaign cancelled, its mails that never went out and the campaign deleted; prepared anew
/// when it has a list). Answers `{mailing, state}`, with `upgradeWaiting` while it still waits.
pub(crate) fn discard_waiting(host: &dyn Host, v: &Value) -> Result<Value, String> {
    let id = id_of(v);
    let mut view = v.clone();
    for _ in 0..50 {
        match one(host, &view)? {
            Outcome::Done => {
                let now = host.get_as_system(&id)?;
                return Ok(json!({ "mailing": id, "state": state::state(&now, None).key() }));
            }
            Outcome::Rows => view = host.get_as_system(&id)?,
            Outcome::Waiting(why) => {
                return Ok(json!({ "mailing": id, "state": "upgrade_pending",
                    "upgradeWaiting": { "reason": why, "at": stamp(host.now()) } }));
            }
        }
    }
    Ok(json!({ "mailing": id, "state": "upgrade_pending",
        "upgradeWaiting": { "reason": "rows", "at": stamp(host.now()) } }))
}

/// `upgradeStock {on, module, from, to, section?, state?}` (lifecycle hook `upgrade`).
/// Answers `{more, state: {done}}`.
pub fn upgrade_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    let open = all_as_system(
        host,
        MAILING,
        "status = 'approved' and _frozen = false",
        LEGACY_MAX,
    )?
    .ok_or_else(|| too_many(LEGACY_MAX))?;
    for v in &open {
        let a = part(v, MAILING).cloned().unwrap_or_default();
        if attr_u64(&a, "handedSeq") < attr_u64(&a, "rows") {
            return Err(pending(&id_of(v)));
        }
    }
    let st = params.get("state").cloned().unwrap_or(Value::Null);
    let mut done = st.get("done").and_then(Value::as_u64).unwrap_or(0);
    let mut round = st.get("round").and_then(Value::as_u64).unwrap_or(0);
    let strs = |k: &str| -> Vec<String> {
        st.get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut tried = strs("tried");
    let mut waiting: Vec<Value> = st
        .get("waiting")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (n, left, any) = section(host, &tried)?;
    done += n;
    for (id, why) in left {
        // a mailing that still deletes its rows is not waiting for mail
        if why != "rows" {
            tried.push(id.clone());
            waiting.retain(|w| w.get("id").and_then(Value::as_str) != Some(id.as_str()));
            waiting.push(json!({ "id": id, "reason": why }));
        }
    }
    let mut more = any;
    let failed = |w: &Value| w.get("reason").and_then(Value::as_str) == Some(CALL_FAILED);
    if !any && waiting.iter().any(|w| !failed(w)) && round + 1 < ROUNDS {
        // another round over those left waiting; one whose calls of mail failed is left to
        // `watchUpgrade` (each try of it would fail the upgrade until the next start again)
        round += 1;
        waiting.retain(failed);
        tried.retain(|id| {
            waiting
                .iter()
                .any(|w| w.get("id").and_then(Value::as_str) == Some(id.as_str()))
        });
        more = true;
    }
    // those still waiting keep their `status` (mail holds their mails back); `watch` goes on
    Ok(
        json!({ "more": more, "state": { "done": done, "round": round, "tried": tried, "waiting": waiting } }),
    )
}
