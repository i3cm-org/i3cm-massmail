//! The task of a mailing: a `tasks:Task` the module attaches to the `massmail:Mailing` while a
//! person has to act on it, and detaches again once nothing is left to do.
//!
//! **One state.** Whether a task hangs at a mailing, and which, follows from the mailing's own
//! attributes alone ([`wanted`]). [`sync_task`] compares what is wanted with what is there and
//! attaches, writes or detaches; it runs after every write that changes that state. The task is a
//! notice, never a condition: no operation checks whether a task hangs.
//!
//! The first state that applies counts ("draft" includes the status `rendering`):
//!
//! | state | mailing | `role` | `assignees` | `subject` |
//! |---|---|---|---|---|
//! | none | `cancelled` | | | |
//! | `prepare_failed` | draft, a part `massmail:Preparing` in its error state | `massmail:author` | `createdBy` | `prepare_failed · <error_id>` |
//! | `prepare_stalled` | draft, a part `massmail:Preparing` without a portion for 60 minutes | `massmail:author` | `createdBy` | `prepare_stalled · <prepareSince>` |
//! | none | draft with a part `massmail:Preparing` being worked through | | | |
//! | `check_needed` | draft, every row loaded (`loaded = rows > 0`), `renderedHash` empty | `massmail:author` | `createdBy` | `check_needed` |
//! | `rows_failed` | draft, every row checked, `checkFailed > 0` | `massmail:author` | `createdBy` | `rows_failed · <checkFailed>/<rows>` |
//! | `approve` | draft, every row checked, `checkFailed = 0` | `massmail:approver` | none | `approve · <rows>` (` · four-eyes`) |
//! | `handover_stopped` | approved, `handRestingSince` set | `massmail:approver` | the `dispatcher` | `handover_stopped · <handRestingSince>` |
//! | `rows_not_handed` | approved, every row handed over, `failedRows > 0`, `failedAckAt` empty | `massmail:approver` | the `dispatcher` | `rows_not_handed · <failedRows>/<rows>` |
//! | none | anything else | | | |
//!
//! "Every row checked" is: `rows > 0`, `loaded = rows`, `checkedSeq = rows`, `renderedHash` set,
//! `checkFailed` set, no part `massmail:Preparing`. A missing `checkFailed` (a mailing checked
//! before the count existed) counts as not checked completely: no task on suspicion.
//!
//! The subject carries no sentence and nothing from the mailing (no name, no mail subject, no
//! address, no value of the list): only the key of the state and a number, a time (UTC, RFC 3339)
//! or a code. People who may read tasks but not the mailing see it too.
//!
//! **What the module writes.** On attaching: `subject`, `status: "open"`, `role`, `origin:
//! "massmail"`, every other attribute of the task named empty (an earlier part of the type may
//! bring old values back), and the link of `assignees` in the same order. While the task stays:
//! `subject` (and `status: "open"` again if someone closed it), and `assignees`, never `role`. On
//! detaching: the ends `assignees`, `escalateTo`, `concerns` and `editor` are unlinked first (the
//! kernel refuses to detach a type that still has links), then the type. A change of role is a
//! detach and an attach in one order.
//!
//! **What the module leaves.** A task part with another role, or none, is someone else's: never
//! written, and none of the module's attached beside it (`foreign`). A part of the module with a
//! `parent`, subtasks or a `recurrence` is left as it is (`blocked`). A write the carrier may not
//! make (`may_as_system`; a mailing outside the module's room) is skipped (`denied`).
//!
//! **One write, from a fresh read.** [`sync_task`] reads the mailing as the carrier immediately
//! before its own write and writes with `expectVersions` on that version: of two syncs at the same
//! time only one attaches. The other fails, and its order with it: with `version.changed` when it
//! read the older version, with `order.retry` when the kernel (0.12.8) finds the object written by
//! an order that committed while this one waited. Both mean: repeat the operation. The schedule
//! `watch` is the exception: it writes the [`plan`] without `expectVersions`, because a
//! `version.changed` would discard its whole run (`crate::watch`).
//!
//! **Where the task is attached.** With [`ATTACH_IN_ORDER`] true the operation attaches the task
//! itself, as the carrier. With it false no operation writes a `role`: where a task would be
//! attached, the mailing gets `taskDue` with the wanted state instead, for the schedule `watch` to
//! attach as the carrier (`crate::watch`), which then runs every 10 minutes instead of every hour.
//! The module as built here attaches in the operation.

use serde_json::{Map, Value, json};

use crate::mailing::{order_expecting, status_of, version_of};
use crate::{Host, MAILING, attr_str, error, part, refs, stamp};

