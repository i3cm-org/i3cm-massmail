//! A fake kernel for the tests: applies orders, answers queries and plays the module `mail` for
//! `call`.
//!
//! - **Recording:** every `call` and every `generator` request is kept, failed ones too. A failed
//!   `call` aborts the job; a refused `generator` request does not (the kernel writes nothing
//!   for it), so the module may go on.
//! - **Mails:** the mails the fake `mail` queued answer a `query` of `mail:Mail` (`campaign`,
//!   `campaignKey`, `sendStatus`); [`Fake::hidden`] hides one from the caller by its id.
//! - **Contract of `mail:sendRendered`:** a call is checked as the module `mail` checks it (at
//!   most 50 items, the size rule, required fields, keys, headers without control characters, no
//!   SVG images, a released campaign, the right to create mails); a table of keys to mails answers
//!   a key queued before with `existing`.
//! - **Jobs:** [`Fake::job`] runs an operation as one order of the kernel: if it fails, or one of
//!   its calls failed, everything it wrote is undone. It counts the objects the job wrote.
//! - **Clock:** `now()` reads a clock the test sets ([`Fake::set_now`]) and that may advance by a
//!   fixed step on every reading ([`Fake::set_tick`]).
//! - **Hooks:** a test may register `before` hooks on a type ([`Fake::hook`]); they run for every
//!   `create`, `update` and `delete` of an object of that type in an order, in the identity of the
//!   order (the carrier for `order_as_system`), and a refusal aborts the order. Hooks of the phase
//!   `commit` ([`Fake::commit_hook`]) run once per hook and object at the end of a job, in the
//!   identity of the job, with the events of the object as `triggers`; a refusal undoes the job.
//!   Without a registered hook none runs. Hooks of the phase `after` ([`Fake::after_hook`]) run
//!   for `create`, `update`, `link` and `unlink` once the order is applied, in the identity of the
//!   order, with `{phase, on, type, id, op}` (and `end` for a link); they may write in orders of
//!   their own, and a refusal aborts the order.
//! - **Side effects:** [`Fake::during_call`] lets the next `call` of an operation change the
//!   kernel first, as a second order running at the same time would.
//! - **Subtypes:** [`Fake::subtype`] declares a type that extends another. As in the kernel, values
//!   given under its key are filed under the type it extends, the hooks of that type run for it,
//!   and an update runs the hooks of every type of the object. A hook sees an attach as the kernel
//!   gives it: `{"op": "attach", "id", "types": {T: values}}`, with `on` `create` and the id of
//!   the object.
//! - **Creator:** an object created through an order records the account of the order
//!   (`created_by` in its view), as the kernel does.
//! - **Attach and detach:** `attach` adds a type (values named empty are left out) and runs the
//!   `create` hooks of that type only; `detach` removes it and runs its `delete` hooks. As kernels
//!   before 0.12.9, a detach is refused while an end of the type is linked
//!   (`reference.type_lost`), and attaching a type again brings back the values of its earlier
//!   part. `unlink` with `id` and `end` ends every link at that end (none is no error), with
//!   `target` only the one to that object.
//! - **Rules of `tasks`:** after every order that writes `tasks:Task`, the fake checks what the
//!   module `tasks` checks (`tasks.role_invalid`, `tasks.role_not_allowed`, `tasks.role_reserved`
//!   in the identity of the order, `tasks.status_reserved`, `tasks.no_responsible`); a refusal
//!   aborts the order. With [`Fake::commit_checks_role`] the role is checked once more at the end
//!   of the job, in the identity of the whole job.
//! - **Locks:** an object in [`Fake::locked`] is held by someone else: every order that writes it
//!   is refused with `lock.held` (409), and the job fails with it.
//! - **Lost races and failed reads of the carrier:** [`Fake::system_order_errors`] refuses the
//!   next orders of the carrier with the given errors (as `order.retry` of a concurrent order);
//!   [`Fake::system_get_errors`] lets `get_as_system` of an object fail, and
//!   [`Fake::content_errors`] the reading of its content.
//! - **Large contents:** [`Fake::content_sizes`] lets the view of an object name another
//!   `content.size` than the bytes stored, so that a content over a limit needs no such bytes.
//! - **Named filters:** a `query` with `where` `@massmail:<name>` evaluates the filter as
//!   `i3cm/module.ts` declares it (with `exists()`, `empty()`, `now()` at the fake's clock and
//!   other named filters), on the type it names.
//! - **Rights of the carrier:** `may_as_system` refuses what [`Fake::deny_system`] names, and any
//!   right at `tasks:Task` of an object outside the module's room (`r1`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Duration, TimeZone, Utc};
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

/// Limits of `mail:sendRendered` as the fake checks them.
pub(crate) const MAIL_MAX_ITEMS: usize = 50;
pub(crate) const MAIL_MAX_BYTES: usize = 2_097_152;
const MAIL_MAX_HEADERS: usize = 20;
const MAIL_MAX_ITEM_HEADERS: usize = 5;
const MAIL_MAX_IMAGES: usize = 100;
const MAIL_MAX_ATTACHMENTS: usize = 50;
const MAIL_MAX_RECIPIENTS: usize = 100;
const MAIL_MAX_KEY: usize = 200;
/// Headers the module `mail` writes itself; a caller may not give them.
const MAIL_OWN_HEADERS: &[&str] = &[
    "from",
    "sender",
    "to",
    "cc",
    "bcc",
    "reply-to",
    "subject",
    "date",
    "message-id",
    "in-reply-to",
    "references",
    "mime-version",
    "return-path",
    "received",
];

#[derive(Clone, Default)]
pub(crate) struct Obj {
    pub room: String,
    pub parts: BTreeMap<String, Map<String, Value>>,
    pub refs: BTreeMap<String, Vec<String>>,
    pub content: Option<(Vec<u8>, String)>,
    /// The file name of the content.
    pub filename: Option<String>,
    pub version: i64,
    /// The account that created the object through an order.
    pub created_by: Option<String>,
    /// The values of parts detached, brought back when the type is attached again.
    pub detached: BTreeMap<String, Map<String, Value>>,
}

/// The type of a task part, of the module `tasks`.
pub(crate) const TASK_TYPE: &str = "tasks:Task";
/// The reference ends of `tasks:Task`, seen from the task.
const TASK_TYPE_ENDS: [&str; 10] = [
    "assignees",
    "escalateTo",
    "concerns",
    "editor",
    "parent",
    "subtasks",
    "series",
    "occurrences",
    "current",
    "currentOf",
];

/// A mail the fake `mail` queued: by `campaignSlot` (`<campaign>|<key>`).
#[derive(Clone)]
pub(crate) struct FakeMail {
    pub id: String,
    pub message_id: String,
    pub campaign: String,
    pub send_status: String,
}

#[derive(Clone, Default)]
pub(crate) struct Kernel {
    pub objects: BTreeMap<String, Obj>,
    pub uploads: BTreeMap<String, Vec<u8>>,
    pub next: u64,
    /// Every order: whether as the carrier, and the operations.
    pub orders: Vec<(bool, Value)>,
    pub mails: BTreeMap<String, FakeMail>,
    pub generators: BTreeMap<String, Value>,
}

/// A hook handler of the module, as the component dispatches it.
pub(crate) type HookFn = fn(&dyn Host, &Value) -> Result<Value, String>;

/// The account the fake gives the carrier `system`.
pub(crate) const CARRIER: &str = "massmail:system";

