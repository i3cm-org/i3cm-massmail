//! The hooks of the module (`i3cm/module.ts`).
//!
//! The kernel (0.13.0-alpha.1) dispatches object hooks so: `create` runs the hooks of the types it names;
//! `update` and `delete` the hooks of every type the object carries (`op.types` tells which it
//! writes); attaching `T` runs the `attach` hooks of every type of the object (with `typeName`
//! `T`) and the `create` hooks of `T` only (`op.op` `attach`); detaching `T` the `detach` hooks of
//! every type and the `delete` hooks of `T` only (`op.op` `detach`); `link` and `unlink` the hooks
//! at both ends. Parts deleted with their whole run no hooks.
//!
//! Object hooks, phase `before` (read only, may refuse):
//! - `checkMailing`: what a writer of a mailing may change. Template, mailbox, letterhead and list
//!   change only in a draft, after a failed preparation, or while the mailing is prepared and not
//!   approved (it is "changed" then); not while it is prepared or discarded
//!   (`massmail.loading`), never once it is approved (`massmail.mailing_fixed`). The attributes of
//!   older versions are the module's (`massmail.module_only`); `fourEyes` cannot be switched off.
//!   A mailing with prepared mails is not deleted (`massmail.has_deliveries`: discard it with
//!   `then: "delete"`), an approved one never.
//! - `checkModuleOnly`: the subtypes of the state and the rows without a mail (`massmail:Row`) are
//!   written by the module only. An update that does not write the hooked type passes (the kernel
//!   runs the `update` hooks of every type the mailing carries: a writer changing the template of
//!   a prepared mailing runs the hook of `Prepared`; `checkMailing` decides). Exceptions: a writer of the mailing may detach `Preparing` (the preparation
//!   stops; prepared mails are discarded) and attach `Discarding` (with `then` and nothing else;
//!   `then: "delete"` only who may delete the mailing);
//!   `Stopping` is
//!   attached, detached and set `final` by whoever may (profiles `author` and `approver`), but an
//!   ending is not undone. Deleting the whole mailing passes (see `checkMailing`).
//! - `checkRecipient`: `massmail:Recipient` is the module's (created, attached, written, detached
//!   and deleted with its mail by the carrier only; an update of the mail that does not write
//!   `massmail:Recipient`, such as `mail` sending or cancelling it, passes); `mail:SendOrder` is
//!   attached to a mail of a mailing only while the mailing is approved (or was approved by an
//!   older version), by whatever account (`mail` writes it as its own carrier);
//!   `mail:DepositOrder` never (a prepared mail does not go to the archive). The kernel runs the
//!   `attach` hooks of every type of the mail, so the hook on `massmail:Recipient` sees the order
//!   to send attached.
//! - `checkApproval` (`update`, `delete`): only the module changes or deletes an approval.
//!
//! Object hooks, phase `after` (as the carrier):
//! - `syncTask`: brings the task of the mailing in step after a change of its template, a link of
//!   its mailbox, letterhead or list, or a type attached or detached. When a writer detaches
//!   `Preparing` from a mailing with mails already made, it attaches `Discarding` with `then:
//!   "draft"`. When a writer attaches `Discarding`, it detaches `Preparing` and sets the module's
//!   attributes of `Discarding`. When a writer links a list to a draft directly (not through
//!   `acceptList`), it attaches `Preparing`, as `acceptList` does, and deletes the older lists of the
//!   mailing that nothing else points to.
//! - `onStopping`: attaching `Stopping` pauses the campaign at `mail`, detaching it (by a person)
//!   resumes it.
//! - `onDeleted`: a deleted mailing takes its lists and its progress object with it, unless
//!   something else live points to them; an approval of it that is not frozen loses its link.
//!
//! Transaction hooks (read only, may refuse the whole order):
//! - `checkTask`: the task of a mailing fits its state (`massmail.task_mismatch`).
//! - `checkDeliveries`: no line of a mailing's list is recorded twice, as a mail or as a row
//!   without a mail (`massmail.duplicate_line`), and a prepared mailing has as many mails and rows
//!   without a mail together as its list has rows (`massmail.mails_mismatch`).
//! - `checkApproval` (`create`): a new approval stands only together with the `Approved` of its
//!   mailing that links to it (`massmail.approval_mismatch`).

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::mailing::{self, LEGACY_ATTRS, TEMPLATE_ATTRS};
use crate::state::{self, State};
use crate::task;
use crate::*;

