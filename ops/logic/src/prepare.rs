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
//! message as `original` (`{ticket, sha256}` of its upload), its recipients as `to`, `cc` and `bcc`
//! (blind copies are never written into the message; `mail` builds the envelope from the three
//! lists and checks From, To and Cc against the mailbox and the message), `campaign` the mailing's
//! id and `key` the line, without copy in the sent folder and without archive). The message
//! carries the time of the portion as `Date` and a `Message-ID` of the mailing, the start of the
//! preparation and the line, so a mailing prepared again gets new message ids) with the subtype
//! `massmail:Recipient` (`mailingId`, `line`, `values`: only the columns the mail uses,
//! `partsHash`, `warnings`). A row marked in the skip column, and a row whose mail cannot be built,
//! become no mail: `mail` stores no mail without an original. The module records them as
//! `massmail:Row` in the room of the mailing (`skipped` with the reason `column`, or `error`).
//! The last portion attaches `massmail:Prepared` (`total`, `skippedRows`, `errorRows`, `input`,
//! `fingerprint`) and detaches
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

/// What one row needs of its mailing: the template, the inputs, the sender, the columns kept, the
/// mark of the preparation in the message ids and the room of the mailing.
pub(crate) struct RowCtx<'a> {
    pub m: &'a Loaded,
    pub t: &'a i3cm_text::merge::Template,
    pub inp: &'a entry::Inputs,
    pub sender: String,
    pub cols: Vec<String>,
    pub run: String,
    pub room: String,
}

impl<'a> RowCtx<'a> {
    /// The context of the rows of a mailing read as the carrier; `run` marks the message ids.
    pub(crate) fn new(
        host: &dyn Host,
        m: &'a Loaded,
        t: &'a i3cm_text::merge::Template,
        inp: &'a entry::Inputs,
        run: String,
    ) -> Result<Self, String> {
        Ok(RowCtx {
            m,
            t,
            inp,
            sender: mailing::sender(host, m, true)?,
            cols: used_columns(m)?,
            run,
            room: mailing::room_of_mailing(host, m)?,
        })
    }

    /// `values` of a row: only the columns the mail uses, as JSON.
    pub(crate) fn values(&self, r: &ListRow) -> String {
        let values: Map<String, Value> = self
            .cols
            .iter()
            .filter_map(|c| r.row.get(c).map(|v| (c.clone(), json!(v))))
            .collect();
        Value::Object(values).to_string()
    }
}

/// The result of one row: the operations that record it (the subtype of its mail, or a
/// `massmail:Row`), its partsHash, and whether it failed or is left out.
pub(crate) struct RowDone {
    pub ops: Vec<Value>,
    pub hash: String,
    pub error: bool,
    /// The error of a row not built, as kept at `Row.error`.
    pub failure: Option<String>,
    pub skipped: bool,
    pub bytes: usize,
    /// The mail this call stored at `mail` (not one taken over): deleted again when the order
    /// that should carry its row fails.
    pub made: Option<String>,
}

/// Deletes the mails a call stored at `mail` whose order then failed, as the carrier and as far as
/// it goes: a call of `mail` stands on its own, the order that should have written the rows did
/// not. What is left is taken over by the next call of the same row, or deleted by `discard`.
pub(crate) fn compensate(host: &dyn Host, made: &[String]) {
    if made.is_empty() {
        return;
    }
    let ops: Vec<Value> = made
        .iter()
        .map(|id| json!({ "op": "delete", "id": id }))
        .collect();
    let _ = host.order_as_system(&Value::Array(ops));
}

/// The operations that create the `massmail:Row` of a row that became no mail, in the room of
/// the mailing and linked to it.
pub(crate) fn row_ops(
    mailing: &str,
    room: &str,
    line: usize,
    values: &str,
    skipped: Option<&str>,
    err: Option<&str>,
) -> Vec<Value> {
    let local = format!("row-{line}");
    let mut a = json!({ "mailingId": mailing, "line": line, "values": values });
    if let Some(s) = skipped {
        a["skipped"] = json!(s);
    }
    if let Some(e) = err {
        a["error"] = json!(e);
    }
    vec![
        json!({ "op": "create", "ref": local, "room": room, "types": { ROW: a } }),
        json!({ "op": "link", "reference": LINK_ROW, "from": local, "to": mailing }),
    ]
}

