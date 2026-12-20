//! Operations of the massmail module, written against a small `Host` trait so that they can be
//! tested without the kernel. The component (`massmail-ops`) implements `Host` on the kernel's
//! connection.
//!
//! A mailing goes through these steps, each an operation:
//!
//! 1. `createMailing` stores the template (subject, body, letterhead, sender mailbox, address
//!    columns); assets (images, stylesheets, fonts, attachments) are `massmail:Asset` objects,
//!    part of the mailing or of a letterhead, written through the API.
//! 2. `loadRecipients` takes the recipient list (CSV, XLSX, ODS, JSON) in with one call (module
//!    `prepare`): a list of at most 25 rows and 256 KiB is read, loaded and checked within the
//!    call; any other gets the part `massmail:Preparing`, and `stepPrepare` reads it, checks its
//!    columns against the template and stores one row (`massmail:Delivery`) per recipient, at most
//!    40 per portion, numbered by `seq` (rows naming the same file one after the other). Rows
//!    cannot be changed once loaded: the hook `checkRow` refuses every create, change and delete
//!    of a row by anyone but the module.
//! 3. `preview` builds the mail of one row and stores nothing.
//! 4. The check, within `loadRecipients` and `prepare` for up to 25 rows, else in the portions of
//!    `stepPrepare`, builds the entry each row would hand to the module `mail` (`entry`, with the
//!    kernel's mail merge `i3cm_text::merge`) and records at the row whether it can be sent, its
//!    size and the fingerprint of its parts. It stores no message. `renderBatch` is gone.
//! 5. `approve` is the confirmation of a person: only when the list is loaded, every row was
//!    checked and none failed, with the number of mails the approver saw, by a person allowed to
//!    approve (profile `approver`; with `fourEyes` not the author, and only a mailing that names
//!    its author) who may create mails at the mailbox (`mail:importer` or `mail:clerk`). It records
//!    the fingerprints of the rows in blocks of 20 (`rowHashes`) at the approval and makes the
//!    approver the mailing's `dispatcher`. The state of a mailing (`status`, `createdBy`,
//!    `renderedHash`, `approvedBy`, …) is written by the module only: the hook `checkMailing`
//!    refuses it to everyone else, and an approved or cancelled mailing cannot be changed at all. The
//!    hook `checkApproval` lets an approval stand only together with the state `approve` writes.
//!    Unless `autoSend` is false, `approve` also creates a generator in the approver's identity
//!    that calls `sendBatch` once a minute.
//! 6. `sendBatch` (`dispatch`), called by the generator or by the person who approved, hands the
//!    next rows over to `mail:sendRendered` in one package and moves the pointer `handedSeq`
//!    behind them, in the same order of the kernel; before that it checks the rows against the
//!    approval and builds every mail again, and nothing goes out that differs from what was
//!    approved. With the last row it removes the generator.
//!
//! A list can also be prepared in portions: `prepare` attaches the part `massmail:Preparing` to
//! the mailing, and `stepPrepare`, called by the operations drone of `i3cm-drones` or by hand,
//! reads, loads and checks it portion by portion until it detaches the part; final errors of the
//! list stay at the part (`prepare`).
//!
//! While a person has to act on a mailing (a loaded list waits for its check, rows of a draft
//! failed, a checked draft waits for its approval, the hand-over stopped, rows failed at the
//! hand-over), the module attaches a `tasks:Task` to it with the responsible role and detaches it
//! when the cause is gone (`task`). The hook `noteChange` empties the fingerprint of a checked
//! draft as soon as someone changes its template, recipients, mailbox or letterhead, so that the
//! task asks for a new check; `acknowledge` accepts the rows that failed at the hand-over. The
//! schedule `watch` runs every hour as the carrier: it notices a generator that rests
//! (`handRestingSince`, the task `handover_stopped`) and brings in step the tasks no call did
//! (`watch`).
//!
//! The module never sends itself. `cancel` stops a mailing in two steps: the first call writes only
//! its status, every further call (and every `sendBatch` of the stopped mailing) cancels the mails
//! queued at `mail` with `mail:cancelCampaign` (which `mail` before 0.15 takes from the
//! `dispatcher` only) and, when nothing is left there, removes the generator; until then queued
//! mails keep going out. `progress` counts its rows by state, shows the state of its generator and,
//! on request, counts the mails at `mail`.
//!
//! Errors are JSON strings made by `error`, with an HTTP `status`; errors of the kernel and of
//! `mail` are passed on unchanged.

pub mod dispatch;
pub mod entry;
pub mod mailing;
pub mod prepare;
pub mod recipients;
pub mod task;
pub mod watch;

use serde_json::{Map, Value, json};

pub use dispatch::send_batch;
pub use mailing::{
    acknowledge, approve, cancel, check_approval, check_mailing, check_row, create_mailing,
    note_change, preview, progress, render_batch,
};
pub use prepare::{check_preparing, fail_prepare, load_recipients, prepare, step_prepare};
pub use task::sync_task;
pub use watch::watch;

pub const MAILING: &str = "massmail:Mailing";
pub const DELIVERY: &str = "massmail:Delivery";
pub const ASSET: &str = "massmail:Asset";
pub const LETTERHEAD: &str = "massmail:Letterhead";
pub const APPROVAL: &str = "massmail:Approval";
pub const MAILBOX: &str = "mail:Mailbox";

pub const LINK_DELIVERY: &str = "massmail:Delivery.mailing";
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
    /// The content of an object the caller can read.
    fn content(&self, id: &str) -> Result<Vec<u8>, String>;
    /// The content of an object, read as the carrier `system`.
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String>;
    /// Whether the caller may now do `art` (for example `write@massmail:Mailing`) at the object.
    fn may(&self, id: &str, art: &str) -> Result<bool, String>;
    /// `may` as the carrier `system`.
    fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String>;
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

/// The statuses the kernel passes on from module code; any other becomes 400.
pub const STATUSES: [u16; 4] = [400, 404, 409, 422];

/// The HTTP status of an error of this module: one of [`STATUSES`].
pub fn status(id: &str) -> u16 {
    match id {
        "massmail.not_draft"
        | "massmail.already_loaded"
        | "massmail.not_rendered"
        | "massmail.changed"
        | "massmail.count_mismatch"
        | "massmail.not_approvable"
        | "massmail.four_eyes"
        | "massmail.no_rows"
        | "massmail.render_failed_rows"
        | "massmail.mailing_fixed"
        | "massmail.not_approved"
        | "massmail.loading"
        | "massmail.module_only"
        | "massmail.not_sender"
        | "massmail.not_preparing"
        | "massmail.human_required" => 409,
        "massmail.not_a_mailing"
        | "massmail.not_dispatcher"
        | "massmail.not_readable"
        | "massmail.no_line" => 404,
        "massmail.bad_list"
        | "massmail.bad_rows"
        | "massmail.missing_columns"
        | "massmail.bad_template"
        | "massmail.render_failed"
        | "massmail.too_large"
        | "massmail.too_many_rows"
        | "massmail.list_too_large"
        | "massmail.unknown"
        | "massmail.no_sender"
        | "massmail.bad_address"
        | "massmail.no_recipient"
        | "massmail.too_many_parts"
        | "massmail.bad_answer" => 422,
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

/// The room of an object as read: the first of `rooms` (kernel 0.12), else `room`.
pub(crate) fn room_of(view: &Value) -> Option<String> {
    view.get("rooms")
        .and_then(Value::as_array)
        .and_then(|r| r.first())
        .or_else(|| view.get("room"))
        .and_then(Value::as_str)
        .map(String::from)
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
