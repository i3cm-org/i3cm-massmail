//! Leaving a row of a prepared mailing out (`skip`) and taking it in again (`unskip`).
//!
//! Every row of a prepared mailing is recorded once: as a mail at `mail` carrying
//! `massmail:Recipient`, or as a row without a mail (`massmail:Row`, in the room of the mailing,
//! part of it) that is left out (`skipped`, with the reason) or could not be built (`error`).
//! While the mailing is prepared and not approved (state `checked` or `checked_with_errors`), a
//! writer of the mailing may:
//!
//! - `skip {id, line, reason?}`: the mail of the row is deleted and a `massmail:Row` with
//!   `skipped` takes its place; a row that could not be built is marked `skipped` (it no longer
//!   counts as an error);
//! - `unskip {id, line}`: the row is built again from the list as it was taken in (the skip column
//!   no longer leaves it out): its mail is stored at `mail` and the `massmail:Row` deleted, or, if it
//!   cannot be built, the row keeps only its `error`.
//!
//! Both write `Prepared` anew in the same order (`skippedRows`, `errorRows` and a new
//! `fingerprint`), so an approval seen before does not fit any more, and the task the new state
//! wants in that order as well. A row already as asked answers `changed: false` and writes nothing.

use serde_json::{Map, Value, json};

use crate::mailing::{self, Loaded, order_expecting, version_of};
use crate::prepare::{RowCtx, compose_row, row_ops};
use crate::state::{self, State};
use crate::task;
use crate::*;

/// The prepared mailing a call works on, read as the carrier, after the checks: the caller may
/// write it, and it is checked and not changed since.
struct Target {
    m: Loaded,
    version: Value,
    line: u64,
    prepared: Map<String, Value>,
}

fn target(host: &dyn Host, params: &Value) -> Result<Target, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let line = params
        .get("line")
        .and_then(Value::as_u64)
        .filter(|l| *l >= 1)
        .ok_or_else(|| {
            bad(
                "line",
                "line is the number of a row of the list",
                "give the line of the row as progress or the list shows it",
            )
        })?;
    let m = mailing::load(host, &id, false)?;
    if !host.may(&m.id, &format!("write@{MAILING}"))? {
        return Err(mailing::denied(&m.id));
    }
    let sys = mailing::load(host, &m.id, true)?;
    let input = mailing::input_fingerprint(host, &sys)?;
    let s = state::state(&sys.view, Some(&input));
    match s {
        State::Checked | State::CheckedWithErrors => {}
        State::Changed => {
            return Err(error(
                "massmail.changed",
                "the mailing changed since it was prepared",
                json!({ "id": m.id, "state": s.key(), "hint": "prepare it anew (discard with then prepare)" }),
            ));
        }
        _ => {
            return Err(error(
                "massmail.not_checked",
                "rows are left out or taken in only while the mailing is prepared and not approved",
                json!({ "id": m.id, "state": s.key(), "hint": "wait until the mailing is checked; an approved mailing does not change" }),
            ));
        }
    }
    let prepared = part(&sys.view, PREPARED).cloned().unwrap_or_default();
    let version = version_of(&sys.view);
    Ok(Target {
        m: sys,
        version,
        line,
        prepared,
    })
}

fn no_line(id: &str, line: u64) -> String {
    error(
        "massmail.no_line",
        "no such row",
        json!({ "id": id, "line": line, "hint": "give the line of a row of the list" }),
    )
}

/// The first object of a type recorded for a line of the mailing, read as the carrier.
fn of_line(host: &dyn Host, t: &str, id: &str, line: u64) -> Result<Option<Value>, String> {
    let found = host.query_as_system(
        t,
        &json!({ "where": format!("mailingId = '{id}' and line = {line}"), "limit": 1 }),
    )?;
    Ok(items(&found).0.into_iter().next())
}

