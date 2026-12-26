//! What stands in the way of deleting: a live reference from outside.
//!
//! The kernel deletes nothing a live reference from outside the deleted set points to (a
//! required or an optional one alike); it refuses with `object.referenced` at the end of the
//! order, over the whole order (calls into other modules included), after the hooks, and the whole
//! order is undone. References from frozen objects, from deleted objects and from within what is
//! deleted together do not count. The link a clone keeps to its source (`base:clonedFrom`, end
//! `clonedFrom` at the clone) is a reference like any other: an open clone keeps its source; it is
//! resolved at the clone (unlink), never by this module, since it is not a reference of the module.
//!
//! So this module asks before it deletes, as the carrier: [`Host::blockers_as_system`] answers for
//! a set of objects as if they were deleted now (with the carrier's rights, read only, no hooks):
//! `{blockers: [{object, type, field, target}], total, more_hidden}`, perhaps with `transaction`
//! (per blocker, when an open transaction holds it), `hidden_settings` (one of the hidden ones
//! is held by a person's own settings; passed on as `hiddenSettings`) and `total_capped` (`total`
//! is a lower bound: in the way whatever is subtracted; to the caller it shows as `moreHidden`,
//! since more are counted than named). An id the carrier cannot read, or one deleted
//! before this order, answers `object.not_found` with its `id`: it is taken as gone, left out of
//! the question and of the delete. A refusal that would name something the carrier cannot read
//! answers `blockers.unavailable`: taken as references that are all hidden. Ask first, then
//! delete: a reference made in between is still refused by the kernel at the end of the order,
//! and the step is undone.
//!
//! Since no hook runs in the question, the references this module resolves itself in its hooks
//! (an approval's link to its mailing, unlinked by `onDeleted`) are left out of the answer here.
//!
//! Answers of this module name them the same way, at most [`SHOWN`], with `total` and
//! `moreHidden`; a reference of a clone also carries `clone: true` and `mayUnlink` (whether the
//! caller may write the clone, on one of its types, which ending the link needs). The carrier's
//! answer decides whether anything is in the way; when something is, the same question is asked
//! once more in the caller's identity ([`Host::blockers`]) to name what the caller reads (the
//! carrier does not read everything a person reads: a task of the person in a room of another
//! module, say), together with the carrier's names the caller may read.

use serde_json::{Value, json};

use crate::*;

/// The end at a clone that points to its source (link `base:clonedFrom`).
pub const CLONED_FROM: &str = "clonedFrom";

/// Open approvals of one mailing the module unlinks at most.
pub const OWN_MAX: usize = 10_000;

/// References named at most in an answer (as many as the kernel names).
pub const SHOWN: usize = 100;

/// Objects asked about per question.
pub const PROBE_PAGE: usize = 500;

/// The references in the way of a deletion; empty when there are none.
#[derive(Debug, Default, Clone)]
pub(crate) struct Blocked {
    pub blockers: Vec<Value>,
    pub total: u64,
    pub more_hidden: bool,
    /// The open transaction that holds one, if the kernel names it.
    pub transaction: Option<Value>,
    /// One of the hidden ones is held by a person's own settings (only that person reads them).
    pub hidden_settings: bool,
    /// `total` is a lower bound (the kernel stopped counting).
    pub total_capped: bool,
    /// Ids asked about that are gone already (`object.not_found`): not to be deleted.
    pub gone: Vec<String>,
    /// The module's own references among those named (an approval's link to its mailing).
    own_named: u64,
    /// The ids asked about (without those gone): asked again in the caller's identity to name
    /// what the caller may read.
    asked: Vec<String>,
    /// Only a sample of what would be deleted was asked about (the steps ask about the rest).
    pub sample: bool,
}

impl Blocked {
    pub fn is_empty(&self) -> bool {
        self.blockers.is_empty() && self.total == 0 && !self.more_hidden && !self.total_capped
    }

