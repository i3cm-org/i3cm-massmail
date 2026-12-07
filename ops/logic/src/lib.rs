//! Operations of the massmail module, written against a small `Host` trait so that they can be
//! tested without the kernel. The component (`massmail-ops`) implements `Host` on the kernel's
//! connection.
//!
//! A mailing goes through these steps, each an operation:
//!
//! 1. `createMailing` stores the template (subject, body, letterhead, sender mailbox, address
//!    columns); assets (images, stylesheets, fonts, attachments) are `massmail:Asset` objects,
//!    part of the mailing or of a letterhead, written through the API.
//! 2. `loadRecipients` reads the recipient list (CSV, XLSX, ODS, JSON), checks its columns
//!    against the template and stores one `massmail:Delivery` per row.
//! 3. `preview` renders one row and stores nothing.
//! 4. `renderBatch` builds the messages of pending deliveries, a limited number per call; it is
//!    called until nothing is left. The rendering itself is `i3cm_text::mail` of the kernel.
//! 5. `approve` is the confirmation before sending: only when every row was built and none
//!    failed, with the number of mails the approver saw, by a person allowed to approve (profile
//!    `approver`; with `fourEyes` not the author). It queues the deliveries, again a limited
//!    number per call. The state of a mailing (`status`, `createdBy`, `renderedHash`,
//!    `approvedBy`, …) is written by the module only: the hook `checkMailing` refuses it to
//!    everyone else, and a mailing past `rendering` cannot be changed at all.
//! 6. The SMTP drone takes queued deliveries (`sendJob`) and reports (`sent`); the module itself
//!    never sends.
//! 7. The event drone records what the mail provider reports later (`recordEvent`: bounce,
//!    complaint, delivery).
//!
//! `cancel` stops a mailing; `progress` counts its deliveries by state.
//!
//! Errors are JSON strings made by `error`, with an HTTP `status`; errors of the kernel are passed
//! on unchanged.

pub mod events;
pub mod mailing;
pub mod mime;
pub mod recipients;
pub mod send;

use serde_json::{Map, Value, json};

pub use events::record_event;
pub use mailing::{
    approve, cancel, check_mailing, create_mailing, load_recipients, preview, progress,
    render_batch,
};
pub use send::{send_job, sent};

pub const MAILING: &str = "massmail:Mailing";
pub const DELIVERY: &str = "massmail:Delivery";
pub const ASSET: &str = "massmail:Asset";
pub const LETTERHEAD: &str = "massmail:Letterhead";
pub const EVENT: &str = "massmail:Event";
pub const APPROVAL: &str = "massmail:Approval";
pub const MAILBOX: &str = "mail:Mailbox";

pub const LINK_DELIVERY: &str = "massmail:Delivery.mailing";
pub const LINK_EVENT: &str = "massmail:Event.delivery";
pub const LINK_APPROVAL: &str = "massmail:Approval.mailing";

/// The module's own room, where mailings are created unless a room is given.
pub const ROOM: &str = "massmail";

/// What the operations need from the kernel. Everything but the `*_as_system` calls acts in the
/// caller's identity, so the kernel checks every read and write against the caller's rights.
pub trait Host {
    /// One object as the kernel's object view (`parts` with attributes per type, `references`).
    fn get(&self, id: &str) -> Result<Value, String>;
    /// Objects of a type the caller can read; `filter` as in the kernel's `query`.
    fn query(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// Apply operations in the open order; returns `{local name: id}`.
    fn order(&self, ops: &Value) -> Result<Value, String>;
    /// Apply operations in the open order as the carrier `system`.
    fn order_as_system(&self, ops: &Value) -> Result<Value, String>;
    /// `get` as the carrier `system`.
    fn get_as_system(&self, id: &str) -> Result<Value, String>;
    /// `query` as the carrier `system`.
    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// The bytes behind an upload handle of the caller.
    fn upload(&self, handle: &str) -> Result<Vec<u8>, String>;
    /// Store bytes as a new upload of the carrier `system`, for an order of the carrier.
    fn put_upload_as_system(&self, data: &[u8]) -> Result<String, String>;
    /// The content of an object the caller can read.
    fn content(&self, id: &str) -> Result<Vec<u8>, String>;
    /// The content of an object, read as the carrier `system`.
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String>;
    /// Whether the caller may now do `art` (for example `write@massmail:Mailing`) at the object.
    fn may(&self, id: &str, art: &str) -> Result<bool, String>;
    /// Call an operation of a module (`ns:op`, for example `mail:sendRendered`) in the same
    /// order and the caller's identity. A failed call aborts the whole order, even when the
    /// module code catches the error.
    fn call(&self, op: &str, params: &Value) -> Result<Value, String>;
    /// The generators (time orders) of this module, in the caller's identity: `create`,
    /// `update`, `remove`, `list` as the kernel's `generator` takes them.
    fn generator(&self, request: &Value) -> Result<Value, String>;
    /// The caller's account.
    fn me(&self) -> String;
    /// Whether the caller is this module's carrier `system`.
    fn is_system(&self) -> Result<bool, String>;
    /// The rooms of this module as `{name: id}`.
    fn rooms(&self) -> Result<Value, String>;
    /// The current time.
    fn now(&self) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
    }
}