/// The types of the state of a mailing, which a clone of it never carries.
const CLONE_LEAVES: [&str; 7] = [
    PREPARING, PREPARED, DISCARDING, APPROVED, HANDOVER, STOPPING, CLOSED,
];

fn op_kind(params: &Value) -> String {
    params
        .pointer("/op/op")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn on(params: &Value) -> String {
    str_param(params, "on").unwrap_or_default()
}

fn values_of<'a>(params: &'a Value, t: &str) -> Option<&'a Map<String, Value>> {
    params.pointer("/op/types")?.get(t)?.as_object()
}

/// Whether the operation a hook runs for names type `t` (`op.types` of a create, update or
/// attach). The kernel runs the `update` and `delete` hooks of every type an object carries, so
/// a hook on `T` sees updates that write other types of the object as well.
fn names_type(params: &Value, t: &str) -> bool {
    params
        .pointer("/op/types")
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key(t))
}

fn fixed(id: &str, s: State) -> String {
    if matches!(
        s,
        State::Preparing | State::Discarding | State::DiscardFailed
    ) {
        return error(
            "massmail.loading",
            "the mailing is being prepared or discarded",
            json!({ "id": id, "state": s.key(), "hint": "wait until it is done, or detach massmail:Preparing to stop the preparation" }),
        );
    }
    error(
        "massmail.mailing_fixed",
        "an approved mailing does not change",
        json!({ "id": id, "state": s.key(), "hint": "stop it (stop) or let it finish" }),
    )
}

fn mails_exist(host: &dyn Host, id: &str) -> Result<bool, String> {
    mailing::rows_made(host, id)
}