/// The type of a task part, of the module `tasks`.
pub const TASK: &str = "tasks:Task";
/// The responsible role of preparing a mailing.
pub const ROLE_AUTHOR: &str = "massmail:author";
/// The responsible role of approving and handing over.
pub const ROLE_APPROVER: &str = "massmail:approver";
/// `origin` of the module's tasks.
pub const ORIGIN: &str = "massmail";
/// The type of the part of the preparation (`crate::prepare`): while it hangs, the list of the
/// mailing is read, loaded or checked, and the mailing is not completely checked.
pub const PREPARING: &str = "massmail:Preparing";
/// The most characters of a subject.
pub const MAX_SUBJECT: usize = 200;
/// Whether operations attach the task themselves (true), or only write `taskDue` for the schedule
/// `watch` to attach (false). The module is built with true. The rule of the schedule in
/// `i3cm/module.ts` follows it (`crate::watch::WATCH_RRULE`).
pub const ATTACH_IN_ORDER: bool = true;

/// The statuses that close a task; the module's task found closed is opened again.
const STATUS_CLOSED: [&str; 2] = ["done", "cancelled"];

/// The attributes of `tasks:Task` besides `subject`, `status`, `role` and `origin`, named empty on
/// attaching: up to kernel 0.12.8 attaching a type again brings back the values of its earlier part.
pub const TASK_ATTRIBUTES_EMPTIED: [&str; 11] = [
    "description",
    "due",
    "dueDate",
    "deferredTo",
    "followUpAt",
    "plannedAt",
    "doneAt",
    "waitingFor",
    "recurrence",
    "advancedAt",
    "escalatedAt",
];

/// The ends of `tasks:Task` people may link on the module's task; ended before a detach.
pub const TASK_ENDS: [&str; 4] = ["assignees", "escalateTo", "concerns", "editor"];

/// A state of a mailing that wants a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    PrepareFailed,
    PrepareStalled,
    CheckNeeded,
    RowsFailed,
    Approve,
    HandoverStopped,
    RowsNotHanded,
}

impl State {
    /// The key of the state, as in `subject` and `taskDue`.
    pub fn key(self) -> &'static str {
        match self {
            State::PrepareFailed => "prepare_failed",
            State::PrepareStalled => "prepare_stalled",
            State::CheckNeeded => "check_needed",
            State::RowsFailed => "rows_failed",
            State::Approve => "approve",
            State::HandoverStopped => "handover_stopped",
            State::RowsNotHanded => "rows_not_handed",
        }
    }
    /// The responsible role: the author prepares, the approver approves and hands over.
    pub fn role(self) -> &'static str {
        match self {
            State::PrepareFailed
            | State::PrepareStalled
            | State::CheckNeeded
            | State::RowsFailed => ROLE_AUTHOR,
            State::Approve | State::HandoverStopped | State::RowsNotHanded => ROLE_APPROVER,
        }
    }
}

/// The task a mailing should have: state, subject and the accounts to assign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub state: State,
    pub subject: String,
    pub assignees: Vec<String>,
}

fn int(a: &Map<String, Value>, k: &str) -> Option<u64> {
    a.get(k).and_then(Value::as_u64)
}

fn has_part(view: &Value, t: &str) -> bool {
    view.get("parts")
        .and_then(Value::as_array)
        .is_some_and(|p| {
            p.iter()
                .any(|x| x.get("type").and_then(Value::as_str) == Some(t))
        })
}

/// One line without control characters, at most [`MAX_SUBJECT`] characters.
pub fn one_line(s: &str) -> String {
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .join(" ")
        .chars()
        .take(MAX_SUBJECT)
        .collect::<String>()
}

fn subject(state: State, details: &[String]) -> String {
    let mut parts = vec![state.key().to_string()];
    parts.extend(details.iter().cloned());
    one_line(&parts.join(" · "))
}

/// Whether every row of a draft is checked: rows there, all loaded and checked, a fingerprint,
/// nothing being prepared. `checkFailed` missing counts as not checked completely.
fn checked_completely(view: &Value, a: &Map<String, Value>) -> Option<u64> {
    let rows = int(a, "rows").filter(|r| *r > 0)?;
    let loaded = int(a, "loaded").unwrap_or(rows);
    let checked = int(a, "checkedSeq").unwrap_or(0);
    let done = loaded == rows
        && checked == rows
        && attr_str(a, "renderedHash").is_some()
        && !has_part(view, PREPARING);
    (done && a.get("checkFailed").is_some_and(|v| v.is_u64())).then_some(rows)
}