/// The fake kernel; `may` answers from `denied` (arts refused), `me` is the caller.
pub(crate) struct Fake {
    pub k: RefCell<Kernel>,
    pub me: RefCell<String>,
    pub denied: RefCell<Vec<String>>,
    clock: RefCell<DateTime<Utc>>,
    tick: RefCell<Duration>,
    /// Every `call`: operation and parameters, in order.
    pub calls: RefCell<Vec<(String, Value)>>,
    /// Every `generator` request, in order.
    pub generator_requests: RefCell<Vec<Value>>,
    /// Given answers per operation, taken before the fake's own behaviour.
    answers: RefCell<BTreeMap<String, VecDeque<Result<Value, String>>>>,
    /// Ids written in the running job.
    written: RefCell<BTreeSet<String>>,
    /// The first failure of an order or call in the running job.
    failure: RefCell<Option<String>>,
    /// Objects written by the last job.
    pub last_writes: RefCell<usize>,
    /// How often the content of each object was read.
    pub content_reads: RefCell<BTreeMap<String, usize>>,
    /// `before` hooks: type, event (`create`, `update`, `delete`), handler.
    hooks: RefCell<Vec<(String, String, HookFn)>>,
    /// Objects of each type read by `get` and `query`, in either identity.
    pub reads: RefCell<BTreeMap<String, usize>>,
    /// Objects the caller cannot read (the carrier can).
    pub hidden: RefCell<BTreeSet<String>>,
    /// Objects whose `get` by the caller fails with this error.
    pub get_errors: RefCell<BTreeMap<String, String>>,
    /// `commit` hooks: type, event, handler.
    commit_hooks: RefCell<Vec<(String, String, HookFn)>>,
    /// Events of the running job: event, types, id.
    events: RefCell<Vec<(String, Vec<String>, String)>>,
    /// Changes to make before the next `call` of an operation.
    during: RefCell<BTreeMap<String, VecDeque<SideEffect>>>,
    /// Subtypes: the type each extends.
    supers: RefCell<BTreeMap<String, String>>,
    /// Changes of a second order that committed during the running job: made again after the job
    /// is undone.
    committed: RefCell<Vec<Committed>>,
    /// Arts the carrier is refused (`art`, or `id:art`).
    pub denied_system: RefCell<Vec<String>>,
    /// Whether the end of a job checks `role` once more, in the identity of the job.
    pub commit_checks_role: RefCell<bool>,
    /// Objects whose task `role` the running job wrote, with the role.
    role_writes: RefCell<Vec<(String, String)>>,
    /// `after` hooks: type, event (`create`, `update`, `link`, `unlink`), end of a link, handler.
    after_hooks: RefCell<Vec<AfterHook>>,
    /// Every call of an `after` hook: event, id.
    pub after_calls: RefCell<Vec<(String, String)>>,
    /// Objects locked by someone else: every order that writes one is refused with `lock.held`.
    pub locked: RefCell<BTreeSet<String>>,
    /// Errors of the next orders of the carrier, one per order: a concurrent order won the race.
    pub system_order_errors: RefCell<VecDeque<String>>,
    /// Orders of someone else that run, as the carrier, right before the next orders of the
    /// carrier, one per order: a concurrent operation wrote between a read and a write.
    pub system_order_races: RefCell<VecDeque<Value>>,
    /// Accounts that see an object only through one type of it (the account of the operations
    /// drone: `massmail:Preparing`). The hooks of `tasks` read the object in the identity of the
    /// order: a commit check of a task attached or written, and the check before a task is
    /// detached, answer `object.not_found` when that type is gone for such a caller.
    pub sees_only: RefCell<BTreeMap<String, String>>,
    /// Objects whose `get_as_system` fails with this error.
    pub system_get_errors: RefCell<BTreeMap<String, String>>,
    /// Objects whose content cannot be read, with the error.
    pub content_errors: RefCell<BTreeMap<String, String>>,
    /// Objects whose view names this `content.size`.
    pub content_sizes: RefCell<BTreeMap<String, u64>>,
}

/// An `after` hook: type, event, end of a link, handler.
type AfterHook = (String, String, Option<String>, HookFn);

/// A change of the kernel made while a call runs.
pub(crate) type SideEffect = Box<dyn Fn(&Fake)>;

/// A change a second order committed while a job ran.
type Committed = std::rc::Rc<dyn Fn(&Fake)>;

/// An operation as the kernel gives it to a hook: an attach in the shape of a create,
/// `{"op": "attach", "id", "types": {T: values}}`, every other one as it is.
fn hook_op(op: &Value) -> Value {
    if op["op"] == "attach" && op.get("types").is_none() {
        let t = op["type"].as_str().unwrap_or_default();
        json!({ "op": "attach", "id": op["id"], "types": { t: op.get("values").cloned().unwrap_or_else(|| json!({})) } })
    } else {
        op.clone()
    }
}

fn end_of(reference: &str) -> (&str, String) {
    // "massmail:Delivery.mailing": the end `mailing` at the object `from`; the other side gets
    // the reference name, enough for these tests
    let (_, end) = reference.rsplit_once('.').unwrap();
    (end, reference.to_string())
}

fn mail_error(id: &str, status: u16, description: &str, params: Value) -> String {
    json!({ "error_id": id, "description": description, "params": params, "status": status })
        .to_string()
}

fn mail_bad(description: &str, params: Value) -> String {
    mail_error("mail.bad_params", 400, description, params)
}

/// An error of the module `tasks` (422).
fn tasks_error(id: &str, description: &str, params: Value) -> String {
    json!({ "error_id": id, "description": description, "params": params, "status": 422 })
        .to_string()
}

/// Whether `account` is the carrier of the module whose namespace `role` has.
fn is_carrier_of(account: &str, role: &str) -> bool {
    role.split_once(':')
        .is_some_and(|(ns, _)| account == format!("{ns}:system"))
}

/// 4·⌈n/3⌉: the length of `n` bytes in base64.
pub(crate) fn b64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