/// `checkMailing` (before `create`, `update`, `delete`, and `link`/`unlink` of `mailbox`,
/// `letterhead` and `list`).
pub fn check_mailing(host: &dyn Host, params: &Value) -> Result<Value, String> {
    // a clone (`clonedFrom` given to the create hooks) starts as a draft, also one the carrier
    // makes: it carries no state of its source, neither one of this version nor an older one
    if on(params) == "create" && params.get("clonedFrom").is_some_and(|c| !c.is_null()) {
        let id = str_param(params, "id").unwrap_or_default();
        // a mailing that carries content (the list of an older version, which the kernel does
        // not remove, or content uploaded to the mailing) is not cloned: its clone would carry
        // it along; a source the carrier cannot read is refused as well (fail closed)
        let source = str_param(params, "clonedFrom").unwrap_or_default();
        let carries = host
            .get_as_system(&source)
            .map(|v| v.get("content").is_some_and(|c| !c.is_null()))
            .unwrap_or(true);
        if carries {
            return Err(error(
                "massmail.module_only",
                "a mailing that carries content is not cloned",
                json!({ "id": id, "hint": "create a new mailing and take its list in" }),
            ));
        }
        let old = values_of(params, MAILING).and_then(|v| {
            LEGACY_ATTRS
                .iter()
                .chain(crate::upgrade::UPGRADE_ATTRS)
                .find(|k| v.get(**k).is_some_and(|x| !x.is_null()))
                .map(|k| format!("{MAILING}.{k}"))
        });
        if let Some(t) = CLONE_LEAVES
            .iter()
            .find(|t| names_type(params, t))
            .map(|t| t.to_string())
            .or(old)
        {
            return Err(error(
                "massmail.module_only",
                &format!("a clone of a mailing does not take {t} over"),
                json!({ "id": id, "hint": "clone a mailing as a draft, without its state" }),
            ));
        }
    }
    if host.is_system()? {
        return Ok(json!({}));
    }
    let id = str_param(params, "id").unwrap_or_default();
    let values = values_of(params, MAILING);
    if let Some(v) = values {
        if let Some(k) = LEGACY_ATTRS
            .iter()
            .chain(crate::upgrade::UPGRADE_ATTRS)
            .find(|k| v.get(**k).is_some_and(|x| !x.is_null()))
        {
            return Err(error(
                "massmail.module_only",
                &format!("{k} is written by the module only"),
                json!({ "id": id, "hint": "leave it out" }),
            ));
        }
        mailing::check_call_values(
            v.iter()
                .filter(|(k, _)| TEMPLATE_ATTRS.iter().any(|(t, _)| t == k))
                .map(|(k, x)| (k.as_str(), x)),
        )?;
    }
    let kind = on(params);
    if kind == "create" && op_kind(params) == "create" {
        return Ok(json!({}));
    }
    let view = match host.get_as_system(&id) {
        Ok(v) => v,
        Err(_) if kind == "create" => return Ok(json!({})),
        Err(e) => return Err(e),
    };
    let s = state::state(&view, None);
    match kind.as_str() {
        "delete" => {
            if s.approved() {
                return Err(fixed(&id, s));
            }
            if mails_exist(host, &id)? {
                return Err(error(
                    "massmail.has_deliveries",
                    "the mailing has prepared mails",
                    json!({ "id": id, "hint": "discard it with then delete" }),
                ));
            }
        }
        "update" | "create" => {
            let Some(v) = values else {
                return Ok(json!({}));
            };
            if v.is_empty() {
                return Ok(json!({}));
            }
            if !s.editable() {
                return Err(fixed(&id, s));
            }
            let was = part(&view, MAILING)
                .and_then(|a| a.get("fourEyes"))
                .and_then(Value::as_bool)
                == Some(true);
            if was && v.get("fourEyes").is_some_and(|x| x.as_bool() != Some(true)) {
                return Err(error(
                    "massmail.four_eyes",
                    "fourEyes cannot be switched off",
                    json!({ "id": id, "hint": "leave fourEyes on" }),
                ));
            }
        }
        _ => {
            if !s.editable() {
                return Err(fixed(&id, s));
            }
        }
    }
    Ok(json!({}))
}

/// The mailing an object of a subtype belongs to: the object itself.
fn mailing_view(host: &dyn Host, id: &str) -> Result<Option<Value>, String> {
    match host.get_as_system(id) {
        Ok(v) if has(&v, MAILING) => Ok(Some(v)),
        Ok(_) => Ok(None),
        Err(e) if error_id_of(&e).as_deref() == Some("object.not_found") => Ok(None),
        Err(e) => Err(e),
    }
}

