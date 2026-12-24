//! Taking a list in and preparing it: one finished mail per row in the mailbox of the mailing.
//!
//! **Taking in** (`acceptList`): the list becomes an object of its own (`massmail:RecipientList`,
//! in the room of the mailing, with the reading options in `options`), the mailing's `list` points
//! to it, the list it pointed to before is deleted when nothing else points to it, and the module
//! attaches `massmail:Preparing`. Only what the caller can mend is refused (rights, state, form);
//! the content is read by the preparation. A list of at most [`SHORT_ROWS`] rows and
//! [`SHORT_BYTES`] is prepared within the call.
//!
//! **Preparing** (`stepPrepare`, by the operations drone or by hand): every call works one
//! portion of at most [`PORTION_ROWS`] rows (fewer when their mails reach [`PORTION_BYTES`]) and
//! writes, in the same order, the mails, the position reached (`Preparing.done`) and the progress
//! object. Each row becomes a mail of `mail` (`mail:compose` as the carrier, with the finished
//! message as `original`, its recipients as `to`, `cc` and `bcc` (blind copies are never written
//! into the message; `mail` builds the envelope from the three lists and checks To and Cc against
//! the message), `campaign` the mailing's id and `campaignKey` the line, without copy in the sent
//! folder and without archive). The message carries the time of the portion as `Date` and a
//! `Message-ID` of the mailing, the start of the preparation and the line, so a mailing prepared
//! again gets new message ids) with the subtype `massmail:Recipient` (`mailingId`, `line`,
//! `values`: only the columns the mail uses, `partsHash`, `warnings`). A row marked in the skip
//! column, and a row whose mail cannot be built (`error`), get a placeholder mail without
//! recipients and content that is never handed over. The last portion attaches
//! `massmail:Prepared` (`total`, `skippedRows`, `errorRows`, `input`, `fingerprint`) and detaches
//! `Preparing`. The fingerprint of the inputs is taken with the first portion and kept at
//! `Preparing.input`; `Prepared.input` gets that value, so a letterhead, asset or list changed
//! during the preparation makes the prepared mailing "changed" (prepare it again).
//!
//! An error of the list as a whole (it cannot be read, a column is missing, more than
//! [`MAX_ROWS`](crate::mailing::MAX_ROWS) rows, no row) is no failure of the work: the module keeps it at
//! `Preparing.listError`, the author gets the task `fix_list`, and the work answers `more: false`.
//! Any other error is passed on: the drone reports it to the kernel, which counts the attempts.
//!
//! Every call starts from the position written with the last portion; a portion is one order, so
//! it is done completely or not at all, and repeating a call never makes a mail twice. The module
//! opens no transaction over several calls: `tx` stays empty in every answer.

use serde_json::{Map, Value, json};

use crate::entry;
use crate::mailing::{
    self, ListError, ListOptions, ListRow, Loaded, load, order_expecting, progress_ops, version_of,
};
use crate::recipients;
use crate::state::{self, State};
use crate::task;
use crate::*;

/// Rows of one portion of the preparation.
pub const PORTION_ROWS: usize = 25;
/// Bytes of finished mails after which a portion ends (at least one row).
pub const PORTION_BYTES: usize = 8 << 20;
/// A list prepared within `acceptList`: at most this many rows …
pub const SHORT_ROWS: usize = 25;
/// … and this many bytes.
pub const SHORT_BYTES: usize = 256 << 10;

/// A portion's outcome: rows done, whether more are left, and an error of the list.
pub(crate) struct Portion {
    pub done: u64,
    pub total: u64,
    pub more: bool,
    pub list_error: Option<ListError>,
}

fn not_preparing(id: &str) -> String {
    error(
        "massmail.not_preparing",
        "the mailing is not being prepared",
        json!({ "id": id, "hint": "take a list in with acceptList, or ask for a preparation with prepare" }),
    )
}