/// One row: its mail at `mail` (a row that is left out, or cannot be built, gets a
/// `massmail:Row` instead). `skip_column` follows the skip column of the list; `unskip` builds a
/// row the column leaves out.
pub(crate) fn compose_row(
    host: &dyn Host,
    c: &RowCtx<'_>,
    r: &ListRow,
    skip_column: bool,
) -> Result<RowDone, String> {
    let key = r.line.to_string();
    let values = c.values(r);
    let left_out = |skipped: Option<&str>, err: Option<String>| RowDone {
        ops: row_ops(&c.m.id, &c.room, r.line, &values, skipped, err.as_deref()),
        hash: String::new(),
        error: err.is_some(),
        failure: err.clone(),
        skipped: skipped.is_some(),
        bytes: 0,
        made: None,
    };
    if skip_column && r.skipped {
        return Ok(left_out(Some("column"), None));
    }
    let built = entry::build(host, c.m, c.t, c.inp, &r.row, &key).and_then(|e| {
        let id = format!(
            "massmail.{}.{}.{}@{}",
            c.m.id,
            c.run,
            r.line,
            domain(&c.sender)
        );
        entry::original(&e, c.m, &c.sender, host.now().timestamp(), &id).map(|o| (e, o))
    });
    let (e, original) = match built {
        Ok(x) => x,
        Err(err) => return Ok(left_out(None, Some(row_error(&err)))),
    };
    let (mail, done, made) = store(host, c.m, r.line, &e, &original)?;
    let mut rec =
        json!({ "mailingId": c.m.id, "line": r.line, "values": values, "partsHash": e.parts_hash });
    if !e.warnings.is_empty() {
        rec["warnings"] = json!(json!(e.warnings).to_string());
    }
    Ok(RowDone {
        // a mail that carries the row already needs nothing more
        ops: if done {
            Vec::new()
        } else {
            vec![json!({ "op": "attach", "id": mail, "type": RECIPIENT, "values": rec })]
        },
        hash: e.parts_hash,
        error: false,
        failure: None,
        skipped: false,
        bytes: original.len(),
        made: made.then_some(mail),
    })
}

/// Stores the finished message of a row at `mail` (`mail:compose` as the carrier with the
/// message as `original`, `campaign` the mailing and `key` the line, the recipients as `to`, `cc`
/// and `bcc`: blind copies are never written into the message). Answers the id of the mail,
/// whether it carries the row already and whether this call stored it.
///
/// A key `mail` holds already (`existing`) is a mail of this mailing and line that an earlier call
/// stored but whose row was never written: with the same message (but for `Date` and
/// `Message-ID`) it is taken over (adopted) and gets the row now; with another one it is deleted
/// and the row stored again. A mail of the key that carries this row already is done; one that
/// was sent, is frozen or carries anything else is `massmail.key_taken`.
fn store(
    host: &dyn Host,
    m: &Loaded,
    line: usize,
    e: &entry::Entry,
    original: &[u8],
) -> Result<(String, bool, bool), String> {
    let ticket = host.put_upload_as_system(original)?;
    let params = json!({
        "mailbox": m.mailbox,
        "original": { "ticket": ticket, "sha256": sha256_hex(original) },
        "to": e.to, "cc": e.cc, "bcc": e.bcc,
        "campaign": m.id, "key": line.to_string(), "archive": false, "sentCopy": false,
    });
    // a mail of the key whose message is another is deleted and the row stored again, once
    for _ in 0..2 {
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
            })?
            .to_string();
        if made.get("existing").and_then(Value::as_bool) != Some(true) {
            return Ok((mail, false, true));
        }
        match existing(host, m, line, &mail, original)? {
            Existing::Adopt => return Ok((mail, false, false)),
            Existing::Done => return Ok((mail, true, false)),
            Existing::Other => {
                host.order_as_system(&json!([{ "op": "delete", "id": mail }]))?;
            }
        }
    }
    Err(key_taken(m, line, ""))
}

fn key_taken(m: &Loaded, line: usize, mail: &str) -> String {
    error(
        "massmail.key_taken",
        "a mail of this row is stored at mail already for something else",
        json!({ "id": m.id, "line": line, "mail": mail, "hint": "discard the mailing (discard with then prepare) and prepare it again" }),
    )
}

/// What a mail `mail` answers for a key stored before is to the row.
enum Existing {
    /// Stored by an earlier call of this row whose order failed: taken over.
    Adopt,
    /// It carries this row already.
    Done,
    /// Stored for this row but with another message (another build of it): deleted, stored again.
    Other,
}

