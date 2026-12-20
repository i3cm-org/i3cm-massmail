//! Mailings: template, recipients, preview, checking the mails in batches, approval, cancelling,
//! progress.

use i3cm_text::compose::normalize_name;
use i3cm_text::merge::{Format, Images, Letterhead, Template};
use serde_json::{Map, Value, json};

use crate::entry::{self, Inputs};
use crate::recipients::{self, Row};
use crate::*;

/// Rows of one mailing.
pub const MAX_ROWS: usize = 2000;
/// Rows one `loadRecipients` creates.
pub const LOAD_BATCH: usize = 40;
/// Rows one `renderBatch` checks: default and limit.
pub const RENDER_BATCH: usize = 25;
/// Rows one `renderBatch` sets back to `pending` after a change.
pub const RESET_BATCH: usize = 50;
/// Milliseconds after the start of a `renderBatch` from which it checks no further row.
pub const RENDER_BUDGET_MS: i64 = 2000;
/// Size limit of one mail in KiB (after the size rule of `mail`): default and maximum.
pub const DEFAULT_MAX_KB: u64 = 2048;
pub const MAX_KB: u64 = 2048;
/// The recipient list module code may read (the kernel's limit for contents is 16 MiB).
pub const MAX_LIST: usize = 16 << 20;
/// Characters of `fromName`, as `mail` keeps one line.
pub const MAX_FROM_NAME: usize = 2000;

/// Attributes of `massmail:Mailing` that `createMailing` takes, with their kind.
const TEMPLATE_ATTRS: &[(&str, &str)] = &[
    ("name", "str"),
    ("subject", "str"),
    ("body", "str"),
    ("format", "str"),
    ("text", "str"),
    ("preheader", "str"),
    ("placeholders", "bool"),
    ("images", "str"),
    ("parts", "str"),
    ("textWidth", "int"),
    ("fromName", "str"),
    ("replyTo", "list"),
    ("to", "list"),
    ("cc", "list"),
    ("bcc", "list"),
    ("toColumns", "list"),
    ("ccColumns", "list"),
    ("bccColumns", "list"),
    ("skipColumn", "str"),
    ("attachmentColumn", "str"),
    ("sesConfigurationSet", "str"),
    ("redirectTo", "str"),
    ("maxMailSizeKb", "int"),
    ("fourEyes", "bool"),
];

pub(crate) fn not_a_mailing(id: &str) -> String {
    error(
        "massmail.not_a_mailing",
        "the object is not a mailing you can read",
        json!({ "id": id, "hint": "give the id of a massmail:Mailing" }),
    )
}

pub(crate) fn denied(id: &str) -> String {
    error(
        "rights.denied",
        "you may not change this mailing",
        json!({ "id": id, "hint": "ask its author" }),
    )
}

/// A mailing as read for rendering.
pub(crate) struct Loaded {
    pub id: String,
    pub view: Value,
    pub attrs: Map<String, Value>,
    pub mailbox: String,
    pub letterhead: Option<(String, Map<String, Value>)>,
}

pub(crate) fn load(host: &dyn Host, id: &str, system: bool) -> Result<Loaded, String> {
    let view = if system {
        host.get_as_system(id)
    } else {
        host.get(id)
    }
    .map_err(|_| not_a_mailing(id))?;
    let attrs = part(&view, MAILING)
        .cloned()
        .ok_or_else(|| not_a_mailing(id))?;
    let mailbox = match refs(&view, "mailbox").into_iter().next() {
        Some(mb) => mb,
        // the kernel hides a reference whose other end the reader may not read: the carrier
        // reads every mailbox, so a mailbox it sees is one the caller may not read
        None if !system
            && host
                .get_as_system(id)
                .is_ok_and(|v| !refs(&v, "mailbox").is_empty()) =>
        {
            return Err(error(
                "massmail.not_readable",
                "you cannot read the mailbox of the mailing",
                json!({ "id": id, "hint": "ask for read on the mailbox (mail:mailboxUser)" }),
            ));
        }
        None => {
            return Err(error(
                "massmail.no_sender",
                "the mailing has no mailbox to send from",
                json!({ "id": id, "hint": "link the mailing to a mail:Mailbox (mailbox)" }),
            ));
        }
    };
    let letterhead = match refs(&view, "letterhead").into_iter().next() {
        None => None,
        Some(l) => {
            let v = if system {
                host.get_as_system(&l)
            } else {
                host.get(&l)
            }
            .map_err(|_| {
                error(
                    "massmail.not_readable",
                    "the letterhead cannot be read",
                    json!({ "id": l, "hint": "give a letterhead you can read" }),
                )
            })?;
            let a = part(&v, LETTERHEAD).cloned().ok_or_else(|| {
                error(
                    "massmail.not_readable",
                    "the letterhead is not a massmail:Letterhead",
                    json!({ "id": l, "hint": "link a massmail:Letterhead" }),
                )
            })?;
            Some((l, a))
        }
    };
    // the id as the kernel writes it: every filter and stored `mailingId` uses this form
    let id = view
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(id)
        .to_string();
    Ok(Loaded {
        id,
        view,
        attrs,
        mailbox,
        letterhead,
    })
}

pub(crate) fn status_of(attrs: &Map<String, Value>) -> String {
    attr_str(attrs, "status").unwrap_or_else(|| "draft".into())
}

/// The version of an object as read, for `expectVersions`.
pub(crate) fn version_of(view: &Value) -> Value {
    view.get("_version").cloned().unwrap_or(Value::Null)
}

/// An order of the carrier that applies only if the mailing is still at the version read.
pub(crate) fn order_expecting(
    host: &dyn Host,
    id: &str,
    version: &Value,
    ops: Vec<Value>,
) -> Result<Value, String> {
    if version.is_null() {
        host.order_as_system(&Value::Array(ops))
    } else {
        host.order_as_system(&json!({ "ops": ops, "expectVersions": { id: version } }))
    }
}

/// The template of a mailing.
pub(crate) fn template(m: &Loaded) -> Result<Template, String> {
    let a = &m.attrs;
    let bad_t = |e: String| {
        error(
            "massmail.bad_template",
            &e,
            json!({ "id": m.id, "hint": "fix the template (MiniJinja: {{ Column }})" }),
        )
    };
    let format = match attr_str(a, "format").as_deref().unwrap_or("md") {
        "md" => Format::Md,
        "html" => Format::Html,
        "txt" => Format::Txt,
        f => return Err(bad_t(format!("unknown format `{f}`; use md, html or txt"))),
    };
    let mut t = Template::new(
        format,
        &attr_str(a, "body").unwrap_or_default(),
        &attr_str(a, "subject").unwrap_or_default(),
    );
    t.body.text = attr_str(a, "text");
    t.body.placeholders = a
        .get("placeholders")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    t.body.preheader = attr_str(a, "preheader");
    t.body.images = match attr_str(a, "images").as_deref() {
        Some("link") => Images::Link,
        _ => Images::Embed,
    };
    t.body.text_only = attr_str(a, "parts").as_deref() == Some("text");
    if let Some(w) = a.get("textWidth").and_then(Value::as_u64) {
        t.body.text_width = (w as usize).clamp(20, 998);
    }
    if let Some((_, l)) = &m.letterhead {
        let html = attr_str(l, "html").unwrap_or_default();
        t.body.letterhead = Some(
            Letterhead::new(&html, attr_str(l, "txt").as_deref()).map_err(|e| bad_t(e.message))?,
        );
    }
    Ok(t)
}

pub(crate) fn fields(t: &Template) -> Result<Vec<String>, String> {
    t.fields().map_err(|e| {
        error(
            "massmail.bad_template",
            &e.message,
            json!({ "hint": "fix the template (MiniJinja: {{ Column }})" }),
        )
    })
}

/// The sender address of the mailbox as the module `mail` determines it: the first value that
/// is set of `sendFrom`, `smtpAccount` and `account`, if it is an address.
pub(crate) fn sender(host: &dyn Host, m: &Loaded, system: bool) -> Result<String, String> {
    let v = if system { host.get_as_system(&m.mailbox) } else { host.get(&m.mailbox) }.map_err(|_| {
        error("massmail.no_sender", "the mailbox cannot be read", json!({ "id": m.mailbox, "hint": "the caller needs read on the mailbox (profile mail:mailboxUser)" }))
    })?;
    let a = part(&v, MAILBOX).ok_or_else(|| {
        error(
            "massmail.no_sender",
            "the mailbox is not a mail:Mailbox",
            json!({ "id": m.mailbox, "hint": "link a mail:Mailbox" }),
        )
    })?;
    let address = attr_str(a, "sendFrom")
        .or_else(|| attr_str(a, "smtpAccount"))
        .or_else(|| attr_str(a, "account"))
        .unwrap_or_default();
    if !recipients::address_ok(&address) {
        return Err(error(
            "massmail.no_sender",
            "the mailbox has no sender address",
            json!({ "id": m.mailbox, "hint": "set sendFrom, smtpAccount or account of the mailbox to an address" }),
        ));
    }
    Ok(address)
}