/// The portions of one run of the drone: it numbers them from 1 (`portion`, which the first call
/// of a run may leave out) and passes `tx` back as the module answered it. The module keeps, at the
/// work type, `portion` (the portions it wrote in all) and `runBase` (that number when the current
/// run started). A call with portion 2 or more whose portion is written already repeats it: its
/// answer was lost, and the module does nothing. A call without portion, or with portion 1, starts
/// a run (after a failure as well); repeating it is harmless, since every call goes on from the
/// position written.
pub(crate) fn run_base(params: &Value, a: &Map<String, Value>) -> u64 {
    match params.get("portion").and_then(Value::as_u64) {
        None | Some(0) | Some(1) => attr_u64(a, "portion"),
        Some(_) => attr_u64(a, "runBase"),
    }
}

/// The number, within the drone's run, of the portion a call applies: 1 for a call that starts a
/// run. The step answers it as `portion`. The module holds no transaction over several calls, so
/// a call without `tx` after a break starts a new run with portion 1, going on from the position
/// written.
pub(crate) fn applied(params: &Value, a: &Map<String, Value>) -> u64 {
    attr_u64(a, "portion") + 1 - run_base(params, a)
}

/// Whether the call repeats a portion already written (see [`run_base`]).
pub(crate) fn repeated(params: &Value, a: &Map<String, Value>) -> bool {
    params
        .get("portion")
        .and_then(Value::as_u64)
        .is_some_and(|p| p >= 2 && attr_u64(a, "runBase") + p <= attr_u64(a, "portion"))
}

/// May the caller do the work of a step on this mailing: the carrier, or whoever may write the
/// work type (`write@<type>`: the profiles of the drones).
pub(crate) fn may_work(host: &dyn Host, id: &str, t: &str) -> Result<bool, String> {
    Ok(host.is_system()? || host.may(id, &format!("write@{t}"))?)
}

/// The columns a mail uses: those of the template, the address columns, the attachment and skip
/// columns. `Recipient.values` keeps only these.
fn used_columns(m: &Loaded) -> Result<Vec<String>, String> {
    let a = &m.attrs;
    let mut cols = mailing::fields(&mailing::template(m)?)?;
    cols.extend(attr_list(a, "toColumns"));
    cols.extend(attr_list(a, "ccColumns"));
    cols.extend(attr_list(a, "bccColumns"));
    cols.extend(attr_str(a, "attachmentColumn"));
    cols.extend(attr_str(a, "skipColumn"));
    cols.sort();
    cols.dedup();
    Ok(cols)
}

/// The domain of an address, for message ids.
fn domain(address: &str) -> &str {
    address.rsplit('@').next().unwrap_or("localhost")
}

/// The result of one row: the subtype to attach, its partsHash, and whether it failed or is
/// skipped.
struct RowDone {
    attach: Value,
    hash: String,
    error: bool,
    skipped: bool,
    bytes: usize,
}

/// One row: the mail at `mail` and the subtype for it.
#[allow(clippy::too_many_arguments)]
fn compose_row(
    host: &dyn Host,
    m: &Loaded,
    t: &i3cm_text::merge::Template,
    inp: &entry::Inputs,
    sender: &str,
    cols: &[String],
    run: &str,
    r: &ListRow,
) -> Result<RowDone, String> {
    let key = r.line.to_string();
    let values: Map<String, Value> = cols
        .iter()
        .filter_map(|c| r.row.get(c).map(|v| (c.clone(), json!(v))))
        .collect();
    let mut rec =
        json!({ "mailingId": m.id, "line": r.line, "values": Value::Object(values).to_string() });
    let mut params = json!({ "mailbox": m.mailbox, "campaign": m.id, "campaignKey": key, "archive": false, "sentCopy": false });
    let (mut failed, mut hash, mut bytes) = (false, String::new(), 0usize);
    if r.skipped {
        rec["skipped"] = json!("column");
    } else {
        match entry::build(host, m, t, inp, &r.row, &key) {
            Ok(e) => {
                let id = format!("massmail.{}.{run}.{}@{}", m.id, r.line, domain(sender));
                match entry::original(&e, m, sender, host.now().timestamp(), &id) {
                    Ok(original) => {
                        bytes = original.len();
                        params["original"] = json!(host.put_upload_as_system(&original)?);
                        // the envelope: To and Cc as in the message, blind copies only here
                        params["to"] = json!(e.to);
                        params["cc"] = json!(e.cc);
                        params["bcc"] = json!(e.bcc);
                        rec["partsHash"] = json!(e.parts_hash);
                        hash = e.parts_hash.clone();
                        if !e.warnings.is_empty() {
                            rec["warnings"] = json!(json!(e.warnings).to_string());
                        }
                    }
                    Err(err) => {
                        failed = true;
                        rec["error"] = json!(row_error(&err));
                    }
                }
            }
            Err(err) => {
                failed = true;
                rec["error"] = json!(row_error(&err));
            }
        }
    }
    let made = host.call_as_system("mail:compose", &params)?;
    let mail = made
        .get("mail")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            error(
                "massmail.bad_answer",
                "mail:compose named no mail",
                json!({ "hint": "update the module mail" }),
            )
        })?;
    Ok(RowDone {
        attach: json!({ "op": "attach", "id": mail, "type": RECIPIENT, "values": rec }),
        hash,
        error: failed,
        skipped: r.skipped,
        bytes,
    })
}

