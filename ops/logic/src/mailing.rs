//! Mailings: template, recipients, preview, rendering in batches, approval, cancelling, progress.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use i3cm_text::mail::{Assets, Format, Images, Letterhead, Rendered, Template, render};
use lettre::message::Mailbox;
use serde_json::{Map, Value, json};

use crate::mime::{Envelope, FileAttachment, Headers, build_eml, content_type_for};
use crate::recipients::{self, Row};
use crate::*;

/// Rows one `loadRecipients` stores (one order).
pub const MAX_ROWS: usize = 2000;
/// Mails one `renderBatch` builds: default and limit (the kernel takes 200 uploads per order).
pub const RENDER_BATCH: usize = 50;
pub const MAX_RENDER_BATCH: usize = 150;
/// Deliveries one `approve` or `cancel` changes: default and limit (one page of a query).
pub const QUEUE_BATCH: usize = 500;
/// Size limit of one mail after encoding, in KiB: default and the Amazon SES maximum (40 MB).
pub const DEFAULT_MAX_KB: u64 = 5 * 1024;
pub const MAX_KB: u64 = 40 * 1024;
/// The recipient list module code may read (the kernel's limit for contents is 16 MiB).
pub const MAX_LIST: usize = 16 << 20;

const STATES: [&str; 7] = [
    "pending",
    "rendered",
    "renderFailed",
    "queued",
    "sent",
    "failed",
    "cancelled",
];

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
    ("onBehalfOf", "str"),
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

