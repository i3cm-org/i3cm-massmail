//! The task of a mailing: a `tasks:Task` the module attaches to the `massmail:Mailing` while a
//! person has to decide or act, and detaches again once nothing is left to do. There is at most
//! one task per object.
//!
//! | state | task kind | `role` | `assignees` |
//! |---|---|---|---|
//! | `prepare_failed` with an error of the list | `fix_list` | `massmail:author` | the author |
//! | `checked_with_errors` | `fix_rows` | `massmail:author` | the author |
//! | `changed` | `prepare_again` | `massmail:author` | the author |
//! | `checked` | `approve` | `massmail:approver` | none |
//! | `closed` | `closed` | `massmail:author` | the author |
//! | any other | none | | |
//!
//! The author is the account that created the mailing (`created_by`). A failed preparation for
//! another cause than its list, and a failed hand-over or discarding, get no task: the kernel lists
//! them for the administrators (failure types).
//!
//! The subject is `<kind> · <detail>` and names nothing of the mailing's content (no name, no mail
//! subject, no address, no value of the list): people who may read tasks but not the mailing see
//! it too.
//!
//! **Who writes.** The object hook `syncTask` brings the task in step as the carrier whenever a
//! type is attached to or detached from a mailing or its template changes; operations whose writes
//! run no hook of the mailing (`stepPrepare` writing an error of the list) call [`sync`] themselves,
//! and the schedule `watch` repairs what changed without a hook (a new version of the
//! letterhead). A change of the kind keeps the task and writes `role`, `subject`, `status` and
//! `assignees` directly. A task with another role is someone else's and is left alone. A task with a
//! role is never set `done` or `cancelled` (the module `tasks` refuses it): the module ends it by
//! detaching it. The closing task ends when the author confirms it with `confirmClose`; `watch`
//! freezes the mailing afterwards.
//!
//! **Who checks.** The transaction hook `checkTask` refuses an order that leaves a mailing with a
//! task that does not fit its state ([`fits`]); "changed" and "checked" count as one there,
//! because a foreign object (the letterhead) can change the mailing without an order on it.

use serde_json::{Map, Value, json};

use crate::state::{self, State};
use crate::*;

/// The type of a task part, of the module `tasks`.
pub const TASK: &str = "tasks:Task";
/// The responsible role of preparing a mailing and of what follows its close.
pub const ROLE_AUTHOR: &str = "massmail:author";
/// The responsible role of approving.
pub const ROLE_APPROVER: &str = "massmail:approver";
/// `origin` of the module's tasks.
pub const ORIGIN: &str = "massmail";
/// The most characters of a subject.
pub const MAX_SUBJECT: usize = 200;
/// The statuses that close a task.
pub const STATUS_CLOSED: [&str; 2] = ["done", "cancelled"];

/// The task a mailing should carry.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    pub kind: &'static str,
    pub role: &'static str,
    pub assignees: Vec<String>,
    pub subject: String,
}

/// The author of a mailing: the account that created it.
pub(crate) fn author(view: &Value) -> Option<String> {
    view.get("created_by")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| part(view, MAILING).and_then(|a| attr_str(a, "createdBy")))
}

fn subject(kind: &str, detail: &str) -> String {
    let s = if detail.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} · {detail}")
    };
    line(&s, MAX_SUBJECT)
}