/// The error of a row as kept at `Recipient.error`: `<error_id>: <description>`.
fn row_error(e: &str) -> String {
    let v: Value = serde_json::from_str(e).unwrap_or(Value::Null);
    let id = v["error_id"].as_str().unwrap_or("massmail.render_failed");
    let d = v["description"].as_str().unwrap_or(e);
    line(&format!("{id}: {d}"), 1000)
}

/// One portion of the preparation of a mailing read as the carrier (`view`), written as the
/// carrier at the version read.
pub(crate) fn portion(host: &dyn Host, view: Value, params: &Value) -> Result<Portion, String> {
    let version = version_of(&view);
    let m = mailing::from_view(host, view, true)?;
    let p = part(&m.view, PREPARING).cloned().unwrap_or_default();
    let done = attr_u64(&p, "done") as usize;
    let list = m.list.clone();
    let rows = match &list {
        None => Err(ListError::new(
            "massmail.no_rows",
            "the mailing has no list; take one in",
        )),
        Some(l) => {
            let (bytes, opts) = mailing::read_list(host, l, true)?;
            mailing::list_rows(&m, &bytes, &opts)?
        }
    };
    let rows = match rows {
        Ok(r) => r,
        Err(e) => {
            let mut ops = vec![
                json!({ "op": "update", "id": m.id, "types": { PREPARING: { "listError": e.text() } } }),
            ];
            ops.extend(progress_ops(host, &m, "prepare", 0, 0)?);
            order_expecting(host, &m.id, &version, ops)?;
            task::sync(host, &m.id)?;
            return Ok(Portion {
                done: 0,
                total: 0,
                more: false,
                list_error: Some(e),
            });
        }
    };
    let total = rows.len();
    let t = mailing::template(&m)?;
    let sender = mailing::sender(host, &m, true)?;
    let inp = entry::inputs(host, &m, true)?;
    let cols = used_columns(&m)?;
    // The inputs as they were when the preparation started: a change during it makes the
    // prepared mailing "changed".
    let input = match attr_str(&p, "input").filter(|s| !s.is_empty()) {
        Some(i) => i,
        None => mailing::input_fingerprint(host, &m)?,
    };
    // the preparation's mark in the message ids: a mailing prepared again gets new ones
    let run: String = attr_str(&p, "since")
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let mut ops = Vec::new();
    let (mut errors, mut skipped) = (attr_u64(&p, "errorRows"), attr_u64(&p, "skippedRows"));
    let mut digest = attr_str(&p, "digest").unwrap_or_default();
    let mut bytes = 0usize;
    let mut at = done;
    while at < total && at < done + PORTION_ROWS && (at == done || bytes < PORTION_BYTES) {
        let r = compose_row(host, &m, &t, &inp, &sender, &cols, &run, &rows[at])?;
        ops.push(r.attach);
        errors += u64::from(r.error);
        skipped += u64::from(r.skipped);
        bytes += r.bytes;
        digest = sha256_hex(format!("{digest}|{}|{}", rows[at].line, r.hash).as_bytes());
        at += 1;
    }
    let portion = attr_u64(&p, "portion") + 1;
    let base = run_base(params, &p);
    if at < total {
        ops.push(json!({ "op": "update", "id": m.id, "types": { PREPARING: {
            "done": at, "total": total, "errorRows": errors, "skippedRows": skipped, "digest": digest, "portion": portion, "runBase": base, "tx": "", "input": input } } }));
    } else {
        let fingerprint = sha256_hex(
            json!([input, total, skipped, digest])
                .to_string()
                .as_bytes(),
        );
        ops.push(json!({ "op": "attach", "id": m.id, "type": PREPARED, "values": {
            "at": stamp(host.now()), "total": total, "skippedRows": skipped, "errorRows": errors, "input": input, "fingerprint": fingerprint } }));
        ops.push(json!({ "op": "detach", "id": m.id, "type": PREPARING }));
    }
    ops.extend(progress_ops(host, &m, "prepare", at as u64, total as u64)?);
    order_expecting(host, &m.id, &version, ops)?;
    Ok(Portion {
        done: at as u64,
        total: total as u64,
        more: at < total,
        list_error: None,
    })
}