fn not_a_mailing(id: &str) -> String {
    error(
        "massmail.not_a_mailing",
        "the object is not a mailing you can read",
        json!({ "id": id, "hint": "give the id of a massmail:Mailing" }),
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
    let mailbox = refs(&view, "mailbox").into_iter().next().ok_or_else(|| {
        error(
            "massmail.no_sender",
            "the mailing has no mailbox to send from",
            json!({ "id": id, "hint": "link the mailing to a mail:Mailbox (mailbox)" }),
        )
    })?;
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
    Ok(Loaded {
        id: id.to_string(),
        view,
        attrs,
        mailbox,
        letterhead,
    })
}

fn status_of(attrs: &Map<String, Value>) -> String {
    attr_str(attrs, "status").unwrap_or_else(|| "draft".into())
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
    t.text_override = attr_str(a, "text");
    t.placeholders = a
        .get("placeholders")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    t.preheader = attr_str(a, "preheader");
    t.images = match attr_str(a, "images").as_deref() {
        Some("link") => Images::Link,
        _ => Images::Embed,
    };
    t.text_only = attr_str(a, "parts").as_deref() == Some("text");
    if let Some(w) = a.get("textWidth").and_then(Value::as_u64) {
        t.text_width = (w as usize).clamp(20, 998);
    }
    if let Some((_, l)) = &m.letterhead {
        let html = attr_str(l, "html").unwrap_or_default();
        t.letterhead =
            Some(Letterhead::new(&html, attr_str(l, "txt").as_deref()).map_err(|e| bad_t(e.0))?);
    }
    Ok(t)
}

/// What a mailing renders with besides its template: assets, attachments for all, files a row may name.
pub(crate) struct Inputs {
    pub assets: Assets,
    pub attachments: Vec<FileAttachment>,
    pub files: BTreeMap<String, FileAttachment>,
    /// `name role sha256` of every input, for the fingerprint.
    pub keys: Vec<String>,
}

/// The assets of a mailing or letterhead: `ownerId` names it and the asset is linked to it
/// (`mailing` or `letterhead`); an asset that only names it is left out.
fn assets_of(
    host: &dyn Host,
    owner: &str,
    end: &str,
    system: bool,
    out: &mut Inputs,
) -> Result<(), String> {
    let filter =
        json!({ "where": format!("ownerId = '{owner}'"), "limit": 500, "references": true });
    let found = if system {
        host.query_as_system(ASSET, &filter)
    } else {
        host.query(ASSET, &filter)
    }?;
    let (list, next) = items(&found);
    if next.is_some() {
        return Err(error(
            "massmail.too_many_parts",
            "more than 500 assets",
            json!({ "id": owner, "hint": "use fewer assets" }),
        ));
    }
    for v in list {
        if !refs(&v, end).iter().any(|r| r == owner) {
            continue;
        }
        let id = v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let a = part(&v, ASSET).cloned().unwrap_or_default();
        let name = attr_str(&a, "name").ok_or_else(|| {
            error(
                "massmail.bad_template",
                "an asset has no name",
                json!({ "id": id, "hint": "give every asset the name the template uses for it" }),
            )
        })?;
        let role = attr_str(&a, "role").unwrap_or_else(|| "asset".into());
        let bytes = if system {
            host.content_as_system(&id)
        } else {
            host.content(&id)
        }?;
        let media = v
            .get("content")
            .and_then(|c| c.get("mediaType"))
            .and_then(Value::as_str)
            .map(String::from);
        out.keys
            .push(format!("{name} {role} {}", sha256_hex(&bytes)));
        let file = |bytes: Vec<u8>| {
            let filename = name.rsplit('/').next().unwrap_or("attachment").to_string();
            let mime = media
                .clone()
                .filter(|m| m != "application/octet-stream")
                .unwrap_or_else(|| content_type_for(&filename).into());
            FileAttachment {
                filename,
                bytes,
                mime,
            }
        };
        match role.as_str() {
            "attachment" => out.attachments.push(file(bytes)),
            "file" => {
                out.files.insert(name.clone(), file(bytes));
            }
            _ => out.assets.insert(name, bytes, media.clone()),
        }
    }
    Ok(())
}

pub(crate) fn inputs(host: &dyn Host, m: &Loaded, system: bool) -> Result<Inputs, String> {
    let mut out = Inputs {
        assets: Assets::default(),
        attachments: Vec::new(),
        files: BTreeMap::new(),
        keys: Vec::new(),
    };
    if let Some((l, _)) = &m.letterhead {
        assets_of(host, l, "letterhead", system, &mut out)?;
    }
    // the mailing's own assets come second and win over the letterhead's of the same name
    assets_of(host, &m.id, "mailing", system, &mut out)?;
    out.keys.sort();
    Ok(out)
}

/// A fingerprint of everything that goes into the mails: template attributes, letterhead,
/// mailbox, assets and the list. `approve` refuses when it changed since the mails were built.
pub(crate) fn fingerprint(m: &Loaded, inp: &Inputs) -> String {
    let mut s = String::new();
    for (k, _) in TEMPLATE_ATTRS {
        if *k == "name" || *k == "fourEyes" {
            continue;
        }
        s.push_str(&format!(
            "{k}={}\n",
            m.attrs.get(*k).cloned().unwrap_or(Value::Null)
        ));
    }
    s.push_str(&format!("mailbox={}\n", m.mailbox));
    if let Some((l, a)) = &m.letterhead {
        s.push_str(&format!(
            "letterhead={l} {} {}\n",
            a.get("html").cloned().unwrap_or(Value::Null),
            a.get("txt").cloned().unwrap_or(Value::Null)
        ));
    }
    s.push_str(&format!(
        "list={}\n",
        m.attrs.get("listSha256").cloned().unwrap_or(Value::Null)
    ));
    for k in &inp.keys {
        s.push_str(k);
        s.push('\n');
    }
    sha256_hex(s.as_bytes())
}

/// The sender of a mailbox: `smtpAccount`, else `account`, as an address.
pub(crate) fn sender(host: &dyn Host, m: &Loaded, system: bool) -> Result<Mailbox, String> {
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
    let address = attr_str(a, "smtpAccount")
        .or_else(|| attr_str(a, "account"))
        .unwrap_or_default();
    let name = attr_str(&m.attrs, "fromName");
    let mb = format!("<{address}>").parse::<Mailbox>().map_err(|_| {
        error("massmail.no_sender", "the mailbox has no sender address", json!({ "id": m.mailbox, "hint": "set smtpAccount (or account) of the mailbox to an address" }))
    })?;
    Ok(Mailbox::new(name, mb.email))
}

fn list_attr(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attr_list(attrs, key)
}

/// The SES tags of a delivery: they let the event drone find it again (SES replaces Message-ID).
pub fn ses_tags(mailing: &str, delivery: &str) -> String {
    format!("massmail-mailing={mailing}, massmail-delivery={delivery}")
}

/// Build the message of one row. Returns the rendered parts, the `.eml`, the Message-ID and the
/// envelope recipients.
pub(crate) fn build(
    m: &Loaded,
    t: &Template,
    inp: &Inputs,
    from: &Mailbox,
    row: &Row,
    delivery: Option<&str>,
    message_id: Option<String>,
) -> Result<(Rendered, crate::mime::Built), String> {
    let a = &m.attrs;
    let fail = |id: &str, e: String, hint: &str| error(id, &e, json!({ "hint": hint }));
    let row = recipients::sanitize(row);
    let mut rendered = render(t, &row, &inp.assets).map_err(|e| {
        fail(
            "massmail.render_failed",
            e.0,
            "fix the template, the row or the assets it names",
        )
    })?;
    let addr = |cols: &str, fixed: &str, what: &str| {
        recipients::addresses(&row, &list_attr(a, cols), &list_attr(a, fixed), what)
    };
    let mut env = Envelope {
        from: Some(from.clone()),
        on_behalf_of: match attr_str(a, "onBehalfOf") {
            Some(s) => Some(s.parse().map_err(|_| {
                fail(
                    "massmail.bad_address",
                    format!("invalid onBehalfOf `{s}`"),
                    "give one address",
                )
            })?),
            None => None,
        },
        reply_to: recipients::addresses(&Row::new(), &[], &list_attr(a, "replyTo"), "replyTo")
            .map_err(|e| fail("massmail.bad_address", e, "fix replyTo"))?,
        to: addr("toColumns", "to", "to").map_err(|e| {
            fail(
                "massmail.bad_address",
                e,
                "fix the address columns of the row",
            )
        })?,
        cc: addr("ccColumns", "cc", "cc").map_err(|e| {
            fail(
                "massmail.bad_address",
                e,
                "fix the address columns of the row",
            )
        })?,
        bcc: addr("bccColumns", "bcc", "bcc").map_err(|e| {
            fail(
                "massmail.bad_address",
                e,
                "fix the address columns of the row",
            )
        })?,
    };
    if env.to.is_empty() {
        return Err(fail(
            "massmail.no_recipient",
            "the row has no To address".into(),
            "fill the To column, or mark the row in the skip column",
        ));
    }
    let mut original = None;
    if let Some(r) = attr_str(a, "redirectTo") {
        let r: Mailbox = r.parse().map_err(|_| {
            fail(
                "massmail.bad_address",
                format!("invalid redirectTo `{r}`"),
                "give one address",
            )
        })?;
        let orig = env.rcpt().join(", ");
        rendered.subject = format!("[TEST to {orig}] {}", rendered.subject);
        original = Some(orig);
        env.to = vec![r];
        env.cc.clear();
        env.bcc.clear();
    }
    let mut attachments: Vec<FileAttachment> = inp
        .attachments
        .iter()
        .map(|f| FileAttachment {
            filename: f.filename.clone(),
            bytes: f.bytes.clone(),
            mime: f.mime.clone(),
        })
        .collect();
    if let Some(col) = attr_str(a, "attachmentColumn") {
        let v = row.get(&col).cloned().unwrap_or_default();
        if !v.is_empty() {
            let f = inp
                .files
                .get(&v)
                .or_else(|| inp.files.get(&i3cm_text::mail::normalize_name(&v)))
                .ok_or_else(|| {
                    fail(
                        "massmail.render_failed",
                        format!("the row names the file `{v}`, which is not an asset of role file"),
                        "add the file as an asset (role file) under that name",
                    )
                })?;
            attachments.push(FileAttachment {
                filename: f.filename.clone(),
                bytes: f.bytes.clone(),
                mime: f.mime.clone(),
            });
        }
    }
    let ses = attr_str(a, "sesConfigurationSet");
    let headers = Headers {
        message_id,
        date: None,
        ses_tags: match (&ses, delivery) {
            (Some(_), Some(d)) => Some(ses_tags(&m.id, d)),
            _ => None,
        },
        ses_configuration_set: ses,
        original_recipients: original,
    };
    let built = build_eml(&env, &rendered, &attachments, &headers)
        .map_err(|e| fail("massmail.render_failed", e, "check sender and recipients"))?;
    let max_kb = a
        .get("maxMailSizeKb")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MAX_KB)
        .min(MAX_KB);
    if built.eml.len() as u64 > max_kb * 1024 {
        return Err(error(
            "massmail.too_large",
            &format!(
                "the mail is {} KiB, above the limit of {max_kb} KiB",
                built.eml.len().div_ceil(1024)
            ),
            json!({ "bytes": built.eml.len(), "hint": "make attachments or images smaller, or raise maxMailSizeKb (at most 40960)" }),
        ));
    }
    Ok((rendered, built))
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
            return Err(bad(
                k,
                &format!("{k} has the wrong kind of value"),
                &format!(
                    "give {k} as {}",
                    match *kind {
                        "str" => "a string",
                        "bool" => "true or false",
                        "int" => "a whole number",
                        _ => "a list of strings",
                    }
                ),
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
    let mut a = Map::new();
    put_template_attrs(params, &mut a)?;
    if let Some(kb) = a.get("maxMailSizeKb").and_then(Value::as_u64)
        && !(1..=MAX_KB).contains(&kb)
    {
        return Err(bad(
            "maxMailSizeKb",
            "maxMailSizeKb is out of range",
            "from 1 to 40960 (40 MB, the Amazon SES limit)",
        ));
    }
    if list_attr(&a, "toColumns").is_empty() && list_attr(&a, "to").is_empty() {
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
    let t = template(&probe)?;
    let fields = t.fields().map_err(|e| {
        error(
            "massmail.bad_template",
            &e.0,
            json!({ "hint": "fix the template (MiniJinja: {{ Column }})" }),
        )
    })?;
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

/// `loadRecipients {id, upload, filename?, mediaType?, format?, delimiter?, sheet?}`: reads the
/// list, checks its columns against the template, stores it as the mailing's content and one
/// delivery per row (state `pending`). Only for a mailing in `draft` without deliveries; the
/// caller needs write on the mailing; the deliveries are written by the carrier.
pub fn load_recipients(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    if status_of(&m.attrs) != "draft" {
        return Err(error(
            "massmail.not_draft",
            "recipients are loaded only into a draft",
            json!({ "id": id, "status": status_of(&m.attrs), "hint": "create a new mailing" }),
        ));
    }
    if !host.may(&id, "write@massmail:Mailing")? {
        return Err(error(
            "rights.denied",
            "you may not change this mailing",
            json!({ "id": id, "hint": "ask its author" }),
        ));
    }
    if m.attrs.get("rows").and_then(Value::as_u64).is_some() {
        return Err(error(
            "massmail.already_loaded",
            "the mailing has its recipients already",
            json!({ "id": id, "hint": "create a new mailing for another list" }),
        ));
    }
    let handle = str_param(params, "upload").ok_or_else(|| {
        bad(
            "upload",
            "upload is required",
            "upload the list first (POST /v1/uploads) and give its handle",
        )
    })?;
    let bytes = host.upload(&handle)?;
    if bytes.len() > MAX_LIST {
        return Err(error(
            "massmail.too_many_rows",
            "the list is larger than 16 MiB",
            json!({ "hint": "split the list into several mailings" }),
        ));
    }
    let filename = str_param(params, "filename").unwrap_or_else(|| "recipients.csv".into());
    let media = str_param(params, "mediaType");
    let format = str_param(params, "format")
        .unwrap_or_else(|| recipients::detect_format(&filename, media.as_deref()).into());
    let delimiter = str_param(params, "delimiter").and_then(|d| d.chars().next());
    let table = recipients::read_table(
        &bytes,
        &format,
        delimiter,
        str_param(params, "sheet").as_deref(),
    )
    .map_err(|e| {
        error(
            "massmail.bad_list",
            &e,
            json!({ "hint": "fix the list: the header in the first line, one recipient per line" }),
        )
    })?;
    let t = template(&m)?;
    let fields = t.fields().map_err(|e| {
        error(
            "massmail.bad_template",
            &e.0,
            json!({ "hint": "fix the template" }),
        )
    })?;
    let a = &m.attrs;
    let mut missing: Vec<String> = fields
        .iter()
        .filter(|f| !table.columns.contains(f))
        .cloned()
        .collect();
    for k in ["toColumns", "ccColumns", "bccColumns"] {
        missing.extend(
            list_attr(a, k)
                .into_iter()
                .filter(|c| !table.columns.contains(c)),
        );
    }
    for k in ["skipColumn", "attachmentColumn"] {
        if let Some(c) = attr_str(a, k)
            && !table.columns.contains(&c)
        {
            missing.push(c);
        }
    }
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        return Err(error(
            "massmail.missing_columns",
            &format!("the list lacks the column(s) {}", missing.join(", ")),
            json!({ "columns": missing, "hint": "add these columns to the list, or change the template and the column settings" }),
        ));
    }
    let skip = attr_str(a, "skipColumn");
    let mut rows = Vec::new();
    let mut skipped = 0u64;
    let mut bad_rows = Vec::new();
    for (line, row) in &table.rows {
        if let Some(c) = &skip
            && row.get(c).is_some_and(|v| recipients::is_skip_value(v))
        {
            skipped += 1;
            continue;
        }
        let row = recipients::sanitize(row);
        let check = (|| -> Result<Vec<String>, String> {
            let env = Envelope {
                to: recipients::addresses(
                    &row,
                    &list_attr(a, "toColumns"),
                    &list_attr(a, "to"),
                    "to",
                )?,
                cc: recipients::addresses(
                    &row,
                    &list_attr(a, "ccColumns"),
                    &list_attr(a, "cc"),
                    "cc",
                )?,
                bcc: recipients::addresses(
                    &row,
                    &list_attr(a, "bccColumns"),
                    &list_attr(a, "bcc"),
                    "bcc",
                )?,
                ..Default::default()
            };
            if env.to.is_empty() {
                return Err("no To address".into());
            }
            Ok(env.rcpt())
        })();
        match check {
            Ok(rcpt) => rows.push((*line, row, rcpt)),
            Err(e) => bad_rows.push(format!("line {line}: {e}")),
        }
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
    let room = m
        .view
        .get("room")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "massmail.bad_params",
                "the room of the mailing is unknown",
                json!({ "id": id, "hint": "read the mailing through the kernel" }),
            )
        })?;
    let count = rows.len() as u64;
    let list_sha = sha256_hex(&bytes);
    // the list as the mailing's content, by the caller; deliveries by the carrier
    host.order(&json!([
        { "op": "content", "id": id, "mediaType": media.clone().unwrap_or_else(|| match format.as_str() {
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".into(),
            "ods" => "application/vnd.oasis.opendocument.spreadsheet".into(),
            "json" => "application/json".into(),
            _ => "text/csv".into(),
        }), "filename": filename, "upload": handle },
    ]))?;
    let mut ops = Vec::with_capacity(rows.len() * 2 + 1);
    for (i, (line, row, rcpt)) in rows.into_iter().enumerate() {
        let r = format!("d{i}");
        let values: Map<String, Value> = row
            .into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect();
        ops.push(json!({ "op": "create", "ref": r, "room": room, "types": { DELIVERY: {
            "mailingId": id, "line": line, "values": Value::Object(values).to_string(), "rcpt": rcpt, "status": "pending" } } }));
        ops.push(json!({ "op": "link", "reference": LINK_DELIVERY, "from": r, "to": id }));
    }
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: {
        "columns": table.columns, "rows": count, "skipped": skipped, "listSha256": list_sha, "status": "draft" } } }));
    host.order_as_system(&Value::Array(ops))?;
    Ok(
        json!({ "mailing": id, "rows": count, "skipped": skipped, "columns": table.columns, "fields": fields }),
    )
}