    fn add(&mut self, other: Blocked) {
        for r in other.blockers {
            if self.blockers.len() < SHOWN && !self.blockers.contains(&r) {
                self.blockers.push(r);
            }
        }
        self.total += other.total;
        self.more_hidden |= other.more_hidden;
        self.hidden_settings |= other.hidden_settings;
        self.total_capped |= other.total_capped;
        self.own_named += other.own_named;
        self.gone.extend(other.gone);
        self.asked.extend(other.asked);
        self.sample |= other.sample;
        if self.transaction.is_none() {
            self.transaction = other.transaction;
        }
    }

    /// Only the references whose holding object the caller may read; the others count as hidden.
    /// The carrier's answer decides whether anything is in the way; what is named comes from the
    /// same question asked again in the caller's identity (only when something is in the way),
    /// since the carrier does not read everything the caller reads (a person's own object in a
    /// room of another module), and from the carrier's names the caller may read. `total` is the
    /// number named then: more of them (beyond those named, or hidden) set `moreHidden`, so that
    /// the caller learns no number of what it cannot see.
    pub fn for_caller(self, host: &dyn Host) -> Result<Blocked, String> {
        if self.is_empty() {
            return Ok(self);
        }
        let mine = ask_as_caller(host, &self.asked)?;
        // the carrier sees everything in the way and names it all: what the caller's question
        // counts as hidden beyond that is the module's own (an approval's link to its mailing the
        // caller does not read), or among the carrier's names, which are checked below
        let carrier_named = !self.more_hidden
            && !self.total_capped
            && self.total <= self.blockers.len() as u64
            && !mine.unasked
            && !self.asked.is_empty();
        let mut out = Blocked {
            more_hidden: (mine.more_hidden && !carrier_named)
                || mine.total_capped
                || self.total_capped
                || mine.total > mine.blockers.len() as u64,
            transaction: None,
            hidden_settings: self.hidden_settings || mine.hidden_settings,
            gone: self.gone.clone(),
            sample: self.sample,
            ..Blocked::default()
        };
        // ids the caller could not ask about: what the carrier counts beyond its names stays
        // hidden
        if mine.unasked || self.asked.is_empty() {
            out.more_hidden |= self.more_hidden || self.total > self.blockers.len() as u64;
        }
        let key = |r: &Value| (r["object"].clone(), r["field"].clone(), r["target"].clone());
        let mut named: Vec<Value> = Vec::new();
        for r in mine.blockers {
            if named.len() < SHOWN && !named.iter().any(|x| key(x) == key(&r)) {
                named.push(r);
            }
        }
        for r in self.blockers {
            if named.iter().any(|x| key(x) == key(&r)) {
                continue;
            }
            let object = r["object"].as_str().unwrap_or_default().to_string();
            if object.is_empty() || !host.may(&object, "read")? {
                out.more_hidden = true;
                continue;
            }
            if named.len() < SHOWN {
                named.push(r);
            } else {
                out.more_hidden = true;
            }
        }
        for mut r in named {
            if out.transaction.is_none()
                && let Some(t) = r.get("transaction").filter(|t| !t.is_null())
            {
                out.transaction = Some(t.clone());
            }
            if r["clone"] == json!(true) {
                let object = r["object"].as_str().unwrap_or_default().to_string();
                r["mayUnlink"] = json!(may_unlink(host, &object)?);
            }
            out.blockers.push(r);
        }
        // in the way all the same (the two questions saw different moments): hidden then
        if out.blockers.is_empty() {
            out.more_hidden = true;
        }
        out.total = out.blockers.len() as u64;
        Ok(out)
    }

    /// The same without any name: what an error written at the mailing may say (it is read by
    /// everyone who reads the mailing). `total` counts nothing then; `moreHidden` is set.
    pub fn unnamed(&self) -> Blocked {
        Blocked {
            more_hidden: true,
            hidden_settings: self.hidden_settings,
            ..Blocked::default()
        }
    }

    /// `{blockers, total, moreHidden}`, with `transaction` when a blocker named one and
    /// `hiddenSettings` when set.
    pub fn to_value(&self) -> Value {
        let mut v = json!({ "blockers": self.blockers, "total": self.total, "moreHidden": self.more_hidden });
        if let Some(t) = &self.transaction {
            v["transaction"] = t.clone();
        }
        if self.sample {
            v["more"] = json!(true);
        }
        if self.hidden_settings {
            v["hiddenSettings"] = json!(true);
        }
        v
    }
}