/// The fingerprint of everything the mails are built from: template attributes, mailbox and its
/// sender address, letterhead, list and assets, as canonical JSON. `approve` refuses when it
/// changed since the mails were checked, and the next `renderBatch` starts over.
pub(crate) fn fingerprint(m: &Loaded, inp: &Inputs, sender: &str) -> String {
    let template: Map<String, Value> = TEMPLATE_ATTRS
        .iter()
        .filter(|(k, _)| !matches!(*k, "name" | "fourEyes"))
        .map(|(k, _)| {
            (
                (*k).to_string(),
                m.attrs.get(*k).cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    let letterhead = m
        .letterhead
        .as_ref()
        .map(|(l, a)| json!([l, a.get("html"), a.get("txt")]));
    sha256_hex(
        json!([
            template,
            m.mailbox,
            sender,
            letterhead,
            m.attrs.get("listSha256"),
            inp.keys
        ])
        .to_string()
        .as_bytes(),
    )
}

fn put_template_attrs(params: &Value, out: &mut Map<String, Value>) -> Result<(), String> {
    for (k, kind) in TEMPLATE_ATTRS {
        let Some(v) = params.get(*k) else { continue };
        if v.is_null() {
            continue;
        }
        let ok = match *kind {
            "str" => v.is_string(),
            "bool" => v.is_boolean(),
            "int" => v.is_u64(),
            _ => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        };
        if !ok {
            let what = match *kind {
                "str" => "a string",
                "bool" => "true or false",
                "int" => "a whole number",
                _ => "a list of strings",
            };
            return Err(bad(
                k,
                &format!("{k} has the wrong kind of value"),
                &format!("give {k} as {what}"),
            ));
        }
        out.insert((*k).to_string(), v.clone());
    }
    Ok(())
}

/// `createMailing {name, mailbox, subject, body, letterhead?, room?, …template attributes}`:
/// a mailing in state `draft`, in the caller's identity (needs create on `massmail:Mailing`).
pub fn create_mailing(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for k in ["name", "subject", "mailbox"] {
        if str_param(params, k).is_none() {
            return Err(bad(
                k,
                &format!("{k} is required"),
                "give name, subject, body and the id of the mailbox to send from",
            ));
        }
    }
    if params.get("body").and_then(Value::as_str).is_none() {
        return Err(bad(
            "body",
            "body is required",
            "give the text of the mail (Markdown by default)",
        ));
    }
    if params.get("onBehalfOf").is_some_and(|v| !v.is_null()) {
        return Err(bad(
            "onBehalfOf",
            "onBehalfOf is not supported",
            "leave it out: the module mail writes the Sender header itself",
        ));
    }
    let mut a = Map::new();
    put_template_attrs(params, &mut a)?;
    check_call_values(a.iter().map(|(k, v)| (k.as_str(), v)))?;
    if let Some(kb) = a.get("maxMailSizeKb").and_then(Value::as_u64)
        && !(1..=MAX_KB).contains(&kb)
    {
        return Err(bad(
            "maxMailSizeKb",
            "maxMailSizeKb is out of range",
            "from 1 to 2048 (2 MiB, the limit of one mail handed to the module mail)",
        ));
    }
    if attr_list(&a, "toColumns").is_empty() && attr_list(&a, "to").is_empty() {
        return Err(bad(
            "toColumns",
            "no To address",
            "name the address column of the list in toColumns",
        ));
    }
    a.insert("status".into(), json!("draft"));
    a.insert("createdBy".into(), json!(host.me()));
    let mailbox = str_param(params, "mailbox").unwrap_or_default();
    let letterhead = str_param(params, "letterhead");
    let room = match str_param(params, "room") {
        Some(r) => r,
        None => host
            .rooms()?
            .get(ROOM)
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| {
                error(
                    "massmail.bad_params",
                    "the module room is missing",
                    json!({ "hint": "give room (the id of a room)" }),
                )
            })?,
    };
    // check the template, the sender and the letterhead before storing anything
    let probe = Loaded {
        id: "new".into(),
        view: Value::Null,
        attrs: a.clone(),
        mailbox: mailbox.clone(),
        letterhead: match &letterhead {
            None => None,
            Some(l) => {
                let v = host.get(l).map_err(|_| {
                    error(
                        "massmail.not_readable",
                        "the letterhead cannot be read",
                        json!({ "id": l, "hint": "give a letterhead you can read" }),
                    )
                })?;
                Some((
                    l.clone(),
                    part(&v, LETTERHEAD).cloned().ok_or_else(|| {
                        error(
                            "massmail.not_readable",
                            "not a massmail:Letterhead",
                            json!({ "id": l, "hint": "give a massmail:Letterhead" }),
                        )
                    })?,
                ))
            }
        },
    };
    let fields = fields(&template(&probe)?)?;
    sender(host, &probe, false)?;
    let mut ops = vec![
        json!({ "op": "create", "ref": "m", "room": room, "types": { MAILING: a } }),
        json!({ "op": "link", "reference": "massmail:Mailing.mailbox", "from": "m", "to": mailbox }),
    ];
    if let Some(l) = &letterhead {
        ops.push(json!({ "op": "link", "reference": "massmail:Mailing.letterhead", "from": "m", "to": l }));
    }
    let r = host.order(&Value::Array(ops))?;
    Ok(json!({ "mailing": r.get("m").cloned().unwrap_or(Value::Null), "fields": fields }))
}

/// The reading options of a list and the inputs of the mailing that decide which rows it gives
/// and in which order, as the first `loadRecipients` found them (`listOptions`). Every following
/// call reads the list with these, not with the mailing's current values, so that the rows and
/// their numbers stay the same; the hook `checkMailing` keeps the columns fixed while loading.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ListOptions {
    pub format: String,
    pub delimiter: Option<char>,
    pub sheet: Option<String>,
    pub to_columns: Vec<String>,
    pub cc_columns: Vec<String>,
    pub bcc_columns: Vec<String>,
    pub skip_column: Option<String>,
    pub attachment_column: Option<String>,
    /// The file name and media type the list was taken in with.
    pub filename: Option<String>,
    pub media_type: Option<String>,
}

impl ListOptions {
    pub(crate) fn to_json(&self) -> String {
        json!({
            "format": self.format,
            "delimiter": self.delimiter.map(String::from),
            "sheet": self.sheet,
            "toColumns": self.to_columns,
            "ccColumns": self.cc_columns,
            "bccColumns": self.bcc_columns,
            "skipColumn": self.skip_column,
            "attachmentColumn": self.attachment_column,
            "filename": self.filename,
            "mediaType": self.media_type,
        })
        .to_string()
    }

    pub(crate) fn from_json(s: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(s).ok()?;
        let o = v.as_object()?;
        Some(ListOptions {
            format: attr_str(o, "format")?,
            delimiter: attr_str(o, "delimiter").and_then(|d| d.chars().next()),
            sheet: attr_str(o, "sheet"),
            to_columns: attr_list(o, "toColumns"),
            cc_columns: attr_list(o, "ccColumns"),
            bcc_columns: attr_list(o, "bccColumns"),
            skip_column: attr_str(o, "skipColumn"),
            attachment_column: attr_str(o, "attachmentColumn"),
            filename: attr_str(o, "filename"),
            media_type: attr_str(o, "mediaType"),
        })
    }
}

/// Attributes of a mailing that decide which rows a list gives and in which order; they cannot
/// change while the list is being loaded (`massmail.loading`).
const LIST_INPUTS: &[&str] = &[
    "toColumns",
    "ccColumns",
    "bccColumns",
    "skipColumn",
    "attachmentColumn",
];

/// One row of a list as it is stored: its line, its values (sanitized) and the normalized name of
/// the file it names in the attachment column.
pub(crate) struct ListRow {
    pub line: usize,
    pub row: Row,
    pub file: Option<String>,
}

/// The rows of a list in the order of `seq`: rows marked in the skip column left out, values
/// sanitized, then ordered by the file they name (rows without a file first, then by its
/// normalized name) and within that by line. With `fixed` (the first call) the addresses of every
/// row are checked as well; an error names the lines.
pub(crate) fn list_rows(
    table: &recipients::Table,
    opts: &ListOptions,
    fixed: Option<&Map<String, Value>>,
) -> Result<(Vec<ListRow>, u64), String> {
    let mut rows = Vec::new();
    let mut skipped = 0u64;
    let mut bad_rows = Vec::new();
    for (line, row) in &table.rows {
        if let Some(c) = &opts.skip_column
            && row.get(c).is_some_and(|v| recipients::is_skip_value(v))
        {
            skipped += 1;
            continue;
        }
        let row = recipients::sanitize(row);
        if let Some(a) = fixed {
            let check = (|| -> Result<(), String> {
                let to = recipients::addresses(&row, &opts.to_columns, &attr_list(a, "to"), "to")?;
                recipients::addresses(&row, &opts.cc_columns, &attr_list(a, "cc"), "cc")?;
                recipients::addresses(&row, &opts.bcc_columns, &attr_list(a, "bcc"), "bcc")?;
                if to.is_empty() {
                    return Err("no To address".into());
                }
                Ok(())
            })();
            if let Err(e) = check {
                bad_rows.push(format!("line {line}: {e}"));
                continue;
            }
        }
        let file = opts
            .attachment_column
            .as_ref()
            .and_then(|c| row.get(c))
            .filter(|v| !v.is_empty())
            .map(|v| normalize_name(v));
        rows.push(ListRow {
            line: *line,
            row,
            file,
        });
    }
    if !bad_rows.is_empty() {
        let n = bad_rows.len();
        bad_rows.truncate(20);
        return Err(error(
            "massmail.bad_rows",
            &format!("{n} line(s) cannot be used"),
            json!({ "lines": bad_rows, "hint": "fix these lines, or mark them in the skip column" }),
        ));
    }
    rows.sort_by(|a, b| a.file.cmp(&b.file).then(a.line.cmp(&b.line)));
    Ok((rows, skipped))
}

fn bad_list(e: String) -> String {
    error(
        "massmail.bad_list",
        &e,
        json!({ "hint": "fix the list: the header in the first line, one recipient per line" }),
    )
}

/// `loadRecipients {id, upload?, filename?, mediaType?, format?, delimiter?, sheet?}`: loads the
/// recipient list of a mailing in portions of at most 40 rows per call; call it until `left` is 0.
///
/// - The first call (with `upload`) reads the whole list, checks its columns against the template
///   and the addresses of every row (at most 2000 rows), stores it as the mailing's content (in
///   the caller's identity), keeps the reading options and the column settings in `listOptions`
///   and creates the first rows (`massmail:Delivery`, `pending`) as the carrier.
/// - Every following call (without `upload`) reads the list from the mailing's content, checks
///   it against `listSha256` (`massmail.changed`), prepares it with `listOptions` and creates the
///   next rows.
///
/// Rows are numbered by `seq` (1 to `rows`) in this order: rows that name no file first, then by
/// the file they name, within that by line. Only for a mailing in `draft`; the caller needs write
/// on the mailing. A second list is `massmail.already_loaded`.
pub fn load_recipients(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    if status_of(&m.attrs) != "draft" {
        return Err(error(
            "massmail.not_draft",
            "recipients are loaded only into a draft",
            json!({ "id": id, "status": status_of(&m.attrs), "hint": "create a new mailing" }),
        ));
    }
    if !host.may(&id, "write@massmail:Mailing")? {
        return Err(denied(&id));
    }
    let has_list = m.attrs.get("rows").and_then(Value::as_u64).is_some()
        || attr_str(&m.attrs, "listSha256").is_some();
    match str_param(params, "upload") {
        Some(_) if has_list => Err(error(
            "massmail.already_loaded",
            "the mailing has its recipients already",
            json!({ "id": id, "hint": "call loadRecipients without upload to load the rest; create a new mailing for another list" }),
        )),
        Some(handle) => load_first(host, params, &m, &handle),
        None if has_list => load_next(host, &m),
        None => Err(bad(
            "upload",
            "upload is required",
            "upload the list first (POST /v1/uploads) and give its handle",
        )),
    }
}

/// The answer of `loadRecipients`.
fn loaded_answer(
    id: &str,
    rows: u64,
    loaded: u64,
    skipped: u64,
    columns: &Value,
    fields: &[String],
) -> Value {
    json!({
        "mailing": id, "rows": rows, "loaded": loaded, "left": rows - loaded,
        "skipped": skipped, "columns": columns, "fields": fields,
    })
}

/// The fields of the template for the answer of a following call; a template being edited does
/// not stop the loading (`renderBatch` reports it).
fn fields_or_none(m: &Loaded) -> Vec<String> {
    template(m).and_then(|t| fields(&t)).unwrap_or_default()
}

/// The create and link operations of the rows `from..to` (0-based) of `rows`, numbered by `seq`.
pub(crate) fn row_ops(
    id: &str,
    room: &str,
    rows: &[ListRow],
    from: usize,
    to: usize,
) -> Vec<Value> {
    let mut ops = Vec::with_capacity((to - from) * 2 + 1);
    for (i, r) in rows.iter().enumerate().take(to).skip(from) {
        let name = format!("d{i}");
        let values: Map<String, Value> = r
            .row
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        ops.push(json!({ "op": "create", "ref": name, "room": room, "types": { DELIVERY: {
            "mailingId": id, "line": r.line, "seq": i + 1, "values": Value::Object(values).to_string(), "status": "pending" } } }));
        ops.push(json!({ "op": "link", "reference": LINK_DELIVERY, "from": name, "to": id }));
    }
    ops
}

/// The room the module creates the rows and the approval of a mailing in: the room of the mailing
/// when the view names one, else the module room. The kernel names only rooms the reader may read
/// (read on `base:Room` there, or an assignment lying in the room), which the profiles of the
/// module do not give; rows and approvals are parts of the mailing and take its rights anyway.
pub(crate) fn room_of_mailing(host: &dyn Host, m: &Loaded) -> Result<String, String> {
    if let Some(r) = room_of(&m.view) {
        return Ok(r);
    }
    host.rooms()?
        .get(ROOM)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "massmail.bad_params",
                "the room of the mailing is unknown",
                json!({ "id": m.id, "hint": "activate the module in the tenant: its room massmail is missing" }),
            )
        })
}