/// `checkModuleOnly` (before `create`, `update`, `delete` of the subtypes of the state, of
/// `massmail:Row` and of `massmail:Progress`).
pub fn check_module_only(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if host.is_system()? {
        return Ok(json!({}));
    }
    let t = str_param(params, "type").unwrap_or_default();
    let id = str_param(params, "id").unwrap_or_default();
    let op = op_kind(params);
    // an update of the object that does not write `t` (the template of a prepared mailing, its
    // task, `final` of `Stopping`): the hook of `t` runs only because the object carries it
    if op == "update" && !names_type(params, &t) {
        return Ok(json!({}));
    }
    // deleting the whole mailing: `checkMailing` decides
    if op == "delete" && t != PROGRESS && t != ROW {
        return Ok(json!({}));
    }
    let view = mailing_view(host, &id)?;
    let may_write = || host.may(&id, &format!("write@{MAILING}"));
    match (t.as_str(), op.as_str()) {
        (PREPARING, "detach") => {
            if let Some(v) = &view
                && matches!(
                    state::state(v, None),
                    State::Preparing | State::PrepareFailed
                )
                && may_write()?
            {
                return Ok(json!({}));
            }
        }
        (DISCARDING, "attach") => {
            let given = values_of(params, DISCARDING).cloned().unwrap_or_default();
            if let Some(k) = given
                .iter()
                .find(|(k, x)| *k != "then" && !x.is_null())
                .map(|(k, _)| k)
            {
                return Err(error(
                    "massmail.module_only",
                    &format!("{DISCARDING}.{k} is written by the module only"),
                    json!({ "id": id, "hint": "give only then, or use the operation discard" }),
                ));
            }
            let then = attr_str(&given, "then").unwrap_or_else(|| "draft".into());
            if let Some(v) = &view
                && ["draft", "prepare", "delete"].contains(&then.as_str())
                && !state::state(v, None).approved()
                && may_write()?
                && (then != "delete" || host.may(&id, &format!("delete@{MAILING}"))?)
            {
                return Ok(json!({}));
            }
        }
        (STOPPING, "attach") => {
            let given = values_of(params, STOPPING).cloned().unwrap_or_default();
            if let Some(k) = given
                .iter()
                .find(|(k, x)| *k != "at" && *k != "final" && !x.is_null())
                .map(|(k, _)| k)
            {
                return Err(error(
                    "massmail.module_only",
                    &format!("{STOPPING}.{k} is written by the module only"),
                    json!({ "id": id, "hint": "give only at and final, or use the operation stop" }),
                ));
            }
            if let Some(v) = &view {
                let s = state::state(v, None);
                if s.approved() && s != State::Closed {
                    return Ok(json!({}));
                }
            }
        }
        (STOPPING, "update") => {
            let v = values_of(params, STOPPING).cloned().unwrap_or_default();
            let only_final = v.keys().all(|k| k == "final")
                && v.get("final").and_then(Value::as_bool) == Some(true);
            if only_final {
                return Ok(json!({}));
            }
        }
        (STOPPING, "detach") => {
            if let Some(v) = &view
                && state::state(v, None) == State::Stopped
            {
                return Ok(json!({}));
            }
        }
        _ => {}
    }
    Err(error(
        "massmail.module_only",
        &format!("{t} is written by the module only"),
        json!({ "id": id, "hint": "use the operations of the module (prepare, discard, approve, stop, resume)" }),
    ))
}

/// The mailing of a mail carrying `massmail:Recipient`, read as the carrier.
fn mailing_of_mail(host: &dyn Host, mail: &Value) -> Result<Option<Value>, String> {
    let Some(m) = part(mail, RECIPIENT).and_then(|r| attr_str(r, "mailingId")) else {
        return Ok(None);
    };
    mailing_view(host, &m)
}

/// Whether the mails of a mailing may get their order to send: it is approved and neither closed
/// nor ending (a stopped mailing counts: resuming sends on), or it is one of an older version
/// that was approved there (`status` `approved` at the mailing, not closed). The mails an older
/// version queued carry no `massmail:Recipient`, so this hook does not see `mail`'s upgrade
/// attaching their order to send; should one carry it, the order passes before and after the
/// module's own upgrade looked at the mailing: as long as such a mail may still go out, the
/// upgrade leaves the mailing waiting with its `status`. A draft of an older version never passes.
fn may_send(m: &Value) -> bool {
    if has(m, CLOSED) {
        return false;
    }
    if has(m, APPROVED) {
        return state::state(m, None) != State::Ending;
    }
    part(m, MAILING).is_some_and(|a| attr_str(a, "status").as_deref() == Some("approved"))
}