/// `stepPrepare {id, tx?, portion?}`: the next portion of the preparation, by the operations
/// drone (profile `preparer`) or the carrier. Answers `portion`, the number of the
/// portion applied in the drone's run (1 for a call without `tx` or `portion`). A `portion` the
/// module wrote already answers `repeated: true` and does nothing. Answers `{more, tx: "", progress:
/// {done, total}}`; `more: false` also when there is nothing to do (no `Preparing`, or an error of
/// the list, then with `listError`).
pub fn step_prepare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    if !may_work(host, &id, PREPARING)? {
        return Err(not_preparing(&id));
    }
    let view = host.get_as_system(&id).map_err(|_| not_preparing(&id))?;
    let s = state::state(&view, None);
    if s != State::Preparing {
        return Ok(json!({ "more": false, "tx": "", "state": s.key() }));
    }
    let a = part(&view, PREPARING).cloned().unwrap_or_default();
    if repeated(params, &a) {
        return Ok(
            json!({ "more": true, "tx": "", "repeated": true, "portion": params["portion"],
            "progress": { "done": attr_u64(&a, "done"), "total": attr_u64(&a, "total") } }),
        );
    }
    let n = applied(params, &a);
    let p = portion(host, view, params)?;
    let mut out = json!({ "more": p.more, "tx": "", "portion": n, "progress": { "done": p.done, "total": p.total } });
    if let Some(e) = p.list_error {
        out["listError"] = json!(e.text());
    }
    Ok(out)
}

/// `failPrepare {id, tx?, kind, error: {id, message}}` and `failStep`: the drone reports a portion
/// that failed, while it still holds its lock; it reports the failure to the kernel afterwards.
/// The module opens no transaction over several calls, so there is nothing to roll back: each
/// portion was one order and is either written or not. It counts nothing (the kernel does) and
/// writes no task. Answers `{rolledBack: false}`.
pub fn fail_prepare(_host: &dyn Host, params: &Value) -> Result<Value, String> {
    id_param(params, "give the id of the mailing")?;
    match params.get("kind").and_then(Value::as_str) {
        Some("retry" | "failed") | None => {}
        Some(_) => {
            return Err(bad(
                "kind",
                "kind is retry or failed",
                "give kind retry or failed",
            ));
        }
    }
    Ok(json!({ "rolledBack": false }))
}

fn options_of(
    params: &Value,
    filename: &Option<String>,
    media_type: &Option<String>,
) -> Result<ListOptions, String> {
    let format = match str_param(params, "format") {
        Some(f) if ["csv", "xlsx", "xls", "ods", "json"].contains(&f.as_str()) => f,
        Some(_) => {
            return Err(bad(
                "format",
                "unknown format",
                "csv, xlsx, xls, ods or json; or leave it out",
            ));
        }
        None => recipients::detect_format(
            filename.as_deref().unwrap_or("recipients.csv"),
            media_type.as_deref(),
        )
        .into(),
    };
    let delimiter = match str_param(params, "delimiter") {
        None => None,
        Some(d) if d.chars().count() == 1 => d.chars().next(),
        Some(_) => {
            return Err(bad(
                "delimiter",
                "delimiter is one character",
                "give , ; or a tab",
            ));
        }
    };
    Ok(ListOptions {
        format,
        delimiter,
        sheet: str_param(params, "sheet"),
        filename: filename.clone(),
        media_type: media_type.clone(),
    })
}

