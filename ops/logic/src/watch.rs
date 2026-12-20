//! The module's one schedule, `watch`: a check of the mailings the operations cannot keep in step
//! themselves. It runs every hour as the carrier `system` (with [`ATTACH_IN_ORDER`] false every 10
//! minutes, see [`rrule`]) and finds:
//!
//! - an approved mailing whose generator rests (the kernel let it rest after three failed runs):
//!   `handRestingSince` set, which brings the task `handover_stopped` to the dispatcher;
//! - an approved mailing with `handRestingSince` set whose generator runs again or is gone:
//!   `handRestingSince` emptied, the task detached;
//! - a mailing whose task is not the wanted one, and, when the operations do not attach tasks
//!   themselves, a mailing with `taskDue`: the task attached and `taskDue` emptied, or only emptied
//!   when nothing is wanted any more;
//! - a preparation without a portion for an hour: the task `prepare_stalled` to the author;
//! - a part of the preparation at a mailing that is no draft any more (cancelled): detached.
//!
//! **Candidates.** The mailings of the filters `@massmail:handingOver` (approved, with a
//! generator), `@massmail:ownTasks` (carrying a task of the module), `@massmail:taskDue` and
//! `@massmail:preparing` (carrying the part of the preparation), read as the carrier in pages of
//! [`PAGE`] to the end of each list, ordered by id, each once. A draft whose preparation had a
//! portion within the last hour is passed over: the drone works on it, and its lock would fail
//! the write.
//!
//! **Where a run starts.** A run is numbered by the time it was scheduled for (`scheduled`, which
//! the kernel adds), in seconds since 1970, divided by the interval of the schedule. It starts at
//! the candidate with the index (number × [`SECTION`]) modulo their count and goes round from
//! there. So consecutive runs follow on from each other: while the list stays the same, every
//! candidate is in the first section of a run within ⌈count / 10⌉ runs, even when no run gets
//! past its first section. Nothing is stored between runs: a run that fails takes nothing with it,
//! and the next one starts further on.
//!
//! **Sections and budget.** The candidates are visited in sections of [`SECTION`]; the first
//! always runs. No section starts once [`SECTION_BUDGET_MS`] have passed since the start of the
//! run, and no mailing is visited (nor written) once [`WRITE_BUDGET_MS`] have passed: the run
//! ends, and `left` counts the candidates not visited. The order of a run has 10 seconds.
//!
//! **Writes.** Each mailing is read afresh as the carrier and written at most once, only where
//! something changes, without `expectVersions`: a `version.changed` would discard the whole run.
//! A write on a state that changed meanwhile is set right by the next sync. The exception is a
//! write that attaches a task: it expects the version read, so that an attach at the same moment
//! as an operation's ends as `version.changed` (passing) and not as `type.already_attached`, which
//! would count as a failure of the schedule. The task is brought in step in the same write
//! ([`task::plan`]).
//!
//! **One run is one order.** The kernel gives a schedule no sections of their own: a write that
//! fails (a lock someone holds, an attach at the same moment as an operation's, which ends as
//! `version.changed`) discards everything the run wrote, for other mailings too, whether or not
//! the module catches the error; the kernel then answers the run with the first error of the
//! failed write in any case. The run passes errors on unchanged all the same: a failed read is not
//! replaced by the kernel, and so the `error_id` the kernel sees is the same either way. A passing
//! conflict (`lock.held`, `lock.expired`, `version.changed`, `order.retry`, `tenant.busy`) does
//! not count as a failure of the schedule, and the kernel runs the occurrence again while it is
//! due. A mailing whose write fails lastingly discards every run that reaches it.
//!
//! **One mailing does not stop the schedule.** Any other error counts as a failure, and after
//! three failures in a row the kernel lets the schedule rest, for every mailing of the tenant. So
//! a run leaves out a mailing it cannot read (any error but a passing conflict) and a mailing the
//! carrier may not write (`may_as_system`, `write@massmail:Mailing`), and counts them as
//! `skipped`; a passing conflict on reading goes out unchanged. A write the kernel refuses for
//! another reason still fails the run, and three such runs let the schedule rest.
//!
//! Module code cannot read the locks of an object, so a run does not leave locked mailings out.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::mailing::status_of;
use crate::task::{self, ATTACH_IN_ORDER, PREPARING, TASK};
use crate::{Host, MAILING, attr_str, error, items, part, stamp};

