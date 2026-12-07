//! The operations against a small in-memory kernel that applies orders and answers queries.

use std::cell::RefCell;
use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{TimeZone, Utc};
use serde_json::{Map, Value, json};

use crate::*;

const EX: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/club-invitation"
);

fn ex(name: &str) -> Vec<u8> {
    std::fs::read(format!("{EX}/{name}")).unwrap()
}

#[derive(Clone, Default)]
struct Obj {
    room: String,
    parts: BTreeMap<String, Map<String, Value>>,
    refs: BTreeMap<String, Vec<String>>,
    content: Option<(Vec<u8>, String)>,
    version: i64,
}

#[derive(Default)]
struct Kernel {
    objects: BTreeMap<String, Obj>,
    uploads: BTreeMap<String, Vec<u8>>,
    next: u64,
    orders: Vec<(bool, Value)>,
}

/// The fake kernel; `may` answers from `denied` (arts refused), `me` is the caller.
struct Fake {
    k: RefCell<Kernel>,
    me: RefCell<String>,
    denied: RefCell<Vec<String>>,
}

fn end_of(reference: &str) -> (&str, String) {
    // "massmail:Delivery.mailing": the end `mailing` at the object `from`; the other side gets
    // the reference name, enough for these tests
    let (_, end) = reference.rsplit_once('.').unwrap();
    (end, reference.to_string())
}

