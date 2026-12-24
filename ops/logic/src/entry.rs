//! The mail of one row, built in one place for `preview` and the preparation.
//!
//! The mail merge (`i3cm_text::merge`) fills subject and body from the row and builds the parts
//! (HTML, text, images); it has no I/O, clock or randomness, so the same inputs give the same
//! parts. The entry adds the recipients, the headers, the attachments and two numbers: its size
//! as `mail` counts it, and `partsHash`, the fingerprint of everything the mail is made of.
//! [`original`] turns an entry into the finished message (`message/rfc822`) that the preparation
//! hands to `mail:compose`; `mail` does not build it again.

use std::cell::RefCell;
use std::collections::BTreeMap;

use i3cm_text::compose::{self, Address, Assets, InlineImage, Message, Parts, normalize_name};
use i3cm_text::merge::{self, Template};
use serde_json::{Map, Value, json};

use crate::mailing::Loaded;
use crate::recipients::{self, Row};
use crate::*;

/// The size limit of one mail (after the size rule of `mail`).
pub const MAX_ENTRY_BYTES: usize = 2_097_152;
/// Recipients (To, Cc, Bcc) of one entry.
pub const MAX_RECIPIENTS: usize = 100;
/// Images of one entry.
pub const MAX_IMAGES: usize = 100;
/// Attachments of one entry: those of the mailing and the file of the row.
pub const MAX_ATTACHMENTS: usize = 50;
/// Length of the header with the original recipients of a test mail.
pub const MAX_ORIGINAL_RECIPIENTS: usize = 900;
/// Bytes of the assets (roles `asset` and `attachment`) of a mailing and its letterhead together.
/// Every call that builds mails reads and hashes all of them, so this bounds the work of a call
/// before its first mail.
pub const MAX_INPUT_BYTES: u64 = 8 << 20;

pub const HEADER_SES_CONFIGURATION_SET: &str = "X-SES-CONFIGURATION-SET";
pub const HEADER_SES_TAGS: &str = "X-SES-MESSAGE-TAGS";
pub const HEADER_ORIGINAL_RECIPIENTS: &str = "X-Massmail-Original-Recipients";

/// An asset with content as the module reads it from the kernel, without its bytes.
#[derive(Clone, Debug)]
pub(crate) struct FileRef {
    pub id: String,
    pub name: String,
    pub media_type: String,
    /// The media type at the content as the kernel gives it (`null` when it has none): what
    /// `mail` writes into the mail.
    pub content_type: Value,
    /// The file name of the content: the name the attachment has in the mail.
    pub filename: Option<String>,
    pub size: u64,
}

/// Files read in a call, by asset id: their digest and bytes.
type ReadCache = BTreeMap<String, (Digest, std::rc::Rc<Vec<u8>>)>;

/// What the mails of a mailing are built from besides template and row.
pub(crate) struct Inputs {
    pub assets: Assets,
    /// Assets of role `attachment`, ordered by name, with their bytes: attached to every mail.
    pub attachments: Vec<(FileRef, Digest, Vec<u8>)>,
    /// Assets of role `file` by their normalized name; read only when a row names one.
    pub files: BTreeMap<String, FileRef>,
    /// Bytes of the assets read so far (roles `asset` and `attachment`).
    bytes: u64,
    system: bool,
    read: RefCell<ReadCache>,
}

/// Length and SHA-256 of the bytes of an attachment, computed once per call.
#[derive(Clone, Debug)]
pub(crate) struct Digest {
    pub len: usize,
    pub sha256: String,
}

impl Digest {
    fn of(bytes: &[u8]) -> Self {
        Digest {
            len: bytes.len(),
            sha256: sha256_hex(bytes),
        }
    }
}

