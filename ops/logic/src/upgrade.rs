//! `upgradeStock`: brings the mailings of an older version (0.3.0 and earlier: the state in the
//! attribute `status`, rows as `massmail:Delivery`, the list as the mailing's content) into the
//! form of this version. It runs as the lifecycle hook `upgrade`, as the module's carrier, in
//! sections of up to [`SECTION`] mailings, walked by a cursor in `state`; the kernel calls again
//! while it answers `more: true`, and answers `module.upgrade_pending` for the module meanwhile.
//! The hook makes no call of `mail`, so `mail` can never hold the upgrade up.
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
//! would go out). The hook brings over what needs nothing of `mail`: an approved mailing none of
//! whose mails can still go out, a cancelled one without an unfrozen mail, a draft without any
//! mail. Every other keeps its `status`, gets the reason at `upgradeWaiting` and is left to
//! `watchUpgrade` (every five minutes, one mailing per run, in turn), which makes the calls: a
//! mailing that is not approved has its campaign cancelled (`mail:cancelCampaign` per mailbox,
//! where a campaign is or a mail of it names the mailbox); a draft then has its mails that never
//! went out deleted and, once no unfrozen mail of the campaign (whatever mailbox it names, or
//! none) may still go out, its campaign deleted (`mail:deleteCampaign`), so that a preparation
//! starts a new one; a finished mailing keeps its mails as records. A call that fails discards
//! only that run.
//!
//! Every step goes by what the objects carry (an attribute `status` at an open mailing, a reason
//! at `upgradeWaiting`), so a section can run twice; a later upgrade leaves a waiting mailing
//! waiting.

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
    // a `status` for its approval when it sends, and the module never writes one any more.
    // `dispatcher` goes too: the older version named the approving person there, whom `mail`
    // would let queue mails under the campaign again
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: {
        "status": null, "dispatcher": null, "upgradeWaiting": null, "upgradeWaitingAt": null } } }));
    ops.push(json!({ "op": "freeze", "id": id }));
    host.order_as_system(&Value::Array(ops))?;
    Ok(())
}

/// The reason a mailing of an older version waits while a live reference from outside points to
/// a row or a mail it would delete: tried again by `watchUpgrade`, and it does not hold up the
/// upgrade (`discard` with `probe` names those the caller may read).
pub const REFERENCED: &str = "referenced";

/// A draft; answers whether it is done (rows left: not yet), or the reason it waits
/// (what [`refused`] answers: nothing is deleted while a live reference from outside points to a
/// row, or the kernel would refuse the delete for another reason).
fn draft(host: &dyn Host, view: &Value) -> Result<Result<bool, String>, String> {
    let id = id_of(view);
    let rows = host.query_as_system(
        DELIVERY,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": ROWS }),
    )?;
    let (rows, _) = items(&rows);
    if !rows.is_empty() {
        let ids: Vec<String> = rows.iter().map(id_of).collect();
        if let Some(why) = refused(host, &ids) {
            return Ok(Err(why));
        }
        let ops: Vec<Value> = rows.iter().flat_map(task::delete_ops).collect();
        host.order_as_system(&Value::Array(ops))?;
        return Ok(Ok(false));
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
    Ok(Ok(true))
}

/// Why the rows or mails `ids` are not deleted now: [`REFERENCED`] while a live reference from
/// outside points to one of them, `error:<error id>` when the kernel would refuse the delete for
/// another reason (a frozen row, say). The question only reads, so its refusal is a reason to
/// wait, never one that fails the lifecycle hook at the same mailing on every try.
fn refused(host: &dyn Host, ids: &[String]) -> Option<String> {
    match crate::references::probe_delete(host, ids) {
        Ok(b) if b.is_empty() => None,
        Ok(_) => Some(REFERENCED.into()),
        Err(e) => Some(format!(
            "error:{}",
            error_id_of(&e).unwrap_or_else(|| "unknown".into())
        )),
    }
}

/// What `discard` of a mailing of an older version left waiting would delete, asked without
/// writing (`discard` with `probe`): its rows and the mails of its campaign that never went out.
pub(crate) fn probe_waiting(
    host: &dyn Host,
    v: &Value,
) -> Result<crate::references::Blocked, String> {
    // a cancelled one is closed as it is: nothing of it is deleted
    if part(v, MAILING)
        .and_then(|a| attr_str(a, "status"))
        .as_deref()
        == Some("cancelled")
    {
        return Ok(crate::references::Blocked::default());
    }
    let id = id_of(v);
    // a bounded sample, as `discard` asks (its turns ask about the rest before they delete)
    let n = crate::discard::SAMPLE;
    let f = json!({ "where": format!("mailingId = '{id}'"), "limit": n });
    let (rows, next) = items(&host.query_as_system(DELIVERY, &f)?);
    let mut more = next.is_some() && !rows.is_empty();
    let mut ids: Vec<String> = rows.iter().map(id_of).collect();
    let w = format!(
        "campaign = '{id}' and _frozen = false and (sendStatus = 'draft' or sendStatus = 'failed')"
    );
    let (mails, next) = items(&host.query_as_system(MAIL, &json!({ "where": w, "limit": n }))?);
    more |= next.is_some() && !mails.is_empty();
    ids.extend(mails.iter().filter(|m| unsent(m)).map(id_of));
    let mut b = crate::references::probe_delete(host, &ids)?;
    b.sample = more;
    Ok(b)
}

/// Calls of `mail:cancelCampaign` (and of `mail:deleteCampaign`) per mailbox and mailing in one
/// call at most.
const CANCEL_CALLS: usize = 20;
/// Unfrozen mails of one campaign read per try at most; with more the mailing waits (`counting`).
pub const COUNT_MAX: usize = 2000;
/// Mails of a campaign never sent (drafts, failed ones) deleted per try at most, one per order.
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
    campaign_mails_max(host, id, COUNT_MAX)
}