/// The values of a new `Preparing`: every attribute named, so that nothing of an earlier part
/// comes back.
pub(crate) fn fresh(host: &dyn Host) -> Value {
    json!({ "since": stamp(host.now()), "done": 0, "total": null, "errorRows": 0, "skippedRows": 0,
        "digest": null, "portion": 0, "runBase": 0, "tx": "", "listError": null, "input": null })
}

/// The errors of the module's own that end the short way without failing `acceptList`: the
/// drone meets them again and reports them. Any other error (of the kernel, of `mail`) is passed
/// on; a refused call fails the whole order anyway.
const OWN_ERRORS: [&str; 4] = [
    "massmail.bad_template",
    "massmail.no_sender",
    "massmail.too_many_parts",
    "massmail.not_readable",
];

/// Run the preparation of a small list within the call, portion by portion.
fn short_way(host: &dyn Host, id: &str) -> Result<bool, String> {
    for n in 0..(SHORT_ROWS / PORTION_ROWS + 2) {
        let view = host.get_as_system(id)?;
        if state::state(&view, None) != State::Preparing {
            // done by the portions before, or not to be worked here at all (a failure of the
            // kernel still hangs on the mailing)
            return Ok(n > 0 && has(&view, PREPARED));
        }
        let p = portion(host, view, &json!({}))?;
        if !p.more {
            return Ok(p.list_error.is_none());
        }
    }
    Ok(false)
}

/// `acceptList {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}` (also
/// `loadRecipients`): takes the list behind the pickup ticket `upload` in for a draft, or for a
/// mailing whose preparation failed. Refuses only what the caller can mend: no `upload`
/// (`massmail.bad_params`), no right (`rights.denied`), another state (`massmail.not_draft`: a
/// prepared mailing is discarded first). Answers `{mailing, list, state, prepared}`; `prepared`
/// tells that a small list was prepared within the call.
pub fn accept_list(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let ticket = str_param(params, "upload")
        .or_else(|| str_param(params, "ticket"))
        .ok_or_else(|| {
            bad(
                "upload",
                "upload is required",
                "upload the list first and give its ticket",
            )
        })?;
    let m = load(host, &id, false)?;
    if !host.may(&m.id, &format!("write@{MAILING}"))? {
        return Err(mailing::denied(&m.id));
    }
    let s = state::state(&m.view, None);
    if !matches!(s, State::Draft | State::PrepareFailed) {
        return Err(error(
            "massmail.not_draft",
            "a list is taken in only for a draft or after a failed preparation",
            json!({ "id": m.id, "state": s.key(), "hint": "discard the prepared mails first (discard with then draft)" }),
        ));
    }
    if s == State::PrepareFailed && mails_made(host, &m.id)? {
        return Err(error(
            "massmail.has_deliveries",
            "mails of the failed preparation are still there",
            json!({ "id": m.id, "hint": "discard them first (discard with then prepare, or then draft before another list)" }),
        ));
    }
    let filename = str_param(params, "filename");
    let media_type = str_param(params, "mediaType");
    let opts = options_of(params, &filename, &media_type)?;
    let bytes = host.upload(&ticket)?;
    let room = mailing::room_of_mailing(host, &m)?;
    let mut ops = vec![
        json!({ "op": "create", "ref": "list", "room": room, "types": { LIST: {
            "name": filename.clone().unwrap_or_else(|| "recipients".into()), "mailingId": m.id, "options": opts.to_json() } } }),
        json!({ "op": "content", "id": "list", "ticket": ticket,
            "mediaType": media_type.clone().unwrap_or_else(|| media_of(&opts.format).into()),
            "filename": filename.clone().unwrap_or_else(|| format!("recipients.{}", opts.format)) }),
    ];
    if m.list.is_some() {
        ops.push(json!({ "op": "unlink", "id": m.id, "end": "list" }));
    }
    ops.push(json!({ "op": "link", "reference": LINK_LIST, "from": m.id, "to": "list" }));
    let made = host.order(&Value::Array(ops))?;
    let list = made
        .get("list")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let now = host.get_as_system(&m.id)?;
    let s = state::state(&now, None);
    // the link of the list attached `Preparing` already (hook `syncTask`)
    if !matches!(s, State::Draft | State::PrepareFailed | State::Preparing) {
        return Err(error(
            "massmail.not_draft",
            "the mailing changed its state while the list was taken in",
            json!({ "id": m.id, "state": s.key(), "hint": "look at the mailing and try again" }),
        ));
    }
    let mut sys = Vec::new();
    if has(&now, PREPARING) {
        sys.push(json!({ "op": "detach", "id": m.id, "type": PREPARING }));
    }
    sys.push(json!({ "op": "attach", "id": m.id, "type": PREPARING, "values": fresh(host) }));
    if let Some(old) = &m.list
        && let Ok(v) = host.get_as_system(old)
        && refs(&v, "mailings").iter().all(|x| *x == m.id)
    {
        sys.push(json!({ "op": "delete", "id": old }));
    }
    order_expecting(host, &m.id, &version_of(&now), sys)?;
    let short = bytes.len() <= SHORT_BYTES && count_lines(&bytes, &opts) <= SHORT_ROWS;
    // an error of the module's own (the template, the sender) leaves the work to the drone, which
    // reports it; the list is taken in all the same
    let prepared = short
        && match short_way(host, &m.id) {
            Ok(done) => done,
            Err(e) if OWN_ERRORS.contains(&error_id_of(&e).as_deref().unwrap_or_default()) => false,
            Err(e) => return Err(e),
        };
    let view = host.get_as_system(&m.id)?;
    Ok(
        json!({ "mailing": m.id, "list": list, "state": state::state(&view, None).key(), "prepared": prepared }),
    )
}