impl Inputs {
    /// Length, SHA-256 and bytes of a file asset, read and hashed once per call.
    pub fn file_bytes(
        &self,
        host: &dyn Host,
        f: &FileRef,
    ) -> Result<(Digest, std::rc::Rc<Vec<u8>>), String> {
        if let Some(d) = self.read.borrow().get(&f.id) {
            return Ok(d.clone());
        }
        let b = if self.system {
            host.content_as_system(&f.id)
        } else {
            host.content(&f.id)
        }?;
        let d = (Digest::of(&b), std::rc::Rc::new(b));
        self.read.borrow_mut().insert(f.id.clone(), d.clone());
        Ok(d)
    }
}

fn file_ref(v: &Value, name: &str) -> FileRef {
    let c = v.get("content").cloned().unwrap_or(Value::Null);
    FileRef {
        id: v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        name: name.to_string(),
        media_type: c
            .get("mediaType")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| i3cm_text::compose::media_type_for(name).to_string()),
        content_type: c.get("mediaType").cloned().unwrap_or(Value::Null),
        filename: c
            .get("filename")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from),
        size: c.get("size").and_then(Value::as_u64).unwrap_or(0),
    }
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
        let f = file_ref(&v, &name);
        if role == "file" {
            // not read here: only the rows that name it read it
            out.files.insert(normalize_name(&name), f);
            continue;
        }
        let too_large = |total: u64| {
            error(
                "massmail.too_many_parts",
                &format!(
                    "the assets of the mailing and its letterhead are larger than {} bytes together",
                    MAX_INPUT_BYTES
                ),
                json!({ "id": owner, "asset": id, "bytes": total, "limit": MAX_INPUT_BYTES, "hint": "make images, stylesheets, fonts and attachments smaller, or use fewer" }),
            )
        };
        // the size the kernel gives first, so that nothing above the limit is read at all
        if out.bytes + f.size > MAX_INPUT_BYTES {
            return Err(too_large(out.bytes + f.size));
        }
        let bytes = if system {
            host.content_as_system(&id)
        } else {
            host.content(&id)
        }?;
        out.bytes += bytes.len() as u64;
        if out.bytes > MAX_INPUT_BYTES {
            return Err(too_large(out.bytes));
        }
        match role.as_str() {
            "attachment" => {
                out.attachments.retain(|(o, _, _)| o.name != name);
                let d = Digest::of(&bytes);
                out.attachments.push((f, d, bytes));
            }
            _ => out.assets.insert(name, bytes, Some(f.media_type)),
        }
    }
    Ok(())
}

/// The inputs of a mailing: the letterhead's assets, then the mailing's own, which win over the
/// letterhead's of the same name.
pub(crate) fn inputs(host: &dyn Host, m: &Loaded, system: bool) -> Result<Inputs, String> {
    let mut out = Inputs {
        assets: Assets::default(),
        attachments: Vec::new(),
        files: BTreeMap::new(),
        bytes: 0,
        system,
        read: RefCell::new(BTreeMap::new()),
    };
    if let Some((l, _, _)) = &m.letterhead {
        assets_of(host, l, "letterhead", system, &mut out)?;
    }
    assets_of(host, &m.id, "mailing", system, &mut out)?;
    out.attachments.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Ok(out)
}

/// One attachment of an entry: the asset, its file name in the mail, the media type at its
/// content, length and SHA-256 of its bytes, and the bytes.
pub(crate) struct Attached {
    pub id: String,
    pub filename: String,
    pub content_type: Value,
    pub media_type: String,
    pub digest: Digest,
    pub bytes: std::rc::Rc<Vec<u8>>,
}

/// The mail of one row, before it is a message.
pub(crate) struct Entry {
    pub subject: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub html: Option<String>,
    pub text: String,
    pub images: Vec<InlineImage>,
    /// Headers of the mail besides those the builder writes.
    pub headers: Vec<(String, String)>,
    /// Attachments of the call: those of the mailing, then the file of the row.
    pub attachments: Vec<Attached>,
    /// The normalized name of the file (role `file`) the row names.
    pub file: Option<String>,
    pub warnings: Vec<String>,
    /// The size as `mail` counts it: 4·⌈n/3⌉ over HTML, text, every image and every attachment.
    pub size: usize,
    pub parts_hash: String,
}

