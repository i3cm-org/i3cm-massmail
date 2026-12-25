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
//! (per blocker, when an open transaction holds it) and `hidden_settings` (one of the hidden ones
//! is held by a person's own settings; passed on as `hiddenSettings`). `target` is null where the
//! carrier may not read it. Ask first, then delete: a reference made in between is
//! still refused by the kernel at the end of the order, and the step is undone.
//!
//! Since no hook runs in the question, the references this module resolves itself in its hooks
//! (an approval's link to its mailing, unlinked by `onDeleted`) are left out of the answer here.
//!
//! Answers of this module name them the same way, at most [`SHOWN`], with `total` and
//! `moreHidden`; a reference of a clone also carries `clone: true`.

use serde_json::{Value, json};

use crate::*;

/// The end at a clone that points to its source (link `base:clonedFrom`).
pub const CLONED_FROM: &str = "clonedFrom";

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
}

impl Blocked {
    pub fn is_empty(&self) -> bool {
        self.blockers.is_empty() && self.total == 0 && !self.more_hidden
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
        if self.transaction.is_none() {
            self.transaction = other.transaction;
        }
    }

    /// Only the references whose holding object the caller may read; the others count as hidden.
    pub fn for_caller(self, host: &dyn Host) -> Result<Blocked, String> {
        let mut out = Blocked {
            more_hidden: self.more_hidden,
            transaction: self.transaction.clone(),
            hidden_settings: self.hidden_settings,
            ..Blocked::default()
        };
        let mut dropped = 0u64;
        for r in self.blockers {
            let object = r["object"].as_str().unwrap_or_default().to_string();
            if object.is_empty() || !host.may(&object, "read")? {
                out.more_hidden = true;
                dropped += 1;
                continue;
            }
            let mut r = r;
            if r["clone"] == json!(true) {
                // the caller may resolve the origin of a clone it may write
                r["mayUnlink"] = json!(host.may(&object, "write")?);
            }
            out.blockers.push(r);
        }
        out.total = self.total.saturating_sub(dropped);
        Ok(out)
    }

    /// `{blockers, total, moreHidden}`, with `transaction` when the kernel named one.
    pub fn to_value(&self) -> Value {
        let mut v = json!({ "blockers": self.blockers, "total": self.total, "moreHidden": self.more_hidden });
        if let Some(t) = &self.transaction {
            v["transaction"] = t.clone();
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
pub(crate) fn probe_delete(host: &dyn Host, ids: &[String]) -> Result<Blocked, String> {
    let mut out = Blocked::default();
    for page in ids.chunks(PROBE_PAGE) {
        out.add(read(&host.blockers_as_system(page)?));
    }
    Ok(out)
}

/// Whether nothing live from outside points to the object, so that deleting it would pass. A
/// delete the kernel would refuse for another reason answers that error, passed on.
pub(crate) fn unreferenced(host: &dyn Host, id: &str) -> Result<bool, String> {
    Ok(probe_delete(host, &[id.to_string()])?.is_empty())
}

/// The kernel's answer read: `blockers` (each `{object, type, field, target}`), `total`,
/// `more_hidden`, `transaction`. A reference the module resolves in its own hook is left out.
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
        transaction: answer.get("transaction").filter(|t| !t.is_null()).cloned(),
        hidden_settings: answer.get("hidden_settings").and_then(Value::as_bool) == Some(true),
    }
}

/// The error of this module for references in the way: `massmail.referenced` (409) with
/// `blockers`, `total` and `moreHidden`; nothing was deleted.
pub(crate) fn referenced(id: &str, b: &Blocked) -> String {
    let mut p = b.to_value();
    p["id"] = json!(id);
    p["hint"] = json!(
        "resolve these references (unlink them, or delete what holds them), then try again; \
         a clone's origin is unlinked at the clone; an administrator of the tenant sees every reference"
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
    let w = format!("mailingId = '{mailing}'");
    Ok(all_as_system(host, APPROVAL, &w, 100)?
        .unwrap_or_default()
        .iter()
        .filter(|v| v.get("frozen").and_then(Value::as_bool) != Some(true))
        .filter(|v| refs(v, "mailing").iter().any(|x| x == mailing))
        .map(|v| json!({ "op": "unlink", "id": id_of(v), "end": "mailing" }))
        .collect())
}