impl Fake {
    pub fn new() -> Self {
        let f = Fake {
            k: RefCell::new(Kernel::default()),
            me: RefCell::new("acct-author".into()),
            denied: RefCell::new(vec![]),
            clock: RefCell::new(Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap()),
            tick: RefCell::new(Duration::zero()),
            calls: RefCell::new(vec![]),
            generator_requests: RefCell::new(vec![]),
            answers: RefCell::new(BTreeMap::new()),
            written: RefCell::new(BTreeSet::new()),
            failure: RefCell::new(None),
            last_writes: RefCell::new(0),
            content_reads: RefCell::new(BTreeMap::new()),
            hooks: RefCell::new(vec![]),
            reads: RefCell::new(BTreeMap::new()),
            hidden: RefCell::new(BTreeSet::new()),
            get_errors: RefCell::new(BTreeMap::new()),
            commit_hooks: RefCell::new(vec![]),
            events: RefCell::new(vec![]),
            during: RefCell::new(BTreeMap::new()),
            supers: RefCell::new(BTreeMap::new()),
            committed: RefCell::new(vec![]),
            denied_system: RefCell::new(vec![]),
            commit_checks_role: RefCell::new(false),
            role_writes: RefCell::new(vec![]),
            after_hooks: RefCell::new(vec![]),
            after_calls: RefCell::new(vec![]),
            locked: RefCell::new(BTreeSet::new()),
            system_order_errors: RefCell::new(VecDeque::new()),
            system_order_races: RefCell::new(VecDeque::new()),
            sees_only: RefCell::new(BTreeMap::new()),
            system_get_errors: RefCell::new(BTreeMap::new()),
            content_errors: RefCell::new(BTreeMap::new()),
            content_sizes: RefCell::new(BTreeMap::new()),
        };
        for (acct, t) in [
            ("acct-author", "base:PersonAccount"),
            ("acct-other", "base:PersonAccount"),
            ("acct-drone", "base:DroneAccount"),
        ] {
            f.put(acct, "root", t, json!({}));
        }
        f.put(
            "mb1",
            "r-mail",
            "mail:Mailbox",
            json!({ "name": "Verein", "server": "imap.example.org", "account": "vorstand@example.org" }),
        );
        f.put(
            "lh1",
            "r1",
            LETTERHEAD,
            json!({ "name": "Verein", "html": String::from_utf8(ex("letterhead/layout.html")).unwrap(), "txt": String::from_utf8(ex("letterhead/layout.txt")).unwrap() }),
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
                "r1",
                ASSET,
                json!({ "ownerId": "lh1", "name": name, "role": "asset" }),
            );
            let mut k = f.k.borrow_mut();
            let o = k.objects.get_mut(&id).unwrap();
            o.content = Some((ex(file), mt.into()));
            o.refs.insert("letterhead".into(), vec!["lh1".into()]);
        }
        f
    }

    pub fn put(&self, id: &str, room: &str, t: &str, attrs: Value) {
        let mut o = Obj {
            room: room.into(),
            version: 1,
            ..Default::default()
        };
        o.parts.insert(t.into(), attrs.as_object().unwrap().clone());
        self.k.borrow_mut().objects.insert(id.into(), o);
    }

    pub fn upload(&self, bytes: &[u8]) -> String {
        let mut k = self.k.borrow_mut();
        k.next += 1;
        let h = format!("upl_{}", k.next);
        k.uploads.insert(h.clone(), bytes.to_vec());
        h
    }

    pub fn attrs(&self, id: &str, t: &str) -> Map<String, Value> {
        self.k.borrow().objects[id].parts[t].clone()
    }

    pub fn of_type(&self, t: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| o.parts.contains_key(t))
            .map(|(i, _)| i.clone())
            .collect()
    }

    /// Refuse `art` (for example `write@massmail:Mailing`) at every object; `id:art` at one.
    pub fn deny(&self, art: &str) {
        self.denied.borrow_mut().push(art.into());
    }

    /// Refuse `art` to the carrier at every object; `id:art` at one.
    pub fn deny_system(&self, art: &str) {
        self.denied_system.borrow_mut().push(art.into());
    }

    /// Objects of type `t` read so far.
    pub fn reads_of(&self, t: &str) -> usize {
        self.reads.borrow().get(t).copied().unwrap_or(0)
    }

    fn count_reads(&self, v: &Value) {
        if let Some(parts) = v["parts"].as_array() {
            let mut r = self.reads.borrow_mut();
            for p in parts {
                *r.entry(p["type"].as_str().unwrap_or_default().to_string())
                    .or_default() += 1;
            }
        }
    }

    fn readable(&self, id: &str) -> Result<(), String> {
        if let Some(e) = self.get_errors.borrow().get(id) {
            return Err(e.clone());
        }
        if self.hidden.borrow().contains(id) {
            return Err(error(
                "object.not_found",
                "no such object",
                json!({ "id": id }),
            ));
        }
        Ok(())
    }

    /// Set the clock.
    pub fn set_now(&self, t: DateTime<Utc>) {
        *self.clock.borrow_mut() = t;
    }

    /// Let the clock advance by `step` on every reading.
    pub fn set_tick(&self, step: Duration) {
        *self.tick.borrow_mut() = step;
    }

    /// Answer the next `call` of `op` with `answer` instead of the fake's own behaviour (`op`
    /// `generator`: the next `generator` request).
    pub fn answer(&self, op: &str, answer: Result<Value, String>) {
        self.answers
            .borrow_mut()
            .entry(op.into())
            .or_default()
            .push_back(answer);
    }

    /// Before the next `call` of `op`, change the kernel with `f` (`op` `generator`: before the
    /// next `generator` request).
    pub fn during_call(&self, op: &str, f: impl Fn(&Fake) + 'static) {
        self.during
            .borrow_mut()
            .entry(op.into())
            .or_default()
            .push_back(Box::new(f));
    }

    /// Before the next `call` of `op`, a second order commits `f`: the change stays when the
    /// running job is undone.
    pub fn during_call_committed(&self, op: &str, f: impl Fn(&Fake) + 'static) {
        let f: Committed = std::rc::Rc::new(f);
        self.during_call(op, move |h| {
            f(h);
            h.committed.borrow_mut().push(f.clone());
        });
    }

    /// The calls of one operation, their parameters in order.
    pub fn calls_of(&self, op: &str) -> Vec<Value> {
        self.calls
            .borrow()
            .iter()
            .filter(|(o, _)| o == op)
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Run `f` as one order of the kernel: if it fails, or one of its orders or calls failed
    /// (the kernel aborts the order then, even if the module code goes on), nothing it wrote
    /// stays. Records the number of objects it wrote in `last_writes`.
    pub fn job<F>(&self, f: F) -> Result<Value, String>
    where
        F: FnOnce(&Fake) -> Result<Value, String>,
    {
        let before = self.k.borrow().clone();
        self.written.borrow_mut().clear();
        self.events.borrow_mut().clear();
        self.role_writes.borrow_mut().clear();
        *self.failure.borrow_mut() = None;
        let mut out = f(self);
        if out.is_ok()
            && self.failure.borrow().is_none()
            && let Err(e) = self
                .run_commit_hooks()
                .and_then(|()| self.commit_role_check())
        {
            out = Err(e);
        }
        let failed = self.failure.borrow_mut().take();
        *self.last_writes.borrow_mut() = self.written.borrow().len();
        let out = match (out, failed) {
            (Ok(_), Some(e)) => Err(e),
            (out, _) => out,
        };
        if out.is_err() {
            // keep what records the test reads (orders are kept for inspection)
            let orders = std::mem::take(&mut self.k.borrow_mut().orders);
            *self.k.borrow_mut() = Kernel { orders, ..before };
        }
        // what a second order committed meanwhile stays, whatever became of this job
        let committed = std::mem::take(&mut *self.committed.borrow_mut());
        if out.is_err() {
            for f in committed {
                f(self);
            }
        }
        out
    }

    fn fail(&self, e: String) -> String {
        self.failure.borrow_mut().get_or_insert(e.clone());
        e
    }

    /// An object as the kernel shows it. As the kernel takes an id in any notation of a UUID, the
    /// fake takes it in any case, and the view gives it as stored.
    pub fn view(&self, id: &str) -> Result<Value, String> {
        let k = self.k.borrow();
        let (id, o) = k
            .objects
            .get_key_value(id)
            .or_else(|| k.objects.iter().find(|(x, _)| x.eq_ignore_ascii_case(id)))
            .ok_or_else(|| error("object.not_found", "no such object", json!({ "id": id })))?;
        let mut v = object_view(id, o);
        if let Some(n) = self.content_sizes.borrow().get(id)
            && v.get("content").is_some()
        {
            v["content"]["size"] = json!(n);
        }
        Ok(v)
    }

    /// Declare `sub` a subtype of `sup`.
    pub fn subtype(&self, sub: &str, sup: &str) {
        self.supers.borrow_mut().insert(sub.into(), sup.into());
    }

    /// A type and the types it extends.
    fn with_supers(&self, t: &str) -> Vec<String> {
        let mut out = vec![t.to_string()];
        while let Some(s) = self.supers.borrow().get(out.last().unwrap()).cloned() {
            out.push(s);
        }
        out
    }

    /// The type a value given under `t` is filed under: the root of its subtypes.
    fn filed_under(&self, t: &str) -> String {
        self.with_supers(t).pop().unwrap()
    }

    /// Register a `before` hook on `create`, `update` or `delete` of type `t`.
    pub fn hook(&self, t: &str, on: &str, f: HookFn) {
        self.hooks.borrow_mut().push((t.into(), on.into(), f));
    }

    /// Register an `after` hook on `create`, `update`, `link` or `unlink` (with the end) of type `t`.
    pub fn after_hook(&self, t: &str, on: &str, end: Option<&str>, f: HookFn) {
        self.after_hooks
            .borrow_mut()
            .push((t.into(), on.into(), end.map(String::from), f));
    }

    /// The `after` hooks of an applied order, operation by operation, in the identity of the
    /// order; `names` resolves the local names of objects created in it.
    fn run_after_hooks(
        &self,
        system: bool,
        list: &[Value],
        names: &Map<String, Value>,
    ) -> Result<(), String> {
        let hooks = self.after_hooks.borrow().clone();
        if hooks.is_empty() {
            return Ok(());
        }
        let resolve = |s: &str| {
            names
                .get(s)
                .and_then(Value::as_str)
                .unwrap_or(s)
                .to_string()
        };
        let types_of = |id: &str| -> Vec<String> {
            self.k
                .borrow()
                .objects
                .get(id)
                .map(|o| o.parts.keys().cloned().collect())
                .unwrap_or_default()
        };
        for op in list {
            let (on, id, end) = match op["op"].as_str().unwrap_or_default() {
                "create" => (
                    "create",
                    resolve(op["ref"].as_str().unwrap_or_default()),
                    None,
                ),
                "attach" => (
                    "create",
                    resolve(op["id"].as_str().unwrap_or_default()),
                    None,
                ),
                "update" => (
                    "update",
                    resolve(op["id"].as_str().unwrap_or_default()),
                    None,
                ),
                "link" => {
                    let (end, _) = end_of(op["reference"].as_str().unwrap_or_default());
                    let end = end.to_string();
                    (
                        "link",
                        resolve(op["from"].as_str().unwrap_or_default()),
                        Some(end),
                    )
                }
                "unlink" => (
                    "unlink",
                    resolve(op["id"].as_str().unwrap_or_default()),
                    op["end"].as_str().map(String::from),
                ),
                _ => continue,
            };
            let types = types_of(&id);
            for (t, hon, hend, f) in &hooks {
                if hon != on || !types.contains(t) || (hend.is_some() && *hend != end) {
                    continue;
                }
                self.after_calls
                    .borrow_mut()
                    .push((on.to_string(), id.clone()));
                let caller = self.me();
                if system {
                    *self.me.borrow_mut() = CARRIER.into();
                }
                let mut p =
                    json!({ "phase": "after", "on": on, "type": t, "id": id, "op": hook_op(op) });
                if let Some(e) = &end {
                    p["end"] = json!(e);
                }
                let r = f(self, &p);
                *self.me.borrow_mut() = caller;
                r?;
            }
        }
        Ok(())
    }

    /// Register a `commit` hook on `create`, `update` or `delete` of type `t`.
    pub fn commit_hook(&self, t: &str, on: &str, f: HookFn) {
        self.commit_hooks
            .borrow_mut()
            .push((t.into(), on.into(), f));
    }

    /// The `commit` hooks at the end of a job: once per hook and object, in the identity of the
    /// job, with `{phase, on, type, id, triggers}`.
    fn run_commit_hooks(&self) -> Result<(), String> {
        let hooks = self.commit_hooks.borrow().clone();
        let events = std::mem::take(&mut *self.events.borrow_mut());
        // `tasks:checkRule` reads the end state in the identity of the order
        if let Some(seen) = self.sees_only.borrow().get(&self.me()) {
            for (on, types, id) in &events {
                if (on == "create" || on == "update")
                    && types.iter().any(|t| t == TASK_TYPE)
                    && !self
                        .k
                        .borrow()
                        .objects
                        .get(id)
                        .is_some_and(|o| o.parts.contains_key(seen))
                {
                    return Err(error(
                        "object.not_found",
                        "not found",
                        json!({ "id": id, "hook": "tasks:checkRule" }),
                    ));
                }
            }
        }
        let mut done = BTreeSet::new();
        for (on, types, id) in &events {
            for (i, (t, hon, f)) in hooks.iter().enumerate() {
                if hon != on || !types.contains(t) || !done.insert((i, id.clone())) {
                    continue;
                }
                let triggers: Vec<&str> = events
                    .iter()
                    .filter(|(_, ts, x)| x == id && ts.contains(t))
                    .map(|(o, _, _)| o.as_str())
                    .collect();
                f(
                    self,
                    &json!({ "phase": "commit", "on": on, "type": t, "id": id, "triggers": triggers }),
                )?;
            }
        }
        Ok(())
    }

    /// With [`Fake::commit_checks_role`]: every role the job wrote, checked in the identity of the
    /// job, as `tasks` does at commit when the kernel gives commit hooks the operation.
    fn commit_role_check(&self) -> Result<(), String> {
        if !*self.commit_checks_role.borrow() {
            return Ok(());
        }
        let me = self.me();
        for (id, role) in self.role_writes.borrow().iter() {
            if !is_carrier_of(&me, role) {
                return Err(tasks_error(
                    "tasks.role_reserved",
                    "only the carrier of the role's module sets it",
                    json!({ "id": id, "role": role }),
                ));
            }
        }
        Ok(())
    }

    /// The rules of `tasks` after an order, in the identity of the order (`system`: the carrier).
    fn tasks_rules(&self, system: bool, ops: &[Value]) -> Result<(), String> {
        let who = if system {
            CARRIER.to_string()
        } else {
            self.me()
        };
        let k = self.k.borrow();
        for op in ops {
            let kind = op["op"].as_str().unwrap_or_default();
            let values = match kind {
                "attach" if op["type"] == TASK_TYPE => op["values"].clone(),
                "update" => op["types"][TASK_TYPE].clone(),
                _ => continue,
            };
            if values.is_null() {
                continue;
            }
            let id = op["id"].as_str().unwrap_or_default();
            let Some(o) = k.objects.get(id) else { continue };
            let Some(t) = o.parts.get(TASK_TYPE) else {
                continue;
            };
            let role = t.get("role").and_then(Value::as_str).unwrap_or_default();
            // as `tasks`: whoever writes `role` (also `null`) at an object of another module must
            // be that module's carrier, and a role set must be of the carrier's own module; a role
            // set is checked against the object's types first (`tasks.role_invalid` below)
            let writer_ok = || {
                let owners: BTreeSet<&str> = o
                    .parts
                    .keys()
                    .filter_map(|t| t.split_once(':').map(|(ns, _)| ns))
                    .filter(|ns| *ns != "tasks" && *ns != "base")
                    .collect();
                let writer = who.strip_suffix(":system");
                let allowed = match (writer, values["role"].as_str()) {
                    (Some(w), Some(r)) => {
                        r.split_once(':').map(|(ns, _)| ns) == Some(w) && owners.contains(w)
                    }
                    (Some(w), None) => owners.contains(w),
                    (None, _) => false,
                };
                if owners.is_empty() || allowed {
                    Ok(())
                } else {
                    Err(tasks_error(
                        "tasks.role_reserved",
                        "only the carrier of the role's module sets it",
                        json!({ "id": id, "role": values["role"] }),
                    ))
                }
            };
            if values.get("role").is_some_and(Value::is_null) {
                writer_ok()?;
            }
            if let Some(st) = values["status"].as_str()
                && !role.is_empty()
                && matches!(st, "done" | "cancelled")
            {
                return Err(tasks_error(
                    "tasks.status_reserved",
                    "a task with a role is not closed",
                    json!({ "id": id }),
                ));
            }
            if role.is_empty() {
                let assigned = o.refs.get("assignees").is_some_and(|a| !a.is_empty());
                if kind == "attach" && !assigned {
                    return Err(tasks_error(
                        "tasks.no_responsible",
                        "a task attached to an object needs a role or assignees",
                        json!({ "id": id }),
                    ));
                }
                continue;
            }
            let ns = role.split_once(':').map_or("", |(n, _)| n);
            if ns.is_empty()
                || !o
                    .parts
                    .keys()
                    .any(|t| t != TASK_TYPE && t.starts_with(&format!("{ns}:")))
            {
                return Err(tasks_error(
                    "tasks.role_invalid",
                    "the role is not one of a module whose type the object carries",
                    json!({ "id": id, "role": role }),
                ));
            }
            if values.get("role").is_some_and(|r| !r.is_null()) {
                writer_ok()?;
                self.role_writes
                    .borrow_mut()
                    .push((id.to_string(), role.to_string()));
            }
            let structured = [
                "parent",
                "subtasks",
                "series",
                "occurrences",
                "current",
                "currentOf",
            ]
            .iter()
            .any(|e| o.refs.get(*e).is_some_and(|a| !a.is_empty()))
                || t.get("recurrence").is_some_and(|r| !r.is_null());
            if structured {
                return Err(tasks_error(
                    "tasks.role_not_allowed",
                    "a task with a role has no parent, subtasks or series",
                    json!({ "id": id }),
                ));
            }
        }
        Ok(())
    }

    /// The registered hooks for every operation of an order, before anything is written, as the
    /// kernel runs them: in the identity of the order, with `{phase, on, type, id, op}`.
    fn run_hooks(&self, system: bool, ops: &Value) -> Result<(), String> {
        let hooks = self.hooks.borrow().clone();
        if hooks.is_empty() {
            return Ok(());
        }
        for op in ops.get("ops").unwrap_or(ops).as_array().unwrap() {
            let id = op["id"]
                .as_str()
                .or_else(|| op["ref"].as_str())
                .unwrap_or_default()
                .to_string();
            let keys = |op: &Value| -> Vec<String> {
                let named: Vec<String> = match op["type"].as_str() {
                    // attach as the kernel takes it: one type and its values
                    Some(t) => vec![t.to_string()],
                    None => op["types"].as_object().unwrap().keys().cloned().collect(),
                };
                named.iter().flat_map(|t| self.with_supers(t)).collect()
            };
            let (on, types): (&str, Vec<String>) = match op["op"].as_str().unwrap_or_default() {
                "create" | "attach" => ("create", keys(op)),
                // as the kernel: the hooks of every type of the object
                "update" => (
                    "update",
                    keys(op)
                        .into_iter()
                        .chain(
                            self.k
                                .borrow()
                                .objects
                                .get(&id)
                                .map(|o| o.parts.keys().cloned().collect::<Vec<_>>())
                                .unwrap_or_default(),
                        )
                        .collect(),
                ),
                "delete" => (
                    "delete",
                    self.k
                        .borrow()
                        .objects
                        .get(&id)
                        .map(|o| o.parts.keys().cloned().collect())
                        .unwrap_or_default(),
                ),
                "detach" => ("delete", vec![op["type"].as_str().unwrap().to_string()]),
                _ => continue,
            };
            let types: BTreeSet<String> = types.into_iter().collect();
            for (t, hon, f) in &hooks {
                if hon != on || !types.contains(t) {
                    continue;
                }
                let caller = self.me();
                if system {
                    *self.me.borrow_mut() = CARRIER.into();
                }
                let r = f(
                    self,
                    &json!({ "phase": "before", "on": on, "type": t, "id": id, "op": hook_op(op) }),
                );
                *self.me.borrow_mut() = caller;
                r?;
            }
        }
        Ok(())
    }

    pub fn apply(&self, system: bool, ops: &Value) -> Result<Value, String> {
        let before = self.k.borrow().objects.clone();
        let list = ops.get("ops").unwrap_or(ops).as_array().unwrap().clone();
        // an object someone else holds locked: refused before anything runs
        for op in &list {
            for k in ["id", "from"] {
                if let Some(id) = op.get(k).and_then(Value::as_str)
                    && self.locked.borrow().contains(id)
                {
                    self.k.borrow_mut().orders.push((system, ops.clone()));
                    return Err(self.fail(error(
                        "lock.held",
                        "the object is locked",
                        json!({ "id": id, "holder": "acct-other" }),
                    )));
                }
            }
        }
        let r = self
            .run_hooks(system, ops)
            .and_then(|()| self.apply_inner(system, ops))
            .and_then(|v| self.tasks_rules(system, &list).map(|()| v))
            .and_then(|v| {
                let names = v.as_object().cloned().unwrap_or_default();
                self.run_after_hooks(system, &list, &names).map(|()| v)
            });
        if r.is_err() {
            // a refused order writes nothing (the job is undone as well)
            self.k.borrow_mut().objects = before;
        }
        r.map_err(|e| self.fail(e))
    }

    fn apply_inner(&self, system: bool, ops: &Value) -> Result<Value, String> {
        let mut k = self.k.borrow_mut();
        k.orders.push((system, ops.clone()));
        if let Some(ev) = ops.get("expectVersions").and_then(Value::as_object) {
            for (id, v) in ev {
                if k.objects.get(id).map(|o| o.version) != v.as_i64() {
                    return Err(error("version.changed", "changed", json!({ "id": id })));
                }
            }
        }
        let list = ops.get("ops").unwrap_or(ops).as_array().unwrap().clone();
        let mut names: BTreeMap<String, String> = BTreeMap::new();
        let resolve = |names: &BTreeMap<String, String>, s: &str| {
            names.get(s).cloned().unwrap_or_else(|| s.to_string())
        };
        let mut written = self.written.borrow_mut();
        for op in &list {
            match op["op"].as_str().unwrap() {
                "create" => {
                    k.next += 1;
                    let id = format!("o{}", k.next);
                    names.insert(op["ref"].as_str().unwrap().into(), id.clone());
                    let mut o = Obj {
                        room: op["room"].as_str().unwrap().into(),
                        version: 1,
                        created_by: Some(if system { CARRIER.into() } else { self.me() }),
                        ..Default::default()
                    };
                    for (t, a) in op["types"].as_object().unwrap() {
                        o.parts.entry(t.clone()).or_default();
                        o.parts
                            .entry(self.filed_under(t))
                            .or_default()
                            .extend(a.as_object().unwrap().clone());
                    }
                    self.events.borrow_mut().push((
                        "create".into(),
                        o.parts.keys().cloned().collect(),
                        id.clone(),
                    ));
                    written.insert(id.clone());
                    k.objects.insert(id, o);
                }
                "update" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    o.version += 1;
                    self.events.borrow_mut().push((
                        "update".into(),
                        op["types"].as_object().unwrap().keys().cloned().collect(),
                        id.clone(),
                    ));
                    for (t, a) in op["types"].as_object().unwrap() {
                        let p = o.parts.entry(self.filed_under(t)).or_default();
                        for (n, v) in a.as_object().unwrap() {
                            if v.is_null() {
                                p.remove(n);
                            } else {
                                p.insert(n.clone(), v.clone());
                            }
                        }
                    }
                    written.insert(id);
                }
                "attach" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let t = op["type"].as_str().unwrap().to_string();
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    if o.parts.contains_key(&t) {
                        return Err(error(
                            "type.already_attached",
                            "the type is attached already",
                            json!({ "id": id, "type": t }),
                        ));
                    }
                    o.version += 1;
                    let earlier = o.detached.remove(&t).unwrap_or_default();
                    o.parts.entry(t.clone()).or_default();
                    let p = o.parts.entry(self.filed_under(&t)).or_default();
                    p.extend(earlier);
                    for (n, v) in op["values"].as_object().cloned().unwrap_or_default() {
                        if v.is_null() {
                            p.remove(&n);
                        } else {
                            p.insert(n, v);
                        }
                    }
                    self.events.borrow_mut().push((
                        "create".into(),
                        self.with_supers(&t),
                        id.clone(),
                    ));
                    written.insert(id);
                }
                "link" => {
                    let from = resolve(&names, op["from"].as_str().unwrap());
                    let to = resolve(&names, op["to"].as_str().unwrap());
                    let (end, name) = end_of(op["reference"].as_str().unwrap());
                    k.objects
                        .get_mut(&from)
                        .ok_or("no from")?
                        .refs
                        .entry(end.into())
                        .or_default()
                        .push(to.clone());
                    k.objects
                        .get_mut(&to)
                        .ok_or("no to")?
                        .refs
                        .entry(name)
                        .or_default()
                        .push(from.clone());
                    written.insert(from);
                }
                "detach" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let t = op["type"].as_str().unwrap().to_string();
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    // the check of `tasks` before a task is detached reads in the order's identity
                    if t == TASK_TYPE
                        && let Some(seen) = self.sees_only.borrow().get(&self.me())
                        && !o.parts.contains_key(seen)
                    {
                        return Err(error(
                            "object.not_found",
                            "not found",
                            json!({ "id": id, "hook": "tasks:checkRule" }),
                        ));
                    }
                    if t == TASK_TYPE
                        && let Some(end) = TASK_TYPE_ENDS
                            .iter()
                            .find(|e| o.refs.get(**e).is_some_and(|a| !a.is_empty()))
                    {
                        return Err(error(
                            "reference.type_lost",
                            "the type still has links",
                            json!({ "id": id, "type": t, "end": end }),
                        ));
                    }
                    let part = o.parts.remove(&t).ok_or_else(|| {
                        error("type.not_attached", "no such part", json!({ "id": id }))
                    })?;
                    o.detached.insert(t.clone(), part);
                    o.version += 1;
                    self.events
                        .borrow_mut()
                        .push(("delete".into(), vec![t], id.clone()));
                    written.insert(id);
                }
                "unlink" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let end = op["end"].as_str().unwrap().to_string();
                    let target = op["target"].as_str().map(String::from);
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    let have = o.refs.remove(&end).unwrap_or_default();
                    let (gone, keep): (Vec<String>, Vec<String>) = have
                        .into_iter()
                        .partition(|x| target.as_ref().is_none_or(|t| t == x));
                    if target.is_some() && gone.is_empty() {
                        return Err(error(
                            "reference.not_found",
                            "no such link",
                            json!({ "id": id, "end": end }),
                        ));
                    }
                    if !keep.is_empty() {
                        o.refs.insert(end.clone(), keep);
                    }
                    for x in gone {
                        if let Some(t) = k.objects.get_mut(&x) {
                            for (name, ids) in t.refs.iter_mut() {
                                if name.ends_with(&format!(".{end}")) {
                                    ids.retain(|y| *y != id);
                                }
                            }
                        }
                    }
                    written.insert(id);
                }
                "content" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let bytes = k
                        .uploads
                        .remove(op["upload"].as_str().unwrap())
                        .ok_or("upload gone")?;
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    o.content = Some((bytes, op["mediaType"].as_str().unwrap().into()));
                    o.filename = op["filename"].as_str().map(String::from);
                    o.version += 1;
                    written.insert(id);
                }
                "delete" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let o = k.objects.remove(&id).ok_or("no object")?;
                    self.events.borrow_mut().push((
                        "delete".into(),
                        o.parts.keys().cloned().collect(),
                        id.clone(),
                    ));
                    written.insert(id);
                }
                other => panic!("op {other}"),
            }
        }
        Ok(Value::Object(
            names
                .into_iter()
                .map(|(a, b)| (a, Value::String(b)))
                .collect(),
        ))
    }

    /// The objects of type `t` the caller can read.
    pub fn find_as_caller(&self, t: &str) -> Vec<Value> {
        items(&self.find_as(t, &json!({ "limit": 500 }), false)).0
    }

    /// `query` as the carrier (`system`) or the caller, who does not see hidden objects.
    fn find_as(&self, t: &str, filter: &Value, system: bool) -> Value {
        let w = filter["where"].as_str().unwrap_or("");
        // a named filter of the module, as `i3cm/module.ts` declares it
        let named;
        let w = match w.strip_prefix("@massmail:") {
            Some(name) => {
                let (ft, fw) = named_filter(name);
                assert_eq!(ft, t, "filter {name} is one of {ft}");
                named = fw;
                named.as_str()
            }
            None => w,
        };
        let limit = filter["limit"].as_u64().unwrap_or(50) as usize;
        let after = filter["after"].as_str();
        let clock = *self.clock.borrow();
        let k = self.k.borrow();
        // the mails `mail` queued, as objects of `mail:Mail` in the room of the mailbox
        let mails: BTreeMap<String, Obj> = if t == "mail:Mail" {
            k.mails
                .iter()
                .map(|(slot, m)| {
                    let (_, key) = slot.split_once('|').unwrap_or_default();
                    let mut o = Obj {
                        room: "r-mail".into(),
                        version: 1,
                        ..Default::default()
                    };
                    let a = json!({ "campaign": m.campaign, "campaignKey": key, "sendStatus": m.send_status });
                    o.parts
                        .insert(t.into(), a.as_object().unwrap().clone());
                    (m.id.clone(), o)
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let source = if t == "mail:Mail" { &mails } else { &k.objects };
        let hits: Vec<Value> = source
            .iter()
            .filter(|(id, o)| {
                o.parts
                    .get(t)
                    .is_some_and(|a| matches_at(w, a, Some(clock)))
                    && after.is_none_or(|x| id.as_str() > x)
                    && (system || !self.hidden.borrow().contains(id.as_str()))
            })
            .take(limit)
            .map(|(id, o)| object_view(id, o))
            .collect();
        let next = if hits.len() == limit {
            hits.last().and_then(|v| v["id"].as_str()).map(String::from)
        } else {
            None
        };
        json!({ "items": hits, "next": next })
    }

    /// `mail:sendRendered` as the module `mail` answers it.
    fn send_rendered(&self, p: &Value) -> Result<Value, String> {
        let mailbox = p["mailbox"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| mail_bad("mailbox is required", json!({})))?;
        let campaign = p["campaign"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| mail_bad("campaign is required", json!({})))?;
        if campaign.contains('|') {
            return Err(mail_bad("campaign must not contain |", json!({})));
        }
        // as mail: the right first, then the sender address of the mailbox, then the campaign
        if !self.may(mailbox, "create@mail:Mail")? {
            return Err(mail_error(
                "mail.not_sender",
                404,
                "you may not send from this mailbox",
                json!({ "mailbox": mailbox }),
            ));
        }
        let mb = self
            .view(mailbox)
            .ok()
            .and_then(|v| part(&v, MAILBOX).cloned())
            .unwrap_or_default();
        let from = attr_str(&mb, "sendFrom")
            .or_else(|| attr_str(&mb, "smtpAccount"))
            .or_else(|| attr_str(&mb, "account"))
            .unwrap_or_default();
        if !crate::recipients::address_ok(&from) {
            return Err(mail_error(
                "mail.no_sender",
                400,
                "the mailbox has no address to send from",
                json!({ "id": mailbox }),
            ));
        }
        // the campaign: an approved mailing dispatched by the caller, read in the caller's identity
        let released = self
            .view(campaign)
            .ok()
            .and_then(|v| part(&v, MAILING).cloned())
            .is_some_and(|m| {
                attr_str(&m, "status").as_deref() == Some("approved")
                    && attr_str(&m, "dispatcher") == Some(self.me())
            });
        if !released {
            return Err(mail_error(
                "mail.campaign_not_released",
                409,
                "the campaign is not released",
                json!({ "campaign": campaign }),
            ));
        }
        check_headers(&p["headers"], MAIL_MAX_HEADERS)?;
        let items = p["items"]
            .as_array()
            .ok_or_else(|| mail_bad("items is required", json!({})))?;
        if items.is_empty() {
            return Err(mail_bad("items is empty", json!({})));
        }
        if items.len() > MAIL_MAX_ITEMS {
            return Err(mail_error(
                "mail.too_many_items",
                400,
                "more than 50 items",
                json!({ "count": items.len() }),
            ));
        }
        let attachments: Vec<usize> = match p.get("attachments") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(a)) => {
                if a.len() > MAIL_MAX_ATTACHMENTS {
                    return Err(mail_bad("more than 50 attachments", json!({})));
                }
                a.iter()
                    .map(|id| {
                        self.content(id.as_str().unwrap_or_default())
                            .map(|c| c.len())
                            .map_err(|_| {
                                mail_error(
                                    "mail.no_content",
                                    422,
                                    "an attachment has no content",
                                    json!({ "document": id }),
                                )
                            })
                    })
                    .collect::<Result<_, _>>()?
            }
            Some(_) => return Err(mail_bad("attachments must be a list of ids", json!({}))),
        };
        let mut keys = BTreeSet::new();
        for it in items {
            let key = it["key"].as_str().unwrap_or_default();
            let printable = key.chars().all(|c| c.is_ascii_graphic() || c == ' ')
                && !key.contains(['"', '\\', '|']);
            if key.is_empty() || key.len() > MAIL_MAX_KEY || !printable {
                return Err(mail_bad("bad key", json!({ "key": key })));
            }
            if !keys.insert(key.to_string()) {
                return Err(mail_bad("a key appears twice", json!({ "key": key })));
            }
        }
        // per item: an error of its own, or its size
        let checked: Vec<Result<usize, String>> = items
            .iter()
            .map(|it| check_item(it, &attachments))
            .collect();
        let total: usize = checked.iter().filter_map(|c| c.as_ref().ok()).sum();
        if total > MAIL_MAX_BYTES {
            return Err(mail_error(
                "mail.too_many_items",
                400,
                "the items are larger than 2 MB together",
                json!({ "size": total }),
            ));
        }
        let mut results = Vec::new();
        let mut k = self.k.borrow_mut();
        for (it, c) in items.iter().zip(checked) {
            if let Err(e) = c {
                results.push(json!({ "error": serde_json::from_str::<Value>(&e).unwrap() }));
                continue;
            }
            let slot = format!("{campaign}|{}", it["key"].as_str().unwrap());
            match k.mails.get(&slot) {
                Some(m) => results.push(json!({ "id": m.id, "messageId": m.message_id, "existing": true, "sendStatus": m.send_status })),
                None => {
                    k.next += 1;
                    let m = FakeMail {
                        id: format!("mail{}", k.next),
                        message_id: format!("m{}@example.org", k.next),
                        campaign: campaign.to_string(),
                        send_status: "queued".into(),
                    };
                    results.push(json!({ "id": m.id, "messageId": m.message_id }));
                    k.mails.insert(slot, m);
                }
            }
        }
        Ok(json!({ "results": results }))
    }

    /// `mail:cancelCampaign`: queued mails of the campaign become `cancelled`, 50 per call. As
    /// `mail`: the caller may create mails at the mailbox (`mail.not_sender`, 404), and is the
    /// mailing's `dispatcher` or the mailing is `cancelled` (`mail.not_campaign_dispatcher`, 404).
    fn cancel_campaign(&self, p: &Value) -> Result<Value, String> {
        let campaign = p["campaign"]
            .as_str()
            .ok_or_else(|| mail_bad("campaign is required", json!({})))?;
        let mailbox = p["mailbox"].as_str().unwrap_or_default();
        // as mail: the right to create mails at the mailbox first, for everyone
        if !self.may(mailbox, "create@mail:Mail")? {
            return Err(mail_error(
                "mail.not_sender",
                404,
                "you may not queue mails in this mailbox",
                json!({ "mailbox": mailbox }),
            ));
        }
        let m = self
            .view(campaign)
            .ok()
            .and_then(|v| part(&v, MAILING).cloned())
            .unwrap_or_default();
        let dispatcher = attr_str(&m, "dispatcher") == Some(self.me());
        let stopped = attr_str(&m, "status").as_deref() == Some("cancelled");
        if !dispatcher && !stopped {
            return Err(mail_error(
                "mail.not_campaign_dispatcher",
                404,
                "you may not cancel this campaign",
                json!({ "campaign": campaign }),
            ));
        }
        let mut k = self.k.borrow_mut();
        let mut n = 0;
        for m in k
            .mails
            .values_mut()
            .filter(|m| m.campaign == campaign && m.send_status == "queued")
        {
            if n == 50 {
                break;
            }
            m.send_status = "cancelled".into();
            n += 1;
        }
        let more = k
            .mails
            .values()
            .any(|m| m.campaign == campaign && m.send_status == "queued");
        Ok(json!({ "cancelled": n, "more": more }))
    }
}

