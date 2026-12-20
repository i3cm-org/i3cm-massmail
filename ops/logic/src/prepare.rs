//! The preparation of a mailing's list: reading it, creating its rows and checking every mail, in
//! portions, while the part `massmail:Preparing` hangs at the mailing.
//!
//! - **One step operation.** `stepPrepare {id}` does the next portion; the operations drone of
//!   `i3cm-drones` calls it until the answer carries no `more: true`, and a person with write on
//!   the mailing may call it the same way by hand. The work follows from the state of the mailing
//!   alone ([`phase`]): `list` (no `rows` yet: read and check the whole list, create the first 40
//!   rows), `load` (`loaded < rows`: the next 40 rows), `check` (the next rows checked, at most 25
//!   and about 2 s; after a change the checked rows set back first, 50 per portion). The portion
//!   that checks the last row, or that finds every row checked and nothing changed, detaches the
//!   part. Every portion reads the mailing as the carrier and writes at the version read, so a
//!   portion repeated after a lost answer creates or checks nothing twice.
//! - **Final errors of the list** ([`Final`]) are written by the portion itself: the part gets
//!   `prepareStatus: failed` and `prepareError`, the author the task `prepare_failed`, and the
//!   answer is 2xx with `more: false`. No row is created. `prepareError` names line numbers and
//!   column names only, never a value of the list.
//! - **Passing errors** (a failed read, the kernel, the time of the order) are passed on: the
//!   drone repeats the portion or reports it with `failPrepare`, which counts the tries; with the
//!   third, or with `status: failed`, the part goes into its error state.
//! - **Order of the checks** of `stepPrepare` and `failPrepare`: the mailing is read as the carrier
//!   first; no mailing is `massmail.not_a_mailing`, no part (or the part in its error state)
//!   `massmail.not_preparing`, and only then the right is asked (`write@massmail:Preparing` or
//!   `write@massmail:Mailing`): the drone holds no right at the mailing once the part is gone and
//!   must hear `not_preparing`, which it takes as done.
//! - **`prepare {id}`** asks for the preparation, or takes it up again after its error state; up to
//!   25 loaded rows it checks them within the call, without the part.
//! - **The status `rendering`** is not written here; every write at a mailing in `rendering` sets
//!   `draft` with it.
//!
//! Each write brings the task of the mailing in step in the same order ([`task::plan`] on the
//! mailing as it will be after the write).

use serde_json::{Map, Value, json};

use crate::entry;
use crate::mailing::{
    self, LOAD_BATCH, ListOptions, Loaded, MAX_LIST, MAX_ROWS, RENDER_BATCH, RESET_BATCH, checked,
    checked_of, denied, error_id_of, fingerprint, not_a_mailing, order_expecting, room_of_mailing,
    row_ops, rows_in, rows_where, sender, status_of, template, version_of,
};
use crate::recipients::{self, Row};
use crate::task::{self, ATTACH_IN_ORDER, Outcome, PREPARING};
use crate::*;

/// Failed tries after which the part goes into its error state.
pub const MAX_TRIES: u64 = 3;
/// Seconds to wait after a reported try, times the number of tries.
pub const RETRY_SECS: i64 = 60;
/// Minutes without a portion after which the preparation counts as stalled.
pub const STALLED_MINUTES: i64 = 60;
/// Rows `prepare` checks within the call, without the part.
pub const IN_CALL_ROWS: u64 = 25;
/// The most characters of `prepareError`.
pub const MAX_ERROR: usize = 2000;
/// Lines a `massmail.bad_rows` names.
const BAD_LINES: usize = 20;

/// A final error of the list: its `error_id` and a description without values of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Final {
    pub id: &'static str,
    pub description: String,
}

impl Final {
    fn new(id: &'static str, description: impl Into<String>) -> Self {
        Final {
            id,
            description: description.into(),
        }
    }
    /// The value of `prepareError`.
    fn text(&self) -> String {
        error_text(self.id, &self.description)
    }
}

/// `<error_id>: <description>` on one line, at most [`MAX_ERROR`] bytes.
fn error_text(id: &str, description: &str) -> String {
    if description.trim().is_empty() {
        return id.to_string();
    }
    line(&format!("{id}: {description}"), MAX_ERROR)
}

fn int(a: &Map<String, Value>, k: &str) -> Option<u64> {
    a.get(k).and_then(Value::as_u64)
}

fn is_draft(a: &Map<String, Value>) -> bool {
    matches!(status_of(a).as_str(), "draft" | "rendering")
}

/// The part of the preparation of a mailing view, if it hangs.
pub fn preparing(view: &Value) -> Option<&Map<String, Value>> {
    let has = view
        .get("parts")
        .and_then(Value::as_array)
        .is_some_and(|p| {
            p.iter()
                .any(|x| x.get("type").and_then(Value::as_str) == Some(PREPARING))
        });
    if !has {
        return None;
    }
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    Some(part(view, PREPARING).unwrap_or_else(|| EMPTY.get_or_init(Map::new)))
}

/// Whether the part of the preparation is in its error state.
pub fn failed(p: &Map<String, Value>) -> bool {
    attr_str(p, "prepareStatus").as_deref() == Some("failed")
}

fn time(s: Option<String>) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(&s?)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Whether a part without error state has seen no portion for [`STALLED_MINUTES`]; a part without
/// `prepareSince` counts as stalled.
pub fn stalled(p: &Map<String, Value>, now: chrono::DateTime<chrono::Utc>) -> bool {
    match time(attr_str(p, "prepareSince")) {
        Some(since) => now - since >= chrono::Duration::minutes(STALLED_MINUTES),
        None => true,
    }
}

/// The `error_id` part of `prepareError`.
pub fn error_id(p: &Map<String, Value>) -> Option<String> {
    let e = attr_str(p, "prepareError")?;
    Some(
        e.split_once(':')
            .map_or(e.as_str(), |(id, _)| id)
            .trim()
            .to_string(),
    )
}

/// The phase of the work the attributes of a mailing ask for: `list`, `load` or `check`.
pub fn phase(a: &Map<String, Value>) -> &'static str {
    match int(a, "rows") {
        None => "list",
        Some(r) if int(a, "loaded").unwrap_or(r) < r => "load",
        Some(_) => "check",
    }
}