/// The operations after a row changed: `Prepared` with the numbers and a fingerprint that follows
/// from the one before and the change, and the task the mailing then wants, in the same order (so
/// nothing is left to write once the order stands).
fn prepared_ops(t: &Target, skipped: u64, errors: u64, change: Value) -> Vec<Value> {
    let before = attr_str(&t.prepared, "fingerprint").unwrap_or_default();
    let fingerprint = sha256_hex(json!([before, change]).to_string().as_bytes());
    let values = json!({ "skippedRows": skipped, "errorRows": errors, "fingerprint": fingerprint });
    let mut ops = vec![json!({ "op": "update", "id": t.m.id, "types": { PREPARED: values } })];
    // the mailing as it will be: checked, with errors or without
    let mut view = t.m.view.clone();
    if let Some(parts) = view.get_mut("parts").and_then(Value::as_array_mut) {
        for p in parts {
            if p.get("type").and_then(Value::as_str) == Some(PREPARED)
                && let Some(a) = p.get_mut("attributes").and_then(Value::as_object_mut)
            {
                for (k, v) in values.as_object().into_iter().flatten() {
                    a.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let s = if errors > 0 {
        State::CheckedWithErrors
    } else {
        State::Checked
    };
    ops.extend(task::plan(&t.m.id, &view, task::wanted(&view, s).as_ref()));
    ops
}

fn answer(host: &dyn Host, t: &Target, skipped: bool, changed: bool) -> Result<Value, String> {
    let view = host.get_as_system(&t.m.id)?;
    Ok(
        json!({ "mailing": t.m.id, "line": t.line, "skipped": skipped, "changed": changed,
        "state": state::state(&view, None).key() }),
    )
}

/// `skip {id, line, reason?}`: leaves a row of a prepared mailing out (see the module docs).
/// `reason` (at most 200 characters, default `author`) is kept at `Row.skipped`. Refused unless
/// the mailing is checked (`massmail.not_checked`, `massmail.changed`); a line without a row is
/// `massmail.no_line`. Answers `{mailing, line, skipped: true, changed, state}`.
pub fn skip(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let t = target(host, params)?;
    let reason = str_param(params, "reason")
        .map(|r| line(r.trim(), 200))
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "author".into());
    let (mut skipped, mut errors) = (
        attr_u64(&t.prepared, "skippedRows"),
        attr_u64(&t.prepared, "errorRows"),
    );
    let mut ops = Vec::new();
    if let Some(mail) = of_line(host, RECIPIENT, &t.m.id, t.line)? {
        let values = part(&mail, RECIPIENT)
            .and_then(|r| attr_str(r, "values"))
            .unwrap_or_else(|| "{}".into());
        let room = mailing::room_of_mailing(host, &t.m)?;
        ops.push(json!({ "op": "delete", "id": id_of(&mail) }));
        ops.extend(row_ops(
            &t.m.id,
            &room,
            t.line as usize,
            &values,
            Some(&reason),
            None,
        ));
        skipped += 1;
    } else if let Some(row) = of_line(host, ROW, &t.m.id, t.line)? {
        let r = part(&row, ROW).cloned().unwrap_or_default();
        if attr_str(&r, "skipped").is_some() {
            return answer(host, &t, true, false);
        }
        ops.push(
            json!({ "op": "update", "id": id_of(&row), "types": { ROW: { "skipped": reason } } }),
        );
        if attr_str(&r, "error").is_some() {
            errors = errors.saturating_sub(1);
        }
        skipped += 1;
    } else {
        return Err(no_line(&t.m.id, t.line));
    }
    ops.extend(prepared_ops(
        &t,
        skipped,
        errors,
        json!(["skip", t.line, reason]),
    ));
    order_expecting(host, &t.m.id, &t.version, ops)?;
    answer(host, &t, true, true)
}

/// `unskip {id, line}`: takes a row left out in again (see the module docs): it is built from the
/// list, its mail stored at `mail` (`mail:compose`), its `massmail:Row` deleted; a row that cannot
/// be built keeps its `massmail:Row` with the error. Refused as `skip`. Answers `{mailing, line,
/// skipped: false, changed, state}`, with `error` for a row that could not be built.
pub fn unskip(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let t = target(host, params)?;
    let Some(row) = of_line(host, ROW, &t.m.id, t.line)? else {
        if of_line(host, RECIPIENT, &t.m.id, t.line)?.is_some() {
            return answer(host, &t, false, false);
        }
        return Err(no_line(&t.m.id, t.line));
    };
    let r = part(&row, ROW).cloned().unwrap_or_default();
    if attr_str(&r, "skipped").is_none() {
        return answer(host, &t, false, false);
    }
    let list = t.m.list.clone().ok_or_else(|| no_line(&t.m.id, t.line))?;
    let (bytes, opts) = mailing::read_list(host, &list, true)?;
    let rows = mailing::list_rows(&t.m, &bytes, &opts)?.map_err(|e| {
        error(
            &e.id,
            &e.description,
            json!({ "id": t.m.id, "hint": "take another list in" }),
        )
    })?;
    let lr = rows
        .iter()
        .find(|r| r.line as u64 == t.line)
        .ok_or_else(|| no_line(&t.m.id, t.line))?;
    let tpl = mailing::template(&t.m)?;
    let inp = crate::entry::inputs(host, &t.m, true)?;
    // the mark of this build in the message id: the time of the call in microseconds and the
    // fingerprint of the prepared mails before it (which every skip and unskip changes), so two
    // builds of a row never share an id
    let fp = attr_str(&t.prepared, "fingerprint").unwrap_or_default();
    let run = format!(
        "{}x{}",
        host.now().timestamp_micros(),
        fp.get(..12).unwrap_or(fp.as_str())
    );
    let c = RowCtx::new(host, &t.m, &tpl, &inp, run)?;
    let done = compose_row(host, &c, lr, false)?;
    let skipped = attr_u64(&t.prepared, "skippedRows").saturating_sub(1);
    let mut errors = attr_u64(&t.prepared, "errorRows");
    let mut ops = Vec::new();
    if let Some(e) = &done.failure {
        ops.push(json!({ "op": "update", "id": id_of(&row), "types": { ROW: { "skipped": null, "error": e } } }));
        errors += 1;
    } else {
        ops.extend(done.ops);
        ops.push(json!({ "op": "delete", "id": id_of(&row) }));
    }
    ops.extend(prepared_ops(
        &t,
        skipped,
        errors,
        json!(["unskip", t.line, done.hash]),
    ));
    if let Err(e) = order_expecting(host, &t.m.id, &t.version, ops) {
        crate::prepare::compensate(host, done.made.as_slice());
        return Err(e);
    }
    let mut out = answer(host, &t, false, true)?;
    if let Some(e) = done.failure {
        out["error"] = json!(e);
    }
    Ok(out)
}
