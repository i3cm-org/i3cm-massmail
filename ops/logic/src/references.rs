//! What stands in the way of deleting: a live reference from outside.
//!
//! The kernel deletes nothing a live reference from outside the deleted set points to (a
//! required or an optional one alike); it refuses with `object.referenced` at the end of the
//! order, after the hooks. References from frozen objects, from deleted objects and from within
//! what is deleted together do not count. The link a clone keeps to its source (`clonedFrom`) is a
//! reference like any other: an open clone keeps its source; it is resolved at the clone (unlink),
//! never by this module, since it is not a reference of the module.
//!
//! So this module asks before it deletes: a dry run of the deletion as the carrier, which writes
//! nothing and names the references in the way. Everything about the kernel's form of that
//! question and its answer is kept in this file:
//!
//! - the dry run: [`Host::dry_run_as_system`], an order with `dryRun: true`;
//! - the refusal: `object.referenced`, as an error or as the answer of the dry run (`refused`),
//!   with `params.references` (each `{object, field, target}`; `from`, `to` and `blockers` are read
//!   as well), `total` (the visible ones) and `more_hidden` (or `moreHidden`);
//! - the clone's link: a field named [`CLONED_FROM`] (or ending in `.clonedFrom`).
//!
//! Answers of this module name the references as `{object, field, target}`, at most [`SHOWN`],
//! with `total` and `moreHidden`; a reference of a clone also carries `clone: true`.

use serde_json::{Value, json};

use crate::*;

/// The kernel's link from a clone to its source.
pub const CLONED_FROM: &str = "base:clonedFrom";

/// References named at most in an answer (as many as the kernel names).
pub const SHOWN: usize = 100;

/// Objects deleted per dry run.
pub const PROBE_PAGE: usize = 500;

/// The references in the way of a deletion; empty when there are none.
#[derive(Debug, Default, Clone)]
pub(crate) struct Blocked {
    pub references: Vec<Value>,
    pub total: u64,
    pub more_hidden: bool,
}

impl Blocked {
    pub fn is_empty(&self) -> bool {
        self.references.is_empty() && self.total == 0 && !self.more_hidden
    }

    fn add(&mut self, other: Blocked) {
        for r in other.references {
            if self.references.len() < SHOWN && !self.references.contains(&r) {
                self.references.push(r);
            }
        }
        self.total += other.total;
        self.more_hidden |= other.more_hidden;
    }

    /// Only the references whose holding object the caller may read; the others count as hidden.
    pub fn for_caller(self, host: &dyn Host) -> Result<Blocked, String> {
        let mut out = Blocked {
            more_hidden: self.more_hidden,
            ..Blocked::default()
        };
        let mut dropped = 0u64;
        for r in self.references {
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
            out.references.push(r);
        }
        out.total = self.total.saturating_sub(dropped);
        Ok(out)
    }

    /// `{references, total, moreHidden}`.
    pub fn to_value(&self) -> Value {
        json!({ "references": self.references, "total": self.total, "moreHidden": self.more_hidden })
    }
}

/// Whether a field names the link of a clone to its source.
pub fn is_clone_field(field: &str) -> bool {
    field == CLONED_FROM || field == "clonedFrom" || field.ends_with(".clonedFrom")
}

/// The references in the way of an order, by a dry run of it as the carrier (it writes nothing).
pub(crate) fn probe_order(host: &dyn Host, ops: &[Value]) -> Result<Blocked, String> {
    refusal(host.dry_run_as_system(&Value::Array(ops.to_vec())))
}

/// The references in the way of deleting `ids` together, in dry runs of [`PROBE_PAGE`] objects
/// each (what is deleted in one page does not hold what is deleted in another: mails, rows and
/// their mailing do not point to each other).
pub(crate) fn probe_delete(host: &dyn Host, ids: &[String]) -> Result<Blocked, String> {
    let mut out = Blocked::default();
    for page in ids.chunks(PROBE_PAGE) {
        let ops: Vec<Value> = page
            .iter()
            .map(|id| json!({ "op": "delete", "id": id }))
            .collect();
        out.add(probe_order(host, &ops)?);
    }
    Ok(out)
}

/// Whether nothing live from outside points to the object, so that deleting it would pass.
pub(crate) fn unreferenced(host: &dyn Host, id: &str) -> Result<bool, String> {
    Ok(probe_delete(host, &[id.to_string()])?.is_empty())
}

/// The answer of a dry run read: no refusal, `object.referenced` (as an error or as `refused` in
/// the answer) as the references it names, any other error passed on.
pub(crate) fn refusal(answer: Result<Value, String>) -> Result<Blocked, String> {
    let e = match answer {
        Ok(v) => match v.get("refused").or_else(|| v.get("error")) {
            Some(e) if e.is_object() => e.clone(),
            _ => return Ok(Blocked::default()),
        },
        Err(s) => match serde_json::from_str::<Value>(&s) {
            Ok(e) if e["error_id"] == json!("object.referenced") => e,
            _ => return Err(s),
        },
    };
    if e["error_id"] != json!("object.referenced") {
        return Err(e.to_string());
    }
    let p = &e["params"];
    let list = p
        .get("references")
        .or_else(|| p.get("blockers"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let references: Vec<Value> = list
        .iter()
        .take(SHOWN)
        .map(|r| {
            let s = |a: &str, b: &str| {
                r.get(a)
                    .or_else(|| r.get(b))
                    .and_then(Value::as_str)
                    .map(String::from)
            };
            let field = s("field", "end").unwrap_or_default();
            let mut out = json!({ "object": s("object", "from"), "field": field, "target": s("target", "to") });
            if is_clone_field(&field) {
                out["clone"] = json!(true);
            }
            out
        })
        .collect();
    let total = p
        .get("total")
        .and_then(Value::as_u64)
        .unwrap_or(list.len() as u64);
    let more_hidden = p
        .get("more_hidden")
        .or_else(|| p.get("moreHidden"))
        .and_then(Value::as_bool)
        == Some(true);
    Ok(Blocked {
        references,
        total,
        // a refusal that names no reference still refuses: all of them are hidden
        more_hidden: more_hidden || (list.is_empty() && total == 0),
    })
}

/// The error of this module for references in the way: `massmail.referenced` (409) with the
/// references, `total` and `moreHidden`; nothing was deleted.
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