impl Fake {
    fn new() -> Self {
        let f = Fake {
            k: RefCell::new(Kernel::default()),
            me: RefCell::new("acct-author".into()),
            denied: RefCell::new(vec![]),
        };
        for (acct, t) in [
            ("acct-author", "base:PersonAccount"),
            ("acct-other", "base:PersonAccount"),
            ("acct-drone", "base:DroneAccount"),
        ] {
            f.put(acct, "root", t, json!({}));
        }
        f.put("mb1", "r-mail", "mail:Mailbox", json!({ "name": "Verein", "server": "imap.example.org", "account": "vorstand@example.org" }));
        f.put("lh1", "r1", LETTERHEAD, json!({ "name": "Verein", "html": String::from_utf8(ex("letterhead/layout.html")).unwrap(), "txt": String::from_utf8(ex("letterhead/layout.txt")).unwrap() }));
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

    fn put(&self, id: &str, room: &str, t: &str, attrs: Value) {
        let mut o = Obj {
            room: room.into(),
            version: 1,
            ..Default::default()
        };
        o.parts.insert(t.into(), attrs.as_object().unwrap().clone());
        self.k.borrow_mut().objects.insert(id.into(), o);
    }

    fn upload(&self, bytes: &[u8]) -> String {
        let mut k = self.k.borrow_mut();
        k.next += 1;
        let h = format!("upl_{}", k.next);
        k.uploads.insert(h.clone(), bytes.to_vec());
        h
    }

    fn attrs(&self, id: &str, t: &str) -> Map<String, Value> {
        self.k.borrow().objects[id].parts[t].clone()
    }

    fn of_type(&self, t: &str) -> Vec<String> {
        self.k
            .borrow()
            .objects
            .iter()
            .filter(|(_, o)| o.parts.contains_key(t))
            .map(|(i, _)| i.clone())
            .collect()
    }

    fn deny(&self, art: &str) {
        self.denied.borrow_mut().push(art.into());
    }

    fn view(&self, id: &str) -> Result<Value, String> {
        let k = self.k.borrow();
        let o = k
            .objects
            .get(id)
            .ok_or_else(|| error("object.not_found", "no such object", json!({ "id": id })))?;
        let parts: Vec<Value> = o
            .parts
            .iter()
            .map(|(t, a)| json!({ "type": t, "attributes": a }))
            .collect();
        let mut v = json!({ "id": id, "room": o.room, "parts": parts, "references": o.refs, "_version": o.version });
        if let Some((c, mt)) = &o.content {
            v["content"] = json!({ "size": c.len(), "mediaType": mt });
        }
        Ok(v)
    }

    fn apply(&self, system: bool, ops: &Value) -> Result<Value, String> {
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
        for op in &list {
            match op["op"].as_str().unwrap() {
                "create" => {
                    k.next += 1;
                    let id = format!("o{}", k.next);
                    names.insert(op["ref"].as_str().unwrap().into(), id.clone());
                    let mut o = Obj {
                        room: op["room"].as_str().unwrap().into(),
                        version: 1,
                        ..Default::default()
                    };
                    for (t, a) in op["types"].as_object().unwrap() {
                        o.parts.insert(t.clone(), a.as_object().unwrap().clone());
                    }
                    k.objects.insert(id, o);
                }
                "update" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    o.version += 1;
                    for (t, a) in op["types"].as_object().unwrap() {
                        let p = o.parts.entry(t.clone()).or_default();
                        for (n, v) in a.as_object().unwrap() {
                            if v.is_null() {
                                p.remove(n);
                            } else {
                                p.insert(n.clone(), v.clone());
                            }
                        }
                    }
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
                        .push(from);
                }
                "content" => {
                    let id = resolve(&names, op["id"].as_str().unwrap());
                    let bytes = k
                        .uploads
                        .remove(op["upload"].as_str().unwrap())
                        .ok_or("upload gone")?;
                    let o = k.objects.get_mut(&id).ok_or("no object")?;
                    o.content = Some((bytes, op["mediaType"].as_str().unwrap().into()));
                    o.version += 1;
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

    fn find(&self, t: &str, filter: &Value) -> Value {
        let w = filter["where"].as_str().unwrap_or("");
        let limit = filter["limit"].as_u64().unwrap_or(50) as usize;
        let after = filter["after"].as_str();
        let k = self.k.borrow();
        let hits: Vec<Value> = k
            .objects
            .iter()
            .filter(|(id, o)| {
                o.parts.get(t).is_some_and(|a| matches(w, a))
                    && after.is_none_or(|x| id.as_str() > x)
            })
            .take(limit)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>()
            .into_iter()
            .map(|id| {
                let o = &k.objects[&id];
                let parts: Vec<Value> = o
                    .parts
                    .iter()
                    .map(|(t, a)| json!({ "type": t, "attributes": a }))
                    .collect();
                let mut v =
                    json!({ "id": id, "room": o.room, "parts": parts, "references": o.refs });
                if let Some((_, mt)) = &o.content {
                    v["content"] = json!({ "mediaType": mt });
                }
                v
            })
            .collect();
        let next = if hits.len() == limit {
            hits.last().and_then(|v| v["id"].as_str()).map(String::from)
        } else {
            None
        };
        json!({ "items": hits, "next": next })
    }
}

/// `a = 'x' and (b = 'y' or b = 'z') and n = 3`, as the operations write them.
fn matches(w: &str, a: &Map<String, Value>) -> bool {
    if w.is_empty() {
        return true;
    }
    w.split(" and ").all(|c| {
        let c = c.trim().trim_start_matches('(').trim_end_matches(')');
        c.split(" or ").any(|t| {
            let (f, v) = t.split_once(" = ").unwrap();
            let have = a.get(f.trim());
            match v
                .trim()
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
            {
                Some(s) => have.and_then(Value::as_str) == Some(s),
                None => have.and_then(Value::as_u64) == v.trim().parse().ok(),
            }
        })
    })
}

impl Host for Fake {
    fn get(&self, id: &str) -> Result<Value, String> {
        self.view(id)
    }
    fn query(&self, t: &str, f: &Value) -> Result<Value, String> {
        Ok(self.find(t, f))
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        for op in ops.get("ops").unwrap_or(ops).as_array().unwrap() {
            if op["op"] == "create" {
                for t in op["types"].as_object().unwrap().keys() {
                    if self.denied.borrow().contains(&format!("create@{t}")) {
                        return Err(error("rights.denied", "denied", json!({ "art": "create" })));
                    }
                }
            }
        }
        self.apply(false, ops)
    }
    fn order_as_system(&self, ops: &Value) -> Result<Value, String> {
        self.apply(true, ops)
    }
    fn get_as_system(&self, id: &str) -> Result<Value, String> {
        self.view(id)
    }
    fn query_as_system(&self, t: &str, f: &Value) -> Result<Value, String> {
        Ok(self.find(t, f))
    }
    fn upload(&self, handle: &str) -> Result<Vec<u8>, String> {
        self.k
            .borrow()
            .uploads
            .get(handle)
            .cloned()
            .ok_or_else(|| error("upload.not_found", "no upload", json!({})))
    }
    fn put_upload_as_system(&self, data: &[u8]) -> Result<String, String> {
        Ok(Fake::upload(self, data))
    }
    fn content(&self, id: &str) -> Result<Vec<u8>, String> {
        self.k
            .borrow()
            .objects
            .get(id)
            .and_then(|o| o.content.clone())
            .map(|c| c.0)
            .ok_or_else(|| error("content.none", "no content", json!({ "id": id })))
    }
    fn content_as_system(&self, id: &str) -> Result<Vec<u8>, String> {
        self.content(id)
    }
    fn may(&self, _id: &str, art: &str) -> Result<bool, String> {
        Ok(!self.denied.borrow().iter().any(|d| d == art))
    }
    fn me(&self) -> String {
        self.me.borrow().clone()
    }
    fn is_system(&self) -> Result<bool, String> {
        Ok(*self.me.borrow() == "massmail:system")
    }
    fn rooms(&self) -> Result<Value, String> {
        Ok(json!({ "massmail": "r1" }))
    }
    fn now(&self) -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 4, 12, 0, 0).unwrap()
    }
}

fn err_id(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["error_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn mailing_params() -> Value {
    json!({
        "name": "Jahrestreffen", "mailbox": "mb1", "letterhead": "lh1", "fromName": "Example Club",
        "subject": "Einladung für {{ vorname }}", "body": String::from_utf8(ex("message.md")).unwrap(),
        "toColumns": ["to"], "ccColumns": ["cc"], "sesConfigurationSet": "massmail",
    })
}

/// A mailing with the example list loaded.
fn loaded(h: &Fake) -> String {
    let m = create_mailing(h, &mailing_params()).unwrap();
    let id = m["mailing"].as_str().unwrap().to_string();
    let up = h.upload(&ex("recipients.csv"));
    let r = load_recipients(
        h,
        &json!({ "id": id, "upload": up, "filename": "recipients.csv" }),
    )
    .unwrap();
    assert_eq!(r["rows"], 2, "{r}");
    id
}

fn deliveries(h: &Fake) -> Vec<String> {
    h.of_type(DELIVERY)
}

#[test]
fn create_checks_template_and_returns_fields() {
    let h = Fake::new();
    let m = create_mailing(&h, &mailing_params()).unwrap();
    let fields: Vec<String> = serde_json::from_value(m["fields"].clone()).unwrap();
    assert!(
        fields.contains(&"vorname".to_string()) && fields.contains(&"datum".to_string()),
        "{fields:?}"
    );
    let id = m["mailing"].as_str().unwrap();
    let a = h.attrs(id, MAILING);
    assert_eq!(a["status"], "draft");
    assert_eq!(a["createdBy"], "acct-author");
    let v = h.view(id).unwrap();
    assert_eq!(v["room"], "r1");
    assert_eq!(v["references"]["mailbox"][0], "mb1");
    assert_eq!(v["references"]["letterhead"][0], "lh1");
}

#[test]
fn create_refuses_bad_template_and_missing_sender() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["body"] = json!("Hallo {{ vorname ");
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.bad_template"
    );
    let mut p = mailing_params();
    p["mailbox"] = json!("nope");
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.no_sender"
    );
    let mut p = mailing_params();
    p.as_object_mut().unwrap().remove("toColumns");
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.bad_params"
    );
    let mut p = mailing_params();
    p["maxMailSizeKb"] = json!(40961);
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.bad_params"
    );
    let mut p = mailing_params();
    p["fourEyes"] = json!("yes");
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.bad_params"
    );
}