/// The preparation as the answers and `progress` show it: `{state, phase?, since?, tries?,
/// retryAfter?, error?}`.
pub fn shown(view: &Value, now: chrono::DateTime<chrono::Utc>) -> Value {
    let a = part(view, MAILING).cloned().unwrap_or_default();
    let Some(p) = preparing(view) else {
        let needed = is_draft(&a)
            && attr_str(&a, "listSha256").is_some()
            && attr_str(&a, "renderedHash").is_none();
        return json!({ "state": if needed { "needed" } else { "none" } });
    };
    let retry = attr_str(p, "prepareRetryAfter");
    let state = if failed(p) {
        "failed"
    } else if time(retry.clone()).is_some_and(|t| t > now) {
        "waiting"
    } else {
        "working"
    };
    let mut out = json!({ "state": state, "phase": phase(&a) });
    if let Some(s) = attr_str(p, "prepareSince") {
        out["since"] = json!(s);
    }
    if let Some(n) = int(p, "prepareTries") {
        out["tries"] = json!(n);
    }
    if let Some(r) = retry {
        out["retryAfter"] = json!(r);
    }
    if let Some(e) = attr_str(p, "prepareError") {
        let (id, d) = e.split_once(':').unwrap_or((e.as_str(), ""));
        out["error"] = json!({ "error_id": id.trim(), "description": d.trim() });
    }
    out
}

fn not_preparing(id: &str, state: &str) -> String {
    error(
        "massmail.not_preparing",
        "the mailing is not being prepared",
        json!({ "id": id, "status": state, "hint": "nothing to do: the list is prepared, or its preparation failed (progress, then prepare or a new list)" }),
    )
}

/// A view with the values of one type merged in (`null` removes), the part added if missing.
fn with_values(view: &mut Value, t: &str, values: &Value) {
    let Some(parts) = view.get_mut("parts").and_then(Value::as_array_mut) else {
        return;
    };
    let i = match parts
        .iter()
        .position(|p| p.get("type").and_then(Value::as_str) == Some(t))
    {
        Some(i) => i,
        None => {
            parts.push(json!({ "type": t, "attributes": {} }));
            parts.len() - 1
        }
    };
    if let (Some(a), Some(v)) = (
        parts[i]
            .get_mut("attributes")
            .and_then(Value::as_object_mut),
        values.as_object(),
    ) {
        for (k, x) in v {
            if x.is_null() {
                a.remove(k);
            } else {
                a.insert(k.clone(), x.clone());
            }
        }
    }
}

/// A view without the part of a type.
fn without(view: &mut Value, t: &str) {
    if let Some(parts) = view.get_mut("parts").and_then(Value::as_array_mut) {
        parts.retain(|p| p.get("type").and_then(Value::as_str) != Some(t));
    }
}

/// The write of the mailing's own attributes, `status: draft` added at a mailing in `rendering`.
fn mailing_op(id: &str, a: &Map<String, Value>, mut values: Value, after: &mut Value) -> Value {
    if status_of(a) == "rendering" {
        values["status"] = json!("draft");
    }
    with_values(after, MAILING, &values);
    json!({ "op": "update", "id": id, "types": { MAILING: values } })
}

/// The write of the part's attributes.
fn part_op(id: &str, values: Value, after: &mut Value) -> Value {
    with_values(after, PREPARING, &values);
    json!({ "op": "update", "id": id, "types": { PREPARING: values } })
}

/// The part refreshed after a portion that worked: `prepareSince` now, the count of tries, the
/// time of the next try and the last error emptied where set.
fn refreshed(p: &Map<String, Value>, now: chrono::DateTime<chrono::Utc>) -> Value {
    let mut v = json!({ "prepareSince": stamp(now) });
    for k in ["prepareTries", "prepareRetryAfter", "prepareError"] {
        if p.get(k).is_some_and(|x| !x.is_null()) {
            v[k] = Value::Null;
        }
    }
    v
}

/// The part detached.
fn detach_op(id: &str, after: &mut Value) -> Value {
    without(after, PREPARING);
    json!({ "op": "detach", "id": id, "type": PREPARING })
}

/// Whether task ops attach the task or write its values: then the hooks of `tasks` check the end
/// state of the order.
fn writes_task(ops: &[Value]) -> bool {
    ops.iter().any(|o| {
        (o["op"] == "attach" && o["type"] == task::TASK)
            || (o["op"] == "update" && o["types"].get(task::TASK).is_some())
    })
}

/// One order of the carrier at the version of `view`: `ops`, and the task brought in step for the
/// mailing as `after` shows it. The hooks of `tasks` read the mailing in the identity of the
/// caller, and the account of the operations drone sees it only through the part: so the task is
/// detached before the part, and when the task is attached or written while the part would go
/// with the same order, for a caller who may not read the mailing, the part stays for one more
/// portion, which then only detaches it (`after` is set back to show it).
fn commit(
    host: &dyn Host,
    id: &str,
    view: &Value,
    mut ops: Vec<Value>,
    after: &mut Value,
) -> Result<Outcome, String> {
    let (t, outcome) = task::plan(host, id, after, ATTACH_IN_ORDER);
    let leaving = ops
        .iter()
        .position(|o| o["op"] == "detach" && o["type"] == PREPARING);
    match leaving {
        Some(i)
            if writes_task(&t)
                && !host.may(id, &format!("read@{MAILING}")).unwrap_or(false) =>
        {
            ops.remove(i);
            let p = preparing(view).cloned().unwrap_or_default();
            if let (Some(kept), Some(parts)) = (
                view["parts"]
                    .as_array()
                    .and_then(|ps| ps.iter().find(|p| p["type"] == PREPARING))
                    .cloned(),
                after.get_mut("parts").and_then(Value::as_array_mut),
            ) {
                parts.push(kept);
            }
            ops.push(part_op(id, refreshed(&p, host.now()), after));
            ops.extend(t);
        }
        Some(i) => {
            let d = ops.remove(i);
            ops.extend(t);
            ops.push(d);
        }
        None => ops.extend(t),
    }
    if !ops.is_empty() {
        order_expecting(host, id, &version_of(view), ops)?;
    }
    Ok(outcome)
}