/// `checkRecipient` (before `create`, `update`, `delete` of `massmail:Recipient`, and before
/// `attach` of any type at a mail carrying it).
///
/// The kernel runs the `update` and `delete` hooks of every type a mail carries, so this hook sees
/// every update of a mail of a mailing, also the writes of `mail` itself (sending, cancelling,
/// releasing the send window) and of persons on other types. Only an update that writes
/// `massmail:Recipient` is refused; `mail` guards the rest of its campaign mails itself
/// (`mail:CampaignWrite`). A whole delete of such a mail stays the carrier's: `mail` deletes no
/// campaign mail (cancelling and deleting a campaign detach the order to send and update the
/// mails, as `mail`'s own carrier), the module deletes them when it discards. Detaching another
/// type runs no hook of the module (`mail` takes back the order to send); detaching
/// `massmail:Recipient` itself runs its `delete` hooks and is the carrier's.
///
/// `mail:SendOrder` is attached only while the mailing may send ([`may_send`]), by whatever
/// account: `mail` writes the order as its own carrier also when the module triggers it, and
/// checks itself who may (the module's hand-over, `mail:placeSendOrder`, `mail:sendRendered`).
/// `mail` asks a mailing without `status` nothing, so this hook is what keeps the mails of a
/// mailing that is not approved from going out.
pub fn check_recipient(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").unwrap_or_default();
    if on(params) == "attach" {
        let attached = str_param(params, "typeName").unwrap_or_default();
        if attached == DEPOSIT_ORDER {
            return Err(error(
                "massmail.module_only",
                "a mail of a mailing is not deposited",
                json!({ "id": id, "hint": "the mails of a mailing stay out of the archive" }),
            ));
        }
        if attached == SEND_ORDER {
            let mail = host.get_as_system(&id)?;
            if !mailing_of_mail(host, &mail)?.is_some_and(|m| may_send(&m)) {
                return Err(error(
                    "massmail.module_only",
                    "the mails of a mailing get their order to send only once it is approved",
                    json!({ "id": id, "hint": "approve the mailing; the module hands its mails over" }),
                ));
            }
        }
        return Ok(json!({}));
    }
    // a clone of a mail of a mailing is refused, the carrier's too: it would be a mail outside
    // the approval of the mailing
    if on(params) == "create" && params.get("clonedFrom").is_some_and(|c| !c.is_null()) {
        return Err(error(
            "massmail.module_only",
            "a mail of a mailing is not cloned",
            json!({ "id": id, "hint": "prepare the mailing anew, or write a mail of its own" }),
        ));
    }
    if host.is_system()? {
        return Ok(json!({}));
    }
    if on(params) == "update" && !names_type(params, RECIPIENT) {
        return Ok(json!({}));
    }
    Err(error(
        "massmail.module_only",
        "massmail:Recipient is written by the module only",
        json!({ "id": id, "hint": "discard the mailing to remove its mails" }),
    ))
}

/// `checkApproval`: before `update` and `delete` only the carrier; in phase `transaction` every
/// new approval is linked from the `Approved` of its mailing.
pub fn check_approval(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if str_param(params, "phase").as_deref() != Some("transaction") {
        if host.is_system()? {
            return Ok(json!({}));
        }
        return Err(error(
            "massmail.module_only",
            "an approval is changed or deleted by the module only",
            json!({ "id": str_param(params, "id"), "hint": "an approval stays as a record" }),
        ));
    }
    for c in changed(params) {
        if c.deleted || !c.kinds.iter().any(|k| k == "create") {
            continue;
        }
        let a = host.get_as_system(&c.id)?;
        let fits = refs(&a, "mailing").into_iter().next().is_some_and(|m| {
            host.get_as_system(&m)
                .is_ok_and(|mv| has(&mv, APPROVED) && refs(&mv, "approval").contains(&c.id))
        });
        if !fits {
            return Err(error(
                "massmail.approval_mismatch",
                "an approval stands only together with the approval of its mailing",
                json!({ "id": c.id, "hint": "approve with the operation approve" }),
            ));
        }
    }
    Ok(json!({}))
}