/// The first call of `loadRecipients`: the whole list is read and checked, stored, and its first
/// rows are created.
fn load_first(host: &dyn Host, params: &Value, m: &Loaded, handle: &str) -> Result<Value, String> {
    let id = &m.id;
    let bytes = host.upload(handle)?;
    if bytes.len() > MAX_LIST {
        return Err(error(
            "massmail.too_many_rows",
            "the list is larger than 16 MiB",
            json!({ "hint": "split the list into several mailings" }),
        ));
    }
    let filename = str_param(params, "filename").unwrap_or_else(|| "recipients.csv".into());
    let media = str_param(params, "mediaType");
    let a = &m.attrs;
    let opts = ListOptions {
        format: str_param(params, "format")
            .unwrap_or_else(|| recipients::detect_format(&filename, media.as_deref()).into()),
        delimiter: str_param(params, "delimiter").and_then(|d| d.chars().next()),
        sheet: str_param(params, "sheet"),
        to_columns: attr_list(a, "toColumns"),
        cc_columns: attr_list(a, "ccColumns"),
        bcc_columns: attr_list(a, "bccColumns"),
        skip_column: attr_str(a, "skipColumn"),
        attachment_column: attr_str(a, "attachmentColumn"),
        filename: Some(filename.clone()),
        media_type: media.clone(),
    };
    let table = recipients::read_table(&bytes, &opts.format, opts.delimiter, opts.sheet.as_deref())
        .map_err(bad_list)?;
    let fields = fields(&template(m)?)?;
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
        return Err(error(
            "massmail.missing_columns",
            &format!("the list lacks the column(s) {}", missing.join(", ")),
            json!({ "columns": missing, "hint": "add these columns to the list, or change the template and the column settings" }),
        ));
    }
    let (rows, skipped) = list_rows(&table, &opts, Some(a))?;
    if rows.is_empty() {
        return Err(error(
            "massmail.no_rows",
            "the list has no recipient",
            json!({ "skipped": skipped, "hint": "check the list and the skip column" }),
        ));
    }
    if rows.len() > MAX_ROWS {
        return Err(error(
            "massmail.too_many_rows",
            &format!("{} recipients, at most {MAX_ROWS} per mailing", rows.len()),
            json!({ "limit": MAX_ROWS, "hint": "split the list into several mailings" }),
        ));
    }
    let room = room_of_mailing(host, m)?;
    let count = rows.len() as u64;
    let media_type = media.unwrap_or_else(|| {
        match opts.format.as_str() {
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "ods" => "application/vnd.oasis.opendocument.spreadsheet",
            "json" => "application/json",
            _ => "text/csv",
        }
        .into()
    });
    // first write: the list as the mailing's content, in the caller's identity
    let content = vec![
        json!({ "op": "content", "id": id, "mediaType": media_type, "filename": filename, "upload": handle }),
    ];
    let version = version_of(&m.view);
    if version.is_null() {
        host.order(&Value::Array(content))?;
    } else {
        host.order(&json!({ "ops": content, "expectVersions": { id: version } }))?;
    }
    // second write, as the carrier: the first rows and the attributes, at the version the
    // content gave the mailing
    let version = version_of(&host.get(id).map_err(|_| not_a_mailing(id))?);
    let n = rows.len().min(LOAD_BATCH);
    let mut ops = row_ops(id, &room, &rows, 0, n);
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: {
        "columns": table.columns, "rows": count, "skipped": skipped, "listSha256": sha256_hex(&bytes),
        "listOptions": opts.to_json(), "loaded": n, "status": "draft" } } }));
    order_expecting(host, id, &version, ops)?;
    Ok(loaded_answer(
        id,
        count,
        n as u64,
        skipped,
        &json!(table.columns),
        &fields,
    ))
}

/// A following call of `loadRecipients`: the next rows from the stored list.
fn load_next(host: &dyn Host, m: &Loaded) -> Result<Value, String> {
    let id = &m.id;
    let a = &m.attrs;
    let total = a.get("rows").and_then(Value::as_u64).unwrap_or(0);
    // a mailing loaded in one call (before loading in portions) has no `loaded`: it is complete
    let done = a.get("loaded").and_then(Value::as_u64).unwrap_or(total);
    let skipped = a.get("skipped").and_then(Value::as_u64).unwrap_or(0);
    let columns = a.get("columns").cloned().unwrap_or(Value::Null);
    if done >= total {
        return Ok(loaded_answer(
            id,
            total,
            total,
            skipped,
            &columns,
            &fields_or_none(m),
        ));
    }
    let changed = |what: &str| {
        error(
            "massmail.changed",
            what,
            json!({ "id": id, "hint": "create a new mailing and load the list again" }),
        )
    };
    let opts = attr_str(a, "listOptions")
        .and_then(|s| ListOptions::from_json(&s))
        .ok_or_else(|| changed("the reading options of the list are missing"))?;
    let bytes = host.content(id)?;
    if attr_str(a, "listSha256").as_deref() != Some(sha256_hex(&bytes).as_str()) {
        return Err(changed(
            "the list of the mailing changed while it was being loaded",
        ));
    }
    let table = recipients::read_table(&bytes, &opts.format, opts.delimiter, opts.sheet.as_deref())
        .map_err(bad_list)?;
    let (rows, _) = list_rows(&table, &opts, None)?;
    if rows.len() as u64 != total {
        return Err(changed(
            "the list gives another number of rows than when it was first read",
        ));
    }
    let from = done as usize;
    let to = (from + LOAD_BATCH).min(rows.len());
    let mut ops = row_ops(id, &room_of_mailing(host, m)?, &rows, from, to);
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: { "loaded": to } } }));
    order_expecting(host, id, &version_of(&m.view), ops)?;
    Ok(loaded_answer(
        id,
        total,
        to as u64,
        skipped,
        &columns,
        &fields_or_none(m),
    ))
}

pub(crate) fn delivery_values(attrs: &Map<String, Value>) -> Row {
    attr_str(attrs, "values")
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(&s).ok())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// `preview {id, line?, row?}`: the mail of one row as it would be handed to `mail`, without
/// storing anything: `{subject, html, text, images, to, cc, bcc, attachments, size, warnings}`.
/// `line` picks a row by its line in the list (default: the first row), `row` gives values of
/// its own.
pub fn preview(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    let (row, key): (Row, String) = match params.get("row").and_then(Value::as_object) {
        Some(r) => (
            r.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| v.to_string()),
                    )
                })
                .collect(),
            "preview".into(),
        ),
        None => {
            let line = params.get("line").and_then(Value::as_u64);
            let w = match line {
                Some(l) => format!("mailingId = '{id}' and line = {l}"),
                None => format!("mailingId = '{id}' and seq = 1"),
            };
            let found = host.query(DELIVERY, &json!({ "where": w, "limit": 1 }))?;
            let (list, _) = items(&found);
            let first = list.first().ok_or_else(|| error("massmail.no_line", "no such row", json!({ "id": id, "line": line, "hint": "load the recipients first, or give row" })))?;
            let a = part(first, DELIVERY).cloned().unwrap_or_default();
            (
                delivery_values(&a),
                first
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("preview")
                    .to_string(),
            )
        }
    };
    let t = template(&m)?;
    let inp = entry::inputs(host, &m, false)?;
    let e = entry::build(host, &m, &t, &inp, &row, &key)?;
    Ok(json!({
        "subject": e.subject, "html": e.html, "text": e.text,
        "images": e.images.iter().map(|i| json!({ "cid": i.cid, "filename": i.filename, "mediaType": i.media_type, "bytes": i.bytes.len() })).collect::<Vec<_>>(),
        "to": e.to, "cc": e.cc, "bcc": e.bcc,
        "attachments": e.attachments.iter().map(|f| f.filename.clone()).collect::<Vec<_>>(),
        "size": e.size, "warnings": e.warnings,
    }))
}

/// `limit`: a whole number from 1 to `max`, `default` when not given; anything else is
/// `massmail.bad_params`.
pub(crate) fn limit_param(params: &Value, default: usize, max: usize) -> Result<usize, String> {
    match params.get("limit") {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=max as u64).contains(n))
            .map(|n| n as usize)
            .ok_or_else(|| {
                bad(
                    "limit",
                    &format!("limit must be a whole number from 1 to {max}"),
                    &format!("give at most {max}"),
                )
            }),
    }
}

/// The attributes a check writes at a row, all of them, so that a row checked again carries
/// nothing of the check before.
pub(crate) fn checked(status: &str) -> Map<String, Value> {
    [
        "renderError",
        "warnings",
        "subject",
        "bytes",
        "file",
        "partsHash",
    ]
    .into_iter()
    .map(|k| (k.to_string(), Value::Null))
    .chain([("status".to_string(), json!(status))])
    .collect()
}

