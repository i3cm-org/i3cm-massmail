//! A fake kernel for the tests, with the parts of the modules `mail` and `tasks` the module uses.
//!
//! - **Objects** carry parts (types with attributes), references by end, content, a version, the
//!   account that created them and whether they are frozen. Orders take `create` (with `ref`),
//!   `update`, `delete`, `attach`, `detach`, `link`, `unlink`, `content` (from an upload ticket)
//!   and `freeze`, and `{ops, expectVersions}`. A frozen object refuses every write
//!   (`object.frozen`); a type marked `@noFreeze` refuses the freeze (`object.no_freeze`).
//! - **Identity:** the caller (`me`, see [`Fake::as_`]) or the module's carrier ([`CARRIER`]) for
//!   what the code writes and reads `as_system`. Hooks run in the identity of the write that fired
//!   them; transaction hooks as the carrier.
//! - **Rights:** everything is allowed except what [`Fake::deny`] names for an account (`art@type`
//!   or `*`), and what [`Fake::deny_at`] refuses at one room only; writes of the caller are
//!   checked as `create@T` (create, attach), `write@T` (update, link, unlink, content) and `delete@T` (delete, detach).
//!   A freeze asks `freeze@T` on every type the object carries (its parts take the right of the
//!   whole), as the kernel does; the carrier holds `freeze` only on the types the profile
//!   `keeper` of `i3cm/module.ts` names. `may` with `freeze` (no type) answers for the whole
//!   object as the kernel does: no `@noFreeze` type on it or a part, and `freeze` on every type
//!   it carries, also one in [`Fake::unreadable_types`], whose parts no view shows. Objects in [`Fake::veiled`] are
//!   found by no query of the module, the carrier's included (as in a room its rights do not
//!   reach), while `mail` finds them; a query of a type in [`Fake::failing_queries`] fails.
//! - **Hooks** are read from `i3cm/module.ts` and run through [`crate::operation`]: `before`
//!   (read only) and `after`, dispatched as the kernel (0.13.0-alpha.1) does: `create` runs the hooks of
//!   the types it names; `update` and `delete` run the hooks of every type the object carries,
//!   whatever types the operation names (`op.types` tells which it writes); an attach of `T` runs
//!   first the `attach` hooks of every type of the object (`T` included, with `typeName`), then
//!   the `create` hooks of `T` only, with `op` in the shape of a create (`{"op": "attach", "id",
//!   "types": {T: values}}`); a detach likewise the `detach` hooks of every type, then the
//!   `delete` hooks of `T` only (`op` `{"op": "detach", "id", "type"}`); `link` and `unlink` run
//!   the hooks at both ends. The parts deleted with a whole run no hooks and get no entry of their
//!   own. `transaction` hooks run once at the end of a job with the list of changed objects.
//!   Depth 16.
//! - **Jobs:** [`Fake::run`] runs an operation as one order of the kernel: when it fails, or any
//!   order or call in it failed, everything it wrote is undone.
//! - **mail:** `compose` with a finished `original` (`{ticket, sha256}`; without it, with a
//!   parameter that builds a message, without `key` next to `campaign` or with another SHA-256:
//!   `mail.bad_params`): the mailing named as `campaign` must name the caller as its `dispatcher`
//!   and the mailbox (`mail.campaign_not_released`); From must be the mailbox's sender address,
//!   To and Cc the addresses of `to` and `cc`, and no Bcc header (`mail.header_mismatch`, `{header,
//!   expected, got}`); a key stored before answers `existing`. The mail gets `campaign`,
//!   `campaignKey`, the unique `campaignSlot`, `sendStatus` `draft`, the envelope as `envelope`
//!   and the original as content, linked to its `mail:Campaign`, created with the first mail.
//!   A mail of a campaign, unsent and not frozen, is written (update, content, link, unlink) only
//!   with the marker `create@mail:CampaignWrite`, which the carrier holds unless a test takes it.
//!   Objects of `massmail:Row` are part of their mailing: deleted and frozen with it.
//! - **References protect their target** (as the kernel that protects referenced objects): a
//!   delete leaves the references pointing to what it deleted; at the end of a job, a live
//!   reference from an object that is not frozen to anything the job deleted refuses the whole job
//!   (`object.referenced`, `{blockers: [{object, type, field, target}], total, more_hidden}`, at
//!   most 100 named; a reference from an object in [`Fake::unreadable`] only sets `more_hidden`).
//!   Then the references to deleted objects are dropped. The parts of a whole (`massmail:Row`,
//!   `massmail:Delivery`, `massmail:Asset` of a mailing) go with it. [`Host::blockers_as_system`]
//!   answers the same for objects as if they were deleted now (with their parts), read only and
//!   without hooks ([`Fake::blind_blockers`] makes it see nothing). When `mail`
//!   deletes a campaign it first drops the link of its unfrozen mails to it (its own reference).
//! - **mail, campaigns:** `pauseCampaign`, `resumeCampaign` (also of a cancelled campaign),
//!   `cancelCampaign` (marks the campaign `cancelled`, created when there is none, then in
//!   sections of [`Fake::cancel_section`] mails: the order to send is detached and the send log
//!   says `withdrawn`, as `mail`'s carrier; the mail itself stays `draft`), `deleteCampaign`
//!   (releases the cancelled mails of older versions still in the
//!   send window, `inWindow`, first, 50 per call, answering `more` while some are left; then
//!   `mail.campaign_in_use` while open mails of it exist; with `probe: true` it only answers
//!   `{allowed, releasable, open, sent, failed, more, deletable}`) and the errors
//!   `mail.campaign_cancelled`, `mail.campaign_busy`, `mail.campaign_paused` (given with [`Fake::answer`]). `cancelCampaign` and `deleteCampaign`
//!   are asked at the room of the mailbox (its `room` reference, else where it lies): who may not
//!   create mails there gets `mail.not_sender`; then they take the mailing's `dispatcher`, a
//!   mailing with `status` `cancelled`, the marker `create@mail:CampaignWrite` there, and for
//!   `deleteCampaign` also `create@mail:SendRight` there (`mail.not_campaign_dispatcher`); the
//!   probe answers missing rights as data instead (`{probe: true, allowed: false, reason, mailing,
//!   mailbox}`, else `allowed: true`), as `mail` 0.16.1 does; every call for a campaign in
//!   [`Fake::failing_campaigns`] fails. [`Fake::send_all`] plays the sending
//!   drone: every mail with `mail:SendOrder` whose campaign is not paused is sent, written as
//!   `mail`'s carrier through the hooks.
//! - **tasks:** one task per object (a second attach is `type.already_attached`), a status of
//!   `open`, `done`, `cancelled`; a task with a `role` is never set `done` or `cancelled`
//!   (`tasks.status_reserved`), and is not detached while an end of it is linked
//!   (`reference.type_lost`); a task with the role of a module (`<ns>:<name>`, `ns` not `tasks`)
//!   is detached only by that module's carrier (`tasks.part_reserved`). A task that is open or has a role carries the marker `tasks:Open`
//!   ([`TASK_OPEN`]), kept after every order and every [`Fake::edit`] as `tasks` keeps it (without
//!   hooks, the version unchanged); detaching `tasks:Task` takes the marker and the record
//!   `tasks:Escalation` with it. The carrier holds no right on either (the profiles name none), so
//!   it cannot delete an object that carries a task: it detaches the task first. A view leaves out
//!   the references to objects in [`Fake::unreadable`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, TimeZone, Utc};
use serde_json::{Map, Value, json};

use crate::*;

pub(crate) const EX: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/club-invitation"
);

/// A file of the example mailing.
pub(crate) fn ex(name: &str) -> Vec<u8> {
    std::fs::read(format!("{EX}/{name}")).unwrap()
}