/// The HTTP status of an error of this module.
pub fn status(id: &str) -> u16 {
    match id {
        "massmail.not_draft"
        | "massmail.already_loaded"
        | "massmail.not_rendered"
        | "massmail.not_queued"
        | "massmail.changed"
        | "massmail.count_mismatch"
        | "massmail.not_approvable"
        | "massmail.four_eyes"
        | "massmail.cancelled"
        | "massmail.no_rows"
        | "massmail.render_failed_rows"
        | "massmail.mailing_fixed"
        | "massmail.not_approved" => 409,
        "massmail.human_required" => 403,
        "massmail.not_a_mailing"
        | "massmail.not_a_delivery"
        | "massmail.not_dispatcher"
        | "massmail.not_event_sink"
        | "massmail.not_readable"
        | "massmail.no_line" => 404,
        "massmail.bad_list"
        | "massmail.bad_rows"
        | "massmail.missing_columns"
        | "massmail.bad_template"
        | "massmail.render_failed"
        | "massmail.too_large"
        | "massmail.too_many_rows"
        | "massmail.no_sender"
        | "massmail.bad_address"
        | "massmail.no_recipient" => 422,
        _ => 400,
    }
}

/// A module error as the kernel expects it: JSON with `error_id`, `description`, `params`, `hint`
/// (the next step) and `status`.
pub fn error(id: &str, description: &str, params: Value) -> String {
    let mut e = json!({ "error_id": id, "description": description, "params": params, "status": status(id) });
    if let Some(h) = e["params"].get("hint").cloned() {
        e["hint"] = h;
    }
    e.to_string()
}

pub(crate) fn bad(param: &str, description: &str, hint: &str) -> String {
    error(
        "massmail.bad_params",
        description,
        json!({ "param": param, "hint": hint }),
    )
}

/// The attributes of one type of an object view.
pub(crate) fn part<'a>(view: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    view.get("parts")?
        .as_array()?
        .iter()
        .find(|p| p.get("type").and_then(Value::as_str) == Some(t))?
        .get("attributes")?
        .as_object()
}

pub(crate) fn attr_str(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .filter(|s| !s.is_empty())
}

pub(crate) fn attr_list(attrs: &Map<String, Value>, key: &str) -> Vec<String> {
    attrs
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn refs(view: &Value, end: &str) -> Vec<String> {
    view.get("references")
        .and_then(|r| r.get(end))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn str_param(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

pub(crate) fn id_param(params: &Value, hint: &str) -> Result<String, String> {
    str_param(params, "id").ok_or_else(|| bad("id", "id is required", hint))
}

/// `{items, next}` or a plain array, as the kernel's `query` answers.
pub(crate) fn items(found: &Value) -> (Vec<Value>, Option<String>) {
    match found {
        Value::Array(a) => (a.clone(), None),
        Value::Object(o) => (
            o.get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            o.get("next").and_then(Value::as_str).map(String::from),
        ),
        _ => (Vec::new(), None),
    }
}

/// RFC 3339 with seconds, UTC.
pub(crate) fn stamp(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// One line of at most `max` bytes, control characters removed (for errors and server answers).
pub(crate) fn line(s: &str, max: usize) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if out.len() > max {
        let mut cut = max;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out.trim().to_string()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
