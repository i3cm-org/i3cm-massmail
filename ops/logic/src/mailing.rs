//! Mailings: the template, reading it, its fingerprint, creating one, the list it is prepared
//! from, `preview` and `progress`.

use i3cm_text::merge::{Format, Images, Letterhead, Template};
use serde_json::{Map, Value, json};

use crate::entry;
use crate::recipients::{self, Row};
use crate::state::State;
use crate::*;

/// Rows of one mailing: a longer list is `massmail.list_too_large` (split it).
pub const MAX_ROWS: usize = 5000;
/// Size limit of one mail in KiB (after the size rule of `mail`): default and maximum.
pub const DEFAULT_MAX_KB: u64 = 2048;
pub const MAX_KB: u64 = 2048;
/// The recipient list module code may read (the kernel's limit for contents is 16 MiB).
pub const MAX_LIST: usize = 16 << 20;
/// Characters of `fromName`, as `mail` keeps one line.
pub const MAX_FROM_NAME: usize = 2000;

/// Attributes of `massmail:Mailing` that `createMailing` takes, with their kind.
pub(crate) const TEMPLATE_ATTRS: &[(&str, &str)] = &[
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

/// Attributes of mailings of 0.3.0 and earlier: kept for frozen mailings, written by the module
/// only (the upgrade empties them at open mailings).
pub(crate) const LEGACY_ATTRS: &[&str] = &[
    "status",
    "createdBy",
    "columns",
    "rows",
    "skipped",
    "listSha256",
    "renderedHash",
    "checkedSeq",
    "approvedBy",
    "approvedAt",
    "dispatcher",
    "sender",
    "loaded",
    "listOptions",
    "handedSeq",
    "handedAt",
    "generator",
    "checkFailed",
    "failedRows",
    "failedAckAt",
    "handRestingSince",
    "taskDue",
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

/// A mailing as read for building its mails.
pub(crate) struct Loaded {
    pub id: String,
    pub view: Value,
    pub attrs: Map<String, Value>,
    pub mailbox: String,
    /// The letterhead: id, attributes and version.
    pub letterhead: Option<(String, Map<String, Value>, Value)>,
    /// The recipient list (`massmail:RecipientList`).
    pub list: Option<String>,
}

/// Read a mailing (as the caller, or as the carrier with `system`).
pub(crate) fn load(host: &dyn Host, id: &str, system: bool) -> Result<Loaded, String> {
    let view = if system {
        host.get_as_system(id)
    } else {
        host.get(id)
    }
    .map_err(|_| not_a_mailing(id))?;
    from_view(host, view, system)
}

/// Read a mailing as the caller, also without a linked mailbox (see [`from_view_any_mailbox`]).
pub(crate) fn load_any_mailbox(host: &dyn Host, id: &str) -> Result<Loaded, String> {
    let view = host.get(id).map_err(|_| not_a_mailing(id))?;
    from_view_any_mailbox(host, view, false)
}

/// Why the upgrade left a mailing of an older version waiting, and when it last tried:
/// `{reason, at}`, or null.
pub(crate) fn upgrade_waiting(a: &Map<String, Value>) -> Value {
    match attr_str(a, "upgradeWaiting") {
        Some(r) => json!({ "reason": r, "at": a.get("upgradeWaitingAt") }),
        None => Value::Null,
    }
}

/// A mailing from its view; reads the letterhead.
pub(crate) fn from_view(host: &dyn Host, view: Value, system: bool) -> Result<Loaded, String> {
    from_view_in(host, view, system, true)
}

/// A mailing from its view, also without a linked mailbox (`mailbox` empty then): for
/// discarding, which goes by the mailboxes its mails name.
pub(crate) fn from_view_any_mailbox(
    host: &dyn Host,
    view: Value,
    system: bool,
) -> Result<Loaded, String> {
    from_view_in(host, view, system, false)
}

fn from_view_in(
    host: &dyn Host,
    view: Value,
    system: bool,
    need_mailbox: bool,
) -> Result<Loaded, String> {
    let id = id_of(&view);
    let attrs = part(&view, MAILING)
        .cloned()
        .ok_or_else(|| not_a_mailing(&id))?;
    // a mailing of an older version the upgrade has not brought over yet (something of it still
    // queued at mail): nothing works on it until the hourly check has
    if attrs.get("status").is_some_and(|s| !s.is_null())
        && view.get("frozen").and_then(Value::as_bool) != Some(true)
    {
        return Err(error(
            "massmail.upgrade_pending",
            "the mailing is of an older version and not brought over yet",
            json!({ "id": id, "waiting": upgrade_waiting(&attrs), "hint": "wait until mail sent or withdrew its mails; the hourly check brings it over" }),
        ));
    }
    let mailbox = match refs(&view, "mailbox").into_iter().next() {
        Some(mb) => mb,
        // the kernel hides a reference whose other end the reader may not read: the carrier
        // reads every mailbox, so a mailbox it sees is one the caller may not read
        None if !system
            && host
                .get_as_system(&id)
                .is_ok_and(|v| !refs(&v, "mailbox").is_empty()) =>
        {
            return Err(error(
                "massmail.not_readable",
                "you cannot read the mailbox of the mailing",
                json!({ "id": id, "hint": "ask for read on the mailbox (mail:mailboxUser)" }),
            ));
        }
        None if !need_mailbox => String::new(),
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
        Some(l) => Some(read_letterhead(host, &l, system)?),
    };
    let list = refs(&view, "list").into_iter().next();
    Ok(Loaded {
        id,
        view,
        attrs,
        mailbox,
        letterhead,
        list,
    })
}

fn read_letterhead(
    host: &dyn Host,
    l: &str,
    system: bool,
) -> Result<(String, Map<String, Value>, Value), String> {
    let v = if system {
        host.get_as_system(l)
    } else {
        host.get(l)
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
    Ok((l.to_string(), a, version_of(&v)))
}

/// The version of an object as read, for `expectVersions`.
pub(crate) fn version_of(view: &Value) -> Value {
    view.get("_version").cloned().unwrap_or(Value::Null)
}

/// An order of the carrier that applies only if the object is still at the version read.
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

/// The time a step of the operations drone spends at most on the writes of a portion, counted
/// from the start of the call (the kernel ends a call, the end of its order included, after 10
/// seconds). A write at `mail` runs `mail`'s hooks of each operation within that order call
/// (about a second per mail when handed over on a busy host), so a portion stops starting new
/// ones once it is spent. Transaction hooks run after the module returns and are not clocked.
pub const STEP_MS: i64 = 3000;

/// Whether `ms` milliseconds have not passed since `began`.
pub(crate) fn in_time(host: &dyn Host, began: chrono::DateTime<chrono::Utc>, ms: i64) -> bool {
    (host.now() - began).num_milliseconds() < ms
}

/// Runs `groups` as orders of the carrier, one after the other, while [`STEP_MS`] have not passed
/// since `began`, at least one. The kernel checks an expected version only for an object the
/// order locks, so the first order holds the mailing `id` (`hold`: locked until the end of the
/// call's order, nothing written) bound to the version `version` read before: a write committed
/// in between refuses it (`version.changed`). The closing order of the step names the version
/// again ([`order_expecting`]). Answers how many ran.
pub(crate) fn orders_in_time(
    host: &dyn Host,
    id: &str,
    version: &Value,
    groups: Vec<Vec<Value>>,
    began: chrono::DateTime<chrono::Utc>,
) -> Result<usize, String> {
    let mut n = 0;
    for g in groups {
        if n > 0 && !in_time(host, began, STEP_MS) {
            break;
        }
        if n == 0 {
            let mut ops = vec![json!({ "op": "hold", "id": id })];
            ops.extend(g);
            order_expecting(host, id, version, ops)?;
        } else {
            host.order_as_system(&Value::Array(g))?;
        }
        n += 1;
    }
    Ok(n)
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
    if let Some((_, l, _)) = &m.letterhead {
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

/// The fingerprint of the inputs of a mailing, read as the carrier: the template attributes, the
/// mailbox, id and version of the letterhead and of the list, and id and version of every asset of
/// the mailing and of its letterhead. It reads no mail and no content. `Prepared.input` keeps the
/// value of the preparation; when it differs now, the mailing is "changed".
pub(crate) fn input_fingerprint(host: &dyn Host, m: &Loaded) -> Result<String, String> {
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
    let letterhead = m.letterhead.as_ref().map(|(l, _, v)| json!([l, v]));
    let list = match &m.list {
        None => Value::Null,
        Some(l) => {
            let v = host.get_as_system(l)?;
            json!([l, version_of(&v)])
        }
    };
    let mut assets = Vec::new();
    for owner in
        std::iter::once(m.id.as_str()).chain(m.letterhead.as_ref().map(|(l, _, _)| l.as_str()))
    {
        // as the preparation reads them: `ownerId` names the owner and the asset hangs at it
        let f =
            json!({ "where": format!("ownerId = '{owner}'"), "limit": 500, "references": true });
        let (found, next) = items(&host.query_as_system(ASSET, &f)?);
        if next.is_some() {
            return Err(error(
                "massmail.too_many_parts",
                "more than 500 assets",
                json!({ "id": owner, "hint": "use fewer assets" }),
            ));
        }
        assets.extend(
            found
                .iter()
                .filter(|a| {
                    refs(a, "mailing")
                        .iter()
                        .chain(refs(a, "letterhead").iter())
                        .any(|r| r == owner)
                })
                .map(|a| json!([id_of(a), version_of(a)]).to_string()),
        );
    }
    assets.sort();
    Ok(sha256_hex(
        json!([template, m.mailbox, letterhead, list, assets])
            .to_string()
            .as_bytes(),
    ))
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

/// The module room's id.
pub(crate) fn module_room(host: &dyn Host) -> Result<String, String> {
    host.rooms()?
        .get(ROOM)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| {
            error(
                "massmail.bad_params",
                "the module room is missing",
                json!({ "hint": "activate the module in the tenant: its room massmail is missing" }),
            )
        })
}

/// The room the module creates the list and the progress of a mailing in: the room of the
/// mailing when the view names one, else the module room.
pub(crate) fn room_of_mailing(host: &dyn Host, m: &Loaded) -> Result<String, String> {
    match room_of(&m.view) {
        Some(r) => Ok(r),
        None => module_room(host),
    }
}

/// `createMailing {name, mailbox, subject, body, letterhead?, room?, …template attributes}`:
/// a draft, in the caller's identity (needs create on `massmail:Mailing`).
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
            "leave it out: the mail names the sender address of the mailbox",
        ));
    }
    let mut a = Map::new();
    put_template_attrs(params, &mut a)?;
    check_call_values(a.iter().map(|(k, v)| (k.as_str(), v)))?;
    if attr_list(&a, "toColumns").is_empty() && attr_list(&a, "to").is_empty() {
        return Err(bad(
            "toColumns",
            "no To address",
            "name the address column of the list in toColumns",
        ));
    }
    let mailbox = str_param(params, "mailbox").unwrap_or_default();
    let letterhead = str_param(params, "letterhead");
    let room = match str_param(params, "room") {
        Some(r) => r,
        None => module_room(host)?,
    };
    // check the template, the sender and the letterhead before storing anything
    let probe = Loaded {
        id: "new".into(),
        view: Value::Null,
        attrs: a.clone(),
        mailbox: mailbox.clone(),
        letterhead: match &letterhead {
            None => None,
            Some(l) => Some(read_letterhead(host, l, false)?),
        },
        list: None,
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

/// The values of a mailing that `mail` would refuse or change: `replyTo` only plain addresses,
/// `fromName` one line without control characters, at most 2000 characters
/// (`massmail.bad_params`); `maxMailSizeKb` from 1 to 2048. `null` is no value.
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
            "maxMailSizeKb"
                if !v.is_null() && !v.as_u64().is_some_and(|kb| (1..=MAX_KB).contains(&kb)) =>
            {
                return Err(bad(
                    "maxMailSizeKb",
                    "maxMailSizeKb is out of range",
                    "from 1 to 2048 (2 MiB, the limit of one mail of the module mail)",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

/// How a list is read: the options it was taken in with (kept at the list as `options`).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ListOptions {
    pub format: String,
    pub delimiter: Option<char>,
    pub sheet: Option<String>,
    pub filename: Option<String>,
    pub media_type: Option<String>,
}

impl ListOptions {
    pub(crate) fn to_json(&self) -> String {
        json!({
            "format": self.format,
            "delimiter": self.delimiter.map(String::from),
            "sheet": self.sheet,
            "filename": self.filename,
            "mediaType": self.media_type,
        })
        .to_string()
    }

    pub(crate) fn from_json(s: &str) -> Self {
        let o: Map<String, Value> = serde_json::from_str(s).unwrap_or_default();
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
            filename,
            media_type,
        }
    }
}

/// An error of the list as a whole, said without anything of its content: the author mends it by
/// taking another list in. It is no failure of the work.
#[derive(Debug, Clone)]
pub struct ListError {
    pub id: String,
    pub description: String,
}

impl ListError {
    pub(crate) fn new(id: &str, description: impl Into<String>) -> Self {
        ListError {
            id: id.into(),
            description: line(&description.into(), 1000),
        }
    }
    /// As kept at `Preparing.listError`: `<error_id>: <description>`.
    pub fn text(&self) -> String {
        format!("{}: {}", self.id, self.description)
    }
}

/// One row of a list: its line and values (sanitized), and whether the skip column leaves it out.
#[derive(Debug, Clone)]
pub(crate) struct ListRow {
    pub line: usize,
    pub row: Row,
    pub skipped: bool,
}

/// A list that cannot be read, said without anything of its content.
fn unreadable(format: &str, e: &str) -> ListError {
    let after = e
        .strip_prefix("CSV line ")
        .or_else(|| e.strip_prefix("line "));
    let line_no = after
        .and_then(|r| r.split(':').next())
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    let mut d = format!("the list cannot be read as {format}");
    if let Some(n) = line_no {
        d.push_str(&format!(" (line {n})"));
    } else if e.ends_with("appears twice in the header") || e == "the recipient list is empty" {
        d.push_str(&format!(" ({e})"));
    }
    d.push_str("; check the format, the sheet and the delimiter");
    ListError::new("massmail.bad_list", d)
}

/// The rows of a list in the order of their lines, or an error of the list as a whole: it cannot
/// be read, a column the template or the column settings name is missing, it has no row, or more
/// than [`MAX_ROWS`].
pub(crate) fn list_rows(
    m: &Loaded,
    bytes: &[u8],
    opts: &ListOptions,
) -> Result<Result<Vec<ListRow>, ListError>, String> {
    if bytes.len() > MAX_LIST {
        return Ok(Err(ListError::new(
            "massmail.list_too_large",
            "the list is larger than 16 MiB; split it into several mailings",
        )));
    }
    let table =
        match recipients::read_table(bytes, &opts.format, opts.delimiter, opts.sheet.as_deref()) {
            Ok(t) => t,
            Err(e) => return Ok(Err(unreadable(&opts.format, &e))),
        };
    let a = &m.attrs;
    let fields = fields(&template(m)?)?;
    let skip = attr_str(a, "skipColumn");
    let named: Vec<String> = fields
        .iter()
        .cloned()
        .chain(attr_list(a, "toColumns"))
        .chain(attr_list(a, "ccColumns"))
        .chain(attr_list(a, "bccColumns"))
        .chain(skip.clone())
        .chain(attr_str(a, "attachmentColumn"))
        .collect();
    let mut missing: Vec<String> = named
        .into_iter()
        .filter(|c| !table.columns.contains(c))
        .collect();
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        return Ok(Err(ListError::new(
            "massmail.missing_columns",
            format!(
                "the list lacks the column(s) {}; add them, or change the template and the column settings",
                missing.join(", ")
            ),
        )));
    }
    let rows: Vec<ListRow> = table
        .rows
        .iter()
        .map(|(l, row)| ListRow {
            line: *l,
            skipped: skip
                .as_ref()
                .is_some_and(|c| row.get(c).is_some_and(|v| recipients::is_skip_value(v))),
            row: recipients::sanitize(row),
        })
        .collect();
    if rows.is_empty() {
        return Ok(Err(ListError::new(
            "massmail.no_rows",
            "the list has no recipient",
        )));
    }
    if rows.len() > MAX_ROWS {
        return Ok(Err(ListError::new(
            "massmail.list_too_large",
            format!(
                "{} rows, at most {MAX_ROWS} per mailing; split the list into several mailings",
                rows.len()
            ),
        )));
    }
    Ok(Ok(rows))
}

/// The bytes and reading options of the list of a mailing, read as the carrier (or the caller).
pub(crate) fn read_list(
    host: &dyn Host,
    list: &str,
    system: bool,
) -> Result<(Vec<u8>, ListOptions), String> {
    let v = if system {
        host.get_as_system(list)
    } else {
        host.get(list)
    }?;
    let opts = part(&v, LIST)
        .and_then(|a| attr_str(a, "options"))
        .map(|s| ListOptions::from_json(&s))
        .unwrap_or_else(|| ListOptions::from_json("{}"));
    let bytes = if system {
        host.content_as_system(list)
    } else {
        host.content(list)
    }?;
    Ok((bytes, opts))
}

/// `preview {id, line?, row?}`: the mail of one row as it would be built, without storing
/// anything: `{subject, html, text, images, to, cc, bcc, attachments, size, warnings,
/// fingerprint}` (`fingerprint` that of the prepared mails, to name in `approve`). `line`
/// picks a row of the list by its line (default: the first row), `row` gives values of its own.
pub fn preview(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let m = load(host, &id, false)?;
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
            let no_line = |line: Option<u64>| {
                error(
                    "massmail.no_line",
                    "no such row",
                    json!({ "id": m.id, "line": line, "hint": "take a list in first, or give row" }),
                )
            };
            let line = params.get("line").and_then(Value::as_u64);
            let list = m.list.clone().ok_or_else(|| no_line(line))?;
            let (bytes, opts) = read_list(host, &list, false)?;
            let rows = list_rows(&m, &bytes, &opts)?.map_err(|e| {
                error(
                    &e.id,
                    &e.description,
                    json!({ "id": m.id, "hint": "take another list in" }),
                )
            })?;
            let r = match line {
                Some(l) => rows.into_iter().find(|r| r.line as u64 == l),
                None => rows.into_iter().next(),
            }
            .ok_or_else(|| no_line(line))?;
            (r.row, r.line.to_string())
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
        "file": e.file, "size": e.size, "warnings": e.warnings,
        "fingerprint": part(&m.view, PREPARED).and_then(|p| p.get("fingerprint")).cloned(),
    }))
}

