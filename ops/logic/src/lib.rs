//! Operations and hooks of the massmail module, written against a small `Host` trait so that they
//! can be tested without the kernel. The component (`massmail-ops`) implements `Host` on the
//! kernel's connection and dispatches by name through [`operation`].
//!
//! A mailing is a template (subject, body, letterhead, sender mailbox, address columns) and a
//! recipient list (`massmail:RecipientList`). Its state is not a field: it follows from the
//! subtypes attached to it ([`state`]):
//!
//! 1. `acceptList` takes a list in and attaches `massmail:Preparing`. The operations drone (or a
//!    person by hand) calls `stepPrepare` portion by portion: every row becomes one mail of the
//!    module `mail`, built here as a finished message and created with `mail:compose` in the
//!    mailbox of the mailing (campaign = the mailing's id, campaign key = the line), carrying the
//!    subtype `massmail:Recipient`. A row left out by the skip column, and a row that cannot be
//!    built, becomes no mail but a `massmail:Row` of the mailing (with the reason or the error).
//!    The last portion attaches `massmail:Prepared` with the numbers and the fingerprint and
//!    detaches `Preparing`. The author may leave out a row (`skip`) or take one in again
//!    (`unskip`) while the mailing is prepared and not approved.
//! 2. A person approves (`approve`): a `massmail:Approval` in the caller's identity; the module
//!    attaches `massmail:Approved` and `massmail:HandOver`.
//! 3. The drone calls `stepHandOver` portion by portion: every mail gets the
//!    order `mail:SendOrder`. From then on sending belongs to `mail`.
//! 4. `massmail:Stopping` (attached by `stop` or directly) pauses the campaign at `mail`;
//!    detaching it resumes. With `final` the drone cancels the campaign in sections
//!    (`stepCancel`) and the mailing is closed (`massmail:Closed`).
//! 5. The hourly schedule `watch` closes a mailing whose mails are all out, freezes a closed one
//!    once its author confirmed the closing (`confirmClose`), and brings tasks in step with changes it alone sees.
//!
//! `massmail:Discarding` (by `discard` or directly) removes the prepared mails again and leads
//! back to a draft, to a new preparation, or to deleting the mailing. Nothing is deleted while a
//! live reference from outside points to it: the module asks the kernel first, as the carrier
//! ([`references`]).
//!
//! Tasks for people (`tasks:Task`) are written by the object hook `syncTask` as the module's
//! carrier whenever a subtype is attached or detached or the template changes, and by the
//! operations and `watch` where no hook runs; the transaction hook `checkTask` only checks that
//! the task fits the state at the end of every order.
//!
//! Errors are JSON strings made by [`error`], with an HTTP `status`; errors of the kernel and of
//! `mail` are passed on unchanged.

pub mod discard;
pub mod entry;
pub mod handover;
pub mod hooks;
pub mod mailing;
pub mod prepare;
pub mod recipients;
pub mod references;
pub mod rows;
pub mod state;
pub mod stop;
pub mod task;
pub mod upgrade;
pub mod watch;

use serde_json::{Map, Value, json};

pub const MAILING: &str = "massmail:Mailing";
pub const ASSET: &str = "massmail:Asset";
pub const LETTERHEAD: &str = "massmail:Letterhead";
pub const APPROVAL: &str = "massmail:Approval";
pub const LIST: &str = "massmail:RecipientList";
pub const PROGRESS: &str = "massmail:Progress";
pub const PREPARING: &str = "massmail:Preparing";
pub const PREPARED: &str = "massmail:Prepared";
pub const DISCARDING: &str = "massmail:Discarding";
pub const APPROVED: &str = "massmail:Approved";
pub const HANDOVER: &str = "massmail:HandOver";
pub const STOPPING: &str = "massmail:Stopping";
pub const CLOSED: &str = "massmail:Closed";
pub const RECIPIENT: &str = "massmail:Recipient";
/// A row of the list that became no mail (left out, or its mail could not be built).
pub const ROW: &str = "massmail:Row";
/// Rows of 0.3.0 and earlier: kept for frozen mailings only.
pub const DELIVERY: &str = "massmail:Delivery";

/// The failure types the kernel attaches when work of a processing type failed for good.
pub const PREPARING_FAILURE: &str = "massmail:PreparingFailure";
pub const DISCARDING_FAILURE: &str = "massmail:DiscardingFailure";
pub const HANDOVER_FAILURE: &str = "massmail:HandOverFailure";
pub const STOPPING_FAILURE: &str = "massmail:StoppingFailure";

pub const MAILBOX: &str = "mail:Mailbox";
pub const MAIL: &str = "mail:Mail";
pub const SEND_ORDER: &str = "mail:SendOrder";
pub const DEPOSIT_ORDER: &str = "mail:DepositOrder";
pub const SEND_LOG: &str = "mail:SendLog";
pub const CAMPAIGN: &str = "mail:Campaign";
/// The marker right of a mailing module's carrier at `mail`: it may write the unsent mails of
/// its campaigns and cancel, delete and probe their campaigns.
pub const CAMPAIGN_WRITE: &str = "create@mail:CampaignWrite";