#[test]
fn load_stores_one_delivery_per_row() {
    let h = Fake::new();
    let id = loaded(&h);
    let ds = deliveries(&h);
    assert_eq!(ds.len(), 2);
    let a = h.attrs(&ds[1], DELIVERY);
    assert_eq!(a["status"], "pending");
    assert_eq!(a["mailingId"], json!(id));
    assert_eq!(
        a["rcpt"],
        json!(["bob@example.org", "carla@example.org", "dora@example.org"])
    );
    let values: Value = serde_json::from_str(a["values"].as_str().unwrap()).unwrap();
    assert_eq!(values["nachname"], "<b>Meier</b>");
    let m = h.attrs(&id, MAILING);
    assert_eq!(m["rows"], 2);
    assert_eq!(m["listSha256"], json!(sha256_hex(&ex("recipients.csv"))));
    assert!(h.k.borrow().objects[&id].content.is_some());
    // the deliveries are the carrier's writes, the list the caller's
    {
        let k = h.k.borrow();
        assert!(
            k.orders
                .iter()
                .any(|(sys, o)| *sys && o.to_string().contains(DELIVERY))
        );
        assert!(
            k.orders
                .iter()
                .any(|(sys, o)| !*sys && o.to_string().contains("\"content\""))
        );
    }
    // a second list is refused
    let up = h.upload(&ex("recipients.csv"));
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
}