/// Every row of a mailing matching a filter expression, read as the carrier over all pages.
pub(crate) fn rows_where(host: &dyn Host, w: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut f = json!({ "where": w, "limit": 500 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let found = host.query_as_system(DELIVERY, &f)?;
        let (list, next) = items(&found);
        let empty = list.is_empty();
        out.extend(list);
        match next {
            Some(nx) if !empty => after = Some(nx),
            _ => return Ok(out),
        }
    }
}

pub(crate) fn seq_of(v: &Value) -> u64 {
    part(v, DELIVERY)
        .and_then(|a| a.get("seq"))
        .and_then(Value::as_u64)
        .unwrap_or(u64::MAX)
}

/// `renderBatch {id, limit?}`: checks the next rows after `checkedSeq`, up to `limit` (25, also
/// the most), in the order of `seq`, and moves `checkedSeq` behind them: builds the entry of each as it would go to `mail` and records the result at the row
/// (`rendered` with subject, size, warnings, file and `partsHash`, or `renderFailed` with
/// `renderError`). Stores no message. Call it until `left` is 0. After a change of the mailing
/// (its fingerprint) a call only sets up to 50 checked rows back to `pending`, from `checkedSeq`
/// down, and answers `restarted: true` with `left` the rows still to check. After 2 seconds a call checks no further row, but it always checks one.
/// The caller needs write on the mailing and read on its mailbox; rows are written by the carrier.
pub fn render_batch(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let start = host.now();
    let id = id_param(params, "give the id of the mailing")?;
    let limit = limit_param(params, RENDER_BATCH, RENDER_BATCH)?;
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    let st = status_of(&m.attrs);
    if st != "draft" && st != "rendering" {
        return Err(error(
            "massmail.not_draft",
            "only a mailing not yet approved is checked",
            json!({ "id": id, "status": st, "hint": "create a new mailing" }),
        ));
    }
    if !host.may(&id, "write@massmail:Mailing")? {
        return Err(denied(&id));
    }
    let Some(rows) = m.attrs.get("rows").and_then(Value::as_u64) else {
        return Err(error(
            "massmail.no_rows",
            "the mailing has no recipients yet",
            json!({ "id": id, "hint": "call loadRecipients first" }),
        ));
    };
    if m.attrs
        .get("loaded")
        .and_then(Value::as_u64)
        .unwrap_or(rows)
        < rows
    {
        return Err(error(
            "massmail.loading",
            "the list is not loaded completely",
            json!({ "id": id, "hint": "call loadRecipients until left is 0" }),
        ));
    }
    check_call_values(m.attrs.iter().map(|(k, v)| (k.as_str(), v)))?;
    let t = template(&m)?;
    let inp = entry::inputs(host, &m, false)?;
    let fp = fingerprint(&m, &inp, &sender(host, &m, false)?);
    let version = version_of(&m.view);
    let checked_seq = checked_of(&m.attrs);
    // a change since the last batch (also one the hook `noteChange` saw, which empties the
    // fingerprint): set the checked rows back first, from the last one checked down, a call of
    // its own
    if checked_seq > 0 && attr_str(&m.attrs, "renderedHash").as_deref() != Some(fp.as_str()) {
        let low = checked_seq.saturating_sub(RESET_BATCH as u64);
        let reset = rows_in(host, &id, low, checked_seq)?;
        let mut ops: Vec<Value> = reset
            .iter()
            .filter_map(|v| v.get("id").and_then(Value::as_str))
            .map(|d| json!({ "op": "update", "id": d, "types": { DELIVERY: checked("pending") } }))
            .collect();
        ops.push(json!({ "op": "update", "id": id, "types": { MAILING: { "status": "rendering", "checkedSeq": low, "checkFailed": 0 } } }));
        order_expecting(host, &id, &version, ops)?;
        let mut out =
            json!({ "mailing": id, "restarted": true, "reset": reset.len(), "left": rows - low });
        // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
        task::answer(&mut out, task::sync_task(host, &id)?);
        return Ok(out);
    }
    let next = rows_in(
        host,
        &id,
        checked_seq,
        (checked_seq + limit as u64).min(rows),
    )?;
    let (mut ops, ok, failed) = check_rows(host, &m, &t, &inp, &next, start);
    // the rows that failed up to the pointer: counted on from the last call, or from nothing at
    // the first row; a mailing checked in part before the count existed is counted at its end
    let before = if checked_seq == 0 {
        Some(0)
    } else {
        m.attrs.get("checkFailed").and_then(Value::as_u64)
    };
    let checked_seq = checked_seq + (ok + failed) as u64;
    let left = rows - checked_seq;
    let check_failed = match before {
        Some(n) => Some(n + failed as u64),
        None if left == 0 => Some(
            rows_where(
                host,
                &format!(
                    "mailingId = '{id}' and status = 'renderFailed' and seq <= {}",
                    checked_seq - (ok + failed) as u64
                ),
            )?
            .len() as u64
                + failed as u64,
        ),
        None => None,
    };
    let mut state = json!({
        "status": if left == 0 { "draft" } else { "rendering" }, "renderedHash": fp, "checkedSeq": checked_seq });
    if let Some(n) = check_failed {
        state["checkFailed"] = json!(n);
    }
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: state } }));
    order_expecting(host, &id, &version, ops)?;
    let mut out = json!({ "mailing": id, "rendered": ok, "failed": failed, "left": left });
    // with the last row the task follows; before it, while a task of the module hangs (one that
    // asked for a check gives way as soon as the check runs)
    if left == 0 || task::holds_own(&m.view) {
        // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
        task::answer(&mut out, task::sync_task(host, &id)?);
    }
    Ok(out)
}

/// The check of `next` (rows as read, in the order of `seq`): the entry of each built as it would
/// go to `mail`, and the update of each row with the result (`rendered` with subject, size,
/// warnings, file and `partsHash`, or `renderFailed` with `renderError`). After
/// [`RENDER_BUDGET_MS`] since `start` no further row is checked, but always one. Answers the
/// updates and the numbers of rows rendered and failed.
pub(crate) fn check_rows(
    host: &dyn Host,
    m: &Loaded,
    t: &Template,
    inp: &Inputs,
    next: &[Value],
    start: chrono::DateTime<chrono::Utc>,
) -> (Vec<Value>, usize, usize) {
    let mut ops = Vec::new();
    let (mut ok, mut failed) = (0usize, 0usize);
    for v in next {
        // the time budget; at least one row per call, so that every call makes progress
        if ok + failed > 0 && (host.now() - start).num_milliseconds() >= RENDER_BUDGET_MS {
            break;
        }
        let did = v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let row = delivery_values(&part(v, DELIVERY).cloned().unwrap_or_default());
        let mut u = checked("rendered");
        match entry::build(host, m, t, inp, &row, &did) {
            Ok(e) => {
                u.insert("subject".into(), json!(e.subject));
                u.insert("bytes".into(), json!(e.size));
                u.insert("partsHash".into(), json!(e.parts_hash));
                u.insert("file".into(), json!(e.file));
                if !e.warnings.is_empty() {
                    u.insert("warnings".into(), json!(line(&e.warnings.join("; "), 2000)));
                }
                ok += 1;
            }
            Err(e) => {
                let ev: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
                let msg = ev
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or(&e)
                    .to_string();
                u.insert("status".into(), json!("renderFailed"));
                u.insert("renderError".into(), json!(line(&msg, 2000)));
                failed += 1;
            }
        }
        ops.push(json!({ "op": "update", "id": did, "types": { DELIVERY: u } }));
    }
    (ops, ok, failed)
}

/// How far the rows of a mailing are checked: every row with `seq` up to `checkedSeq` is checked
/// (`rendered` or `renderFailed`, or `failed` at the hand-over), every row after it is `pending`.
pub(crate) fn checked_of(a: &Map<String, Value>) -> u64 {
    a.get("checkedSeq").and_then(Value::as_u64).unwrap_or(0)
}

/// The rows of a mailing with `seq` from `after + 1` to `to`, ordered by `seq`, read as the
/// carrier; only these rows are read. Each number must be there exactly once (the rows are the
/// module's, see `checkRow`), else `massmail.changed`.
pub(crate) fn rows_in(
    host: &dyn Host,
    id: &str,
    after: u64,
    to: u64,
) -> Result<Vec<Value>, String> {
    if to <= after {
        return Ok(Vec::new());
    }
    let mut found = rows_where(
        host,
        &format!("mailingId = '{id}' and seq > {after} and seq <= {to}"),
    )?;
    found.sort_by_key(seq_of);
    let expected = after + 1..=to;
    if found.len() as u64 != to - after || !found.iter().map(seq_of).eq(expected) {
        let first = found
            .iter()
            .map(seq_of)
            .zip(after + 1..)
            .find(|(s, e)| s != e)
            .map_or(after + 1 + found.len() as u64, |(_, e)| e);
        return Err(error(
            "massmail.changed",
            "the rows of the mailing are not the ones loaded",
            json!({ "id": id, "seq": first, "hint": "create a new mailing and load the list again" }),
        ));
    }
    Ok(found)
}

fn count(host: &dyn Host, id: &str, state: &str) -> Result<u64, String> {
    Ok(rows_where(host, &format!("mailingId = '{id}' and status = '{state}'"))?.len() as u64)
}

/// The state of a generator of the module as the kernel lists it, `{state, failures}`; `None`
/// when it is not listed (gone) or the list cannot be read: that is no error of `progress`.
fn generator_state(host: &dyn Host, g: &str) -> Option<Value> {
    let list = host.generator(&json!({ "action": "list" })).ok()?;
    let found = items(&list)
        .0
        .into_iter()
        .find(|x| x.get("id").and_then(Value::as_str) == Some(g))?;
    Some(json!({
        "state": found.get("state").cloned().unwrap_or(Value::Null),
        "failures": found.get("failures").cloned().unwrap_or(Value::Null),
    }))
}

/// The states of a mail at `mail` that `progress {mails: true}` counts.
const MAIL_STATES: [&str; 4] = ["queued", "sent", "failed", "cancelled"];