/// Headers as `[[name, value]]`: at most `max`, names of letters, digits and `-`, none `mail`
/// writes itself or `Content-…`, values without control characters but the tab.
fn check_headers(h: &Value, max: usize) -> Result<(), String> {
    let list = match h {
        Value::Null => return Ok(()),
        Value::Array(a) => a,
        _ => return Err(mail_bad("headers must be a list", json!({}))),
    };
    if list.len() > max {
        return Err(mail_bad("too many headers", json!({ "limit": max })));
    }
    for pair in list {
        let (Some(name), Some(value)) = (pair[0].as_str(), pair[1].as_str()) else {
            return Err(mail_bad("a header is [name, value]", json!({})));
        };
        let lower = name.to_ascii_lowercase();
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || MAIL_OWN_HEADERS.contains(&lower.as_str())
            || lower.starts_with("content-")
        {
            return Err(mail_bad("header name not allowed", json!({ "name": name })));
        }
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(mail_bad(
                "control character in a header",
                json!({ "name": name }),
            ));
        }
    }
    Ok(())
}

/// One item: an error of this item only (as JSON), or its size after the size rule.
fn check_item(it: &Value, attachments: &[usize]) -> Result<usize, String> {
    let addrs = |k: &str| -> Result<Vec<String>, String> {
        match &it[k] {
            Value::Null => Ok(vec![]),
            Value::Array(a) => a
                .iter()
                .map(|x| {
                    let s = x.as_str().unwrap_or_default();
                    let ok = s.matches('@').count() == 1
                        && !s.starts_with('@')
                        && !s.ends_with('@')
                        && s.chars()
                            .all(|c| c.is_ascii_graphic() && !"<>,;:\"()[]\\".contains(c));
                    if ok {
                        Ok(s.to_string())
                    } else {
                        Err(mail_bad(
                            "not an address",
                            json!({ "field": k, "address": s }),
                        ))
                    }
                })
                .collect(),
            _ => Err(mail_bad("addresses are a list", json!({ "field": k }))),
        }
    };
    let (to, cc, bcc) = (addrs("to")?, addrs("cc")?, addrs("bcc")?);
    if to.is_empty() {
        return Err(mail_bad("to is required", json!({})));
    }
    if to.len() + cc.len() + bcc.len() > MAIL_MAX_RECIPIENTS {
        return Err(mail_bad("more than 100 recipients", json!({})));
    }
    if it["subject"].as_str().is_none_or(str::is_empty) {
        return Err(mail_bad("subject is required", json!({})));
    }
    check_headers(&it["headers"], MAIL_MAX_ITEM_HEADERS)?;
    let parts = &it["parts"];
    let text = parts["text"]
        .as_str()
        .ok_or_else(|| mail_bad("parts.text is required", json!({})))?;
    let mut size = b64_len(text.len());
    if let Some(h) = parts["html"].as_str() {
        size += b64_len(h.len());
    }
    let images = match &parts["images"] {
        Value::Null => vec![],
        Value::Array(a) => a.clone(),
        _ => return Err(mail_bad("images are a list", json!({}))),
    };
    if images.len() > MAIL_MAX_IMAGES {
        return Err(mail_bad("more than 100 images", json!({})));
    }
    for img in &images {
        let (Some(_cid), Some(filename), Some(media), Some(data)) = (
            img["cid"].as_str(),
            img["filename"].as_str(),
            img["mediaType"].as_str(),
            img["data"].as_str(),
        ) else {
            return Err(mail_bad(
                "an image is {cid, filename, mediaType, data}",
                json!({}),
            ));
        };
        if media.eq_ignore_ascii_case("image/svg+xml")
            || filename.to_ascii_lowercase().ends_with(".svg")
        {
            return Err(mail_bad(
                "SVG images are not sent",
                json!({ "filename": filename }),
            ));
        }
        let bytes = B64
            .decode(data)
            .map_err(|_| mail_bad("image data is not base64", json!({ "filename": filename })))?;
        size += b64_len(bytes.len());
    }
    size += attachments.iter().map(|n| b64_len(*n)).sum::<usize>();
    if size > MAIL_MAX_BYTES {
        return Err(mail_error(
            "mail.item_too_large",
            400,
            "the item is larger than 2 MB",
            json!({ "size": size }),
        ));
    }
    Ok(size)
}