#[test]
fn load_refuses_missing_columns_bad_rows_and_strangers() {
    let h = Fake::new();
    let id = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(b"to;vorname\nanna@example.org;Anna\n");
    let e = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.missing_columns");
    assert!(e.contains("datum") && e.contains("cc"), "{e}");
    let up = h.upload(b"to;cc;vorname;nachname;funktion;datum\nnot an address;;A;B;;1\n");
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.bad_rows"
    );
    let up = h.upload(b"to;cc;vorname;nachname;funktion;datum\n");
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.no_rows"
    );
    h.deny("write@massmail:Mailing");
    let up = h.upload(&ex("recipients.csv"));
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "rights.denied"
    );
    assert!(deliveries(&h).is_empty());
}

#[test]
fn skip_column_leaves_rows_out() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["skipColumn"] = json!("senden");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(b"to;cc;vorname;nachname;funktion;datum;senden\na@example.org;;A;B;;1;ja\nb@example.org;;B;C;;1;nein\n");
    let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(
        (r["rows"].as_u64(), r["skipped"].as_u64()),
        (Some(1), Some(1))
    );
}

#[test]
fn preview_renders_the_first_row_and_stores_nothing() {
    let h = Fake::new();
    let id = loaded(&h);
    let before = h.k.borrow().orders.len();
    let p = preview(&h, &json!({ "id": id })).unwrap();
    assert_eq!(h.k.borrow().orders.len(), before);
    assert_eq!(p["subject"], "Einladung für Anna_Maria");
    let html = p["html"].as_str().unwrap();
    assert!(html.contains("cid:") && html.contains("style=\""), "{html}");
    assert!(
        html.contains("\\*Stern\\*") || html.contains("*Stern*"),
        "{html}"
    );
    let eml = String::from_utf8(B64.decode(p["eml"].as_str().unwrap()).unwrap()).unwrap();
    assert!(eml.contains("X-SES-CONFIGURATION-SET: massmail"), "{eml}");
    assert!(eml.contains("massmail-delivery=preview"));
    assert!(
        eml.contains("From: \"Example Club\" <vorstand@example.org>")
            || eml.contains("From: Example Club <vorstand@example.org>"),
        "{eml}"
    );
    let p2 = preview(&h, &json!({ "id": id, "line": 3 })).unwrap();
    assert_eq!(
        p2["rcpt"],
        json!(["bob@example.org", "carla@example.org", "dora@example.org"])
    );
    assert!(
        p2["html"]
            .as_str()
            .unwrap()
            .contains("&lt;b&gt;Meier&lt;/b&gt;")
    );
    let own = preview(&h, &json!({ "id": id, "row": { "to": "x@example.org", "cc": "", "vorname": "X", "nachname": "Y", "funktion": "", "datum": "1" } })).unwrap();
    assert_eq!(own["subject"], "Einladung für X");
    assert_eq!(
        err_id(&preview(&h, &json!({ "id": id, "line": 99 })).unwrap_err()),
        "massmail.no_line"
    );
}

#[test]
fn render_batch_builds_in_portions_with_stable_ids() {
    let h = Fake::new();
    let id = loaded(&h);
    let r = render_batch(&h, &json!({ "id": id, "limit": 1 })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(1), Some(1)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "rendering");
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(1), Some(0)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    for d in deliveries(&h) {
        let a = h.attrs(&d, DELIVERY);
        assert_eq!(a["status"], "rendered");
        let mid = a["messageId"].as_str().unwrap();
        assert!(
            mid.starts_with("massmail.") && mid.ends_with("@example.org"),
            "{mid}"
        );
        let eml = String::from_utf8(h.content(&d).unwrap()).unwrap();
        assert!(eml.contains(&format!("massmail-delivery={d}")), "{eml}");
        assert!(eml.contains(&format!("massmail-mailing={id}")));
        assert!(!eml.contains("Bcc:"));
    }
    // nothing pending: a further batch builds nothing
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["rendered"], 0);
}

