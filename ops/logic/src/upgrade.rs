//! `upgradeStock`: brings the mailings of an older version (0.3.0 and earlier: the state in the
//! attribute `status`, rows as `massmail:Delivery`, the list as the mailing's content) into the
//! form of this version. It runs as the lifecycle hook `upgrade`, as the module's carrier, in
//! sections: every call works up to [`SECTION`] mailings and answers `more: true` while some are
//! left; the kernel calls again, and the kernel answers `module.upgrade_pending` for the module meanwhile.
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
//! `status` goes at every mailing, but only once nothing it holds back is queued at `mail` (`mail`
//! asks a mailing with a `status` for its approval when it sends; emptied, its held mails would
//! go out): a mailing that is not approved has its campaign cancelled first (`mail:cancelCampaign`
//! per mailbox), and every one is probed (`mail:deleteCampaign {probe: true}`) until no mail of it
//! is queued. One that is not settled keeps its `status`, is tried again in a further round, and
//! after [`ROUNDS`] is named in `state.waiting`; the hourly `watch` goes on with it.
//!
//! Every step goes by what the objects carry (an attribute `status` at an open mailing), so a call
//! that fails is simply repeated.

use serde_json::{Map, Value, json};

use crate::mailing::{LEGACY_ATTRS, ListOptions};
use crate::prepare::start_ops;
use crate::task;
use crate::watch::module_only;
use crate::*;

/// Mailings per call.
pub const SECTION: usize = 10;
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
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: { "status": null } } }));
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

/// Calls of `mail:cancelCampaign` per mailbox and mailing in one call at most.
const CANCEL_CALLS: usize = 20;
/// Rounds over the mailings left waiting within one upgrade; the hourly `watch` goes on after it.
const ROUNDS: u64 = 3;

/// The mailboxes a mailing of an older version may have mails queued from: the one it links and
/// those its unfrozen mails at `mail` name.
fn mailboxes(host: &dyn Host, view: &Value, id: &str) -> Result<Vec<String>, String> {
    let mut out = refs(view, "mailbox");
    let found = host.query_as_system(
        MAIL,
        &json!({ "where": format!("campaign = '{id}' and _frozen = false"), "limit": 200 }),
    )?;
    for m in items(&found).0 {
        if let Some(mb) = part(&m, MAIL).and_then(|a| attr_str(a, "queueMailbox"))
            && !out.contains(&mb)
        {
            out.push(mb);
        }
    }
    Ok(out)
}

/// Whether nothing of a mailing of an older version is queued at `mail` any more, so that its
/// `status` may go (`mail` asks a mailing with a `status` for its approval when it sends: emptied,
/// mails it held back would go out). A mailing that is not approved has its campaign cancelled
/// first. Answers `Err` with the reason while something is queued, or a call of `mail` failed.
fn settled(host: &dyn Host, view: &Value, approved: bool) -> Result<(), String> {
    let id = id_of(view);
    for mb in mailboxes(host, view, &id)? {
        let campaign = json!({ "mailbox": mb, "campaign": id });
        if !approved {
            let mut n = 0;
            loop {
                let r = host.call_as_system("mail:cancelCampaign", &campaign)?;
                if r.get("more").and_then(Value::as_bool) != Some(true) {
                    break;
                }
                n += 1;
                if n >= CANCEL_CALLS {
                    return Err("cancelling".into());
                }
            }
        }
        let mut probe = campaign.clone();
        probe["probe"] = json!(true);
        let p = host.call_as_system("mail:deleteCampaign", &probe)?;
        let num = |k: &str| p.get(k).and_then(Value::as_u64).unwrap_or(0);
        // open counts what is neither frozen, withdrawn nor cancelled; sent and failed among it
        // wait for nothing
        if p.get("more").and_then(Value::as_bool) == Some(true)
            || num("open") > num("sent") + num("failed")
        {
            return Err(format!("queued:{mb}"));
        }
    }
    Ok(())
}

/// What one section did: mailings brought over, those left waiting (id, reason), and whether
/// there were any to work.
type Section = (u64, Vec<(String, String)>, bool);

/// Works one section: up to [`SECTION`] mailings with a `status` that are not frozen and not in
/// `tried`. Answers the ids worked, those left waiting with their reason, and whether there were
/// any to work.
fn section(host: &dyn Host, tried: &[String]) -> Result<Section, String> {
    let all = all_as_system(
        host,
        MAILING,
        "status.exists() and _frozen = false",
        100_000,
    )?
    .unwrap_or_default();
    let list: Vec<&Value> = all
        .iter()
        // the attribute of the mailing itself (a task beside it has a `status` of its own)
        .filter(|v| part(v, MAILING).is_some_and(|a| a.get("status").is_some_and(|s| !s.is_null())))
        .filter(|v| !tried.contains(&id_of(v)))
        .take(SECTION)
        .collect();
    let (mut done, mut waiting) = (0, Vec::new());
    for v in &list {
        let a = part(v, MAILING).cloned().unwrap_or_default();
        let status = attr_str(&a, "status").unwrap_or_default();
        // `status` goes only once nothing it holds back is queued at `mail` any more
        let check =
            settled(host, v, status == "approved").map_err(|e| error_id_of(&e).unwrap_or(e));
        if let Err(why) = check {
            waiting.push((id_of(v), why));
            continue;
        }
        match status.as_str() {
            "approved" | "cancelled" => {
                finish(host, v, &a)?;
                done += 1;
            }
            _ => {
                if draft(host, v)? {
                    done += 1;
                } else {
                    // rows left to delete: the same mailing again in this round
                    waiting.push((id_of(v), "rows".into()));
                }
            }
        }
    }
    Ok((done, waiting, !list.is_empty()))
}

/// The mailings of an older version the upgrade left waiting (something still queued at `mail`):
/// the hourly `watch` works one section of them per run. Answers how many it brought into the new
/// form.
pub(crate) fn go_on(host: &dyn Host) -> Result<u64, String> {
    Ok(section(host, &[])?.0)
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
        100_000,
    )?
    .unwrap_or_default();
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
    if !any && !waiting.is_empty() && round + 1 < ROUNDS {
        // another round over those left waiting
        round += 1;
        tried.clear();
        waiting.clear();
        more = true;
    }
    // those still waiting keep their `status` (mail holds their mails back); `watch` goes on
    Ok(
        json!({ "more": more, "state": { "done": done, "round": round, "tried": tried, "waiting": waiting } }),
    )
}