/// `syncTask` (after `update`, `attach`, `detach`, `link`, `unlink` at a mailing).
pub fn sync_task(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").unwrap_or_default();
    let attached = str_param(params, "typeName").unwrap_or_default();
    if attached == task::TASK {
        return Ok(json!({}));
    }
    let Some(view) = mailing_view(host, &id)? else {
        return Ok(json!({}));
    };
    if on(params) == "detach"
        && attached == PREPARING
        && !host.is_system()?
        && !has(&view, DISCARDING)
        && mails_exist(host, &id)?
    {
        host.order_as_system(&json!([{ "op": "attach", "id": id, "type": DISCARDING, "values": {
            "then": "draft", "since": stamp(host.now()), "phase": "cancel", "tx": "", "portion": 0 } }]))?;
        return Ok(json!({ "discarding": true }));
    }
    if on(params) == "link"
        && str_param(params, "end").as_deref() == Some("list")
        && !host.is_system()?
        && matches!(
            state::state(&view, None),
            State::Draft | State::PrepareFailed
        )
        && !mails_exist(host, &id)?
    {
        // a list linked directly (a file put into the mailing's folder) is prepared as one taken
        // in with acceptList, and the older lists of the mailing go, unless something else points
        // to them
        let mut ops = Vec::new();
        if has(&view, PREPARING) {
            ops.push(json!({ "op": "detach", "id": id, "type": PREPARING }));
        }
        ops.extend(crate::prepare::start_ops(host, &id)?);
        let mut keep = refs(&view, "list");
        keep.extend(str_param(params, "other"));
        ops.extend(crate::prepare::older_lists(host, &id, &keep, None)?);
        host.order_as_system(&Value::Array(ops))?;
    }
    if on(params) == "attach" && attached == DISCARDING && !host.is_system()? {
        let mut ops = Vec::new();
        if has(&view, PREPARING) {
            ops.push(json!({ "op": "detach", "id": id, "type": PREPARING }));
        }
        ops.push(json!({ "op": "update", "id": id, "types": { DISCARDING: {
            "since": stamp(host.now()), "phase": "cancel", "tx": "", "portion": 0, "runBase": 0 } } }));
        host.order_as_system(&Value::Array(ops))?;
    }
    let wrote = task::sync(host, &id)?;
    Ok(json!({ "task": wrote }))
}

/// `onStopping` (after `create` and `delete` of `massmail:Stopping`, which attaching and
/// detaching run).
pub fn on_stopping(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = str_param(params, "id").unwrap_or_default();
    let op = op_kind(params);
    if op == "delete" {
        return Ok(json!({}));
    }
    let Some(view) = mailing_view(host, &id)? else {
        return Ok(json!({}));
    };
    if has(&view, CLOSED) {
        return Ok(json!({}));
    }
    let mailbox = refs(&view, "mailbox")
        .into_iter()
        .next()
        .unwrap_or_default();
    let campaign = json!({ "mailbox": mailbox, "campaign": id });
    match op.as_str() {
        "attach" => {
            host.call_as_system("mail:pauseCampaign", &campaign)?;
            Ok(json!({ "paused": true }))
        }
        "detach" if !host.is_system()? => {
            host.call_as_system("mail:resumeCampaign", &campaign)?;
            Ok(json!({ "resumed": true }))
        }
        _ => Ok(json!({})),
    }
}

/// `onDeleted` (after `delete` of a mailing): an approval of it that is not frozen loses its link
/// to the mailing (it stays as a record with `mailingId`; a reference of the module's own, which
/// would hold the mailing), and its lists (the one linked and older ones) and its progress object
/// go with it, each one only when nothing else live points to it (the kernel, asked as the carrier, says
/// so); one still pointed to stays, and that is no error.
pub fn on_deleted(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if op_kind(params) != "delete" {
        return Ok(json!({}));
    }
    let id = str_param(params, "id").unwrap_or_default();
    let mut ops = crate::references::own_unlinks(host, &id)?;
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(std::mem::take(&mut ops)))?;
    }
    for t in [LIST, PROGRESS] {
        let w = format!("mailingId = '{id}'");
        for v in all_as_system(host, t, &w, 100)?.unwrap_or_default() {
            let frozen = v.get("frozen").and_then(Value::as_bool) == Some(true);
            if !frozen && crate::references::unreferenced(host, &id_of(&v))? {
                ops.extend(task::delete_ops(&v));
            }
        }
    }
    if !ops.is_empty() {
        host.order_as_system(&Value::Array(ops))?;
    }
    Ok(json!({}))
}