/// The rule of the schedule while operations attach tasks themselves.
pub const RRULE_HOURLY: &str = "FREQ=HOURLY";
/// The rule of the schedule while operations only write `taskDue` ([`ATTACH_IN_ORDER`] false).
pub const RRULE_FALLBACK: &str = "FREQ=MINUTELY;INTERVAL=10";
/// The rule the module declares for `watch` (`i3cm/module.ts`): it must fit [`ATTACH_IN_ORDER`].
pub const WATCH_RRULE: &str = rrule(ATTACH_IN_ORDER);
/// Mailings per section; also the step by which the start moves from run to run.
pub const SECTION: usize = 10;
/// Objects per page of a candidate list.
pub const PAGE: u64 = 500;
/// No section starts after this time since the start of a run.
pub const SECTION_BUDGET_MS: i64 = 4000;
/// No mailing is visited or written after this time since the start of a run.
pub const WRITE_BUDGET_MS: i64 = 7000;
/// The lists of candidates: type and named filter.
pub const LISTS: [(&str, &str); 4] = [
    (MAILING, "@massmail:handingOver"),
    (TASK, "@massmail:ownTasks"),
    (MAILING, "@massmail:taskDue"),
    (PREPARING, "@massmail:preparing"),
];

/// The rule of the schedule for a place of attaching.
pub const fn rrule(attach_in_order: bool) -> &'static str {
    if attach_in_order {
        RRULE_HOURLY
    } else {
        RRULE_FALLBACK
    }
}

/// The interval of the schedule in seconds, as its rule says.
pub const fn interval_secs(attach_in_order: bool) -> i64 {
    if attach_in_order { 3600 } else { 600 }
}

/// The index of the candidate a run starts at: (number of the run × [`SECTION`]) modulo the count,
/// the number being the scheduled time in seconds since 1970 divided by the interval.
pub fn start_index(scheduled_secs: i64, interval: i64, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let run = scheduled_secs.div_euclid(interval) as i128;
    (run * SECTION as i128).rem_euclid(count as i128) as usize
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Run {
    /// Every candidate, in the order of the lists' ids.
    pub candidates: Vec<String>,
    /// The index the run started at.
    pub start: usize,
    /// The candidates visited, in the order of the visits.
    pub visited: Vec<String>,
    /// The mailings written.
    pub written: Vec<String>,
    /// The candidates visited but left out: not readable, or not writable by the carrier.
    pub skipped: Vec<String>,
}

impl Run {
    fn answer(&self) -> Value {
        json!({
            "candidates": self.candidates.len(),
            "visited": self.visited.len(),
            "written": self.written.len(),
            "skipped": self.skipped.len(),
            "left": self.candidates.len() - self.visited.len(),
        })
    }
}

/// The ids of every object of a named filter, read as the carrier, page by page to the end.
fn list(host: &dyn Host, t: &str, filter: &str, into: &mut BTreeSet<String>) -> Result<(), String> {
    let mut after: Option<String> = None;
    loop {
        let mut f = json!({ "where": filter, "limit": PAGE });
        if let Some(a) = &after {
            f["after"] = json!(a);
        }
        let (found, next) = items(&host.query_as_system(t, &f)?);
        for v in &found {
            if let Some(id) = v.get("id").and_then(Value::as_str) {
                into.insert(id.to_string());
            }
        }
        match next {
            Some(n) if !found.is_empty() => after = Some(n),
            _ => return Ok(()),
        }
    }
}

/// The state of every generator of the module by id, as the kernel lists them; `None` when the
/// list cannot be read: then nothing is decided about a resting generator.
fn generators(host: &dyn Host) -> Option<BTreeMap<String, String>> {
    let list = host.generator(&json!({ "action": "list" })).ok()?;
    Some(
        items(&list)
            .0
            .iter()
            .filter_map(|g| {
                Some((
                    g.get("id")?.as_str()?.to_string(),
                    g.get("state")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                ))
            })
            .collect(),
    )
}

/// The new value of `handRestingSince` of an approved mailing, if it changes: now when its
/// generator rests and nothing is set, empty when it is set and the generator runs or is gone.
fn hand_resting(
    a: &Map<String, Value>,
    generators: Option<&BTreeMap<String, String>>,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let generators = generators?;
    let resting = attr_str(a, "generator")
        .and_then(|g| generators.get(&g))
        .is_some_and(|s| s == "resting");
    match (resting, attr_str(a, "handRestingSince")) {
        (true, None) => Some(json!(stamp(now))),
        (false, Some(_)) => Some(Value::Null),
        _ => None,
    }
}

/// A view with one attribute of a type set, as it will be after the write.
fn with_attr(view: &Value, t: &str, k: &str, v: Value) -> Value {
    let mut out = view.clone();
    if let Some(parts) = out.get_mut("parts").and_then(Value::as_array_mut) {
        for p in parts {
            if p.get("type").and_then(Value::as_str) == Some(t)
                && let Some(a) = p.get_mut("attributes").and_then(Value::as_object_mut)
            {
                a.insert(k.into(), v.clone());
            }
        }
    }
    out
}

/// The conflicts the kernel counts as passing for a schedule: no failure, the run comes again.
pub const PASSING: [&str; 5] = [
    "lock.held",
    "lock.expired",
    "version.changed",
    "order.retry",
    "tenant.busy",
];

/// Whether an error is one of the passing conflicts.
pub fn passing(e: &str) -> bool {
    crate::mailing::error_id_of(e).is_some_and(|id| PASSING.contains(&id.as_str()))
}

/// What a visit did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
    Nothing,
    Written,
    Skipped,
}