/// The answer of `stepPrepare`, `prepare` and `failPrepare`.
fn answer(host: &dyn Host, id: &str, after: &Value, outcome: Outcome, with_more: bool) -> Value {
    let more = preparing(after).is_some_and(|p| !failed(p));
    let mut out = json!({ "mailing": id, "prepare": shown(after, host.now()) });
    if with_more {
        out["more"] = json!(more);
    }
    task::answer(&mut out, outcome);
    out
}

/// The mailing read as the carrier, for `stepPrepare` and `failPrepare`, with the checks in their
/// order: a mailing, the part without error state, then the right.
fn open(host: &dyn Host, id: &str) -> Result<(String, Value), String> {
    let view = match host.get_as_system(id) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") => return Err(not_a_mailing(id)),
        Err(e) => return Err(e),
    };
    if part(&view, MAILING).is_none() {
        return Err(not_a_mailing(id));
    }
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_string();
    match preparing(&view) {
        None => return Err(not_preparing(&id, "none")),
        Some(p) if failed(p) => return Err(not_preparing(&id, "failed")),
        Some(_) => {}
    }
    if !host.may(&id, &format!("write@{PREPARING}"))?
        && !host.may(&id, &format!("write@{MAILING}"))?
    {
        return Err(denied(&id));
    }
    Ok((id, view))
}

/// At a mailing that is no draft any more: the part detached and the task in step.
fn settle(host: &dyn Host, id: &str, view: &Value, with_more: bool) -> Result<Value, String> {
    let mut after = view.clone();
    let ops = vec![detach_op(id, &mut after)];
    let outcome = commit(host, id, view, ops, &mut after)?;
    Ok(answer(host, id, &after, outcome, with_more))
}

/// The final error written: the part in its error state, nothing else of the mailing but `draft`
/// for `rendering`.
fn write_final(
    host: &dyn Host,
    id: &str,
    view: &Value,
    a: &Map<String, Value>,
    f: &Final,
) -> Result<Value, String> {
    let mut after = view.clone();
    let mut ops = vec![part_op(
        id,
        json!({ "prepareStatus": "failed", "prepareError": f.text(), "prepareRetryAfter": null }),
        &mut after,
    )];
    if status_of(a) == "rendering" {
        ops.push(mailing_op(id, a, json!({}), &mut after));
    }
    let outcome = commit(host, id, view, ops, &mut after)?;
    Ok(answer(host, id, &after, outcome, true))
}

/// `stepPrepare {id}`: the next portion of the preparation, by the operations drone or by hand.
/// Answers `{mailing, more, prepare, task?}`; `more` is the JSON value `true` exactly when work is
/// left after the portion. See the module documentation above.
pub fn step_prepare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let start = host.now();
    let id = id_param(params, "give the id of the mailing")?;
    let (id, view) = open(host, &id)?;
    portion(host, &id, &view, start)
}

/// One portion on the mailing as `view` shows it; every write expects the version of `view`.
pub(crate) fn portion(
    host: &dyn Host,
    id: &str,
    view: &Value,
    start: chrono::DateTime<chrono::Utc>,
) -> Result<Value, String> {
    let a = part(view, MAILING).cloned().unwrap_or_default();
    if !is_draft(&a) {
        return settle(host, id, view, true);
    }
    match phase(&a) {
        "list" => list_portion(host, id, view, &a, start),
        "load" => load_portion(host, id, view, &a, start),
        _ => check_portion(host, id, view, &a, start),
    }
}

/// The bytes of the list of a mailing, read as the carrier: a content over 16 MiB is not read
/// (`massmail.list_too_large`), a content that is not the one taken in (`listSha256`) is
/// `massmail.changed`; both final. A failed read is passed on.
fn read_list(
    host: &dyn Host,
    id: &str,
    view: &Value,
    a: &Map<String, Value>,
) -> Result<Result<Vec<u8>, Final>, String> {
    let too_large = || {
        Final::new(
            "massmail.list_too_large",
            "the list is larger than 16 MiB; split it into several mailings",
        )
    };
    let changed = |what: &str| Final::new("massmail.changed", what);
    let Some(content) = view.get("content").filter(|c| c.is_object()) else {
        return Ok(Err(changed("the mailing has no list")));
    };
    if content
        .get("size")
        .and_then(Value::as_u64)
        .is_some_and(|s| s > MAX_LIST as u64)
    {
        return Ok(Err(too_large()));
    }
    let bytes = match host.content_as_system(id) {
        Ok(b) => b,
        Err(e) if error_id_of(&e).as_deref() == Some("module.content_too_large") => {
            return Ok(Err(too_large()));
        }
        Err(e) => return Err(e),
    };
    if bytes.len() > MAX_LIST {
        return Ok(Err(too_large()));
    }
    if attr_str(a, "listSha256").as_deref() != Some(sha256_hex(&bytes).as_str()) {
        return Ok(Err(changed(
            "the list of the mailing is not the one taken in",
        )));
    }
    Ok(Ok(bytes))
}

/// A list that cannot be read, said without anything of its content: the format, the line where
/// the reader names one, and the two causes that name columns only (a column twice in the header,
/// an empty list).
fn unreadable(format: &str, e: &str) -> Final {
    let after = e
        .strip_prefix("CSV line ")
        .or_else(|| e.strip_prefix("line "));
    let line = after
        .and_then(|r| r.split(':').next())
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let mut d = format!("the list cannot be read as {format}");
    if let Some(n) = line {
        d.push_str(&format!(" (line {n})"));
    } else if e.ends_with("appears twice in the header") || e == "the recipient list is empty" {
        d.push_str(&format!(" ({e})"));
    }
    d.push_str("; check the format, the sheet and the delimiter");
    Final::new("massmail.bad_list", d)
}

/// What is wrong with the addresses of a row, naming columns only: `None` when it can be used.
fn row_problem(row: &Row, opts: &ListOptions, a: &Map<String, Value>) -> Option<String> {
    let mut to = 0usize;
    for (cols, fixed, what) in [
        (&opts.to_columns, "to", "to"),
        (&opts.cc_columns, "cc", "cc"),
        (&opts.bcc_columns, "bcc", "bcc"),
    ] {
        for c in cols {
            match row.get(c).map(|v| recipients::parse_addresses(v)) {
                None => return Some(format!("column `{c}` is missing")),
                Some(Err(_)) => return Some(format!("column `{c}` holds an invalid address")),
                Some(Ok(l)) if what == "to" => to += l.len(),
                Some(Ok(_)) => {}
            }
        }
        for f in attr_list(a, fixed) {
            match recipients::parse_addresses(&f) {
                Err(_) => return Some(format!("the mailing's `{fixed}` holds an invalid address")),
                Ok(l) if what == "to" => to += l.len(),
                Ok(_) => {}
            }
        }
    }
    (to == 0).then(|| "no To address".to_string())
}