/// A time as the subject names it: UTC, RFC 3339 with seconds; a value that is no time as it is.
fn utc(s: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|t| stamp(t.with_timezone(&chrono::Utc)))
        .unwrap_or_else(|_| s.to_string())
}

fn want(state: State, details: &[String], assignees: Option<String>) -> Option<Wanted> {
    Some(Wanted {
        state,
        subject: subject(state, details),
        assignees: assignees.into_iter().collect(),
    })
}

/// The task the mailing as read (`view`) should have at `now`, or none: the first state of the
/// table in the module's documentation that applies.
pub fn wanted(view: &Value, now: chrono::DateTime<chrono::Utc>) -> Option<Wanted> {
    let a = part(view, MAILING)?;
    match status_of(a).as_str() {
        "draft" | "rendering" => {
            let author = attr_str(a, "createdBy");
            // while the list is being prepared, nobody has to act, unless it failed or stalled
            if let Some(p) = crate::prepare::preparing(view) {
                if crate::prepare::failed(p) {
                    let id = crate::prepare::error_id(p)
                        .filter(|e| crate::prepare::error_id_ok(e))
                        .unwrap_or_else(|| "massmail.unknown".into());
                    return want(State::PrepareFailed, &[id], author);
                }
                if crate::prepare::stalled(p, now) {
                    let since: Vec<String> = attr_str(p, "prepareSince")
                        .map(|s| utc(&s))
                        .into_iter()
                        .collect();
                    return want(State::PrepareStalled, &since, author);
                }
                return None;
            }
            let rows = int(a, "rows").filter(|r| *r > 0)?;
            if int(a, "loaded").unwrap_or(rows) != rows {
                return None;
            }
            if attr_str(a, "renderedHash").is_none() {
                return want(State::CheckNeeded, &[], author);
            }
            let rows = checked_completely(view, a)?;
            match int(a, "checkFailed") {
                Some(0) => {
                    let mut details = vec![rows.to_string()];
                    if a.get("fourEyes").and_then(Value::as_bool) == Some(true) {
                        details.push("four-eyes".into());
                    }
                    want(State::Approve, &details, None)
                }
                Some(n) => want(State::RowsFailed, &[format!("{n}/{rows}")], author),
                None => None,
            }
        }
        "approved" => {
            let rows = int(a, "rows").filter(|r| *r > 0)?;
            let dispatcher = attr_str(a, "dispatcher");
            if let Some(since) = attr_str(a, "handRestingSince") {
                return want(State::HandoverStopped, &[utc(&since)], dispatcher);
            }
            let failed = int(a, "failedRows").unwrap_or(0);
            let open = int(a, "handedSeq").unwrap_or(0) >= rows
                && failed > 0
                && attr_str(a, "failedAckAt").is_none();
            if open {
                return want(
                    State::RowsNotHanded,
                    &[format!("{failed}/{rows}")],
                    dispatcher,
                );
            }
            None
        }
        _ => None,
    }
}

/// The task part of a mailing as the module sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    None,
    /// The module's task: its role, subject, status and assignees.
    Ours {
        role: String,
        subject: String,
        status: String,
        assignees: Vec<String>,
    },
    /// Someone else's task part (another role, or none): never written.
    Foreign,
    /// The module's task with a `parent`, subtasks or a `recurrence`: left as it is.
    Blocked,
}

/// The task part of a mailing view.
pub fn held(view: &Value) -> Held {
    if !has_part(view, TASK) {
        return Held::None;
    }
    let a = part(view, TASK).cloned().unwrap_or_default();
    let s = |k: &str| attr_str(&a, k).unwrap_or_default();
    let role = s("role");
    if role != ROLE_AUTHOR && role != ROLE_APPROVER {
        return Held::Foreign;
    }
    let recurrence = a.get("recurrence").is_some_and(|v| !v.is_null());
    if recurrence || !refs(view, "parent").is_empty() || !refs(view, "subtasks").is_empty() {
        return Held::Blocked;
    }
    Held::Ours {
        role,
        subject: s("subject"),
        status: s("status"),
        assignees: refs(view, "assignees"),
    }
}

/// Whether a task of the module hangs at the mailing as read: one the module writes, or one it
/// leaves for its structure.
pub fn holds_own(view: &Value) -> bool {
    matches!(held(view), Held::Ours { .. } | Held::Blocked)
}

/// The module's task at the mailing as read, as `progress` shows it: `{state, subject, role}`, the
/// state being the key the subject starts with.
pub fn shown(view: &Value) -> Option<Value> {
    if !holds_own(view) {
        return None;
    }
    let a = part(view, TASK)?;
    let subject = attr_str(a, "subject").unwrap_or_default();
    let state = subject.split(" · ").next().unwrap_or_default().to_string();
    Some(json!({ "state": state, "subject": subject, "role": attr_str(a, "role") }))
}