pub const LINK_APPROVAL: &str = "massmail:Approval.mailing";
pub const LINK_APPROVED: &str = "massmail:Approved.approval";
pub const LINK_LIST: &str = "massmail:Mailing.list";
pub const LINK_ROW: &str = "massmail:Row.mailing";

/// The module's own room, where mailings are created unless a room is given.
pub const ROOM: &str = "massmail";

/// A handler of an operation or hook, as the component dispatches it.
pub type Op = fn(&dyn Host, &Value) -> Result<Value, String>;

/// The operations and hook handlers of the module by name (`i3cm/module.ts`).
pub fn operation(name: &str) -> Option<Op> {
    let f: Op = match name {
        "createMailing" => mailing::create_mailing,
        "acceptList" | "loadRecipients" => prepare::accept_list,
        "prepare" => prepare::prepare,
        "stepPrepare" => prepare::step_prepare,
        "failPrepare" => prepare::fail_prepare,
        "preview" => mailing::preview,
        "progress" => mailing::progress,
        "discard" => discard::discard,
        "stepDiscard" => discard::step_discard,
        "failStep" => handover::fail_step,
        "approve" => handover::approve,
        "stepHandOver" => handover::step_hand_over,
        "stop" => stop::stop,
        "resume" => stop::resume,
        "stepCancel" => stop::step_cancel,
        "confirmClose" => task::confirm_close,
        "skip" => rows::skip,
        "unskip" => rows::unskip,
        "watch" => watch::watch,
        "watchUpgrade" => upgrade::watch_upgrade,
        "upgradeStock" => upgrade::upgrade_stock,
        "checkMailing" => hooks::check_mailing,
        "checkModuleOnly" => hooks::check_module_only,
        "checkRecipient" => hooks::check_recipient,
        "checkApproval" => hooks::check_approval,
        "syncTask" => hooks::sync_task,
        "onStopping" => hooks::on_stopping,
        "onDeleted" => hooks::on_deleted,
        "onAssetCloned" => hooks::on_asset_cloned,
        "checkTask" => hooks::check_task,
        "checkDeliveries" => hooks::check_deliveries,
        // gone: answer with the way instead
        "renderBatch" | "sendBatch" | "cancel" | "acknowledge" => gone,
        _ => return None,
    };
    Some(f)
}

/// The answer of an operation of earlier versions that is gone.
fn gone(_host: &dyn Host, _params: &Value) -> Result<Value, String> {
    Err(error(
        "massmail.unknown_operation",
        "this operation is gone: the mails are prepared and handed over by the operations drone",
        json!({ "hint": "take a list in with acceptList, approve, stop or resume; follow a mailing with progress" }),
    ))
}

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
    /// What would hold the objects `ids` if they were deleted now, read as the carrier `system`
    /// (its rights; read only, no hooks, the open order untouched): `{blockers: [{object, type,
    /// field, target}], total, more_hidden, transaction?}` (see [`references`]).
    fn blockers_as_system(&self, ids: &[String]) -> Result<Value, String>;
    /// The same in the caller's identity: only holders the caller may read are named (the others
    /// count in `more_hidden`), and an id the caller cannot read answers `object.not_found`.
    fn blockers(&self, ids: &[String]) -> Result<Value, String>;
    /// `get` as the carrier `system`.
    fn get_as_system(&self, id: &str) -> Result<Value, String>;
    /// `query` as the carrier `system`.
    fn query_as_system(&self, type_: &str, filter: &Value) -> Result<Value, String>;
    /// The bytes behind a pickup ticket.
    fn upload(&self, ticket: &str) -> Result<Vec<u8>, String>;
    /// Store bytes as the carrier and answer a pickup ticket for them.
    fn put_upload_as_system(&self, bytes: &[u8]) -> Result<String, String>;
    /// A ticket for the content of an object, read as the carrier.
    fn content_ticket_as_system(&self, id: &str) -> Result<String, String>;
    /// The content of an object the caller can read.
    fn content(&self, id: &str) -> Result<Vec<u8>, String>;
    /// The content of an object, read as the carrier `system`.
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String>;
    /// Whether the caller may now do `art` (for example `write@massmail:Mailing`) at the object.
    fn may(&self, id: &str, art: &str) -> Result<bool, String>;
    /// Call an operation of a module (`ns:op`) in the same order and the caller's identity. A
    /// failed call aborts the whole order, even when the module code catches the error.
    fn call(&self, op: &str, params: &Value) -> Result<Value, String>;
    /// `call` as the carrier `system`.
    fn call_as_system(&self, op: &str, params: &Value) -> Result<Value, String>;
    /// The generators (time orders) of this module: `create`, `update`, `remove`, `list`.
    fn generator(&self, request: &Value) -> Result<Value, String>;
    /// The caller's account.
    fn me(&self) -> String;
    /// The account of this module's carrier `system`.
    fn carrier(&self) -> Result<String, String>;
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
        | "massmail.changed"
        | "massmail.count_mismatch"
        | "massmail.not_approvable"
        | "massmail.four_eyes"
        | "massmail.render_failed_rows"
        | "massmail.mailing_fixed"
        | "massmail.not_approved"
        | "massmail.loading"
        | "massmail.module_only"
        | "massmail.not_preparing"
        | "massmail.human_required"
        | "massmail.approved"
        | "massmail.has_deliveries"
        | "massmail.task_mismatch"
        | "massmail.duplicate_line"
        | "massmail.mails_mismatch"
        | "massmail.too_many_open"
        | "massmail.not_closed"
        | "massmail.campaign_open"
        | "massmail.referenced"
        | "massmail.too_many_mailboxes"
        | "massmail.key_taken"
        | "massmail.fingerprint_mismatch"
        | "massmail.not_checked"
        | "massmail.not_stoppable"
        | "massmail.approval_mismatch"
        | "massmail.upgrade_pending" => 409,
        "massmail.not_a_mailing" | "massmail.not_readable" | "massmail.no_line" => 404,
        "massmail.bad_list"
        | "massmail.missing_columns"
        | "massmail.bad_template"
        | "massmail.render_failed"
        | "massmail.too_large"
        | "massmail.list_too_large"
        | "massmail.no_rows"
        | "massmail.no_sender"
        | "massmail.bad_address"
        | "massmail.no_recipient"
        | "massmail.too_many_parts"
        | "massmail.bad_answer" => 422,
        "rights.denied" => 404,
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