/// The reading options of a list as taken in, with the column settings of the mailing now.
fn reading_options(a: &Map<String, Value>) -> ListOptions {
    let o: Map<String, Value> = attr_str(a, "listOptions")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let filename = attr_str(&o, "filename");
    let media_type = attr_str(&o, "mediaType");
    ListOptions {
        format: attr_str(&o, "format").unwrap_or_else(|| {
            recipients::detect_format(
                filename.as_deref().unwrap_or("recipients.csv"),
                media_type.as_deref(),
            )
            .into()
        }),
        delimiter: attr_str(&o, "delimiter").and_then(|d| d.chars().next()),
        sheet: attr_str(&o, "sheet"),
        to_columns: attr_list(a, "toColumns"),
        cc_columns: attr_list(a, "ccColumns"),
        bcc_columns: attr_list(a, "bccColumns"),
        skip_column: attr_str(a, "skipColumn"),
        attachment_column: attr_str(a, "attachmentColumn"),
        filename,
        media_type,
    }
}

/// A list read and checked as a whole: its rows in the order of `seq`, the count of rows skipped
/// and the columns.
pub(crate) type ReadList = (Vec<mailing::ListRow>, u64, Vec<String>);

/// The list read and checked as a whole, in memory, or a final error.
pub(crate) fn read_rows(
    m: &Loaded,
    bytes: &[u8],
    opts: &ListOptions,
) -> Result<Result<ReadList, Final>, String> {
    let table =
        match recipients::read_table(bytes, &opts.format, opts.delimiter, opts.sheet.as_deref()) {
            Ok(t) => t,
            Err(e) => return Ok(Err(unreadable(&opts.format, &e))),
        };
    let fields = mailing::fields(&template(m)?)?;
    let mut missing: Vec<String> = fields
        .iter()
        .chain(&opts.to_columns)
        .chain(&opts.cc_columns)
        .chain(&opts.bcc_columns)
        .chain(opts.skip_column.iter())
        .chain(opts.attachment_column.iter())
        .filter(|c| !table.columns.contains(c))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        return Ok(Err(Final::new(
            "massmail.missing_columns",
            format!(
                "the list lacks the column(s) {}; add them, or change the template and the column settings",
                missing.join(", ")
            ),
        )));
    }
    let (rows, skipped) = mailing::list_rows(&table, opts);
    let mut bad: Vec<(usize, String)> = rows
        .iter()
        .filter_map(|r| row_problem(&r.row, opts, &m.attrs).map(|p| (r.line, p)))
        .collect();
    if !bad.is_empty() {
        bad.sort();
        let n = bad.len();
        let lines: Vec<String> = bad
            .iter()
            .take(BAD_LINES)
            .map(|(l, p)| format!("line {l}: {p}"))
            .collect();
        return Ok(Err(Final::new(
            "massmail.bad_rows",
            format!(
                "{n} line(s) cannot be used: {}; fix them, or mark them in the skip column",
                lines.join("; ")
            ),
        )));
    }
    if rows.is_empty() {
        return Ok(Err(Final::new(
            "massmail.no_rows",
            format!("the list has no recipient ({skipped} skipped)"),
        )));
    }
    if rows.len() > MAX_ROWS {
        return Ok(Err(Final::new(
            "massmail.too_many_rows",
            format!(
                "{} recipients, at most {MAX_ROWS} per mailing; split the list",
                rows.len()
            ),
        )));
    }
    Ok(Ok((rows, skipped, table.columns)))
}