#[test]
fn render_failure_is_recorded_per_row_and_blocks_approval() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(b"to;cc;vorname;nachname;funktion;datum;datei\na@example.org;;A;B;;1;\nb@example.org;;B;C;;1;fehlt.pdf\n");
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["failed"].as_u64()),
        (Some(1), Some(1)),
        "{r}"
    );
    let failed: Vec<_> = deliveries(&h)
        .into_iter()
        .filter(|d| h.attrs(d, DELIVERY)["status"] == "renderFailed")
        .collect();
    assert!(
        h.attrs(&failed[0], DELIVERY)["renderError"]
            .as_str()
            .unwrap()
            .contains("fehlt.pdf")
    );
    let e = approve(&h, &json!({ "id": id, "count": 1 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.render_failed_rows");
}

#[test]
fn row_attachment_from_a_file_asset() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    h.put(
        "f1",
        "r1",
        ASSET,
        json!({ "ownerId": id, "name": "anna.pdf", "role": "file" }),
    );
    {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut("f1").unwrap();
        o.content = Some((b"%PDF-1.4 test".to_vec(), "application/pdf".into()));
        o.refs.insert("mailing".into(), vec![id.clone()]);
    }
    // an asset that names the mailing without being linked to it does not count
    h.put(
        "f2",
        "r1",
        ASSET,
        json!({ "ownerId": id, "name": "anna.pdf", "role": "file" }),
    );
    h.k.borrow_mut().objects.get_mut("f2").unwrap().content =
        Some((b"evil".to_vec(), "application/pdf".into()));
    let up =
        h.upload(b"to;cc;vorname;nachname;funktion;datum;datei\na@example.org;;A;B;;1;anna.pdf\n");
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    render_batch(&h, &json!({ "id": id })).unwrap();
    let d = &deliveries(&h)[0];
    let eml = String::from_utf8(h.content(d).unwrap()).unwrap();
    assert!(
        eml.contains("filename=\"anna.pdf\"") || eml.contains("filename=anna.pdf"),
        "{eml}"
    );
    assert!(eml.contains("application/pdf"));
    assert!(
        eml.contains("%PDF-1.4 test") && !eml.contains("evil"),
        "{eml}"
    );
}

fn rendered(h: &Fake) -> String {
    let id = loaded(h);
    render_batch(h, &json!({ "id": id })).unwrap();
    id
}

#[test]
fn approve_needs_the_right_count_and_queues() {
    let h = Fake::new();
    let id = rendered(&h);
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id })).unwrap_err()),
        "massmail.bad_params"
    );
    let e = approve(&h, &json!({ "id": id, "count": 3 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.count_mismatch");
    let r = approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(
        (
            r["approved"].as_u64(),
            r["queued"].as_u64(),
            r["left"].as_u64()
        ),
        (Some(2), Some(2), Some(0)),
        "{r}"
    );
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["status"].as_str(), m["approvedBy"].as_str()),
        (Some("approved"), Some("acct-author"))
    );
    assert_eq!(h.of_type(APPROVAL).len(), 1);
    assert!(
        deliveries(&h)
            .iter()
            .all(|d| h.attrs(d, DELIVERY)["status"] == "queued")
    );
    // approving again only queues what is left
    let r = approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(r["queued"], 0);
}

#[test]
fn approve_refuses_unbuilt_changed_and_four_eyes() {
    let h = Fake::new();
    let id = loaded(&h);
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.render_failed_rows"
    );
    render_batch(&h, &json!({ "id": id })).unwrap();
    // a change after building: the subject
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .insert("subject".into(), json!("Neu"));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    // building again starts over and matches
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["restarted"].as_bool()),
        (Some(2), Some(true)),
        "{r}"
    );
    // a changed asset of the letterhead counts as well
    h.k.borrow_mut().objects.get_mut("as1").unwrap().content =
        Some((b"p { color: red }".to_vec(), "text/css".into()));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    render_batch(&h, &json!({ "id": id })).unwrap();
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .insert("fourEyes".into(), json!(true));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.four_eyes"
    );
    // someone else without the right to approve: the kernel refuses the approval object
    *h.me.borrow_mut() = "acct-other".into();
    h.deny("create@massmail:Approval");
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "rights.denied"
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    h.denied.borrow_mut().clear();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["approvedBy"], "acct-other");
}