/// 4·⌈n/3⌉: the length of `n` bytes in base64.
pub fn b64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

/// The SES tags of a mail: they name the mailing (`campaign`) and the row (`key`), so that an
/// event can be matched to its mail.
pub fn ses_tags(campaign: &str, key: &str) -> String {
    format!("massmail-mailing={campaign}, massmail-delivery={key}")
}

/// Whether a value can stand in an SES tag (and in the key of `mail`): ASCII letters, digits, `_`
/// and `-`, at least one and fewer than 256 characters. It never holds `|`, the separator of
/// `campaignSlot` at `mail`.
pub fn tag_value_ok(v: &str) -> bool {
    !v.is_empty()
        && v.len() < 256
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The original recipients of a test mail, cut at an address boundary to at most `max` bytes.
fn original_recipients(rcpt: &[String], max: usize) -> String {
    let mut out = String::new();
    for a in rcpt {
        let add = if out.is_empty() { a.len() } else { a.len() + 2 };
        if out.len() + add > max {
            break;
        }
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(a);
    }
    out
}

fn fail(id: &str, description: &str, hint: &str) -> String {
    error(id, description, json!({ "hint": hint }))
}

fn render_failed(description: &str, hint: &str) -> String {
    fail("massmail.render_failed", description, hint)
}

/// Whether a file name can be written in a filter expression (`file = '<name>'`).
fn filter_safe(name: &str) -> bool {
    !name.is_empty()
        && !name
            .chars()
            .any(|c| c == '\'' || c == '\\' || c.is_control())
}

fn is_svg(media_type: &str, filename: &str) -> bool {
    media_type.eq_ignore_ascii_case("image/svg+xml")
        || filename.to_ascii_lowercase().ends_with(".svg")
}

/// Build the mail of one row. `key` is its campaign key at `mail` (the line of the row).
/// Everything `mail` would refuse for this mail is an error here.
pub(crate) fn build(
    host: &dyn Host,
    m: &Loaded,
    t: &Template,
    inp: &Inputs,
    row: &Row,
    key: &str,
) -> Result<Entry, String> {
    let a = &m.attrs;
    let row = recipients::sanitize(row);
    let data = Value::Object(
        row.iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect::<Map<_, _>>(),
    );
    let r = merge::render(t, &data, &inp.assets).map_err(|e| {
        render_failed(
            &e.message,
            "fix the template, the row or the assets it names",
        )
    })?;
    let mut subject = r.subject;
    if subject.trim().is_empty() {
        return Err(render_failed(
            "the subject is empty",
            "fill the value the subject uses, or change the subject",
        ));
    }
    let addr = |cols: &str, fixed: &str, what: &str| {
        recipients::addresses(&row, &attr_list(a, cols), &attr_list(a, fixed), what).map_err(|e| {
            fail(
                "massmail.bad_address",
                &e,
                "fix the address columns of the row",
            )
        })
    };
    let (mut to, mut cc, mut bcc) = (
        addr("toColumns", "to", "to")?,
        addr("ccColumns", "cc", "cc")?,
        addr("bccColumns", "bcc", "bcc")?,
    );
    if to.is_empty() {
        return Err(fail(
            "massmail.no_recipient",
            "the row has no To address",
            "fill the To column, or mark the row in the skip column",
        ));
    }
    if to.len() + cc.len() + bcc.len() > MAX_RECIPIENTS {
        return Err(render_failed(
            "more than 100 recipients",
            "give at most 100 addresses per row",
        ));
    }
    // `campaign` (the mailing) and `key` (the row) go to `mail` and into the SES tags: never `|`,
    // the separator of `campaignSlot` at `mail`, nor anything else an SES tag cannot hold
    if let Some(v) = [m.id.as_str(), key].into_iter().find(|v| !tag_value_ok(v)) {
        return Err(render_failed(
            &format!("`{v}` cannot be the campaign or key of a mail"),
            "the ids of the mailing and its rows must be ASCII letters, digits, _ and -, shorter than 256 characters",
        ));
    }
    let mut headers = Vec::new();
    // the order of the headers is part of `partsHash`: tags first, then the original recipients
    if let Some(set) = attr_str(a, "sesConfigurationSet") {
        if set.chars().any(|c| c.is_control() && c != '\t') {
            return Err(render_failed(
                "sesConfigurationSet holds a control character",
                "give the name of the configuration set on one line",
            ));
        }
        headers.push((HEADER_SES_CONFIGURATION_SET.to_string(), set));
        headers.push((HEADER_SES_TAGS.to_string(), ses_tags(&m.id, key)));
    }
    if let Some(r) = attr_str(a, "redirectTo") {
        if !recipients::address_ok(&r) {
            return Err(fail(
                "massmail.bad_address",
                &format!("invalid redirectTo `{r}`"),
                "give one address",
            ));
        }
        let original = recipients::rcpt(&[&to, &cc, &bcc]);
        subject = format!("[TEST to {}] {subject}", original.join(", "));
        headers.push((
            HEADER_ORIGINAL_RECIPIENTS.to_string(),
            original_recipients(&original, MAX_ORIGINAL_RECIPIENTS),
        ));
        to = vec![r];
        cc.clear();
        bcc.clear();
    }
    if let Some((n, _)) = headers
        .iter()
        .find(|(_, v)| v.chars().any(|c| c.is_control() && c != '\t'))
    {
        return Err(render_failed(
            &format!("the header {n} holds a control character"),
            "remove line breaks and control characters from the values the header is made of",
        ));
    }
    let parts = r.parts;
    if parts.images.len() > MAX_IMAGES {
        return Err(render_failed(
            "more than 100 images",
            "use fewer images, or link them",
        ));
    }
    if let Some(i) = parts
        .images
        .iter()
        .find(|i| is_svg(&i.media_type, &i.filename))
    {
        return Err(render_failed(
            &format!("image {}: SVG images are not sent", i.filename),
            "use a PNG or JPEG image instead",
        ));
    }
    let mut warnings = parts.warnings;
    let mut attachments: Vec<Attached> = Vec::new();
    for (i, (f, digest, bytes)) in inp.attachments.iter().enumerate() {
        // as `mail` names an attachment without a file name: by its place in the call
        let filename = match &f.filename {
            Some(n) => n.clone(),
            None => {
                warnings.push(format!(
                    "attachment {}: no file name at its content",
                    f.name
                ));
                format!("attachment-{}", i + 1)
            }
        };
        if filename != f.name {
            warnings.push(format!(
                "attachment {} is named {filename} in the mail",
                f.name
            ));
        }
        attachments.push(Attached {
            id: f.id.clone(),
            filename,
            content_type: f.content_type.clone(),
            media_type: f.media_type.clone(),
            digest: digest.clone(),
            bytes: std::rc::Rc::new(bytes.clone()),
        });
    }
    let mut file = None;
    if let Some(col) = attr_str(a, "attachmentColumn") {
        let v = row.get(&col).cloned().unwrap_or_default();
        if !v.is_empty() {
            let f = inp.files.get(&normalize_name(&v)).ok_or_else(|| {
                render_failed(
                    &format!("the row names the file `{v}`, which is not an asset of role file"),
                    "add the file as an asset (role file) under that name",
                )
            })?;
            let norm = normalize_name(&f.name);
            if !filter_safe(&norm) {
                return Err(render_failed(
                    &format!("the file name `{}` cannot be used", f.name),
                    "rename the asset without quotes, backslashes and control characters",
                ));
            }
            let filename = f.filename.clone().ok_or_else(|| {
                render_failed(
                    &format!("the file `{}` has no file name at its content", f.name),
                    "upload the file again with its file name",
                )
            })?;
            if filename != f.name {
                warnings.push(format!("file {} is named {filename} in the mail", f.name));
            }
            // a file above the size limit is not read: its mail could not be handed over anyway
            if b64_len(f.size as usize) > MAX_ENTRY_BYTES {
                return Err(error(
                    "massmail.too_large",
                    &format!("the file `{}` is too large for a mail", f.name),
                    json!({ "bytes": b64_len(f.size as usize), "limit": MAX_ENTRY_BYTES, "hint": "make the file smaller" }),
                ));
            }
            let (digest, bytes) = inp.file_bytes(host, f)?;
            attachments.push(Attached {
                id: f.id.clone(),
                filename,
                content_type: f.content_type.clone(),
                media_type: f.media_type.clone(),
                digest,
                bytes,
            });
            file = Some(norm);
        }
    }
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(render_failed(
            "more than 50 attachments",
            "attach fewer files",
        ));
    }
    let size = parts.html.as_ref().map_or(0, |h| b64_len(h.len()))
        + b64_len(parts.text.len())
        + parts
            .images
            .iter()
            .map(|i| b64_len(i.bytes.len()))
            .sum::<usize>()
        + attachments
            .iter()
            .map(|f| b64_len(f.digest.len))
            .sum::<usize>();
    let max_kb = a
        .get("maxMailSizeKb")
        .and_then(Value::as_u64)
        .unwrap_or(crate::mailing::DEFAULT_MAX_KB);
    let max = ((max_kb as usize) * 1024).min(MAX_ENTRY_BYTES);
    if size > max {
        return Err(error(
            "massmail.too_large",
            &format!("the mail is {size} bytes after encoding, above the limit of {max}"),
            json!({ "bytes": size, "limit": max, "hint": "make attachments or images smaller" }),
        ));
    }
    let parts_hash = sha256_hex(
        json!([
            subject,
            to,
            cc,
            bcc,
            parts.text,
            parts.html,
            parts
                .images
                .iter()
                .map(|i| json!([i.cid, i.filename, i.media_type, sha256_hex(&i.bytes)]))
                .collect::<Vec<_>>(),
            attachments
                .iter()
                .map(|f| json!([f.id, f.filename, f.content_type, f.digest.sha256]))
                .collect::<Vec<_>>(),
            headers
                .iter()
                .map(|(n, v)| json!([n, v]))
                .collect::<Vec<_>>(),
        ])
        .to_string()
        .as_bytes(),
    );
    Ok(Entry {
        subject,
        to,
        cc,
        bcc,
        html: parts.html,
        text: parts.text,
        images: parts.images,
        headers,
        attachments,
        file,
        warnings,
        size,
        parts_hash,
    })
}