fn delivery_values(attrs: &Map<String, Value>) -> Row {
    attr_str(attrs, "values")
        .and_then(|s| serde_json::from_str::<Map<String, Value>>(&s).ok())
        .map(|m| {
            m.into_iter()
                .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// `preview {id, line?, row?}`: the mail of one row as it would be built, without storing
/// anything: `{subject, html, text, eml (base64), rcpt, warnings, bytes}`. `line` picks a
/// delivery by its line in the list (default: the first), `row` gives values of its own.
pub fn preview(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let row: Row = match params.get("row").and_then(Value::as_object) {
        Some(r) => r
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_str()
                        .map(String::from)
                        .unwrap_or_else(|| v.to_string()),
                )
            })
            .collect(),
        None => {
            let line = params.get("line").and_then(Value::as_u64);
            let w = match line {
                Some(l) => format!("mailingId = '{id}' and line = {l}"),
                None => format!("mailingId = '{id}'"),
            };
            let found = host.query(
                DELIVERY,
                &json!({ "where": w, "limit": if line.is_some() { 1 } else { 500 } }),
            )?;
            let (list, _) = items(&found);
            let first = list
                .iter()
                .filter_map(|v| part(v, DELIVERY))
                .min_by_key(|a| a.get("line").and_then(Value::as_u64).unwrap_or(u64::MAX))
                .ok_or_else(|| error("massmail.no_line", "no such row", json!({ "id": id, "line": line, "hint": "load the recipients first, or give row" })))?;
            delivery_values(first)
        }
    };
    let t = template(&m)?;
    let inp = inputs(host, &m, false)?;
    let from = sender(host, &m, false)?;
    let (r, built) = build(&m, &t, &inp, &from, &row, Some("preview"), None)?;
    Ok(json!({
        "subject": r.subject, "html": r.html, "text": r.text, "eml": B64.encode(&built.eml),
        "rcpt": built.rcpt, "bytes": built.eml.len(), "warnings": r.warnings,
    }))
}

