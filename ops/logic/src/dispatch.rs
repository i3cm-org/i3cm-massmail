//! Handing an approved mailing over to the module `mail`: `sendBatch`.
//!
//! Each call hands the next rows after the pointer `handedSeq` to `mail:sendRendered` in one
//! package and, in the same order of the kernel, moves the pointer behind them. A handed-over row
//! is not written: which mail belongs to it is recorded at the mail (`campaign` is the id of the
//! mailing, `campaignKey` the id of the row). Only rows `mail` refused are written (`failed`).
//! Either the mails are queued and the pointer stands behind them, or nothing happened.
//!
//! Before anything goes out, the call checks the rows against the approval: the rows of the
//! blocks the package comes from must be exactly the ones numbered there and match the block
//! fingerprints of the approval (`rowHashes`), and every mail is built again and must match the
//! fingerprint of its parts checked before the approval (`partsHash`).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Map, Value, json};

use crate::entry::{self, Entry, HEADER_SES_CONFIGURATION_SET, MAX_ENTRY_BYTES};
use crate::mailing::{
    self, BLOCK, block_hash, cancel_at_mail, delivery_values, error_id_of, first_misfit, handed_of,
    limit_param, order_expecting, remove_generator, rows_where, seq_of, status_of, version_of,
};
use crate::*;

/// Rows one `sendBatch` hands over: default and limit.
pub const SEND_BATCH: usize = 20;
/// Milliseconds after the start of a `sendBatch` from which it builds no further mail.
pub const SEND_BUDGET_MS: i64 = 2000;

fn changed(id: &str, what: &str, mut params: Value) -> String {
    params["id"] = json!(id);
    params["hint"] = json!(
        "something changed after the approval: set it back, or cancel the mailing; nothing was handed over"
    );
    error("massmail.changed", what, params)
}

fn not_approved(id: &str, what: &str) -> String {
    error(
        "massmail.not_approved",
        what,
        json!({ "id": id, "hint": "only a mailing approved with approve is handed over" }),
    )
}

fn row_attrs(v: &Value) -> Map<String, Value> {
    part(v, DELIVERY).cloned().unwrap_or_default()
}

fn row_id(v: &Value) -> String {
    v.get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The entry of a row as `mail:sendRendered` takes it in `items`.
fn item(key: &str, e: &Entry) -> Value {
    let mut parts = json!({ "text": e.text });
    if let Some(h) = &e.html {
        parts["html"] = json!(h);
    }
    if !e.images.is_empty() {
        parts["images"] = e
            .images
            .iter()
            .map(|i| json!({ "cid": i.cid, "filename": i.filename, "mediaType": i.media_type, "data": B64.encode(&i.bytes) }))
            .collect();
    }
    let mut it = json!({ "key": key, "to": e.to, "subject": e.subject, "parts": parts });
    if !e.cc.is_empty() {
        it["cc"] = json!(e.cc);
    }
    if !e.bcc.is_empty() {
        it["bcc"] = json!(e.bcc);
    }
    if !e.headers.is_empty() {
        it["headers"] = e.headers.iter().map(|(n, v)| json!([n, v])).collect();
    }
    it
}

/// An error of building the mails at the hand-over: `massmail.render_failed` with the cause in
/// `cause`, and with `delivery` and `line` when it is the mail of one row (not the template or the
/// assets of the mailing); errors of the kernel pass unchanged.
fn render_failed(e: String, row: Option<(&str, &Value)>) -> String {
    let v: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
    match v.get("error_id").and_then(Value::as_str) {
        Some(cause) if cause.starts_with("massmail.") => {
            let what = v
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or(cause);
            let mut params = json!({ "cause": cause, "hint": "something changed after the approval: set it back, or cancel the mailing; nothing was handed over" });
            let description = match row {
                Some((delivery, line)) => {
                    params["delivery"] = json!(delivery);
                    params["line"] = line.clone();
                    format!("the mail of a row cannot be built any more: {what}")
                }
                None => format!("the mails of the mailing cannot be built any more: {what}"),
            };
            error("massmail.render_failed", &description, params)
        }
        _ => e,
    }
}

/// `<error_id>: <description>` of an error `mail` gave for one entry, on one line of at most 2000
/// bytes.
fn entry_error(e: &Value) -> String {
    let text = match e {
        Value::String(s) => s.clone(),
        _ => format!(
            "{}: {}",
            e.get("error_id")
                .and_then(Value::as_str)
                .unwrap_or("mail.error"),
            e.get("description").and_then(Value::as_str).unwrap_or("")
        ),
    };
    line(&text, 2000)
}

/// Whether an error of the kernel says that the object cannot be read: missing rights, or no
/// object the caller may see (`rights.denied`, `object.not_found`).
fn is_unreadable(e: &str) -> bool {
    let v: Value = serde_json::from_str(e).unwrap_or(Value::Null);
    matches!(
        v.get("error_id").and_then(Value::as_str),
        Some("rights.denied" | "object.not_found")
    )
}

/// The text a row given up by the dispatcher keeps in `error`.
pub const GIVEN_UP: &str = "massmail.given_up: given up by the dispatcher";

/// A flag of `sendBatch`: absent or `false` is no request; anything but a boolean is
/// `massmail.bad_params`.
fn flag(params: &Value, k: &str, hint: &str) -> Result<bool, String> {
    match params.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(k, &format!("{k} is true or false"), hint)),
    }
}