/// The account the fake gives the module's carrier.
pub(crate) const CARRIER: &str = "massmail:system";
/// The carrier of the module `mail`.
pub(crate) const MAIL_CARRIER: &str = "mail:system";
/// The marker `tasks` attaches to an object while its task is open or has a role.
pub(crate) const TASK_OPEN: &str = "tasks:Open";
/// The record of an escalation, which `tasks` attaches to an escalated task.
pub(crate) const TASK_ESCALATION: &str = "tasks:Escalation";
/// The ends `tasks:Task` declares.
const TASK_DECLARED_ENDS: [&str; 7] = [
    "assignees",
    "escalateTo",
    "concerns",
    "editor",
    "parent",
    "series",
    "current",
];
/// The room of the mailbox and its mails.
pub(crate) const MAIL_ROOM: &str = "r-mail";
/// The module room.
pub(crate) const MODULE_ROOM: &str = "r1";
/// The addresses of a header of a message, in lower case (folded lines joined).
pub(crate) fn header_addresses(message: &str, name: &str) -> Vec<String> {
    let head = message
        .split("\r\n\r\n")
        .next()
        .unwrap_or_default()
        .replace("\r\n ", " ")
        .replace("\r\n\t", " ");
    let prefix = format!("{}:", name.to_ascii_lowercase());
    head.split("\r\n")
        .filter(|l| l.to_ascii_lowercase().starts_with(&prefix))
        .flat_map(|l| {
            l[prefix.len()..]
                .split(',')
                .map(|a| {
                    let a = a.trim();
                    match (a.rfind('<'), a.rfind('>')) {
                        (Some(i), Some(j)) if i < j => a[i + 1..j].to_lowercase(),
                        _ => a.to_lowercase(),
                    }
                })
                .filter(|a| !a.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Parameters of `mail:compose` that build a message; next to `original` they are refused.
const COMPOSE_BUILD: [&str; 7] = [
    "replyTo",
    "fromName",
    "subject",
    "markdown",
    "inReplyTo",
    "references",
    "attachments",
];

/// Open mails `deleteCampaign` reads (and counts) at most.
pub const OPEN_READ: usize = 100;

/// Cancelled mails `deleteCampaign` releases per call.
pub const RELEASE_SECTION: usize = 50;

/// Types that refuse a freeze while attached.
const NO_FREEZE: [&str; 4] = [PREPARING, DISCARDING, HANDOVER, STOPPING];

/// Whether a type refuses the freeze of its object: the work types and every failure type
/// (`<Type>Failure`, which the kernel declares `@noFreeze`).
pub(crate) fn no_freeze(t: &str) -> bool {
    NO_FREEZE.contains(&t) || t.ends_with("Failure")
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Obj {
    pub room: String,
    pub parts: BTreeMap<String, Map<String, Value>>,
    pub refs: BTreeMap<String, Vec<String>>,
    pub content: Option<(Vec<u8>, String, String)>,
    pub version: i64,
    pub created_by: Option<String>,
    pub frozen: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Kernel {
    pub objects: BTreeMap<String, Obj>,
    pub uploads: BTreeMap<String, Vec<u8>>,
    pub next: u64,
}

/// One changed object of a job, for the transaction hooks.
#[derive(Clone, Default, Debug)]
pub(crate) struct Change {
    pub kinds: BTreeSet<String>,
    pub deleted: bool,
    pub types: BTreeSet<String>,
    pub attached: BTreeSet<String>,
    pub detached: BTreeSet<String>,
    pub by: BTreeSet<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Hook {
    pub type_: Option<String>,
    pub on: Vec<String>,
    pub phase: String,
    pub end: Option<String>,
    pub op: String,
}

pub(crate) struct Fake {
    pub k: RefCell<Kernel>,
    /// The identities of the frames running: the caller at the bottom.
    ident: RefCell<Vec<String>>,
    /// Rights refused: account → arts (`art@type` or `*`).
    pub denied: RefCell<BTreeMap<String, BTreeSet<String>>>,
    /// Rights refused at one room only: (account, room, art) ([`Fake::deny_at`]).
    pub denied_at: RefCell<BTreeSet<(String, String, String)>>,
    /// Objects the caller cannot read.
    pub hidden: RefCell<BTreeSet<String>>,
    /// Objects the carrier cannot read while the caller may (a person's own object in a room the
    /// carrier does not reach): `blockers` as the carrier counts them as hidden only.
    pub carrier_blind: RefCell<BTreeSet<String>>,
    /// Objects nobody of the module reads, the carrier included: references to them are left out
    /// of every view.
    pub unreadable: RefCell<BTreeSet<String>>,
    /// Types nobody of the module reads, the carrier included: their parts are left out of every
    /// view (the kernel still asks rights on them).
    pub unreadable_types: RefCell<BTreeSet<String>>,
    /// Objects the module's queries do not find, the carrier's included (a room its rights do
    /// not reach); `mail` finds them.
    pub veiled: RefCell<BTreeSet<String>>,
    /// Types every query of the module for which fails (`query.failed`).
    pub failing_queries: RefCell<BTreeSet<String>>,
    clock: RefCell<DateTime<Utc>>,
    /// Milliseconds the clock moves on at every reading.
    pub tick: RefCell<i64>,
    /// Every `call`: operation and parameters.
    pub calls: RefCell<Vec<(String, Value)>>,
    /// Every `generator` request.
    pub generator_requests: RefCell<Vec<Value>>,
    /// Answers given for the next calls of an operation, before the fake's own behaviour.
    answers: RefCell<BTreeMap<String, VecDeque<Result<Value, String>>>>,
    /// The first failure of an order or call in the running job.
    failure: RefCell<Option<String>>,
    /// Changes of the running job.
    changes: RefCell<BTreeMap<String, Change>>,
    pub hooks: Vec<Hook>,
    /// Hooks left out (by op), for tests that check what a hook prevents.
    pub muted: RefCell<BTreeSet<String>>,
    depth: RefCell<usize>,
    read_only: RefCell<usize>,
    /// Mails `cancelCampaign` withdraws per call.
    pub cancel_section: RefCell<usize>,
    /// Every hook run: op and params.
    pub hook_runs: RefCell<Vec<(String, Value)>>,
    /// The next orders of the carrier after a `mail:compose` fail (`version.changed`), as many as
    /// given; the job is undone with what `mail` stored in it.
    pub order_fails: RefCell<u32>,
    composed: RefCell<bool>,
    /// Campaigns (mailing ids) every call of `mail` for which fails (`lock.held`), as when the
    /// mailbox the mails name is gone.
    pub failing_campaigns: RefCell<BTreeSet<String>>,
    /// Objects deleted in the running job.
    deleted: RefCell<BTreeSet<String>>,
    /// Jobs running (0 or 1).
    in_job: RefCell<usize>,
    /// Every question `blockers`: its ids.
    pub blocker_questions: RefCell<Vec<Vec<String>>>,
    /// The ids of every `blockers` question in a caller's identity.
    pub caller_blocker_questions: RefCell<Vec<Vec<String>>>,
    /// The type and `where` of every query as the carrier.
    pub system_queries: RefCell<Vec<(String, String)>>,
    /// An object whose next read as the carrier is followed by a change of another order (its
    /// version moves on), as when a write commits between a step's read and its orders.
    pub race_after_get: RefCell<Option<String>>,
    /// `blockers` answers that nothing holds anything (as when a reference is made between the
    /// question and the delete).
    pub blind_blockers: RefCell<bool>,
    /// `blockers` answers this error (a delete refused for another reason).
    pub blockers_error: RefCell<Option<String>>,
    /// Every `get_as_system`: the id read.
    pub system_gets: RefCell<Vec<String>>,
}

pub(crate) fn kerr(id: &str, status: u16, description: &str, params: Value) -> String {
    json!({ "error_id": id, "description": description, "params": params, "status": status })
        .to_string()
}

/// The end at the other object of a reference.
fn back_end(reference: &str) -> String {
    match reference {
        "massmail:Mailing.mailbox" => "massmailMailings",
        "massmail:Mailing.letterhead" | "massmail:Mailing.list" => "mailings",
        "massmail:Approval.mailing" => "approvals",
        "massmail:Approved.approval" => "approved",
        "massmail:Asset.mailing" | "massmail:Asset.letterhead" => "assets",
        "tasks:Task.assignees" => "assignedTasks",
        "mail:Mail.campaignRef" => "mails",
        "massmail:Row.mailing" => "rowsWithoutMail",
        "base:clonedFrom" => "clones",
        _ => "back",
    }
    .to_string()
}

/// The types the profile `keeper` of `i3cm/module.ts` gives `freeze` on.
fn keeper_freezes() -> &'static BTreeSet<String> {
    static TYPES: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
        let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
        let p = &module[module.find("name: \"keeper\"").expect("keeper")..];
        let p = &p[..p.find("] },").unwrap()];
        let mut out = BTreeSet::new();
        for l in p.lines().filter(|l| l.contains("sign: \"+\"")) {
            let list = |key: &str| -> Vec<String> {
                let Some(i) = l.find(&format!("{key}: [")) else {
                    return Vec::new();
                };
                let tail = &l[i + key.len() + 3..];
                tail[..tail.find(']').unwrap()]
                    .split(',')
                    .map(|x| x.trim().trim_matches('"').to_string())
                    .filter(|x| !x.is_empty())
                    .collect()
            };
            if list("art").iter().any(|a| a == "freeze") {
                out.extend(list("types"));
            }
        }
        out
    })
}

/// The ends that only show who points to an object (the other side of a reference); every other
/// end is the reference itself and protects its target.
const BACK_ENDS: [&str; 10] = [
    "massmailMailings",
    "mailings",
    "approvals",
    "approved",
    "assets",
    "assignedTasks",
    "mails",
    "rowsWithoutMail",
    "clones",
    "back",
];

/// The hooks `i3cm/module.ts` declares, one per line in `export const hooks`.
pub(crate) fn declared_hooks() -> Vec<Hook> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let start = module
        .find("export const hooks")
        .expect("hooks in module.ts");
    let body = &module[start..];
    let body = &body[..body.find("];").unwrap()];
    let field = |line: &str, k: &str| -> Option<String> {
        let from = line.find(&format!("{k}: \""))? + k.len() + 3;
        let len = line[from..].find('"')?;
        Some(line[from..from + len].to_string())
    };
    body.lines()
        .map(str::trim)
        .filter(|l| l.starts_with('{'))
        .map(|l| {
            let on = if let Some(i) = l.find("on: [") {
                let rest = &l[i + 5..];
                rest[..rest.find(']').unwrap()]
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            } else {
                field(l, "on").into_iter().collect()
            };
            Hook {
                type_: field(l, "type"),
                on,
                phase: field(l, "phase").unwrap_or_else(|| "after".into()),
                end: field(l, "end"),
                op: field(l, "op").expect("op of a hook"),
            }
        })
        .collect()
}

/// The type and expression of a filter the module declares in `i3cm/module.ts`.
pub(crate) fn named_filter(name: &str) -> (String, String) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let line = module
        .lines()
        .find(|l| l.trim_start().starts_with(&format!("{name}: {{ type: \"")))
        .unwrap_or_else(|| panic!("no filter {name} in module.ts"));
    let field = |k: &str| {
        let from = line.find(&format!("{k}: \"")).unwrap() + k.len() + 3;
        let len = line[from..].find('"').unwrap();
        line[from..from + len].to_string()
    };
    (field("type"), field("where"))
}

fn present(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

/// `a = 'x' and (b = 'y' or b = 'z') and n >= 3 and c.exists() and f = true`, with named filters
/// `@name` as terms; `_frozen` names whether the object is frozen.
pub(crate) fn matches(w: &str, a: &Map<String, Value>) -> bool {
    if w.trim().is_empty() {
        return true;
    }
    w.split(" and ").all(|c| {
        let c = c.trim().trim_start_matches('(').trim_end_matches(')');
        c.split(" or ").any(|t| {
            let t = t.trim();
            if let Some(name) = t.strip_prefix('@') {
                let (_, fw) = named_filter(name.strip_prefix("massmail:").unwrap_or(name));
                return matches(&fw, a);
            }
            // `f in (a, b)`: one of the values (texts quoted, numbers bare)
            if let Some((f, vals)) = t.split_once(" in (") {
                let have = a.get(f.trim());
                return vals.trim_end_matches(')').split(',').any(|v| {
                    let v = v.trim();
                    match v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
                        Some(x) => have.and_then(Value::as_str) == Some(x),
                        None => v
                            .parse::<i64>()
                            .ok()
                            .is_some_and(|n| have.and_then(Value::as_i64) == Some(n)),
                    }
                });
            }
            for (suffix, want) in [(".exists(", true), (".empty(", false)] {
                if let Some(f) = t.trim_end_matches(')').strip_suffix(suffix) {
                    return present(a.get(f.trim())) == want;
                }
            }
            let (f, op, v) = ["<=", ">=", "!=", "=", "<", ">"]
                .iter()
                .find_map(|op| {
                    t.split_once(&format!(" {op} "))
                        .map(|(f, v)| (f.trim(), *op, v.trim()))
                })
                .unwrap_or_else(|| panic!("filter term {t}"));
            let have = a.get(f);
            if v == "true" || v == "false" {
                let want = v == "true";
                let is = have.and_then(Value::as_bool).unwrap_or(false);
                return if op == "=" { is == want } else { is != want };
            }
            match v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
                Some(s) => match op {
                    "=" => have.and_then(Value::as_str) == Some(s),
                    "!=" => have.and_then(Value::as_str) != Some(s),
                    _ => panic!("{op} with a string"),
                },
                None => {
                    let want: i64 = v.parse().unwrap_or_else(|_| panic!("number {v}"));
                    let Some(n) = have.and_then(Value::as_i64) else {
                        return op == "!=";
                    };
                    match op {
                        "=" => n == want,
                        "!=" => n != want,
                        "<" => n < want,
                        "<=" => n <= want,
                        ">" => n > want,
                        _ => n >= want,
                    }
                }
            }
        })
    })
}

/// An object as the kernel shows it.
fn object_view(id: &str, o: &Obj) -> Value {
    let parts: Vec<Value> = o
        .parts
        .iter()
        .map(|(t, a)| json!({ "type": t, "attributes": a }))
        .collect();
    let types: Vec<&String> = o.parts.keys().collect();
    let mut v = json!({ "id": id, "room": o.room, "rooms": [o.room], "parts": parts, "types": types,
        "references": o.refs, "_version": o.version, "created_by": o.created_by, "frozen": o.frozen });
    if let Some((c, mt, name)) = &o.content {
        v["content"] =
            json!({ "size": c.len(), "mediaType": mt, "filename": name, "sha256": sha256_hex(c) });
    }
    v
}

impl Fake {
    pub fn new() -> Self {
        let f = Fake {
            k: RefCell::new(Kernel::default()),
            ident: RefCell::new(vec!["acct-author".into()]),
            denied: RefCell::new(BTreeMap::new()),
            denied_at: RefCell::new(BTreeSet::new()),
            hidden: RefCell::new(BTreeSet::new()),
            carrier_blind: RefCell::new(BTreeSet::new()),
            unreadable: RefCell::new(BTreeSet::new()),
            unreadable_types: RefCell::new(BTreeSet::new()),
            veiled: RefCell::new(BTreeSet::new()),
            failing_queries: RefCell::new(BTreeSet::new()),
            clock: RefCell::new(Utc.with_ymd_and_hms(2026, 12, 24, 12, 0, 0).unwrap()),
            tick: RefCell::new(0),
            calls: RefCell::new(vec![]),
            generator_requests: RefCell::new(vec![]),
            answers: RefCell::new(BTreeMap::new()),
            failure: RefCell::new(None),
            changes: RefCell::new(BTreeMap::new()),
            hooks: declared_hooks(),
            muted: RefCell::new(BTreeSet::new()),
            depth: RefCell::new(0),
            read_only: RefCell::new(0),
            cancel_section: RefCell::new(2),
            hook_runs: RefCell::new(vec![]),
            order_fails: RefCell::new(0),
            failing_campaigns: RefCell::new(BTreeSet::new()),
            composed: RefCell::new(false),
            deleted: RefCell::new(BTreeSet::new()),
            in_job: RefCell::new(0),
            blocker_questions: RefCell::new(vec![]),
            caller_blocker_questions: RefCell::new(vec![]),
            system_queries: RefCell::new(vec![]),
            race_after_get: RefCell::new(None),
            blind_blockers: RefCell::new(false),
            blockers_error: RefCell::new(None),
            system_gets: RefCell::new(Vec::new()),
        };
        for (acct, t) in [
            ("acct-author", "base:PersonAccount"),
            ("acct-approver", "base:PersonAccount"),
            ("acct-other", "base:PersonAccount"),
            ("acct-drone", "base:DroneAccount"),
            ("acct-agent", "base:AgentAccount"),
        ] {
            f.put(acct, "root", t, json!({}));
        }
        f.put(
            "mb1",
            MAIL_ROOM,
            MAILBOX,
            json!({ "name": "Club", "server": "imap.example.org", "account": "board@example.org" }),
        );
        f.put(
            "lh1",
            MODULE_ROOM,
            LETTERHEAD,
            json!({ "name": "Club", "html": String::from_utf8(ex("letterhead/layout.html")).unwrap(), "txt": String::from_utf8(ex("letterhead/layout.txt")).unwrap() }),
        );
        for (i, (name, file, mt)) in [
            ("logo.png", "letterhead/logo.png", "image/png"),
            ("style.css", "letterhead/style.css", "text/css"),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("as{i}");
            f.put(
                &id,
                MODULE_ROOM,
                ASSET,
                json!({ "ownerId": "lh1", "name": name, "role": "asset" }),
            );
            let mut k = f.k.borrow_mut();
            let o = k.objects.get_mut(&id).unwrap();
            o.content = Some((ex(file), mt.into(), name.into()));
            o.refs.insert("letterhead".into(), vec!["lh1".into()]);
        }
        f
    }

    /// An object put in place directly, without hooks.
    pub fn put(&self, id: &str, room: &str, t: &str, attrs: Value) {
        let mut o = Obj {
            room: room.into(),
            version: 1,
            ..Obj::default()
        };
        o.parts
            .insert(t.into(), attrs.as_object().cloned().unwrap_or_default());
        self.k.borrow_mut().objects.insert(id.into(), o);
    }

    /// Change an object directly, without hooks.
    pub fn edit(&self, id: &str, f: impl FnOnce(&mut Obj)) {
        {
            let mut k = self.k.borrow_mut();
            let o = k.objects.get_mut(id).expect("object");
            f(o);
            o.version += 1;
        }
        self.keep_marker(id);
    }

    /// The marker of an open task, as `tasks` keeps it: attached while `tasks:Task` is open
    /// (`open`, `in_progress`, `waiting`, or no status) or has a role, detached otherwise; with
    /// `tasks:Task` gone, `tasks:Escalation` goes too.
    fn keep_marker(&self, id: &str) {
        let mut k = self.k.borrow_mut();
        let Some(o) = k.objects.get_mut(id) else {
            return;
        };
        let open = o.parts.get(crate::task::TASK).is_some_and(|a| {
            let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default();
            !s("role").is_empty() || !["done", "cancelled"].contains(&s("status"))
        });
        if open {
            o.parts.entry(TASK_OPEN.into()).or_default();
        } else {
            o.parts.remove(TASK_OPEN);
        }
        if !o.parts.contains_key(crate::task::TASK) {
            o.parts.remove(TASK_ESCALATION);
        }
    }

    /// `may` with `freeze` on the whole object, as the kernel answers it: nothing that is never
    /// frozen on the object or one of its parts, and `freeze` on every type the object carries,
    /// the ones the asker cannot read included.
    fn may_freeze_whole(&self, who: &str, id: &str) -> bool {
        let Ok(o) = self.get_obj(id) else {
            return false;
        };
        for x in std::iter::once(id.to_string()).chain(self.parts_of(id)) {
            if self.types_of(&x).iter().any(|t| no_freeze(t)) {
                return false;
            }
        }
        o.parts
            .keys()
            .all(|t| self.allowed_at(who, id, &format!("freeze@{t}")))
    }

    /// The caller from now on.
    pub fn as_(&self, account: &str) {
        self.ident.borrow_mut()[0] = account.into();
    }

    pub fn deny(&self, account: &str, art: &str) {
        self.denied
            .borrow_mut()
            .entry(account.into())
            .or_default()
            .insert(art.into());
    }

    /// Refuse `art` to `account` at the room `room` only (as `may` asked at that room answers).
    pub fn deny_at(&self, account: &str, room: &str, art: &str) {
        self.denied_at
            .borrow_mut()
            .insert((account.into(), room.into(), art.into()));
    }

    /// Whether `account` may do `art` at the room `room`.
    fn allowed_at(&self, account: &str, room: &str, art: &str) -> bool {
        self.allowed(account, art)
            && !self
                .denied_at
                .borrow()
                .contains(&(account.into(), room.into(), art.into()))
    }

    /// The room of a mailbox as `mail` takes it: the room it points to (`references.room`), else
    /// the room it lies in (the fake knows no work rooms of `mail`).
    pub fn mailbox_home(&self, mailbox: &str) -> Option<String> {
        let o = self.get_obj(mailbox).ok()?;
        o.parts.get(MAILBOX)?;
        o.refs
            .get("room")
            .and_then(|r| r.first().cloned())
            .or(Some(o.room))
    }

    pub fn answer(&self, op: &str, answer: Result<Value, String>) {
        self.answers
            .borrow_mut()
            .entry(op.into())
            .or_default()
            .push_back(answer);
    }

    pub fn calls_of(&self, op: &str) -> Vec<Value> {
        self.calls
            .borrow()
            .iter()
            .filter(|(o, _)| o == op)
            .map(|(_, p)| p.clone())
            .collect()
    }

    pub fn upload(&self, bytes: &[u8]) -> String {
        let mut k = self.k.borrow_mut();
        k.next += 1;
        let t = format!("up{}", k.next);
        k.uploads.insert(t.clone(), bytes.to_vec());
        t
    }

    pub fn view(&self, id: &str) -> Result<Value, String> {
        let unreadable = self.unreadable.borrow().clone();
        let unreadable_types = self.unreadable_types.borrow().clone();
        self.k
            .borrow()
            .objects
            .get(id)
            .map(|o| {
                // a reference to an object the reader cannot read is left out of the view
                let mut o = o.clone();
                for l in o.refs.values_mut() {
                    l.retain(|x| !unreadable.contains(x));
                }
                o.refs.retain(|_, l| !l.is_empty());
                o.parts.retain(|t, _| !unreadable_types.contains(t));
                object_view(id, &o)
            })
            .ok_or_else(|| {
                kerr(
                    "object.not_found",
                    404,
                    "no such object",
                    json!({ "id": id }),
                )
            })
    }

    pub fn attrs(&self, id: &str, t: &str) -> Map<String, Value> {
        self.k.borrow().objects[id]
            .parts
            .get(t)
            .cloned()
            .unwrap_or_default()
    }

    pub fn carries(&self, id: &str, t: &str) -> bool {
        self.k
            .borrow()
            .objects
            .get(id)
            .is_some_and(|o| o.parts.contains_key(t))
    }

    pub fn exists(&self, id: &str) -> bool {
        self.k.borrow().objects.contains_key(id)
    }

    pub fn of_type(&self, t: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| o.parts.contains_key(t))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn who(&self) -> String {
        self.ident.borrow().last().cloned().unwrap_or_default()
    }

    fn with_ident<T>(&self, account: &str, f: impl FnOnce() -> T) -> T {
        self.ident.borrow_mut().push(account.into());
        let r = f();
        self.ident.borrow_mut().pop();
        r
    }

    fn allowed(&self, account: &str, art: &str) -> bool {
        if account == MAIL_CARRIER {
            return true;
        }
        let d = self.denied.borrow();
        if account == CARRIER {
            // the carrier holds every right but those a test takes away by name, and none on
            // the marker and the record `tasks` keeps (no profile of the module names them)
            let t = art.split_once('@').map(|(_, t)| t).unwrap_or_default();
            if t == TASK_OPEN || t == TASK_ESCALATION {
                return false;
            }
            // `freeze` only where the profile `keeper` gives it
            if art.starts_with("freeze@") && !keeper_freezes().contains(t) {
                return false;
            }
            return !d.get(account).is_some_and(|set| set.contains(art));
        }
        let Some(set) = d.get(account) else {
            return true;
        };
        let t = art.split_once('@').map(|(_, t)| t).unwrap_or_default();
        !(set.contains(art) || set.contains("*") || set.contains(&format!("*@{t}")))
    }

    fn fail(&self, e: String) -> String {
        let mut f = self.failure.borrow_mut();
        if f.is_none() {
            *f = Some(e.clone());
        }
        e
    }

    /// Run an operation of the module as one order of the kernel, as the caller.
    pub fn run(&self, op: &str, params: &Value) -> Result<Value, String> {
        let f = crate::operation(op).unwrap_or_else(|| panic!("no operation {op}"));
        self.job(|| f(self, params))
    }

    /// Run an operation as the module's carrier (a schedule or lifecycle hook).
    /// Moves the clock on by `secs` seconds.
    pub fn advance(&self, secs: i64) {
        let mut c = self.clock.borrow_mut();
        *c += chrono::Duration::seconds(secs);
    }

    pub fn run_as_system(&self, op: &str, params: &Value) -> Result<Value, String> {
        let f = crate::operation(op).unwrap_or_else(|| panic!("no operation {op}"));
        self.job(|| self.with_ident(CARRIER, || f(self, params)))
    }

    /// An order of the caller, as a client sends it.
    pub fn client_order(&self, ops: Value) -> Result<Value, String> {
        self.job(|| self.order(&ops))
    }

    /// `f` as one order: undone when it fails or any order or call in it failed; at its end the
    /// transaction hooks.
    pub fn job<F>(&self, f: F) -> Result<Value, String>
    where
        F: FnOnce() -> Result<Value, String>,
    {
        let before = self.k.borrow().clone();
        *self.failure.borrow_mut() = None;
        self.changes.borrow_mut().clear();
        self.deleted.borrow_mut().clear();
        *self.in_job.borrow_mut() += 1;
        let mut r = f();
        if r.is_ok()
            && let Some(e) = self.failure.borrow().clone()
        {
            r = Err(e);
        }
        if r.is_ok() {
            // as the kernel: at the end of the order, after the hooks
            let deleted = self.deleted.borrow().clone();
            r = self.referenced(&deleted).and(r);
        }
        if r.is_ok() {
            r = self.transaction_hooks().and(r);
        }
        if r.is_err() {
            *self.k.borrow_mut() = before;
        } else {
            self.drop_dangling();
        }
        *self.in_job.borrow_mut() -= 1;
        *self.failure.borrow_mut() = None;
        self.changes.borrow_mut().clear();
        self.deleted.borrow_mut().clear();
        r
    }

    /// The references from live objects that are not frozen and not in `set` to anything in
    /// `set`: `{blockers: [{object, type, field, target}], total, more_hidden}` (at most 100; a
    /// holder in [`Fake::unreadable`] only sets `more_hidden`).
    fn holders(&self, set: &BTreeSet<String>) -> Value {
        self.holders_as(set, None)
    }

    /// As [`Fake::holders`], as `who` would see them (`None`: the kernel's own refusal, which
    /// hides only [`Fake::unreadable`]): the carrier does not see [`Fake::carrier_blind`], any
    /// other identity not [`Fake::hidden`].
    fn holders_as(&self, set: &BTreeSet<String>, who: Option<&str>) -> Value {
        let mut unreadable = self.unreadable.borrow().clone();
        match who {
            Some(CARRIER) => unreadable.extend(self.carrier_blind.borrow().iter().cloned()),
            Some(_) => unreadable.extend(self.hidden.borrow().iter().cloned()),
            None => {}
        }
        let k = self.k.borrow();
        let (mut shown, mut hidden) = (Vec::new(), false);
        for (holder, o) in &k.objects {
            if o.frozen || set.contains(holder) {
                continue;
            }
            let t = o.parts.keys().next().cloned().unwrap_or_default();
            for (end, l) in &o.refs {
                if BACK_ENDS.contains(&end.as_str()) {
                    continue;
                }
                for x in l.iter().filter(|x| set.contains(*x)) {
                    if unreadable.contains(holder) {
                        hidden = true;
                    } else {
                        shown.push(
                            json!({ "object": holder, "type": t, "field": end, "target": x }),
                        );
                    }
                }
            }
        }
        let total = shown.len();
        shown.truncate(100);
        json!({ "blockers": shown, "total": total, "more_hidden": hidden })
    }

    /// `object.referenced` when a live reference from an object that is not frozen points to one
    /// of `targets` (deleted, so no longer there).
    fn referenced(&self, targets: &BTreeSet<String>) -> Result<(), String> {
        let gone: BTreeSet<String> = targets
            .iter()
            .filter(|t| !self.exists(t))
            .cloned()
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        let b = self.holders(&gone);
        if b["total"] == json!(0) && b["more_hidden"] != json!(true) {
            return Ok(());
        }
        Err(kerr(
            "object.referenced",
            409,
            "live references point to what would be deleted",
            b,
        ))
    }

    /// The references to the objects deleted (and no longer there) are dropped.
    fn drop_dangling(&self) {
        let gone = self.deleted.borrow().clone();
        let mut k = self.k.borrow_mut();
        let ids: BTreeSet<String> = k.objects.keys().cloned().collect();
        for o in k.objects.values_mut() {
            for l in o.refs.values_mut() {
                l.retain(|x| ids.contains(x) || !gone.contains(x));
            }
            o.refs.retain(|_, l| !l.is_empty());
        }
    }

    fn transaction_hooks(&self) -> Result<(), String> {
        let changes = self.changes.borrow().clone();
        let hooks: Vec<Hook> = self
            .hooks
            .iter()
            .filter(|h| h.phase == "transaction")
            .cloned()
            .collect();
        for h in hooks {
            if self.muted.borrow().contains(&h.op) {
                continue;
            }
            let t = h.type_.clone().unwrap_or_default();
            let list: Vec<Value> = changes
                .iter()
                .filter(|(_, c)| c.types.contains(&t))
                .filter(|(_, c)| h.on.is_empty() || h.on.iter().any(|k| c.kinds.contains(k)))
                .map(|(id, c)| {
                    json!({ "id": id, "kinds": c.kinds, "deleted": c.deleted,
                    "attached": c.attached, "detached": c.detached, "by": c.by })
                })
                .collect();
            if list.is_empty() {
                continue;
            }
            let params = json!({ "phase": "transaction", "type": t, "changed": list, "page": 0, "pages": 1 });
            self.hook_runs
                .borrow_mut()
                .push((h.op.clone(), params.clone()));
            let f = crate::operation(&h.op).expect("hook op");
            *self.read_only.borrow_mut() += 1;
            let r = self.with_ident(CARRIER, || f(self, &params));
            *self.read_only.borrow_mut() -= 1;
            r?;
        }
        Ok(())
    }

    fn note(&self, id: &str, kind: &str, f: impl FnOnce(&mut Change)) {
        let types: BTreeSet<String> = self
            .k
            .borrow()
            .objects
            .get(id)
            .map(|o| o.parts.keys().cloned().collect())
            .unwrap_or_default();
        let who = self.who();
        let mut ch = self.changes.borrow_mut();
        let c = ch.entry(id.into()).or_default();
        c.kinds.insert(kind.into());
        c.types.extend(types);
        c.by.insert(who);
        f(c);
    }

    /// Run the hooks of `phase` and event `on` for the types `types`.
    fn fire(
        &self,
        phase: &str,
        on: &str,
        types: &[String],
        end: Option<&str>,
        base: &Value,
    ) -> Result<(), String> {
        let hooks: Vec<Hook> = self
            .hooks
            .iter()
            .filter(|h| h.phase == phase && h.on.iter().any(|o| o == on))
            .filter(|h| h.type_.as_ref().is_some_and(|t| types.contains(t)))
            .filter(|h| h.end.as_deref() == end)
            .cloned()
            .collect();
        let mut seen = BTreeSet::new();
        for h in hooks {
            if self.muted.borrow().contains(&h.op) || !seen.insert((h.op.clone(), h.type_.clone()))
            {
                continue;
            }
            if *self.depth.borrow() >= 16 {
                return Err(kerr("module.depth", 409, "hooks too deep", json!({})));
            }
            let mut params = base.clone();
            params["phase"] = json!(phase);
            params["on"] = json!(on);
            params["type"] = json!(h.type_);
            self.hook_runs
                .borrow_mut()
                .push((h.op.clone(), params.clone()));
            let f = crate::operation(&h.op).expect("hook op");
            *self.depth.borrow_mut() += 1;
            if phase == "before" {
                *self.read_only.borrow_mut() += 1;
            }
            let r = f(self, &params);
            if phase == "before" {
                *self.read_only.borrow_mut() -= 1;
            }
            *self.depth.borrow_mut() -= 1;
            r?;
        }
        Ok(())
    }

    fn types_of(&self, id: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .get(id)
            .map(|o| o.parts.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn get_obj(&self, id: &str) -> Result<Obj, String> {
        self.k.borrow().objects.get(id).cloned().ok_or_else(|| {
            kerr(
                "object.not_found",
                404,
                "no such object",
                json!({ "id": id }),
            )
        })
    }

    fn writable(&self, id: &str) -> Result<Obj, String> {
        let o = self.get_obj(id)?;
        if o.frozen {
            return Err(kerr(
                "object.frozen",
                409,
                "the object is frozen",
                json!({ "id": id }),
            ));
        }
        Ok(o)
    }

    fn may_do(&self, art: &str, t: &str) -> Result<(), String> {
        let who = self.who();
        if self.allowed(&who, &format!("{art}@{t}")) {
            Ok(())
        } else {
            Err(kerr(
                "rights.denied",
                403,
                "no right",
                json!({ "art": art, "type": t }),
            ))
        }
    }

    /// A mail of a campaign, neither frozen nor sent, is written (header data, content, links)
    /// only by `mail` and by who holds the marker `create@mail:CampaignWrite` (the mailing module's
    /// carrier); attaching, detaching and deleting stay free.
    fn campaign_guard(&self, id: &str) -> Result<(), String> {
        let Ok(o) = self.get_obj(id) else {
            return Ok(());
        };
        let campaign = o.parts.get(MAIL).is_some_and(|a| {
            a.get("campaign")
                .and_then(Value::as_str)
                .is_some_and(|c| !c.is_empty())
        });
        let sent = o
            .parts
            .get(SEND_LOG)
            .is_some_and(|l| l.get("outcome") == Some(&json!("sent")));
        if campaign && !o.frozen && !sent && !self.allowed(&self.who(), CAMPAIGN_WRITE) {
            return Err(kerr(
                "rights.denied",
                403,
                "a mail of a campaign is written by the mailing module only",
                json!({ "id": id, "art": CAMPAIGN_WRITE }),
            ));
        }
        Ok(())
    }

    /// The objects that are part of an object (`@partOf`): the rows of a mailing.
    fn parts_of(&self, id: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| {
                o.parts.contains_key(ROW)
                    && o.refs
                        .get("mailing")
                        .is_some_and(|l| l.iter().any(|x| x == id))
            })
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// The objects deleted with a whole (`@partOf`): the rows, old rows and assets of a mailing,
    /// the assets of a letterhead.
    fn whole_parts(&self, id: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| {
                let end = if o.parts.contains_key(ROW) || o.parts.contains_key(DELIVERY) {
                    "mailing"
                } else if o.parts.contains_key(ASSET) {
                    if o.refs.contains_key("mailing") {
                        "mailing"
                    } else {
                        "letterhead"
                    }
                } else {
                    return false;
                };
                o.refs.get(end).is_some_and(|l| l.iter().any(|x| x == id))
            })
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn bump(&self, id: &str) {
        if let Some(o) = self.k.borrow_mut().objects.get_mut(id) {
            o.version += 1;
        }
    }

    /// Apply an order in the identity on top.
    fn apply(&self, ops: &Value) -> Result<Value, String> {
        if *self.read_only.borrow() > 0 {
            return Err(kerr(
                "module.read_only",
                409,
                "a hook that only reads",
                json!({ "reason": "hook" }),
            ));
        }
        let (list, expect) = match ops {
            Value::Array(a) => (a.clone(), None),
            Value::Object(o) => (
                o.get("ops")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                o.get("expectVersions").and_then(Value::as_object).cloned(),
            ),
            _ => (vec![], None),
        };
        // as the kernel: an expected version is checked only for an object the order locks (one
        // it writes, or holds with `hold`)
        let locked: BTreeSet<String> = list
            .iter()
            .flat_map(|op| {
                ["id", "from", "to"]
                    .iter()
                    .filter_map(|k| op.get(*k).and_then(Value::as_str).map(String::from))
                    .collect::<Vec<_>>()
            })
            .collect();
        if let Some(e) = expect {
            for (id, v) in e {
                if !locked.contains(&id) {
                    continue;
                }
                let have = self.get_obj(&id)?.version;
                if Some(have) != v.as_i64() {
                    return Err(kerr(
                        "version.changed",
                        409,
                        "the object changed",
                        json!({ "id": id }),
                    ));
                }
            }
        }
        let mut refs: Map<String, Value> = Map::new();
        for op in list {
            let mut op = op.clone();
            for k in ["id", "from", "to"] {
                if let Some(r) = op.get(k).and_then(Value::as_str)
                    && let Some(id) = refs.get(r)
                {
                    op[k] = id.clone();
                }
            }
            let applied = self.apply_op(&op)?;
            if let Some(id) = op.get("id").and_then(Value::as_str) {
                self.keep_marker(id);
            }
            if let Some((r, id)) = applied {
                self.keep_marker(&id);
                refs.insert(r, json!(id));
            }
        }
        if *self.in_job.borrow() == 0 {
            // outside a job (a test setting the scene) the references to what was deleted go at once
            self.drop_dangling();
            self.deleted.borrow_mut().clear();
        }
        Ok(Value::Object(refs))
    }

    /// The rules of `tasks` the fake keeps: a task with a role is never set `done` or `cancelled`.
    fn task_rules(&self, kind: &str, id: &str, op: &Value) -> Result<(), String> {
        let values = match kind {
            "attach" if op["type"] == json!(crate::task::TASK) => op.get("values").cloned(),
            "update" => op
                .pointer(&format!("/types/{}", crate::task::TASK))
                .cloned(),
            _ => None,
        };
        let Some(Value::Object(v)) = values else {
            return Ok(());
        };
        let before = self
            .k
            .borrow()
            .objects
            .get(id)
            .and_then(|o| o.parts.get(crate::task::TASK).cloned())
            .unwrap_or_default();
        let get = |k: &str| {
            v.get(k)
                .or_else(|| before.get(k))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let status = get("status");
        if !get("role").is_empty() && ["done", "cancelled"].contains(&status.as_str()) {
            return Err(kerr(
                "tasks.status_reserved",
                422,
                "a task with a role ends when its module detaches it",
                json!({ "id": id, "status": status }),
            ));
        }
        Ok(())
    }

    fn apply_op(&self, op: &Value) -> Result<Option<(String, String)>, String> {
        let kind = op["op"].as_str().unwrap_or_default();
        let id = op["id"].as_str().unwrap_or_default().to_string();
        self.task_rules(kind, &id, op)?;
        match kind {
            "create" => {
                let types = op["types"].as_object().cloned().unwrap_or_default();
                for t in types.keys() {
                    self.may_do("create", t)?;
                }
                let tnames: Vec<String> = types.keys().cloned().collect();
                self.fire(
                    "before",
                    "create",
                    &tnames,
                    None,
                    &json!({ "id": null, "op": op }),
                )?;
                let new = {
                    let mut k = self.k.borrow_mut();
                    k.next += 1;
                    format!("o{}", k.next)
                };
                let mut o = Obj {
                    room: op["room"].as_str().unwrap_or(MODULE_ROOM).into(),
                    version: 1,
                    created_by: Some(self.who()),
                    ..Obj::default()
                };
                for (t, v) in types {
                    let a: Map<String, Value> = v
                        .as_object()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(_, x)| !x.is_null())
                        .collect();
                    o.parts.insert(t, a);
                }
                self.k.borrow_mut().objects.insert(new.clone(), o);
                self.note(&new, "create", |_| {});
                self.fire(
                    "after",
                    "create",
                    &tnames,
                    None,
                    &json!({ "id": new, "op": op }),
                )?;
                Ok(op["ref"].as_str().map(|r| (r.to_string(), new)))
            }
            "update" => {
                self.writable(&id)?;
                self.campaign_guard(&id)?;
                let types = op["types"].as_object().cloned().unwrap_or_default();
                for t in types.keys() {
                    self.may_do("write", t)?;
                }
                // as the kernel: an update runs the hooks of every type the object carries, not only
                // of the types it names
                let tnames = self.types_of(&id);
                self.fire(
                    "before",
                    "update",
                    &tnames,
                    None,
                    &json!({ "id": id, "op": op }),
                )?;
                {
                    let mut k = self.k.borrow_mut();
                    let o = k.objects.get_mut(&id).unwrap();
                    for (t, v) in &types {
                        let Some(p) = o.parts.get_mut(t) else {
                            return Err(kerr(
                                "type.not_attached",
                                409,
                                "the object does not carry the type",
                                json!({ "id": id, "type": t }),
                            ));
                        };
                        for (a, x) in v.as_object().cloned().unwrap_or_default() {
                            if x.is_null() {
                                p.remove(&a);
                            } else {
                                p.insert(a, x);
                            }
                        }
                    }
                    o.version += 1;
                }
                self.note(&id, "update", |_| {});
                self.fire(
                    "after",
                    "update",
                    &tnames,
                    None,
                    &json!({ "id": id, "op": op }),
                )?;
                Ok(None)
            }
            "delete" => {
                let o = self.writable(&id)?;
                let tnames: Vec<String> = o.parts.keys().cloned().collect();
                for t in &tnames {
                    self.may_do("delete", t)?;
                }
                self.fire(
                    "before",
                    "delete",
                    &tnames,
                    None,
                    &json!({ "id": id, "op": op }),
                )?;
                // the parts of an object (`@partOf`: rows, old rows and assets of a mailing) go
                // with it, as in the kernel without hooks of their own and without an entry for
                // transaction hooks
                let gone: Vec<String> = std::iter::once(id.clone())
                    .chain(self.whole_parts(&id))
                    .collect();
                self.note(&id, "delete", |c| c.deleted = true);
                {
                    let mut k = self.k.borrow_mut();
                    for g in &gone {
                        k.objects.remove(g);
                    }
                    // the references that point to what is deleted stay until the end of the job
                    // (they refuse it unless they are resolved or their holder goes as well); the
                    // other sides go at once
                    for other in k.objects.values_mut() {
                        for (end, l) in other.refs.iter_mut() {
                            if BACK_ENDS.contains(&end.as_str()) {
                                l.retain(|x| !gone.contains(x));
                            }
                        }
                        other.refs.retain(|_, l| !l.is_empty());
                    }
                }
                self.deleted.borrow_mut().extend(gone.iter().cloned());
                self.fire(
                    "after",
                    "delete",
                    &tnames,
                    None,
                    &json!({ "id": id, "op": op }),
                )?;
                Ok(None)
            }
            "attach" => {
                let o = self.writable(&id)?;
                let t = op["type"].as_str().unwrap_or_default().to_string();
                self.may_do("create", &t)?;
                if o.parts.contains_key(&t) {
                    return Err(kerr(
                        "type.already_attached",
                        409,
                        "the type is attached already",
                        json!({ "id": id, "type": t }),
                    ));
                }
                if t == RECIPIENT && !o.parts.contains_key(MAIL) {
                    return Err(kerr(
                        "type.requires_unmet",
                        409,
                        "needs mail:Mail",
                        json!({ "id": id }),
                    ));
                }
                // as `mail`: an order to send is written as `mail`'s carrier, whoever triggers it
                // (the caller's rights are checked above)
                let write = || -> Result<Option<(String, String)>, String> {
                    let values = op.get("values").cloned().unwrap_or(json!({}));
                    let hop = json!({ "op": "attach", "id": id, "types": { t.clone(): values } });
                    let mut all: Vec<String> = o.parts.keys().cloned().collect();
                    all.push(t.clone());
                    // as the kernel: first the `attach` hooks of every type of the object, then the
                    // `create` hooks of the type attached
                    self.fire(
                        "before",
                        "attach",
                        &all,
                        None,
                        &json!({ "id": id, "typeName": t, "op": hop }),
                    )?;
                    self.fire(
                        "before",
                        "create",
                        std::slice::from_ref(&t),
                        None,
                        &json!({ "id": id, "op": hop }),
                    )?;
                    {
                        let mut k = self.k.borrow_mut();
                        let o = k.objects.get_mut(&id).unwrap();
                        let a: Map<String, Value> = values
                            .as_object()
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|(_, x)| !x.is_null())
                            .collect();
                        o.parts.insert(t.clone(), a);
                        o.version += 1;
                    }
                    self.note(&id, "attach", |c| {
                        c.attached.insert(t.clone());
                    });
                    self.fire(
                        "after",
                        "create",
                        std::slice::from_ref(&t),
                        None,
                        &json!({ "id": id, "op": hop }),
                    )?;
                    self.fire(
                        "after",
                        "attach",
                        &all,
                        None,
                        &json!({ "id": id, "typeName": t, "op": hop }),
                    )?;
                    Ok(None)
                };
                if t == SEND_ORDER {
                    self.with_ident(MAIL_CARRIER, write)
                } else {
                    write()
                }
            }
            "detach" => {
                let o = self.writable(&id)?;
                let t = op["type"].as_str().unwrap_or_default().to_string();
                self.may_do("delete", &t)?;
                if !o.parts.contains_key(&t) {
                    return Err(kerr(
                        "type.not_attached",
                        409,
                        "the type is not attached",
                        json!({ "id": id, "type": t }),
                    ));
                }
                // as `tasks`: a task with the role of a module is detached only by that module's
                // carrier
                if t == crate::task::TASK
                    && let Some(ns) = o
                        .parts
                        .get(&t)
                        .and_then(|a| a.get("role"))
                        .and_then(Value::as_str)
                        .and_then(|r| r.split_once(':'))
                        .map(|(ns, _)| ns.to_string())
                        .filter(|ns| ns != "tasks")
                    && self.who().split_once(':').map(|(m, _)| m) != Some(ns.as_str())
                {
                    return Err(kerr(
                        "tasks.part_reserved",
                        422,
                        "the task part belongs to a module",
                        json!({ "id": id, "modules": [ns] }),
                    ));
                }
                if t == crate::task::TASK
                    && let Some(end) = TASK_DECLARED_ENDS
                        .into_iter()
                        .find(|e| o.refs.get(*e).is_some_and(|l| !l.is_empty()))
                {
                    return Err(kerr(
                        "reference.type_lost",
                        409,
                        "an end of the type is still linked",
                        json!({ "id": id, "type": t, "end": end }),
                    ));
                }
                let all: Vec<String> = o.parts.keys().cloned().collect();
                let hop = json!({ "op": "detach", "id": id, "type": t });
                // as the kernel: first the `detach` hooks of every type of the object, then the
                // `delete` hooks of the type detached
                self.fire(
                    "before",
                    "detach",
                    &all,
                    None,
                    &json!({ "id": id, "typeName": t, "op": hop }),
                )?;
                self.fire(
                    "before",
                    "delete",
                    std::slice::from_ref(&t),
                    None,
                    &json!({ "id": id, "op": hop }),
                )?;
                self.note(&id, "detach", |c| {
                    c.detached.insert(t.clone());
                });
                {
                    let mut k = self.k.borrow_mut();
                    let o = k.objects.get_mut(&id).unwrap();
                    o.parts.remove(&t);
                    o.version += 1;
                }
                // `tasks` takes its marker and record off with the task, as its own account
                if t == crate::task::TASK {
                    self.keep_marker(&id);
                }
                self.fire(
                    "after",
                    "delete",
                    std::slice::from_ref(&t),
                    None,
                    &json!({ "id": id, "op": hop }),
                )?;
                self.fire(
                    "after",
                    "detach",
                    &all,
                    None,
                    &json!({ "id": id, "typeName": t, "op": hop }),
                )?;
                Ok(None)
            }
            "link" => {
                let reference = op["reference"].as_str().unwrap_or_default().to_string();
                let from = op["from"].as_str().unwrap_or_default().to_string();
                let to = op["to"].as_str().unwrap_or_default().to_string();
                let (t, end) = reference.rsplit_once('.').unwrap();
                self.writable(&from)?;
                self.campaign_guard(&from)?;
                self.get_obj(&to)?;
                self.may_do("write", t)?;
                let back = back_end(&reference);
                let ftypes = self.types_of(&from);
                let ttypes = self.types_of(&to);
                let base = json!({ "id": from, "end": end, "other": to, "reference": reference, "op": op });
                let rbase = json!({ "id": to, "end": back, "other": from, "reference": reference, "op": op });
                self.fire("before", "link", &ftypes, Some(end), &base)?;
                self.fire("before", "link", &ttypes, Some(&back), &rbase)?;
                {
                    let mut k = self.k.borrow_mut();
                    k.objects
                        .get_mut(&from)
                        .unwrap()
                        .refs
                        .entry(end.into())
                        .or_default()
                        .push(to.clone());
                    if let Some(o) = k.objects.get_mut(&to) {
                        o.refs.entry(back.clone()).or_default().push(from.clone());
                    }
                }
                self.bump(&from);
                self.note(&from, "link", |_| {});
                self.note(&to, "link", |_| {});
                self.fire("after", "link", &ftypes, Some(end), &base)?;
                self.fire("after", "link", &ttypes, Some(&back), &rbase)?;
                Ok(None)
            }
            "unlink" => {
                let end = op["end"].as_str().unwrap_or_default().to_string();
                let target = op.get("target").and_then(Value::as_str).map(String::from);
                self.writable(&id)?;
                self.campaign_guard(&id)?;
                let others: Vec<String> = self
                    .get_obj(&id)?
                    .refs
                    .get(&end)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|x| target.as_ref().is_none_or(|t| t == x))
                    .collect();
                let types = self.types_of(&id);
                // the reference of the end, for the hooks at the other end (as the kernel runs
                // the hooks of both ends)
                let reference = types
                    .iter()
                    .map(|t| format!("{t}.{end}"))
                    .find(|r| back_end(r) != "back");
                for other in others {
                    let base = json!({ "id": id, "end": end, "other": other, "reference": reference, "op": op });
                    let otypes = self.types_of(&other);
                    let back = reference.as_deref().map(back_end);
                    let rbase = json!({ "id": other, "end": back, "other": id, "reference": reference, "op": op });
                    self.fire("before", "unlink", &types, Some(&end), &base)?;
                    if let Some(b) = &back {
                        self.fire("before", "unlink", &otypes, Some(b), &rbase)?;
                    }
                    {
                        let mut k = self.k.borrow_mut();
                        let o = k.objects.get_mut(&id).unwrap();
                        if let Some(l) = o.refs.get_mut(&end) {
                            l.retain(|x| *x != other);
                        }
                        o.refs.retain(|_, l| !l.is_empty());
                        if let Some(o2) = k.objects.get_mut(&other) {
                            for l in o2.refs.values_mut() {
                                l.retain(|x| *x != id);
                            }
                            o2.refs.retain(|_, l| !l.is_empty());
                        }
                    }
                    self.bump(&id);
                    self.note(&id, "unlink", |_| {});
                    self.note(&other, "unlink", |_| {});
                    self.fire("after", "unlink", &types, Some(&end), &base)?;
                    if let Some(b) = &back {
                        self.fire("after", "unlink", &otypes, Some(b), &rbase)?;
                    }
                }
                Ok(None)
            }
            "content" => {
                self.writable(&id)?;
                self.campaign_guard(&id)?;
                let ticket = op["ticket"].as_str().unwrap_or_default();
                let bytes = self
                    .k
                    .borrow()
                    .uploads
                    .get(ticket)
                    .cloned()
                    .ok_or_else(|| {
                        kerr(
                            "upload.not_found",
                            404,
                            "no such upload",
                            json!({ "ticket": ticket }),
                        )
                    })?;
                {
                    let mut k = self.k.borrow_mut();
                    let o = k.objects.get_mut(&id).unwrap();
                    o.content = Some((
                        bytes,
                        op["mediaType"]
                            .as_str()
                            .unwrap_or("application/octet-stream")
                            .into(),
                        op["filename"].as_str().unwrap_or("file").into(),
                    ));
                    o.version += 1;
                }
                self.note(&id, "content", |_| {});
                Ok(None)
            }
            // locks the object until the order ends, writes nothing, runs no hook
            "hold" => {
                self.get_obj(&id)?;
                Ok(None)
            }
            "freeze" => {
                let o = self.writable(&id)?;
                // as the kernel: `freeze` on every type the object carries itself (its parts
                // take the right of the whole)
                for t in o.parts.keys() {
                    self.may_do("freeze", t)?;
                }
                if let Some(t) = o.parts.keys().find(|t| no_freeze(t)) {
                    return Err(kerr(
                        "object.no_freeze",
                        409,
                        "a type of the object is never frozen",
                        json!({ "id": id, "type": t }),
                    ));
                }
                for child in std::iter::once(id.clone()).chain(self.parts_of(&id)) {
                    let mut k = self.k.borrow_mut();
                    let o = k.objects.get_mut(&child).unwrap();
                    o.frozen = true;
                    o.version += 1;
                }
                self.note(&id, "freeze", |_| {});
                Ok(None)
            }
            _ => Err(kerr(
                "order.bad",
                400,
                "unknown operation",
                json!({ "op": kind }),
            )),
        }
    }

    fn query_in(&self, t: &str, f: &Value, system: bool) -> Value {
        let (t, w) = match f.get("where").and_then(Value::as_str) {
            Some(w) if w.starts_with('@') && !w.contains(' ') => {
                let (ft, fw) = named_filter(w[1..].strip_prefix("massmail:").unwrap_or(&w[1..]));
                (ft, fw)
            }
            Some(w) => (t.to_string(), w.to_string()),
            None => (t.to_string(), String::new()),
        };
        let limit = f.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
        let after = f.get("after").and_then(Value::as_str).map(String::from);
        let hidden = self.hidden.borrow().clone();
        let veiled = self.veiled.borrow().clone();
        let k = self.k.borrow();
        let mut found: Vec<Value> = k
            .objects
            .iter()
            .filter(|(id, o)| {
                o.parts.contains_key(&t)
                    && (system || !hidden.contains(*id))
                    && !veiled.contains(*id)
                    && after.as_ref().is_none_or(|a| *id > a)
            })
            .filter(|(_, o)| {
                let mut a = Map::new();
                for p in o.parts.values() {
                    for (x, v) in p {
                        a.insert(x.clone(), v.clone());
                    }
                }
                if let Some(p) = o.parts.get(&t) {
                    a.extend(p.clone());
                }
                a.insert("_frozen".into(), json!(o.frozen));
                a.insert(
                    "_freezable".into(),
                    json!(!o.parts.keys().any(|t| no_freeze(t))),
                );
                matches(&w, &a)
            })
            .map(|(id, o)| object_view(id, o))
            .collect();
        let more = found.len() > limit;
        found.truncate(limit);
        let next = if more { found.last().map(id_of) } else { None };
        json!({ "items": found, "next": next })
    }

    // ---------- mail ----------

    /// A query of a type in [`Fake::failing_queries`] fails; a read aborts no order.
    fn query_fails(&self, t: &str) -> Result<(), String> {
        if self.failing_queries.borrow().contains(t) {
            return Err(kerr(
                "query.failed",
                503,
                "the query failed",
                json!({ "type": t }),
            ));
        }
        Ok(())
    }

    fn campaign_of(&self, mailbox: &str, campaign: &str) -> Option<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .find(|(_, o)| {
                o.parts.get(CAMPAIGN).is_some_and(|a| {
                    a.get("mailing").and_then(Value::as_str) == Some(campaign)
                        && a.get("queueMailbox").and_then(Value::as_str) == Some(mailbox)
                })
            })
            .map(|(id, _)| id.clone())
    }

    /// The mails of a campaign.
    pub fn mails_of(&self, campaign: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| {
                o.parts
                    .get(MAIL)
                    .is_some_and(|a| a.get("campaign").and_then(Value::as_str) == Some(campaign))
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn mail_write(&self, ops: Value) -> Result<Value, String> {
        self.with_ident(MAIL_CARRIER, || self.apply(&ops))
    }

    fn compose(&self, p: &Value) -> Result<Value, String> {
        let bad = |param: &str, d: &str| kerr("mail.bad_params", 400, d, json!({ "param": param }));
        if let Some(b) = COMPOSE_BUILD
            .iter()
            .find(|b| p.get(**b).is_some_and(|v| !v.is_null()))
        {
            return Err(bad(
                b,
                "a finished original takes no parameters to build a message",
            ));
        }
        let mailbox = p["mailbox"].as_str().unwrap_or_default().to_string();
        let mb = self.get_obj(&mailbox).map_err(|_| {
            kerr(
                "mail.not_a_mailbox",
                404,
                "no such mailbox",
                json!({ "mailbox": mailbox }),
            )
        })?;
        let Some(mba) = mb.parts.get(MAILBOX).cloned() else {
            return Err(kerr("mail.not_a_mailbox", 404, "not a mailbox", json!({})));
        };
        let sender = ["sendFrom", "smtpAccount", "account"]
            .iter()
            .find_map(|k| mba.get(*k).and_then(Value::as_str))
            .unwrap_or_default()
            .to_lowercase();
        let campaign = p["campaign"].as_str().unwrap_or_default().to_string();
        let key = p["key"].as_str().unwrap_or_default().to_string();
        if !campaign.is_empty() {
            if key.is_empty() {
                return Err(bad("key", "every mail of a campaign needs a key"));
            }
            // the mailing names the caller as its dispatcher, and the mailbox
            let released = self.get_obj(&campaign).ok().is_some_and(|o| {
                o.parts.get(MAILING).is_some_and(|a| {
                    a.get("dispatcher").and_then(Value::as_str) == Some(self.who().as_str())
                }) && o.refs.get("mailbox").is_some_and(|l| l.contains(&mailbox))
            });
            if !released {
                return Err(kerr(
                    "mail.campaign_not_released",
                    409,
                    "the mailing does not name the caller",
                    json!({ "campaign": campaign, "mailbox": mailbox }),
                ));
            }
        }
        let list = |k: &str| -> Vec<String> {
            p.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_lowercase)
                        .collect()
                })
                .unwrap_or_default()
        };
        let (to, cc, bcc) = (list("to"), list("cc"), list("bcc"));
        if to.is_empty() && cc.is_empty() && bcc.is_empty() {
            return Err(kerr(
                "mail.no_recipient",
                400,
                "a message needs at least one recipient",
                json!({ "param": "to" }),
            ));
        }
        let original = p.get("original").filter(|o| o.is_object());
        let ticket = original
            .and_then(|o| o["ticket"].as_str())
            .filter(|t| !t.is_empty());
        let sha = original
            .and_then(|o| o["sha256"].as_str())
            .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        let (Some(ticket), Some(sha)) = (ticket, sha) else {
            return Err(bad("original", "original must be {ticket, sha256}"));
        };
        // as mail: a cancelled campaign takes nothing, also no key stored before
        if !campaign.is_empty()
            && let Some(c) = self.campaign_of(&mailbox, &campaign)
            && self.attrs(&c, CAMPAIGN).get("cancelled") == Some(&json!(true))
        {
            return Err(kerr(
                "mail.campaign_cancelled",
                409,
                "the campaign is cancelled",
                json!({ "campaign": campaign }),
            ));
        }
        let slot = format!("{campaign}|{key}");
        let existing = self
            .k
            .borrow()
            .objects
            .iter()
            .find(|(_, o)| {
                !key.is_empty()
                    && o.parts.get(MAIL).is_some_and(|a| {
                        a.get("campaignSlot").and_then(Value::as_str) == Some(slot.as_str())
                            && a.get("queueMailbox").and_then(Value::as_str)
                                == Some(mailbox.as_str())
                    })
            })
            .map(|(id, o)| {
                let a = o.parts.get(MAIL).cloned().unwrap_or_default();
                (id.clone(), a)
            });
        if let Some((id, a)) = existing {
            return Ok(
                json!({ "mail": id, "messageId": a.get("messageId"), "contentHash": null,
                "existing": true, "sendStatus": a.get("sendStatus") }),
            );
        }
        let bytes = self
            .k
            .borrow()
            .uploads
            .get(ticket)
            .cloned()
            .ok_or_else(|| kerr("upload.not_found", 404, "no such upload", json!({})))?;
        if sha256_hex(&bytes) != sha.to_ascii_lowercase() {
            return Err(kerr(
                "mail.bad_params",
                400,
                "the upload is not the original named",
                json!({ "param": "original", "found": sha256_hex(&bytes) }),
            ));
        }
        let text = String::from_utf8_lossy(&bytes).to_string();
        let message_id = text
            .split("\r\n\r\n")
            .next()
            .unwrap_or_default()
            .split("\r\n")
            .find(|l| l.to_ascii_lowercase().starts_with("message-id:"))
            .map(|l| l[11..].trim().to_string())
            .ok_or_else(|| bad("original", "the original needs a Message-ID"))?;
        let mismatch = |header: &str, expected: Vec<String>, got: Vec<String>| {
            kerr(
                "mail.header_mismatch",
                409,
                "the original does not match the mailbox and the parameters",
                json!({ "header": header, "expected": expected, "got": got }),
            )
        };
        // as mail: a Bcc header first, then From, then To and Cc
        let head_names: Vec<String> = text
            .split("\r\n\r\n")
            .next()
            .unwrap_or_default()
            .split("\r\n")
            .filter(|l| !l.starts_with([' ', '\t']))
            .filter_map(|l| {
                l.split_once(':')
                    .map(|(n, _)| n.trim().to_ascii_lowercase())
            })
            .collect();
        // as mail: a header that occurs once only, given twice
        for n in ["from", "sender", "to", "cc", "bcc", "date", "message-id"] {
            let count = head_names.iter().filter(|x| *x == n).count();
            if count > 1 {
                return Err(kerr(
                    "mail.header_mismatch",
                    409,
                    "a header of the original occurs more than once",
                    json!({ "header": n, "count": count }),
                ));
            }
        }
        // a Bcc header is refused even when it is empty
        if head_names.iter().any(|n| n == "bcc") {
            return Err(mismatch("Bcc", vec![], header_addresses(&text, "Bcc")));
        }
        let from = header_addresses(&text, "From");
        if from != [sender.clone()] {
            return Err(mismatch("From", vec![sender], from));
        }
        for (name, given) in [("To", &to), ("Cc", &cc)] {
            let mut have = header_addresses(&text, name);
            have.sort();
            have.dedup();
            let mut want = given.clone();
            want.sort();
            want.dedup();
            if have != want {
                return Err(mismatch(name, want, have));
            }
        }
        let c = if campaign.is_empty() {
            None
        } else {
            Some(match self.campaign_of(&mailbox, &campaign) {
                Some(c) => {
                    if self.attrs(&c, CAMPAIGN).get("cancelled") == Some(&json!(true)) {
                        return Err(kerr(
                            "mail.campaign_cancelled",
                            409,
                            "the campaign is cancelled",
                            json!({ "campaign": campaign }),
                        ));
                    }
                    c
                }
                None => {
                    let r = self.mail_write(json!([{ "op": "create", "ref": "c", "room": MAIL_ROOM, "types": { CAMPAIGN: {
                        "mailing": campaign, "queueMailbox": mailbox, "slot": format!("{campaign}|{mailbox}") } } }]))?;
                    r["c"].as_str().unwrap().to_string()
                }
            })
        };
        let envelope: Vec<String> = to.iter().chain(&cc).chain(&bcc).cloned().collect();
        let mut a = json!({ "title": "(no subject)", "messageId": message_id, "sendStatus": "draft",
            "prerendered": true, "queueMailbox": mailbox, "envelope": envelope,
            "archive": p.get("archive").cloned().unwrap_or(json!(campaign.is_empty())),
            "sentCopy": p.get("sentCopy").cloned().unwrap_or(json!(campaign.is_empty())) });
        if !campaign.is_empty() {
            a["campaign"] = json!(campaign);
            a["campaignKey"] = json!(key);
            a["campaignSlot"] = json!(slot);
        }
        let mut ops =
            vec![json!({ "op": "create", "ref": "m", "room": MAIL_ROOM, "types": { MAIL: a } })];
        if let Some(c) = c {
            ops.push(
                json!({ "op": "link", "reference": "mail:Mail.campaignRef", "from": "m", "to": c }),
            );
        }
        ops.push(json!({ "op": "content", "id": "m", "ticket": ticket, "mediaType": "message/rfc822", "filename": "mail.eml" }));
        let r = self.mail_write(Value::Array(ops))?;
        Ok(
            json!({ "mail": r["m"], "messageId": message_id, "contentHash": sha256_hex(&bytes),
            "attachments": 0, "embedded": 0, "dateAdded": false, "sendStatus": "draft", "state": "draft" }),
        )
    }

    fn set_campaign(&self, p: &Value, k: &str, v: bool) -> Result<Value, String> {
        let mailbox = p["mailbox"].as_str().unwrap_or_default();
        let campaign = p["campaign"].as_str().unwrap_or_default();
        let Some(c) = self.campaign_of(mailbox, campaign) else {
            return Ok(json!({ k: v, "campaign": null }));
        };
        // as mail: a cancelled campaign is paused and resumed as well; it stays cancelled
        self.mail_write(json!([{ "op": "update", "id": c, "types": { CAMPAIGN: { k: v } } }]))?;
        Ok(json!({ k: v, "campaign": c }))
    }

    /// As `mail`: `cancelCampaign` and `deleteCampaign` (the probe too) are asked at the room of
    /// the mailbox ([`Fake::mailbox_home`]; a mailbox the fake does not know is asked nowhere):
    /// who may not create mails there is refused (`mail.not_sender`); then they take the mailing's
    /// `dispatcher`, a mailing whose `status` is `cancelled`, who holds
    /// `create@mail:CampaignWrite` there (the mailing module's carrier) and reads the mailing, and
    /// for `deleteCampaign` who may send from the mailbox (`create@mail:SendRight` there); else
    /// `mail.not_campaign_dispatcher`.
    fn campaign_right(&self, op: &str, p: &Value) -> Result<(), String> {
        let who = self.who();
        let campaign = p["campaign"].as_str().unwrap_or_default();
        let room = p["mailbox"].as_str().and_then(|m| self.mailbox_home(m));
        let at = |art: &str| match &room {
            Some(r) => self.allowed_at(&who, r, art),
            None => self.allowed(&who, art),
        };
        if room.is_some() && !at(&format!("create@{MAIL}")) {
            return Err(kerr(
                "mail.not_sender",
                403,
                "you may not queue mails in this mailbox",
                json!({ "mailbox": p["mailbox"] }),
            ));
        }
        let readable = room.is_none() || self.get(campaign).is_ok_and(|v| has(&v, MAILING));
        if at(CAMPAIGN_WRITE) && readable {
            return Ok(());
        }
        let ok = self.get_obj(campaign).ok().is_some_and(|o| {
            o.parts.get(MAILING).is_some_and(|a| {
                a.get("dispatcher").and_then(Value::as_str) == Some(who.as_str())
                    || a.get("status").and_then(Value::as_str) == Some("cancelled")
            })
        });
        if ok || (op == "mail:deleteCampaign" && room.is_some() && at("create@mail:SendRight")) {
            return Ok(());
        }
        Err(kerr(
            "mail.not_campaign_dispatcher",
            403,
            "the caller does not dispatch the campaign",
            json!({ "campaign": campaign }),
        ))
    }

    fn cancel_campaign(&self, p: &Value) -> Result<Value, String> {
        let mailbox = p["mailbox"].as_str().unwrap_or_default();
        let campaign = p["campaign"].as_str().unwrap_or_default();
        // as mail: without a campaign a cancelled one is created; the orders of the mails are
        // taken back all the same
        match self.campaign_of(mailbox, campaign) {
            Some(c) => self.mail_write(
                json!([{ "op": "update", "id": c, "types": { CAMPAIGN: { "cancelled": true } } }]),
            )?,
            None => self.mail_write(
                json!([{ "op": "create", "ref": "c", "room": MAIL_ROOM, "types": { CAMPAIGN: {
                "mailing": campaign, "queueMailbox": mailbox, "cancelled": true,
                "slot": format!("{campaign}|{mailbox}") } } }]),
            )?,
        };
        let open: Vec<String> = self
            .mails_of(campaign)
            .into_iter()
            .filter(|m| self.carries(m, SEND_ORDER))
            .collect();
        let n = (*self.cancel_section.borrow()).min(open.len());
        for m in &open[..n] {
            let mut ops = vec![json!({ "op": "detach", "id": m, "type": SEND_ORDER })];
            ops.push(if self.carries(m, SEND_LOG) {
                json!({ "op": "update", "id": m, "types": { SEND_LOG: { "outcome": "withdrawn" } } })
            } else {
                json!({ "op": "attach", "id": m, "type": SEND_LOG, "values": { "outcome": "withdrawn" } })
            });
            // as `mail`: a mail placed with an order keeps its `sendStatus` (`draft`); only
            // its order goes and its send log says what happened
            self.mail_write(Value::Array(ops))?;
        }
        Ok(json!({ "cancelled": n, "more": open.len() > n }))
    }

    /// `deleteCampaign` as `mail` builds it: first it releases the cancelled mails still in the
    /// send window (`inWindow`, [`RELEASE_SECTION`] per call, `{deleted: false, released, more:
    /// true}`), then it deletes the campaign once no open mail of it is left (neither frozen nor
    /// withdrawn), else `mail.campaign_in_use` with `open`, `sent`, `failed`, `more`, `until`.
    fn delete_campaign(&self, p: &Value) -> Result<Value, String> {
        let mailbox = p["mailbox"].as_str().unwrap_or_default();
        let campaign = p["campaign"].as_str().unwrap_or_default();
        let probe = match p.get("probe") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(kerr(
                    "mail.bad_params",
                    400,
                    "probe must be true or false",
                    json!({ "param": "probe" }),
                ));
            }
        };
        let Some(c) = self.campaign_of(mailbox, campaign) else {
            if probe {
                return Ok(
                    json!({ "probe": true, "allowed": true, "campaign": null, "mailing": campaign, "mailbox": mailbox,
                    "releasable": 0, "open": 0, "sent": 0, "failed": 0, "more": false, "until": null, "deletable": false }),
                );
            }
            return Ok(json!({ "deleted": false, "campaign": null }));
        };
        let mails = self.mails_of(campaign);
        let cancelled =
            |m: &str| self.attrs(m, MAIL).get("sendStatus") == Some(&json!("cancelled"));
        // cancelled mails still counted in the send window
        let held: Vec<&String> = mails
            .iter()
            .filter(|m| self.attrs(m, MAIL).get("inWindow") == Some(&json!(true)) && cancelled(m))
            .collect();
        let outcome = |m: &str| {
            self.attrs(m, SEND_LOG)
                .get("outcome")
                .and_then(Value::as_str)
                .map(String::from)
        };
        let open = |mails: &[String]| -> Vec<String> {
            mails
                .iter()
                .filter(|m| {
                    !self.view(m).is_ok_and(|v| v["frozen"] == json!(true))
                        && outcome(m).as_deref() != Some("withdrawn")
                        && !cancelled(m)
                })
                .cloned()
                .collect()
        };
        let count = |open: &[String], o: &str| {
            open.iter()
                .filter(|m| outcome(m).as_deref() == Some(o))
                .count()
        };
        if probe {
            // as mail: the open mails are read up to OPEN_READ; `sent` and `failed` count among
            // those, `more` tells there are more; no waiting period is named yet (`until`)
            let o = open(&mails);
            let read = &o[..o.len().min(OPEN_READ)];
            return Ok(
                json!({ "probe": true, "allowed": true, "campaign": c, "mailing": campaign, "mailbox": mailbox,
                "releasable": held.len().min(OPEN_READ), "open": read.len(), "sent": count(read, "sent"),
                "failed": count(read, "failed"), "more": o.len() > OPEN_READ, "until": null,
                "deletable": held.is_empty() && o.is_empty() }),
            );
        }
        let mut released = 0;
        if !held.is_empty() {
            released = held.len().min(RELEASE_SECTION);
            let ops: Vec<Value> = held[..released]
                .iter()
                .map(|m| json!({ "op": "update", "id": m, "types": { MAIL: { "inWindow": false } } }))
                .collect();
            self.mail_write(Value::Array(ops))?;
            if held.len() > released {
                return Ok(json!({ "deleted": false, "released": released, "more": true }));
            }
        }
        let o = open(&mails);
        let read = &o[..o.len().min(OPEN_READ)];
        if !o.is_empty() {
            return Err(kerr(
                "mail.campaign_in_use",
                409,
                "the campaign still has open mails",
                json!({
                "open": read.len(), "sent": count(read, "sent"), "failed": count(read, "failed"), "more": o.len() > OPEN_READ, "until": null }),
            ));
        }
        // as mail: its own link from the mails left (cancelled, or frozen) to the campaign goes
        // first; a frozen mail keeps it, and it holds nothing
        for o in self.k.borrow_mut().objects.values_mut() {
            if !o.frozen
                && let Some(l) = o.refs.get_mut("campaignRef")
            {
                l.retain(|x| *x != c);
            }
            o.refs.retain(|_, l| !l.is_empty());
        }
        self.mail_write(json!([{ "op": "delete", "id": c }]))?;
        Ok(json!({ "deleted": true, "released": released, "more": false }))
    }

    /// The sending drone of `mail`: every mail with the order to send whose campaign is neither
    /// paused nor cancelled (and whose mailing keeps no `status` other than `approved`) is sent (or fails, when its campaign key is in `failing`). Not in a job of the module.
    pub fn send_all(&self, failing: &[&str]) -> usize {
        let open: Vec<String> = self.of_type(SEND_ORDER);
        let mut n = 0;
        for m in open {
            let a = self.attrs(&m, MAIL);
            let campaign = a
                .get("campaign")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            // as mail: a paused or cancelled campaign holds its mails back
            let paused = self.of_type(CAMPAIGN).iter().any(|c| {
                let ca = self.attrs(c, CAMPAIGN);
                ca.get("mailing").and_then(Value::as_str) == Some(campaign.as_str())
                    && (ca.get("paused") == Some(&json!(true))
                        || ca.get("cancelled") == Some(&json!(true)))
            });
            // as mail's window: a mailing that keeps a `status` other than `approved` holds its
            // mails back; one without leaves the approval to its module
            let held = self
                .get_obj(&campaign)
                .ok()
                .and_then(|o| o.parts.get(MAILING).cloned())
                .and_then(|ma| ma.get("status").cloned())
                .is_some_and(|s| !s.is_null() && s != json!("approved"));
            if paused || held {
                continue;
            }
            let key = a
                .get("campaignKey")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let outcome = if failing.contains(&key) {
                "failed"
            } else {
                "sent"
            };
            // as `mail`'s carrier, through the hooks: the order to send goes, the log and the
            // status of the mail say what happened
            let log = if self.carries(&m, SEND_LOG) {
                json!({ "op": "update", "id": m, "types": { SEND_LOG: { "outcome": outcome } } })
            } else {
                json!({ "op": "attach", "id": m, "type": SEND_LOG, "values": { "outcome": outcome } })
            };
            self.mail_write(json!([
                { "op": "detach", "id": m, "type": SEND_ORDER },
                log,
                { "op": "update", "id": m, "types": { MAIL: { "sendStatus": outcome } } },
            ]))
            .expect("mail sends a mail of a campaign");
            if outcome == "sent" {
                self.edit(&m, |o| o.frozen = true);
            }
            n += 1;
        }
        n
    }

    fn call_in(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.calls.borrow_mut().push((op.into(), params.clone()));
        if let Some(a) = self
            .answers
            .borrow_mut()
            .get_mut(op)
            .and_then(VecDeque::pop_front)
        {
            return a.map_err(|e| self.fail(e));
        }
        if let Some(c) = params.get("campaign").and_then(Value::as_str)
            && self.failing_campaigns.borrow().contains(c)
        {
            return Err(self.fail(kerr(
                "lock.held",
                409,
                "the mails are held",
                json!({ "campaign": c }),
            )));
        }
        if matches!(op, "mail:cancelCampaign" | "mail:deleteCampaign")
            && let Err(e) = self.campaign_right(op, params)
        {
            // as mail (0.16.1): the probe reports missing rights as data
            if op == "mail:deleteCampaign" && params.get("probe") == Some(&json!(true)) {
                return Ok(json!({ "probe": true, "allowed": false,
                    "reason": crate::error_id_of(&e).unwrap_or_default(),
                    "mailing": params["campaign"], "mailbox": params["mailbox"] }));
            }
            return Err(self.fail(e));
        }
        let r = match op {
            "mail:compose" => {
                *self.composed.borrow_mut() = true;
                self.compose(params)
            }
            "mail:pauseCampaign" => self.set_campaign(params, "paused", true),
            "mail:resumeCampaign" => self.set_campaign(params, "paused", false),
            "mail:cancelCampaign" => self.cancel_campaign(params),
            "mail:deleteCampaign" => self.delete_campaign(params),
            _ => Err(kerr(
                "module.unknown_operation",
                404,
                "no such operation",
                json!({ "op": op }),
            )),
        };
        r.map_err(|e| self.fail(e))
    }
}