fn limit_param(params: &Value, default: usize, max: usize) -> Result<usize, String> {
    match params.get("limit") {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| *n >= 1)
            .map(|n| (n as usize).min(max))
            .ok_or_else(|| {
                bad(
                    "limit",
                    "limit must be a whole number above 0",
                    &format!("at most {max}"),
                )
            }),
    }
}

/// `renderBatch {id, limit?}`: builds the messages of up to `limit` (50, at most 150) pending
/// deliveries and stores each as the delivery's content (`rendered`, with Message-ID and
/// subject) or records why it failed (`renderFailed`). Call it until `left` is 0. The caller
/// needs write on the mailing and read on its mailbox; deliveries are written by the carrier.
pub fn render_batch(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let limit = limit_param(params, RENDER_BATCH, MAX_RENDER_BATCH)?;
    let m = load(host, &id, false)?;
    let st = status_of(&m.attrs);
    if st != "draft" && st != "rendering" {
        return Err(error(
            "massmail.not_draft",
            "only a mailing not yet approved is built",
            json!({ "id": id, "status": st, "hint": "create a new mailing" }),
        ));
    }
    if !host.may(&id, "write@massmail:Mailing")? {
        return Err(error(
            "rights.denied",
            "you may not change this mailing",
            json!({ "id": id, "hint": "ask its author" }),
        ));
    }
    if m.attrs.get("rows").and_then(Value::as_u64).is_none() {
        return Err(error(
            "massmail.no_rows",
            "the mailing has no recipients yet",
            json!({ "id": id, "hint": "call loadRecipients first" }),
        ));
    }
    let t = template(&m)?;
    let inp = inputs(host, &m, false)?;
    let from = sender(host, &m, false)?;
    let fp = fingerprint(&m, &inp);
    // a change since the last batch: what was built so far no longer matches, start again
    let restart = attr_str(&m.attrs, "renderedHash").is_some_and(|h| h != fp);
    if restart {
        reset_rendered(host, &id)?;
    }
    let found = host.query_as_system(
        DELIVERY,
        &json!({ "where": format!("mailingId = '{id}' and status = 'pending'"), "limit": limit }),
    )?;
    let (list, _) = items(&found);
    let domain = from.email.domain().to_string();
    let mut ops = Vec::new();
    let (mut ok, mut failed) = (0u64, 0u64);
    for v in &list {
        let did = v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let a = part(v, DELIVERY).cloned().unwrap_or_default();
        let row = delivery_values(&a);
        // stable per delivery and mailing state, so a repeated batch writes the same id
        let mid = format!(
            "massmail.{}@{domain}",
            &sha256_hex(format!("{did} {fp}").as_bytes())[..32]
        );
        match build(&m, &t, &inp, &from, &row, Some(&did), Some(mid)) {
            Ok((r, built)) => {
                let handle = host.put_upload_as_system(&built.eml)?;
                ops.push(json!({ "op": "content", "id": did, "mediaType": "message/rfc822", "filename": format!("{did}.eml"), "upload": handle }));
                let mut u = json!({ "status": "rendered", "messageId": built.message_id, "subject": r.subject, "bytes": built.eml.len(), "rcpt": built.rcpt, "renderError": Value::Null });
                u["warnings"] = if r.warnings.is_empty() {
                    Value::Null
                } else {
                    json!(line(&r.warnings.join("; "), 2000))
                };
                ops.push(json!({ "op": "update", "id": did, "types": { DELIVERY: u } }));
                ok += 1;
            }
            Err(e) => {
                let ev: Value = serde_json::from_str(&e).unwrap_or(Value::Null);
                let msg = ev
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or(&e)
                    .to_string();
                ops.push(json!({ "op": "update", "id": did, "types": { DELIVERY: { "status": "renderFailed", "renderError": line(&msg, 2000) } } }));
                failed += 1;
            }
        }
    }
    let left_q = host.query_as_system(DELIVERY, &json!({ "where": format!("mailingId = '{id}' and status = 'pending'"), "limit": limit + 1 }))?;
    let left = (items(&left_q).0.len() as u64).saturating_sub(list.len() as u64);
    ops.push(json!({ "op": "update", "id": id, "types": { MAILING: { "status": if left == 0 { "draft" } else { "rendering" }, "renderedHash": fp } } }));
    host.order_as_system(&Value::Array(ops))?;
    let mut out = json!({ "mailing": id, "rendered": ok, "failed": failed, "left": left });
    if restart {
        out["restarted"] = json!(true);
    }
    Ok(out)
}