/// What a sync did, for counts and answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing to do.
    None,
    Attached,
    Updated,
    Detached,
    /// A change of role: the old task detached, the new one attached.
    Replaced,
    /// The task is due: `taskDue` written for a later run to attach (attaching not in the operation).
    Due,
    /// Someone else's task part: left, none attached beside it.
    Foreign,
    /// The module's task with a structure `tasks` refuses for a role: left.
    Blocked,
    /// A write the carrier may not make: skipped.
    Denied,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::None => "none",
            Outcome::Attached => "attached",
            Outcome::Updated => "updated",
            Outcome::Detached => "detached",
            Outcome::Replaced => "replaced",
            Outcome::Due => "due",
            Outcome::Foreign => "foreign",
            Outcome::Blocked => "blocked",
            Outcome::Denied => "denied",
        }
    }
}

/// Whether the carrier may do `art` at the task part of object `id`; an error is "no".
fn may(host: &dyn Host, id: &str, art: &str) -> bool {
    host.may_as_system(id, &format!("{art}@{TASK}"))
        .unwrap_or(false)
}

/// The accounts of `assignees` the carrier can read; one it cannot is left out.
fn readable(host: &dyn Host, accounts: &[String]) -> Vec<String> {
    accounts
        .iter()
        .filter(|a| host.get_as_system(a).is_ok())
        .cloned()
        .collect()
}

/// Every end of the task unlinked, then the type detached.
pub fn detach_ops(id: &str) -> Vec<Value> {
    let mut ops: Vec<Value> = TASK_ENDS
        .iter()
        .map(|e| json!({ "op": "unlink", "id": id, "end": e }))
        .collect();
    ops.push(json!({ "op": "detach", "id": id, "type": TASK }));
    ops
}

fn link_ops(id: &str, accounts: &[String]) -> Vec<Value> {
    accounts
        .iter()
        .map(|a| json!({ "op": "link", "reference": format!("{TASK}.assignees"), "from": id, "to": a }))
        .collect()
}

/// The attach of the module's task with its role, and the links of its assignees.
pub fn attach_ops(id: &str, w: &Wanted, assignees: &[String]) -> Vec<Value> {
    let mut values = Map::new();
    values.insert("subject".into(), json!(w.subject));
    values.insert("status".into(), json!("open"));
    values.insert("role".into(), json!(w.state.role()));
    values.insert("origin".into(), json!(ORIGIN));
    for a in TASK_ATTRIBUTES_EMPTIED {
        values.insert(a.into(), Value::Null);
    }
    let mut ops = vec![json!({ "op": "attach", "id": id, "type": TASK, "values": values })];
    ops.extend(link_ops(id, assignees));
    ops
}

/// `taskDue` of the mailing set to `state` (or emptied).
fn due_op(id: &str, state: Option<State>) -> Value {
    json!({ "op": "update", "id": id, "types": { MAILING: { "taskDue": state.map(State::key) } } })
}