/// Phase `list`: the whole list read and checked, its attributes and the first rows written.
fn list_portion(
    host: &dyn Host,
    id: &str,
    view: &Value,
    a: &Map<String, Value>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Value, String> {
    let bytes = match read_list(host, id, view, a)? {
        Ok(b) => b,
        Err(f) => return write_final(host, id, view, a, &f),
    };
    let m = mailing::load(host, id, true)?;
    let opts = reading_options(a);
    let (rows, skipped, columns) = match read_rows(&m, &bytes, &opts)? {
        Ok(r) => r,
        Err(f) => return write_final(host, id, view, a, &f),
    };
    let room = room_of_mailing(host, &m)?;
    let n = rows.len().min(LOAD_BATCH);
    let mut after = view.clone();
    let mut ops = row_ops(id, &room, &rows, 0, n);
    ops.push(mailing_op(
        id,
        a,
        json!({ "columns": columns, "rows": rows.len(), "skipped": skipped,
                "listOptions": opts.to_json(), "loaded": n, "checkedSeq": 0, "checkFailed": 0,
                "renderedHash": null }),
        &mut after,
    ));
    let p = preparing(view).cloned().unwrap_or_default();
    ops.push(part_op(id, refreshed(&p, now), &mut after));
    let outcome = commit(host, id, view, ops, &mut after)?;
    Ok(answer(host, id, &after, outcome, true))
}

/// Phase `load`: the next rows from the stored list, with the options of phase `list`.
fn load_portion(
    host: &dyn Host,
    id: &str,
    view: &Value,
    a: &Map<String, Value>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Value, String> {
    let bytes = match read_list(host, id, view, a)? {
        Ok(b) => b,
        Err(f) => return write_final(host, id, view, a, &f),
    };
    let changed = |what: &str| Final::new("massmail.changed", what);
    let Some(opts) = attr_str(a, "listOptions").and_then(|s| ListOptions::from_json(&s)) else {
        return write_final(
            host,
            id,
            view,
            a,
            &changed("the reading options of the list are missing"),
        );
    };
    let table =
        match recipients::read_table(&bytes, &opts.format, opts.delimiter, opts.sheet.as_deref()) {
            Ok(t) => t,
            Err(e) => return write_final(host, id, view, a, &unreadable(&opts.format, &e)),
        };
    let (rows, _) = mailing::list_rows(&table, &opts);
    let total = int(a, "rows").unwrap_or(0);
    if rows.len() as u64 != total {
        return write_final(
            host,
            id,
            view,
            a,
            &changed("the list gives another number of rows than when it was first read"),
        );
    }
    let m = mailing::load(host, id, true)?;
    let from = int(a, "loaded").unwrap_or(0) as usize;
    let to = (from + LOAD_BATCH).min(rows.len());
    let mut after = view.clone();
    let mut ops = row_ops(id, &room_of_mailing(host, &m)?, &rows, from, to);
    ops.push(mailing_op(id, a, json!({ "loaded": to }), &mut after));
    let p = preparing(view).cloned().unwrap_or_default();
    ops.push(part_op(id, refreshed(&p, now), &mut after));
    let outcome = commit(host, id, view, ops, &mut after)?;
    Ok(answer(host, id, &after, outcome, true))
}

/// The number of rows up to `seq` that failed their check, counted from the rows.
fn count_failed(host: &dyn Host, id: &str, upto: u64) -> Result<u64, String> {
    Ok(rows_where(
        host,
        &format!("mailingId = '{id}' and status = 'renderFailed' and seq <= {upto}"),
    )?
    .len() as u64)
}

/// Phase `check`: after a change the checked rows set back first (at most 50, from `checkedSeq`
/// down); else the next rows checked (at most 25, about 2 s, at least one). The portion that
/// leaves no row to check, or finds every row checked and nothing changed, detaches the part.
fn check_portion(
    host: &dyn Host,
    id: &str,
    view: &Value,
    a: &Map<String, Value>,
    start: chrono::DateTime<chrono::Utc>,
) -> Result<Value, String> {
    let m = mailing::load(host, id, true)?;
    let rows = int(a, "rows").unwrap_or(0);
    mailing::check_call_values(a.iter().map(|(k, v)| (k.as_str(), v)))?;
    let t = template(&m)?;
    let inp = entry::inputs(host, &m, true)?;
    let fp = fingerprint(&m, &inp, &sender(host, &m, true)?);
    let checked_seq = checked_of(a);
    let p = preparing(view).cloned().unwrap_or_default();
    let mut after = view.clone();
    let same = attr_str(a, "renderedHash").as_deref() == Some(fp.as_str());
    // a change since the last portion (an empty fingerprint counts as one): set back first
    if checked_seq > 0 && !same {
        let low = checked_seq.saturating_sub(RESET_BATCH as u64);
        let reset = rows_in(host, id, low, checked_seq)?;
        let mut ops: Vec<Value> = reset
            .iter()
            .filter_map(|v| v.get("id").and_then(Value::as_str))
            .map(|d| json!({ "op": "update", "id": d, "types": { DELIVERY: checked("pending") } }))
            .collect();
        ops.push(mailing_op(
            id,
            a,
            json!({ "checkedSeq": low, "checkFailed": 0, "renderedHash": null }),
            &mut after,
        ));
        ops.push(part_op(id, refreshed(&p, start), &mut after));
        let outcome = commit(host, id, view, ops, &mut after)?;
        let mut out = answer(host, id, &after, outcome, true);
        out["reset"] = json!(reset.len());
        return Ok(out);
    }
    // every row checked, nothing changed: done, the count of failed rows made good
    if checked_seq >= rows {
        let mut ops = Vec::new();
        if int(a, "checkFailed").is_none() {
            let n = count_failed(host, id, rows)?;
            ops.push(mailing_op(id, a, json!({ "checkFailed": n }), &mut after));
        } else if status_of(a) == "rendering" {
            ops.push(mailing_op(id, a, json!({}), &mut after));
        }
        ops.push(detach_op(id, &mut after));
        let outcome = commit(host, id, view, ops, &mut after)?;
        return Ok(answer(host, id, &after, outcome, true));
    }
    let next = rows_in(
        host,
        id,
        checked_seq,
        (checked_seq + RENDER_BATCH as u64).min(rows),
    )?;
    let (mut ops, ok, failed_now) = mailing::check_rows(host, &m, &t, &inp, &next, start);
    let new_seq = checked_seq + (ok + failed_now) as u64;
    let before = if checked_seq == 0 {
        Some(0)
    } else {
        int(a, "checkFailed")
    };
    let check_failed = match before {
        Some(n) => Some(n + failed_now as u64),
        None if new_seq >= rows => Some(count_failed(host, id, checked_seq)? + failed_now as u64),
        None => None,
    };
    let mut state = json!({ "renderedHash": fp, "checkedSeq": new_seq });
    if let Some(n) = check_failed {
        state["checkFailed"] = json!(n);
    }
    ops.push(mailing_op(id, a, state, &mut after));
    if new_seq >= rows {
        ops.push(detach_op(id, &mut after));
    } else {
        ops.push(part_op(id, refreshed(&p, start), &mut after));
    }
    let outcome = commit(host, id, view, ops, &mut after)?;
    let mut out = answer(host, id, &after, outcome, true);
    out["rendered"] = json!(ok);
    out["failed"] = json!(failed_now);
    Ok(out)
}

/// The pattern of an `errorId` `failPrepare` keeps: `^[a-z0-9_.]{1,64}$`.
pub fn error_id_ok(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

/// `failPrepare {id, status, errorId, description, error?, hint?}`: the drone (or a person) reports
/// a portion that failed. Checks as `stepPrepare`, then `status` (`retry` or `failed`, else
/// `massmail.bad_params`). Counts the try (`prepareTries`) and keeps `prepareError` (`errorId`
/// outside `^[a-z0-9_.]{1,64}$` becomes `massmail.unknown`); a `retry` under the limit of 3 sets
/// `prepareRetryAfter` to now + 60 s × tries, `failed` or the third try the error state. Answers
/// `{mailing, prepare, task?}`.
pub fn fail_prepare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let (id, view) = open(host, &id)?;
    let status = str_param(params, "status");
    let retry = match status.as_deref() {
        Some("retry") => true,
        Some("failed") => false,
        _ => {
            return Err(bad(
                "status",
                "status is retry or failed",
                "give retry for a try that may work later, failed for one that will not",
            ));
        }
    };
    let a = part(&view, MAILING).cloned().unwrap_or_default();
    if !is_draft(&a) {
        return settle(host, &id, &view, false);
    }
    let given = str_param(params, "errorId").unwrap_or_default();
    let eid = if error_id_ok(&given) {
        given
    } else {
        "massmail.unknown".to_string()
    };
    let description = params
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let p = preparing(&view).cloned().unwrap_or_default();
    let tries = int(&p, "prepareTries").unwrap_or(0) + 1;
    let now = host.now();
    let mut values =
        json!({ "prepareTries": tries, "prepareError": error_text(&eid, description) });
    if retry && tries < MAX_TRIES {
        values["prepareRetryAfter"] = json!(stamp(
            now + chrono::Duration::seconds(RETRY_SECS * tries as i64)
        ));
    } else {
        values["prepareStatus"] = json!("failed");
        values["prepareRetryAfter"] = Value::Null;
    }
    let mut after = view.clone();
    let mut ops = vec![part_op(&id, values, &mut after)];
    if status_of(&a) == "rendering" {
        ops.push(mailing_op(&id, &a, json!({}), &mut after));
    }
    let outcome = commit(host, &id, &view, ops, &mut after)?;
    Ok(answer(host, &id, &after, outcome, false))
}

/// `prepare {id}`: asks for the preparation of a draft, or takes it up again after its error
/// state; for a draft from before the preparation, after a change, after `massmail.changed` at
/// `approve`. Only at a draft (`massmail.not_draft`), by whoever may write the mailing
/// (`rights.denied`), with a list taken in (`listSha256`, else `massmail.no_rows`).
///
/// - The part hangs without error state: `prepareSince` set to now.
/// - The part is in its error state: tries, error and status emptied, `prepareSince` now.
/// - No part: at most 25 rows, all loaded, are checked within the call and written in one order
///   without the part; otherwise, or when that does not work out, the part is attached.
///
/// In every case the task follows in the same order, and `rendering` becomes `draft`. Answers
/// `{mailing, prepare, task?}`.
pub fn prepare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = mailing::load(host, &id, false)?;
    let id = m.id.clone();
    if !is_draft(&m.attrs) {
        return Err(error(
            "massmail.not_draft",
            "only a mailing not yet approved is prepared",
            json!({ "id": id, "status": status_of(&m.attrs), "hint": "create a new mailing" }),
        ));
    }
    if !host.may(&id, &format!("write@{MAILING}"))? {
        return Err(denied(&id));
    }
    if attr_str(&m.attrs, "listSha256").is_none() {
        return Err(error(
            "massmail.no_rows",
            "the mailing has no list yet",
            json!({ "id": id, "hint": "call loadRecipients with the list first" }),
        ));
    }
    let now = host.now();
    // read afresh as the carrier right before the write
    let view = host.get_as_system(&id).map_err(|_| not_a_mailing(&id))?;
    let a = part(&view, MAILING).cloned().unwrap_or_default();
    let mut after = view.clone();
    let mut ops = Vec::new();
    match preparing(&view) {
        Some(p) => {
            let mut v = json!({ "prepareSince": stamp(now) });
            if failed(p) {
                for k in [
                    "prepareStatus",
                    "prepareTries",
                    "prepareRetryAfter",
                    "prepareError",
                ] {
                    v[k] = Value::Null;
                }
            }
            ops.push(part_op(&id, v, &mut after));
            if status_of(&a) == "rendering" {
                ops.push(mailing_op(&id, &a, json!({}), &mut after));
            }
        }
        None => match in_call(host, &id, &a, now)? {
            Some((checks, state)) => {
                ops.extend(checks);
                ops.push(mailing_op(&id, &a, state, &mut after));
            }
            None => {
                ops.push(json!({ "op": "attach", "id": id, "type": PREPARING,
                    "values": { "prepareSince": stamp(now) } }));
                with_values(
                    &mut after,
                    PREPARING,
                    &json!({ "prepareSince": stamp(now) }),
                );
                if status_of(&a) == "rendering" {
                    ops.push(mailing_op(&id, &a, json!({}), &mut after));
                }
            }
        },
    }
    let outcome = commit(host, &id, &view, ops, &mut after)?;
    Ok(answer(host, &id, &after, outcome, false))
}

/// The check of at most 25 loaded rows within the call of `prepare`, in memory: the updates of the
/// rows and the state of the mailing, or `None` when the part is to be attached instead (more
/// rows, rows not loaded, a read that failed, a template that cannot be built, the time budget).
/// A fully checked mailing whose fingerprint did not change writes no row.
fn in_call(
    host: &dyn Host,
    id: &str,
    a: &Map<String, Value>,
    start: chrono::DateTime<chrono::Utc>,
) -> Result<Option<(Vec<Value>, Value)>, String> {
    let Some(rows) = int(a, "rows").filter(|r| (1..=IN_CALL_ROWS).contains(r)) else {
        return Ok(None);
    };
    if int(a, "loaded").unwrap_or(rows) != rows {
        return Ok(None);
    }
    // reads only: an error of any of them leaves the part to the drone
    let work = || -> Result<Option<(Vec<Value>, Value)>, String> {
        let m = mailing::load(host, id, true)?;
        mailing::check_call_values(a.iter().map(|(k, v)| (k.as_str(), v)))?;
        let t = template(&m)?;
        let inp = entry::inputs(host, &m, true)?;
        let fp = fingerprint(&m, &inp, &sender(host, &m, true)?);
        let same = attr_str(a, "renderedHash").as_deref() == Some(fp.as_str());
        if same && checked_of(a) >= rows {
            let n = match int(a, "checkFailed") {
                Some(n) => n,
                None => count_failed(host, id, rows)?,
            };
            return Ok(Some((vec![], json!({ "checkFailed": n }))));
        }
        let all = rows_in(host, id, 0, rows)?;
        let (ops, ok, failed) = mailing::check_rows(host, &m, &t, &inp, &all, start);
        if (ok + failed) as u64 != rows {
            return Ok(None);
        }
        Ok(Some((
            ops,
            json!({ "renderedHash": fp, "checkedSeq": rows, "checkFailed": failed }),
        )))
    };
    Ok(work().unwrap_or(None))
}

/// The largest content `loadRecipients` reads to take the short way.
pub const SHORT_LIST: u64 = 256 << 10;

/// The media type a list is kept with when the call names none.
fn media_of(format: &str) -> &'static str {
    match format {
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "json" => "application/json",
        _ => "text/csv",
    }
}