/// The mails of a campaign in one `sendStatus`, counted in the caller's identity over all pages:
/// what the caller may not read does not count.
fn count_mails(host: &dyn Host, campaign: &str, state: &str) -> Result<u64, String> {
    let w = format!("campaign = '{campaign}' and sendStatus = '{state}'");
    let mut n = 0u64;
    let mut after: Option<String> = None;
    loop {
        let mut f = json!({ "where": w, "limit": 500 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query("mail:Mail", &f)?);
        n += list.len() as u64;
        match next {
            Some(nx) if !list.is_empty() => after = Some(nx),
            _ => return Ok(n),
        }
    }
}

/// `progress {id, mails?}`: the rows of a mailing by state, and its own state: `loaded`,
/// `checked`, `handedSeq` (every row up to it is handed over or failed), `handed` (`handedSeq`
/// less the rows that failed at the hand-over), `dispatcher`, `generator` and, while the kernel
/// lists that generator, `generatorState` (`{state, failures}`). Reads only the rows
/// that failed: rows after `checkedSeq` are `pending`, the rows up to it are checked. With
/// `mails: true` also `mails: {queued, sent, failed, cancelled}`, the mails of the mailing at
/// `mail` (`campaign` is the mailing's id) by `sendStatus`, counted in the caller's identity.
pub fn progress(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let mails = match params.get("mails") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "mails",
                "mails is true or false",
                "give true to count the mails at mail",
            ));
        }
    };
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    let a = &m.attrs;
    let rows = a.get("rows").and_then(Value::as_u64).unwrap_or(0);
    let loaded = a.get("loaded").and_then(Value::as_u64).unwrap_or(rows);
    let checked = checked_of(a).min(loaded);
    let render_failed = count(host, &id, "renderFailed")?;
    let failed = count(host, &id, "failed")?;
    let handed_seq = handed_of(a);
    let by = json!({
        "pending": loaded - checked,
        "rendered": checked.saturating_sub(render_failed + failed),
        "renderFailed": render_failed,
        "failed": failed,
    });
    let mut out = json!({
        "mailing": id, "status": status_of(a), "rows": a.get("rows"), "loaded": loaded,
        "checked": checked, "handedSeq": handed_seq, "handed": handed_seq.saturating_sub(failed),
        "dispatcher": a.get("dispatcher"), "deliveries": by,
    });
    if let Some(g) = attr_str(a, "generator") {
        if let Some(st) = generator_state(host, &g) {
            out["generatorState"] = st;
        }
        out["generator"] = json!(g);
    }
    // `rendering` is no state of its own any more: a draft whose check goes on
    if status_of(a) == "rendering" {
        out["status"] = json!("draft");
    }
    out["checkFailed"] = json!(a.get("checkFailed").and_then(Value::as_u64).unwrap_or(0));
    out["failedRows"] = json!(a.get("failedRows").and_then(Value::as_u64).unwrap_or(0));
    for k in ["failedAckAt", "handRestingSince"] {
        if let Some(v) = attr_str(a, k) {
            out[k] = json!(v);
        }
    }
    // the task and the preparation as the carrier sees them: the caller may not read tasks
    let seen = host.get_as_system(&id).ok();
    if let Some(t) = seen.as_ref().and_then(task::shown) {
        out["task"] = t;
    }
    out["prepare"] = crate::prepare::shown(seen.as_ref().unwrap_or(&m.view), host.now());
    if mails {
        let mut by = Map::new();
        for st in MAIL_STATES {
            by.insert(st.into(), json!(count_mails(host, &id, st)?));
        }
        out["mails"] = Value::Object(by);
    }
    Ok(out)
}

/// How far the rows of an approved mailing are handed over: `handedSeq`, 0 before the first
/// hand-over.
pub(crate) fn handed_of(a: &Map<String, Value>) -> u64 {
    a.get("handedSeq").and_then(Value::as_u64).unwrap_or(0)
}

/// The first `seq` from `from` to `to` at which `rows` (ordered by `seq`) are not exactly the rows
/// numbered `from` to `to`, each once: a number missing, twice, or a row beyond `to`.
pub(crate) fn first_misfit(rows: &[Value], from: u64, to: u64) -> Option<u64> {
    let mut want = from;
    for s in rows.iter().map(seq_of) {
        if s != want || want > to {
            return Some(want.min(s));
        }
        want += 1;
    }
    (want <= to).then_some(want)
}

/// Rows per block of the approval's row fingerprints (`rowHashes`).
pub const BLOCK: u64 = 20;

/// The fingerprint of a block of rows: SHA-256 over the canonical JSON of `[seq, id, partsHash]`
/// of each row in the order of `seq`. The state of a row is not part of it.
pub(crate) fn block_hash(rows: &[&Value]) -> String {
    let list: Vec<Value> = rows
        .iter()
        .map(|v| {
            let a = part(v, DELIVERY);
            json!([
                seq_of(v),
                v.get("id").cloned().unwrap_or(Value::Null),
                a.and_then(|a| a.get("partsHash"))
                    .cloned()
                    .unwrap_or(Value::Null)
            ])
        })
        .collect();
    sha256_hex(Value::Array(list).to_string().as_bytes())
}

/// The fingerprints of the rows of a mailing in blocks of 20 by `seq` (block j holds `seq`
/// 20·(j−1)+1 to 20·j). `rows` holds every row, ordered by `seq`, numbered 1 to its length.
pub(crate) fn row_hashes(rows: &[Value]) -> Vec<String> {
    rows.chunks(BLOCK as usize)
        .map(|c| block_hash(&c.iter().collect::<Vec<_>>()))
        .collect()
}

/// The caller's account if it is the account of a person (`base:PersonAccount`), read as the
/// carrier. Agents and drones have other account types.
fn person(host: &dyn Host) -> Result<Option<String>, String> {
    let me = host.me();
    // the carrier reads accounts of persons only (profile `keeper`): an account it cannot see is
    // no person; any other error is the kernel's
    let view = match host.get_as_system(&me) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") => return Ok(None),
        Err(e) => return Err(e),
    };
    // the kernel lists parts only for types the reader may read; `types` names the explicit ones too
    let named = |key: &str| {
        view.get(key).and_then(Value::as_array).is_some_and(|ps| {
            ps.iter()
                .any(|p| p.get("type").and_then(Value::as_str) == Some("base:PersonAccount"))
        })
    };
    Ok((named("parts") || named("types")).then_some(me))
}

/// Who may approve: a person (`massmail.human_required` for agents and drones) who may create a
/// `massmail:Approval` beside the mailing (profile `approver`).
fn human_required(id: &str) -> String {
    error(
        "massmail.human_required",
        "only a person can approve a mailing",
        json!({ "id": id, "hint": "let a person with the profile massmail:approver approve it" }),
    )
}

fn approver(host: &dyn Host, id: &str) -> Result<String, String> {
    let Some(me) = person(host)? else {
        return Err(human_required(id));
    };
    if !host.may(id, &format!("create@{APPROVAL}"))? {
        return Err(error(
            "rights.denied",
            "you may not approve this mailing",
            json!({ "id": id, "hint": "ask for the profile massmail:approver" }),
        ));
    }
    Ok(me)
}