/// The task a mailing in state `s` should carry.
pub fn wanted(view: &Value, s: State) -> Option<Wanted> {
    let author: Vec<String> = author(view).into_iter().collect();
    let prepared = part(view, PREPARED);
    let num = |k: &str| prepared.map_or(0, |p| attr_u64(p, k));
    let (kind, role, assignees, detail) = match s {
        State::PrepareFailed => {
            let e = part(view, PREPARING).and_then(|a| attr_str(a, "listError"))?;
            let id = e.split(':').next().unwrap_or_default().to_string();
            ("fix_list", ROLE_AUTHOR, author, id)
        }
        State::CheckedWithErrors => (
            "fix_rows",
            ROLE_AUTHOR,
            author,
            format!("{}/{}", num("errorRows"), num("total")),
        ),
        State::Changed => ("prepare_again", ROLE_AUTHOR, author, String::new()),
        State::Checked => {
            let four = part(view, MAILING)
                .and_then(|a| a.get("fourEyes"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut d = format!("{}", num("total").saturating_sub(num("skippedRows")));
            if four {
                d.push_str(" · four-eyes");
            }
            ("approve", ROLE_APPROVER, Vec::new(), d)
        }
        // a mailing of an older version, closed and frozen by the upgrade, wants no task
        State::Closed
            if part(view, CLOSED)
                .and_then(|a| a.get("migrated"))
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            return None;
        }
        // a closing the author confirmed (`confirmClose`) wants no task any more
        State::Closed if confirmed(view) => return None,
        State::Closed => {
            let reason = part(view, CLOSED)
                .and_then(|a| attr_str(a, "reason"))
                .unwrap_or_default();
            ("closed", ROLE_AUTHOR, author, reason)
        }
        _ => return None,
    };
    Some(Wanted {
        kind,
        role,
        assignees,
        subject: subject(kind, &detail),
    })
}

/// The task part of an object: its attributes and the accounts it is assigned to.
pub(crate) fn held(view: &Value) -> Option<(Map<String, Value>, Vec<String>)> {
    part(view, TASK).map(|a| (a.clone(), refs(view, "assignees")))
}

/// Whether a task part is the module's: its role is one of the module's.
pub(crate) fn is_own(a: &Map<String, Value>) -> bool {
    attr_str(a, "role").is_some_and(|r| r == ROLE_AUTHOR || r == ROLE_APPROVER)
}

/// The kind of the module's task, from its subject.
pub(crate) fn kind_of(a: &Map<String, Value>) -> String {
    attr_str(a, "subject")
        .unwrap_or_default()
        .split(" · ")
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The task as `progress` shows it.
pub fn shown(view: &Value) -> Option<Value> {
    let (a, assignees) = held(view)?;
    Some(json!({
        "kind": is_own(&a).then(|| kind_of(&a)),
        "role": a.get("role"),
        "status": a.get("status"),
        "subject": a.get("subject"),
        "assignees": assignees,
    }))
}

/// Whether the closing of a closed mailing is confirmed (`Closed.closedAt`, by `confirmClose`).
pub fn confirmed(view: &Value) -> bool {
    part(view, CLOSED).is_some_and(|a| attr_str(a, "closedAt").is_some_and(|s| !s.is_empty()))
}

/// The ends of a task the module unlinks before it detaches the task: every end `tasks:Task`
/// declares (a task of someone else may hold `parent`, `series` or `current` too).
const TASK_ENDS: [&str; 7] = [
    "assignees",
    "escalateTo",
    "concerns",
    "editor",
    "parent",
    "series",
    "current",
];

/// The operations that detach the task of an object: every end of it unlinked first. Each end is
/// unlinked whether the view shows links there or not: the kernel leaves out of a view the links
/// to objects the carrier cannot read, and unlinking an end without a target ends every link there
/// (none is no error).
pub(crate) fn detach_ops(id: &str) -> Vec<Value> {
    let mut ops: Vec<Value> = TASK_ENDS
        .iter()
        .map(|e| json!({ "op": "unlink", "reference": format!("{TASK}.{e}"), "id": id, "end": e }))
        .collect();
    ops.push(json!({ "op": "detach", "id": id, "type": TASK }));
    ops
}

/// `confirmClose {id}`: the author confirms the closing task of a closed mailing. The caller is
/// one of the task's `assignees` or may write the mailing (profile `author`); others get
/// `rights.denied`. The module unlinks the ends of the task, detaches it and writes
/// `Closed.closedAt` and `closedBy`; `watch` freezes the mailing afterwards. A mailing that is not
/// closed answers `massmail.not_closed`; one confirmed already answers as it is. Answers
/// `{mailing, closedAt, closedBy}`.
pub fn confirm_close(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the mailing")?;
    let view = host
        .get(&id)
        .map_err(|_| crate::mailing::not_a_mailing(&id))?;
    if !has(&view, MAILING) {
        return Err(crate::mailing::not_a_mailing(&id));
    }
    let me = host.me();
    let sys = host.get_as_system(&id)?;
    let assigned = held(&sys).is_some_and(|(a, who)| is_own(&a) && who.contains(&me));
    if !assigned && !host.may(&id, &format!("write@{MAILING}"))? {
        return Err(crate::mailing::denied(&id));
    }
    if state::state(&sys, None) != State::Closed {
        return Err(error(
            "massmail.not_closed",
            "only a closed mailing is confirmed",
            json!({ "id": id, "state": state::state(&sys, None).key(), "hint": "wait until the mailing is closed" }),
        ));
    }
    if confirmed(&sys) {
        let c = part(&sys, CLOSED).cloned().unwrap_or_default();
        return Ok(
            json!({ "mailing": id, "closedAt": c.get("closedAt"), "closedBy": c.get("closedBy") }),
        );
    }
    let at = stamp(host.now());
    let mut ops = Vec::new();
    if held(&sys).is_some_and(|(a, _)| is_own(&a)) {
        ops.extend(detach_ops(&id));
    }
    ops.push(json!({ "op": "update", "id": id, "types": { CLOSED: { "closedAt": at, "closedBy": me } } }));
    crate::mailing::order_expecting(host, &id, &crate::mailing::version_of(&sys), ops)?;
    Ok(json!({ "mailing": id, "closedAt": at, "closedBy": me }))
}

/// Whether a task part names a role of another module (`<ns>:<name>` with a namespace other than
/// the module's and `tasks`): only that module's carrier may detach it.
pub(crate) fn other_module(a: &Map<String, Value>) -> bool {
    attr_str(a, "role")
        .and_then(|r| r.split_once(':').map(|(ns, _)| ns.to_string()))
        .is_some_and(|ns| ns != ORIGIN && ns != "tasks")
}

/// The operations that delete an object as the carrier, from its view read as the carrier: when
/// it carries a task (the module's own, or one without a role of another module), every end of
/// the task unlinked and the task detached first, in the same order. The kernel asks `delete` on
/// every type an object carries, the marker `tasks:Open` (and the record `tasks:Escalation`)
/// included, on which the carrier holds no rights; detaching `tasks:Task` takes them off as the
/// account of `tasks`. A task with the role of another module is left (only that module detaches
/// it): the delete then fails.
pub(crate) fn delete_ops(view: &Value) -> Vec<Value> {
    let id = id_of(view);
    let mut ops = Vec::new();
    if has(view, TASK) && !part(view, TASK).is_some_and(other_module) {
        ops.extend(detach_ops(&id));
    }
    ops.push(json!({ "op": "delete", "id": id }));
    ops
}

fn link_ops(id: &str, accounts: &[String]) -> Vec<Value> {
    accounts
        .iter()
        .map(|a| json!({ "op": "link", "reference": "tasks:Task.assignees", "from": id, "to": a }))
        .collect()
}

/// The operations that bring the task of a mailing in step with `w`, as the carrier.
pub fn plan(id: &str, view: &Value, w: Option<&Wanted>) -> Vec<Value> {
    match (held(view), w) {
        (None, None) => vec![],
        (None, Some(w)) => {
            let mut ops = vec![json!({ "op": "attach", "id": id, "type": TASK, "values": {
                "subject": w.subject, "status": "open", "role": w.role, "origin": ORIGIN } })];
            ops.extend(link_ops(id, &w.assignees));
            ops
        }
        // someone else's task: never written, and none of the module's beside it
        (Some((a, _)), _) if !is_own(&a) => vec![],
        (Some(_), None) => detach_ops(id),
        (Some((a, assignees)), Some(w)) => {
            let kind = kind_of(&a);
            let status = attr_str(&a, "status").unwrap_or_default();
            // the closing task stays as it is until the author confirms it
            if w.kind == "closed" && kind == "closed" {
                return vec![];
            }
            let mut values = Map::new();
            if attr_str(&a, "role").as_deref() != Some(w.role) {
                values.insert("role".into(), json!(w.role));
            }
            if attr_str(&a, "subject").as_deref() != Some(w.subject.as_str()) {
                values.insert("subject".into(), json!(w.subject));
            }
            if (kind != w.kind && STATUS_CLOSED.contains(&status.as_str())) || status.is_empty() {
                values.insert("status".into(), json!("open"));
            }
            let mut ops = Vec::new();
            if !values.is_empty() {
                ops.push(json!({ "op": "update", "id": id, "types": { TASK: values } }));
            }
            let mut have = assignees.clone();
            have.sort();
            let mut want = w.assignees.clone();
            want.sort();
            if have != want {
                if !assignees.is_empty() {
                    ops.push(json!({ "op": "unlink", "reference": format!("{TASK}.assignees"), "id": id, "end": "assignees" }));
                }
                ops.extend(link_ops(id, &w.assignees));
            }
            ops
        }
    }
}

/// The errors that tell an input of a mailing is gone or out of reach (a mailbox, letterhead or
/// list deleted or unlinked): the mailing counts as changed. Any other error is passed on.
const GONE: [&str; 6] = [
    "object.not_found",
    "massmail.no_sender",
    "massmail.not_a_mailing",
    "massmail.not_readable",
    "massmail.too_many_parts",
    "content.none",
];

/// The state of a mailing as the task follows it: with the fingerprint of its inputs now when it
/// is prepared and not approved, so that "changed" shows.
pub(crate) fn state_now(host: &dyn Host, view: &Value) -> Result<State, String> {
    let s = state::state(view, None);
    if matches!(s, State::Checked | State::CheckedWithErrors) {
        // inputs that cannot be read any more (a mailbox unlinked) count as a change
        let input = crate::mailing::from_view(host, view.clone(), true)
            .and_then(|m| crate::mailing::input_fingerprint(host, &m));
        return match input {
            Ok(i) => Ok(state::state(view, Some(&i))),
            Err(e) if GONE.contains(&error_id_of(&e).as_deref().unwrap_or_default()) => {
                Ok(State::Changed)
            }
            Err(e) => Err(e),
        };
    }
    Ok(s)
}

/// Bring the task of a mailing in step with its state, as the carrier. Answers whether it wrote.
/// A frozen mailing, or an object that is no longer a mailing, is left alone.
pub fn sync(host: &dyn Host, id: &str) -> Result<bool, String> {
    let view = match host.get_as_system(id) {
        Ok(v) => v,
        Err(e) if error_id_of(&e).as_deref() == Some("object.not_found") => return Ok(false),
        Err(e) => return Err(e),
    };
    if !has(&view, MAILING) || view.get("frozen").and_then(Value::as_bool) == Some(true) {
        return Ok(false);
    }
    let s = state_now(host, &view)?;
    let ops = plan(&id_of(&view), &view, wanted(&view, s).as_ref());
    if ops.is_empty() {
        return Ok(false);
    }
    host.order_as_system(&Value::Array(ops))?;
    Ok(true)
}

/// Whether the task a mailing carries fits its state, as the transaction hook checks it: the kind
/// and role of the module's task, or none. "Checked" and "changed" are one here; someone else's
/// task always fits.
pub fn fits(view: &Value) -> bool {
    let s = state::state(view, None);
    let want = wanted(view, s);
    let alt = match s {
        State::Checked | State::CheckedWithErrors => wanted(view, State::Changed),
        _ => None,
    };
    match held(view) {
        None => want.is_none(),
        Some((a, _)) if !is_own(&a) => true,
        Some((a, _)) => {
            let kind = kind_of(&a);
            let role = attr_str(&a, "role").unwrap_or_default();
            [want, alt]
                .iter()
                .flatten()
                .any(|w| w.kind == kind && w.role == role)
        }
    }
}