/// The message of a mail without the headers that differ between two builds of one row (`Date`,
/// `Message-ID`), to compare a mail stored before with the row's message now.
fn message_body(raw: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut out = String::new();
    let mut skip = false;
    for l in head.split("\r\n") {
        if l.starts_with([' ', '\t']) {
            if !skip {
                out.push_str(l);
                out.push_str("\r\n");
            }
            continue;
        }
        let name = l
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        skip = name == "date" || name == "message-id";
        if !skip {
            out.push_str(l);
            out.push_str("\r\n");
        }
    }
    out.push_str("\r\n");
    out.push_str(body);
    out.into_bytes()
}

/// Looks at the mail `mail` answers as stored before for the key of a row (see [`store`]).
fn existing(
    host: &dyn Host,
    m: &Loaded,
    line: usize,
    mail: &str,
    original: &[u8],
) -> Result<Existing, String> {
    let taken = || key_taken(m, line, mail);
    let view = host.get_as_system(mail).map_err(|_| taken())?;
    let a = part(&view, MAIL).cloned().unwrap_or_default();
    // the mail must be one of this mailing's campaign, never given the order to send, not frozen
    let sent = part(&view, SEND_LOG).is_some() || has(&view, SEND_ORDER);
    if attr_str(&a, "campaign").as_deref() != Some(m.id.as_str())
        || sent
        || view.get("frozen").and_then(Value::as_bool) == Some(true)
    {
        return Err(taken());
    }
    match part(&view, RECIPIENT) {
        None => {
            // the same message but for the headers every build sets anew
            let stored = host.content_as_system(mail).map_err(|_| taken())?;
            if message_body(&stored) == message_body(original) {
                Ok(Existing::Adopt)
            } else {
                Ok(Existing::Other)
            }
        }
        Some(r)
            if attr_str(r, "mailingId").as_deref() == Some(m.id.as_str())
                && attr_u64(r, "line") == line as u64 =>
        {
            Ok(Existing::Done)
        }
        Some(_) => Err(taken()),
    }
}

/// The error of a row as kept at `Row.error`: `<error_id>: <description>`.
pub(crate) fn row_error(e: &str) -> String {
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
    let inp = entry::inputs(host, &m, true)?;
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
    let c = RowCtx::new(host, &m, &t, &inp, run)?;
    let mut ops = Vec::new();
    let (mut errors, mut skipped) = (attr_u64(&p, "errorRows"), attr_u64(&p, "skippedRows"));
    let mut digest = attr_str(&p, "digest").unwrap_or_default();
    let mut bytes = 0usize;
    let mut at = done;
    let mut made = Vec::new();
    while at < total && at < done + PORTION_ROWS && (at == done || bytes < PORTION_BYTES) {
        let r = match compose_row(host, &c, &rows[at], true) {
            Ok(r) => r,
            Err(e) => {
                compensate(host, &made);
                return Err(e);
            }
        };
        made.extend(r.made);
        ops.extend(r.ops);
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
    let written = progress_ops(host, &m, "prepare", at as u64, total as u64).and_then(|p| {
        ops.extend(p);
        order_expecting(host, &m.id, &version, ops)
    });
    if let Err(e) = written {
        compensate(host, &made);
        return Err(e);
    }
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

/// The operations that start a preparation: a fresh `Preparing`, and the module's carrier named
/// as the mailing's `dispatcher` (`mail` stores the mails of a campaign only for the account the
/// mailing names).
pub(crate) fn start_ops(host: &dyn Host, id: &str) -> Result<Vec<Value>, String> {
    Ok(vec![
        json!({ "op": "attach", "id": id, "type": PREPARING, "values": fresh(host) }),
        json!({ "op": "update", "id": id, "types": { MAILING: { "dispatcher": host.carrier()? } } }),
    ])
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
    sys.extend(start_ops(host, &m.id)?);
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
    ops.extend(start_ops(host, &m.id)?);
    order_expecting(host, &m.id, &version_of(&m.view), ops)?;
    Ok(json!({ "mailing": m.id, "state": State::Preparing.key() }))
}

/// Whether mails (or rows without a mail) of a mailing were made already.
fn mails_made(host: &dyn Host, id: &str) -> Result<bool, String> {
    mailing::rows_made(host, id)
}