#[test]
fn only_persons_approve() {
    let h = Fake::new();
    let id = rendered(&h);
    *h.me.borrow_mut() = "acct-drone".into();
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.human_required"
    );
    *h.me.borrow_mut() = "acct-other".into();
    h.deny("create@massmail:Approval");
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "rights.denied"
    );
    assert!(h.of_type(APPROVAL).is_empty());
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
}

#[test]
fn a_status_written_past_the_module_queues_nothing() {
    // approved by writing the status (the hook refuses that in the kernel; here
    // the state is forced into the fake kernel to show that approve does not trust it)
    let h = Fake::new();
    let id = rendered(&h);
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .insert("status".into(), json!("approved"));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.not_approved"
    );
    assert!(
        deliveries(&h)
            .iter()
            .all(|d| h.attrs(d, DELIVERY)["status"] == "rendered")
    );
}

fn hook(h: &Fake, on: &str, id: &str, values: Value) -> Result<Value, String> {
    check_mailing(
        h,
        &json!({ "phase": "before", "on": on, "type": MAILING, "id": id, "op": { "op": on, "id": id, "types": { MAILING: values } } }),
    )
}

#[test]
fn the_hook_keeps_the_state_of_a_mailing() {
    let h = Fake::new();
    let id = rendered(&h);
    // the author: template yes, state no
    hook(&h, "update", &id, json!({ "subject": "Neu" })).unwrap();
    for k in [
        "status",
        "createdBy",
        "renderedHash",
        "approvedBy",
        "approvedAt",
        "dispatcher",
        "rows",
        "listSha256",
    ] {
        let e = hook(&h, "update", &id, json!({ k: "x" })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.mailing_fixed", "{k}");
    }
    // fourEyes: on yes, off no
    hook(&h, "update", &id, json!({ "fourEyes": true })).unwrap();
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .insert("fourEyes".into(), json!(true));
    assert_eq!(
        err_id(&hook(&h, "update", &id, json!({ "fourEyes": false })).unwrap_err()),
        "massmail.mailing_fixed"
    );
    assert_eq!(
        err_id(&hook(&h, "update", &id, json!({ "fourEyes": null })).unwrap_err()),
        "massmail.mailing_fixed"
    );
    // create: a draft of the caller's own
    hook(
        &h,
        "create",
        "new",
        json!({ "name": "x", "status": "draft", "createdBy": "acct-author" }),
    )
    .unwrap();
    assert_eq!(
        err_id(&hook(&h, "create", "new", json!({ "status": "approved" })).unwrap_err()),
        "massmail.mailing_fixed"
    );
    assert_eq!(
        err_id(
            &hook(
                &h,
                "create",
                "new",
                json!({ "status": "draft", "createdBy": "acct-other" })
            )
            .unwrap_err()
        ),
        "massmail.mailing_fixed"
    );
    assert_eq!(
        err_id(
            &hook(
                &h,
                "create",
                "new",
                json!({ "status": "draft", "renderedHash": "x" })
            )
            .unwrap_err()
        ),
        "massmail.mailing_fixed"
    );
    // the carrier writes the state
    *h.me.borrow_mut() = "massmail:system".into();
    hook(&h, "update", &id, json!({ "status": "approved" })).unwrap();
    // an approved mailing is fixed, its mailbox too
    *h.me.borrow_mut() = "acct-other".into();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    *h.me.borrow_mut() = "acct-author".into();
    assert_eq!(
        err_id(&hook(&h, "update", &id, json!({ "subject": "Neu" })).unwrap_err()),
        "massmail.mailing_fixed"
    );
    let link = json!({ "phase": "before", "on": "link", "type": MAILING, "id": id, "end": "mailbox", "other": "mb2" });
    assert_eq!(
        err_id(&check_mailing(&h, &link).unwrap_err()),
        "massmail.mailing_fixed"
    );
    // an update of another type of the object is not the hook's business
    check_mailing(&h, &json!({ "phase": "before", "on": "update", "type": MAILING, "id": id, "op": { "op": "update", "id": id, "types": { "base:Tagged": { "tags": ["a"] } } } })).unwrap();
}

#[test]
fn left_counts_what_is_still_to_do() {
    // more deliveries than one call queues
    let h = Fake::new();
    let id = rendered(&h);
    let room = h.view(&id).unwrap()["room"].as_str().unwrap().to_string();
    let fp = h.attrs(&id, MAILING)["renderedHash"].clone();
    for i in 0..(mailing::QUEUE_BATCH + 7) {
        let d = format!("dx{i:04}");
        h.put(&d, &room, DELIVERY, json!({ "mailingId": id, "line": i + 10, "values": "{}", "rcpt": ["x@example.org"], "status": "rendered" }));
    }
    *h.me.borrow_mut() = "acct-other".into();
    let total = (mailing::QUEUE_BATCH + 9) as u64;
    let e = approve(&h, &json!({ "id": id, "count": total }));
    let r = e.unwrap();
    assert_eq!(
        (r["queued"].as_u64(), r["left"].as_u64()),
        (Some(mailing::QUEUE_BATCH as u64), Some(9)),
        "{r}"
    );
    let r = approve(&h, &json!({ "id": id, "count": total })).unwrap();
    assert_eq!(
        (r["queued"].as_u64(), r["left"].as_u64()),
        (Some(9), Some(0)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["renderedHash"], fp);
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["left"].as_u64()),
        (Some(mailing::QUEUE_BATCH as u64), Some(9)),
        "{r}"
    );
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["left"].as_u64()),
        (Some(9), Some(0)),
        "{r}"
    );
}