/// A probe of `mail:deleteCampaign` that `mail` (0.16.1 and later) did not answer with
/// `allowed: true` while it says `allowed` at all (`false`, or anything not a boolean `true`):
/// the error `mail` raised for it before (its `reason`, status 403; without a reason
/// `rights.denied`, with the status this module gives it). The probe itself otherwise, also an
/// answer without `allowed` (an older `mail`), the same rule as `watch` follows.
pub(crate) fn probe_allowed(p: Value) -> Result<Value, String> {
    match p.get("allowed") {
        None => return Ok(p),
        Some(a) if a.as_bool() == Some(true) => return Ok(p),
        Some(_) => {}
    }
    let id = match p.get("reason").and_then(Value::as_str) {
        Some(r) if !r.is_empty() => r,
        _ => "rights.denied",
    };
    // the ids this module maps keep their status (`rights.denied`: 404); a reason of `mail`, 403
    let status = match status(id) {
        400 => 403,
        s => s,
    };
    let mut e = json!({ "error_id": id, "description": "mail refused the call for missing rights",
        "params": { "mailing": p["mailing"], "mailbox": p["mailbox"] }, "status": status });
    if let Some(h) = p.get("hint").filter(|h| h.is_string()) {
        e["hint"] = h.clone();
        e["params"]["hint"] = h.clone();
    }
    Err(e.to_string())
}

/// The error id of an error as the kernel or a module passes it on.
pub(crate) fn error_id_of(e: &str) -> Option<String> {
    serde_json::from_str::<Value>(e)
        .ok()?
        .get("error_id")?
        .as_str()
        .map(String::from)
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

/// Whether an object view carries a type: a part of it, or the type named in `types`.
pub(crate) fn has(view: &Value, t: &str) -> bool {
    let named = |key: &str| {
        view.get(key).and_then(Value::as_array).is_some_and(|ps| {
            ps.iter()
                .any(|p| p.get("type").and_then(Value::as_str) == Some(t) || p.as_str() == Some(t))
        })
    };
    named("parts") || named("types")
}

pub(crate) fn attr_str(attrs: &Map<String, Value>, key: &str) -> Option<String> {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .filter(|s| !s.is_empty())
}

pub(crate) fn attr_u64(attrs: &Map<String, Value>, key: &str) -> u64 {
    attrs.get(key).and_then(Value::as_u64).unwrap_or(0)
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

pub(crate) fn id_of(view: &Value) -> String {
    view.get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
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

/// Every object of a type matching a filter expression (empty: every object of the type), read
/// as the carrier over all pages; `None` when there are more than `max`.
pub(crate) fn all_as_system(
    host: &dyn Host,
    t: &str,
    w: &str,
    max: usize,
) -> Result<Option<Vec<Value>>, String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut f = json!({ "limit": 200 });
        if !w.is_empty() {
            f["where"] = json!(w);
        }
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (list, next) = items(&host.query_as_system(t, &f)?);
        let empty = list.is_empty();
        out.extend(list);
        if out.len() > max {
            return Ok(None);
        }
        match next {
            Some(nx) if !empty => after = Some(nx),
            _ => return Ok(Some(out)),
        }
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