/// The operations that bring the task of mailing `id` (read as `view` immediately before) in
/// step, and what they do. `attach` says whether the order attaches the task itself
/// ([`ATTACH_IN_ORDER`]).
pub fn plan(host: &dyn Host, id: &str, view: &Value, attach: bool) -> (Vec<Value>, Outcome) {
    // the clock only where it counts: a preparation that may have stalled
    let now = if has_part(view, PREPARING) {
        host.now()
    } else {
        chrono::DateTime::UNIX_EPOCH
    };
    let want = wanted(view, now);
    let due = part(view, MAILING).and_then(|a| attr_str(a, "taskDue"));
    let mut ops = Vec::new();
    // a `taskDue` left over that nothing asks for any more
    let clear_due = |ops: &mut Vec<Value>| {
        if due.is_some() {
            ops.push(due_op(id, None));
        }
    };
    let outcome = match (held(view), want) {
        (Held::Foreign, w) => {
            return (
                vec![],
                if w.is_some() {
                    Outcome::Foreign
                } else {
                    Outcome::None
                },
            );
        }
        (Held::Blocked, _) => return (vec![], Outcome::Blocked),
        (Held::None, None) => {
            clear_due(&mut ops);
            Outcome::None
        }
        (Held::None, Some(w)) => {
            if !attach {
                if due.as_deref() != Some(w.state.key()) {
                    ops.push(due_op(id, Some(w.state)));
                }
                return (ops, Outcome::Due);
            }
            if !may(host, id, "create") {
                return (vec![], Outcome::Denied);
            }
            ops.extend(attach_ops(id, &w, &readable(host, &w.assignees)));
            clear_due(&mut ops);
            Outcome::Attached
        }
        (Held::Ours { .. }, None) => {
            if !may(host, id, "delete") {
                return (vec![], Outcome::Denied);
            }
            ops.extend(detach_ops(id));
            clear_due(&mut ops);
            Outcome::Detached
        }
        (Held::Ours { role, .. }, Some(w)) if role != w.state.role() => {
            if !may(host, id, "delete") {
                return (vec![], Outcome::Denied);
            }
            ops.extend(detach_ops(id));
            if !attach {
                ops.push(due_op(id, Some(w.state)));
                return (ops, Outcome::Due);
            }
            if !may(host, id, "create") {
                return (vec![], Outcome::Denied);
            }
            ops.extend(attach_ops(id, &w, &readable(host, &w.assignees)));
            clear_due(&mut ops);
            Outcome::Replaced
        }
        (
            Held::Ours {
                subject,
                status,
                assignees,
                ..
            },
            Some(w),
        ) => {
            let closed = STATUS_CLOSED.contains(&status.as_str());
            let mut want_assignees = readable(host, &w.assignees);
            want_assignees.sort();
            let mut have = assignees.clone();
            have.sort();
            if subject == w.subject && !closed && have == want_assignees {
                clear_due(&mut ops);
                return (ops, Outcome::None);
            }
            if !may(host, id, "write") {
                return (vec![], Outcome::Denied);
            }
            if subject != w.subject || closed {
                let mut values = json!({ "subject": w.subject });
                if closed {
                    values["status"] = json!("open");
                }
                ops.push(json!({ "op": "update", "id": id, "types": { TASK: values } }));
            }
            if have != want_assignees {
                ops.push(json!({ "op": "unlink", "id": id, "end": "assignees" }));
                ops.extend(link_ops(id, &want_assignees));
            }
            clear_due(&mut ops);
            Outcome::Updated
        }
    };
    (ops, outcome)
}

/// [`plan`], and before it a part of the preparation detached that hangs at a mailing which is no
/// draft any more (approved or cancelled): nobody works through it there.
pub fn plan_with_part(
    host: &dyn Host,
    id: &str,
    view: &Value,
    attach: bool,
) -> (Vec<Value>, Outcome) {
    let stale = has_part(view, PREPARING)
        && part(view, MAILING)
            .is_some_and(|a| !matches!(status_of(a).as_str(), "draft" | "rendering"));
    if !stale {
        return plan(host, id, view, attach);
    }
    let mut after = view.clone();
    if let Some(parts) = after.get_mut("parts").and_then(Value::as_array_mut) {
        parts.retain(|p| p.get("type").and_then(Value::as_str) != Some(PREPARING));
    }
    let mut ops = vec![json!({ "op": "detach", "id": id, "type": PREPARING })];
    let (t, outcome) = plan(host, id, &after, attach);
    ops.extend(t);
    (ops, outcome)
}

/// Reads mailing `id` afresh as the carrier and brings its task in step in a write of its own, at
/// the version read ([`plan`]). A mailing that is gone has nothing to do. Call it after the write
/// that changed the mailing.
///
/// The operation and its sync run in one order of the kernel. A sync that loses a race
/// (`version.changed`, or `order.retry` on kernel 0.12.8) fails, and the callers pass that error
/// on on purpose: the whole call is rolled back, `mail:sendRendered` included, nothing is written,
/// and the caller repeats the call.
pub fn sync_task(host: &dyn Host, id: &str) -> Result<Outcome, String> {
    sync_task_with(host, id, ATTACH_IN_ORDER)
}

/// [`sync_task`] with the place of attaching given.
pub fn sync_task_with(host: &dyn Host, id: &str, attach: bool) -> Result<Outcome, String> {
    let view = match host.get_as_system(id) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") => return Ok(Outcome::None),
        Err(e) => return Err(e),
    };
    if part(&view, MAILING).is_none() {
        return Err(error(
            "massmail.not_a_mailing",
            "the object is not a mailing",
            json!({ "id": id, "hint": "give the id of a massmail:Mailing" }),
        ));
    }
    let (ops, outcome) = plan_with_part(host, id, &view, attach);
    if !ops.is_empty() {
        order_expecting(host, id, &version_of(&view), ops)?;
    }
    Ok(outcome)
}

/// Puts the outcome of a sync into an operation's answer as `task`, unless nothing was to do.
pub fn answer(out: &mut Value, outcome: Outcome) {
    if outcome != Outcome::None {
        out["task"] = json!(outcome.as_str());
    }
}