/// One candidate: read afresh as the carrier, what is needed decided, written at most once and
/// without `expectVersions` (but for an attach of a task). A candidate that cannot be read (but
/// for a passing conflict, which goes out) or that the carrier may not write is left out.
fn visit(
    host: &dyn Host,
    id: &str,
    now: chrono::DateTime<chrono::Utc>,
    generators: Option<&BTreeMap<String, String>>,
) -> Result<Visit, String> {
    let view = match host.get_as_system(id) {
        Ok(v) => v,
        Err(e) if e.contains("object.not_found") => return Ok(Visit::Nothing),
        Err(e) if passing(&e) => return Err(e),
        Err(_) => return Ok(Visit::Skipped),
    };
    // a task of the module's role at something that is no mailing: not the module's to write
    let Some(a) = part(&view, MAILING) else {
        return Ok(Visit::Nothing);
    };
    // a preparation at work: the drone's, and its lock would fail the write
    if matches!(status_of(a).as_str(), "draft" | "rendering")
        && let Some(p) = crate::prepare::preparing(&view)
        && !crate::prepare::failed(p)
        && !crate::prepare::stalled(p, now)
    {
        return Ok(Visit::Nothing);
    }
    let mut ops = Vec::new();
    let mut after = view.clone();
    if status_of(a) == "approved"
        && let Some(v) = hand_resting(a, generators, now)
    {
        ops.push(
            json!({ "op": "update", "id": id, "types": { MAILING: { "handRestingSince": v } } }),
        );
        after = with_attr(&view, MAILING, "handRestingSince", v);
    }
    // the run attaches itself, in either place of attaching: it runs as the carrier
    let (task_ops, _) = task::plan_with_part(host, id, &after, true);
    ops.extend(task_ops);
    if ops.is_empty() {
        return Ok(Visit::Nothing);
    }
    // a write the carrier may not make would fail every run that reaches the mailing
    // (a passing conflict of that question goes out, as one of the read does)
    match host.may_as_system(id, &format!("write@{MAILING}")) {
        Ok(true) => {}
        Err(e) if passing(&e) => return Err(e),
        Ok(false) | Err(_) => return Ok(Visit::Skipped),
    }
    // an attach that meets an operation's attach would fail with `type.already_attached`, which is
    // no passing conflict; at the version read the race ends as `version.changed` instead
    if ops
        .iter()
        .any(|o| o["op"] == "attach" && o["type"] == task::TASK)
    {
        crate::mailing::order_expecting(host, id, &crate::mailing::version_of(&view), ops)?;
    } else {
        host.order_as_system(&Value::Array(ops))?;
    }
    Ok(Visit::Written)
}

/// `watch` with the place of attaching given (its interval follows from it).
pub fn run(host: &dyn Host, params: &Value, attach_in_order: bool) -> Result<Run, String> {
    if !host.is_system()? {
        return Err(error(
            "massmail.module_only",
            "only the module's schedule runs watch",
            json!({ "hint": "watch runs by itself as a schedule of the module; there is nothing to call" }),
        ));
    }
    let start = host.now();
    let scheduled = params
        .get("scheduled")
        .and_then(Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp())
        .unwrap_or_else(|| start.timestamp());
    let mut found = BTreeSet::new();
    for (t, filter) in LISTS {
        list(host, t, filter, &mut found)?;
    }
    let mut run = Run {
        candidates: found.into_iter().collect(),
        ..Run::default()
    };
    let n = run.candidates.len();
    if n == 0 {
        return Ok(run);
    }
    run.start = start_index(scheduled, interval_secs(attach_in_order), n);
    let generators = generators(host);
    let ms = |t: chrono::DateTime<chrono::Utc>| (t - start).num_milliseconds();
    let order: Vec<String> = (0..n)
        .map(|i| run.candidates[(run.start + i) % n].clone())
        .collect();
    'sections: for (s, section) in order.chunks(SECTION).enumerate() {
        if s > 0 && ms(host.now()) >= SECTION_BUDGET_MS {
            break;
        }
        for id in section {
            let now = host.now();
            if ms(now) >= WRITE_BUDGET_MS {
                break 'sections;
            }
            run.visited.push(id.clone());
            // an error fails the run as it is: the kernel would discard it anyway
            match visit(host, id, now, generators.as_ref())? {
                Visit::Written => run.written.push(id.clone()),
                Visit::Skipped => run.skipped.push(id.clone()),
                Visit::Nothing => {}
            }
        }
    }
    Ok(run)
}

/// `watch` (schedule, as the carrier `system`; the kernel adds `scheduled`): one run over the
/// candidates, see the module documentation above. Answers `{candidates, visited, written,
/// skipped, left}`.
/// Anyone but the carrier gets `massmail.module_only`.
pub fn watch(host: &dyn Host, params: &Value) -> Result<Value, String> {
    run(host, params, ATTACH_IN_ORDER).map(|r| r.answer())
}