/// `onAssetCloned` (after `create` of `massmail:Asset`): a clone of an asset (`clonedFrom`; also
/// one cloned along with its mailing or letterhead) names the mailing or letterhead it hangs at as
/// its `ownerId`, which a clone does not take over. Without it the clone would name the source's
/// owner: the clone would not find its assets, and the source would count them as its own. An
/// asset that hangs at nothing is left without `ownerId`, which the kernel refuses at the end of
/// the order (`value.required`).
pub fn on_asset_cloned(host: &dyn Host, params: &Value) -> Result<Value, String> {
    if params.get("clonedFrom").is_none_or(Value::is_null) {
        return Ok(json!({}));
    }
    let id = str_param(params, "id").unwrap_or_default();
    let v = host.get_as_system(&id)?;
    let owner = refs(&v, "mailing")
        .into_iter()
        .chain(refs(&v, "letterhead"))
        .next();
    if let Some(o) = owner {
        let now = part(&v, ASSET).and_then(|a| attr_str(a, "ownerId"));
        if now.as_deref() != Some(o.as_str()) {
            host.order_as_system(
                &json!([{ "op": "update", "id": id, "types": { ASSET: { "ownerId": o } } }]),
            )?;
        }
    }
    Ok(json!({}))
}

/// One entry of `changed` of a transaction hook.
pub(crate) struct Changed {
    pub id: String,
    pub kinds: Vec<String>,
    pub deleted: bool,
    pub attached: Vec<String>,
}