/// Rows without a mail that `progress` shows.
pub const SHOWN_ROWS: usize = 100;

/// Whether a preparation of the mailing left anything behind: a mail (`massmail:Recipient`) or a
/// row without a mail (`massmail:Row`), read as the carrier.
pub(crate) fn rows_made(host: &dyn Host, id: &str) -> Result<bool, String> {
    for t in [RECIPIENT, ROW] {
        let found = host.query_as_system(
            t,
            &json!({ "where": format!("mailingId = '{id}'"), "limit": 1 }),
        )?;
        if !items(&found).0.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The progress object of a mailing (`massmail:Progress`), read as the carrier.
pub(crate) fn progress_of(host: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    let found = host.query_as_system(
        PROGRESS,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": 1 }),
    )?;
    Ok(items(&found).0.into_iter().next())
}

/// The operations that write the progress of a mailing outside its work: create the object the
/// first time, update it after.
pub(crate) fn progress_ops(
    host: &dyn Host,
    m: &Loaded,
    job: &str,
    done: u64,
    total: u64,
) -> Result<Vec<Value>, String> {
    let values = json!({ "mailingId": m.id, "job": job, "done": done, "total": total, "at": stamp(host.now()) });
    Ok(match progress_of(host, &m.id)? {
        Some(p) => vec![json!({ "op": "update", "id": id_of(&p), "types": { PROGRESS: values } })],
        None => {
            vec![
                json!({ "op": "create", "ref": "progress", "room": room_of_mailing(host, m)?, "types": { PROGRESS: values } }),
            ]
        }
    })
}

/// Whether the caller is a person (an account of type `base:PersonAccount`), read as the carrier.
pub(crate) fn person(host: &dyn Host) -> Result<Option<String>, String> {
    let me = host.me();
    // the carrier reads accounts of persons only (profile `keeper`): an account it cannot see is
    // no person; any other error is the kernel's
    let view = match host.get_as_system(&me) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") || e.contains("rights.denied") => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    Ok(has(&view, "base:PersonAccount").then_some(me))
}

/// `progress {id}`: the state of a mailing and its numbers, as the caller reads it: `state`, the
/// preparation (`prepared`: total, skippedRows, errorRows; `preparing`: done, total, `listError`), the
/// hand-over (`handOver`: done), the stop (`stopping`: final), the close (`closed`), the last work
/// (`progress`: job, done, total, at), the rows that became no mail (`rows`: line, `skipped` or
/// `error`, the first [`SHOWN_ROWS`] by id, `rowsMore` when there are more) and the module's task
/// (`task`: kind, role, status).
pub fn progress(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let view = host.get(&id).map_err(|_| not_a_mailing(&id))?;
    if !has(&view, MAILING) {
        return Err(not_a_mailing(&id));
    }
    let id = id_of(&view);
    // a mailing of an older version not brought over yet: why it waits
    if let Some(a) = part(&view, MAILING)
        && a.get("status").is_some_and(|s| !s.is_null())
        && view.get("frozen").and_then(Value::as_bool) != Some(true)
    {
        return Ok(json!({ "mailing": id, "state": "upgrade_pending",
            "upgradeWaiting": upgrade_waiting(a) }));
    }
    // a mailbox or letterhead the caller cannot read is refused; one that is gone makes a
    // prepared mailing "changed", as for its task
    if let Err(e) = from_view(host, view.clone(), false)
        && matches!(
            error_id_of(&e).as_deref(),
            Some("massmail.not_readable" | "massmail.upgrade_pending")
        )
    {
        return Err(e);
    }
    let s = crate::task::state_now(host, &view)?;
    let list = refs(&view, "list").into_iter().next();
    let pick = |t: &str, keys: &[&str]| {
        part(&view, t).map(|a| {
            Value::Object(
                keys.iter()
                    .filter_map(|k| a.get(*k).map(|v| ((*k).to_string(), v.clone())))
                    .collect(),
            )
        })
    };
    let progress = progress_of(host, &id)?.and_then(|p| part(&p, PROGRESS).cloned());
    // the rows that became no mail, as the caller reads them: left out (`skipped`) or not built
    // (`error`)
    let (found, next) = items(&host.query(
        ROW,
        &json!({ "where": format!("mailingId = '{id}'"), "limit": SHOWN_ROWS }),
    )?);
    let mut rows: Vec<Value> = found
        .iter()
        .filter_map(|v| part(v, ROW))
        .map(|r| {
            let mut o = json!({ "line": r.get("line") });
            for k in ["skipped", "error"] {
                if let Some(x) = r.get(k) {
                    o[k] = x.clone();
                }
            }
            o
        })
        .collect();
    rows.sort_by_key(|r| r["line"].as_u64());
    Ok(json!({
        "mailing": id,
        "state": s.key(),
        "frozen": view.get("frozen").cloned().unwrap_or(Value::Bool(false)),
        "list": list,
        "preparing": pick(PREPARING, &["since", "done", "total", "listError"]),
        "prepared": pick(PREPARED, &["at", "total", "skippedRows", "errorRows", "fingerprint"]),
        "discarding": pick(DISCARDING, &["then", "since", "phase"]),
        "approved": pick(APPROVED, &["at"]),
        "handOver": pick(HANDOVER, &["since", "done"]),
        "stopping": pick(STOPPING, &["at", "final"]),
        "closed": pick(CLOSED, &["at", "reason", "mails", "handed", "sent", "failed", "cancelled", "skippedRows", "errorRows", "closedAt", "closedBy"]),
        "progress": progress,
        "rows": rows,
        "rowsMore": next.is_some() && !found.is_empty(),
        "task": crate::task::shown(&view),
        "open": s != State::Closed,
    }))
}