/// A cheap upper bound of the rows of a list for the short way: lines of a CSV, the whole list
/// for any other format (read in full).
fn count_lines(bytes: &[u8], opts: &ListOptions) -> usize {
    if opts.format == "csv" {
        bytes
            .split(|b| *b == b'\n')
            .filter(|l| l.iter().any(|b| !b.is_ascii_whitespace()))
            .count()
            .saturating_sub(1)
    } else {
        recipients::read_table(bytes, &opts.format, opts.delimiter, opts.sheet.as_deref())
            .map_or(usize::MAX, |t| t.rows.len())
    }
}

fn media_of(format: &str) -> &'static str {
    match format {
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xls" => "application/vnd.ms-excel",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "json" => "application/json",
        _ => "text/csv",
    }
}

/// `prepare {id}`: asks for the preparation of a draft with a list again (also after an error of
/// the list). A prepared mailing is prepared anew through `discard` with `then: "prepare"`.
/// Answers `{mailing, state}`.
pub fn prepare(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    if !host.may(&m.id, &format!("write@{MAILING}"))? {
        return Err(mailing::denied(&m.id));
    }
    let s = state::state(&m.view, None);
    if !matches!(s, State::Draft | State::PrepareFailed) || m.list.is_none() {
        return Err(error(
            "massmail.not_draft",
            "only a draft with a list is prepared",
            json!({ "id": m.id, "state": s.key(), "hint": "take a list in; a prepared mailing is prepared anew with discard and then prepare" }),
        ));
    }
    if s == State::PrepareFailed && mails_made(host, &m.id)? {
        return Err(error(
            "massmail.has_deliveries",
            "mails of the failed preparation are still there",
            json!({ "id": m.id, "hint": "discard them first (discard with then prepare, or then draft before another list)" }),
        ));
    }
    let mut ops = Vec::new();
    if has(&m.view, PREPARING) {
        ops.push(json!({ "op": "detach", "id": m.id, "type": PREPARING }));
    }
    ops.push(json!({ "op": "attach", "id": m.id, "type": PREPARING, "values": fresh(host) }));
    order_expecting(host, &m.id, &version_of(&m.view), ops)?;
    Ok(json!({ "mailing": m.id, "state": State::Preparing.key() }))
}

/// Whether mails of a mailing were made already.
fn mails_made(host: &dyn Host, id: &str) -> Result<bool, String> {
    let found = host.query_as_system(
        RECIPIENT,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": 1 }),
    )?;
    Ok(!items(&found).0.is_empty())
}