/// The references in the way of deleting `ids` together, asked in pages of [`PROBE_PAGE`] (what
/// is deleted in one page does not hold what is deleted in another: mails, rows and their mailing
/// do not point to each other).
/// An id the kernel answers `object.not_found` for is gone: left out, the rest asked again (never
/// an empty question, which would answer for the order's own deletes). `blockers.unavailable`
/// counts as references that are all hidden. Any other refusal is passed on.
pub(crate) fn probe_delete(host: &dyn Host, ids: &[String]) -> Result<Blocked, String> {
    let mut out = Blocked::default();
    for page in ids.chunks(PROBE_PAGE) {
        let mut page = page.to_vec();
        while !page.is_empty() {
            let e = match host.blockers_as_system(&page) {
                Ok(a) => {
                    let mut b = read(&a);
                    b.asked = page.clone();
                    out.add(b);
                    break;
                }
                Err(e) => e,
            };
            match error_id_of(&e).as_deref() {
                Some("object.not_found") => {
                    let gone = serde_json::from_str::<Value>(&e).ok().and_then(|v| {
                        v.pointer("/params/id")
                            .and_then(Value::as_str)
                            .map(String::from)
                    });
                    match gone.and_then(|g| page.iter().position(|x| *x == g)) {
                        Some(i) => out.gone.push(page.remove(i)),
                        None => return Err(e),
                    }
                }
                Some("blockers.unavailable") => {
                    out.more_hidden = true;
                    out.asked.extend(page.iter().cloned());
                    break;
                }
                _ => return Err(e),
            }
        }
    }
    Ok(out)
}

/// The answer of [`ask_as_caller`].
#[derive(Default)]
struct Mine {
    blockers: Vec<Value>,
    total: u64,
    more_hidden: bool,
    total_capped: bool,
    hidden_settings: bool,
    /// Some ids could not be asked about (the caller does not read them, or the kernel refused).
    unasked: bool,
}