/// Back to `pending` for every built or failed delivery (the template changed).
fn reset_rendered(host: &dyn Host, id: &str) -> Result<(), String> {
    loop {
        let found = host.query_as_system(DELIVERY, &json!({ "where": format!("mailingId = '{id}' and (status = 'rendered' or status = 'renderFailed')"), "limit": QUEUE_BATCH }))?;
        let (list, _) = items(&found);
        if list.is_empty() {
            return Ok(());
        }
        let ops: Vec<Value> = list
            .iter()
            .filter_map(|v| v.get("id").and_then(Value::as_str))
            .map(|d| json!({ "op": "update", "id": d, "types": { DELIVERY: { "status": "pending", "renderError": Value::Null, "messageId": Value::Null } } }))
            .collect();
        host.order_as_system(&Value::Array(ops))?;
        if list.len() < QUEUE_BATCH {
            return Ok(());
        }
    }
}

fn count(host: &dyn Host, id: &str, state: &str) -> Result<u64, String> {
    let mut n = 0u64;
    let mut after: Option<String> = None;
    loop {
        let mut f =
            json!({ "where": format!("mailingId = '{id}' and status = '{state}'"), "limit": 500 });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let found = host.query_as_system(DELIVERY, &f)?;
        let (list, next) = items(&found);
        n += list.len() as u64;
        match next {
            Some(nx) if !list.is_empty() => after = Some(nx),
            _ => return Ok(n),
        }
    }
}