/// As [`campaign_mails`], reading at most `max`.
fn campaign_mails_max(
    host: &dyn Host,
    id: &str,
    max: usize,
) -> Result<Option<CampaignMails>, String> {
    let Some(all) = all_as_system(
        host,
        MAIL,
        &format!("campaign = '{id}' and _frozen = false"),
        max,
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
/// ([`unsent`]), one order each and no further one once
/// [`STEP_MS`](crate::mailing::STEP_MS) have passed since `began`, reading at most [`COUNT_MAX`]
/// candidates; answers the reason to wait: [`UNSENT`] when more of them are left, else what
/// [`refused`] answers (nothing deleted).
fn delete_unsent(
    host: &dyn Host,
    id: &str,
    began: chrono::DateTime<chrono::Utc>,
) -> Result<Option<String>, String> {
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
    let now = &found[..found.len().min(DELETE_MAX)];
    if let Some(why) = refused(host, now) {
        return Ok(Some(why));
    }
    // one order per mail (each runs `mail`'s hooks), while the time of the try lasts
    for (i, m) in now.iter().enumerate() {
        if i > 0 && !crate::mailing::in_time(host, began, crate::mailing::STEP_MS) {
            return Ok(Some(UNSENT.to_string()));
        }
        host.order_as_system(&json!([{ "op": "delete", "id": m }]))?;
    }
    Ok((found.len() > DELETE_MAX).then(|| UNSENT.to_string()))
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
    let began = host.now();
    let approved = status == "approved";
    let renew = !approved && status != "cancelled";
    let id = id_of(view);
    let spent = |host: &dyn Host| !crate::mailing::in_time(host, began, crate::mailing::STEP_MS);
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
        // missing rights (`allowed` present and not `true`) are an error, which `one` keeps as the
        // reason `error:<reason>` (the call refused with older versions of `mail` discarded the run)
        let p = crate::probe_allowed(host.call_as_system(
            "mail:deleteCampaign",
            &json!({ "mailbox": mb, "campaign": id, "probe": true }),
        )?)?;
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
                if n >= CANCEL_CALLS || spent(host) {
                    return Ok(Err("cancelling".into()));
                }
            }
        }
    }
    // the mails of a draft that never went out: deleted, they keep the campaign from going
    if renew && let Some(why) = delete_unsent(host, &id, began)? {
        return Ok(Err(why));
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
                    if n >= CANCEL_CALLS || spent(host) {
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
/// again.
const UNSENT: &str = "unsent";

fn more(answer: &Value) -> bool {
    answer.get("more").and_then(Value::as_bool) == Some(true)
}

/// More mailings of an older version than `watchUpgrade` reads: an error, never an empty list.
fn too_many(max: usize) -> String {
    error(
        "massmail.too_many_open",
        "more mailings of an older version than the module reads",
        json!({ "type": MAILING, "max": max, "hint": "delete old mailings with the older version first" }),
    )
}

/// The most waiting mailings of an older version `watchUpgrade` reads.
const LEGACY_MAX: usize = 20_000;
/// Unfrozen mails of an approved old mailing the upgrade reads at most; with more it leaves the
/// mailing to `watchUpgrade` (`counting` until then).
pub const HOOK_READ: usize = 200;
/// The time one section of the upgrade, a run of `watchUpgrade` or `discard` works, in
/// milliseconds, well within the time limit of a call.
pub const BUDGET_MS: i64 = crate::watch::BUDGET_MS;

/// The filter of the mailings of an older version not brought over yet.
const LEGACY_WHERE: &str = "status.exists() and _frozen = false";

/// Whether a listed mailing is one of an older version: a `status` at the mailing itself (a task
/// beside it has a `status` of its own).
fn is_legacy(v: &Value) -> bool {
    part(v, MAILING).is_some_and(|a| a.get("status").is_some_and(|s| !s.is_null()))
}

/// The mailings of an older version the upgrade left waiting, by id.
fn legacy(host: &dyn Host) -> Result<Vec<Value>, String> {
    let w = format!("upgradeWaiting.exists() and {LEGACY_WHERE}");
    let all = all_as_system(host, MAILING, &w, LEGACY_MAX)?.ok_or_else(|| too_many(LEGACY_MAX))?;
    let mut list: Vec<Value> = all.into_iter().filter(is_legacy).collect();
    list.sort_by_key(id_of);
    Ok(list)
}

/// What became of one mailing of an older version.
enum Outcome {
    Done,
    /// Rows of the older version, or mails that never went out, left to delete: tried again.
    Rows(String),
    Waiting(String),
}

/// Brings one mailing of an older version over, once nothing it holds back can go out at `mail`
/// (with the calls of `mail` it needs: `watchUpgrade` and `discard` only). A reason to wait, also
/// an error of this module's own, is written at `upgradeWaiting` and `upgradeWaitingAt`. (An
/// `order` or `call` that fails cannot be caught: the kernel discards the whole job, and nothing
/// of it is written.)
fn one(host: &dyn Host, v: &Value) -> Result<Outcome, String> {
    let a = part(v, MAILING).cloned().unwrap_or_default();
    let status = attr_str(&a, "status").unwrap_or_default();
    let tried = settled(host, v, &status).and_then(|s| {
        if s.is_err() {
            return Ok(s);
        }
        match status.as_str() {
            "approved" | "cancelled" => finish(host, v, &a).map(|_| Ok(())),
            _ => draft(host, v).map(|d| match d {
                Ok(true) => Ok(()),
                Ok(false) => Err("rows".into()),
                Err(why) => Err(why),
            }),
        }
    });
    let id = id_of(v);
    let (why, rows) = match tried {
        Ok(Ok(())) => return Ok(Outcome::Done),
        Ok(Err(r)) => {
            let rows = r == "rows" || r == UNSENT;
            (r, rows)
        }
        Err(e) => (
            format!(
                "error:{}",
                error_id_of(&e).unwrap_or_else(|| "unknown".into())
            ),
            false,
        ),
    };
    wait(host, &id, &why)?;
    Ok(if rows {
        Outcome::Rows(why)
    } else {
        Outcome::Waiting(why)
    })
}

/// Writes the reason a mailing waits, and the time.
fn wait(host: &dyn Host, id: &str, why: &str) -> Result<(), String> {
    host.order_as_system(&json!([{ "op": "update", "id": id, "types": { MAILING: {
        "upgradeWaiting": why, "upgradeWaitingAt": stamp(host.now()) } } }]))?;
    Ok(())
}

/// The reason of a mailing the upgrade left to `watchUpgrade` since it needs calls of `mail`.
pub const PENDING: &str = "pending";

/// Whether a mail of the campaign `id` exists at `mail` (`unfrozen`: one not frozen), read as
/// objects.
fn any_mail(host: &dyn Host, id: &str, unfrozen: bool) -> Result<bool, String> {
    let mut w = format!("campaign = '{id}'");
    if unfrozen {
        w.push_str(" and _frozen = false");
    }
    let (list, _) = items(&host.query_as_system(MAIL, &json!({ "where": w, "limit": 1 }))?);
    Ok(!list.is_empty())
}

/// Brings one mailing of an older version over without any call of `mail`, where nothing at
/// `mail` needs one: an approved mailing none of whose mails can still go out, a cancelled one
/// without an unfrozen mail, a draft without any mail. Every other is left waiting for
/// `watchUpgrade` (`pending`, or what the mails read show: `queued:<mail>`, `no_mailbox:<mail>`,
/// `counting`). Reads and writes objects only.
fn without_mail(host: &dyn Host, v: &Value) -> Result<Outcome, String> {
    let a = part(v, MAILING).cloned().unwrap_or_default();
    let status = attr_str(&a, "status").unwrap_or_default();
    let id = id_of(v);
    let why = match status.as_str() {
        "approved" => match campaign_mails_max(host, &id, HOOK_READ)? {
            None => "counting".to_string(),
            Some(CampaignMails {
                open: Some((mail, mb)),
                ..
            }) => match mb {
                Some(_) => format!("queued:{mail}"),
                None => format!("no_mailbox:{mail}"),
            },
            Some(_) => {
                finish(host, v, &a)?;
                return Ok(Outcome::Done);
            }
        },
        "cancelled" if !any_mail(host, &id, true)? => {
            finish(host, v, &a)?;
            return Ok(Outcome::Done);
        }
        "cancelled" => PENDING.into(),
        _ if !any_mail(host, &id, false)? => match draft(host, v)? {
            Ok(true) => return Ok(Outcome::Done),
            Ok(false) => return Ok(Outcome::Rows("rows".into())),
            // a row a live reference from outside points to, or one the kernel would not delete
            // for another reason: left waiting, the upgrade goes on
            Err(why) => why,
        },
        _ => PENDING.into(),
    };
    wait(host, &id, &why)?;
    Ok(Outcome::Waiting(why))
}

/// Mailings of an older version one section of the upgrade works at most.
pub const SECTION: usize = 25;
/// Mailings left waiting `watchUpgrade` tries per run at most: one, since a call of `mail` that
/// fails discards the whole run.
pub const WATCH_MAILINGS: usize = 1;
/// The seconds of one turn of `watchUpgrade` (its schedule runs every five minutes).
pub const WATCH_TURN_SECS: i64 = 300;
/// Mailings named in `state.waiting` at most (`state.waitingCount` counts them all).
pub const WAITING_LISTED: usize = 100;

/// `watchUpgrade {}`: the schedule (every five minutes) for the mailings of an older version the
/// upgrade left waiting (something could still go out at `mail`, or calls of `mail` are needed);
/// only the module's carrier runs it. It tries up to [`WATCH_MAILINGS`] of them per run, in turn
/// by the time (so that one whose call of `mail` fails, which discards the run, keeps none of the
/// others waiting), with the calls of `mail` the upgrade leaves out, and writes the reason and the
/// time at every try. Answers `{migrated, waiting}`.
pub fn watch_upgrade(host: &dyn Host, _params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    let list = legacy(host)?;
    if list.is_empty() {
        return Ok(json!({ "migrated": 0, "waiting": 0 }));
    }
    let start = (host.now().timestamp() / WATCH_TURN_SECS).rem_euclid(list.len() as i64) as usize;
    let mut migrated = 0;
    for i in 0..WATCH_MAILINGS.min(list.len()) {
        if matches!(one(host, &list[(start + i) % list.len()])?, Outcome::Done) {
            migrated += 1;
        }
    }
    Ok(json!({ "migrated": migrated, "waiting": list.len() as u64 - migrated }))
}

/// `discard` of a mailing of an older version the upgrade left waiting (not approved): tries it
/// again as `watchUpgrade` does (again while rows or mails are still to delete and
/// [`BUDGET_MS`] have not passed) and brings it over as the upgrade would: one with `status`
/// `cancelled` is closed (`massmail:Closed`, reason `ended`) and frozen, any other becomes a
/// draft (its campaign cancelled, its mails that never went out and the campaign deleted;
/// prepared anew when it has a list). Answers `{mailing, state}`, with `upgradeWaiting` while
/// it still waits.
pub(crate) fn discard_waiting(host: &dyn Host, v: &Value) -> Result<Value, String> {
    let id = id_of(v);
    let mut view = v.clone();
    let mut why = String::new();
    let start = host.now();
    while why.is_empty() || (host.now() - start).num_milliseconds() < BUDGET_MS {
        match one(host, &view)? {
            Outcome::Done => {
                let now = host.get_as_system(&id)?;
                return Ok(json!({ "mailing": id, "state": state::state(&now, None).key() }));
            }
            Outcome::Rows(w) => {
                why = w;
                view = host.get_as_system(&id)?;
            }
            Outcome::Waiting(w) => {
                why = w;
                break;
            }
        }
    }
    Ok(json!({ "mailing": id, "state": "upgrade_pending",
        "upgradeWaiting": { "reason": why, "at": stamp(host.now()) } }))
}

/// `upgradeStock {on, module, from, to, section?, state?}` (lifecycle hook `upgrade`). It makes
/// no call of `mail`: a mailing that needs one is left waiting for `watchUpgrade`, so `mail` can
/// never hold the upgrade up. The first call refuses while an approved mailing of an older
/// version is not handed over; the sections then walk the mailings of an older version by the
/// cursor in `state.after`, up to [`SECTION`] each and for [`BUDGET_MS`] at most (the rest
/// of a page follows in the next section, `state.page` naming those of it worked already). A
/// mailing already left waiting (by an earlier upgrade, or a section run twice) is left as it is;
/// one with `status` but without a reason (restored from elsewhere, say) is worked as new.
/// Answers `{more, state: {after, page, done, waiting, waitingCount}}`.
pub fn upgrade_stock(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if !host.is_system()? {
        return Err(module_only());
    }
    // the time of the section counts from its start, the first scan included
    let start = host.now();
    let st = params.get("state").cloned().unwrap_or(Value::Null);
    if st.is_null() {
        let mut after: Option<String> = None;
        loop {
            let mut f = json!({ "where": "status = 'approved' and _frozen = false", "limit": 200 });
            if let Some(a) = &after {
                f["after"] = json!(a);
            }
            let (list, next) = items(&host.query_as_system(MAILING, &f)?);
            for v in &list {
                let a = part(v, MAILING).cloned().unwrap_or_default();
                if attr_u64(&a, "handedSeq") < attr_u64(&a, "rows") {
                    return Err(pending(&id_of(v)));
                }
            }
            match next {
                Some(nx) if !list.is_empty() => after = Some(nx),
                _ => break,
            }
        }
    }
    let mut done = st.get("done").and_then(Value::as_u64).unwrap_or(0);
    let mut count = st.get("waitingCount").and_then(Value::as_u64).unwrap_or(0);
    let mut waiting: Vec<Value> = st
        .get("waiting")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let after = st.get("after").and_then(Value::as_str).map(String::from);
    let mut f = json!({ "where": LEGACY_WHERE, "limit": SECTION });
    if let Some(a) = &after {
        f["after"] = json!(a);
    }
    let (list, next) = items(&host.query_as_system(MAILING, &f)?);
    // the mailings of this page worked already, when a draft with rows left ended a section
    let mut page: Vec<String> = st
        .get("page")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    // only those still listed on it: the others are brought over and gone from the page
    page.retain(|id| list.iter().any(|v| id_of(v) == *id));
    let (mut rows_left, mut worked) = (false, 0usize);
    for v in list.iter().filter(|v| is_legacy(v)) {
        // the time of the section is up: the same page again in the next one
        if worked > 0 && (host.now() - start).num_milliseconds() >= BUDGET_MS {
            rows_left = true;
            break;
        }
        let id = id_of(v);
        if page.contains(&id) {
            continue;
        }
        let a = part(v, MAILING).cloned().unwrap_or_default();
        let why = match attr_str(&a, "upgradeWaiting") {
            Some(w) => Some(w),
            None => match without_mail(host, v)? {
                Outcome::Done => None,
                // rows left: the same page again in the next section
                Outcome::Rows(_) => {
                    rows_left = true;
                    break;
                }
                Outcome::Waiting(w) => Some(w),
            },
        };
        page.push(id.clone());
        worked += 1;
        match why {
            None => done += 1,
            Some(why) => {
                count += 1;
                if waiting.len() < WAITING_LISTED {
                    waiting.push(json!({ "id": id, "reason": why }));
                }
            }
        }
    }
    let (more, after) = if rows_left {
        (true, after)
    } else {
        page.clear();
        match next {
            Some(nx) if !list.is_empty() => (true, Some(nx)),
            _ => (false, None),
        }
    };
    // those waiting keep their `status` (mail holds their mails back); `watchUpgrade` goes on
    Ok(json!({ "more": more, "state": {
        "after": after, "page": page, "done": done, "waiting": waiting, "waitingCount": count } }))
}