/// `approve {id, count, autoSend?}`: the confirmation of a person. Only when the list is loaded
/// completely, every row was checked and none failed, the rows are the ones loaded (`seq` 1 to
/// `rows`, each once), nothing changed since (template, letterhead, assets, list, mailbox and its
/// sender address), `fromName` and `replyTo` are values `mail` takes, `count` is the number of
/// mails, the mailbox has a sender address, and the caller is a person who may approve (profile
/// `approver`) and may create mails at the mailbox (`mail:importer` or `mail:clerk`). With
/// `fourEyes` the mailing must name its author (`createdBy`), and neither that account nor the
/// account the kernel records as its creator may approve. In one order: creates the approval in the
/// caller's identity (`count`, `fingerprint`, `at`, `rowHashes`); with `autoSend` (default true) a
/// generator in the caller's identity that calls `sendBatch {id}` once a minute (`FREQ=MINUTELY`);
/// and, as the carrier at the version read, sets the mailing to `approved` with `approvedBy`,
/// `approvedAt`, `dispatcher` (the caller), `sender`, `handedSeq` 0 and `generator`. It queues
/// nothing; the generator, or the caller, hands the rows over with `sendBatch`. Answers `{mailing,
/// approved, dispatcher, generator?}`.
pub fn approve(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    // an agent or drone is told so first: it may not read the mailbox, and the kernel hides the
    // reference to it, which would otherwise answer `massmail.no_sender`
    if person(host)?.is_none() {
        return Err(human_required(&id));
    }
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    let me = approver(host, &id)?;
    let st = status_of(&m.attrs);
    // `rendering` is a draft whose check went on in portions; the rows decide below
    if st != "draft" && st != "rendering" {
        return Err(error(
            "massmail.not_approvable",
            "the mailing cannot be approved now",
            json!({ "id": id, "status": st, "hint": "only a draft whose mails are all checked is approved, once" }),
        ));
    }
    // the list is being prepared: read as the carrier, which sees the part
    if host
        .get_as_system(&id)
        .is_ok_and(|v| crate::prepare::preparing(&v).is_some())
    {
        return Err(error(
            "massmail.loading",
            "the list of the mailing is being prepared",
            json!({ "id": id, "hint": "wait until progress shows prepare.state none (or follow its error), then approve" }),
        ));
    }
    let auto_send = match params.get("autoSend") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(bad(
                "autoSend",
                "autoSend is true or false",
                "leave it out (a generator hands the mails over), or give false and call sendBatch yourself",
            ));
        }
    };
    check_call_values(m.attrs.iter().map(|(k, v)| (k.as_str(), v)))?;
    let given = params.get("count").and_then(Value::as_u64).ok_or_else(|| {
        bad(
            "count",
            "count is required",
            "give the number of mails you checked (progress: rendered)",
        )
    })?;
    let total = m.attrs.get("rows").and_then(Value::as_u64).unwrap_or(0);
    if m.attrs
        .get("loaded")
        .and_then(Value::as_u64)
        .unwrap_or(total)
        < total
    {
        return Err(error(
            "massmail.loading",
            "the list is not loaded completely",
            json!({ "id": id, "hint": "call loadRecipients until left is 0, then check the mails" }),
        ));
    }
    // every row, read once as the carrier: counted, numbers checked, fingerprints of the blocks
    let mut all = rows_where(host, &format!("mailingId = '{id}'"))?;
    all.sort_by_key(seq_of);
    if let Some(first) = first_misfit(&all, 1, total) {
        return Err(error(
            "massmail.changed",
            "the rows of the mailing are not the ones loaded",
            json!({ "id": id, "seq": first, "rows": total, "found": all.len(), "hint": "create a new mailing and load the list again" }),
        ));
    }
    let by = |state: &str| {
        all.iter()
            .filter(|v| {
                part(v, DELIVERY)
                    .and_then(|a| a.get("status"))
                    .and_then(Value::as_str)
                    == Some(state)
            })
            .count() as u64
    };
    let (pending, failed, rendered) = (by("pending"), by("renderFailed"), by("rendered"));
    if pending > 0 || failed > 0 {
        return Err(error(
            "massmail.render_failed_rows",
            "not every mail was checked",
            json!({ "pending": pending, "renderFailed": failed, "hint": "fix the failed rows (renderError) and check again; nothing is sent while one row fails" }),
        ));
    }
    if rendered == 0 {
        return Err(error(
            "massmail.no_rows",
            "there is nothing to send",
            json!({ "id": id, "hint": "load recipients and check the mails" }),
        ));
    }
    if rendered != total {
        return Err(error(
            "massmail.changed",
            "not every row is a checked mail",
            json!({ "id": id, "rendered": rendered, "rows": total, "hint": "create a new mailing and load the list again" }),
        ));
    }
    if given != rendered {
        return Err(error(
            "massmail.count_mismatch",
            "the number of mails is not the one you gave",
            json!({ "given": given, "rendered": rendered, "hint": "check the mailing again and give the current number" }),
        ));
    }
    // a change the hook `noteChange` saw empties the fingerprint: the mails are not checked
    if attr_str(&m.attrs, "renderedHash").is_none() {
        return Err(error(
            "massmail.changed",
            "the mailing changed after its mails were checked, or they were never checked",
            json!({ "id": id, "hint": "check the mails again (prepare, or renderBatch until left is 0) and look at them" }),
        ));
    }
    let sender = sender(host, &m, false)?;
    let inp = entry::inputs(host, &m, false)?;
    if attr_str(&m.attrs, "renderedHash").as_deref()
        != Some(fingerprint(&m, &inp, &sender).as_str())
    {
        return Err(error(
            "massmail.changed",
            "the mailing changed after its mails were checked",
            json!({ "id": id, "hint": "check the mails again (prepare, or renderBatch until left is 0) and look at them" }),
        ));
    }
    if m.attrs.get("fourEyes").and_then(Value::as_bool) == Some(true) {
        // the author is the attribute `createdBy` and the account the kernel records as the
        // creator of the object; a mailing without `createdBy` has no known author and is refused
        let author = attr_str(&m.attrs, "createdBy");
        let creator = m.view.get("created_by").and_then(Value::as_str);
        let refuse = |what: &str, hint: &str| {
            error(
                "massmail.four_eyes",
                what,
                json!({ "id": id, "hint": hint }),
            )
        };
        if author.is_none() {
            return Err(refuse(
                "the mailing names no author, so four eyes cannot be kept",
                "create the mailing with createMailing, which records its author",
            ));
        }
        if author.as_deref() == Some(me.as_str()) || creator == Some(me.as_str()) {
            return Err(refuse(
                "the author may not approve this mailing",
                "ask another person with the right to approve",
            ));
        }
    }
    // no approved mailing that its approver cannot hand over
    if !host.may(&m.mailbox, "create@mail:Mail")? {
        return Err(error(
            "massmail.not_sender",
            "you may not create mails at the mailbox",
            json!({ "id": id, "mailbox": m.mailbox, "hint": "ask for the profile mail:importer or mail:clerk at the mailbox, then approve" }),
        ));
    }
    // the approval is the caller's own object: the kernel checks the right to approve
    let room = room_of_mailing(host, &m)?;
    let now = stamp(host.now());
    host.order(&json!([
        { "op": "create", "ref": "a", "room": room, "types": { APPROVAL: {
            "mailingId": id, "count": rendered, "fingerprint": attr_str(&m.attrs, "renderedHash"),
            "at": now, "rowHashes": row_hashes(&all) } } },
        { "op": "link", "reference": LINK_APPROVAL, "from": "a", "to": id },
    ]))?;
    // the generator runs `sendBatch` once a minute in the caller's identity, with the caller's
    // rights at each run; it is part of this order and goes with it if the order fails
    let generator = if auto_send {
        let g = host.generator(&json!({
            "action": "create", "rrule": "FREQ=MINUTELY",
            "target": { "op": "massmail:sendBatch", "params": { "id": id } },
            "name": format!("massmail {id}"),
        }))?;
        Some(
            g.get("id")
                .and_then(Value::as_str)
                .map(String::from)
                .ok_or_else(|| {
                    error(
                        "massmail.bad_answer",
                        "the kernel created a generator without an id",
                        json!({ "id": id, "hint": "approve again; nothing was approved" }),
                    )
                })?,
        )
    } else {
        None
    };
    // the state changes only if the mailing is still the one checked above
    let mut state = json!({
        "status": "approved", "approvedBy": me, "approvedAt": now, "dispatcher": me,
        "sender": sender, "handedSeq": 0 });
    if let Some(g) = &generator {
        state["generator"] = json!(g);
    }
    let update = vec![json!({ "op": "update", "id": id, "types": { MAILING: state } })];
    order_expecting(host, &id, &version_of(&m.view), update)?;
    let mut out = json!({ "mailing": id, "approved": rendered, "dispatcher": me });
    if let Some(g) = generator {
        out["generator"] = json!(g);
    }
    // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
    task::answer(&mut out, task::sync_task(host, &id)?);
    Ok(out)
}

/// Attributes of a mailing that only the module writes.
const STATE_ATTRS: &[&str] = &[
    "status",
    "createdBy",
    "renderedHash",
    "approvedBy",
    "approvedAt",
    "dispatcher",
    "columns",
    "rows",
    "skipped",
    "listSha256",
    "sender",
    "loaded",
    "listOptions",
    "handedSeq",
    "handedAt",
    "generator",
    "checkedSeq",
    "checkFailed",
    "failedRows",
    "failedAckAt",
    "handRestingSince",
    "taskDue",
];

/// Whether the list of a mailing is being loaded: some rows are there, not all (`0 < loaded <
/// rows`). A mailing without `loaded` was loaded in one call.
fn loading(a: &Map<String, Value>) -> bool {
    match (
        a.get("loaded").and_then(Value::as_u64),
        a.get("rows").and_then(Value::as_u64),
    ) {
        (Some(l), Some(r)) => 0 < l && l < r,
        _ => false,
    }
}