/// The kernel's `blockers` for `ids` in the caller's identity, page by page: an id the caller
/// cannot read is left out (`unasked`); a refusal counts as hidden.
fn ask_as_caller(host: &dyn Host, ids: &[String]) -> Result<Mine, String> {
    let mut out = Mine::default();
    for page in ids.chunks(PROBE_PAGE) {
        let mut page = page.to_vec();
        while !page.is_empty() {
            let e = match host.blockers(&page) {
                Ok(a) => {
                    let b = read(&a);
                    for r in b.blockers {
                        if out.blockers.len() < SHOWN && !out.blockers.contains(&r) {
                            out.blockers.push(r);
                        }
                    }
                    out.total += b.total;
                    out.more_hidden |= b.more_hidden;
                    out.total_capped |= b.total_capped;
                    out.hidden_settings |= b.hidden_settings;
                    break;
                }
                Err(e) => e,
            };
            let mut unknown = None;
            if error_id_of(&e).as_deref() == Some("object.not_found")
                && let Some(g) = serde_json::from_str::<Value>(&e).ok().and_then(|v| {
                    v.pointer("/params/id")
                        .and_then(Value::as_str)
                        .map(String::from)
                })
            {
                unknown = page.iter().position(|x| *x == g);
            }
            out.unasked = true;
            match unknown {
                Some(i) => {
                    page.remove(i);
                }
                // any other refusal: what this page holds stays hidden
                None => {
                    out.more_hidden = true;
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Whether the caller may end a clone's link to its source: unlinking needs write at the clone,
/// on one of its types (the link is the kernel's, of no type of the clone).
fn may_unlink(host: &dyn Host, clone: &str) -> Result<bool, String> {
    if host.may(clone, "write")? {
        return Ok(true);
    }
    let Ok(v) = host.get(clone) else {
        return Ok(false);
    };
    let types: Vec<String> = v
        .get("parts")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| p.get("type").and_then(Value::as_str).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    for t in types {
        if host.may(clone, &format!("write@{t}"))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// As [`probe_delete`] for a set that holds the mailing `mailing`: every approval of it that is
/// not frozen still links to it until `onDeleted` unlinks it, and is not in the way, also beyond
/// those the kernel names.
pub(crate) fn probe_with_mailing(
    host: &dyn Host,
    ids: &[String],
    mailing: &str,
) -> Result<Blocked, String> {
    let own = own_unlinks(host, mailing)?.len() as u64;
    let mut b = probe_delete(host, ids)?;
    let unnamed = own.saturating_sub(b.own_named);
    b.total = b.total.saturating_sub(unnamed);
    // a lower bound counts the approvals perhaps not at all: still in the way
    if b.total_capped {
        b.total = b.total.max(1);
    }
    Ok(b)
}

/// Whether nothing live from outside points to the object, so that deleting it would pass (an
/// object gone already is not deleted again). A delete the kernel would refuse for another reason
/// answers that error, passed on.
pub(crate) fn unreferenced(host: &dyn Host, id: &str) -> Result<bool, String> {
    let b = probe_delete(host, &[id.to_string()])?;
    Ok(b.is_empty() && b.gone.is_empty())
}

/// The kernel's answer read: `blockers` (each `{object, type, field, target, transaction?}`),
/// `total`, `more_hidden`, `hidden_settings`, `total_capped`. A reference the module resolves in
/// its own hook is left out.
pub(crate) fn read(answer: &Value) -> Blocked {
    let list = answer
        .get("blockers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let own = |r: &Value| r["type"] == json!(APPROVAL) && r["field"] == json!("mailing");
    let skipped = list.iter().filter(|r| own(r)).count() as u64;
    let blockers: Vec<Value> = list
        .iter()
        .filter(|r| !own(r))
        .take(SHOWN)
        .map(|r| {
            let mut out = json!({ "object": r["object"], "type": r["type"], "field": r["field"], "target": r["target"] });
            if r["field"] == json!(CLONED_FROM) {
                out["clone"] = json!(true);
            }
            if let Some(t) = r.get("transaction") {
                out["transaction"] = t.clone();
            }
            out
        })
        .collect();
    let total = answer
        .get("total")
        .and_then(Value::as_u64)
        .unwrap_or(list.len() as u64)
        .saturating_sub(skipped);
    Blocked {
        blockers,
        total,
        more_hidden: answer.get("more_hidden").and_then(Value::as_bool) == Some(true),
        transaction: None,
        hidden_settings: answer.get("hidden_settings").and_then(Value::as_bool) == Some(true),
        total_capped: answer.get("total_capped").and_then(Value::as_bool) == Some(true),
        gone: Vec::new(),
        own_named: skipped,
        asked: Vec::new(),
        sample: false,
    }
}

/// The error of this module for references in the way: `massmail.referenced` (409) with
/// `blockers`, `total` and `moreHidden`; nothing was deleted.
pub(crate) fn referenced(id: &str, b: &Blocked) -> String {
    let mut p = b.to_value();
    p["id"] = json!(id);
    p["hint"] = json!(
        "resolve these references (unlink them, or delete what holds them), then try again; \
         a clone's origin is unlinked at the clone; discard with probe true names those you may \
         read; an administrator of the tenant sees more of \
         them, but not those held by a person's own settings"
    );
    error(
        "massmail.referenced",
        "live references from outside point to what would be deleted",
        p,
    )
}

/// The unlinks of the module's own references to a mailing about to be deleted: an approval that
/// is not frozen keeps the mailing's id as `mailingId` and loses its link, so it stays as a record
/// and does not hold the mailing.
pub(crate) fn own_unlinks(host: &dyn Host, mailing: &str) -> Result<Vec<Value>, String> {
    let w = format!("mailingId = '{mailing}' and _frozen = false");
    let all = all_as_system(host, APPROVAL, &w, OWN_MAX)?.ok_or_else(|| {
        error(
            "massmail.too_many_open",
            "more open approvals of the mailing than the module reads",
            json!({ "type": APPROVAL, "max": OWN_MAX, "id": mailing, "hint": "ask an administrator" }),
        )
    })?;
    Ok(all
        .iter()
        .filter(|v| v.get("frozen").and_then(Value::as_bool) != Some(true))
        .filter(|v| refs(v, "mailing").iter().any(|x| x == mailing))
        .map(|v| json!({ "op": "unlink", "id": id_of(v), "end": "mailing" }))
        .collect())
}