pub(crate) fn changed(params: &Value) -> Vec<Changed> {
    params
        .get("changed")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| Changed {
                    id: c
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    kinds: c
                        .get("kinds")
                        .and_then(Value::as_array)
                        .map(|k| {
                            k.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                    deleted: c.get("deleted").and_then(Value::as_bool) == Some(true),
                    attached: c
                        .get("attached")
                        .and_then(Value::as_array)
                        .map(|k| {
                            k.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `checkTask` (transaction, mailings): every changed mailing carries the task its state wants.
pub fn check_task(host: &dyn Host, params: &Value) -> Result<Value, String> {
    for c in changed(params) {
        if c.deleted {
            continue;
        }
        let Some(view) = mailing_view(host, &c.id)? else {
            continue;
        };
        if view.get("frozen").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if !task::fits(&view) {
            return Err(error(
                "massmail.task_mismatch",
                "the task of the mailing does not fit its state",
                json!({ "id": c.id, "state": state::state(&view, None).key(), "hint": "the module keeps the task of a mailing; leave it to the module" }),
            ));
        }
    }
    Ok(json!({}))
}

/// `checkDeliveries` (transaction, `massmail:Recipient` created or attached, `massmail:Row`
/// created): every line of a list is recorded once, as a mail or as a row without a mail
/// (`massmail.duplicate_line`), and a prepared mailing not yet approved has as many of both
/// together as it has rows (`massmail.mails_mismatch`). Only mails created in the order, or with
/// `massmail:Recipient` attached in it, and rows created in it count; a mail of a mailing that got
/// another type (its order to send, its log) does not.
///
/// The cost stays with the order, not with the size of the mailing: only the lines recorded in
/// this order are looked up, by a query for those lines (`line in (…)`), and checked against what
/// is stored for them. The count is checked only at a prepared mailing ([`check_count`]: the
/// order that marks a mailing prepared, or `skip` and `unskip` at one); a preparation of a long
/// list marks it prepared in a call of its own, which checks the count itself. Mails and rows are
/// written by the module only (`checkRecipient`, `checkModuleOnly`), so no one else adds a line.
pub fn check_deliveries(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let mut lines: std::collections::BTreeMap<String, BTreeSet<u64>> = Default::default();
    for c in changed(params) {
        // only mails that got their row now: created with it, or with it attached (not a mail
        // that got its order to send or its log)
        let new_row =
            c.kinds.iter().any(|k| k == "create") || c.attached.iter().any(|t| t == RECIPIENT);
        if c.deleted || !new_row {
            continue;
        }
        let Ok(v) = host.get_as_system(&c.id) else {
            continue;
        };
        let Some(r) = part(&v, RECIPIENT).or_else(|| part(&v, ROW)) else {
            continue;
        };
        let Some(m) = attr_str(r, "mailingId") else {
            continue;
        };
        lines.entry(m).or_default().insert(attr_u64(r, "line"));
    }
    for (m, l) in &lines {
        check_lines(host, m, l)?;
        if let Ok(view) = host.get_as_system(m)
            && let Some(p) = part(&view, PREPARED)
            && !state::state(&view, None).approved()
        {
            check_count(host, m, attr_u64(p, "total"))?;
        }
    }
    Ok(json!({}))
}

/// Lines looked up per query of [`check_lines`].
const LINES_PER_QUERY: usize = 100;

/// No line of `lines` is recorded twice at the mailing `m`, as a mail or as a row without a mail:
/// the mails and rows stored for those lines, read by a query for them.
fn check_lines(host: &dyn Host, m: &str, lines: &BTreeSet<u64>) -> Result<(), String> {
    let all: Vec<u64> = lines.iter().copied().collect();
    for chunk in all.chunks(LINES_PER_QUERY) {
        let set = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let w = format!("mailingId = '{m}' and line in ({set})");
        let mut by_line: std::collections::BTreeMap<u64, BTreeSet<String>> = Default::default();
        for t in [RECIPIENT, ROW] {
            // at most two per line (a duplicate), so a bound of three per line finds any
            let found = all_as_system(host, t, &w, 3 * chunk.len())?.ok_or_else(|| {
                error(
                    "massmail.duplicate_line",
                    "lines of the list are recorded more than once",
                    json!({ "id": m, "hint": "discard the mailing and prepare it again" }),
                )
            })?;
            for v in &found {
                if let Some(r) = part(v, t) {
                    by_line
                        .entry(attr_u64(r, "line"))
                        .or_default()
                        .insert(id_of(v));
                }
            }
        }
        if let Some((line, _)) = by_line.iter().find(|(_, ids)| ids.len() > 1) {
            return Err(error(
                "massmail.duplicate_line",
                "a line of the list is recorded twice",
                json!({ "id": m, "line": line, "hint": "repeat the step; the module makes one mail or row per line" }),
            ));
        }
    }
    Ok(())
}

/// A prepared mailing has as many mails and rows without a mail together as it has rows
/// (`massmail.mails_mismatch`): counted over all of them, once per preparation (and at `skip` and
/// `unskip`).
pub(crate) fn check_count(host: &dyn Host, m: &str, total: u64) -> Result<(), String> {
    let too_large = || {
        error(
            "massmail.list_too_large",
            "the mailing has more mails than the module checks",
            json!({ "id": m, "hint": "split the mailing" }),
        )
    };
    let w = format!("mailingId = '{m}'");
    let max = mailing::MAX_ROWS * 2;
    let mails = all_as_system(host, RECIPIENT, &w, max)?
        .ok_or_else(too_large)?
        .len();
    // a row counts only when it is no mail as well
    let rows = all_as_system(host, ROW, &w, max)?
        .ok_or_else(too_large)?
        .iter()
        .filter(|v| !has(v, RECIPIENT))
        .count();
    if (mails + rows) as u64 != total {
        return Err(error(
            "massmail.mails_mismatch",
            "the mailing has another number of mails and rows without a mail than it has rows prepared",
            json!({ "id": m, "mails": mails, "rows": rows, "total": total, "hint": "discard the mailing and prepare it again" }),
        ));
    }
    Ok(())
}