/// The finished message of an entry: `From` the sender address of the mailbox with `fromName`,
/// `Reply-To`, the recipients, the subject, `date` (seconds since 1970) and `message_id`; blind
/// copies are envelope recipients only.
pub(crate) fn original(
    e: &Entry,
    m: &Loaded,
    sender: &str,
    date: i64,
    message_id: &str,
) -> Result<Vec<u8>, String> {
    let a = &m.attrs;
    let from = match attr_str(a, "fromName") {
        Some(n) => Address::named(n, sender),
        None => Address::new(sender),
    };
    let mut msg = Message::new(from, e.subject.clone(), date, message_id);
    msg.reply_to = attr_list(a, "replyTo")
        .into_iter()
        .map(Address::new)
        .collect();
    msg.to = e.to.iter().map(Address::new).collect();
    msg.cc = e.cc.iter().map(Address::new).collect();
    msg.bcc = e.bcc.iter().map(Address::new).collect();
    msg.headers = e.headers.clone();
    let parts = Parts {
        html: e.html.clone(),
        text: e.text.clone(),
        images: e.images.clone(),
        warnings: Vec::new(),
    };
    let files: Vec<compose::Attachment> = e
        .attachments
        .iter()
        .map(|f| compose::Attachment {
            name: f.filename.clone(),
            media_type: Some(f.media_type.clone()),
            data: f.bytes.as_ref().clone(),
        })
        .collect();
    compose::build(&msg, &parts, &files).map_err(|err| {
        render_failed(
            &err.message,
            "fix the sender, the recipients or the headers of the mail",
        )
    })
}
