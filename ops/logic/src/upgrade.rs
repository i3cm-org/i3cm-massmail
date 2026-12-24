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
    let found = host.query_as_system(
        MAILING,
        &json!({ "where": "status.exists() and _frozen = false", "limit": SECTION }),
    )?;
    let (list, _) = items(&found);
    let mut done = params
        .pointer("/state/done")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    for v in &list {
        let a = part(v, MAILING).cloned().unwrap_or_default();
        match attr_str(&a, "status").as_deref() {
            Some("approved" | "cancelled") => {
                finish(host, v, &a)?;
                done += 1;
            }
            _ => {
                if draft(host, v)? {
                    done += 1;
                }
            }
        }
    }
    Ok(json!({ "more": !list.is_empty(), "state": { "done": done } }))
}