/// What the short way of `loadRecipients` found, in memory and without a write.
enum Short {
    /// Nothing to keep: a larger content, more rows, a failed read, the time budget.
    None,
    /// A final error of the list.
    Final(Final),
    /// Every row read, checked and built; the mails are built again with the ids of the rows.
    Rows(Box<Ready>),
}

/// A list the short way read, with what its mails are built from.
struct Ready {
    m: Loaded,
    t: i3cm_text::merge::Template,
    inp: entry::Inputs,
    fp: String,
    list: ReadList,
}

/// Whether the time budget of a check is spent since `start`.
fn spent(host: &dyn Host, start: chrono::DateTime<chrono::Utc>) -> bool {
    (host.now() - start).num_milliseconds() >= mailing::RENDER_BUDGET_MS
}

/// The short way of `loadRecipients`: the content read once as the carrier and everything
/// computed in memory, without a write. An error of a read ends it (the caller takes it as
/// [`Short::None`]); so does a list of more than [`IN_CALL_ROWS`] rows and the time budget.
fn short_way(
    host: &dyn Host,
    id: &str,
    sha: &str,
    opts: &ListOptions,
    start: chrono::DateTime<chrono::Utc>,
) -> Result<Short, String> {
    let bytes = host.content_as_system(id)?;
    if sha256_hex(&bytes) != sha {
        return Ok(Short::None);
    }
    let mut m = mailing::load(host, id, true)?;
    // the fingerprint holds the list as it will be kept
    m.attrs.insert("listSha256".into(), json!(sha));
    let list = match read_rows(&m, &bytes, opts)? {
        Ok(l) => l,
        Err(f) => return Ok(Short::Final(f)),
    };
    if list.0.len() as u64 > IN_CALL_ROWS || spent(host, start) {
        return Ok(Short::None);
    }
    mailing::check_call_values(m.attrs.iter().map(|(k, v)| (k.as_str(), v)))?;
    let t = template(&m)?;
    let inp = entry::inputs(host, &m, true)?;
    let fp = fingerprint(&m, &inp, &sender(host, &m, true)?);
    // every mail built once under a stand-in key: a row that cannot be built is a result of the
    // check, a read that fails (an asset of a row) ends the short way
    for r in &list.0 {
        if spent(host, start) {
            return Ok(Short::None);
        }
        if let Err(e) = entry::build(host, &m, &t, &inp, &r.row, "check")
            && !error_id_of(&e).is_some_and(|i| i.starts_with("massmail."))
        {
            return Ok(Short::None);
        }
    }
    if spent(host, start) {
        return Ok(Short::None);
    }
    Ok(Short::Rows(Box::new(Ready {
        m,
        t,
        inp,
        fp,
        list,
    })))
}