/// `progress {id}`: the deliveries of a mailing by state, and its own state.
pub fn progress(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let mut by = Map::new();
    for s in STATES {
        by.insert(s.into(), json!(count(host, &id, s)?));
    }
    Ok(
        json!({ "mailing": id, "status": status_of(&m.attrs), "rows": m.attrs.get("rows"), "deliveries": by }),
    )
}

/// The caller's account if it is the account of a person (`base:PersonAccount`), read as the
/// carrier. Agents and drones have other account types.
fn person(host: &dyn Host) -> Result<Option<String>, String> {
    let me = host.me();
    // the carrier reads accounts (profile `keeper`); an error here is the kernel's, not "no person"
    let view = host.get_as_system(&me)?;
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
fn approver(host: &dyn Host, id: &str) -> Result<String, String> {
    let Some(me) = person(host)? else {
        return Err(error(
            "massmail.human_required",
            "only a person can approve a mailing",
            json!({ "id": id, "hint": "let a person with the profile massmail:approver approve it" }),
        ));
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

/// `approve {id, count}`: the confirmation before sending. Only when every delivery was built and
/// none failed, nothing changed since (template, letterhead, assets, list, mailbox), `count` is
/// the number of mails, and the caller is a person who may approve (profile `approver`; with
/// `fourEyes` not the author). Queues up to 500 deliveries per call; call again until `left` is 0.
pub fn approve(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    let me = approver(host, &id)?;
    let st = status_of(&m.attrs);
    if st == "approved" {
        return queue_more(host, &id);
    }
    if st != "draft" {
        return Err(error(
            "massmail.not_approvable",
            "the mailing cannot be approved now",
            json!({ "id": id, "status": st, "hint": "build all mails first (renderBatch until left is 0)" }),
        ));
    }
    let given = params.get("count").and_then(Value::as_u64).ok_or_else(|| {
        bad(
            "count",
            "count is required",
            "give the number of mails you checked (progress: rendered)",
        )
    })?;
    let pending = count(host, &id, "pending")?;
    let failed = count(host, &id, "renderFailed")?;
    if pending > 0 || failed > 0 {
        return Err(error(
            "massmail.render_failed_rows",
            "not every mail was built",
            json!({ "pending": pending, "renderFailed": failed, "hint": "fix the failed rows (renderError) and build again; nothing is sent while one row fails" }),
        ));
    }
    let rendered = count(host, &id, "rendered")?;
    if rendered == 0 {
        return Err(error(
            "massmail.no_rows",
            "there is nothing to send",
            json!({ "id": id, "hint": "load recipients and build the mails" }),
        ));
    }
    if given != rendered {
        return Err(error(
            "massmail.count_mismatch",
            "the number of mails is not the one you gave",
            json!({ "given": given, "rendered": rendered, "hint": "check the mailing again and give the current number" }),
        ));
    }
    let inp = inputs(host, &m, false)?;
    if attr_str(&m.attrs, "renderedHash").as_deref() != Some(fingerprint(&m, &inp).as_str()) {
        return Err(error(
            "massmail.changed",
            "the mailing changed after its mails were built",
            json!({ "id": id, "hint": "build the mails again (renderBatch) and check them" }),
        ));
    }
    if m.attrs.get("fourEyes").and_then(Value::as_bool) == Some(true)
        && attr_str(&m.attrs, "createdBy").as_deref() == Some(me.as_str())
    {
        return Err(error(
            "massmail.four_eyes",
            "the author may not approve this mailing",
            json!({ "id": id, "hint": "ask another person with the right to approve" }),
        ));
    }
    // the approval is the caller's own object: the kernel checks the right to approve
    let room = m
        .view
        .get("room")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let now = stamp(host.now());
    host.order(&json!([
        { "op": "create", "ref": "a", "room": room, "types": { APPROVAL: { "mailingId": id, "count": rendered, "fingerprint": attr_str(&m.attrs, "renderedHash"), "at": now } } },
        { "op": "link", "reference": LINK_APPROVAL, "from": "a", "to": id },
    ]))?;
    // the state changes only if the mailing is still the one checked above
    let version = m.view.get("_version").cloned().unwrap_or(Value::Null);
    let update = json!([{ "op": "update", "id": id, "types": { MAILING: { "status": "approved", "approvedBy": me, "approvedAt": now } } }]);
    if version.is_null() {
        host.order_as_system(&update)?;
    } else {
        host.order_as_system(&json!({ "ops": update, "expectVersions": { &id: version } }))?;
    }
    let mut out = queue_more(host, &id)?;
    out["approved"] = json!(rendered);
    Ok(out)
}

/// Queues the next built deliveries of an approved mailing: only with an approval of the
/// mailing's current fingerprint (`massmail.not_approved` otherwise).
fn queue_more(host: &dyn Host, id: &str) -> Result<Value, String> {
    let m = load(host, id, true)?;
    let fp = attr_str(&m.attrs, "renderedHash");
    let found = host.query_as_system(
        APPROVAL,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": 100 }),
    )?;
    let approved = status_of(&m.attrs) == "approved"
        && fp.is_some()
        && items(&found).0.iter().any(|a| {
            part(a, APPROVAL).is_some_and(|p| attr_str(p, "fingerprint") == fp)
                && refs(a, "mailing").iter().any(|r| r == id)
        });
    if !approved {
        return Err(error(
            "massmail.not_approved",
            "the mailing has no approval of its current state",
            json!({ "id": id, "hint": "approve it (approve with count)" }),
        ));
    }
    let found = host.query_as_system(DELIVERY, &json!({ "where": format!("mailingId = '{id}' and status = 'rendered'"), "limit": QUEUE_BATCH }))?;
    let (list, _) = items(&found);
    let now = stamp(host.now());
    let ops: Vec<Value> = list
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .map(|d| json!({ "op": "update", "id": d, "types": { DELIVERY: { "status": "queued", "queuedAt": now } } }))
        .collect();
    let n = ops.len() as u64;
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    // counted after the write: what is still built and not queued
    let left = if n as usize == QUEUE_BATCH {
        count(host, id, "rendered")?
    } else {
        0
    };
    Ok(json!({ "mailing": id, "queued": n, "left": left }))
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
];

/// `checkMailing` (hook, `hookOnly`): the state of a mailing is the module's. For everyone but the
/// carrier `system`:
/// - create: `status` only `draft`, `createdBy` only the caller, no other state attribute;
/// - update: no state attribute, `fourEyes` not switched off, and only while the mailing is in
///   `draft` or `rendering` (an approved or cancelled mailing is fixed);
/// - link or unlink of `mailbox` or `letterhead`: only while the mailing is in `draft` or
///   `rendering`.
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
    let values = params
        .get("op")
        .and_then(|o| o.get("types"))
        .and_then(|t| t.get(MAILING))
        .and_then(Value::as_object);
    let current = |host: &dyn Host| -> Result<Option<Map<String, Value>>, String> {
        match host.get_as_system(&id) {
            Ok(v) => Ok(part(&v, MAILING).cloned()),
            // created in the same order and not there yet, or deleted: nothing to protect
            Err(e) if e.contains("object.not_found") => Ok(None),
            Err(e) => Err(e),
        }
    };
    let editable = |a: &Map<String, Value>| matches!(status_of(a).as_str(), "draft" | "rendering");
    match params.get("on").and_then(Value::as_str) {
        Some("create") => {
            let Some(v) = values else {
                return Ok(json!({}));
            };
            if v.get("status").is_some_and(|s| s != "draft") {
                return Err(fixed("a new mailing is a draft"));
            }
            if v.get("createdBy")
                .is_some_and(|c| c.as_str() != Some(host.me().as_str()))
            {
                return Err(fixed("createdBy is the account that creates the mailing"));
            }
            if let Some(k) = STATE_ATTRS
                .iter()
                .find(|k| !matches!(**k, "status" | "createdBy") && v.contains_key(**k))
            {
                return Err(fixed(&format!("{k} is written by the module only")));
            }
        }
        Some("update") => {
            let Some(v) = values else {
                return Ok(json!({}));
            };
            if let Some(k) = STATE_ATTRS.iter().find(|k| v.contains_key(**k)) {
                return Err(fixed(&format!("{k} is written by the module only")));
            }
            if let Some(cur) = current(host)? {
                if !editable(&cur) {
                    return Err(fixed(
                        "the mailing is approved or cancelled and cannot change",
                    ));
                }
                if cur.get("fourEyes").and_then(Value::as_bool) == Some(true)
                    && v.get("fourEyes").is_some_and(|f| f.as_bool() != Some(true))
                {
                    return Err(fixed("fourEyes cannot be switched off"));
                }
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

/// `cancel {id}`: stops a mailing. Deliveries not yet sent become `cancelled` (up to 500 per call;
/// call again until `left` is 0); what the drone sends meanwhile is still reported.
pub fn cancel(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
    if !host.may(&id, "write@massmail:Mailing")? {
        return Err(error(
            "rights.denied",
            "you may not change this mailing",
            json!({ "id": id, "hint": "ask its author" }),
        ));
    }
    let mut ops = Vec::new();
    if status_of(&m.attrs) != "cancelled" {
        ops.push(
            json!({ "op": "update", "id": id, "types": { MAILING: { "status": "cancelled" } } }),
        );
    }
    let found = host.query_as_system(DELIVERY, &json!({ "where": format!("mailingId = '{id}' and (status = 'queued' or status = 'rendered' or status = 'pending' or status = 'renderFailed')"), "limit": QUEUE_BATCH }))?;
    let (list, _) = items(&found);
    for d in list
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str))
    {
        ops.push(
            json!({ "op": "update", "id": d, "types": { DELIVERY: { "status": "cancelled" } } }),
        );
    }
    let n = list.len();
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    // counted after the write: what is still to cancel
    let mut left = 0;
    if n == QUEUE_BATCH {
        for st in ["queued", "rendered", "pending", "renderFailed"] {
            left += count(host, &id, st)?;
        }
    }
    Ok(json!({ "mailing": id, "cancelled": n, "left": left }))
}