fn queued(h: &Fake) -> String {
    let id = rendered(h);
    approve(h, &json!({ "id": id, "count": 2 })).unwrap();
    id
}

#[test]
fn send_job_hands_out_the_message() {
    let h = Fake::new();
    let _ = queued(&h);
    let d = &deliveries(&h)[1];
    let j = send_job(&h, &json!({ "id": d })).unwrap();
    assert_eq!(j["mailbox"], "mb1");
    assert_eq!(
        j["rcpt"],
        json!(["bob@example.org", "carla@example.org", "dora@example.org"])
    );
    assert_eq!(
        B64.decode(j["eml"].as_str().unwrap()).unwrap(),
        h.content(d).unwrap()
    );
    assert_eq!(j["messageId"], h.attrs(d, DELIVERY)["messageId"]);
}

#[test]
fn sent_reports_retry_and_final() {
    let h = Fake::new();
    let _ = queued(&h);
    let d = deliveries(&h)[0].clone();
    let r = sent(
        &h,
        &json!({ "id": d, "status": "retry", "error": "421 busy\r\nX" }),
    )
    .unwrap();
    assert_eq!(r["status"], "queued");
    let a = h.attrs(&d, DELIVERY);
    assert_eq!(a["retryAfter"], "2026-12-04T12:01:00Z");
    assert_eq!(a["sendError"], "421 busy  X");
    let r = sent(&h, &json!({ "id": d, "status": "done", "at": "2026-12-04T12:05:00Z", "smtpResponse": "250 Ok 0100abc" })).unwrap();
    assert_eq!(
        (r["status"].as_str(), r["sendAttempts"].as_u64()),
        (Some("sent"), Some(2))
    );
    let a = h.attrs(&d, DELIVERY);
    assert_eq!(a["sentAt"], "2026-12-04T12:05:00Z");
    assert!(a.get("retryAfter").is_none() && a.get("sendError").is_none());
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": d, "status": "sent" })).unwrap_err()),
        "massmail.not_queued"
    );
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": d, "status": "ok" })).unwrap_err()),
        "massmail.bad_params"
    );
    let other = deliveries(&h)[1].clone();
    h.deny("write@massmail:Delivery");
    assert_eq!(
        err_id(&sent(&h, &json!({ "id": other, "status": "sent" })).unwrap_err()),
        "massmail.not_dispatcher"
    );
}

#[test]
fn retry_wait_grows_and_stops() {
    assert_eq!(send::retry_wait(1).num_minutes(), 1);
    assert_eq!(send::retry_wait(3).num_minutes(), 4);
    assert_eq!(send::retry_wait(40).num_minutes(), 360);
}