/// The values of a mailing an operation of the kernel gives, as `(attribute, value)`: under every
/// type key of `types` (create, update) and in `values` (attach), as far as the attribute is one of
/// `massmail:Mailing`. The kernel files a value under the type that defines the attribute, also
/// when the key names a subtype of the mailing or another type the object has; so a key other
/// than `massmail:Mailing` is no way around the hook. The module does not see the catalog and
/// cannot tell a subtype of the mailing from another type of the object, so an attribute of
/// another type with the name of one of the mailing's counts as the mailing's: stricter than
/// needed, never looser. The second value says whether the operation names the mailing's type
/// itself.
fn mailing_values(op: &Value) -> (Vec<(String, Value)>, bool) {
    let mut maps: Vec<(&str, &Map<String, Value>)> = Vec::new();
    if let Some(t) = op.get("types").and_then(Value::as_object) {
        maps.extend(
            t.iter()
                .filter_map(|(k, v)| v.as_object().map(|m| (k.as_str(), m))),
        );
    }
    if let Some(v) = op.get("values").and_then(Value::as_object) {
        maps.push((op.get("type").and_then(Value::as_str).unwrap_or(""), v));
    }
    // the task part and the part of the preparation are no values of the mailing
    maps.retain(|(t, _)| !OTHER_PARTS.contains(t));
    let named = maps.iter().any(|(t, _)| *t == MAILING);
    let out = maps
        .into_iter()
        .flat_map(|(_, m)| m.iter())
        .filter(|(k, _)| is_mailing_attr(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (out, named)
}

/// Types an object that is a mailing also carries, whose values are never the mailing's: the
/// kernel files a value under the type that defines it, searched in the named type and its
/// supertypes, so a value under these keys cannot reach the mailing. `tasks:Task` has `status` and
/// `subject`, as the mailing has.
const OTHER_PARTS: [&str; 2] = [task::TASK, task::PREPARING];

/// The values given for one attribute.
fn given<'a>(values: &'a [(String, Value)], k: &'a str) -> impl Iterator<Item = &'a Value> + 'a {
    values.iter().filter(move |(a, _)| a == k).map(|(_, v)| v)
}

fn is_mailing_attr(k: &str) -> bool {
    TEMPLATE_ATTRS.iter().any(|(a, _)| *a == k) || STATE_ATTRS.contains(&k)
}

/// The values of a mailing that go with every package to `mail` and that `mail` would refuse or
/// change: `replyTo` only plain addresses as `mail` takes them, `fromName` one line without
/// control characters, at most 2000 characters (`massmail.bad_params`). `null` is no value.
pub(crate) fn check_call_values<'a>(
    values: impl IntoIterator<Item = (&'a str, &'a Value)>,
) -> Result<(), String> {
    for (k, v) in values {
        match k {
            "replyTo" if !v.is_null() => {
                let list = v.as_array().ok_or_else(|| {
                    bad(
                        "replyTo",
                        "replyTo has the wrong kind of value",
                        "give replyTo as a list of addresses",
                    )
                })?;
                if let Some(a) = list
                    .iter()
                    .find(|a| !a.as_str().is_some_and(recipients::address_ok))
                {
                    return Err(bad(
                        "replyTo",
                        &format!(
                            "replyTo holds `{}`, which is not an address the module mail takes",
                            line(a.as_str().unwrap_or_default(), 200)
                        ),
                        "give plain addresses such as anna@example.org, without names",
                    ));
                }
            }
            "fromName" if !v.is_null() => {
                let n = v.as_str().ok_or_else(|| {
                    bad(
                        "fromName",
                        "fromName has the wrong kind of value",
                        "give fromName as a string",
                    )
                })?;
                if n.chars().any(char::is_control) || n.chars().count() > MAX_FROM_NAME {
                    return Err(bad(
                        "fromName",
                        "fromName holds a control character or is longer than 2000 characters",
                        "give the sender name on one line",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// `checkMailing` (hook, `hookOnly`): the state of a mailing is the module's. For everyone but the
/// carrier `system`, with the values the operation gives under any type key (see
/// `mailing_values`):
/// - create (also attaching the type to an object that is no mailing yet): `status` only `draft`,
///   `createdBy` given and the caller, no other state attribute;
/// - update, and attaching a type (a subtype of the mailing) to an object that is a mailing
///   already, which the kernel runs as a create with the id of the object and which can write the
///   mailing's attributes as well: no state attribute, `fourEyes` not switched off, and only while the mailing is in
///   `draft` or `rendering` (an approved or cancelled mailing is fixed); while its list is being
///   loaded (`0 < loaded < rows`) not the address columns, `skipColumn` or `attachmentColumn`
///   (`massmail.loading`), on which the rows and their order depend;
/// - create and update: `maxMailSizeKb` only from 1 to 2048, `replyTo` and `fromName` as `mail`
///   takes them (`massmail.bad_params`);
/// - link or unlink of `mailbox` or `letterhead`: only while the mailing is in `draft` or
///   `rendering`;
/// - delete (also detaching the type `massmail:Mailing`): not while the mailing names a
///   generator (`massmail.mailing_fixed`), which only the module can remove.
pub fn check_mailing(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let id = str_param(params, "id").unwrap_or_default();
    let fixed = |what: &str| {
        error(
            "massmail.mailing_fixed",
            what,
            json!({ "id": id, "hint": "the module writes the state of a mailing; change a mailing only while it is a draft" }),
        )
    };
    let (values, named) = mailing_values(params.get("op").unwrap_or(&Value::Null));
    let has = |k: &str| given(&values, k).next().is_some();
    let current = |host: &dyn Host| -> Result<Option<Map<String, Value>>, String> {
        match host.get_as_system(&id) {
            Ok(v) => Ok(part(&v, MAILING).cloned()),
            // created in the same order and not there yet, or deleted: nothing to protect
            Err(e) if e.contains("object.not_found") => Ok(None),
            Err(e) => Err(e),
        }
    };
    let editable = |a: &Map<String, Value>| matches!(status_of(a).as_str(), "draft" | "rendering");
    let on = params.get("on").and_then(Value::as_str);
    if matches!(on, Some("create" | "update")) {
        // the size limit holds for every write, not only for createMailing
        if given(&values, "maxMailSizeKb")
            .filter(|kb| !kb.is_null())
            .any(|kb| !kb.as_u64().is_some_and(|kb| (1..=MAX_KB).contains(&kb)))
        {
            return Err(bad(
                "maxMailSizeKb",
                "maxMailSizeKb is out of range",
                "from 1 to 2048 (2 MiB, the limit of one mail handed to the module mail)",
            ));
        }
        check_call_values(values.iter().map(|(k, v)| (k.as_str(), v)))?;
    }
    // the rules of an update; `cur` is the mailing as it is, if there is one
    let change = |cur: Option<Map<String, Value>>| -> Result<(), String> {
        if !named && values.is_empty() {
            return Ok(());
        }
        if let Some(k) = STATE_ATTRS.iter().find(|k| has(k)) {
            return Err(fixed(&format!("{k} is written by the module only")));
        }
        if let Some(cur) = cur {
            if !editable(&cur) {
                return Err(fixed(
                    "the mailing is approved or cancelled and cannot change",
                ));
            }
            if loading(&cur)
                && let Some(k) = LIST_INPUTS.iter().find(|k| has(k))
            {
                return Err(error(
                    "massmail.loading",
                    &format!("{k} cannot change while the list is being loaded"),
                    json!({ "id": id, "attribute": k, "hint": "call loadRecipients until left is 0, then change it" }),
                ));
            }
            if cur.get("fourEyes").and_then(Value::as_bool) == Some(true)
                && given(&values, "fourEyes").any(|f| f.as_bool() != Some(true))
            {
                return Err(fixed("fourEyes cannot be switched off"));
            }
        }
        Ok(())
    };
    match on {
        Some("create") => {
            // an attach comes with the id of the object: is it a mailing already, the operation
            // changes that mailing
            let existing = if id.is_empty() { None } else { current(host)? };
            if existing.is_some() {
                return change(existing).map(|()| json!({}));
            }
            if given(&values, "status").any(|s| s != "draft") {
                return Err(fixed("a new mailing is a draft"));
            }
            let me = host.me();
            if !has("createdBy")
                || given(&values, "createdBy").any(|c| c.as_str() != Some(me.as_str()))
            {
                return Err(fixed(
                    "createdBy must be given and be the account that creates the mailing",
                ));
            }
            if let Some(k) = STATE_ATTRS
                .iter()
                .find(|k| !matches!(**k, "status" | "createdBy") && has(k))
            {
                return Err(fixed(&format!("{k} is written by the module only")));
            }
        }
        Some("update") if named || !values.is_empty() => change(current(host)?)?,
        // a mailing whose generator still runs is not deleted: nobody but the module could
        // remove that generator any more
        Some("delete") => {
            if let Some(cur) = current(host)?
                && attr_str(&cur, "generator").is_some()
            {
                return Err(error(
                    "massmail.mailing_fixed",
                    "the mailing is being handed over by a generator and cannot be deleted",
                    json!({ "id": id, "hint": "cancel it and call cancel again until more is false, which removes the generator; then delete it" }),
                ));
            }
        }
        Some("link" | "unlink") => {
            if let Some(cur) = current(host)?
                && !editable(&cur)
            {
                return Err(fixed(
                    "the mailing is approved or cancelled; its mailbox and letterhead cannot change",
                ));
            }
        }
        _ => {}
    }
    Ok(json!({}))
}

/// `checkRow` (hook, `hookOnly`, phase `before` of `create`, `update` and `delete` of
/// `massmail:Delivery`): rows are the module's. Only the carrier `system` creates, changes or
/// deletes a row, in every state of the mailing; for everyone else the order is refused with
/// `massmail.module_only`. Attaching and detaching the type run the same hooks and are refused
/// too. Rows deleted with their mailing run no hooks of their own, so deleting a mailing deletes
/// its rows.
pub fn check_row(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let on = str_param(params, "on").unwrap_or_default();
    Err(error(
        "massmail.module_only",
        "the rows of a mailing are written by the module only",
        json!({ "id": params.get("id"), "on": on, "hint": "rows are fixed once loaded; to use another list, create a new mailing (deleting a mailing deletes its rows)" }),
    ))
}

/// Two times that are set and the same, also when the kernel writes them in another form.
fn same_time(a: Option<String>, b: Option<String>) -> bool {
    let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
    match (a, b) {
        (Some(a), Some(b)) => a == b || parse(&a).is_some_and(|x| parse(&b) == Some(x)),
        _ => false,
    }
}

/// `checkApproval` (hook, `hookOnly`) on `massmail:Approval`: approvals are the module's.
/// - Phase `before` of `update` and `delete`: only the carrier `system` changes or deletes an
///   approval (`massmail.module_only` for everyone else).
/// - Phase `commit` of `create` (attaching the type runs it too): `approve` creates the approval
///   in the approver's identity, so the creator tells nothing. Instead, at the end of the order
///   and read as the carrier, the mailing it names (`mailingId`) must be `approved` with
///   `approvedBy` the account of the order, `approvedAt` equal to `at` and `renderedHash` equal to
///   `fingerprint`, the approval must refer to that mailing, and it must be the mailing's only
///   approval; else `massmail.module_only`. Only the module writes that state of a mailing, so an
///   approval created any other way fails: before `approve` the mailing is not approved, after it
///   there is one already.
pub fn check_approval(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").unwrap_or_default();
    let on = str_param(params, "on").unwrap_or_default();
    let refuse = |what: &str| {
        error(
            "massmail.module_only",
            what,
            json!({ "id": id, "on": on, "hint": "an approval is given with approve and is not changed afterwards" }),
        )
    };
    if params.get("phase").and_then(Value::as_str) != Some("commit") {
        return match on.as_str() {
            "update" | "delete" if !host.is_system()? => Err(refuse(
                "the approvals of mailings are written by the module only",
            )),
            _ => Ok(json!({})),
        };
    }
    let view = host
        .get_as_system(&id)
        .map_err(|_| refuse("the approval cannot be read"))?;
    let a = part(&view, APPROVAL)
        .cloned()
        .ok_or_else(|| refuse("not a massmail:Approval"))?;
    let mailing =
        attr_str(&a, "mailingId").ok_or_else(|| refuse("the approval names no mailing"))?;
    if refs(&view, "mailing") != vec![mailing.clone()] {
        return Err(refuse("the approval does not refer to its mailing"));
    }
    let m = host
        .get_as_system(&mailing)
        .ok()
        .and_then(|v| part(&v, MAILING).cloned())
        .ok_or_else(|| refuse("the approval names no mailing"))?;
    let me = host.me();
    let fits = status_of(&m) == "approved"
        && attr_str(&m, "approvedBy").as_deref() == Some(me.as_str())
        && same_time(attr_str(&m, "approvedAt"), attr_str(&a, "at"))
        && attr_str(&m, "renderedHash").is_some()
        && attr_str(&m, "renderedHash") == attr_str(&a, "fingerprint");
    if !fits {
        return Err(refuse("the approval does not match its mailing"));
    }
    let found = host.query_as_system(
        APPROVAL,
        &json!({ "where": format!("mailingId = '{mailing}'"), "limit": 2 }),
    )?;
    if items(&found).0.len() != 1 {
        return Err(refuse("a mailing has one approval only"));
    }
    Ok(json!({}))
}

/// Who may stop a mailing: whoever may write it (profile `author`), and the account that hands it
/// over (`dispatcher`, the person who approved it), who has only read on it with the profile
/// `approver` and would otherwise have no way to stop a generator running in their name.
/// To withdraw the second right, drop the clause on `dispatcher`.
fn may_cancel(host: &dyn Host, m: &Loaded) -> Result<bool, String> {
    if attr_str(&m.attrs, "dispatcher").as_deref() == Some(host.me().as_str()) {
        return Ok(true);
    }
    host.may(&m.id, "write@massmail:Mailing")
}

/// `cancel {id}`: stops a mailing, in two steps.
///
/// - **First call** (the mailing is not `cancelled`): only the mailing is written (`status =
///   cancelled`), as the carrier at the version read (`version.changed` or `order.retry` when a
///   `sendBatch` wrote it meanwhile: call it again); its rows stay as they are, its task too, and
///   the module `mail` is not called: the stop must always succeed, and a failed call would take it
///   back. From then on `sendBatch` hands nothing over and `mail` takes no further mail of the
///   mailing; mails already queued at `mail` keep going out until a further call cancels them.
///   Answers `{mailing, status, handedSeq, more}`; `more` is true when the pointer `handedSeq` has
///   moved, the mailing names a generator, or a task of the module or the part of the preparation
///   (`massmail:Preparing`) hangs at it, or the mailing cannot be read again after the write: a
///   further call removes them.
/// - **Every further call** (the mailing is `cancelled`): exactly one `mail:cancelCampaign
///   {mailbox, campaign}` in the caller's identity, which cancels up to 50 queued mails of the
///   mailing; when `mail` has nothing left (`more` false), the mailing's generator is removed and
///   `generator` cleared (as the carrier), so that a generator resting after the stop does not
///   stay behind. Then, read afresh, the part of the preparation and the task of the mailing are
///   detached (as the carrier).
///   Answers `{mailing, status, cancelled, more, task?}`. Call it again while `more` is true. A
///   mailing that was never approved has no mails at `mail`: the call does not call `mail` and
///   answers `cancelled` 0 and `more` false.
///
/// While the mailing's generator runs, it does the second step by itself (`sendBatch`) and then
/// removes itself. The caller needs write on the mailing or must be its `dispatcher`.
pub fn cancel(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let id = m.id.clone();
    if !may_cancel(host, &m)? {
        return Err(denied(&id));
    }
    if status_of(&m.attrs) == "cancelled" {
        if attr_str(&m.attrs, "dispatcher").is_none() {
            let mut out =
                json!({ "mailing": id, "status": "cancelled", "cancelled": 0, "more": false });
            // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
            task::answer(&mut out, task::sync_task(host, &id)?);
            return Ok(out);
        }
        return cancel_at_mail(host, &m);
    }
    let update =
        vec![json!({ "op": "update", "id": id, "types": { MAILING: { "status": "cancelled" } } })];
    order_expecting(host, &id, &version_of(&m.view), update)?;
    let handed = handed_of(&m.attrs);
    // what is left for a further call: mails queued at mail, a generator, the task or the part
    // of the preparation, which only a further call takes off; read as the carrier, which sees
    // them. A read that fails says "more": the stop stands, and a further call finds out
    let parts_left = match host.get_as_system(&id) {
        Ok(seen) => {
            task::holds_own(&seen)
                || seen["parts"].as_array().is_some_and(|p| {
                    p.iter()
                        .any(|x| x.get("type").and_then(Value::as_str) == Some(task::PREPARING))
                })
        }
        Err(_) => true,
    };
    let more = handed > 0 || attr_str(&m.attrs, "generator").is_some() || parts_left;
    Ok(json!({ "mailing": id, "status": "cancelled", "handedSeq": handed, "more": more }))
}

/// `acknowledge {id}`: the dispatcher, or someone who may write the mailing, accepts the rows that
/// failed at the hand-over. Only at an approved mailing whose every row is handed over
/// (`handedSeq = rows`), with `failedRows > 0` and no `failedAckAt` yet: writes `failedAckAt` (as
/// the carrier, at the version read), which ends the task `rows_not_handed`, and answers
/// `{mailing, acknowledged: true, task?}`. Anything else writes nothing and answers
/// `acknowledged: false`. A task with a role cannot be closed in the lists of `tasks`; this is the
/// way to end it.
pub fn acknowledge(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let seen = host.get(&id).map_err(|_| not_a_mailing(&id))?;
    let a = part(&seen, MAILING)
        .cloned()
        .ok_or_else(|| not_a_mailing(&id))?;
    let id = seen
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let dispatcher = attr_str(&a, "dispatcher").as_deref() == Some(host.me().as_str());
    if !dispatcher && !host.may(&id, "write@massmail:Mailing")? {
        return Err(error(
            "rights.denied",
            "you may not acknowledge the failed rows of this mailing",
            json!({ "id": id, "hint": "the person who approved it, or someone who may write it, acknowledges" }),
        ));
    }
    // read afresh as the carrier right before the write
    let view = host.get_as_system(&id).map_err(|_| not_a_mailing(&id))?;
    let a = part(&view, MAILING)
        .cloned()
        .ok_or_else(|| not_a_mailing(&id))?;
    let rows = a.get("rows").and_then(Value::as_u64).unwrap_or(0);
    let open = status_of(&a) == "approved"
        && rows > 0
        && handed_of(&a) >= rows
        && a.get("failedRows").and_then(Value::as_u64).unwrap_or(0) > 0
        && attr_str(&a, "failedAckAt").is_none();
    if !open {
        return Ok(json!({ "mailing": id, "acknowledged": false }));
    }
    let ops = vec![
        json!({ "op": "update", "id": id, "types": { MAILING: { "failedAckAt": stamp(host.now()) } } }),
    ];
    order_expecting(host, &id, &version_of(&view), ops)?;
    let mut out = json!({ "mailing": id, "acknowledged": true });
    // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
    task::answer(&mut out, task::sync_task(host, &id)?);
    Ok(out)
}

/// Whether a change of this attribute of a mailing makes the check of its mails invalid: every
/// template and recipient attribute the fingerprint holds (all of `createMailing`'s but `name` and
/// `fourEyes`).
fn invalidates(k: &str) -> bool {
    !matches!(k, "name" | "fourEyes") && TEMPLATE_ATTRS.iter().any(|(a, _)| *a == k)
}

/// `noteChange` (hook, `hookOnly`, phase `after` of `update` of `massmail:Mailing` and of `link`
/// and `unlink` of its ends `mailbox` and `letterhead`): a change of a checked draft makes its
/// check invalid at once, so that the task `approve` gives way to `check_needed` for the author.
///
/// - The carrier `system` passes (the module's own writes), and so do values under `tasks:Task`
///   and `massmail:Preparing`, which are not the mailing's.
/// - Someone else changes a template or recipient attribute, the mailbox or the letterhead of a
///   draft (also `rendering`) whose `renderedHash` is set: in one order as the carrier, at the
///   version read right before, `renderedHash` is emptied (`rendering` becomes `draft`) and the
///   task brought in step. The next check starts over.
/// - Someone switches `fourEyes` without such a change: only the task is brought in step (its
///   subject names `four-eyes`).
///
/// It reads the state first and writes at most once per order: a second change in the same order
/// finds the fingerprint empty. It checks nothing again itself. Changes of assets, of the
/// letterhead's own values or of the mailbox's sender address do not reach it; `approve` finds
/// them by the fingerprint (`massmail.changed`).
pub fn note_change(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let id = str_param(params, "id").unwrap_or_default();
    if id.is_empty() {
        return Ok(json!({}));
    }
    let (relevant, four_eyes) = match params.get("on").and_then(Value::as_str) {
        Some("update") => {
            let (values, _) = mailing_values(params.get("op").unwrap_or(&Value::Null));
            (
                values.iter().any(|(k, _)| invalidates(k)),
                values.iter().any(|(k, _)| k == "fourEyes"),
            )
        }
        // declared for the ends `mailbox` and `letterhead` only
        Some("link" | "unlink") => (true, false),
        _ => (false, false),
    };
    if !relevant && !four_eyes {
        return Ok(json!({}));
    }
    let view = match host.get_as_system(&id) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    let Some(a) = part(&view, MAILING) else {
        return Ok(json!({}));
    };
    let status = status_of(a);
    if status != "draft" && status != "rendering" {
        return Ok(json!({}));
    }
    if !relevant || attr_str(a, "renderedHash").is_none() {
        // nothing checked to invalidate: the task follows the values as they are
        let mut out = json!({});
        // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
        task::answer(&mut out, task::sync_task(host, &id)?);
        return Ok(out);
    }
    let mut values = json!({ "renderedHash": null });
    if status == "rendering" {
        values["status"] = json!("draft");
    }
    // the mailing as it will be after this write, for the task
    let mut next = view.clone();
    if let Some(attrs) = next["parts"]
        .as_array_mut()
        .and_then(|ps| {
            ps.iter_mut()
                .find(|p| p.get("type").and_then(Value::as_str) == Some(MAILING))
        })
        .and_then(|p| p["attributes"].as_object_mut())
    {
        attrs.remove("renderedHash");
        attrs.insert("status".into(), json!("draft"));
    }
    let (task_ops, outcome) = task::plan(host, &id, &next, task::ATTACH_IN_ORDER);
    let mut ops = vec![json!({ "op": "update", "id": id, "types": { MAILING: values } })];
    ops.extend(task_ops);
    order_expecting(host, &id, &version_of(&view), ops)?;
    let mut out = json!({ "invalidated": true });
    task::answer(&mut out, outcome);
    Ok(out)
}

/// The `error_id` of an error, if it is one of JSON.
pub(crate) fn error_id_of(e: &str) -> Option<String> {
    serde_json::from_str::<Value>(e)
        .ok()?
        .get("error_id")?
        .as_str()
        .map(String::from)
}

/// Removes the mailing's generator, if it has one; true if the mailing names one, whose
/// attribute `generator` the caller then clears in its write of the mailing. A generator already
/// gone (`generator.not_found`) counts as removed; any other error aborts the caller.
pub(crate) fn remove_generator(host: &dyn Host, a: &Map<String, Value>) -> Result<bool, String> {
    let Some(g) = attr_str(a, "generator") else {
        return Ok(false);
    };
    match host.generator(&json!({ "action": "remove", "id": g })) {
        Ok(_) => Ok(true),
        Err(e) if error_id_of(&e).as_deref() == Some("generator.not_found") => Ok(true),
        Err(e) => Err(e),
    }
}

/// The second step of a stop, for a further `cancel` and for `sendBatch` at a cancelled mailing:
/// one `mail:cancelCampaign {mailbox, campaign}` in the caller's identity; when `mail` has
/// nothing left (`more` false), the mailing's generator is removed and `generator` cleared, as the
/// carrier at the version of the mailing read **after** the call. Then the task of the mailing
/// follows (detached: a cancelled mailing wants none). Answers `{mailing, status, cancelled, more,
/// task?}`.
pub(crate) fn cancel_at_mail(host: &dyn Host, m: &Loaded) -> Result<Value, String> {
    let r = host.call(
        "mail:cancelCampaign",
        &json!({ "mailbox": m.mailbox, "campaign": m.id }),
    )?;
    let mut out = cancelled_answer(&m.id, &r)?;
    if out["more"] == json!(false) && remove_generator(host, &m.attrs)? {
        // `mail` may have written the mailing meanwhile: the version from before the call is stale
        let now = host
            .get_as_system(&m.id)
            .map_err(|_| not_a_mailing(&m.id))?;
        let clear = vec![
            json!({ "op": "update", "id": m.id, "types": { MAILING: { "generator": null } } }),
        ];
        order_expecting(host, &m.id, &version_of(&now), clear)?;
    }
    // an error of the sync (a lost race) fails the whole call on purpose; see `task::sync_task`
    task::answer(&mut out, task::sync_task(host, &m.id)?);
    Ok(out)
}

/// The answer to a call that cancelled at `mail`: `{mailing, status, cancelled, more}` from the
/// answer of `mail:cancelCampaign`; an answer without them is `massmail.bad_answer`.
fn cancelled_answer(id: &str, r: &Value) -> Result<Value, String> {
    match (
        r.get("cancelled").and_then(Value::as_u64),
        r.get("more").and_then(Value::as_bool),
    ) {
        (Some(n), Some(more)) => {
            Ok(json!({ "mailing": id, "status": "cancelled", "cancelled": n, "more": more }))
        }
        _ => Err(error(
            "massmail.bad_answer",
            "the answer of mail:cancelCampaign has no cancelled and more",
            json!({ "id": id, "hint": "check the version of the module mail" }),
        )),
    }
}