/// An object as the kernel shows it to the module: the kernel names only the rooms the reader may
/// read (read on `base:Room` there, or an assignment lying in the room), and no profile of the
/// module nor an assignment without a room gives that, so `room` is null and `rooms` empty.
fn without_rooms(mut v: Value) -> Value {
    v["room"] = Value::Null;
    v["rooms"] = json!([]);
    v
}

/// An object as the kernel shows it: parts, references, rooms, version and content.
fn object_view(id: &str, o: &Obj) -> Value {
    let parts: Vec<Value> = o
        .parts
        .iter()
        .map(|(t, a)| json!({ "type": t, "attributes": a }))
        .collect();
    let mut v = json!({ "id": id, "room": o.room, "rooms": [o.room], "parts": parts, "references": o.refs, "_version": o.version, "created_by": o.created_by });
    if let Some((c, mt)) = &o.content {
        v["content"] = json!({ "size": c.len(), "mediaType": mt, "filename": o.filename, "sha256": sha256_hex(c) });
    }
    v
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

/// Whether a value counts as there for `exists()`: not absent, null, empty text or empty list.
fn present(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

/// `a = 'x' and (b = 'y' or b = 'z') and n >= 3 and c.exists()`, as the operations and the
/// declared filters write them: `=`, `!=` with strings and numbers, `<`, `<=`, `>`, `>=` with
/// numbers, `exists()` and `empty()`.
pub(crate) fn matches(w: &str, a: &Map<String, Value>) -> bool {
    matches_at(w, a, None)
}

/// [`matches`] at a time for `now()` (`<`, `<=`, `>`, `>=` of a time against `now()`), and with
/// `@<name>`, a named filter of the module, as a term.
pub(crate) fn matches_at(w: &str, a: &Map<String, Value>, now: Option<DateTime<Utc>>) -> bool {
    if w.is_empty() {
        return true;
    }
    w.split(" and ").all(|c| {
        let c = c.trim().trim_start_matches('(').trim_end_matches(')');
        c.split(" or ").any(|t| {
            let t = t.trim();
            if let Some(name) = t.strip_prefix('@') {
                let (_, fw) = named_filter(name.strip_prefix("massmail:").unwrap_or(name));
                return matches_at(&fw, a, now);
            }
            if let Some((f, rest)) = t.split_once(' ')
                && let Some((op, v)) = rest.trim().split_once(' ')
                && v.trim().starts_with("now(")
            {
                let now = now.expect("a clock for now()");
                let Some(have) = a
                    .get(f)
                    .and_then(Value::as_str)
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Utc))
                else {
                    return false;
                };
                return match op {
                    "<" => have < now,
                    "<=" => have <= now,
                    ">" => have > now,
                    ">=" => have >= now,
                    _ => panic!("{op} with now()"),
                };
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

impl Host for Fake {
    fn get(&self, id: &str) -> Result<Value, String> {
        self.readable(id)?;
        let mut v = self.view(id)?;
        self.count_reads(&v);
        // the kernel shows a reference only when the reader may read the object at its other end
        if let Some(refs) = v.get_mut("references").and_then(Value::as_object_mut) {
            for ends in refs.values_mut() {
                if let Some(a) = ends.as_array_mut() {
                    a.retain(|t| t.as_str().is_none_or(|t| !self.hidden.borrow().contains(t)));
                }
            }
        }
        Ok(without_rooms(v))
    }
    fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
        let found = self.find_as(t, f, false);
        *self.reads.borrow_mut().entry(t.to_string()).or_default() +=
            found["items"].as_array().map_or(0, Vec::len);
        Ok(found)
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        for op in ops.get("ops").unwrap_or(ops).as_array().unwrap() {
            if op["op"] == "create" {
                for t in op["types"].as_object().unwrap().keys() {
                    if self.denied.borrow().contains(&format!("create@{t}")) {
                        return Err(self.fail(error(
                            "rights.denied",
                            "denied",
                            json!({ "art": "create" }),
                        )));
                    }
                }
            }
        }
        self.apply(false, ops)
    }
    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        if let Some(e) = self.system_order_errors.borrow_mut().pop_front() {
            self.k.borrow_mut().orders.push((true, ops.clone()));
            return Err(self.fail(e));
        }
        let race = self.system_order_races.borrow_mut().pop_front();
        if let Some(r) = race {
            self.apply(true, &r)?;
        }
        self.apply(true, ops)
    }
    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        if let Some(e) = self.system_get_errors.borrow().get(id) {
            return Err(e.clone());
        }
        let v = self.view(id)?;
        self.count_reads(&v);
        Ok(without_rooms(v))
    }
    fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
        let found = self.find_as(t, f, true);
        *self.reads.borrow_mut().entry(t.to_string()).or_default() +=
            found["items"].as_array().map_or(0, Vec::len);
        Ok(found)
    }
    fn upload(&self, handle: &str) -> Result<Vec<u8>, String> {
        self.k
            .borrow()
            .uploads
            .get(handle)
            .cloned()
            .ok_or_else(|| error("upload.not_found", "no upload", json!({})))
    }
    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.readable(id)?;
        self.content_as_system(id)
    }
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        if let Some(e) = self.content_errors.borrow().get(id) {
            return Err(e.clone());
        }
        *self
            .content_reads
            .borrow_mut()
            .entry(id.to_string())
            .or_default() += 1;
        self.k
            .borrow()
            .objects
            .get(id)
            .and_then(|o| o.content.clone())
            .map(|c| c.0)
            .ok_or_else(|| error("content.none", "no content", json!({ "id": id })))
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        let at = format!("{id}:{art}");
        Ok(!self.denied.borrow().iter().any(|d| *d == art || *d == at))
    }
    fn may_as_system(&self, id: &str, art: &str) -> Result<bool, String> {
        let at = format!("{id}:{art}");
        if self
            .denied_system
            .borrow()
            .iter()
            .any(|d| *d == art || *d == at)
        {
            return Ok(false);
        }
        // the carrier's rights at tasks hold in the module's room only
        if art.ends_with(&format!("@{TASK_TYPE}")) {
            return Ok(self
                .k
                .borrow()
                .objects
                .get(id)
                .is_some_and(|o| o.room == "r1"));
        }
        Ok(self.k.borrow().objects.contains_key(id))
    }
    fn call(&self, op: &str, params: &Value) -> Result<Value, String> {
        self.calls
            .borrow_mut()
            .push((op.to_string(), params.clone()));
        let effect = self
            .during
            .borrow_mut()
            .get_mut(op)
            .and_then(VecDeque::pop_front);
        if let Some(f) = effect {
            f(self);
        }
        let given = self
            .answers
            .borrow_mut()
            .get_mut(op)
            .and_then(VecDeque::pop_front);
        let out = match given {
            Some(a) => a,
            None => match op {
                "mail:sendRendered" => self.send_rendered(params),
                "mail:cancelCampaign" => self.cancel_campaign(params),
                _ => Err(error(
                    "module.unknown_operation",
                    "no such operation",
                    json!({ "op": op }),
                )),
            },
        };
        out.map_err(|e| self.fail(e))
    }
    fn generator(&self, request: &Value) -> Result<Value, String> {
        self.generator_requests.borrow_mut().push(request.clone());
        let given = self
            .answers
            .borrow_mut()
            .get_mut("generator")
            .and_then(VecDeque::pop_front);
        if let Some(a) = given {
            return a;
        }
        // a change of the kernel meanwhile, as `during_call` for the operation `generator`
        let effect = self
            .during
            .borrow_mut()
            .get_mut("generator")
            .and_then(VecDeque::pop_front);
        if let Some(f) = effect {
            f(self);
        }
        let mut k = self.k.borrow_mut();
        match request["action"].as_str().unwrap_or_default() {
            "create" => {
                k.next += 1;
                let id = format!("gen{}", k.next);
                let mut g = request.clone();
                g["state"] = json!("active");
                g["failures"] = json!(0);
                g["identity"] = json!(self.me());
                k.generators.insert(id.clone(), g);
                Ok(json!({ "id": id }))
            }
            "update" => {
                let id = request["id"].as_str().unwrap_or_default();
                let g = k.generators.get_mut(id).ok_or_else(|| {
                    error("generator.not_found", "no generator", json!({ "id": id }))
                })?;
                for (n, v) in request
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(n, _)| !matches!(n.as_str(), "action" | "id"))
                {
                    g[n] = v.clone();
                }
                // activating clears the failures, as the kernel does
                if request["state"] == "active" {
                    g["failures"] = json!(0);
                }
                Ok(json!({}))
            }
            "remove" => {
                let id = request["id"].as_str().unwrap_or_default();
                k.generators.remove(id).ok_or_else(|| {
                    error("generator.not_found", "no generator", json!({ "id": id }))
                })?;
                Ok(json!({}))
            }
            "list" => Ok(Value::Array(
                k.generators
                    .iter()
                    .map(|(id, g)| json!({ "id": id, "state": g["state"], "failures": g["failures"], "name": g["name"] }))
                    .collect(),
            )),
            other => Err(error(
                "generator.bad_request",
                "unknown action",
                json!({ "action": other }),
            )),
        }
        // as in the kernel, a refused request leaves the order intact: the module may go on
    }
    fn me(&self) -> String {
        self.me.borrow().clone()
    }
    fn is_system(&self) -> Result<bool, String> {
        Ok(*self.me.borrow() == CARRIER)
    }
    fn rooms(&self) -> Result<Value, String> {
        Ok(json!({ "massmail": "r1" }))
    }
    fn now(&self) -> DateTime<Utc> {
        let t = *self.clock.borrow();
        *self.clock.borrow_mut() = t + *self.tick.borrow();
        t
    }
}