#[test]
fn cancel_stops_sending() {
    let h = Fake::new();
    let id = queued(&h);
    let d = deliveries(&h)[0].clone();
    sent(&h, &json!({ "id": d, "status": "sent" })).unwrap();
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["cancelled"], 1);
    assert_eq!(h.attrs(&id, MAILING)["status"], "cancelled");
    assert_eq!(h.attrs(&d, DELIVERY)["status"], "sent");
    let other = deliveries(&h)[1].clone();
    assert_eq!(
        err_id(&send_job(&h, &json!({ "id": other })).unwrap_err()),
        "massmail.not_queued"
    );
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (
            p["deliveries"]["sent"].as_u64(),
            p["deliveries"]["cancelled"].as_u64()
        ),
        (Some(1), Some(1)),
        "{p}"
    );
}

#[test]
fn send_job_refuses_when_mailing_was_cancelled_meanwhile() {
    let h = Fake::new();
    let id = queued(&h);
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .insert("status".into(), json!("cancelled"));
    let d = deliveries(&h)[0].clone();
    assert_eq!(
        err_id(&send_job(&h, &json!({ "id": d })).unwrap_err()),
        "massmail.cancelled"
    );
}

#[test]
fn events_set_outcome_once_and_by_rank() {
    let h = Fake::new();
    let _ = queued(&h);
    let d = deliveries(&h)[0].clone();
    let ev = |kind: &str, key: &str, sub: Option<&str>| {
        let mut p = json!({ "delivery": d, "kind": kind, "eventKey": key, "recipients": ["anna@example.org"], "diagnostic": "smtp; 550 5.1.1 user unknown" });
        if let Some(s) = sub {
            p["subType"] = json!(s);
        }
        record_event(&h, &p)
    };
    let r = ev("delivery", "k1", None).unwrap();
    assert_eq!(r["outcome"], "delivered");
    // a transient bounce is recorded but changes nothing
    let r = ev("bounce", "k2", Some("Transient")).unwrap();
    assert_eq!(r["outcome"], "delivered");
    let r = ev("complaint", "k3", None).unwrap();
    assert_eq!(r["outcome"], "complained");
    let r = ev("bounce", "k4", Some("General")).unwrap();
    assert_eq!(r["outcome"], "complained");
    let r = ev("complaint", "k3", None).unwrap();
    assert_eq!(r["duplicate"], true);
    assert_eq!(h.of_type(EVENT).len(), 4);
    let e = h.attrs(&h.of_type(EVENT)[0], EVENT);
    assert_eq!(e["deliveryId"], json!(d));
    assert_eq!(
        err_id(&ev("bogus", "k9", None).unwrap_err()),
        "massmail.bad_params"
    );
    assert_eq!(
        err_id(&ev("bounce", "k'9", None).unwrap_err()),
        "massmail.bad_params"
    );
    assert_eq!(
        err_id(
            &record_event(
                &h,
                &json!({ "delivery": "nope", "kind": "bounce", "eventKey": "k5" })
            )
            .unwrap_err()
        ),
        "massmail.not_a_delivery"
    );
    h.deny("create@massmail:Event");
    assert_eq!(
        err_id(&ev("bounce", "k6", None).unwrap_err()),
        "massmail.not_event_sink"
    );
}

#[test]
fn redirect_sends_test_mails_to_one_address() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["redirectTo"] = json!("test@example.org");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(&ex("recipients.csv"));
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    render_batch(&h, &json!({ "id": id })).unwrap();
    for d in deliveries(&h) {
        let a = h.attrs(&d, DELIVERY);
        assert_eq!(a["rcpt"], json!(["test@example.org"]));
        assert!(a["subject"].as_str().unwrap().starts_with("[TEST to "));
    }
}

#[test]
fn too_large_mails_fail_their_row() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["maxMailSizeKb"] = json!(1);
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(&ex("recipients.csv"));
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["failed"], 2);
    assert!(
        h.attrs(&deliveries(&h)[0], DELIVERY)["renderError"]
            .as_str()
            .unwrap()
            .contains("above the limit")
    );
}

#[test]
fn errors_carry_status_and_hint() {
    let e: Value = serde_json::from_str(&error(
        "massmail.count_mismatch",
        "x",
        json!({ "hint": "h" }),
    ))
    .unwrap();
    assert_eq!(
        (e["status"].as_u64(), e["hint"].as_str()),
        (Some(409), Some("h"))
    );
    assert_eq!(status("massmail.bad_params"), 400);
    assert_eq!(status("massmail.missing_columns"), 422);
}