/// The part attached with `values`, or, while it hangs, set to them (`null` empties).
fn part_set(id: &str, hangs: bool, values: Value, after: &mut Value) -> Value {
    if hangs {
        return part_op(id, values, after);
    }
    let kept: Map<String, Value> = values
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    with_values(after, PREPARING, &values);
    json!({ "op": "attach", "id": id, "type": PREPARING, "values": kept })
}

/// `loadRecipients {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}`: takes a
/// recipient list in. It does only what is bounded whatever the list holds, and refuses only what
/// the caller can mend: no `upload` (`massmail.bad_params`), no right to write the mailing
/// (`rights.denied`), no draft (`massmail.not_draft`), rows created already
/// (`massmail.already_loaded`). A new list replaces one taken in before, as long as no row is
/// created.
///
/// 1. The upload becomes the mailing's content, in the caller's identity.
/// 2. The mailing is read again as the carrier; its view names `content.size` and
///    `content.sha256`, which is kept as `listSha256`.
/// 3. **Short way, in memory:** a content of at most 256 KiB is read once as the carrier and the
///    list is read and checked; with at most 25 rows every mail is built as well. A larger
///    content is not read. A read that fails, more rows, or more than 2 s end the short way
///    without a trace.
/// 4. As the carrier: `listSha256` and `listOptions` (`format`, `delimiter`, `sheet`, `filename`,
///    `mediaType`), and `rows`, `columns`, `skipped`, `loaded`, `checkedSeq`, `checkFailed`,
///    `renderedHash` emptied. Without the short way the part `massmail:Preparing` is attached
///    (or set back) for the preparation in portions; a final error of the list found on the short
///    way puts it into its error state (`prepareStatus: failed`, `prepareError`). When the short
///    way holds, the rows are created and, at the version this gives, checked: the mails are
///    built again with the ids of the rows, which are part of what is handed over. No part then.
/// 5. The task follows in the same order.
///
/// Answers `{mailing, prepare, task?}` in every case; `progress` tells the rest.
pub fn load_recipients(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let start = host.now();
    let id = id_param(params, "give the id of the mailing")?;
    let Some(handle) = str_param(params, "upload") else {
        return Err(bad(
            "upload",
            "upload is required",
            "upload the list first (POST /v1/uploads) and give its handle; a list taken in is prepared without another call: follow it with progress, ask for it again with prepare",
        ));
    };
    let m = mailing::load(host, &id, false)?;
    let id = m.id.clone();
    if !host.may(&id, &format!("write@{MAILING}"))? {
        return Err(denied(&id));
    }
    if !is_draft(&m.attrs) {
        return Err(error(
            "massmail.not_draft",
            "recipients are loaded only into a draft",
            json!({ "id": id, "status": status_of(&m.attrs), "hint": "create a new mailing" }),
        ));
    }
    if int(&m.attrs, "loaded")
        .or_else(|| int(&m.attrs, "rows"))
        .unwrap_or(0)
        > 0
    {
        return Err(error(
            "massmail.already_loaded",
            "the rows of the mailing are created already",
            json!({ "id": id, "hint": "create a new mailing for another list" }),
        ));
    }
    let filename = str_param(params, "filename").unwrap_or_else(|| "recipients.csv".into());
    let given_media = str_param(params, "mediaType");
    let format = str_param(params, "format")
        .unwrap_or_else(|| recipients::detect_format(&filename, given_media.as_deref()).into());
    let media_type = given_media.unwrap_or_else(|| media_of(&format).into());
    // first write: the list as the mailing's content, in the caller's identity
    let content = vec![
        json!({ "op": "content", "id": id, "mediaType": media_type, "filename": filename, "upload": handle }),
    ];
    let version = version_of(&m.view);
    if version.is_null() {
        host.order(&Value::Array(content))?;
    } else {
        let mut expect = Map::new();
        expect.insert(id.clone(), version);
        host.order(&json!({ "ops": content, "expectVersions": expect }))?;
    }
    // read again as the carrier: the kernel names size and SHA-256 of the content just taken
    let view = host.get_as_system(&id).map_err(|_| not_a_mailing(&id))?;
    let a = part(&view, MAILING).cloned().unwrap_or_default();
    let size = view
        .get("content")
        .and_then(|c| c.get("size"))
        .and_then(Value::as_u64);
    let sha = match view
        .get("content")
        .and_then(|c| c.get("sha256"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(s) => s.to_string(),
        // a kernel that names no SHA-256: the content read once to compute it
        None => sha256_hex(&host.content_as_system(&id)?),
    };
    let mut opts = reading_options(&a);
    opts.format = format;
    opts.delimiter = str_param(params, "delimiter").and_then(|d| d.chars().next());
    opts.sheet = str_param(params, "sheet");
    opts.filename = Some(filename);
    opts.media_type = Some(media_type);
    let taken = json!({
        "format": opts.format, "delimiter": opts.delimiter.map(String::from), "sheet": opts.sheet,
        "filename": opts.filename, "mediaType": opts.media_type,
    })
    .to_string();
    let short = match size {
        Some(s) if s <= SHORT_LIST => {
            short_way(host, &id, &sha, &opts, start).unwrap_or(Short::None)
        }
        _ => Short::None,
    };
    let hangs = preparing(&view).is_some();
    let now = host.now();
    let mut after = view.clone();
    let emptied = json!({
        "listSha256": sha, "listOptions": taken, "rows": null, "columns": null, "skipped": null,
        "loaded": null, "checkedSeq": null, "checkFailed": null, "renderedHash": null,
    });
    let (m, t, inp, fp, list) = match short {
        Short::None => {
            let ops = vec![
                mailing_op(&id, &a, emptied, &mut after),
                part_set(
                    &id,
                    hangs,
                    json!({ "prepareSince": stamp(now), "prepareStatus": null, "prepareTries": null,
                            "prepareRetryAfter": null, "prepareError": null }),
                    &mut after,
                ),
            ];
            let outcome = commit(host, &id, &view, ops, &mut after)?;
            return Ok(answer(host, &id, &after, outcome, false));
        }
        Short::Final(f) => {
            let ops = vec![
                mailing_op(&id, &a, emptied, &mut after),
                part_set(
                    &id,
                    hangs,
                    json!({ "prepareSince": stamp(now), "prepareStatus": "failed", "prepareTries": null,
                            "prepareRetryAfter": null, "prepareError": f.text() }),
                    &mut after,
                ),
            ];
            let outcome = commit(host, &id, &view, ops, &mut after)?;
            return Ok(answer(host, &id, &after, outcome, false));
        }
        Short::Rows(r) => {
            let Ready {
                m,
                t,
                inp,
                fp,
                list,
            } = *r;
            (m, t, inp, fp, list)
        }
    };
    // the short way holds: the rows created with the list's attributes, the part gone ...
    let (rows, skipped, columns) = list;
    let n = rows.len();
    let room = room_of_mailing(host, &m)?;
    let mut ops = row_ops(&id, &room, &rows, 0, n);
    ops.push(mailing_op(
        &id,
        &a,
        json!({ "listSha256": sha, "listOptions": opts.to_json(), "columns": columns, "rows": n,
                "skipped": skipped, "loaded": n, "checkedSeq": 0, "checkFailed": 0,
                "renderedHash": null }),
        &mut after,
    ));
    if hangs {
        ops.push(detach_op(&id, &mut after));
    }
    order_expecting(host, &id, &version_of(&view), ops)?;
    // ... then the rows checked at the version this gave, with their ids, and the task in step
    let view = host.get_as_system(&id).map_err(|_| not_a_mailing(&id))?;
    let a = part(&view, MAILING).cloned().unwrap_or_default();
    let created = rows_in(host, &id, 0, n as u64)?;
    let (mut ops, ok, failed) = mailing::check_rows(host, &m, &t, &inp, &created, host.now());
    let done = (ok + failed) as u64;
    let mut after = view.clone();
    ops.push(mailing_op(
        &id,
        &a,
        json!({ "renderedHash": fp, "checkedSeq": done, "checkFailed": failed }),
        &mut after,
    ));
    // a check cut short by the time budget is left to the preparation in portions
    if done < n as u64 {
        ops.push(part_set(
            &id,
            false,
            json!({ "prepareSince": stamp(host.now()) }),
            &mut after,
        ));
    }
    let outcome = commit(host, &id, &view, ops, &mut after)?;
    Ok(answer(host, &id, &after, outcome, false))
}

/// `checkPreparing` (hook, `hookOnly`, phase `before` of `create`, `update` and `delete` of
/// `massmail:Preparing`): the part of the preparation is the module's. Anyone but the carrier is
/// refused (`massmail.module_only`) when the operation attaches the part (or creates an object
/// with it), writes values under its key, or detaches it. Deleting the whole mailing, which runs
/// the hooks of every type of the object, passes, and so does any other write of the mailing.
pub fn check_preparing(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let op = params.get("op").cloned().unwrap_or(Value::Null);
    let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
    let names = |op: &Value| {
        op.get("type").and_then(Value::as_str) == Some(PREPARING)
            || op
                .get("types")
                .and_then(Value::as_object)
                .is_some_and(|t| t.contains_key(PREPARING))
    };
    let refused = match params.get("on").and_then(Value::as_str) {
        Some("create") => matches!(kind, "attach" | "create") && names(&op),
        Some("update") => names(&op),
        Some("delete") => kind == "detach" && names(&op),
        _ => false,
    };
    if refused {
        return Err(error(
            "massmail.module_only",
            "the preparation of a mailing is written by the module only",
            json!({ "id": params.get("id"), "hint": "ask for it with prepare; the operations drone works through it with stepPrepare" }),
        ));
    }
    Ok(json!({}))
}