/// Sets a resting generator of the mailing going again; false if the mailing names none, or it is
/// gone.
fn resume_generator(host: &dyn Host, a: &Map<String, Value>) -> Result<bool, String> {
    let Some(g) = attr_str(a, "generator") else {
        return Ok(false);
    };
    match host.generator(&json!({ "action": "update", "id": g, "state": "active" })) {
        Ok(_) => Ok(true),
        Err(e) if error_id_of(&e).as_deref() == Some("generator.not_found") => Ok(false),
        Err(e) => Err(e),
    }
}

fn bad_answer(id: &str, what: &str) -> String {
    error(
        "massmail.bad_answer",
        what,
        json!({ "id": id, "hint": "the module mail answered out of contract; nothing was handed over" }),
    )
}

/// `sendBatch {id, limit?, giveUp?, resume?}`: hands the next rows of an approved mailing over to
/// `mail`, at most `limit` (20, also the most), in one call of `mail:sendRendered` in the
/// caller's identity. The mailing's generator calls it once a minute with `{id}` (and the
/// `scheduled` the kernel adds).
///
/// 1. The mailing is read in the caller's identity; the caller must be its `dispatcher`, the
///    person who approved it (`massmail.not_dispatcher`). A `cancelled` mailing is only cancelled
///    at `mail`: one `mail:cancelCampaign {mailbox, campaign}`, answered `{mailing, status,
///    cancelled, more}`; when `more` is false the generator is removed.
/// 2. It must be `approved` with exactly one approval of its fingerprint (`massmail.not_approved`).
///    The caller must be able to read its mailbox (`massmail.not_readable`), and the sender
///    address of the mailbox must still be the one at the approval (`massmail.changed`).
/// 3. The rows of the blocks of 20 the next rows lie in are read as the carrier: they must be
///    exactly the rows numbered there, each once, match the approval's block fingerprints, and the
///    next rows must be `rendered` (`massmail.changed` with `seq` or `block`).
///    With `giveUp` the next row becomes `failed` (`error` "massmail.given_up: …") and the pointer
///    moves past it; nothing is handed over.
/// 4. The package: the next row, then the following ones while they name the same file (or none),
///    their sizes stay within 2 097 152 bytes together and the package within `limit`.
/// 5. Template, letterhead, assets, list, mailbox and sender address are read as the carrier and
///    must give the approval's fingerprint (`massmail.changed`); template or assets that cannot be
///    used any more are `massmail.render_failed` without a row.
/// 6. Each mail is built again; its parts must match the row's `partsHash`, it must name the file
///    stored at the row and the attachments of the package's first mail (`massmail.changed`), and
///    a row that cannot be built any more is `massmail.render_failed`. After 2 seconds the package
///    ends with the mails built so far (at least one).
/// 7. `mail:sendRendered` with the mailbox, `campaign` (the mailing's id), `fromName`, `replyTo`,
///    the header `X-SES-CONFIGURATION-SET` when `sesConfigurationSet` is set, the attachments of
///    the mailing and the package's file, and one item per row with `key` the id of the row. An
///    error of the call is passed on unchanged; the order is aborted then and nothing is written.
/// 8. Every attachment of the call must still be at the version it was hashed at, else
///    `massmail.changed` aborts the order with the mails `mail` queued in it.
/// 9. As the carrier, at the version of the mailing read: `handedSeq` behind the package and
///    `handedAt`; a row whose entry `mail` refused becomes `failed` with `error`. With the last
///    row the generator is removed and `generator` cleared; a call after the last row removes a
///    generator still named and hands nothing over.
/// 10. With `resume` and `more` true, a resting generator of the mailing is set going again
///     (`resumed`).
///
/// Answers `{mailing, status, handed, existing, failed, handedSeq, rows, more, results, resumed?}`; `handed`
/// counts the rows whose mail is queued at `mail` (`existing` of them were queued before),
/// `results` has `{delivery, line, seq}` with `mail`, `messageId` and `sendStatus` (if existing)
/// or `error` per row. Call it again while `more` is true.
pub fn send_batch(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let start = host.now();
    let id = id_param(params, "give the id of the mailing")?;
    let limit = limit_param(params, SEND_BATCH, SEND_BATCH)?;
    let give_up = flag(
        params,
        "giveUp",
        "give true to mark the next row failed without handing it over",
    )?;
    let resume = flag(
        params,
        "resume",
        "give true to set a resting generator of the mailing going again",
    )?;
    // the caller must be able to read the mailing and be its dispatcher
    let seen = mailing::load(host, &id, false)?;
    let id = seen.id.clone();
    let me = host.me();
    if attr_str(&seen.attrs, "dispatcher").as_deref() != Some(me.as_str()) {
        return Err(error(
            "massmail.not_dispatcher",
            "only the person who approved the mailing hands it over",
            json!({ "id": id, "hint": "the person who approved the mailing calls sendBatch" }),
        ));
    }
    // a stopped mailing: only cancelling at `mail`, until nothing is left; then the generator
    // goes. `giveUp` and `resume` do not apply
    if status_of(&seen.attrs) == "cancelled" {
        return cancel_at_mail(host, &seen);
    }
    // from here on read as the carrier
    let m = mailing::load(host, &id, true)?;
    let a = &m.attrs;
    if status_of(a) != "approved" {
        return Err(not_approved(&id, "the mailing is not approved"));
    }
    if attr_str(a, "approvedBy") != attr_str(a, "dispatcher") {
        return Err(not_approved(
            &id,
            "the dispatcher is not the person who approved the mailing",
        ));
    }
    let rows = a.get("rows").and_then(Value::as_u64).unwrap_or(0);
    let found = host.query_as_system(
        APPROVAL,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": 2 }),
    )?;
    let (approvals, _) = items(&found);
    if approvals.len() != 1 {
        return Err(not_approved(
            &id,
            "the mailing does not have exactly one approval",
        ));
    }
    let ap = part(&approvals[0], APPROVAL).cloned().unwrap_or_default();
    let fingerprint = attr_str(&ap, "fingerprint");
    if fingerprint.is_none() || fingerprint != attr_str(a, "renderedHash") {
        return Err(not_approved(
            &id,
            "the approval is not one of the mailing's fingerprint",
        ));
    }
    let hashes = attr_list(&ap, "rowHashes");
    if rows == 0 || hashes.len() as u64 != rows.div_ceil(BLOCK) {
        return Err(not_approved(
            &id,
            "the approval does not hold the fingerprints of the rows",
        ));
    }
    // the mailbox as the caller reads it, as `mail` does: a mailbox the caller cannot read is a
    // matter of rights, not a change of the sender; any other error (the kernel busy, an order to
    // repeat) passes unchanged, so that the caller repeats the call
    if let Err(e) = host.get(&m.mailbox) {
        return Err(if is_unreadable(&e) {
            error(
                "massmail.not_readable",
                "you cannot read the mailbox of the mailing",
                json!({ "id": id, "mailbox": m.mailbox, "hint": "the person who approved needs read on the mailbox (profile mail:mailboxUser); nothing was handed over" }),
            )
        } else {
            e
        });
    }
    let sender = match mailing::sender(host, &m, false) {
        Ok(s) if Some(&s) == attr_str(a, "sender").as_ref() => s,
        Ok(_) => {
            return Err(changed(
                &id,
                "the sender address of the mailbox changed after the approval",
                json!({}),
            ));
        }
        Err(_) => {
            return Err(changed(
                &id,
                "the mailbox has no sender address any more",
                json!({ "mailbox": m.mailbox }),
            ));
        }
    };
    let handed = handed_of(a);
    // the answer; with `resume` a resting generator goes on when there is more to hand over
    let answer = |handed_seq: u64, results: Vec<Value>, existing: u64, failed: u64| {
        let more = handed_seq < rows;
        let mut out = json!({
            "mailing": id, "status": "approved", "handed": results.len() as u64 - failed,
            "existing": existing, "failed": failed, "handedSeq": handed_seq, "rows": rows,
            "more": more, "results": results,
        });
        if resume {
            let resumed = more && resume_generator(host, a)?;
            out["resumed"] = json!(resumed);
        }
        Ok::<Value, String>(out)
    };
    // the mailing's write: the pointer behind `last`, the rows that failed on the way counted, the
    // generator gone with the last row
    let failed_before = a.get("failedRows").and_then(Value::as_u64).unwrap_or(0);
    let pointer = |last: u64, failed: u64| -> Result<Value, String> {
        let mut values = json!({ "handedSeq": last, "handedAt": stamp(host.now()) });
        if failed > 0 {
            values["failedRows"] = json!(failed_before + failed);
        }
        // the hand-over moves again: a generator found resting is no longer the state. This
        // covers `resume` too: a call that succeeds always moves the pointer, but for
        // `handed >= rows`, where `more` is false and nothing is set going again
        if attr_str(a, "handRestingSince").is_some() {
            values["handRestingSince"] = Value::Null;
        }
        if last >= rows && remove_generator(host, a)? {
            values["generator"] = Value::Null;
        }
        Ok(json!({ "op": "update", "id": id, "types": { MAILING: values } }))
    };
    if handed >= rows {
        // nothing left: a generator still named goes
        if remove_generator(host, a)? {
            let clear = vec![
                json!({ "op": "update", "id": id, "types": { MAILING: { "generator": null } } }),
            ];
            order_expecting(host, &id, &version_of(&m.view), clear)?;
        }
        let mut out = answer(handed, Vec::new(), 0, 0)?;
        // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
        task::answer(&mut out, task::sync_task(host, &id)?);
        return Ok(out);
    }

    // the rows of the blocks the next rows lie in, read as the carrier
    let end = (handed + limit as u64).min(rows);
    let (first_block, last_block) = (handed / BLOCK, (end - 1) / BLOCK);
    let (lo, hi) = (first_block * BLOCK, (last_block + 1) * BLOCK);
    let mut got = rows_where(
        host,
        &format!("mailingId = '{id}' and seq > {lo} and seq <= {hi}"),
    )?;
    got.sort_by_key(seq_of);
    if let Some(s) = first_misfit(&got, lo + 1, hi.min(rows)) {
        return Err(changed(
            &id,
            "the rows of the mailing are not the ones approved",
            json!({ "seq": s }),
        ));
    }
    for j in first_block..=last_block {
        let block: Vec<&Value> = got
            .iter()
            .filter(|v| (seq_of(v) - 1) / BLOCK == j)
            .collect();
        if block_hash(&block) != hashes[j as usize] {
            return Err(changed(
                &id,
                "the rows of a block are not the ones approved",
                json!({ "block": j + 1, "from": j * BLOCK + 1 }),
            ));
        }
    }
    for v in &got {
        let s = seq_of(v);
        let st = attr_str(&row_attrs(v), "status").unwrap_or_default();
        let ok = match s {
            s if s <= handed => st == "rendered" || st == "failed",
            s if s <= end => st == "rendered",
            _ => true,
        };
        if !ok {
            return Err(changed(
                &id,
                "a row is not in the state it was approved in",
                json!({ "seq": s, "status": st }),
            ));
        }
    }

    let candidates: Vec<&Value> = got
        .iter()
        .filter(|v| (handed + 1..=end).contains(&seq_of(v)))
        .collect();
    // given up: the next row fails, the pointer moves past it, nothing is handed over
    if give_up {
        let v = candidates[0];
        let (did, s) = (row_id(v), seq_of(v));
        let ops = vec![
            json!({ "op": "update", "id": did, "types": { DELIVERY: { "status": "failed", "error": GIVEN_UP } } }),
            pointer(s, 1)?,
        ];
        order_expecting(host, &id, &version_of(&m.view), ops)?;
        let res = json!({ "delivery": did, "line": row_attrs(v).get("line"), "seq": s,
            "error": { "error_id": "massmail.given_up", "description": "given up by the dispatcher" } });
        let mut out = answer(s, vec![res], 0, 1)?;
        // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
        task::answer(&mut out, task::sync_task(host, &id)?);
        return Ok(out);
    }

    // the package: rows with the same file, within the size limit
    let file = |v: &Value| attr_str(&row_attrs(v), "file");
    let bytes = |v: &Value| {
        row_attrs(v)
            .get("bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize
    };
    let mut package = vec![candidates[0]];
    let mut size = bytes(candidates[0]);
    for v in &candidates[1..] {
        if file(v) != file(candidates[0]) || size + bytes(v) > MAX_ENTRY_BYTES {
            break;
        }
        size += bytes(v);
        package.push(v);
    }

    // everything the mails are built from, as the carrier: still what was approved
    let t = mailing::template(&m).map_err(|e| render_failed(e, None))?;
    let inp = entry::inputs(host, &m, true).map_err(|e| render_failed(e, None))?;
    if fingerprint.as_deref() != Some(mailing::fingerprint(&m, &inp, &sender).as_str()) {
        return Err(changed(
            &id,
            "the template, letterhead, assets, list or mailbox of the mailing changed after the approval",
            json!({}),
        ));
    }
    // every mail built again and compared with what was checked
    let mut built: Vec<(&Value, Entry)> = Vec::new();
    for v in package {
        if !built.is_empty() && (host.now() - start).num_milliseconds() >= SEND_BUDGET_MS {
            break;
        }
        let did = row_id(v);
        let ra = row_attrs(v);
        let line = ra.get("line").cloned().unwrap_or(Value::Null);
        let e = entry::build(host, &m, &t, &inp, &delivery_values(&ra), &did)
            .map_err(|e| render_failed(e, Some((&did, &line))))?;
        // the package is formed by the stored file; the call takes the attachments of its first
        // mail: every mail must name that file and those attachments
        let same_attachments = built.first().is_none_or(|(_, f): &(&Value, Entry)| {
            f.attachments
                .iter()
                .map(|x| &x.id)
                .eq(e.attachments.iter().map(|x| &x.id))
        });
        if attr_str(&ra, "partsHash").as_deref() != Some(e.parts_hash.as_str())
            || e.file != attr_str(&ra, "file")
            || !same_attachments
        {
            return Err(changed(
                &id,
                "the mail of a row is not the one checked before the approval",
                json!({ "delivery": did, "line": line, "seq": seq_of(v) }),
            ));
        }
        built.push((v, e));
    }

    // the hand-over: one call in the caller's identity
    let mut call = json!({
        "mailbox": m.mailbox,
        "campaign": id,
        "items": built.iter().map(|(v, e)| item(&row_id(v), e)).collect::<Vec<_>>(),
    });
    if let Some(n) = attr_str(a, "fromName") {
        call["fromName"] = json!(n);
    }
    let reply_to = attr_list(a, "replyTo");
    if !reply_to.is_empty() {
        call["replyTo"] = json!(reply_to);
    }
    if let Some(set) = attr_str(a, "sesConfigurationSet") {
        call["headers"] = json!([[HEADER_SES_CONFIGURATION_SET, set]]);
    }
    let attachments: Vec<&str> = built[0]
        .1
        .attachments
        .iter()
        .map(|f| f.id.as_str())
        .collect();
    if !attachments.is_empty() {
        call["attachments"] = json!(attachments);
    }
    let reply = host.call("mail:sendRendered", &call)?;
    // `mail` read the attachments during the call: they must still be the ones hashed above,
    // else the order is aborted and the mails with it
    for f in &built[0].1.attachments {
        let now = host
            .get_as_system(&f.id)
            .map(|v| version_of(&v))
            .unwrap_or(Value::Null);
        if now.is_null() || now != f.version {
            return Err(changed(
                &id,
                "an attachment changed while the mails were handed over",
                json!({ "asset": f.id }),
            ));
        }
    }
    let results = reply
        .get("results")
        .and_then(Value::as_array)
        .filter(|r| r.len() == built.len())
        .ok_or_else(|| bad_answer(&id, "the answer of mail has not one result per entry"))?;

    // the pointer behind the package, and the rows mail refused
    let mut ops = Vec::new();
    let mut out = Vec::new();
    let (mut existing, mut failed) = (0u64, 0u64);
    for ((v, _), r) in built.iter().zip(results) {
        let did = row_id(v);
        let mut res =
            json!({ "delivery": did, "line": row_attrs(v).get("line"), "seq": seq_of(v) });
        if let Some(e) = r.get("error").filter(|e| !e.is_null()) {
            failed += 1;
            ops.push(json!({ "op": "update", "id": did, "types": { DELIVERY: { "status": "failed", "error": entry_error(e) } } }));
            res["error"] = e.clone();
        } else if let Some(mail) = r.get("id").and_then(Value::as_str) {
            res["mail"] = json!(mail);
            res["messageId"] = r.get("messageId").cloned().unwrap_or(Value::Null);
            if r.get("existing").and_then(Value::as_bool) == Some(true) {
                existing += 1;
                res["sendStatus"] = r.get("sendStatus").cloned().unwrap_or(Value::Null);
            }
        } else {
            return Err(bad_answer(
                &id,
                "a result of mail is neither a mail nor an error",
            ));
        }
        out.push(res);
    }
    let last = seq_of(built[built.len() - 1].0);
    ops.push(pointer(last, failed)?);
    order_expecting(host, &id, &version_of(&m.view), ops)?;
    let mut out = answer(last, out, existing, failed)?;
    // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
    task::answer(&mut out, task::sync_task(host, &id)?);
    Ok(out)
}