impl Host for Fake {
    fn get(&self, id: &str) -> Result<Value, String> {
        let who = self.who();
        if who != CARRIER && self.hidden.borrow().contains(id) {
            return Err(kerr(
                "object.not_found",
                404,
                "no such object",
                json!({ "id": id }),
            ));
        }
        let v = self.view(id)?;
        let mut v = v;
        // the kernel hides references to objects the reader cannot read
        if who != CARRIER
            && let Some(r) = v.get_mut("references").and_then(Value::as_object_mut)
        {
            let hidden = self.hidden.borrow();
            for l in r.values_mut() {
                if let Some(a) = l.as_array_mut() {
                    a.retain(|x| !x.as_str().is_some_and(|s| hidden.contains(s)));
                }
            }
            r.retain(|_, l| l.as_array().is_some_and(|a| !a.is_empty()));
        }
        Ok(v)
    }

    fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.query_fails(t)?;
        Ok(self.query_in(t, f, self.who() == CARRIER))
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        self.apply(ops).map_err(|e| self.fail(e))
    }

    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        if *self.order_fails.borrow() > 0 && *self.composed.borrow() {
            *self.order_fails.borrow_mut() -= 1;
            return Err(self.fail(kerr(
                "version.changed",
                409,
                "the object changed meanwhile",
                json!({}),
            )));
        }
        self.with_ident(CARRIER, || self.apply(ops))
            .map_err(|e| self.fail(e))
    }

    fn blockers_as_system(&self, ids: &[String]) -> Result<Value, String> {
        self.blocker_questions.borrow_mut().push(ids.to_vec());
        if let Some(e) = self.blockers_error.borrow().clone() {
            return Err(e);
        }
        if *self.blind_blockers.borrow() {
            return Ok(json!({ "blockers": [], "total": 0, "more_hidden": false }));
        }
        // as the kernel: an id gone before this order is unknown, one deleted in it is answered
        if let Some(id) = ids
            .iter()
            .find(|i| !self.exists(i) && !self.deleted.borrow().contains(*i))
        {
            return Err(kerr(
                "object.not_found",
                404,
                "object not found",
                json!({ "id": id }),
            ));
        }
        let mut set: BTreeSet<String> = ids.iter().cloned().collect();
        for id in ids {
            set.extend(self.whole_parts(id));
        }
        Ok(self.holders_as(&set, Some(CARRIER)))
    }

    fn blockers(&self, ids: &[String]) -> Result<Value, String> {
        let who = self.who();
        if who == CARRIER {
            return self.blockers_as_system(ids);
        }
        self.caller_blocker_questions
            .borrow_mut()
            .push(ids.to_vec());
        if let Some(e) = self.blockers_error.borrow().clone() {
            return Err(e);
        }
        if *self.blind_blockers.borrow() {
            return Ok(json!({ "blockers": [], "total": 0, "more_hidden": false }));
        }
        // an id the caller cannot read is unknown to it
        if let Some(id) = ids.iter().find(|i| {
            (!self.exists(i) && !self.deleted.borrow().contains(*i))
                || self.hidden.borrow().contains(*i)
        }) {
            return Err(kerr(
                "object.not_found",
                404,
                "object not found",
                json!({ "id": id }),
            ));
        }
        let mut set: BTreeSet<String> = ids.iter().cloned().collect();
        for id in ids {
            set.extend(self.whole_parts(id));
        }
        Ok(self.holders_as(&set, Some(who.as_str())))
    }

    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        self.system_gets.borrow_mut().push(id.to_string());
        let v = self.view(id);
        let hit = self.race_after_get.borrow().as_deref() == Some(id);
        if hit {
            // another order commits a change of the object right after this read
            *self.race_after_get.borrow_mut() = None;
            if let Some(o) = self.k.borrow_mut().objects.get_mut(id) {
                o.version += 1;
            }
        }
        v
    }

    fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
        self.system_queries.borrow_mut().push((
            t.to_string(),
            f.get("where")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ));
        self.query_fails(t)?;
        Ok(self.query_in(t, f, true))
    }

    fn upload(&self, ticket: &str) -> Result<Vec<u8>, String> {
        self.k.borrow().uploads.get(ticket).cloned().ok_or_else(|| {
            kerr(
                "upload.not_found",
                404,
                "no such upload",
                json!({ "ticket": ticket }),
            )
        })
    }

    fn put_upload_as_system(&self, bytes: &[u8]) -> Result<String, String> {
        Ok(Fake::upload(self, bytes))
    }

    fn content_ticket_as_system(&self, id: &str) -> Result<String, String> {
        let bytes = self.content_as_system(id)?;
        Ok(Fake::upload(self, &bytes))
    }

    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.get(id)?;
        self.content_as_system(id)
    }

    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.get_obj(id)?
            .content
            .map(|(c, _, _)| c)
            .ok_or_else(|| kerr("content.none", 404, "no content", json!({ "id": id })))
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        let who = self.who();
        if who != CARRIER && self.hidden.borrow().contains(id) {
            return Ok(false);
        }
        if art == "freeze" {
            return Ok(self.may_freeze_whole(&who, id));
        }
        Ok(self.allowed_at(&who, id, art))
    }

    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.call_in(op, params)
    }

    fn call_as_system(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.with_ident(CARRIER, || self.call_in(op, params))
    }

    fn generator(&self, request: &Value) -> Result<Value, String> {
        self.generator_requests.borrow_mut().push(request.clone());
        Ok(json!({}))
    }

    fn me(&self) -> String {
        self.who()
    }

    fn carrier(&self) -> Result<String, String> {
        Ok(CARRIER.into())
    }

    fn is_system(&self) -> Result<bool, String> {
        Ok(self.who() == CARRIER)
    }

    fn rooms(&self) -> Result<Value, String> {
        Ok(json!({ "massmail": MODULE_ROOM }))
    }

    fn now(&self) -> DateTime<Utc> {
        let mut c = self.clock.borrow_mut();
        *c += chrono::Duration::milliseconds(*self.tick.borrow());
        *c
    }
}
