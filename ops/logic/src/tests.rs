//! The operations against the fake kernel of `crate::fake`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::entry::b64_len;

use crate::fake::*;
use crate::*;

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

const HEADER: &str = "to;cc;vorname;nachname;funktion;datum";

/// A mailing created with `params` and the list `csv` taken in without the short way (its content
/// named larger than 256 KiB), then its rows created by portions of the preparation: loaded
/// completely, not checked yet, the part `massmail:Preparing` still at the mailing. A list with a
/// final error stays in that error state.
fn with_list(h: &Fake, params: &Value, csv: &str) -> String {
    let id = create_mailing(h, params).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    taken_in(h, &id, csv);
    while hangs(h, &id) && crate::prepare::phase(&h.attrs(&id, MAILING)) != "check" {
        step_prepare(h, &json!({ "id": id })).unwrap();
    }
    id
}

/// The list `csv` taken in by `loadRecipients` without the short way: its content named larger
/// than 256 KiB, so that it is not read in the call.
fn taken_in(h: &Fake, id: &str, csv: &str) -> Value {
    h.content_sizes
        .borrow_mut()
        .insert(id.to_string(), crate::prepare::SHORT_LIST + 1);
    let up = h.upload(csv.as_bytes());
    let r = load_recipients(h, &json!({ "id": id, "upload": up }));
    h.content_sizes.borrow_mut().remove(id);
    r.unwrap()
}

/// Whether the part of the preparation hangs at the mailing, not in its error state.
fn hangs(h: &Fake, id: &str) -> bool {
    crate::prepare::preparing(&h.view(id).unwrap()).is_some_and(|p| !crate::prepare::failed(p))
}

/// One portion of the check, as a person does it by hand: `stepPrepare` while the part hangs;
/// else `prepare`, which checks a small list within the call or attaches the part, and then the
/// first portion. The answer carries `left`, the rows still to check (at least 1 while the part
/// hangs), and `restarted` after a portion that set rows back.
fn check(h: &Fake, id: &str) -> Result<Value, String> {
    let mut r = if hangs(h, id) {
        step_prepare(h, &json!({ "id": id }))?
    } else {
        let r = prepare(h, &json!({ "id": id }))?;
        if hangs(h, id) {
            step_prepare(h, &json!({ "id": id }))?
        } else {
            r
        }
    };
    let a = h.attrs(id, MAILING);
    let left = a["rows"]
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(a.get("checkedSeq").and_then(Value::as_u64).unwrap_or(0));
    r["left"] = json!(if hangs(h, id) { left.max(1) } else { left });
    if r.get("reset").is_some() {
        r["restarted"] = json!(true);
    }
    Ok(r)
}

/// The preparation worked through by hand: `stepPrepare` until the part is gone or in its error
/// state.
fn prepared(h: &Fake, id: &str) {
    while hangs(h, id) {
        step_prepare(h, &json!({ "id": id })).unwrap();
    }
}

/// A list of `n` recipients.
fn list_of(n: usize) -> String {
    let mut s = format!("{HEADER}\n");
    for i in 0..n {
        s.push_str(&format!("r{i}@example.org;;R{i};N;;1\n"));
    }
    s
}

/// A mailing with the example list (two rows) loaded, not checked yet.
fn loaded(h: &Fake) -> String {
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    let id = with_list(h, &mailing_params(), &csv);
    assert_eq!(h.attrs(&id, MAILING)["rows"], 2);
    id
}

/// A draft as 0.2.0 left it: the list `csv` loaded completely, not checked, no part of the
/// preparation.
fn older(h: &Fake, params: &Value, csv: &str) -> String {
    let id = with_list(h, params, csv);
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .remove(crate::task::PREPARING);
    id
}

/// A new mailing of `params`, nothing loaded.
fn new_mailing(h: &Fake, params: &Value) -> String {
    create_mailing(h, params).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string()
}

fn deliveries(h: &Fake) -> Vec<String> {
    h.of_type(DELIVERY)
}

fn by_status(h: &Fake, status: &str) -> Vec<String> {
    deliveries(h)
        .into_iter()
        .filter(|d| h.attrs(d, DELIVERY)["status"] == status)
        .collect()
}

/// Put an asset with content, linked to its owner.
#[allow(clippy::too_many_arguments)]
fn asset(
    h: &Fake,
    id: &str,
    owner: &str,
    end: &str,
    name: &str,
    role: &str,
    bytes: &[u8],
    media: &str,
    filename: Option<&str>,
) {
    h.put(
        id,
        "r1",
        ASSET,
        json!({ "ownerId": owner, "name": name, "role": role }),
    );
    let mut k = h.k.borrow_mut();
    let o = k.objects.get_mut(id).unwrap();
    o.content = Some((bytes.to_vec(), media.into()));
    o.filename = filename.map(String::from);
    o.refs.insert(end.into(), vec![owner.into()]);
}

fn set_attr(h: &Fake, id: &str, t: &str, k: &str, v: Value) {
    h.k.borrow_mut()
        .objects
        .get_mut(id)
        .unwrap()
        .parts
        .get_mut(t)
        .unwrap()
        .insert(k.into(), v);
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
    p["fourEyes"] = json!("yes");
    assert_eq!(
        err_id(&create_mailing(&h, &p).unwrap_err()),
        "massmail.bad_params"
    );
}

#[test]
fn create_takes_no_on_behalf_of_and_at_most_2048_kib() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["onBehalfOf"] = json!("chair@example.org");
    let e = create_mailing(&h, &p).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_params");
    assert!(e.contains("onBehalfOf"), "{e}");
    for (kb, ok) in [(0, false), (1, true), (2048, true), (2049, false)] {
        let mut p = mailing_params();
        p["maxMailSizeKb"] = json!(kb);
        assert_eq!(create_mailing(&h, &p).is_ok(), ok, "{kb}");
    }
}

#[test]
fn create_takes_the_sender_address_as_mail_does() {
    let h = Fake::new();
    // the first value that is set: sendFrom, then smtpAccount, then account; it must be an address
    set_attr(
        &h,
        "mb1",
        "mail:Mailbox",
        "smtpAccount",
        json!("smtp-login"),
    );
    assert_eq!(
        err_id(&create_mailing(&h, &mailing_params()).unwrap_err()),
        "massmail.no_sender"
    );
    set_attr(
        &h,
        "mb1",
        "mail:Mailbox",
        "sendFrom",
        json!("news@example.org"),
    );
    create_mailing(&h, &mailing_params()).unwrap();
}

// A small list takes the short way: its rows are created and checked within the call.
#[test]
fn load_stores_one_row_per_recipient() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(&ex("recipients.csv"));
    let r = load_recipients(
        &h,
        &json!({ "id": id, "upload": up, "filename": "recipients.csv" }),
    )
    .unwrap();
    assert_eq!(r["mailing"], json!(id));
    assert_eq!(r["prepare"]["state"], "none", "{r}");
    let ds = deliveries(&h);
    assert_eq!(ds.len(), 2);
    let a = h.attrs(&ds[1], DELIVERY);
    assert_eq!(a["status"], "rendered");
    assert_eq!(a["mailingId"], json!(id));
    assert!(a.get("rcpt").is_none());
    let values: Value = serde_json::from_str(a["values"].as_str().unwrap()).unwrap();
    assert_eq!(values["nachname"], "<b>Meier</b>");
    // seq in the order of the list
    let seqs: Vec<(u64, u64)> = ds
        .iter()
        .map(|d| {
            (
                h.attrs(d, DELIVERY)["line"].as_u64().unwrap(),
                h.attrs(d, DELIVERY)["seq"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(seqs, vec![(2, 1), (3, 2)]);
    let m = h.attrs(&id, MAILING);
    assert_eq!(m["rows"], 2);
    assert_eq!(m["listSha256"], json!(sha256_hex(&ex("recipients.csv"))));
    assert!(h.k.borrow().objects[&id].content.is_some());
    // the rows are the carrier's writes, the list the caller's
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

// A list with errors is taken in: the error is a state of the part, not a refusal.
#[test]
fn load_keeps_missing_columns_bad_rows_and_refuses_strangers() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(b"to;vorname\nanna@example.org;Anna\n");
    let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(r["prepare"]["state"], "failed", "{r}");
    assert_eq!(
        r["prepare"]["error"]["error_id"],
        "massmail.missing_columns"
    );
    let d = r["prepare"]["error"]["description"].as_str().unwrap();
    assert!(d.contains("datum") && d.contains("cc"), "{d}");
    for bad in ["not an address", "Ann <a@b@example.org>", "a b@example.org"] {
        let up = h.upload(format!("{HEADER}\n{bad};;A;B;;1\n").as_bytes());
        let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
        assert_eq!(
            r["prepare"]["error"]["error_id"], "massmail.bad_rows",
            "{bad}"
        );
        assert!(!r.to_string().contains(bad), "{r}");
    }
    let up = h.upload(format!("{HEADER}\n").as_bytes());
    let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(r["prepare"]["error"]["error_id"], "massmail.no_rows");
    h.deny("write@massmail:Mailing");
    let up = h.upload(&ex("recipients.csv"));
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "rights.denied"
    );
    assert!(deliveries(&h).is_empty());
}

#[test]
fn load_takes_named_addresses_and_several_per_cell() {
    let h = Fake::new();
    let id = with_list(
        &h,
        &mailing_params(),
        &format!("{HEADER}\nAnn <ann@example.org>;\"c1@example.org, c2@example.org\";A;B;;1\n"),
    );
    check(&h, &id).unwrap();
    let p = preview(&h, &json!({ "id": id })).unwrap();
    assert_eq!(p["to"], json!(["ann@example.org"]));
    assert_eq!(p["cc"], json!(["c1@example.org", "c2@example.org"]));
}

#[test]
fn skip_column_leaves_rows_out() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["skipColumn"] = json!("senden");
    let id = new_mailing(&h, &p);
    let up = h.upload(
        format!("{HEADER};senden\na@example.org;;A;B;;1;ja\nb@example.org;;B;C;;1;nein\n")
            .as_bytes(),
    );
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["rows"].as_u64(), m["skipped"].as_u64()),
        (Some(1), Some(1))
    );
}

/// The rows of a mailing as `(seq, line, values)`, ordered by `seq`.
fn rows_by_seq(h: &Fake, id: &str) -> Vec<(u64, u64, Value)> {
    let mut out: Vec<(u64, u64, Value)> = deliveries(h)
        .iter()
        .map(|d| h.attrs(d, DELIVERY))
        .filter(|a| a["mailingId"] == json!(id))
        .map(|a| {
            (
                a["seq"].as_u64().unwrap(),
                a["line"].as_u64().unwrap(),
                serde_json::from_str(a["values"].as_str().unwrap()).unwrap(),
            )
        })
        .collect();
    out.sort_by_key(|r| r.0);
    out
}

// 2000 rows are taken in with two writes and no row; the preparation creates them in portions.
#[test]
fn a_long_list_is_taken_in_and_loaded_in_portions_of_40() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let v0 = h.view(&id).unwrap()["_version"].as_i64().unwrap();
    let up = h.upload(list_of(2000).as_bytes());
    let before = h.k.borrow().orders.len();
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    assert_eq!(
        (
            r["prepare"]["state"].as_str(),
            r["prepare"]["phase"].as_str()
        ),
        (Some("working"), Some("list")),
        "{r}"
    );
    for k in ["rows", "loaded", "left", "skipped", "columns", "fields"] {
        assert!(r.get(k).is_none(), "{k}: {r}");
    }
    // the content by the caller at the version read, then the attributes and the part by the
    // carrier at the version the content gave it; no row
    assert_eq!(*h.last_writes.borrow(), 1);
    {
        let k = h.k.borrow();
        let orders = &k.orders[before..];
        assert_eq!(orders.len(), 2);
        let (sys, content) = &orders[0];
        assert!(!*sys && content["ops"][0]["op"] == "content", "{content}");
        assert_eq!(content["expectVersions"][&id], json!(v0));
        let (sys, rest) = &orders[1];
        assert!(*sys);
        assert_eq!(rest["expectVersions"][&id], json!(v0 + 1));
        assert!(!rest.to_string().contains("\"create\""), "{rest}");
    }
    assert!(deliveries(&h).is_empty());
    let m = h.attrs(&id, MAILING);
    assert!(
        m.get("rows").is_none() && m.get("loaded").is_none(),
        "{m:?}"
    );
    let opts: Value = serde_json::from_str(m["listOptions"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&opts["format"], &opts["filename"], &opts["mediaType"]),
        (&json!("csv"), &json!("recipients.csv"), &json!("text/csv"))
    );
    assert!(opts.get("toColumns").is_none(), "{opts}");
    // the first portion reads the list and adds the column settings
    step_prepare(&h, &json!({ "id": id })).unwrap();
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["rows"].as_u64(), m["loaded"].as_u64()),
        (Some(2000), Some(40))
    );
    let opts: Value = serde_json::from_str(m["listOptions"].as_str().unwrap()).unwrap();
    assert_eq!(opts["toColumns"], json!(["to"]));
    assert_eq!(opts["ccColumns"], json!(["cc"]));
    assert_eq!(opts["filename"], "recipients.csv");
    while crate::prepare::phase(&h.attrs(&id, MAILING)) != "check" {
        h.job(|h| step_prepare(h, &json!({ "id": id }))).unwrap();
        assert!(*h.last_writes.borrow() <= 41);
    }
    let rows = rows_by_seq(&h, &id);
    assert_eq!(rows.len(), 2000);
    assert!(rows.iter().enumerate().all(|(i, r)| r.0 == i as u64 + 1));
    let mut lines: Vec<u64> = rows.iter().map(|r| r.1).collect();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), 2000, "no row twice");
    // a second list is refused once rows are created
    let up = h.upload(list_of(3).as_bytes());
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
}

// While the list is loaded, the mailing cannot be approved, and a changed list ends the
// preparation in its error state.
#[test]
fn a_list_being_loaded_is_not_approved_and_must_not_change() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(list_of(100).as_bytes());
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    step_prepare(&h, &json!({ "id": id })).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["loaded"], 40);
    let e = approve(&h, &json!({ "id": id, "count": 100 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.loading");
    // without upload: the upload is missing, before and after a list
    let other = new_mailing(&h, &mailing_params());
    for m in [&other, &id] {
        let e = load_recipients(&h, &json!({ "id": m })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.bad_params");
        assert!(e.contains("prepare") && e.contains("progress"), "{e}");
    }
    // the content of the mailing replaced in between
    h.k.borrow_mut().objects.get_mut(&id).unwrap().content =
        Some((list_of(101).into_bytes(), "text/csv".into()));
    let n = deliveries(&h).len();
    let r = step_prepare(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["prepare"]["error"]["error_id"], "massmail.changed", "{r}");
    assert_eq!(deliveries(&h).len(), n);
}

// Rows naming the same file follow each other; the following portions read the list with the
// options of the first, and the hook keeps those columns while loading.
#[test]
fn seq_puts_rows_with_the_same_file_together() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    p["skipColumn"] = json!("senden");
    let id = new_mailing(&h, &p);
    let files = ["c.pdf", "", "./a.pdf", "a.pdf", "b.pdf", ""];
    let mut csv = format!("{HEADER};datei;senden\n");
    for i in 0..95 {
        let skip = if i % 19 == 7 { "nein" } else { "ja" };
        csv.push_str(&format!(
            "r{i}@example.org;;\"R{i}\r\nzweite Zeile\";N{};;1;{};{skip}\n",
            i % 4,
            files[i % files.len()]
        ));
    }
    let up = h.upload(csv.as_bytes());
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    step_prepare(&h, &json!({ "id": id })).unwrap();
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["rows"].as_u64(), m["skipped"].as_u64()),
        (Some(90), Some(5))
    );
    // while loading: the columns the rows depend on are fixed, the rest is not
    for k in [
        "toColumns",
        "ccColumns",
        "bccColumns",
        "skipColumn",
        "attachmentColumn",
    ] {
        let e = hook(&h, "update", &id, json!({ k: null })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.loading", "{k}");
    }
    hook(
        &h,
        "update",
        &id,
        json!({ "subject": "Neu für {{ vorname }}" }),
    )
    .unwrap();
    // changed past the hook anyway: the following portions keep the options of the first
    set_attr(&h, &id, MAILING, "attachmentColumn", json!("nachname"));
    set_attr(&h, &id, MAILING, "skipColumn", json!("vorname"));
    while crate::prepare::phase(&h.attrs(&id, MAILING)) != "check" {
        step_prepare(&h, &json!({ "id": id })).unwrap();
    }
    // loaded: the hook lets the columns change again
    hook(&h, "update", &id, json!({ "attachmentColumn": "datei" })).unwrap();
    let rows = rows_by_seq(&h, &id);
    assert_eq!(rows.len(), 90);
    assert!(rows.iter().enumerate().all(|(i, r)| r.0 == i as u64 + 1));
    let file = |v: &Value| match v["datei"].as_str().unwrap() {
        "" => None,
        f => Some(f.trim_start_matches("./").to_string()),
    };
    // rows without a file first, then by file, within a file by line
    let keys: Vec<(Option<String>, u64)> = rows.iter().map(|r| (file(&r.2), r.1)).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(keys[0].0, None);
    assert_eq!(keys[89].0.as_deref(), Some("c.pdf"));
    // `./a.pdf` and `a.pdf` are the same file and lie together
    let a: Vec<u64> = rows
        .iter()
        .filter(|r| file(&r.2).as_deref() == Some("a.pdf"))
        .map(|r| r.0)
        .collect();
    assert!(a.windows(2).all(|w| w[1] == w[0] + 1), "{a:?}");
    // line breaks in a cell are kept
    assert_eq!(rows[0].2["vorname"].as_str().unwrap().lines().count(), 2);
    assert!(!rows[0].2["vorname"].as_str().unwrap().contains('\r'));
}

// Preview returns the parts and the size, no message, and stores nothing.
#[test]
fn preview_returns_parts_and_size_and_stores_nothing() {
    let h = Fake::new();
    let id = loaded(&h);
    let before = h.k.borrow().orders.len();
    let p = preview(&h, &json!({ "id": id })).unwrap();
    assert_eq!(h.k.borrow().orders.len(), before);
    assert!(p.get("eml").is_none() && p.get("rcpt").is_none(), "{p}");
    assert_eq!(p["subject"], "Einladung für Anna_Maria");
    let html = p["html"].as_str().unwrap();
    assert!(html.contains("cid:") && html.contains("style=\""), "{html}");
    assert!(
        html.contains("\\*Stern\\*") || html.contains("*Stern*"),
        "{html}"
    );
    let text = p["text"].as_str().unwrap();
    assert!(text.contains("Anna_Maria"), "{text}");
    let images = p["images"].as_array().unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0]["mediaType"], "image/png");
    let logo = ex("letterhead/logo.png").len();
    assert_eq!(images[0]["bytes"], logo);
    assert_eq!(p["to"], json!(["anna@example.org"]));
    assert_eq!(p["attachments"], json!([]));
    // the size as mail counts it: 4·⌈n/3⌉ over HTML, text and the image
    let size = b64_len(html.len()) + b64_len(text.len()) + b64_len(logo);
    assert_eq!(p["size"], size);
    let p2 = preview(&h, &json!({ "id": id, "line": 3 })).unwrap();
    assert_eq!(p2["to"], json!(["bob@example.org"]));
    assert_eq!(p2["cc"], json!(["carla@example.org", "dora@example.org"]));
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
    assert_eq!(h.k.borrow().orders.len(), before);
}

#[test]
fn the_check_stores_no_message() {
    let h = Fake::new();
    let id = loaded(&h);
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (
            r["rendered"].as_u64(),
            r["left"].as_u64(),
            r["more"].as_bool()
        ),
        (Some(2), Some(0), Some(false)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    for d in deliveries(&h) {
        let a = h.attrs(&d, DELIVERY);
        assert_eq!(a["status"], "rendered");
        assert_eq!(a["partsHash"].as_str().unwrap().len(), 64);
        assert!(a["bytes"].as_u64().unwrap() > 0);
        assert!(a.get("file").is_none() && a.get("rcpt").is_none());
        // no message, no upload
        assert!(h.k.borrow().objects[&d].content.is_none());
    }
    assert!(!h.k.borrow().orders.iter().any(|(_, o)| o.to_string().contains("\"content\"") && o.to_string().contains(DELIVERY)));
    // nothing pending: a further check writes no row
    let r = check(&h, &id).unwrap();
    assert!(r.get("rendered").is_none(), "{r}");
}

#[test]
fn a_portion_checks_at_most_25() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(25), Some(5)),
        "{r}"
    );
    // in the order of seq
    let mut done: Vec<u64> = by_status(&h, "rendered")
        .iter()
        .map(|d| h.attrs(d, DELIVERY)["seq"].as_u64().unwrap())
        .collect();
    done.sort();
    assert_eq!(done, (1..=25).collect::<Vec<_>>());
}

// Rows mail would refuse fail at their row.
#[test]
fn the_check_fails_rows_mail_would_refuse() {
    // too large
    let h = Fake::new();
    let mut p = mailing_params();
    p["maxMailSizeKb"] = json!(1);
    let id = with_list(&h, &p, &list_of(1));
    let r = check(&h, &id).unwrap();
    assert_eq!(r["failed"], 1);
    assert!(
        h.attrs(&deliveries(&h)[0], DELIVERY)["renderError"]
            .as_str()
            .unwrap()
            .contains("above the limit")
    );

    // an empty subject
    let h = Fake::new();
    let mut p = mailing_params();
    p["subject"] = json!("{{ funktion }}");
    let id = with_list(&h, &p, &list_of(1));
    check(&h, &id).unwrap();
    assert!(
        h.attrs(&deliveries(&h)[0], DELIVERY)["renderError"]
            .as_str()
            .unwrap()
            .contains("subject is empty")
    );

    // an SVG image
    let h = Fake::new();
    let mut p = mailing_params();
    p["body"] = json!("Hallo {{ vorname }} ![x](pic.svg)");
    let id = with_list(&h, &p, &list_of(1));
    asset(
        &h,
        "svg1",
        &id,
        "mailing",
        "pic.svg",
        "asset",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>",
        "image/svg+xml",
        Some("pic.svg"),
    );
    check(&h, &id).unwrap();
    let a = h.attrs(&deliveries(&h)[0], DELIVERY);
    assert_eq!(a["status"], "renderFailed", "{a:?}");
    assert!(
        a["renderError"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("svg"),
        "{a:?}"
    );

    // a key that cannot stand in the SES tags (here: a control character) fails its row, also
    // without sesConfigurationSet: it is the key of the mail at `mail` as well
    let h = Fake::new();
    let mut p = mailing_params();
    p["sesConfigurationSet"] = Value::Null;
    let id = with_list(&h, &p, &list_of(1));
    let d = deliveries(&h)[0].clone();
    let o = h.k.borrow_mut().objects.remove(&d).unwrap();
    h.k.borrow_mut().objects.insert("bad\nkey".into(), o);
    check(&h, &id).unwrap();
    let a = h.attrs("bad\nkey", DELIVERY);
    assert_eq!(a["status"], "renderFailed");
    assert!(
        a["renderError"]
            .as_str()
            .unwrap()
            .contains("campaign or key"),
        "{a:?}"
    );

    // a file that is not an asset of role file blocks the approval
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let id = with_list(
        &h,
        &p,
        &format!("{HEADER};datei\na@example.org;;A;B;;1;\nb@example.org;;B;C;;1;fehlt.pdf\n"),
    );
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["failed"].as_u64()),
        (Some(1), Some(1)),
        "{r}"
    );
    let failed = by_status(&h, "renderFailed");
    assert!(
        h.attrs(&failed[0], DELIVERY)["renderError"]
            .as_str()
            .unwrap()
            .contains("fehlt.pdf")
    );
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 1 })).unwrap_err()),
        "massmail.render_failed_rows"
    );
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
    asset(
        &h,
        "f1",
        &id,
        "mailing",
        "anna.pdf",
        "file",
        b"%PDF-1.4 test",
        "application/pdf",
        Some("Einladung Anna.pdf"),
    );
    // an asset that names the mailing without being linked to it does not count
    h.put(
        "f2",
        "r1",
        ASSET,
        json!({ "ownerId": id, "name": "anna.pdf", "role": "file" }),
    );
    h.k.borrow_mut().objects.get_mut("f2").unwrap().content =
        Some((b"evil".to_vec(), "application/pdf".into()));
    // a file without a file name at its content fails its row
    asset(
        &h,
        "f3",
        &id,
        "mailing",
        "bob.pdf",
        "file",
        b"%PDF-1.4 bob",
        "application/pdf",
        None,
    );
    let up = h.upload(
        format!(
            "{HEADER};datei\na@example.org;;A;B;;1;./anna.pdf\nb@example.org;;B;C;;1;bob.pdf\n"
        )
        .as_bytes(),
    );
    // taken in the short way: rows created and checked within the call
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let ds = deliveries(&h);
    let a = h.attrs(&ds[0], DELIVERY);
    assert_eq!(a["status"], "rendered", "{a:?}");
    assert_eq!(a["file"], "anna.pdf");
    assert!(
        a["warnings"]
            .as_str()
            .unwrap()
            .contains("Einladung Anna.pdf"),
        "{a:?}"
    );
    let b = h.attrs(&ds[1], DELIVERY);
    assert_eq!(b["status"], "renderFailed");
    assert!(
        b["renderError"].as_str().unwrap().contains("no file name"),
        "{b:?}"
    );
    // the size counts the file, the preview names it as it is called in the mail
    let pv = preview(&h, &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(pv["attachments"], json!(["Einladung Anna.pdf"]));
    assert_eq!(a["bytes"], pv["size"]);
    // the file was read, the evil one never
    assert!(h.content_reads.borrow().get("f2").is_none());
}

#[test]
fn a_file_is_read_once_per_call() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    asset(
        &h,
        "f1",
        &id,
        "mailing",
        "plan.pdf",
        "file",
        b"%PDF-1.4 plan",
        "application/pdf",
        Some("plan.pdf"),
    );
    let mut csv = format!("{HEADER};datei\n");
    for i in 0..5 {
        csv.push_str(&format!("r{i}@example.org;;R;N;;1;plan.pdf\n"));
    }
    let up = h.upload(csv.as_bytes());
    // the short way builds every mail twice (in memory, then with the ids of the rows)
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(by_status(&h, "rendered").len(), 5);
    assert_eq!(h.content_reads.borrow()["f1"], 1);
    // the same parts give the same fingerprint, a row of its own gives another
    let hashes: Vec<Value> = deliveries(&h)
        .iter()
        .map(|d| h.attrs(d, DELIVERY)["partsHash"].clone())
        .collect();
    assert_eq!(hashes.len(), 5);
    assert!(
        hashes.windows(2).all(|w| w[0] != w[1]),
        "the recipients differ"
    );
}

// The restart is a call of its own and resets at most 50 rows.
#[test]
fn a_change_resets_rows_first_at_most_50_per_call() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(60));
    for _ in 0..3 {
        check(&h, &id).unwrap();
    }
    assert_eq!(by_status(&h, "rendered").len(), 60);
    let old = h.attrs(&id, MAILING)["renderedHash"].clone();
    set_attr(&h, &id, MAILING, "subject", json!("Neu für {{ vorname }}"));
    let r = h.job(|h| check(h, &id)).unwrap();
    assert_eq!(
        (
            r["restarted"].as_bool(),
            r["reset"].as_u64(),
            r["left"].as_u64()
        ),
        (Some(true), Some(50), Some(50)),
        "{r}"
    );
    // from the last row checked down: rows 11 to 60 are pending again
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 10);
    assert_eq!(*h.last_writes.borrow(), 51);
    assert_eq!(by_status(&h, "pending").len(), 50);
    assert!(
        by_status(&h, "pending")
            .iter()
            .all(|d| h.attrs(d, DELIVERY).get("partsHash").is_none())
    );
    // nothing checked yet: the fingerprint is empty until the next check
    assert!(h.attrs(&id, MAILING).get("renderedHash").is_none());
    let r = check(&h, &id).unwrap();
    // left counts the rows still to check, so a loop until left is 0 goes on
    assert_eq!(
        (r["reset"].as_u64(), r["left"].as_u64()),
        (Some(10), Some(60)),
        "{r}"
    );
    // now it checks again
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(25), Some(35)),
        "{r}"
    );
    assert_ne!(h.attrs(&id, MAILING)["renderedHash"], old);
}

// A portion reads only the rows it checks (after checkedSeq), as the carrier; progress reads only
// the rows that failed.
#[test]
fn a_portion_reads_only_the_next_rows() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(120));
    // the caller cannot read the rows: the module reads them as the carrier
    for d in deliveries(&h) {
        h.hidden.borrow_mut().insert(d);
    }
    for (rendered, left) in [(25, 95), (25, 70)] {
        let before = h.reads_of(DELIVERY);
        let r = check(&h, &id).unwrap();
        assert_eq!(
            (r["rendered"].as_u64(), r["left"].as_u64()),
            (Some(rendered), Some(left))
        );
        assert_eq!(h.reads_of(DELIVERY) - before, 25);
    }
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 50);
    // the rows checked are the ones in seq order
    let mut checked: Vec<u64> = by_status(&h, "rendered")
        .iter()
        .map(|d| h.attrs(d, DELIVERY)["seq"].as_u64().unwrap())
        .collect();
    checked.sort();
    assert_eq!(checked, (1..=50).collect::<Vec<u64>>());
    let before = h.reads_of(DELIVERY);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(h.reads_of(DELIVERY), before);
    assert_eq!(
        p["deliveries"],
        json!({ "pending": 70, "rendered": 50, "renderFailed": 0, "failed": 0 })
    );
    assert_eq!(
        (p["loaded"].as_u64(), p["checked"].as_u64()),
        (Some(120), Some(50))
    );
}

// A row missing past the hook is noticed where a portion reads it.
#[test]
fn a_missing_row_stops_the_check() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    let gone = deliveries(&h)
        .into_iter()
        .find(|d| h.attrs(d, DELIVERY)["seq"] == 7)
        .unwrap();
    h.k.borrow_mut().objects.remove(&gone);
    let e = check(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    assert!(e.contains("\"seq\":7"), "{e}");
    assert!(by_status(&h, "rendered").is_empty());
}

// The fake kernel tells the caller's reads from the carrier's and asks rights at an object.
#[test]
fn fake_reads_by_identity_and_rights_by_object() {
    let h = Fake::new();
    h.hidden.borrow_mut().insert("lh1".into());
    assert!(h.get("lh1").is_err());
    assert!(h.get_as_system("lh1").is_ok());
    assert_eq!(h.find_as_caller(LETTERHEAD).len(), 0);
    h.deny("mb1:create@mail:Mail");
    assert!(!h.may("mb1", "create@mail:Mail").unwrap());
    assert!(h.may("mb2", "create@mail:Mail").unwrap());
    // a comparison in a filter
    let a = json!({ "seq": 5, "s": "x" });
    let a = a.as_object().unwrap();
    assert!(matches("seq > 4 and seq <= 5 and s = 'x'", a));
    assert!(!matches("seq < 5", a));
    assert!(matches("seq >= 5 and s != 'y'", a));
}

// The time budget ends a call early, but one row is always checked.
#[test]
fn the_time_budget_ends_a_call_early() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(10));
    // one second per reading of the clock: the start, then one reading per further row
    h.set_tick(chrono::Duration::seconds(1));
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(2), Some(8)),
        "{r}"
    );
    // the budget used up at once: exactly one row, and left goes down
    h.set_tick(chrono::Duration::seconds(5));
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(1), Some(7)),
        "{r}"
    );
}

#[test]
fn every_job_writes_at_most_50_rows_and_the_mailing() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    h.job(|h| check(h, &id)).unwrap();
    assert_eq!(*h.last_writes.borrow(), 26);
}

#[test]
fn headers_of_the_entry() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["redirectTo"] = json!("test@example.org");
    let id = with_list(&h, &p, &String::from_utf8(ex("recipients.csv")).unwrap());
    let m = mailing::load(&h, &id, false).unwrap();
    let t = mailing::template(&m).unwrap();
    let inp = entry::inputs(&h, &m, false).unwrap();
    let row: recipients::Row = [
        ("to", "bob@example.org"),
        ("cc", "carla@example.org; dora@example.org"),
        ("vorname", "Bob"),
        ("nachname", "M"),
        ("funktion", ""),
        ("datum", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let e = entry::build(&h, &m, &t, &inp, &row, "row-1").unwrap();
    assert_eq!(e.to, vec!["test@example.org"]);
    assert!(e.cc.is_empty() && e.bcc.is_empty());
    assert!(
        e.subject
            .starts_with("[TEST to bob@example.org, carla@example.org, dora@example.org] "),
        "{}",
        e.subject
    );
    // the order of the headers is fixed: it is part of partsHash
    assert_eq!(
        e.headers,
        vec![
            (
                "X-SES-MESSAGE-TAGS".to_string(),
                format!("massmail-mailing={id}, massmail-delivery=row-1")
            ),
            (
                "X-Massmail-Original-Recipients".to_string(),
                "bob@example.org, carla@example.org, dora@example.org".to_string()
            ),
        ]
    );
    // the tag values: a key in the form of a UUID is taken, one with `|`, a space or 256
    // characters fails its row
    let uuid = "0b9c3f5e-8d2a-4c1b-9e7f-3a6d5c4b2a10";
    let e = entry::build(&h, &m, &t, &inp, &row, uuid).unwrap();
    assert!(
        e.headers[0]
            .1
            .ends_with(&format!("massmail-delivery={uuid}"))
    );
    let long = "x".repeat(256);
    for bad in ["a|b", "a b", long.as_str()] {
        let e = entry::build(&h, &m, &t, &inp, &row, bad).err().unwrap();
        assert_eq!(err_id(&e), "massmail.render_failed", "{bad}");
    }
    assert!(entry::tag_value_ok(&"x".repeat(255)));
    // without sesConfigurationSet and redirectTo no header
    set_attr(&h, &id, MAILING, "sesConfigurationSet", Value::Null);
    set_attr(&h, &id, MAILING, "redirectTo", Value::Null);
    let m = mailing::load(&h, &id, false).unwrap();
    let e = entry::build(&h, &m, &t, &inp, &row, "row-1").unwrap();
    assert!(e.headers.is_empty());
    // the key goes to `mail` all the same: never `|`
    for bad in ["a|b", "a b"] {
        let e = entry::build(&h, &m, &t, &inp, &row, bad).err().unwrap();
        assert_eq!(err_id(&e), "massmail.render_failed", "{bad}");
    }
    // the original recipients are cut at an address boundary
    let many: Vec<String> = (0..60)
        .map(|i| format!("person{i:03}@example.org"))
        .collect();
    let mut row2 = row.clone();
    row2.insert("cc".into(), many.join(", "));
    set_attr(&h, &id, MAILING, "redirectTo", json!("test@example.org"));
    let m = mailing::load(&h, &id, false).unwrap();
    let e = entry::build(&h, &m, &t, &inp, &row2, "row-1").unwrap();
    let orig = &e
        .headers
        .iter()
        .find(|(n, _)| n == "X-Massmail-Original-Recipients")
        .unwrap()
        .1;
    assert!(
        orig.len() <= 900 && orig.ends_with("@example.org"),
        "{orig}"
    );
}

fn rendered(h: &Fake) -> String {
    let id = loaded(h);
    check(h, &id).unwrap();
    id
}

#[test]
fn approve_needs_the_right_count_and_queues_nothing() {
    let h = Fake::new();
    let id = rendered(&h);
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id })).unwrap_err()),
        "massmail.bad_params"
    );
    let e = approve(&h, &json!({ "id": id, "count": 3 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.count_mismatch");
    let r = approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(r["approved"], 2, "{r}");
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["status"].as_str(), m["approvedBy"].as_str()),
        (Some("approved"), Some("acct-author"))
    );
    let approvals = h.of_type(APPROVAL);
    assert_eq!(approvals.len(), 1);
    assert_eq!(
        h.view(&approvals[0]).unwrap()["references"]["mailing"][0],
        json!(id)
    );
    assert!(
        deliveries(&h)
            .iter()
            .all(|d| h.attrs(d, DELIVERY)["status"] == "rendered")
    );
    // once only
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.not_approvable"
    );
    assert!(h.calls.borrow().is_empty());
}

#[test]
fn approve_refuses_unchecked_changed_and_four_eyes() {
    let h = Fake::new();
    let id = older(
        &h,
        &mailing_params(),
        &String::from_utf8(ex("recipients.csv")).unwrap(),
    );
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.render_failed_rows"
    );
    check(&h, &id).unwrap();
    // a change after checking: the subject
    set_attr(&h, &id, MAILING, "subject", json!("Neu"));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    // checking again: two rows within the call of prepare
    let r = check(&h, &id).unwrap();
    assert_eq!(r["left"], 0, "{r}");
    assert!(h.attrs(&id, MAILING).get("renderedHash").is_some());
    // a changed asset of the letterhead counts as well
    h.k.borrow_mut().objects.get_mut("as1").unwrap().content =
        Some((b"p { color: red }".to_vec(), "text/css".into()));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    check(&h, &id).unwrap();
    check(&h, &id).unwrap();
    // and so does the sender address of the mailbox
    set_attr(
        &h,
        "mb1",
        "mail:Mailbox",
        "sendFrom",
        json!("news@example.org"),
    );
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    check(&h, &id).unwrap();
    check(&h, &id).unwrap();
    set_attr(&h, &id, MAILING, "fourEyes", json!(true));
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
    // before the mailing is read: an agent may not read the mailbox, and the kernel hides the
    // reference to it then
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": "unknown", "count": 2 })).unwrap_err()),
        "massmail.human_required"
    );
    // an account the carrier cannot read (it reads accounts of persons only) is no person
    *h.me.borrow_mut() = "acct-agent".into();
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
fn a_status_written_past_the_module_is_not_an_approval() {
    // approved by writing the status (the hook refuses that in the kernel; here the state is
    // forced into the fake kernel): approve does not take it for an approval of its own
    let h = Fake::new();
    let id = rendered(&h);
    set_attr(&h, &id, MAILING, "status", json!("approved"));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.not_approvable"
    );
    assert!(h.of_type(APPROVAL).is_empty());
}

#[test]
fn approve_counts_over_pages() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(520));
    for _ in 0..21 {
        check(&h, &id).unwrap();
    }
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(p["deliveries"]["rendered"], 520, "{p}");
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 500 })).unwrap_err()),
        "massmail.count_mismatch"
    );
    assert_eq!(
        approve(&h, &json!({ "id": id, "count": 520 })).unwrap()["approved"],
        520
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
        "sender",
        "loaded",
        "listOptions",
        "handedSeq",
        "handedAt",
        "generator",
        "checkedSeq",
    ] {
        let e = hook(&h, "update", &id, json!({ k: "x" })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.mailing_fixed", "{k}");
    }
    // the size limit also when changed
    for (kb, ok) in [
        (json!(0), false),
        (json!(2049), false),
        (json!("1"), false),
        (json!(512), true),
        (Value::Null, true),
    ] {
        assert_eq!(
            hook(&h, "update", &id, json!({ "maxMailSizeKb": kb })).is_ok(),
            ok,
            "{kb}"
        );
    }
    // fourEyes: on yes, off no
    hook(&h, "update", &id, json!({ "fourEyes": true })).unwrap();
    set_attr(&h, &id, MAILING, "fourEyes", json!(true));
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
    // without createdBy: a mailing without a known author is not created past createMailing
    for values in [json!({ "name": "x", "status": "draft" }), json!({})] {
        assert_eq!(
            err_id(&hook(&h, "create", "new", values.clone()).unwrap_err()),
            "massmail.mailing_fixed",
            "{values}"
        );
    }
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
    set_attr(&h, &id, MAILING, "fourEyes", json!(false));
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

fn row_hook(h: &Fake, on: &str, op: Value) -> Result<Value, String> {
    let id = op["id"].as_str().unwrap_or("new").to_string();
    check_row(
        h,
        &json!({ "phase": "before", "on": on, "type": DELIVERY, "id": id, "op": op }),
    )
}

// checkRow: only the carrier creates, changes or deletes a row, before and after the
// approval; attaching and detaching the type are refused the same way.
#[test]
fn the_hook_keeps_the_rows_of_a_mailing() {
    let h = Fake::new();
    let id = rendered(&h);
    let d = deliveries(&h)[0].clone();
    let attempts = || {
        vec![
            (
                "create",
                json!({ "op": "create", "ref": "x", "room": "r1", "types": { DELIVERY: { "mailingId": id, "seq": 1, "status": "rendered" } } }),
            ),
            (
                "create",
                json!({ "op": "attach", "id": "mb1", "types": { DELIVERY: { "mailingId": id, "seq": 3 } } }),
            ),
            (
                "update",
                json!({ "op": "update", "id": d, "types": { DELIVERY: { "values": "{\"to\":\"x@example.org\"}" } } }),
            ),
            ("delete", json!({ "op": "delete", "id": d })),
            (
                "delete",
                json!({ "op": "detach", "id": d, "type": DELIVERY }),
            ),
        ]
    };
    for who in ["acct-author", "acct-other"] {
        *h.me.borrow_mut() = who.into();
        for (on, op) in attempts() {
            let e = row_hook(&h, on, op.clone()).unwrap_err();
            assert_eq!(err_id(&e), "massmail.module_only", "{who} {op}");
            assert_eq!(status("massmail.module_only"), 409);
        }
    }
    *h.me.borrow_mut() = CARRIER.into();
    for (on, op) in attempts() {
        row_hook(&h, on, op).unwrap();
    }
    // approved: still only the carrier
    *h.me.borrow_mut() = "acct-author".into();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    for (on, op) in attempts() {
        assert_eq!(
            err_id(&row_hook(&h, on, op).unwrap_err()),
            "massmail.module_only"
        );
    }
    *h.me.borrow_mut() = CARRIER.into();
    for (on, op) in attempts() {
        row_hook(&h, on, op).unwrap();
    }
}

// checkRow through the fake kernel: with the hooks of the declaration running, the
// module's own operations pass them, a person writing a row directly does not.
#[test]
fn the_kernel_runs_check_row_and_the_module_passes_it() {
    let h = Fake::new();
    for on in ["create", "update", "delete"] {
        h.hook(DELIVERY, on, check_row);
    }
    h.hook(MAILING, "create", check_mailing);
    h.hook(MAILING, "update", check_mailing);
    let id = with_list(&h, &mailing_params(), &list_of(45));
    while check(&h, &id).unwrap()["left"] != 0 {}
    assert_eq!(by_status(&h, "rendered").len(), 45);
    // a change resets the rows: the carrier writes them again
    set_attr(&h, &id, MAILING, "subject", json!("Neu für {{ vorname }}"));
    while check(&h, &id).unwrap()["left"] != 0 {}
    assert_eq!(by_status(&h, "rendered").len(), 45);
    approve(&h, &json!({ "id": id, "count": 45 })).unwrap();
    let d = deliveries(&h)[0].clone();
    let before = h.attrs(&d, DELIVERY);
    for ops in [
        json!([{ "op": "update", "id": d, "types": { DELIVERY: { "values": "{\"to\":\"x@example.org\"}" } } }]),
        json!([{ "op": "delete", "id": d }]),
        json!([
            { "op": "create", "ref": "x", "room": "r1", "types": { DELIVERY: { "mailingId": id, "seq": 46, "status": "rendered" } } },
            { "op": "link", "reference": LINK_DELIVERY, "from": "x", "to": id },
        ]),
    ] {
        let e = h.job(|h| h.order(&ops)).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{ops}");
    }
    assert_eq!(h.attrs(&d, DELIVERY), before);
    assert_eq!(deliveries(&h).len(), 45);
    // the carrier may
    h.job(|h| {
        h.order_as_system(
            &json!([{ "op": "update", "id": d, "types": { DELIVERY: { "error": "x" } } }]),
        )
    })
    .unwrap();
}

// Cancel writes only the mailing and does not call mail.
#[test]
fn cancel_writes_only_the_mailing() {
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["status"], "cancelled");
    assert_eq!(*h.last_writes.borrow(), 1);
    assert_eq!(h.attrs(&id, MAILING)["status"], "cancelled");
    assert!(
        deliveries(&h)
            .iter()
            .all(|d| h.attrs(d, DELIVERY)["status"] == "rendered")
    );
    assert!(h.calls.borrow().is_empty());
    // again: one call of mail:cancelCampaign; nothing left there, so the generator goes and the
    // mailing is written once more
    assert!(h.attrs(&id, MAILING)["generator"].is_string());
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(*h.last_writes.borrow(), 1);
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    // and again: nothing to write any more
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(*h.last_writes.borrow(), 0);
    assert_eq!(
        h.calls_of("mail:cancelCampaign"),
        vec![json!({ "mailbox": "mb1", "campaign": id }); 2]
    );
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(0), Some(false)),
        "{r}"
    );
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (
            p["status"].as_str(),
            p["deliveries"]["rendered"].as_u64(),
            p["deliveries"]["failed"].as_u64()
        ),
        (Some("cancelled"), Some(2), Some(0)),
        "{p}"
    );
    // neither writer nor dispatcher: refused
    *h.me.borrow_mut() = "acct-other".into();
    h.deny("write@massmail:Mailing");
    assert_eq!(
        err_id(&cancel(&h, &json!({ "id": id })).unwrap_err()),
        "rights.denied"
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
    assert_eq!(status("massmail.loading"), 409);
    assert_eq!(status("massmail.human_required"), 409);
    assert_eq!(status("massmail.bad_answer"), 422);
    assert_eq!(status("massmail.too_many_parts"), 422);
}

// The kernel passes on only 400, 404, 409 and 422 from module code: every error id the code
// raises has one of them.
#[test]
fn every_error_has_a_status_the_kernel_passes_on() {
    let sources = [
        include_str!("lib.rs"),
        include_str!("mailing.rs"),
        include_str!("dispatch.rs"),
        include_str!("entry.rs"),
        include_str!("recipients.rs"),
        include_str!("task.rs"),
        include_str!("prepare.rs"),
        include_str!("watch.rs"),
        include_str!("../../component/src/lib.rs"),
    ];
    let mut ids = std::collections::BTreeSet::new();
    for src in sources {
        for (i, _) in src.match_indices("\"massmail.") {
            let rest = &src[i + 1..];
            let id: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_')
                .collect();
            if id.len() > "massmail.".len() {
                ids.insert(id);
            }
        }
    }
    assert!(ids.len() > 30, "{ids:?}");
    for id in &ids {
        assert!(STATUSES.contains(&status(id)), "{id}: {}", status(id));
    }
}

// The declaration for kernel 0.12.
#[test]
fn the_declaration_fits_kernel_0_12() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let types = std::fs::read_to_string(format!("{root}/types/massmail.ts")).unwrap();
    for gone in [
        "\"dispatcher\"",
        "\"eventSink\"",
        "massmail:Event",
        "when:",
        "sendJob",
        "\"sent\"",
        "recordEvent",
        "needsSend",
        "readyToSend",
        "bounced",
        "complained",
    ] {
        assert!(!module.contains(gone), "module.ts still has {gone}");
    }
    assert!(!types.contains("class Event"));
    assert!(!types.contains("rcpt"));
    assert!(!types.contains("message/rfc822"));
    // every profile names who it is for
    let profiles = module.matches("assign: \"").count();
    let profile_lines: Vec<&str> = module
        .lines()
        .filter(|l| {
            l.trim_start().starts_with("{ name: \"") && l.contains("rights")
                || l.contains("assign:") && l.trim_start().starts_with("{ name:")
        })
        .collect();
    assert!(!profile_lines.is_empty() && profiles > 0);
    for l in module.lines().filter(|l| {
        l.trim_start().starts_with("{ name: \"")
            && (l.contains("rights") || l.contains("selfService") || l.contains("assign"))
    }) {
        assert!(l.contains("assign: \""), "profile without assign: {l}");
    }
    // the approval is a plain reference
    let approval = &types[types.find("export class Approval").unwrap()..];
    assert!(
        approval.contains("mailing?: Ref<Mailing, \"approvals\">") && !approval.contains("@partOf"),
        "{approval}"
    );
    let delivery = &types[types.find("export class Delivery").unwrap()
        ..types.find("export class Approval").unwrap()];
    for a in [
        "@indexed seq!: Int",
        "@indexed file?: string",
        "partsHash?: string",
        "error?: string",
        "@partOf mailing!",
    ] {
        assert!(delivery.contains(a), "Delivery lacks {a}");
    }
    let mailing = &types
        [types.find("export class Mailing").unwrap()..types.find("export class Delivery").unwrap()];
    for a in ["loaded?: Int", "listOptions?: string", "checkedSeq?: Int"] {
        assert!(mailing.contains(a), "Mailing lacks {a}");
    }
    assert!(!delivery.contains("@hasContent"));
    assert!(module.contains("handFailed"));
    // the hook checkRow on create, update and delete of a row, and on linking and unlinking
    // its mailing, run as a hook only
    for on in ["create", "update", "delete"] {
        let line = format!(
            "{{ type: \"massmail:Delivery\", on: \"{on}\", phase: \"before\", op: \"checkRow\" }}"
        );
        assert!(module.contains(&line), "no hook {line}");
    }
    for on in ["link", "unlink"] {
        let line = format!(
            "{{ type: \"massmail:Delivery\", on: \"{on}\", end: \"mailing\", phase: \"before\", op: \"checkRow\" }}"
        );
        assert!(module.contains(&line), "no hook {line}");
    }
    assert!(module.contains("{ name: \"checkRow\", impersonates: [\"system\"], hookOnly: true }"));
    // a mailing with a generator is not deleted: checkMailing on delete
    assert!(module.contains(
        "{ type: \"massmail:Mailing\", on: \"delete\", phase: \"before\", op: \"checkMailing\" }"
    ));
    // the approval: its row fingerprints, the hook checkApproval, and sendBatch
    assert!(approval.contains("rowHashes!: string[]"), "{approval}");
    for line in [
        "{ type: \"massmail:Approval\", on: \"create\", phase: \"commit\", op: \"checkApproval\" }",
        "{ type: \"massmail:Approval\", on: \"update\", phase: \"before\", op: \"checkApproval\" }",
        "{ type: \"massmail:Approval\", on: \"delete\", phase: \"before\", op: \"checkApproval\" }",
        "{ name: \"checkApproval\", impersonates: [\"system\"], hookOnly: true }",
        "{ name: \"sendBatch\", impersonates: [\"system\"] }",
    ] {
        assert!(module.contains(line), "no {line}");
    }
}

// The fake kernel itself: what later tests rely on.

/// A mailing as `mail` sees it when it is released: approved, dispatched by the caller.
fn released(h: &Fake) -> String {
    h.put(
        "ml1",
        "r1",
        MAILING,
        json!({ "status": "approved", "dispatcher": "acct-author" }),
    );
    "ml1".into()
}

fn item(key: &str) -> Value {
    json!({ "key": key, "to": ["a@example.org"], "subject": "Hello", "parts": { "text": "Hi", "html": "<p>Hi</p>" } })
}

fn send(h: &Fake, items: Vec<Value>) -> Result<Value, String> {
    h.call(
        "mail:sendRendered",
        &json!({ "mailbox": "mb1", "campaign": "ml1", "items": items }),
    )
}

#[test]
fn fake_mail_queues_once_per_key() {
    let h = Fake::new();
    released(&h);
    let r = send(&h, vec![item("k1"), item("k2")]).unwrap();
    let res = r["results"].as_array().unwrap();
    assert_eq!(res.len(), 2);
    assert!(
        res[0]["id"].is_string()
            && res[0]["messageId"].is_string()
            && res[0].get("existing").is_none()
    );
    // the same key again: the mail of the first time
    let again = send(&h, vec![item("k1")]).unwrap();
    assert_eq!(again["results"][0]["existing"], true);
    assert_eq!(again["results"][0]["id"], res[0]["id"]);
    assert_eq!(again["results"][0]["sendStatus"], "queued");
    assert_eq!(h.calls_of("mail:sendRendered").len(), 2);
    // a key twice in one call is refused
    assert_eq!(
        err_id(&send(&h, vec![item("k3"), item("k3")]).unwrap_err()),
        "mail.bad_params"
    );
}

#[test]
fn fake_mail_checks_the_contract() {
    let h = Fake::new();
    // not released: not approved, or another dispatcher
    h.put(
        "ml1",
        "r1",
        MAILING,
        json!({ "status": "draft", "dispatcher": "acct-author" }),
    );
    assert_eq!(
        err_id(&send(&h, vec![item("k")]).unwrap_err()),
        "mail.campaign_not_released"
    );
    released(&h);
    *h.me.borrow_mut() = "acct-other".into();
    assert_eq!(
        err_id(&send(&h, vec![item("k")]).unwrap_err()),
        "mail.campaign_not_released"
    );
    *h.me.borrow_mut() = "acct-author".into();
    // more than 50 items
    let many: Vec<Value> = (0..51).map(|i| item(&format!("k{i}"))).collect();
    assert_eq!(err_id(&send(&h, many).unwrap_err()), "mail.too_many_items");
    // bad keys and fields refuse the call or the item
    assert_eq!(
        err_id(&send(&h, vec![item("a|b")]).unwrap_err()),
        "mail.bad_params"
    );
    let mut no_subject = item("k1");
    no_subject["subject"] = json!("");
    let mut ctl = item("k2");
    ctl["headers"] = json!([["X-Test", "a\nb"]]);
    let mut svg = item("k3");
    svg["parts"]["images"] = json!([{ "cid": "c1", "filename": "x.svg", "mediaType": "image/svg+xml", "data": B64.encode(b"<svg/>") }]);
    let mut named = item("k4");
    named["to"] = json!(["Ann <a@example.org>"]);
    let mut own = item("k5");
    own["headers"] = json!([["Sender", "x@example.org"]]);
    let r = send(&h, vec![no_subject, ctl, svg, named, own, item("k6")]).unwrap();
    let res = r["results"].as_array().unwrap();
    for e in &res[..5] {
        assert_eq!(e["error"]["error_id"], "mail.bad_params", "{e}");
    }
    assert!(res[5]["id"].is_string());
    // the right to create mails in the mailbox's room
    h.deny("create@mail:Mail");
    assert_eq!(
        err_id(&send(&h, vec![item("k7")]).unwrap_err()),
        "mail.not_sender"
    );
    // the right is asked before the campaign, as mail does
    set_attr(&h, "ml1", MAILING, "status", json!("draft"));
    assert_eq!(
        err_id(&send(&h, vec![item("k8")]).unwrap_err()),
        "mail.not_sender"
    );
    h.denied.borrow_mut().clear();
    set_attr(&h, "ml1", MAILING, "status", json!("approved"));
    // all headers mail writes itself are refused
    let mut own = item("k9");
    own["headers"] = json!([["In-Reply-To", "<x@example.org>"]]);
    let r = send(&h, vec![own]).unwrap();
    assert_eq!(r["results"][0]["error"]["error_id"], "mail.bad_params");
    // an attachment without content
    let mut p = json!({ "mailbox": "mb1", "campaign": "ml1", "items": [item("k10")], "attachments": ["mb1"] });
    assert_eq!(
        err_id(&h.call("mail:sendRendered", &p).unwrap_err()),
        "mail.no_content"
    );
    // a mailbox without a sender address
    set_attr(&h, "mb1", "mail:Mailbox", "account", json!("login"));
    p["attachments"] = Value::Null;
    assert_eq!(
        err_id(&h.call("mail:sendRendered", &p).unwrap_err()),
        "mail.no_sender"
    );
}

#[test]
fn fake_mail_applies_the_size_rule() {
    // 4·⌈n/3⌉ for n = 3k, 3k+1, 3k+2
    assert_eq!(
        (b64_len(3), b64_len(4), b64_len(5), b64_len(0)),
        (4, 8, 8, 0)
    );
    let h = Fake::new();
    released(&h);
    // one item above 2 MB: an error of that item only
    let mut big = item("big");
    big["parts"] = json!({ "text": "x".repeat(MAIL_MAX_BYTES) });
    let r = send(&h, vec![big, item("small")]).unwrap();
    assert_eq!(r["results"][0]["error"]["error_id"], "mail.item_too_large");
    assert!(r["results"][1]["id"].is_string());
    // items below the limit each but above it together: the whole call fails
    let half = |k: &str| json!({ "key": k, "to": ["a@example.org"], "subject": "s", "parts": { "text": "x".repeat(MAIL_MAX_BYTES / 2) } });
    assert_eq!(
        err_id(&send(&h, vec![half("h1"), half("h2")]).unwrap_err()),
        "mail.too_many_items"
    );
    // attachments of the call count for every item
    h.put(
        "att",
        "r1",
        ASSET,
        json!({ "name": "a.pdf", "role": "attachment" }),
    );
    h.k.borrow_mut().objects.get_mut("att").unwrap().content =
        Some((vec![0u8; 3 * 100_000], "application/pdf".into()));
    let items: Vec<Value> = (0..6).map(|i| item(&format!("a{i}"))).collect();
    let p = json!({ "mailbox": "mb1", "campaign": "ml1", "attachments": ["att"], "items": items });
    assert_eq!(
        err_id(&h.call("mail:sendRendered", &p).unwrap_err()),
        "mail.too_many_items"
    );
}

#[test]
fn fake_job_undoes_a_failed_order_and_counts_writes() {
    let h = Fake::new();
    released(&h);
    // two objects written
    h.job(|h| {
        h.order_as_system(&json!([{ "op": "update", "id": "ml1", "types": { MAILING: { "name": "x" } } }, { "op": "update", "id": "lh1", "types": { LETTERHEAD: { "name": "y" } } }]))
    })
    .unwrap();
    assert_eq!(*h.last_writes.borrow(), 2);
    // a failed call aborts the job even when the code goes on: nothing it wrote stays
    h.answer(
        "mail:sendRendered",
        Err(error("module.timeout", "too slow", json!({}))),
    );
    let e = h
        .job(|h| {
            h.order_as_system(
                &json!([{ "op": "update", "id": "ml1", "types": { MAILING: { "name": "z" } } }]),
            )?;
            let _ = send(h, vec![item("k1")]);
            Ok(json!({}))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "module.timeout");
    assert_eq!(h.attrs("ml1", MAILING)["name"], "x");
    assert!(h.k.borrow().mails.is_empty());
    // a stale version fails the order
    let v = h.view("ml1").unwrap()["_version"].clone();
    h.order_as_system(
        &json!([{ "op": "update", "id": "ml1", "types": { MAILING: { "name": "w" } } }]),
    )
    .unwrap();
    let stale = json!({ "ops": [{ "op": "update", "id": "ml1", "types": { MAILING: { "name": "v" } } }], "expectVersions": { "ml1": v } });
    assert_eq!(
        err_id(&h.job(|h| h.order_as_system(&stale)).unwrap_err()),
        "version.changed"
    );
}

#[test]
fn fake_generators_clock_and_cancel() {
    let h = Fake::new();
    let g = h
        .generator(&json!({ "action": "create", "rrule": "FREQ=MINUTELY", "target": { "op": "massmail:sendBatch", "params": { "id": "ml1" } }, "name": "massmail ml1" }))
        .unwrap();
    let id = g["id"].as_str().unwrap().to_string();
    assert_eq!(h.k.borrow().generators[&id]["identity"], "acct-author");
    h.generator(&json!({ "action": "update", "id": id, "state": "resting" }))
        .unwrap();
    assert_eq!(
        h.generator(&json!({ "action": "list" })).unwrap()[0]["state"],
        "resting"
    );
    h.generator(&json!({ "action": "remove", "id": id }))
        .unwrap();
    assert!(h.k.borrow().generators.is_empty());
    assert_eq!(h.generator_requests.borrow().len(), 4);
    // the clock: set, and advancing on every reading
    let t = chrono::TimeZone::with_ymd_and_hms(&chrono::Utc, 2026, 12, 7, 9, 30, 0).unwrap();
    h.set_now(t);
    h.set_tick(chrono::Duration::milliseconds(500));
    assert_eq!(h.now(), t);
    assert_eq!(h.now(), t + chrono::Duration::milliseconds(500));
    // cancelCampaign: 50 per call, `more` while queued mails are left
    released(&h);
    for chunk in 0..2 {
        let items: Vec<Value> = (0..30).map(|i| item(&format!("c{chunk}-{i}"))).collect();
        send(&h, items).unwrap();
    }
    let r = h
        .call(
            "mail:cancelCampaign",
            &json!({ "mailbox": "mb1", "campaign": "ml1" }),
        )
        .unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(50), Some(true))
    );
    let r = h
        .call(
            "mail:cancelCampaign",
            &json!({ "mailbox": "mb1", "campaign": "ml1" }),
        )
        .unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(10), Some(false))
    );
    // an unknown operation fails
    assert_eq!(
        err_id(&h.call("mail:nope", &json!({})).unwrap_err()),
        "module.unknown_operation"
    );
}

// Approval and hand-over.

/// A mailing with the list `csv` loaded, set up by `setup` (assets) before its mails are checked,
/// checked completely and approved by the author.
fn approved_with(h: &Fake, params: &Value, csv: &str, setup: impl Fn(&Fake, &str)) -> String {
    let id = create_mailing(h, params).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    setup(h, &id);
    let up = h.upload(csv.as_bytes());
    load_recipients(h, &json!({ "id": id, "upload": up })).unwrap();
    prepared(h, &id);
    let n = h.attrs(&id, MAILING)["rows"].clone();
    approve(h, &json!({ "id": id, "count": n })).unwrap();
    id
}

/// A mailing of `n` recipients, checked and approved.
fn approved_n(h: &Fake, n: usize) -> String {
    approved_with(h, &mailing_params(), &list_of(n), |_, _| {})
}

/// The row of a mailing with this `seq`.
fn row_at(h: &Fake, id: &str, seq: u64) -> String {
    deliveries(h)
        .into_iter()
        .find(|d| {
            let a = h.attrs(d, DELIVERY);
            a["mailingId"] == json!(id) && a["seq"] == json!(seq)
        })
        .unwrap()
}

/// `sendBatch` as one order, with further parameters.
fn batch(h: &Fake, id: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({ "id": id });
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    h.job(|h| send_batch(h, &p))
}

/// The keys of the items of every `mail:sendRendered`, call by call.
fn keys_sent(h: &Fake) -> Vec<Vec<String>> {
    h.calls_of("mail:sendRendered")
        .iter()
        .map(|c| {
            c["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["key"].as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

/// An asset with content and file name, linked to the mailing.
fn file_asset(h: &Fake, id: &str, owner: &str, name: &str, role: &str, bytes: &[u8]) {
    asset(
        h,
        id,
        owner,
        "mailing",
        name,
        role,
        bytes,
        "application/pdf",
        Some(name),
    );
}

#[test]
fn approve_sets_dispatcher_and_sender_and_fingerprints_the_rows() {
    let h = Fake::new();
    let id = rendered(&h);
    // without the right to create mails at the mailbox: no approval nobody could hand over
    h.deny("mb1:create@mail:Mail");
    let e = approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_sender");
    assert_eq!(status("massmail.not_sender"), 409);
    h.denied.borrow_mut().clear();
    // the first value that is set decides, even if a later one is an address
    set_attr(&h, "mb1", "mail:Mailbox", "sendFrom", json!("login"));
    let e = approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.no_sender");
    assert_eq!(status("massmail.no_sender"), 422);
    h.k.borrow_mut()
        .objects
        .get_mut("mb1")
        .unwrap()
        .parts
        .get_mut("mail:Mailbox")
        .unwrap()
        .remove("sendFrom");
    assert!(h.of_type(APPROVAL).is_empty());
    let r = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap();
    assert_eq!(
        (r["approved"].as_u64(), r["dispatcher"].as_str()),
        (Some(2), Some("acct-author")),
        "{r}"
    );
    // the generator: once a minute, sendBatch of this mailing, in the approver's identity
    let g = r["generator"].as_str().unwrap().to_string();
    assert_eq!(
        *h.generator_requests.borrow(),
        vec![
            json!({ "action": "create", "rrule": "FREQ=MINUTELY", "target": { "op": "massmail:sendBatch", "params": { "id": id } }, "name": format!("massmail {id}") })
        ]
    );
    assert_eq!(h.k.borrow().generators[&g]["identity"], "acct-author");
    assert_eq!(h.attrs(&id, MAILING)["generator"], json!(g));
    // the approval and the mailing: two objects (the link is the approval's)
    assert_eq!(*h.last_writes.borrow(), 2);
    let m = h.attrs(&id, MAILING);
    assert_eq!(m["dispatcher"], "acct-author");
    assert_eq!(m["sender"], "vorstand@example.org");
    assert_eq!(m["handedSeq"], 0);
    assert_eq!(m["approvedAt"], m["approvedAt"].clone());
    let ap = h.attrs(&h.of_type(APPROVAL)[0], APPROVAL);
    assert_eq!(ap["at"], m["approvedAt"]);
    assert_eq!(ap["fingerprint"], m["renderedHash"]);
    // the block of the two rows: [seq, id, partsHash] in the order of seq
    let rows: Vec<Value> = (1..=2)
        .map(|s| {
            let d = row_at(&h, &id, s);
            json!([s, d, h.attrs(&d, DELIVERY)["partsHash"]])
        })
        .collect();
    assert_eq!(
        ap["rowHashes"],
        json!([sha256_hex(Value::Array(rows).to_string().as_bytes())])
    );
    // nothing queued, no row written
    assert!(h.calls.borrow().is_empty());
    assert_eq!(by_status(&h, "rendered").len(), 2);
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.not_approvable"
    );
}

#[test]
fn approve_refuses_missing_rows_and_a_list_being_loaded() {
    // a row deleted past the hook
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    while check(&h, &id).unwrap()["left"] != 0 {}
    let gone = row_at(&h, &id, 12);
    h.k.borrow_mut().objects.remove(&gone);
    for count in [29, 30] {
        let e = approve(&h, &json!({ "id": id, "count": count })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed", "{count}");
        assert!(e.contains("\"seq\":12"), "{e}");
    }
    // a second row under a number that is there
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(3));
    check(&h, &id).unwrap();
    let d = row_at(&h, &id, 2);
    let a = h.attrs(&d, DELIVERY);
    h.put("twin", "r1", DELIVERY, Value::Object(a));
    let e = approve(&h, &json!({ "id": id, "count": 4 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    // a list being loaded
    let h = Fake::new();
    let id = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(list_of(50).as_bytes());
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let e = approve(&h, &json!({ "id": id, "count": 50 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.loading");
    assert!(h.of_type(APPROVAL).is_empty());
}

#[test]
fn the_approval_holds_one_fingerprint_per_block_of_20() {
    for (n, blocks) in [(1, 1), (20, 1), (21, 2), (45, 3)] {
        let h = Fake::new();
        let id = approved_n(&h, n);
        let ap = h.attrs(&h.of_type(APPROVAL)[0], APPROVAL);
        let hashes = ap["rowHashes"].as_array().unwrap().clone();
        assert_eq!(hashes.len(), blocks, "{n}");
        // the last block holds the rows after the last full one
        let last: Vec<Value> = ((blocks as u64 - 1) * 20 + 1..=n as u64)
            .map(|s| {
                let d = row_at(&h, &id, s);
                json!([s, d, h.attrs(&d, DELIVERY)["partsHash"]])
            })
            .collect();
        assert_eq!(
            hashes[blocks - 1],
            json!(sha256_hex(Value::Array(last).to_string().as_bytes())),
            "{n}"
        );
    }
}

#[test]
fn send_batch_is_for_the_dispatcher_of_an_approved_mailing() {
    let h = Fake::new();
    let id = rendered(&h);
    // not approved: no dispatcher yet
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_dispatcher"
    );
    assert_eq!(status("massmail.not_dispatcher"), 404);
    set_attr(&h, &id, MAILING, "dispatcher", json!("acct-author"));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    // approved past the module (the hook refuses that in the kernel): no approval
    for (k, v) in [("status", "approved"), ("approvedBy", "acct-author")] {
        set_attr(&h, &id, MAILING, k, json!(v));
    }
    set_attr(&h, &id, MAILING, "sender", json!("vorstand@example.org"));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    // approved by the module
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    *h.me.borrow_mut() = "acct-other".into();
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_dispatcher"
    );
    *h.me.borrow_mut() = "acct-author".into();
    let ap = h.of_type(APPROVAL)[0].clone();
    let keep = h.attrs(&ap, APPROVAL);
    // an approval of another fingerprint, or without the fingerprints of the rows
    set_attr(&h, &ap, APPROVAL, "fingerprint", json!("x"));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    set_attr(
        &h,
        &ap,
        APPROVAL,
        "fingerprint",
        keep["fingerprint"].clone(),
    );
    set_attr(&h, &ap, APPROVAL, "rowHashes", json!([]));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    set_attr(&h, &ap, APPROVAL, "rowHashes", keep["rowHashes"].clone());
    // two approvals of the mailing (past the hook)
    h.put("ap2", "r1", APPROVAL, Value::Object(keep.clone()));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    h.k.borrow_mut().objects.remove("ap2");
    // the dispatcher written past the module is not the approver
    set_attr(&h, &id, MAILING, "approvedBy", json!("acct-other"));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_approved"
    );
    set_attr(&h, &id, MAILING, "approvedBy", json!("acct-author"));
    assert!(h.calls.borrow().is_empty());
    batch(&h, &id, json!({})).unwrap();
    assert_eq!(h.calls_of("mail:sendRendered").len(), 1);
}

#[test]
fn one_package_moves_the_pointer_and_writes_no_row() {
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    let rows_before: Vec<_> = deliveries(&h)
        .iter()
        .map(|d| h.attrs(d, DELIVERY))
        .collect();
    let r = batch(&h, &id, json!({})).unwrap();
    // one object written: the mailing
    assert_eq!(*h.last_writes.borrow(), 1);
    assert_eq!(
        (
            r["handed"].as_u64(),
            r["existing"].as_u64(),
            r["failed"].as_u64(),
            r["handedSeq"].as_u64(),
            r["rows"].as_u64(),
            r["more"].as_bool(),
            r["status"].as_str()
        ),
        (
            Some(2),
            Some(0),
            Some(0),
            Some(2),
            Some(2),
            Some(false),
            Some("approved")
        ),
        "{r}"
    );
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["handedSeq"].as_u64(), m["status"].as_str()),
        (Some(2), Some("approved"))
    );
    assert!(m["handedAt"].is_string());
    let rows_after: Vec<_> = deliveries(&h)
        .iter()
        .map(|d| h.attrs(d, DELIVERY))
        .collect();
    assert_eq!(rows_before, rows_after);
    // the call
    let calls = h.calls_of("mail:sendRendered");
    assert_eq!(calls.len(), 1);
    let p = &calls[0];
    assert_eq!(
        (
            p["mailbox"].as_str(),
            p["campaign"].as_str(),
            p["fromName"].as_str()
        ),
        (Some("mb1"), Some(id.as_str()), Some("Example Club"))
    );
    assert_eq!(
        p["headers"],
        json!([["X-SES-CONFIGURATION-SET", "massmail"]])
    );
    assert!(p.get("attachments").is_none());
    let items = p["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (i, it) in items.iter().enumerate() {
        let d = row_at(&h, &id, i as u64 + 1);
        let a = h.attrs(&d, DELIVERY);
        assert_eq!(it["key"], json!(d));
        assert_eq!(it["subject"], a["subject"]);
        assert!(it["parts"]["text"].is_string() && it["parts"]["html"].is_string());
        // the image as base64 of its bytes
        let img = &it["parts"]["images"][0];
        assert_eq!(img["mediaType"], "image/png");
        assert_eq!(
            B64.decode(img["data"].as_str().unwrap()).unwrap(),
            ex("letterhead/logo.png")
        );
        // the tags: exactly campaign and key of the call
        assert_eq!(
            it["headers"],
            json!([[
                "X-SES-MESSAGE-TAGS",
                format!("massmail-mailing={id}, massmail-delivery={d}")
            ]])
        );
        for v in [id.as_str(), d.as_str()] {
            assert!(entry::tag_value_ok(v) && !v.contains('|'), "{v}");
        }
        // the result names the mail
        assert_eq!(r["results"][i]["delivery"], json!(d));
        assert_eq!(r["results"][i]["seq"], i as u64 + 1);
        assert!(r["results"][i]["mail"].is_string() && r["results"][i]["messageId"].is_string());
    }
    let bob = &items[1];
    assert_eq!(bob["to"], json!(["bob@example.org"]));
    assert_eq!(bob["cc"], json!(["carla@example.org", "dora@example.org"]));
    assert!(items[0].get("cc").is_none());
    assert_eq!(h.k.borrow().mails.len(), 2);
    // all handed over: nothing more, mail is not called
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["handed"].as_u64()),
        (Some(false), Some(0))
    );
    assert_eq!(h.calls_of("mail:sendRendered").len(), 1);
    assert_eq!(*h.last_writes.borrow(), 0);
    // the rows count as handed over
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (
            p["handedSeq"].as_u64(),
            p["handed"].as_u64(),
            p["dispatcher"].as_str()
        ),
        (Some(2), Some(2), Some("acct-author")),
        "{p}"
    );
}

#[test]
fn send_batch_limits_its_package() {
    let h = Fake::new();
    let id = approved_n(&h, 45);
    for bad in [json!(21), json!(0), json!("5")] {
        assert_eq!(
            err_id(&batch(&h, &id, json!({ "limit": bad })).unwrap_err()),
            "massmail.bad_params",
            "{bad}"
        );
    }
    for k in ["giveUp", "resume"] {
        for v in [json!("true"), json!(1)] {
            assert_eq!(
                err_id(&batch(&h, &id, json!({ k: v })).unwrap_err()),
                "massmail.bad_params"
            );
        }
    }
    assert!(h.calls.borrow().is_empty());
    // 20 by default, fewer if asked; giveUp and resume false are no request
    assert_eq!(
        batch(&h, &id, json!({ "giveUp": false, "resume": false })).unwrap()["handedSeq"],
        20
    );
    assert_eq!(
        batch(&h, &id, json!({ "limit": 7 })).unwrap()["handedSeq"],
        27
    );
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(45), Some(false))
    );
    let sizes: Vec<usize> = keys_sent(&h).iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![20, 7, 18]);
    // every row once, in the order of seq
    let all: Vec<String> = keys_sent(&h).concat();
    let want: Vec<String> = (1..=45).map(|s| row_at(&h, &id, s)).collect();
    assert_eq!(all, want);

    // an attachment of 400 KB goes with every mail: at most 3 per package (2 097 152 bytes)
    let h = Fake::new();
    let id = approved_with(&h, &mailing_params(), &list_of(7), |h, id| {
        file_asset(
            h,
            "att1",
            id,
            "agenda.pdf",
            "attachment",
            &vec![7u8; 400_000],
        );
    });
    while batch(&h, &id, json!({})).unwrap()["more"] == true {}
    let sizes: Vec<usize> = keys_sent(&h).iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![3, 3, 1]);
    for c in h.calls_of("mail:sendRendered") {
        assert_eq!(c["attachments"], json!(["att1"]));
    }
    let bytes = h.attrs(&row_at(&h, &id, 1), DELIVERY)["bytes"]
        .as_u64()
        .unwrap() as usize;
    assert!(
        3 * bytes <= MAIL_MAX_BYTES && 4 * bytes > MAIL_MAX_BYTES,
        "{bytes}"
    );

    // the time budget ends a package early, with at least one mail
    let h = Fake::new();
    let id = approved_n(&h, 10);
    h.set_tick(chrono::Duration::seconds(1));
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(r["handedSeq"], 2, "{r}");
    h.set_tick(chrono::Duration::seconds(5));
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(r["handedSeq"], 3, "{r}");
}

#[test]
fn a_package_holds_rows_of_one_file() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let csv = format!(
        "{HEADER};datei\na@example.org;;A;N;;1;a.pdf\nb@example.org;;B;N;;1;b.pdf\nc@example.org;;C;N;;1;\nd@example.org;;D;N;;1;a.pdf\ne@example.org;;E;N;;1;b.pdf\n"
    );
    let id = approved_with(&h, &p, &csv, |h, id| {
        file_asset(h, "fa", id, "a.pdf", "file", b"%PDF a");
        file_asset(h, "fb", id, "b.pdf", "file", b"%PDF b");
        file_asset(h, "att", id, "agenda.pdf", "attachment", b"%PDF agenda");
    });
    while batch(&h, &id, json!({})).unwrap()["more"] == true {}
    let calls = h.calls_of("mail:sendRendered");
    let shape: Vec<(usize, Value)> = calls
        .iter()
        .map(|c| {
            (
                c["items"].as_array().unwrap().len(),
                c["attachments"].clone(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            (1, json!(["att"])),
            (2, json!(["att", "fa"])),
            (2, json!(["att", "fb"])),
        ]
    );
    // the rows of one package name the same file
    for c in &calls {
        let files: Vec<Value> = c["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                h.attrs(i["key"].as_str().unwrap(), DELIVERY)
                    .get("file")
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect();
        assert!(files.windows(2).all(|w| w[0] == w[1]), "{files:?}");
    }
}

#[test]
fn a_test_mailing_keeps_its_tags() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["redirectTo"] = json!("test@example.org");
    let id = approved_with(
        &h,
        &p,
        &String::from_utf8(ex("recipients.csv")).unwrap(),
        |_, _| {},
    );
    batch(&h, &id, json!({})).unwrap();
    let it = &h.calls_of("mail:sendRendered")[0]["items"][1];
    let d = row_at(&h, &id, 2);
    assert_eq!(it["to"], json!(["test@example.org"]));
    assert!(it.get("cc").is_none());
    assert!(
        it["subject"]
            .as_str()
            .unwrap()
            .starts_with("[TEST to bob@example.org, carla@example.org, dora@example.org] ")
    );
    assert_eq!(
        it["headers"],
        json!([
            [
                "X-SES-MESSAGE-TAGS",
                format!("massmail-mailing={id}, massmail-delivery={d}")
            ],
            [
                "X-Massmail-Original-Recipients",
                "bob@example.org, carla@example.org, dora@example.org"
            ]
        ])
    );
    // without sesConfigurationSet neither the header of the call nor the tags
    let h = Fake::new();
    let mut p = mailing_params();
    p["sesConfigurationSet"] = Value::Null;
    let id = approved_with(
        &h,
        &p,
        &String::from_utf8(ex("recipients.csv")).unwrap(),
        |_, _| {},
    );
    batch(&h, &id, json!({})).unwrap();
    let c = &h.calls_of("mail:sendRendered")[0];
    assert!(c.get("headers").is_none());
    assert!(
        c["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i.get("headers").is_none())
    );
}

#[test]
fn results_of_mail_fail_rows_and_count_existing_mails() {
    // an entry mail refused: that row fails, the pointer moves over the whole package
    let h = Fake::new();
    let id = approved_n(&h, 3);
    h.answer(
        "mail:sendRendered",
        Ok(json!({ "results": [
            { "id": "mailA", "messageId": "a@x" },
            { "error": { "error_id": "mail.item_too_large", "description": "the item is larger than 2 097 152 bytes", "status": 400 } },
            { "id": "mailC", "messageId": "c@x" },
        ] })),
    );
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (
            r["handed"].as_u64(),
            r["failed"].as_u64(),
            r["handedSeq"].as_u64()
        ),
        (Some(2), Some(1), Some(3)),
        "{r}"
    );
    assert_eq!(*h.last_writes.borrow(), 2);
    let a = h.attrs(&row_at(&h, &id, 2), DELIVERY);
    assert_eq!(a["status"], "failed");
    assert_eq!(
        a["error"],
        "mail.item_too_large: the item is larger than 2 097 152 bytes"
    );
    assert_eq!(r["results"][1]["error"]["error_id"], "mail.item_too_large");
    assert_eq!(r["results"][0]["mail"], "mailA");
    assert_eq!(by_status(&h, "failed").len(), 1);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (
            p["handedSeq"].as_u64(),
            p["handed"].as_u64(),
            p["deliveries"]["failed"].as_u64(),
            p["deliveries"]["rendered"].as_u64()
        ),
        (Some(3), Some(2), Some(1), Some(2)),
        "{p}"
    );

    // a key queued before (the dispatcher called mail directly): existing, no row written
    let h = Fake::new();
    let id = approved_n(&h, 2);
    let first = row_at(&h, &id, 1);
    let own = h
        .call(
            "mail:sendRendered",
            &json!({ "mailbox": "mb1", "campaign": id, "items": [{ "key": first, "to": ["x@example.org"], "subject": "own", "parts": { "text": "own" } }] }),
        )
        .unwrap();
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (
            r["handed"].as_u64(),
            r["existing"].as_u64(),
            r["handedSeq"].as_u64()
        ),
        (Some(2), Some(1), Some(2)),
        "{r}"
    );
    assert_eq!(r["results"][0]["mail"], own["results"][0]["id"]);
    assert_eq!(r["results"][0]["sendStatus"], "queued");
    assert_eq!(*h.last_writes.borrow(), 1);
    assert_eq!(by_status(&h, "rendered").len(), 2);

    // an answer without one result per entry
    let h = Fake::new();
    let id = approved_n(&h, 2);
    for wrong in [
        json!({ "results": [{ "id": "m" }] }),
        json!({}),
        json!({ "results": [{ "id": "m" }, {}] }),
    ] {
        h.answer("mail:sendRendered", Ok(wrong.clone()));
        let e = batch(&h, &id, json!({})).unwrap_err();
        assert_eq!(err_id(&e), "massmail.bad_answer", "{wrong}");
    }
    assert_eq!(status("massmail.bad_answer"), 422);
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 0);
}

#[test]
fn a_failed_call_changes_nothing_and_is_repeated_with_the_same_keys() {
    let h = Fake::new();
    let id = approved_n(&h, 5);
    let before = h.attrs(&id, MAILING);
    h.answer(
        "mail:sendRendered",
        Err(error("module.timeout", "too slow", json!({}))),
    );
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "module.timeout");
    assert_eq!(h.attrs(&id, MAILING), before);
    assert_eq!(by_status(&h, "rendered").len(), 5);
    assert!(h.k.borrow().mails.is_empty());
    batch(&h, &id, json!({})).unwrap();
    let keys = keys_sent(&h);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);
    assert_eq!(h.k.borrow().mails.len(), 5);
}

#[test]
fn a_mailing_changed_meanwhile_fails_the_order() {
    let h = Fake::new();
    let id = approved_n(&h, 3);
    let m = id.clone();
    // a second order writes the mailing while the call runs
    h.during_call("mail:sendRendered", move |h| {
        h.k.borrow_mut().objects.get_mut(&m).unwrap().version += 1;
    });
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    // undone, the mails as well
    assert!(h.k.borrow().mails.is_empty());
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 0);
}

#[test]
fn a_change_after_the_approval_hands_nothing_over() {
    let attachment = |h: &Fake, id: &str| {
        file_asset(h, "att1", id, "agenda.pdf", "attachment", b"%PDF agenda");
    };
    let fresh = || {
        let h = Fake::new();
        let id = approved_with(
            &h,
            &mailing_params(),
            &String::from_utf8(ex("recipients.csv")).unwrap(),
            attachment,
        );
        (h, id)
    };
    type Change<'a> = (&'a str, Box<dyn Fn(&Fake)>);
    let changes: Vec<Change> = vec![
        (
            "letterhead",
            Box::new(|h| {
                set_attr(
                    h,
                    "lh1",
                    LETTERHEAD,
                    "html",
                    json!("<html><body><p>neu</p>{{ content }}</body></html>"),
                )
            }),
        ),
        (
            "image",
            Box::new(|h| {
                let mut png = ex("letterhead/logo.png");
                png.push(0);
                h.k.borrow_mut().objects.get_mut("as0").unwrap().content =
                    Some((png, "image/png".into()));
            }),
        ),
        (
            "attachment",
            Box::new(|h| {
                h.k.borrow_mut().objects.get_mut("att1").unwrap().content =
                    Some((b"%PDF other".to_vec(), "application/pdf".into()));
            }),
        ),
        (
            "sender",
            Box::new(|h| {
                set_attr(
                    h,
                    "mb1",
                    "mail:Mailbox",
                    "sendFrom",
                    json!("news@example.org"),
                )
            }),
        ),
        (
            "no sender",
            Box::new(|h| set_attr(h, "mb1", "mail:Mailbox", "account", json!("login"))),
        ),
        (
            "media type of an attachment",
            Box::new(|h| {
                h.k.borrow_mut().objects.get_mut("att1").unwrap().content =
                    Some((b"%PDF agenda".to_vec(), "text/plain".into()));
            }),
        ),
        (
            "sender name",
            Box::new(|h| {
                let id = h.of_type(MAILING)[0].clone();
                set_attr(h, &id, MAILING, "fromName", json!("Someone else"));
            }),
        ),
        (
            "reply address",
            Box::new(|h| {
                let id = h.of_type(MAILING)[0].clone();
                set_attr(h, &id, MAILING, "replyTo", json!(["other@example.org"]));
            }),
        ),
    ];
    for (what, change) in changes {
        let (h, id) = fresh();
        change(&h);
        let e = batch(&h, &id, json!({})).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed", "{what}: {e}");
        assert!(h.calls.borrow().is_empty(), "{what}");
        assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 0, "{what}");
    }
    // set back, it goes on
    let (h, id) = fresh();
    let keep = h.attrs("lh1", LETTERHEAD)["html"].clone();
    set_attr(
        &h,
        "lh1",
        LETTERHEAD,
        "html",
        json!("<html><body>{{ content }}</body></html>"),
    );
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.changed"
    );
    set_attr(&h, "lh1", LETTERHEAD, "html", keep);
    batch(&h, &id, json!({})).unwrap();
}

#[test]
fn rows_changed_past_the_hook_hand_nothing_over() {
    let link = |h: &Fake, d: &str, id: &str| {
        h.k.borrow_mut()
            .objects
            .get_mut(d)
            .unwrap()
            .refs
            .insert("mailing".into(), vec![id.into()]);
    };
    type Tamper<'a> = (&'a str, Box<dyn Fn(&Fake, &str)>);
    let tampers: Vec<Tamper> = vec![
        (
            "deleted",
            Box::new(|h, id| {
                let d = row_at(h, id, 5);
                h.k.borrow_mut().objects.remove(&d);
            }),
        ),
        (
            "second row under a number",
            Box::new(move |h, id| {
                let a = h.attrs(&row_at(h, id, 7), DELIVERY);
                h.put("twin", "r1", DELIVERY, Value::Object(a));
                link(h, "twin", id);
            }),
        ),
        (
            "replaced under the same number with a matching partsHash",
            Box::new(move |h, id| {
                let gone = row_at(h, id, 3);
                let mut a = h.attrs(&gone, DELIVERY);
                h.k.borrow_mut().objects.remove(&gone);
                let mut values: Value =
                    serde_json::from_str(a["values"].as_str().unwrap()).unwrap();
                values["to"] = json!("someone.else@example.org");
                let row: recipients::Row = values
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                    .collect();
                let m = mailing::load(h, id, true).unwrap();
                let t = mailing::template(&m).unwrap();
                let inp = entry::inputs(h, &m, true).unwrap();
                let e = entry::build(h, &m, &t, &inp, &row, "swapped").unwrap();
                a.insert("values".into(), json!(values.to_string()));
                a.insert("partsHash".into(), json!(e.parts_hash));
                a.insert("bytes".into(), json!(e.size));
                a.insert("subject".into(), json!(e.subject));
                h.put("swapped", "r1", DELIVERY, Value::Object(a));
                link(h, "swapped", id);
            }),
        ),
        (
            "partsHash replaced",
            Box::new(|h, id| {
                set_attr(
                    h,
                    &row_at(h, id, 4),
                    DELIVERY,
                    "partsHash",
                    json!("0".repeat(64)),
                )
            }),
        ),
        (
            "two rows swapped",
            Box::new(|h, id| {
                let (a, b) = (row_at(h, id, 2), row_at(h, id, 3));
                set_attr(h, &a, DELIVERY, "seq", json!(3));
                set_attr(h, &b, DELIVERY, "seq", json!(2));
            }),
        ),
    ];
    for (what, tamper) in &tampers {
        let h = Fake::new();
        let id = approved_n(&h, 30);
        tamper(&h, &id);
        let e = batch(&h, &id, json!({})).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed", "{what}: {e}");
        assert!(h.calls.borrow().is_empty(), "{what}");
    }
    // the same for a row of the block already handed over
    for (what, tamper) in &tampers {
        let h = Fake::new();
        let id = approved_n(&h, 30);
        batch(&h, &id, json!({ "limit": 10 })).unwrap();
        tamper(&h, &id);
        let e = batch(&h, &id, json!({ "limit": 5 })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed", "handed, {what}: {e}");
        assert_eq!(h.calls_of("mail:sendRendered").len(), 1, "{what}");
    }
    // an extra row with a new number is found in its block
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let mut a = h.attrs(&row_at(&h, &id, 30), DELIVERY);
    a.insert("seq".into(), json!(31));
    h.put("extra", "r1", DELIVERY, Value::Object(a));
    link(&h, "extra", &id);
    batch(&h, &id, json!({})).unwrap();
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    assert!(e.contains("\"seq\":31"), "{e}");
    assert_eq!(h.calls_of("mail:sendRendered").len(), 1);
    // a row no longer rendered
    let h = Fake::new();
    let id = approved_n(&h, 3);
    set_attr(
        &h,
        &row_at(&h, &id, 1),
        DELIVERY,
        "status",
        json!("pending"),
    );
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.changed"
    );
}

#[test]
fn a_package_is_checked_against_every_block_it_comes_from() {
    let h = Fake::new();
    let id = approved_n(&h, 45);
    // the first row fails at mail: before the pointer it does not change the block
    let mut results =
        vec![json!({ "error": { "error_id": "mail.bad_params", "description": "x" } })];
    results
        .extend((1..15).map(|i| json!({ "id": format!("m{i}"), "messageId": format!("m{i}@x") })));
    h.answer("mail:sendRendered", Ok(json!({ "results": results })));
    batch(&h, &id, json!({ "limit": 15 })).unwrap();
    assert_eq!(h.attrs(&row_at(&h, &id, 1), DELIVERY)["status"], "failed");
    // seq 16 to 30 cross from block 1 into block 2: a change in either stops the package
    for (seq, block) in [(3u64, 1u64), (25, 2)] {
        let d = row_at(&h, &id, seq);
        let keep = h.attrs(&d, DELIVERY)["partsHash"].clone();
        set_attr(&h, &d, DELIVERY, "partsHash", json!("f".repeat(64)));
        let e = batch(&h, &id, json!({ "limit": 15 })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed");
        assert!(e.contains(&format!("\"block\":{block}")), "{e}");
        set_attr(&h, &d, DELIVERY, "partsHash", keep);
    }
    // read: the two blocks, 40 rows
    let before = h.reads_of(DELIVERY);
    let r = batch(&h, &id, json!({ "limit": 15 })).unwrap();
    assert_eq!(r["handedSeq"], 30);
    assert_eq!(h.reads_of(DELIVERY) - before, 40);
    // the last block ends at the last row
    let before = h.reads_of(DELIVERY);
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(45), Some(false))
    );
    assert_eq!(h.reads_of(DELIVERY) - before, 25);
}

#[test]
fn parts_hash_is_the_same_when_checked_and_when_handed_over() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let csv = format!("{HEADER};datei\na@example.org;b@example.org;Ä;N;;1;plan.pdf\n");
    let id = approved_with(&h, &p, &csv, |h, id| {
        file_asset(h, "f1", id, "plan.pdf", "file", b"%PDF plan");
    });
    let d = row_at(&h, &id, 1);
    let checked = h.attrs(&d, DELIVERY)["partsHash"].clone();
    // built again as the carrier, as sendBatch does
    let m = mailing::load(&h, &id, true).unwrap();
    let t = mailing::template(&m).unwrap();
    let inp = entry::inputs(&h, &m, true).unwrap();
    let row = mailing::delivery_values(&h.attrs(&d, DELIVERY));
    assert_eq!(
        json!(entry::build(&h, &m, &t, &inp, &row, &d).unwrap().parts_hash),
        checked
    );
    batch(&h, &id, json!({})).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 1);
}

#[test]
fn after_cancel_nothing_is_handed_over() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    batch(&h, &id, json!({})).unwrap();
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (
            r["status"].as_str(),
            r["handedSeq"].as_u64(),
            r["more"].as_bool()
        ),
        (Some("cancelled"), Some(20), Some(true)),
        "{r}"
    );
    assert_eq!(*h.last_writes.borrow(), 1);
    // the first call did not call mail; the generator is still there
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    assert!(h.attrs(&id, MAILING)["generator"].is_string());
    // sendBatch of a cancelled mailing only cancels at mail, and never hands over
    let sent = h.calls_of("mail:sendRendered").len();
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (
            r["status"].as_str(),
            r["cancelled"].as_u64(),
            r["more"].as_bool()
        ),
        (Some("cancelled"), Some(20), Some(false)),
        "{r}"
    );
    assert_eq!(h.calls_of("mail:sendRendered").len(), sent);
    assert_eq!(h.calls_of("mail:cancelCampaign").len(), 1);
    assert!(
        h.k.borrow()
            .mails
            .values()
            .all(|m| m.send_status == "cancelled")
    );
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 20);
    // nothing left at mail: the generator is gone, and the attribute cleared
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    assert_eq!(*h.last_writes.borrow(), 1);
    // before any hand-over: nothing at mail, but the generator is left for a further call
    let h = Fake::new();
    let id = approved_n(&h, 2);
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], true);
}

// The stop in two steps: the first call writes only the mailing, every further one cancels at
// mail once and passes `more` on, until nothing is left.
#[test]
fn cancel_cancels_at_mail_on_every_further_call() {
    let h = Fake::new();
    let id = approved_n(&h, 120);
    for _ in 0..6 {
        batch(&h, &id, json!({})).unwrap();
    }
    assert_eq!(h.k.borrow().mails.len(), 120);
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(120), Some(true))
    );
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    let mut answers = vec![];
    loop {
        let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
        assert_eq!(*h.last_writes.borrow(), 0);
        answers.push((
            r["cancelled"].as_u64().unwrap(),
            r["more"].as_bool().unwrap(),
        ));
        if r["more"] == false {
            break;
        }
    }
    assert_eq!(answers, vec![(50, true), (50, true), (20, false)]);
    assert_eq!(h.calls_of("mail:cancelCampaign").len(), 3);
    assert!(
        h.calls_of("mail:cancelCampaign")
            .iter()
            .all(|c| *c == json!({ "mailbox": "mb1", "campaign": id }))
    );
    assert!(
        h.k.borrow()
            .mails
            .values()
            .all(|m| m.send_status == "cancelled")
    );
    // further calls change nothing and keep answering
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(0), Some(false))
    );
    // an error of mail passes on; the stop stands. Without the right to create mails at the
    // mailbox mail refuses everyone, the dispatcher too
    for who in ["acct-other", "acct-author"] {
        *h.me.borrow_mut() = who.into();
        h.deny("mb1:create@mail:Mail");
        let e = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap_err();
        assert_eq!(err_id(&e), "mail.not_sender", "{who}");
        assert_eq!(h.attrs(&id, MAILING)["status"], "cancelled");
        h.denied.borrow_mut().clear();
    }
    // with the right, a writer who is not the dispatcher may cancel at mail once it is cancelled
    *h.me.borrow_mut() = "acct-other".into();
    cancel(&h, &json!({ "id": id })).unwrap();
    // an answer of mail out of contract
    *h.me.borrow_mut() = "acct-author".into();
    h.answer("mail:cancelCampaign", Ok(json!({ "cancelled": 1 })));
    let e = cancel(&h, &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_answer");
    // a mailing never approved has nothing at mail: no call
    let h = Fake::new();
    let id = rendered(&h);
    cancel(&h, &json!({ "id": id })).unwrap();
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(0), Some(false))
    );
    assert!(h.calls.borrow().is_empty());
}

// The dispatcher may stop the mailing it hands over, also without write on it.
#[test]
fn the_dispatcher_may_cancel() {
    let h = Fake::new();
    let id = rendered(&h);
    // another person approves: dispatcher, with read on the mailing only
    *h.me.borrow_mut() = "acct-other".into();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    batch(&h, &id, json!({})).unwrap();
    h.deny("write@massmail:Mailing");
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["status"], "cancelled");
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(2), Some(false))
    );
    // anyone else without write is refused
    *h.me.borrow_mut() = "acct-author".into();
    assert_eq!(
        err_id(&cancel(&h, &json!({ "id": id })).unwrap_err()),
        "rights.denied"
    );
}

fn approval_hook(h: &Fake, on: &str, id: &str) -> Result<Value, String> {
    check_approval(
        h,
        &json!({ "phase": "before", "on": on, "type": APPROVAL, "id": id, "op": { "op": on, "id": id } }),
    )
}

// checkApproval: an approval stands only with the state approve writes; nobody but the carrier
// changes or deletes one.
#[test]
fn only_the_module_gives_an_approval() {
    let h = Fake::new();
    h.commit_hook(APPROVAL, "create", check_approval);
    h.hook(APPROVAL, "update", check_approval);
    h.hook(APPROVAL, "delete", check_approval);
    let id = rendered(&h);
    let create = |id: &str, fingerprint: &Value, at: &Value| {
        json!([
            { "op": "create", "ref": "a", "room": "r1", "types": { APPROVAL: { "mailingId": id, "count": 2, "fingerprint": fingerprint, "at": at, "rowHashes": [] } } },
            { "op": "link", "reference": LINK_APPROVAL, "from": "a", "to": id },
        ])
    };
    let fp = h.attrs(&id, MAILING)["renderedHash"].clone();
    let at = json!("2026-12-04T12:00:00Z");
    // at a draft
    let e = h.job(|h| h.order(&create(&id, &fp, &at))).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    assert!(h.of_type(APPROVAL).is_empty());
    // the approval of approve passes
    h.job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap();
    assert_eq!(h.of_type(APPROVAL).len(), 1);
    let m = h.attrs(&id, MAILING);
    // a second one, even matching the mailing
    let e = h
        .job(|h| h.order(&create(&id, &m["renderedHash"], &m["approvedAt"])))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    assert_eq!(h.of_type(APPROVAL).len(), 1);
    // changing or deleting it: only the carrier
    let ap = h.of_type(APPROVAL)[0].clone();
    for ops in [
        json!([{ "op": "update", "id": ap, "types": { APPROVAL: { "count": 3 } } }]),
        json!([{ "op": "delete", "id": ap }]),
    ] {
        let e = h.job(|h| h.order(&ops)).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{ops}");
    }
    assert_eq!(h.attrs(&ap, APPROVAL)["count"], 2);
    for on in ["update", "delete"] {
        *h.me.borrow_mut() = CARRIER.into();
        approval_hook(&h, on, &ap).unwrap();
        *h.me.borrow_mut() = "acct-other".into();
        assert_eq!(
            err_id(&approval_hook(&h, on, &ap).unwrap_err()),
            "massmail.module_only"
        );
    }
    *h.me.borrow_mut() = "acct-author".into();

    // a mailing in the approved state without an approval (forced past the hooks): an approval
    // must match it in fingerprint, time and approver
    let h2 = Fake::new();
    h2.commit_hook(APPROVAL, "create", check_approval);
    let id = rendered(&h2);
    let fp = h2.attrs(&id, MAILING)["renderedHash"].clone();
    for (k, v) in [
        ("status", json!("approved")),
        ("approvedBy", json!("acct-author")),
        ("approvedAt", at.clone()),
    ] {
        set_attr(&h2, &id, MAILING, k, v);
    }
    for (fp2, at2, who) in [
        (json!("other"), at.clone(), "acct-author"),
        (fp.clone(), json!("2026-12-04T12:00:01Z"), "acct-author"),
        (fp.clone(), at.clone(), "acct-other"),
    ] {
        *h2.me.borrow_mut() = who.into();
        let e = h2.job(|h| h.order(&create(&id, &fp2, &at2))).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{fp2} {at2} {who}");
    }
    *h2.me.borrow_mut() = "acct-author".into();
    h2.job(|h| h.order(&create(&id, &fp, &at))).unwrap();
    // without the link to its mailing
    let h3 = Fake::new();
    h3.commit_hook(APPROVAL, "create", check_approval);
    let id = rendered(&h3);
    for (k, v) in [
        ("status", json!("approved")),
        ("approvedBy", json!("acct-author")),
        ("approvedAt", at.clone()),
    ] {
        set_attr(&h3, &id, MAILING, k, v);
    }
    let fp = h3.attrs(&id, MAILING)["renderedHash"].clone();
    let only = json!([create(&id, &fp, &at)[0]]);
    assert_eq!(
        err_id(&h3.job(|h| h.order(&only)).unwrap_err()),
        "massmail.module_only"
    );
}

// Four eyes: the author is `createdBy`, which the hook demands at every create, and the account
// the kernel records as the creator; a mailing without `createdBy` is not approved with fourEyes.
#[test]
fn four_eyes_needs_a_known_author() {
    let h = Fake::new();
    h.hook(MAILING, "create", check_mailing);
    h.hook(MAILING, "update", check_mailing);
    // created past createMailing without createdBy: refused by the hook
    let ops = json!([{ "op": "create", "ref": "m", "room": "r1", "types": { MAILING: {
        "name": "x", "subject": "s", "body": "b", "to": ["a@example.org"], "fourEyes": true } } }]);
    assert_eq!(
        err_id(&h.job(|h| h.order(&ops)).unwrap_err()),
        "massmail.mailing_fixed"
    );
    assert!(h.of_type(MAILING).is_empty());

    let id = rendered(&h);
    set_attr(&h, &id, MAILING, "fourEyes", json!(true));
    assert_eq!(
        h.view(&id).unwrap()["created_by"],
        json!("acct-author"),
        "the creator as the kernel records it"
    );
    // no createdBy (forced past the hook): nobody approves with four eyes
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .get_mut(MAILING)
        .unwrap()
        .remove("createdBy");
    for who in ["acct-author", "acct-other"] {
        *h.me.borrow_mut() = who.into();
        assert_eq!(
            err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
            "massmail.four_eyes",
            "{who}"
        );
    }
    // createdBy naming someone else does not hide the creator the kernel recorded
    set_attr(&h, &id, MAILING, "createdBy", json!("acct-other"));
    *h.me.borrow_mut() = "acct-author".into();
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.four_eyes"
    );
    // nor the other way round
    *h.me.borrow_mut() = "acct-other".into();
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.four_eyes"
    );
    assert!(h.of_type(APPROVAL).is_empty());
    // the real author and another person
    set_attr(&h, &id, MAILING, "createdBy", json!("acct-author"));
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["approvedBy"], "acct-other");
}

// The kernel files a value under the type that defines the attribute, also when the operation
// names a subtype of the mailing or another type: the hook reads every type key, and attaching
// the type to another object counts as creating a mailing.
#[test]
fn the_hook_reads_every_type_key() {
    let h = Fake::new();
    h.subtype("x:Sub", MAILING);
    h.hook(MAILING, "create", check_mailing);
    h.hook(MAILING, "update", check_mailing);
    let id = rendered(&h);
    let attempts = [
        json!([{ "op": "update", "id": id, "types": { "x:Sub": {
            "status": "approved", "approvedBy": "acct-author", "dispatcher": "acct-author" } } }]),
        json!([{ "op": "update", "id": id, "types": { "x:Other": { "dispatcher": "acct-author" } } }]),
        json!([{ "op": "update", "id": id, "types": { "x:Sub": { "replyTo": ["Club <club@example.org>"] } } }]),
        json!([{ "op": "create", "ref": "n", "room": "r1", "types": { "x:Sub": {
            "name": "n", "status": "approved", "createdBy": "acct-author" } } }]),
        json!([{ "op": "attach", "id": "lh1", "type": MAILING, "values": {
            "name": "n", "status": "approved", "dispatcher": "acct-author", "createdBy": "acct-author" } }]),
        json!([{ "op": "attach", "id": "lh1", "type": "x:Sub", "values": { "name": "n" } }]),
    ];
    for ops in &attempts {
        let e = h.job(|h| h.order(ops)).unwrap_err();
        assert!(
            matches!(
                err_id(&e).as_str(),
                "massmail.mailing_fixed" | "massmail.bad_params"
            ),
            "{ops}: {e}"
        );
    }
    let a = h.attrs(&id, MAILING);
    assert_eq!(a["status"], "draft");
    assert!(a.get("dispatcher").is_none() && a.get("replyTo").is_none());
    assert!(part(&h.view("lh1").unwrap(), MAILING).is_none());
    assert_eq!(h.of_type(MAILING), vec![id.clone()]);
    // the same values under the mailing's own key are refused alike
    let own = json!([{ "op": "update", "id": id, "types": { MAILING: { "dispatcher": "acct-author" } } }]);
    assert_eq!(
        err_id(&h.job(|h| h.order(&own)).unwrap_err()),
        "massmail.mailing_fixed"
    );
    // a template value under a subtype key is an ordinary change; a type without attributes of
    // the mailing is not the hook's business
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { "x:Sub": { "subject": "Neu" } } }]))
    })
    .unwrap();
    assert_eq!(h.attrs(&id, MAILING)["subject"], "Neu");
    h.job(|h| {
        h.order(
            &json!([{ "op": "update", "id": id, "types": { "base:Tagged": { "tags": ["a"] } } }]),
        )
    })
    .unwrap();
}

// fromName and replyTo go with every package to `mail`, which refuses an address it cannot take:
// they are checked before anything is approved.
#[test]
fn sender_name_and_reply_addresses_are_checked_before_the_approval() {
    let h = Fake::new();
    for (k, v) in [
        ("replyTo", json!(["Club <club@example.org>"])),
        ("replyTo", json!(["no-at"])),
        ("replyTo", json!([" club@example.org"])),
        ("replyTo", json!([1])),
        ("fromName", json!("Example\nClub")),
        ("fromName", json!("x".repeat(2001))),
    ] {
        let mut p = mailing_params();
        p[k] = v.clone();
        let e = create_mailing(&h, &p).unwrap_err();
        assert_eq!(err_id(&e), "massmail.bad_params", "{k} {v}");
        let e: Value = serde_json::from_str(&e).unwrap();
        assert_eq!(e["params"]["param"], k, "{e}");
    }
    let mut p = mailing_params();
    p["replyTo"] = json!(["club@example.org", "board@example.org"]);
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    // the hook: the same rule for a direct write
    assert_eq!(
        err_id(
            &hook(
                &h,
                "update",
                &id,
                json!({ "replyTo": ["Club <club@example.org>"] })
            )
            .unwrap_err()
        ),
        "massmail.bad_params"
    );
    assert_eq!(
        err_id(&hook(&h, "update", &id, json!({ "fromName": "a\u{7}b" })).unwrap_err()),
        "massmail.bad_params"
    );
    hook(
        &h,
        "update",
        &id,
        json!({ "fromName": "Example Club", "replyTo": null }),
    )
    .unwrap();
    // a value written past the hook: neither checked nor approved
    let id = rendered(&h);
    set_attr(&h, &id, MAILING, "replyTo", json!(["no-at"]));
    assert_eq!(
        err_id(&h.job(|h| check(h, &id)).unwrap_err()),
        "massmail.bad_params"
    );
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.bad_params"
    );
    assert!(h.of_type(APPROVAL).is_empty());
}

// approve with autoSend false makes no generator; autoSend takes only a boolean.
#[test]
fn approve_without_auto_send_makes_no_generator() {
    let h = Fake::new();
    let id = rendered(&h);
    for v in [json!("false"), json!(1)] {
        let e = approve(&h, &json!({ "id": id, "count": 2, "autoSend": v })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.bad_params", "{v}");
    }
    assert!(h.of_type(APPROVAL).is_empty());
    let r = approve(&h, &json!({ "id": id, "count": 2, "autoSend": false })).unwrap();
    assert!(r.get("generator").is_none(), "{r}");
    assert!(h.generator_requests.borrow().is_empty());
    assert!(h.attrs(&id, MAILING).get("generator").is_none());
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert!(p.get("generator").is_none(), "{p}");
}

// A failed approval takes its generator with it.
#[test]
fn a_failed_approval_leaves_no_generator() {
    let h = Fake::new();
    let id = rendered(&h);
    // a write of the mailing meanwhile: the approval's order fails at its version
    let m = id.clone();
    h.during_call("generator", move |h| {
        h.k.borrow_mut().objects.get_mut(&m).unwrap().version += 1;
    });
    let e = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap_err();
    assert_eq!(err_id(&e), "version.changed", "{e}");
    assert_eq!(h.generator_requests.borrow().len(), 1);
    assert!(h.k.borrow().generators.is_empty());
    assert!(h.of_type(APPROVAL).is_empty());
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
}

// The media type of an attachment is part of the fingerprint of a mail.
#[test]
fn parts_hash_holds_the_media_type_of_an_attachment() {
    let h = Fake::new();
    let id = loaded(&h);
    file_asset(&h, "att1", &id, "agenda.pdf", "attachment", b"%PDF agenda");
    let row = |h: &Fake| {
        let m = mailing::load(h, &id, false).unwrap();
        let t = mailing::template(&m).unwrap();
        let inp = entry::inputs(h, &m, false).unwrap();
        let d = row_at(h, &id, 1);
        let values = mailing::delivery_values(&h.attrs(&d, DELIVERY));
        entry::build(h, &m, &t, &inp, &values, &d)
            .unwrap()
            .parts_hash
    };
    let before = row(&h);
    assert_eq!(row(&h), before);
    h.k.borrow_mut().objects.get_mut("att1").unwrap().content =
        Some((b"%PDF agenda".to_vec(), "application/octet-stream".into()));
    assert_ne!(row(&h), before);
}

// `mail` reads an attachment while the package is handed over: if it changed after the module
// hashed it, the order is aborted and the mails with it.
#[test]
fn an_attachment_changed_during_the_hand_over_aborts_it() {
    let h = Fake::new();
    let id = approved_with(
        &h,
        &mailing_params(),
        &String::from_utf8(ex("recipients.csv")).unwrap(),
        |h, id| file_asset(h, "att1", id, "agenda.pdf", "attachment", b"%PDF agenda"),
    );
    h.during_call("mail:sendRendered", |f| {
        let mut k = f.k.borrow_mut();
        let o = k.objects.get_mut("att1").unwrap();
        o.content = Some((b"%PDF other".to_vec(), "application/pdf".into()));
        o.version += 1;
    });
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed", "{e}");
    assert!(e.contains("att1"), "{e}");
    assert_eq!(h.calls_of("mail:sendRendered").len(), 1);
    assert!(h.k.borrow().mails.is_empty());
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 0);
}

// Every call that builds mails reads all assets of the mailing and its letterhead: their bytes
// are bounded, by the size the kernel gives before anything is read.
#[test]
fn the_assets_of_a_mailing_are_bounded_before_they_are_read() {
    let h = Fake::new();
    let id = loaded(&h);
    let big = vec![b'x'; 5 << 20];
    file_asset(&h, "big0", &id, "a.pdf", "attachment", &big);
    file_asset(&h, "big1", &id, "b.pdf", "attachment", &big);
    h.content_reads.borrow_mut().clear();
    let e = check(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "massmail.too_many_parts", "{e}");
    assert!(h.content_reads.borrow().contains_key("big0"));
    assert!(!h.content_reads.borrow().contains_key("big1"));
    assert_eq!(
        err_id(&preview(&h, &json!({ "id": id })).unwrap_err()),
        "massmail.too_many_parts"
    );
    // within the limit it goes on
    h.k.borrow_mut().objects.remove("big1");
    check(&h, &id).unwrap();

    // a per-row file above the size of a mail is not read
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    let csv = "to;cc;vorname;nachname;funktion;datum;datei\na@example.org;;A;N;;1;huge.pdf\n";
    let id = with_list(&h, &p, csv);
    file_asset(&h, "huge", &id, "huge.pdf", "file", &vec![0u8; 3 << 20]);
    check(&h, &id).unwrap();
    let a = h.attrs(&row_at(&h, &id, 1), DELIVERY);
    assert_eq!(a["status"], "renderFailed", "{a:?}");
    assert!(!h.content_reads.borrow().contains_key("huge"));
}

// At the hand-over, a mailbox the caller cannot read is a matter of rights, not a changed sender.
#[test]
fn an_unreadable_mailbox_is_not_reported_as_a_change() {
    let h = Fake::new();
    let id = approved_n(&h, 2);
    h.hidden.borrow_mut().insert("mb1".into());
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_readable", "{e}");
    assert!(h.calls.borrow().is_empty());
    h.hidden.borrow_mut().clear();
    batch(&h, &id, json!({})).unwrap();
}

// An error of the template or the assets at the hand-over names no row.
#[test]
fn a_template_that_cannot_be_built_names_no_row() {
    let h = Fake::new();
    let id = approved_n(&h, 2);
    set_attr(&h, &id, MAILING, "format", json!("pdf"));
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.render_failed", "{e}");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["params"]["cause"], "massmail.bad_template", "{v}");
    assert!(v["params"].get("delivery").is_none() && v["params"].get("line").is_none());
}

// The id of a mailing is used as the kernel writes it, whatever form the caller gave.
#[test]
fn rows_carry_the_id_as_the_kernel_writes_it() {
    let h = Fake::new();
    let id = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(&ex("recipients.csv"));
    load_recipients(&h, &json!({ "id": id.to_uppercase(), "upload": up })).unwrap();
    assert_ne!(id.to_uppercase(), id);
    assert!(
        deliveries(&h)
            .iter()
            .all(|d| h.attrs(d, DELIVERY)["mailingId"] == json!(id))
    );
}

/// A hook that refuses an attach unless it comes as the kernel gives it to hooks.
fn attach_as_the_kernel_gives_it(_: &dyn Host, p: &Value) -> Result<Value, String> {
    let op = &p["op"];
    if op["op"] == "attach"
        && (p["on"] != "create"
            || p["id"].as_str().is_none()
            || op.get("type").is_some()
            || op.get("values").is_some()
            || !op["types"].is_object())
    {
        return Err(error(
            "test.form",
            "not the kernel's form",
            json!({ "p": p }),
        ));
    }
    Ok(json!({}))
}

// Attaching a subtype to an object that is a mailing already changes that mailing: the kernel
// runs it as a create with the id of the object, and the rules of an update hold.
#[test]
fn attaching_a_subtype_to_a_mailing_follows_the_rules_of_an_update() {
    let setup = |h: &Fake| {
        h.subtype("x:Sub", MAILING);
        h.hook(MAILING, "create", attach_as_the_kernel_gives_it);
        h.hook(MAILING, "create", check_mailing);
        h.hook(MAILING, "update", check_mailing);
    };
    let attach = |id: &str, values: Value| json!([{ "op": "attach", "id": id, "type": "x:Sub", "values": values }]);
    let refused = |h: &Fake, ops: &Value| {
        let e = h.job(|h| h.order(ops)).unwrap_err();
        assert_eq!(err_id(&e), "massmail.mailing_fixed", "{ops}: {e}");
    };

    // a draft with four eyes: they cannot be switched off, the state cannot be written
    let h = Fake::new();
    setup(&h);
    let id = rendered(&h);
    set_attr(&h, &id, MAILING, "fourEyes", json!(true));
    for values in [
        json!({ "createdBy": "acct-author", "fourEyes": false }),
        json!({ "fourEyes": false }),
        json!({ "createdBy": "acct-author", "status": "draft", "renderedHash": "x" }),
        json!({ "createdBy": "acct-other" }),
    ] {
        refused(&h, &attach(&id, values));
    }
    let a = h.attrs(&id, MAILING);
    assert_eq!(a["fourEyes"], true);
    assert_eq!(a["createdBy"], "acct-author");
    assert_ne!(a.get("renderedHash"), Some(&json!("x")));
    // a template value of a draft is an ordinary change
    h.job(|h| h.order(&attach(&id, json!({ "subject": "Neu" }))))
        .unwrap();
    assert_eq!(h.attrs(&id, MAILING)["subject"], "Neu");

    // an approved mailing: neither its status nor its template change
    let h = Fake::new();
    setup(&h);
    let id = approved_n(&h, 2);
    let subject = h.attrs(&id, MAILING)["subject"].clone();
    for values in [
        json!({ "createdBy": "acct-author", "status": "draft" }),
        json!({ "status": "draft" }),
        json!({ "subject": "Neu" }),
        json!({ "createdBy": "acct-author", "subject": "Neu" }),
    ] {
        refused(&h, &attach(&id, values));
    }
    let a = h.attrs(&id, MAILING);
    assert_eq!(
        (a["status"].clone(), a["subject"].clone()),
        (json!("approved"), subject)
    );

    // a cancelled mailing is not set back
    let h = Fake::new();
    setup(&h);
    let id = rendered(&h);
    cancel(&h, &json!({ "id": id })).unwrap();
    refused(
        &h,
        &attach(
            &id,
            json!({ "createdBy": "acct-author", "status": "draft" }),
        ),
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "cancelled");

    // attaching the mailing's type, or a subtype, to an object that is no mailing yet creates a
    // mailing, as before
    let h = Fake::new();
    setup(&h);
    h.job(|h| {
        h.order(&attach(
            "lh1",
            json!({ "name": "n", "status": "draft", "createdBy": "acct-author" }),
        ))
    })
    .unwrap();
    let a = h.attrs("lh1", MAILING);
    assert_eq!(
        (a["status"].clone(), a["createdBy"].clone()),
        (json!("draft"), json!("acct-author"))
    );
    h.job(|h| {
        h.order(
            &json!([{ "op": "attach", "id": "mb1", "type": MAILING, "values": {
            "name": "m", "createdBy": "acct-author" } }]),
        )
    })
    .unwrap();
    assert_eq!(h.attrs("mb1", MAILING)["createdBy"], "acct-author");
    // without the author it is refused, as a create
    refused(
        &h,
        &json!([{ "op": "attach", "id": "as0", "type": MAILING, "values": { "name": "m" } }]),
    );
}

// A mailbox the caller cannot read is `massmail.not_readable`; an error that asks to repeat the
// call passes unchanged.
#[test]
fn only_an_unreadable_mailbox_is_not_readable() {
    for (kernel, expected) in [
        ("rights.denied", "massmail.not_readable"),
        ("object.not_found", "massmail.not_readable"),
        ("order.retry", "order.retry"),
        ("tenant.busy", "tenant.busy"),
    ] {
        let h = Fake::new();
        let id = approved_n(&h, 2);
        h.get_errors
            .borrow_mut()
            .insert("mb1".into(), error(kernel, "from the kernel", json!({})));
        let e = batch(&h, &id, json!({})).unwrap_err();
        assert_eq!(err_id(&e), expected, "{kernel}: {e}");
        assert!(h.calls.borrow().is_empty());
        h.get_errors.borrow_mut().clear();
        batch(&h, &id, json!({})).unwrap();
    }
}

// The kernel hides the reference to a mailbox the caller may not read; that is a matter of rights,
// not a mailing without a mailbox.
#[test]
fn a_hidden_mailbox_reference_is_not_readable() {
    let h = Fake::new();
    let id = rendered(&h);
    h.hidden.borrow_mut().insert("mb1".into());
    let e = approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_readable", "{e}");
    h.hidden.borrow_mut().clear();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
}

// Giving up a row: exactly the next row fails, the pointer moves by one, mail is not called.
#[test]
fn give_up_fails_the_next_row_and_hands_nothing_over() {
    let h = Fake::new();
    let id = approved_n(&h, 3);
    batch(&h, &id, json!({ "limit": 1 })).unwrap();
    let sent = h.calls_of("mail:sendRendered").len();
    let row = row_at(&h, &id, 2);
    let r = batch(&h, &id, json!({ "giveUp": true })).unwrap();
    assert_eq!(
        (
            r["handedSeq"].as_u64(),
            r["handed"].as_u64(),
            r["failed"].as_u64(),
            r["more"].as_bool()
        ),
        (Some(2), Some(0), Some(1), Some(true)),
        "{r}"
    );
    assert_eq!(r["results"][0]["delivery"], json!(row));
    assert_eq!(r["results"][0]["seq"], 2);
    assert_eq!(r["results"][0]["error"]["error_id"], "massmail.given_up");
    // the row and the mailing: two objects
    assert_eq!(*h.last_writes.borrow(), 2);
    assert_eq!(h.calls_of("mail:sendRendered").len(), sent);
    let a = h.attrs(&row, DELIVERY);
    assert_eq!(a["status"], "failed");
    assert_eq!(a["error"], "massmail.given_up: given up by the dispatcher");
    assert_eq!(by_status(&h, "failed").len(), 1);
    // the pointer is past it: the next call hands the third row over
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(keys_sent(&h).last().unwrap(), &vec![row_at(&h, &id, 3)]);
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(3), Some(false))
    );
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (p["handed"].as_u64(), p["deliveries"]["failed"].as_u64()),
        (Some(2), Some(1)),
        "{p}"
    );
    // only the dispatcher gives up
    let h = Fake::new();
    let id = approved_n(&h, 3);
    *h.me.borrow_mut() = "acct-other".into();
    assert_eq!(
        err_id(&batch(&h, &id, json!({ "giveUp": true })).unwrap_err()),
        "massmail.not_dispatcher"
    );
    // giving up the last row ends the hand-over and removes the generator
    let h = Fake::new();
    let id = approved_n(&h, 1);
    let r = batch(&h, &id, json!({ "giveUp": true })).unwrap();
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(1), Some(false))
    );
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    assert!(h.calls.borrow().is_empty());
}

// The end: with the last row the generator goes; a further call hands nothing over; a resting
// generator is set going again with `resume`.
#[test]
fn the_generator_goes_with_the_last_row_and_resumes_on_request() {
    let h = Fake::new();
    let id = approved_n(&h, 45);
    let g = h.attrs(&id, MAILING)["generator"]
        .as_str()
        .unwrap()
        .to_string();
    // the generator runs sendBatch with the id alone
    let target = h.k.borrow().generators[&g]["target"].clone();
    assert_eq!(
        target,
        json!({ "op": "massmail:sendBatch", "params": { "id": id } })
    );
    let r = h.job(|h| send_batch(h, &target["params"])).unwrap();
    assert_eq!(r["handedSeq"], 20);
    assert!(h.k.borrow().generators.contains_key(&g));
    // after three failures the kernel lets it rest; the person resumes it with a call by hand
    h.k.borrow_mut().generators.get_mut(&g).unwrap()["state"] = json!("resting");
    let r = batch(&h, &id, json!({ "limit": 5, "resume": true })).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["resumed"].as_bool()),
        (Some(true), Some(true)),
        "{r}"
    );
    assert_eq!(h.k.borrow().generators[&g]["state"], "active");
    assert_eq!(
        h.generator_requests.borrow().last().unwrap(),
        &json!({ "action": "update", "id": g, "state": "active" })
    );
    // without resume nothing is asked of the generator
    let requests = h.generator_requests.borrow().len();
    batch(&h, &id, json!({ "limit": 10 })).unwrap();
    assert_eq!(h.generator_requests.borrow().len(), requests);
    // the last package: the generator is removed and `generator` cleared in the same write
    let r = batch(&h, &id, json!({ "resume": true })).unwrap();
    assert_eq!(
        (
            r["handedSeq"].as_u64(),
            r["more"].as_bool(),
            r["resumed"].as_bool()
        ),
        (Some(45), Some(false), Some(false)),
        "{r}"
    );
    assert_eq!(*h.last_writes.borrow(), 1);
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    assert!(
        progress(&h, &json!({ "id": id }))
            .unwrap()
            .get("generator")
            .is_none()
    );
    // a further call: more false, mail not called, nothing written
    let calls = h.calls.borrow().len();
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["results"].as_array().map(Vec::len)),
        (Some(false), Some(0))
    );
    assert_eq!(h.calls.borrow().len(), calls);
    assert_eq!(*h.last_writes.borrow(), 0);
    // a generator still named after the last row goes with the next call
    h.k.borrow_mut()
        .generators
        .insert("gen-left".into(), json!({ "state": "active" }));
    set_attr(&h, &id, MAILING, "generator", json!("gen-left"));
    batch(&h, &id, json!({})).unwrap();
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    assert_eq!(*h.last_writes.borrow(), 1);
    // one already gone counts as removed
    set_attr(&h, &id, MAILING, "generator", json!("gen-gone"));
    batch(&h, &id, json!({})).unwrap();
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    // with autoSend false there is no generator to resume
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2, "autoSend": false })).unwrap();
    let r = batch(&h, &id, json!({ "limit": 1, "resume": true })).unwrap();
    assert_eq!(r["resumed"], false);
    assert!(h.generator_requests.borrow().is_empty());
}

// progress with `mails`: the mails of the mailing at mail by state, as the caller reads them.
#[test]
fn progress_counts_the_mails_at_mail() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert!(p.get("mails").is_none(), "{p}");
    assert!(p["generator"].is_string(), "{p}");
    assert_eq!(
        err_id(&progress(&h, &json!({ "id": id, "mails": "yes" })).unwrap_err()),
        "massmail.bad_params"
    );
    let p = progress(&h, &json!({ "id": id, "mails": true })).unwrap();
    assert_eq!(
        p["mails"],
        json!({ "queued": 0, "sent": 0, "failed": 0, "cancelled": 0 })
    );
    batch(&h, &id, json!({})).unwrap();
    batch(&h, &id, json!({})).unwrap();
    // mail reports some: sent and failed; another campaign does not count
    {
        let mut k = h.k.borrow_mut();
        let mut ms: Vec<_> = k.mails.values_mut().collect();
        for m in ms.iter_mut().take(5) {
            m.send_status = "sent".into();
        }
        ms[5].send_status = "failed".into();
        k.mails.insert(
            "other|x".into(),
            FakeMail {
                id: "mail-other".into(),
                message_id: "o@example.org".into(),
                campaign: "other".into(),
                send_status: "queued".into(),
            },
        );
    }
    let p = progress(&h, &json!({ "id": id, "mails": true })).unwrap();
    assert_eq!(
        p["mails"],
        json!({ "queued": 24, "sent": 5, "failed": 1, "cancelled": 0 }),
        "{p}"
    );
    assert_eq!(
        (p["handedSeq"].as_u64(), p["handed"].as_u64()),
        (Some(30), Some(30))
    );
    // a mail the caller may not read does not count
    let hidden =
        h.k.borrow()
            .mails
            .values()
            .find(|m| m.send_status == "failed")
            .unwrap()
            .id
            .clone();
    h.hidden.borrow_mut().insert(hidden);
    let p = progress(&h, &json!({ "id": id, "mails": true })).unwrap();
    assert_eq!(p["mails"]["failed"], 0);
    // after the stop and its cancelling at mail
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    let p = progress(&h, &json!({ "id": id, "mails": true })).unwrap();
    assert_eq!(
        (
            p["status"].as_str(),
            p["mails"]["queued"].as_u64(),
            p["mails"]["cancelled"].as_u64()
        ),
        (Some("cancelled"), Some(0), Some(24)),
        "{p}"
    );
}

fn kernel_error(id: &str) -> String {
    json!({ "error_id": id, "description": "refused", "params": {} }).to_string()
}

// The stop of a resting generator: the further cancel that leaves nothing at mail removes it, also
// when an author calls it; a mailing with a generator is not deleted until then.
#[test]
fn a_further_cancel_removes_a_resting_generator_and_only_then_the_mailing_goes() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    batch(&h, &id, json!({})).unwrap();
    let g = h.attrs(&id, MAILING)["generator"]
        .as_str()
        .unwrap()
        .to_string();
    h.k.borrow_mut().generators.get_mut(&g).unwrap()["state"] = json!("resting");
    // the hook refuses deleting the mailing, and detaching its type, while it names a generator
    for on in ["delete", "detach"] {
        let op = json!({ "op": on, "id": id, "type": MAILING });
        let e = check_mailing(
            &h,
            &json!({ "phase": "before", "on": "delete", "type": MAILING, "id": id, "op": op }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "massmail.mailing_fixed", "{on}");
        assert_eq!(status("massmail.mailing_fixed"), 409);
    }
    // the carrier passes
    *h.me.borrow_mut() = CARRIER.into();
    hook(&h, "delete", &id, json!({})).unwrap();
    // the author stops it: the first call writes the status, the further one cancels at mail and,
    // nothing being left there, removes the generator in the same order
    *h.me.borrow_mut() = "acct-author".into();
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert!(h.k.borrow().generators.contains_key(&g));
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(20), Some(false))
    );
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    assert!(
        h.generator_requests
            .borrow()
            .contains(&json!({ "action": "remove", "id": g }))
    );
    // now the mailing may go
    hook(&h, "delete", &id, json!({})).unwrap();
    // a draft never had a generator: deleting it is no matter of the hook
    let h = Fake::new();
    let id = rendered(&h);
    hook(&h, "delete", &id, json!({})).unwrap();
    // one already gone counts as removed; another error aborts the order, the mails at mail too
    let h = Fake::new();
    let id = approved_n(&h, 30);
    batch(&h, &id, json!({})).unwrap();
    cancel(&h, &json!({ "id": id })).unwrap();
    h.answer("generator", Err(kernel_error("lock.held")));
    let e = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    assert!(
        h.k.borrow()
            .mails
            .values()
            .all(|m| m.send_status == "queued")
    );
    assert!(h.attrs(&id, MAILING)["generator"].is_string());
    h.answer("generator", Err(kernel_error("generator.not_found")));
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
}

// progress shows the state of the generator as the kernel lists it.
#[test]
fn progress_shows_the_state_of_the_generator() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let g = h.attrs(&id, MAILING)["generator"]
        .as_str()
        .unwrap()
        .to_string();
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        p["generatorState"],
        json!({ "state": "active", "failures": 0 })
    );
    {
        let mut k = h.k.borrow_mut();
        let gen_ = k.generators.get_mut(&g).unwrap();
        gen_["state"] = json!("resting");
        gen_["failures"] = json!(3);
    }
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        p["generatorState"],
        json!({ "state": "resting", "failures": 3 })
    );
    // resume sets it going again and clears the failures
    let r = batch(&h, &id, json!({ "resume": true })).unwrap();
    assert_eq!(r["resumed"], true);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        p["generatorState"],
        json!({ "state": "active", "failures": 0 })
    );
    // gone, or the list refused: no state, and no error
    h.answer("generator", Err(kernel_error("rights.denied")));
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert!(p.get("generatorState").is_none(), "{p}");
    assert_eq!(p["generator"], json!(g));
    h.k.borrow_mut().generators.clear();
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert!(p.get("generatorState").is_none(), "{p}");
    // no generator, no list
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2, "autoSend": false })).unwrap();
    progress(&h, &json!({ "id": id })).unwrap();
    assert!(h.generator_requests.borrow().is_empty());
}

// A stop that commits while a sendBatch runs: mail reads the mailing in the open order and sees it
// cancelled (`mail.campaign_not_released`); had mail read it before, the write of the pointer
// would fail at the version of the mailing. Either way nothing of the hand-over stays.
#[test]
fn a_stop_during_a_hand_over_discards_the_hand_over() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let m = id.clone();
    h.during_call_committed("mail:sendRendered", move |h| {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut(&m).unwrap();
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("status".into(), json!("cancelled"));
        o.version += 1;
    });
    let e = batch(&h, &id, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_not_released");
    assert!(h.k.borrow().mails.is_empty());
    let a = h.attrs(&id, MAILING);
    assert_eq!(
        (a["status"].clone(), a["handedSeq"].clone()),
        (json!("cancelled"), json!(0))
    );
    // the next run only cancels at mail: nothing there, so the generator goes
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(0), Some(false))
    );
    assert!(h.k.borrow().generators.is_empty());
}

// approve and the generator: a refused generator leaves no approval; a generator without an id is
// an answer out of contract; autoSend null is the default.
#[test]
fn approve_fails_whole_when_the_generator_fails() {
    let h = Fake::new();
    let id = rendered(&h);
    h.answer("generator", Err(kernel_error("generator.bad_rrule")));
    let e = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap_err();
    assert_eq!(err_id(&e), "generator.bad_rrule");
    assert!(h.of_type(APPROVAL).is_empty());
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    h.answer("generator", Ok(json!({})));
    let e = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_answer");
    assert!(h.of_type(APPROVAL).is_empty());
    let r = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2, "autoSend": null })))
        .unwrap();
    assert!(r["generator"].is_string(), "{r}");
}

// giveUp only where a hand-over would go: rows not as approved fail it; after the last row there is
// nothing to give up.
#[test]
fn give_up_checks_the_rows_first() {
    let h = Fake::new();
    let id = approved_n(&h, 3);
    let row = row_at(&h, &id, 1);
    set_attr(&h, &row, DELIVERY, "status", json!("pending"));
    let e = batch(&h, &id, json!({ "giveUp": true })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    set_attr(&h, &row, DELIVERY, "status", json!("rendered"));
    set_attr(&h, &row_at(&h, &id, 3), DELIVERY, "partsHash", json!("x"));
    let e = batch(&h, &id, json!({ "giveUp": true })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    assert!(by_status(&h, "failed").is_empty());
    assert_eq!(h.attrs(&id, MAILING)["handedSeq"], 0);
    // after the last row
    let h = Fake::new();
    let id = approved_n(&h, 2);
    batch(&h, &id, json!({})).unwrap();
    let r = batch(&h, &id, json!({ "giveUp": true })).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["results"].as_array().map(Vec::len)),
        (Some(false), Some(0))
    );
    assert_eq!(*h.last_writes.borrow(), 0);
    assert!(by_status(&h, "failed").is_empty());
}

// sendBatch at a cancelled mailing: more true keeps the generator; errors of mail pass; giveUp and
// resume do not apply; only the dispatcher calls it.
#[test]
fn send_batch_at_a_cancelled_mailing() {
    let h = Fake::new();
    let id = approved_n(&h, 100);
    for _ in 0..3 {
        batch(&h, &id, json!({})).unwrap();
    }
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    let r = batch(&h, &id, json!({ "giveUp": true, "resume": true })).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(50), Some(true))
    );
    assert!(r.get("resumed").is_none(), "{r}");
    assert!(h.attrs(&id, MAILING)["generator"].is_string());
    assert!(by_status(&h, "failed").is_empty());
    assert_eq!(h.calls_of("mail:sendRendered").len(), 3);
    // not the dispatcher
    *h.me.borrow_mut() = "acct-other".into();
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.not_dispatcher"
    );
    *h.me.borrow_mut() = "acct-author".into();
    // errors of mail and answers out of contract
    h.answer("mail:cancelCampaign", Err(kernel_error("version.changed")));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "version.changed"
    );
    h.answer("mail:cancelCampaign", Ok(json!({ "more": false })));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "massmail.bad_answer"
    );
    assert!(h.attrs(&id, MAILING)["generator"].is_string());
    // removing the generator fails otherwise: the order is aborted, the mails stay queued
    h.answer("generator", Err(kernel_error("generator.running")));
    assert_eq!(
        err_id(&batch(&h, &id, json!({})).unwrap_err()),
        "generator.running"
    );
    assert_eq!(
        h.k.borrow()
            .mails
            .values()
            .filter(|m| m.send_status == "queued")
            .count(),
        10
    );
    let r = batch(&h, &id, json!({})).unwrap();
    assert_eq!(
        (r["cancelled"].as_u64(), r["more"].as_bool()),
        (Some(10), Some(false))
    );
    assert!(h.k.borrow().generators.is_empty());
}

// resume finds no generator any more: resumed false, no error.
#[test]
fn resume_without_a_generator_left() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    h.k.borrow_mut().generators.clear();
    let r = batch(&h, &id, json!({ "resume": true })).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["resumed"].as_bool()),
        (Some(true), Some(false))
    );
}

// progress counts more than one page of mails; mails false or null counts none.
#[test]
fn progress_counts_mails_over_pages() {
    let h = Fake::new();
    let id = approved_n(&h, 2);
    {
        let mut k = h.k.borrow_mut();
        for i in 0..520 {
            k.mails.insert(
                format!("{id}|k{i}"),
                FakeMail {
                    id: format!("mx{i:04}"),
                    message_id: format!("x{i}@example.org"),
                    campaign: id.clone(),
                    send_status: if i < 510 { "sent" } else { "queued" }.into(),
                },
            );
        }
    }
    let p = progress(&h, &json!({ "id": id, "mails": true })).unwrap();
    assert_eq!(
        p["mails"],
        json!({ "queued": 10, "sent": 510, "failed": 0, "cancelled": 0 })
    );
    for v in [json!(false), Value::Null] {
        let p = progress(&h, &json!({ "id": id, "mails": v })).unwrap();
        assert!(p.get("mails").is_none(), "{p}");
    }
}

// A first cancel before any hand-over: more is true while a generator is named, so a loop while
// more goes on to the further call that removes it.
#[test]
fn a_first_cancel_says_more_while_a_generator_is_left() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["handedSeq"].as_u64(), r["more"].as_bool()),
        (Some(0), Some(true))
    );
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], false);
    assert!(h.k.borrow().generators.is_empty());
    assert!(
        h.attrs(&id, MAILING)
            .get("generator")
            .is_none_or(Value::is_null)
    );
    // without a generator and nothing handed over: no more
    let h = Fake::new();
    let id = rendered(&h);
    approve(&h, &json!({ "id": id, "count": 2, "autoSend": false })).unwrap();
    let r = cancel(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], false);
}

// The task of a mailing (`tasks:Task`).

use crate::task::{self, Outcome, TASK};

/// The task part of an object, if any.
fn task_of(h: &Fake, id: &str) -> Option<serde_json::Map<String, Value>> {
    h.k.borrow().objects[id].parts.get(TASK).cloned()
}

/// The links at an end of an object.
fn ends(h: &Fake, id: &str, end: &str) -> Vec<String> {
    h.k.borrow().objects[id]
        .refs
        .get(end)
        .cloned()
        .unwrap_or_default()
}

/// Every order since `from` as one string.
fn orders_since(h: &Fake, from: usize) -> String {
    h.k.borrow().orders[from..]
        .iter()
        .map(|(_, o)| o.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

// Declaration: tasks is required, the kernel 0.12.8 at least, rights at tasks:Task in the
// profiles, the new state attributes of the mailing.
#[test]
fn the_declaration_requires_tasks() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let types = std::fs::read_to_string(format!("{root}/types/massmail.ts")).unwrap();
    assert!(module.contains("requires: [\"base\", \"mail\", \"tasks\"]"));
    assert!(module.contains("minKernel: \"0.12.8\""));
    let profile = |name: &str| -> String {
        let start = module.find(&format!("{{ name: \"{name}\"")).unwrap();
        let end = module[start..].find("] },").unwrap();
        module[start..start + end].to_string()
    };
    assert!(profile("reader").contains("\"tasks:Task\""));
    for p in ["author", "approver"] {
        assert!(
            profile(p).contains(
                "{ sign: \"+\", art: [\"write\"], types: [\"tasks:Task\"], room: \"massmail\" }"
            ),
            "{p}"
        );
    }
    let keeper = profile("keeper");
    assert!(keeper.contains(
        "art: [\"read\", \"create\", \"write\", \"delete\"], types: [\"tasks:Task\"], room: \"massmail\""
    ));
    assert!(keeper.contains("types: [\"base:Carrier\"], room: \"root\""));
    let mailing = &types
        [types.find("export class Mailing").unwrap()..types.find("export class Delivery").unwrap()];
    for a in [
        "checkFailed?: Int",
        "failedRows?: Int",
        "@indexed taskDue?: Enum<",
    ] {
        assert!(mailing.contains(a), "Mailing lacks {a}");
    }
    for s in [
        "approve",
        "rows_not_handed",
        "check_needed",
        "rows_failed",
        "prepare_failed",
        "prepare_stalled",
        "handover_stopped",
    ] {
        assert!(mailing.contains(&format!("\"{s}\"")), "taskDue lacks {s}");
    }
    // every operation that syncs the task acts as the carrier
    for op in [
        "loadRecipients",
        "prepare",
        "stepPrepare",
        "failPrepare",
        "approve",
        "sendBatch",
    ] {
        assert!(module.contains(&format!("{{ name: \"{op}\", impersonates: [\"system\"] }}")));
    }
}

// Values under tasks:Task are not the mailing's: a person works on the task of an approved
// mailing, in both forms of an operation; the same value under the mailing stays refused.
#[test]
fn the_hook_passes_values_of_the_task() {
    let h = Fake::new();
    let id = approved_n(&h, 2);
    *h.me.borrow_mut() = "acct-other".into();
    let check = |op: Value, on: &str| {
        check_mailing(
            &h,
            &json!({ "phase": "before", "on": on, "type": MAILING, "id": id, "op": op }),
        )
    };
    check(
        json!({ "op": "update", "id": id, "types": { TASK: { "status": "in_progress", "subject": "x" } } }),
        "update",
    )
    .unwrap();
    check(
        json!({ "op": "attach", "id": id, "type": TASK, "values": { "status": "in_progress" } }),
        "create",
    )
    .unwrap();
    check(
        json!({ "op": "attach", "id": id, "types": { TASK: { "status": "in_progress" } } }),
        "create",
    )
    .unwrap();
    let e = check(
        json!({ "op": "update", "id": id, "types": { MAILING: { "status": "in_progress" } } }),
        "update",
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
    // other type keys stay strict
    let e = check(
        json!({ "op": "update", "id": id, "types": { "x:Other": { "status": "draft" } } }),
        "update",
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
}

// Through the kernel: the update of the task part runs checkMailing (hooks of every type), which
// passes it; tasks' carrier clears values after attaching again; the mailing is not written.
#[test]
fn the_kernel_runs_check_mailing_on_the_task_and_passes_it() {
    let h = Fake::new();
    h.hook(MAILING, "create", check_mailing);
    h.hook(MAILING, "update", check_mailing);
    h.hook(MAILING, "delete", check_mailing);
    let id = with_list(&h, &mailing_params(), &list_of(3));
    h.job(|h| check(h, &id)).unwrap();
    assert!(task_of(&h, &id).is_some());
    let m = h.attrs(&id, MAILING);
    *h.me.borrow_mut() = "acct-other".into();
    h.job(|h| {
        h.order(
            &json!([{ "op": "update", "id": id, "types": { TASK: { "status": "in_progress" } } }]),
        )
    })
    .unwrap();
    assert_eq!(task_of(&h, &id).unwrap()["status"], "in_progress");
    *h.me.borrow_mut() = "tasks:system".into();
    h.job(|h| h.order(&json!([{ "op": "update", "id": id, "types": { TASK: { "doneAt": null, "description": null } } }])))
        .unwrap();
    assert_eq!(h.attrs(&id, MAILING), m);
    // under the mailing's key the same value is refused
    *h.me.borrow_mut() = "acct-other".into();
    let e = h
        .job(|h| h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "status": "in_progress" } } }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
}

// The core of sync_task: attached with role, status open and origin, no other value; written
// again without role; detached after its ends are unlinked.
#[test]
fn sync_task_attaches_writes_and_detaches() {
    let h = Fake::new();
    h.hook(MAILING, "create", check_mailing);
    h.hook(MAILING, "update", check_mailing);
    let id = with_list(&h, &mailing_params(), &list_of(3));
    let r = check(&h, &id).unwrap();
    assert_eq!(r["task"], "attached", "{r}");
    let t = task_of(&h, &id).unwrap();
    assert_eq!(t["role"], "massmail:approver");
    assert_eq!(t["status"], "open");
    assert_eq!(t["origin"], "massmail");
    assert_eq!(t["subject"], "approve · 3");
    assert_eq!(t.len(), 4, "{t:?}");
    assert!(ends(&h, &id, "assignees").is_empty());
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 0);
    // in step: nothing written
    let n = h.k.borrow().orders.len();
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::None);
    assert_eq!(h.k.borrow().orders.len(), n);
    // written again: subject without role; a task closed is opened again
    set_attr(&h, &id, MAILING, "fourEyes", json!(true));
    set_attr(&h, &id, TASK, "status", json!("done"));
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Updated);
    let w = orders_since(&h, n);
    assert!(!w.contains("\"role\""), "{w}");
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (t["subject"].as_str(), t["status"].as_str()),
        (Some("approve · 3 · four-eyes"), Some("open"))
    );
    set_attr(&h, &id, MAILING, "fourEyes", json!(false));
    // people link ends at the task; the fake kernel refuses to detach it then
    h.order(&json!([
        { "op": "link", "reference": "tasks:Task.assignees", "from": id, "to": "acct-other" },
        { "op": "link", "reference": "tasks:Task.editor", "from": id, "to": "acct-other" },
        { "op": "link", "reference": "tasks:Task.concerns", "from": id, "to": "mb1" },
    ]))
    .unwrap();
    let e = h
        .job(|h| h.order_as_system(&json!([{ "op": "detach", "id": id, "type": TASK }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "reference.type_lost");
    // approving ends the task: its ends unlinked first, then detached, in one order
    let n = h.k.borrow().orders.len();
    let r = h
        .job(|h| approve(h, &json!({ "id": id, "count": 3 })))
        .unwrap();
    assert_eq!(r["task"], "detached", "{r}");
    assert!(task_of(&h, &id).is_none());
    for e in ["assignees", "editor", "concerns"] {
        assert!(ends(&h, &id, e).is_empty(), "{e}");
    }
    assert!(ends(&h, "acct-other", "tasks:Task.assignees").is_empty());
    let last = h.k.borrow().orders.last().unwrap().1.clone();
    let ops = last["ops"].as_array().unwrap();
    let kinds: Vec<&str> = ops.iter().map(|o| o["op"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["unlink", "unlink", "unlink", "unlink", "detach"]);
    assert!(last["expectVersions"][&id].is_i64());
    assert!(orders_since(&h, n).contains("detach"));
    // attached again later: no old value comes back (status, subject, role written new)
    assert!(h.k.borrow().objects[&id].detached.contains_key(TASK));
}

// The task of the hand-over: rows failed at the end, assigned to the dispatcher; the approval
// task went with the approval.
#[test]
fn rows_not_handed_go_to_the_dispatcher() {
    let h = Fake::new();
    let id = approved_n(&h, 3);
    assert!(task_of(&h, &id).is_none());
    let r = h
        .job(|h| send_batch(h, &json!({ "id": id, "giveUp": true })))
        .unwrap();
    assert!(r.get("task").is_none(), "{r}");
    assert_eq!(h.attrs(&id, MAILING)["failedRows"], 1);
    let r = h.job(|h| send_batch(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["task"].as_str()),
        (Some(false), Some("attached")),
        "{r}"
    );
    let t = task_of(&h, &id).unwrap();
    assert_eq!(t["role"], "massmail:approver");
    assert_eq!(t["subject"], "rows_not_handed · 1/3");
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    // the subject names nothing from the mailing
    let name = h.attrs(&id, MAILING)["name"].as_str().unwrap().to_string();
    assert!(!t["subject"].as_str().unwrap().contains(&name));
    // a call after the last row keeps it
    let r = h.job(|h| send_batch(h, &json!({ "id": id }))).unwrap();
    assert!(r.get("task").is_none(), "{r}");
    // rows mail refuses count as well
    let h = Fake::new();
    let id = approved_n(&h, 2);
    h.answer(
        "mail:sendRendered",
        Ok(json!({ "results": [
            { "error": { "error_id": "mail.bad_params", "description": "x" } },
            { "id": "mail9", "messageId": "m9@example.org" },
        ] })),
    );
    let r = h.job(|h| send_batch(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["failed"], 1, "{r}");
    assert_eq!(h.attrs(&id, MAILING)["failedRows"], 1);
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "rows_not_handed · 1/2"
    );
}

// What sync_task leaves: someone else's task part, a part of the module in a structure, a write
// the carrier may not make, a mailing outside the module's room. None of them stops the order.
#[test]
fn sync_task_leaves_what_it_cannot_write() {
    // someone else's task
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    h.k.borrow_mut().objects.get_mut(&id).unwrap().parts.insert(
        TASK.into(),
        json!({ "subject": "mine", "status": "open" })
            .as_object()
            .unwrap()
            .clone(),
    );
    let r = check(&h, &id).unwrap();
    assert_eq!(r["task"], "foreign", "{r}");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "mine");
    set_attr(&h, &id, TASK, "role", json!("tasks:other"));
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Foreign);
    // the module's task with a parent
    set_attr(&h, &id, TASK, "role", json!("massmail:approver"));
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .refs
        .insert("parent".into(), vec!["mb1".into()]);
    let n = h.k.borrow().orders.len();
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Blocked);
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(h.k.borrow().orders.len(), n + 2, "approval and state only");
    assert!(task_of(&h, &id).is_some());
    // the carrier may not attach
    let h = Fake::new();
    h.deny_system("create@tasks:Task");
    let id = with_list(&h, &mailing_params(), &list_of(2));
    let r = h.job(|h| check(h, &id)).unwrap();
    assert_eq!(r["task"], "denied", "{r}");
    assert!(task_of(&h, &id).is_none());
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 2);
    // a mailing outside the module's room gets no task
    let h = Fake::new();
    let mut p = mailing_params();
    p["room"] = json!("r9");
    let id = with_list(&h, &p, &list_of(2));
    assert_eq!(h.k.borrow().objects[&id].room, "r9");
    let r = h.job(|h| check(h, &id)).unwrap();
    assert_eq!(r["task"], "denied", "{r}");
    assert!(task_of(&h, &id).is_none());
    let r = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap();
    assert_eq!(r["approved"], 2);
}

// Two syncs at the same time: both planned from the same version, one attaches, the other fails
// with version.changed.
#[test]
fn two_syncs_attach_once() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    check(&h, &id).unwrap();
    let t = task::detach_ops(&id);
    h.order_as_system(&Value::Array(t)).unwrap();
    assert!(task_of(&h, &id).is_none());
    let v1 = h.get_as_system(&id).unwrap();
    let v2 = h.get_as_system(&id).unwrap();
    let (a, oa) = task::plan(&h, &id, &v1, true);
    let (b, ob) = task::plan(&h, &id, &v2, true);
    assert_eq!((oa, ob), (Outcome::Attached, Outcome::Attached));
    let first = h.job(|h| {
        crate::mailing::order_expecting(h, &id, &crate::mailing::version_of(&v1), a.clone())
    });
    first.unwrap();
    let second = h.job(|h| {
        crate::mailing::order_expecting(h, &id, &crate::mailing::version_of(&v2), b.clone())
    });
    assert_eq!(err_id(&second.unwrap_err()), "version.changed");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 2");
}

// The fallback: with attaching not in the order no role is written, the mailing carries
// `taskDue`; a role checked at commit in the identity of the job would abort the main way, not
// the fallback.
#[test]
fn without_attaching_in_the_order_only_task_due_is_written() {
    let h = Fake::new();
    *h.commit_checks_role.borrow_mut() = true;
    let id = with_list(&h, &mailing_params(), &list_of(2));
    // the main way: the carrier attaches, the commit check in the person's identity refuses it
    // and the whole job with it
    let e = h.job(|h| check(h, &id)).unwrap_err();
    assert_eq!(err_id(&e), "tasks.role_reserved");
    assert!(h.attrs(&id, MAILING).get("renderedHash").is_none());
    *h.commit_checks_role.borrow_mut() = false;
    check(&h, &id).unwrap();
    h.order_as_system(&Value::Array(task::detach_ops(&id)))
        .unwrap();
    *h.commit_checks_role.borrow_mut() = true;
    let n = h.k.borrow().orders.len();
    let out = h
        .job(|h| task::sync_task_with(h, &id, false).map(|o| json!(o.as_str())))
        .unwrap();
    assert_eq!(out, "due");
    assert!(task_of(&h, &id).is_none());
    assert_eq!(h.attrs(&id, MAILING)["taskDue"], "approve");
    assert!(!orders_since(&h, n).contains("\"role\""));
    // once more: nothing to write
    let n = h.k.borrow().orders.len();
    assert_eq!(task::sync_task_with(&h, &id, false).unwrap(), Outcome::Due);
    assert_eq!(h.k.borrow().orders.len(), n);
    // a task of the module that hangs is detached as before, and taskDue emptied when nothing is wanted
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    assert_eq!(task::sync_task_with(&h, &id, false).unwrap(), Outcome::None);
    assert!(h.attrs(&id, MAILING).get("taskDue").is_none());
}

// The rules of tasks in the fake kernel, which the tests above rely on.
#[test]
fn fake_tasks_rules() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    let attach = |role: Value| json!([{ "op": "attach", "id": id, "type": TASK, "values": { "subject": "s", "status": "open", "role": role } }]);
    // the role of a module whose type the object does not carry
    let e = h
        .job(|h| h.order_as_system(&attach(json!("other:x"))))
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.role_invalid");
    // set by someone other than the module's carrier
    let e = h
        .job(|h| h.order(&attach(json!("massmail:approver"))))
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.role_reserved");
    // without role and without assignees
    let e = h
        .job(|h| h.order_as_system(&attach(Value::Null)))
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.no_responsible");
    h.job(|h| h.order_as_system(&attach(json!("massmail:approver"))))
        .unwrap();
    // closed by anyone, the carrier too
    let e = h
        .job(|h| {
            h.order_as_system(
                &json!([{ "op": "update", "id": id, "types": { TASK: { "status": "done" } } }]),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.status_reserved");
    // `role: null` is a write of the role as well: by a person refused, by the carrier not
    let e = h
        .job(|h| {
            h.order(&json!([{ "op": "update", "id": id, "types": { TASK: { "role": null } } }]))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.role_reserved");
    // a task with a role in a series (`current`) is refused at its next write
    h.order(&json!([{ "op": "link", "reference": "tasks:Task.current", "from": id, "to": "mb1" }]))
        .unwrap();
    let e = h
        .job(|h| {
            h.order(&json!([{ "op": "update", "id": id, "types": { TASK: { "status": "in_progress" } } }]))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.role_not_allowed");
    h.order(&json!([{ "op": "unlink", "id": id, "end": "current" }]))
        .unwrap();
    // in progress is fine; a target-less unlink of an empty end is no error
    h.job(|h| {
        h.order(&json!([
            { "op": "update", "id": id, "types": { TASK: { "status": "in_progress" } } },
            { "op": "unlink", "id": id, "end": "assignees" },
        ]))
    })
    .unwrap();
    // a detached type comes back with its values when attached again
    h.order_as_system(&Value::Array(task::detach_ops(&id)))
        .unwrap();
    h.order_as_system(&json!([{ "op": "attach", "id": id, "type": TASK, "values": { "subject": "t", "role": "massmail:approver" } }]))
        .unwrap();
    assert_eq!(task_of(&h, &id).unwrap()["status"], "in_progress");
}

// The states of a task without a part of the preparation, and the hook noteChange.

/// Remove an attribute of a part, as a write of `null` does.
fn del_attr(h: &Fake, id: &str, t: &str, k: &str) {
    h.k.borrow_mut()
        .objects
        .get_mut(id)
        .unwrap()
        .parts
        .get_mut(t)
        .unwrap()
        .remove(k);
}

/// The hooks of the mailing as the declaration names them: `checkMailing` before, `noteChange`
/// after an update and a link or unlink of the mailbox and the letterhead.
fn mailing_hooks(h: &Fake) {
    for on in ["create", "update", "delete"] {
        h.hook(MAILING, on, check_mailing);
    }
    h.after_hook(MAILING, "update", None, note_change);
    for on in ["link", "unlink"] {
        for end in ["mailbox", "letterhead"] {
            h.after_hook(MAILING, on, Some(end), note_change);
        }
    }
}

/// The orders of the carrier since `from`.
fn system_orders_since(h: &Fake, from: usize) -> Vec<Value> {
    h.k.borrow().orders[from..]
        .iter()
        .filter(|(s, _)| *s)
        .map(|(_, o)| o.clone())
        .collect()
}

// The states without a part of the preparation, in the order of the table, with role,
// assignees and subject; the subject names neither the mailing nor its mail subject.
#[test]
fn the_states_of_a_task_follow_the_mailing() {
    let h = Fake::new();
    let id = older(&h, &mailing_params(), &list_of(3));
    let w = |h: &Fake| task::wanted(&h.get_as_system(&id).unwrap(), h.now());
    // loaded, not checked: the author checks
    let c = w(&h).unwrap();
    assert_eq!(
        (c.state.key(), c.state.role(), c.subject.as_str()),
        ("check_needed", "massmail:author", "check_needed")
    );
    assert_eq!(c.assignees, ["acct-author"]);
    // loaded in part: nothing yet
    set_attr(&h, &id, MAILING, "loaded", json!(2));
    assert!(w(&h).is_none());
    set_attr(&h, &id, MAILING, "loaded", json!(3));
    // checked: approve, to the role
    check(&h, &id).unwrap();
    let a = w(&h).unwrap();
    assert_eq!(
        (a.state.key(), a.state.role(), a.subject.as_str()),
        ("approve", "massmail:approver", "approve · 3")
    );
    assert!(a.assignees.is_empty());
    // failed rows: back to the author
    set_attr(&h, &id, MAILING, "checkFailed", json!(1));
    let f = w(&h).unwrap();
    assert_eq!(
        (f.state.key(), f.state.role(), f.subject.as_str()),
        ("rows_failed", "massmail:author", "rows_failed · 1/3")
    );
    assert_eq!(f.assignees, ["acct-author"]);
    // checked before the count existed: no task on suspicion
    del_attr(&h, &id, MAILING, "checkFailed");
    assert!(w(&h).is_none());
    set_attr(&h, &id, MAILING, "checkFailed", json!(0));
    // `rendering` counts as a draft
    set_attr(&h, &id, MAILING, "status", json!("rendering"));
    assert_eq!(w(&h).unwrap().state.key(), "approve");
    set_attr(&h, &id, MAILING, "status", json!("draft"));
    // a part of the preparation at work: nobody has to act yet
    let mut p = serde_json::Map::new();
    p.insert("prepareSince".into(), json!(stamp(h.now())));
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .insert(task::PREPARING.into(), p);
    assert!(w(&h).is_none());
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .parts
        .remove(task::PREPARING);
    // approved: no task until the hand-over needs one
    approve(&h, &json!({ "id": id, "count": 3 })).unwrap();
    assert!(w(&h).is_none());
    set_attr(
        &h,
        &id,
        MAILING,
        "handRestingSince",
        json!("2026-12-04T13:00:00+01:00"),
    );
    let s = w(&h).unwrap();
    assert_eq!(
        (s.state.key(), s.state.role(), s.subject.as_str()),
        (
            "handover_stopped",
            "massmail:approver",
            "handover_stopped · 2026-12-04T12:00:00Z"
        )
    );
    assert_eq!(s.assignees, ["acct-author"]);
    // the resting generator comes first, then the rows not handed over
    set_attr(&h, &id, MAILING, "handedSeq", json!(3));
    set_attr(&h, &id, MAILING, "failedRows", json!(2));
    assert_eq!(w(&h).unwrap().state.key(), "handover_stopped");
    del_attr(&h, &id, MAILING, "handRestingSince");
    let r = w(&h).unwrap();
    assert_eq!(
        (r.state.key(), r.state.role(), r.subject.as_str()),
        (
            "rows_not_handed",
            "massmail:approver",
            "rows_not_handed · 2/3"
        )
    );
    set_attr(
        &h,
        &id,
        MAILING,
        "failedAckAt",
        json!("2026-12-04T12:00:00Z"),
    );
    assert!(w(&h).is_none());
    // cancelled: none, whatever else holds
    del_attr(&h, &id, MAILING, "failedAckAt");
    set_attr(&h, &id, MAILING, "status", json!("cancelled"));
    assert!(w(&h).is_none());
    // no subject names the mailing or its mail subject
    for s in [&c, &a, &f, &s, &r] {
        assert!(
            !s.subject.contains("Jahrestreffen") && !s.subject.contains("Einladung"),
            "{}",
            s.subject
        );
    }
}

// A change after the check makes the approval task give way to check_needed for
// the author, in one write of the hook; the check again ends with approve. Within one role only
// subject and assignees are written; a change of role detaches and attaches in one order.
#[test]
fn a_change_after_the_check_asks_the_author_again() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(3));
    let r = h.job(|h| check(h, &id)).unwrap();
    assert_eq!(r["task"], "attached", "{r}");
    assert_eq!(task_of(&h, &id).unwrap()["role"], "massmail:approver");
    // the author changes the subject: in the same order, one write of the carrier empties the
    // fingerprint and replaces the task
    let n = h.k.borrow().orders.len();
    h.job(|h| h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "{{ funktion }}" } } }])))
        .unwrap();
    let w = system_orders_since(&h, n);
    assert_eq!(w.len(), 1, "{w:?}");
    let kinds: Vec<&str> = w[0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["op"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "update", "unlink", "unlink", "unlink", "unlink", "detach", "attach", "link"
        ]
    );
    assert!(w[0]["expectVersions"][&id].is_i64());
    assert!(h.attrs(&id, MAILING).get("renderedHash").is_none());
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (
            t["role"].as_str(),
            t["subject"].as_str(),
            t["status"].as_str()
        ),
        (Some("massmail:author"), Some("check_needed"), Some("open"))
    );
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    // approve refuses and points to a new check
    let e = approve(&h, &json!({ "id": id, "count": 3 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    assert!(e.contains("prepare"), "{e}");
    // the check again, within the call of prepare for three rows: every row fails on the empty
    // subject; the author keeps the task, only its subject changes
    let n = h.k.borrow().orders.len();
    let r = h.job(|h| check(h, &id)).unwrap();
    assert_eq!(r["left"], 0, "{r}");
    assert_eq!(by_status(&h, "renderFailed").len(), 3);
    assert_eq!(r["task"], "updated", "{r}");
    assert!(!orders_since(&h, n).contains("\"role\""));
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (t["role"].as_str(), t["subject"].as_str()),
        (Some("massmail:author"), Some("rows_failed · 3/3"))
    );
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    // fixed: check_needed again, then approve with the role of the approver
    h.job(|h| h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Einladung" } } }])))
        .unwrap();
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "check_needed");
    while h.job(|h| check(h, &id)).unwrap()["left"] != 0 {}
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (t["role"].as_str(), t["subject"].as_str()),
        (Some("massmail:approver"), Some("approve · 3"))
    );
    assert!(ends(&h, &id, "assignees").is_empty());
    h.job(|h| approve(h, &json!({ "id": id, "count": 3 })))
        .unwrap();
    assert!(task_of(&h, &id).is_none());
}

// What noteChange leaves: writes under tasks:Task, writes of the carrier, a value that
// does not touch the mails, a second change in the same order; mailbox and letterhead count;
// `rendering` becomes `draft`.
#[test]
fn note_change_writes_once_and_only_for_a_change_of_the_mails() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(2));
    while check(&h, &id).unwrap()["left"] != 0 {}
    let fp = h.attrs(&id, MAILING)["renderedHash"].clone();
    assert!(fp.is_string());
    let quiet = |op: Value, who: &str| {
        let caller = h.me();
        *h.me.borrow_mut() = who.into();
        let n = h.k.borrow().orders.len();
        h.job(|h| h.order(&json!([op]))).unwrap();
        *h.me.borrow_mut() = caller;
        assert!(
            system_orders_since(&h, n).is_empty(),
            "{}",
            orders_since(&h, n)
        );
    };
    // someone works on the task
    quiet(
        json!({ "op": "update", "id": id, "types": { TASK: { "status": "in_progress", "subject": "x" } } }),
        "acct-other",
    );
    set_attr(&h, &id, TASK, "subject", json!("approve · 2"));
    set_attr(&h, &id, TASK, "status", json!("open"));
    // the name changes no mail
    quiet(
        json!({ "op": "update", "id": id, "types": { MAILING: { "name": "Neu" } } }),
        "acct-author",
    );
    // the carrier's own writes pass
    let n = h.k.borrow().orders.len();
    h.job(|h| {
        h.order_as_system(
            &json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Anders" } } }]),
        )
    })
    .unwrap();
    assert_eq!(system_orders_since(&h, n).len(), 1);
    assert_eq!(h.attrs(&id, MAILING)["renderedHash"], fp);
    // two changes in one order, the mailing in `rendering`: one write, `draft`
    set_attr(&h, &id, MAILING, "status", json!("rendering"));
    let n = h.k.borrow().orders.len();
    h.job(|h| {
        h.order(&json!([
            { "op": "update", "id": id, "types": { MAILING: { "body": "Hallo {{ vorname }}" } } },
            { "op": "update", "id": id, "types": { MAILING: { "toColumns": ["to"] } } },
        ]))
    })
    .unwrap();
    assert_eq!(
        system_orders_since(&h, n).len(),
        1,
        "{}",
        orders_since(&h, n)
    );
    let a = h.attrs(&id, MAILING);
    assert!(a.get("renderedHash").is_none());
    assert_eq!(a["status"], "draft");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "check_needed");
    // the letterhead unlinked counts as a change
    while check(&h, &id).unwrap()["left"] != 0 {}
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 2");
    h.job(|h| h.order(&json!([{ "op": "unlink", "id": id, "end": "letterhead" }])))
        .unwrap();
    assert!(h.attrs(&id, MAILING).get("renderedHash").is_none());
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "check_needed");
    // fourEyes alone changes no mail, but the subject of the approval task
    while check(&h, &id).unwrap()["left"] != 0 {}
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "fourEyes": true } } }]))
    })
    .unwrap();
    assert!(h.attrs(&id, MAILING)["renderedHash"].is_string());
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "approve · 2 · four-eyes"
    );
    // an approved mailing: the hook before refuses, nothing after it runs
    *h.me.borrow_mut() = "acct-other".into();
    approve(&h, &json!({ "id": id, "count": 2 })).unwrap();
    let e = h
        .job(|h| {
            h.order(
                &json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "x" } } }]),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
}

// In the fake: the hook writes as the carrier; that write runs checkMailing as
// the carrier and noteChange once more, which passes it.
#[test]
fn note_change_writes_as_the_carrier_without_calling_itself_again() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(1));
    check(&h, &id).unwrap();
    h.after_calls.borrow_mut().clear();
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "preheader": "p" } } }]))
    })
    .unwrap();
    let calls = h.after_calls.borrow().clone();
    // the author's update, then the carrier's (passed); no third
    assert_eq!(calls.len(), 2, "{calls:?}");
    let r = note_change(
        &h,
        &json!({ "phase": "after", "on": "update", "type": MAILING, "id": id, "op": { "op": "update", "id": id, "types": { MAILING: { "subject": "y" } } } }),
    )
    .unwrap();
    // already invalid: in step, nothing to write
    assert!(r.get("invalidated").is_none(), "{r}");
}

// A change of an asset reaches no hook: the approval task stays, approve refuses and
// points to a new check.
#[test]
fn a_changed_asset_leaves_the_task_and_approve_refuses() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(2));
    while check(&h, &id).unwrap()["left"] != 0 {}
    h.k.borrow_mut().objects.get_mut("as1").unwrap().content =
        Some((b"p { color: red }".to_vec(), "text/css".into()));
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 2");
    let e = approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    let hint = serde_json::from_str::<Value>(&e).unwrap()["hint"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(hint.contains("check"), "{hint}");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 2");
}

// A task of the module found closed is opened again; approve does not need the
// task, works beside a foreign task part, and with fourEyes the subject says so while the author
// stays refused.
#[test]
fn approve_needs_no_task_and_a_closed_task_opens_again() {
    let h = Fake::new();
    let id = older(&h, &mailing_params(), &list_of(2));
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Attached);
    set_attr(&h, &id, TASK, "status", json!("cancelled"));
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Updated);
    assert_eq!(task_of(&h, &id).unwrap()["status"], "open");
    // without any task
    check(&h, &id).unwrap();
    h.order_as_system(&Value::Array(task::detach_ops(&id)))
        .unwrap();
    h.job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap();
    assert!(task_of(&h, &id).is_none());
    // beside a foreign task part
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    h.k.borrow_mut().objects.get_mut(&id).unwrap().parts.insert(
        TASK.into(),
        json!({ "subject": "mine", "status": "open" })
            .as_object()
            .unwrap()
            .clone(),
    );
    check(&h, &id).unwrap();
    let r = h
        .job(|h| approve(h, &json!({ "id": id, "count": 2 })))
        .unwrap();
    // nothing wanted after the approval: the foreign part is left as it is
    assert!(r.get("task").is_none(), "{r}");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "mine");
    // four eyes
    let h = Fake::new();
    let mut p = mailing_params();
    p["fourEyes"] = json!(true);
    let id = with_list(&h, &p, &list_of(2));
    check(&h, &id).unwrap();
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "approve · 2 · four-eyes"
    );
    assert!(ends(&h, &id, "assignees").is_empty());
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.four_eyes"
    );
}

// Rows failed at the hand-over end in rows_not_handed for the dispatcher; acknowledge
// ends it, a second one writes nothing; without the right it is refused.
#[test]
fn acknowledge_ends_the_task_of_rows_not_handed() {
    let h = Fake::new();
    let id = approved_n(&h, 2);
    h.job(|h| send_batch(h, &json!({ "id": id, "giveUp": true })))
        .unwrap();
    // not every row handed over yet: nothing to acknowledge
    let r = h.job(|h| acknowledge(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["acknowledged"], false, "{r}");
    assert_eq!(*h.last_writes.borrow(), 0);
    h.job(|h| send_batch(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "rows_not_handed · 1/2"
    );
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (p["failedRows"].as_u64(), p["task"]["state"].as_str()),
        (Some(1), Some("rows_not_handed")),
        "{p}"
    );
    // someone who may neither write the mailing nor is its dispatcher
    *h.me.borrow_mut() = "acct-other".into();
    h.deny("write@massmail:Mailing");
    let e = h.job(|h| acknowledge(h, &json!({ "id": id }))).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.denied.borrow_mut().clear();
    // a writer of the mailing may
    let r = h.job(|h| acknowledge(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["acknowledged"].as_bool(), r["task"].as_str()),
        (Some(true), Some("detached")),
        "{r}"
    );
    assert!(task_of(&h, &id).is_none());
    assert!(h.attrs(&id, MAILING)["failedAckAt"].is_string());
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert!(
        p["failedAckAt"].is_string() && p.get("task").is_none(),
        "{p}"
    );
    // once only
    let r = h.job(|h| acknowledge(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["acknowledged"], false);
    assert_eq!(*h.last_writes.borrow(), 0);
    // not a mailing
    assert_eq!(
        err_id(&acknowledge(&h, &json!({ "id": "mb1" })).unwrap_err()),
        "massmail.not_a_mailing"
    );
}

// A sendBatch that moves the pointer clears a resting time that was found.
#[test]
fn a_moving_hand_over_clears_the_resting_time() {
    let h = Fake::new();
    let id = approved_n(&h, 3);
    set_attr(
        &h,
        &id,
        MAILING,
        "handRestingSince",
        json!("2026-12-04T12:00:00Z"),
    );
    assert_eq!(task::sync_task(&h, &id).unwrap(), Outcome::Attached);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(p["handRestingSince"], "2026-12-04T12:00:00Z", "{p}");
    let r = h
        .job(|h| send_batch(h, &json!({ "id": id, "limit": 1, "resume": true })))
        .unwrap();
    assert_eq!(r["task"], "detached", "{r}");
    assert!(h.attrs(&id, MAILING).get("handRestingSince").is_none());
}

// The first cancel writes only the status and says more while a task hangs; the
// further one calls mail first, reads again, removes the generator at the fresh version and
// detaches the task; a mailing never approved is not cancelled at mail, its task goes anyway.
#[test]
fn a_further_cancel_detaches_the_task() {
    // never approved, with the approval task
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    check(&h, &id).unwrap();
    assert!(task_of(&h, &id).is_some());
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], true, "{r}");
    assert_eq!(*h.last_writes.borrow(), 1);
    assert!(task_of(&h, &id).is_some());
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(p["task"]["state"], "approve", "{p}");
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["task"].as_str()),
        (Some(false), Some("detached")),
        "{r}"
    );
    assert!(task_of(&h, &id).is_none());
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    // without a task, a preparation and anything handed over: more is false
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], false, "{r}");

    // approved, every row handed over, one failed: the task of the dispatcher
    let h = Fake::new();
    let id = approved_n(&h, 2);
    h.job(|h| send_batch(h, &json!({ "id": id, "giveUp": true })))
        .unwrap();
    // keep the generator until the stop
    let g = h.attrs(&id, MAILING)["generator"].clone();
    h.job(|h| send_batch(h, &json!({ "id": id }))).unwrap();
    assert!(task_of(&h, &id).is_some());
    set_attr(&h, &id, MAILING, "generator", g.clone());
    h.k.borrow_mut()
        .generators
        .insert(g.as_str().unwrap().into(), json!({ "state": "resting" }));
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], true);
    assert_eq!(*h.last_writes.borrow(), 1);
    // mail writes the mailing during its call (a mail reported meanwhile): the write after it
    // takes the version read afresh
    let m = id.clone();
    h.during_call("mail:cancelCampaign", move |h| {
        h.k.borrow_mut().objects.get_mut(&m).unwrap().version += 1;
    });
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["task"].as_str()),
        (Some(false), Some("detached")),
        "{r}"
    );
    assert_eq!(h.calls_of("mail:cancelCampaign").len(), 1);
    assert!(h.k.borrow().generators.is_empty());
    assert!(h.attrs(&id, MAILING).get("generator").is_none());
    assert!(task_of(&h, &id).is_none());
}

// progress: the new fields, `rendering` shown as `draft`.
#[test]
fn progress_shows_the_task_and_the_new_counts() {
    let h = Fake::new();
    // checked in part, as a loop of 0.2.0 left it
    let id = with_list(&h, &mailing_params(), &list_of(30));
    check(&h, &id).unwrap();
    {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut(&id).unwrap();
        o.parts.remove(crate::task::PREPARING);
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("status".into(), json!("rendering"));
    }
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (
            p["status"].as_str(),
            p["checkFailed"].as_u64(),
            p["failedRows"].as_u64()
        ),
        (Some("draft"), Some(0), Some(0)),
        "{p}"
    );
    assert!(p.get("task").is_none() && p.get("failedAckAt").is_none());
    check(&h, &id).unwrap();
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        p["task"],
        json!({ "state": "approve", "subject": "approve · 30", "role": "massmail:approver" })
    );
}

// The declaration of tasks at a mailing: acknowledge, noteChange after update, link and unlink, the new
// attributes.
#[test]
fn the_declaration_has_acknowledge_and_note_change() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let types = std::fs::read_to_string(format!("{root}/types/massmail.ts")).unwrap();
    for line in [
        "{ name: \"acknowledge\", impersonates: [\"system\"] }",
        "{ name: \"noteChange\", impersonates: [\"system\"], hookOnly: true }",
        "{ name: \"cancel\", impersonates: [\"system\"] }",
        "{ type: \"massmail:Mailing\", on: \"update\", phase: \"after\", op: \"noteChange\" }",
    ] {
        assert!(module.contains(line), "no {line}");
    }
    for on in ["link", "unlink"] {
        for end in ["mailbox", "letterhead"] {
            let line = format!(
                "{{ type: \"massmail:Mailing\", on: \"{on}\", end: \"{end}\", phase: \"after\", op: \"noteChange\" }}"
            );
            assert!(module.contains(&line), "no {line}");
        }
    }
    let mailing = &types
        [types.find("export class Mailing").unwrap()..types.find("export class Delivery").unwrap()];
    for a in ["failedAckAt?: DateTime", "handRestingSince?: DateTime"] {
        assert!(mailing.contains(a), "Mailing lacks {a}");
    }
    // a person writing these is refused by checkMailing
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(1));
    for k in ["failedAckAt", "handRestingSince"] {
        let e = hook(&h, "update", &id, json!({ k: "2026-12-04T12:00:00Z" })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.mailing_fixed", "{k}");
    }
}

// checkFailed: counted over several portions, 0 when checking starts over, counted at the end
// for a mailing checked in part before the count existed; a draft with failed rows gets
// rows_failed for the author, not approve.
#[test]
fn check_failed_counts_the_rows_that_failed() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["subject"] = json!("{{ funktion }}");
    let mut csv = format!("{HEADER}\n");
    for i in 0..30 {
        let f = if i % 3 == 0 { "" } else { "F" };
        csv.push_str(&format!("r{i}@example.org;;R{i};N;{f};1\n"));
    }
    let id = with_list(&h, &p, &csv);
    let r = check(&h, &id).unwrap();
    assert_eq!(
        (r["failed"].as_u64(), r["left"].as_u64()),
        (Some(9), Some(5)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 9);
    assert!(task_of(&h, &id).is_none());
    check(&h, &id).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 10);
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (t["role"].as_str(), t["subject"].as_str()),
        (Some("massmail:author"), Some("rows_failed · 10/30"))
    );
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    // a restart sets the count to 0
    set_attr(&h, &id, MAILING, "preheader", json!("neu"));
    let r = check(&h, &id).unwrap();
    assert_eq!(r["restarted"], true, "{r}");
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 0);
    while check(&h, &id).unwrap()["left"] != 0 {}
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 10);
    // checked in part before the count existed: no count on the way, counted at the end
    let h = Fake::new();
    let id = with_list(&h, &p, &csv);
    check(&h, &id).unwrap();
    del_attr(&h, &id, MAILING, "checkFailed");
    assert!(task::wanted(&h.get_as_system(&id).unwrap(), h.now()).is_none());
    check(&h, &id).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 10);
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "rows_failed · 10/30");
}

// A change of role through plan(), in both places of attaching: with the order the old task is
// detached and the new one attached in one write; without it the old one is detached and taskDue
// written, no role. A task of the module that hangs while taskDue is set: both go in one write.
#[test]
fn a_change_of_role_in_both_places_of_attaching() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    check(&h, &id).unwrap();
    assert_eq!(task_of(&h, &id).unwrap()["role"], "massmail:approver");
    del_attr(&h, &id, MAILING, "renderedHash");
    let view = h.get_as_system(&id).unwrap();
    let kinds = |ops: &[Value]| -> Vec<String> {
        ops.iter()
            .map(|o| o["op"].as_str().unwrap().to_string())
            .collect()
    };
    let (ops, out) = task::plan(&h, &id, &view, true);
    assert_eq!(out, Outcome::Replaced);
    assert_eq!(
        kinds(&ops),
        [
            "unlink", "unlink", "unlink", "unlink", "detach", "attach", "link"
        ]
    );
    assert_eq!(ops[5]["values"]["role"], "massmail:author");
    let (ops, out) = task::plan(&h, &id, &view, false);
    assert_eq!(out, Outcome::Due);
    assert_eq!(
        kinds(&ops),
        ["unlink", "unlink", "unlink", "unlink", "detach", "update"]
    );
    assert_eq!(ops[5]["types"][MAILING]["taskDue"], "check_needed");
    assert!(!Value::Array(ops.clone()).to_string().contains("\"role\""));
    h.job(|h| task::sync_task_with(h, &id, false).map(|o| json!(o.as_str())))
        .unwrap();
    assert!(task_of(&h, &id).is_none());
    assert_eq!(h.attrs(&id, MAILING)["taskDue"], "check_needed");
    // a task of the module and taskDue together, then nothing wanted: one write takes both
    task::sync_task_with(&h, &id, true).unwrap();
    set_attr(&h, &id, MAILING, "taskDue", json!("check_needed"));
    assert!(task_of(&h, &id).is_some());
    set_attr(&h, &id, MAILING, "status", json!("cancelled"));
    let n = h.k.borrow().orders.len();
    assert_eq!(
        task::sync_task_with(&h, &id, false).unwrap(),
        Outcome::Detached
    );
    assert_eq!(h.k.borrow().orders.len(), n + 1);
    assert!(task_of(&h, &id).is_none());
    assert!(h.attrs(&id, MAILING).get("taskDue").is_none());
}

// The schedule `watch`.

use crate::watch;

/// An attribute of the mailing is empty (absent or null).
fn empty(h: &Fake, id: &str, k: &str) -> bool {
    h.attrs(id, MAILING).get(k).is_none_or(Value::is_null)
}

/// `watch` as the carrier, as one order of the kernel, scheduled at `at`.
fn watch_at(h: &Fake, at: &str) -> Result<Value, String> {
    let me = h.me.borrow().clone();
    *h.me.borrow_mut() = CARRIER.into();
    let r = h.job(|h| watch::watch(h, &json!({ "scheduled": at })));
    *h.me.borrow_mut() = me;
    r
}

/// One run of `watch` as the carrier with the place of attaching given, as one order of the
/// kernel; what it did, or its error.
fn watch_run(h: &Fake, at: &str, attach: bool) -> Result<watch::Run, String> {
    let me = h.me.borrow().clone();
    *h.me.borrow_mut() = CARRIER.into();
    let got = std::cell::RefCell::new(None);
    let r = h.job(|h| {
        let run = watch::run(h, &json!({ "scheduled": at }), attach)?;
        *got.borrow_mut() = Some(run);
        Ok(json!({}))
    });
    *h.me.borrow_mut() = me;
    r.map(|_| got.into_inner().unwrap())
}

/// An approved mailing `m<i>` handed over by a generator `g<i>` in `state`, put directly.
fn put_handing(h: &Fake, i: usize, state: &str) -> String {
    let (id, g) = (format!("m{i:04}"), format!("g{i:04}"));
    h.put(
        &id,
        "r1",
        MAILING,
        json!({ "name": "n", "status": "approved", "rows": 3, "handedSeq": 1, "createdBy": "acct-author",
                "dispatcher": "acct-author", "approvedBy": "acct-author", "generator": g }),
    );
    h.k.borrow_mut()
        .generators
        .insert(g, json!({ "state": state, "failures": 0 }));
    id
}

const AT: &str = "2026-12-04T12:00:00+00:00";

// The fallback: operations write `taskDue`, `watch` attaches the task as the carrier and empties
// `taskDue`; when nothing is wanted any more it only empties it. A task that no longer fits is
// brought in step as well. The declared rule fits the place of attaching, and so does the
// interval the number of a run is counted in.
#[test]
fn watch_attaches_what_is_due_and_its_rule_fits_the_place_of_attaching() {
    let h = Fake::new();
    *h.commit_checks_role.borrow_mut() = true;
    let id = with_list(&h, &mailing_params(), &list_of(2));
    h.job(|h| task::sync_task_with(h, &id, false).map(|o| json!(o.as_str())))
        .unwrap();
    *h.commit_checks_role.borrow_mut() = false;
    check(&h, &id).unwrap();
    h.order_as_system(&Value::Array(task::detach_ops(&id)))
        .unwrap();
    *h.commit_checks_role.borrow_mut() = true;
    h.job(|h| task::sync_task_with(h, &id, false).map(|o| json!(o.as_str())))
        .unwrap();
    assert_eq!(h.attrs(&id, MAILING)["taskDue"], "approve");
    assert!(task_of(&h, &id).is_none());
    // a mailing whose task is due, but cancelled meanwhile: taskDue emptied, nothing attached
    let gone = with_list(&h, &mailing_params(), &list_of(2));
    set_attr(&h, &gone, MAILING, "taskDue", json!("check_needed"));
    set_attr(&h, &gone, MAILING, "status", json!("cancelled"));
    // the run attaches as the carrier: the role checked in its identity passes
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 2, "visited": 2, "written": 2, "skipped": 0, "left": 0 })
    );
    let t = task_of(&h, &id).unwrap();
    assert_eq!(
        (t["role"].as_str(), t["subject"].as_str()),
        (Some("massmail:approver"), Some("approve · 2"))
    );
    assert!(empty(&h, &id, "taskDue"));
    assert!(empty(&h, &gone, "taskDue") && task_of(&h, &gone).is_none());
    // in step: a further run writes nothing
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        (r["candidates"].as_u64(), r["written"].as_u64()),
        (Some(1), Some(0))
    );
    // a task that no longer fits (found through @ownTasks): detached
    set_attr(&h, &id, MAILING, "status", json!("cancelled"));
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(r["written"], 1);
    assert!(task_of(&h, &id).is_none());
    // the rule and the interval follow the place of attaching
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    assert!(module.contains(&format!(
        "export const schedules: ScheduleDef[] = [ {{ op: \"watch\", rrule: \"{}\" }} ];",
        watch::WATCH_RRULE
    )));
    assert_eq!(watch::WATCH_RRULE, watch::rrule(task::ATTACH_IN_ORDER));
    assert_eq!(watch::rrule(true), "FREQ=HOURLY");
    assert_eq!(watch::rrule(false), "FREQ=MINUTELY;INTERVAL=10");
    assert_eq!(
        (watch::interval_secs(true), watch::interval_secs(false)),
        (3600, 600)
    );
    assert!(module.contains("{ name: \"watch\", impersonates: [\"system\"] }"));
    // the number of a run counts in the interval of its rule
    let h = Fake::new();
    for i in 0..40 {
        put_handing(&h, i, "active");
    }
    // 1970-01-01T05:20:00Z: run 5 of the hourly rule, run 32 of the rule every 10 minutes
    let at = "1970-01-01T05:20:00+00:00";
    assert_eq!(watch_run(&h, at, true).unwrap().start, 50 % 40);
    assert_eq!(watch_run(&h, at, false).unwrap().start, 320 % 40);
}

// A resting generator: `handRestingSince` set and the task `handover_stopped` to the dispatcher
// in one write; running again, or gone, empties it and detaches the task. `sendBatch` that moves
// the pointer, and with `resume`, empty it too.
#[test]
fn watch_notices_a_resting_generator() {
    let h = Fake::new();
    let id = approved_n(&h, 30);
    let g = h.attrs(&id, MAILING)["generator"]
        .as_str()
        .unwrap()
        .to_string();
    let rest =
        |h: &Fake| h.k.borrow_mut().generators.get_mut(&g).unwrap()["state"] = json!("resting");
    // running: nothing to write
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 1, "visited": 1, "written": 0, "skipped": 0, "left": 0 })
    );
    rest(&h);
    let n = h.k.borrow().orders.len();
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(r["written"], 1);
    assert_eq!(h.k.borrow().orders.len(), n + 1, "one write");
    assert_eq!(
        h.attrs(&id, MAILING)["handRestingSince"],
        "2026-12-04T12:00:00Z"
    );
    let t = task_of(&h, &id).unwrap();
    assert_eq!(t["role"], "massmail:approver");
    assert_eq!(t["subject"], "handover_stopped · 2026-12-04T12:00:00Z");
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    assert_eq!(
        progress(&h, &json!({ "id": id })).unwrap()["handRestingSince"],
        "2026-12-04T12:00:00Z"
    );
    // still resting: nothing written again
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 0);
    // running again: emptied, task detached
    h.k.borrow_mut().generators.get_mut(&g).unwrap()["state"] = json!("active");
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 1);
    assert!(empty(&h, &id, "handRestingSince") && task_of(&h, &id).is_none());
    // gone from the kernel's list: the same
    rest(&h);
    watch_at(&h, AT).unwrap();
    assert!(task_of(&h, &id).is_some());
    let kept = h.k.borrow_mut().generators.remove(&g).unwrap();
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 1);
    assert!(empty(&h, &id, "handRestingSince") && task_of(&h, &id).is_none());
    h.k.borrow_mut().generators.insert(g.clone(), kept);
    // a list of generators that cannot be read decides nothing about resting
    h.answer("generator", Err(kernel_error("rights.denied")));
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 0);
    // sendBatch that moves the pointer empties it
    watch_at(&h, AT).unwrap();
    assert!(!empty(&h, &id, "handRestingSince"));
    let r = batch(&h, &id, json!({ "limit": 1 })).unwrap();
    assert_eq!(r["task"], "detached", "{r}");
    assert!(empty(&h, &id, "handRestingSince") && task_of(&h, &id).is_none());
    // and so does sendBatch with resume, which sets the generator going
    watch_at(&h, AT).unwrap();
    assert!(!empty(&h, &id, "handRestingSince"));
    let r = batch(&h, &id, json!({ "limit": 1, "resume": true })).unwrap();
    assert_eq!(
        (r["resumed"].as_bool(), r["task"].as_str()),
        (Some(true), Some("detached")),
        "{r}"
    );
    assert!(empty(&h, &id, "handRestingSince") && task_of(&h, &id).is_none());
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 0);
}

// Limits of a run: every page of a list is read; the start moves by 10 with the number of the
// run; the first section always runs; no section starts after 4 s; no mailing is visited or
// written after 7 s; `left` counts the rest; within ⌈n/10⌉ runs every candidate was in a first
// section.
#[test]
fn watch_works_in_sections_within_its_budget() {
    // more than 500 candidates in a list
    let h = Fake::new();
    for i in 0..1203 {
        put_handing(&h, i, "active");
    }
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 1203, "visited": 1203, "written": 0, "skipped": 0, "left": 0 })
    );
    // 37 candidates; a clock that moves 400 ms per reading lets only the first section run
    let h = Fake::new();
    let ids: Vec<String> = (0..37).map(|i| put_handing(&h, i, "active")).collect();
    h.set_tick(chrono::Duration::milliseconds(400));
    let mut seen = std::collections::BTreeSet::new();
    let mut last: Option<usize> = None;
    for k in 0..4 {
        let at = format!("1970-01-0{}T0{k}:00:00+00:00", 2);
        let run = watch_run(&h, &at, true).unwrap();
        assert_eq!(run.visited.len(), 10);
        let want: Vec<String> = (0..10).map(|i| ids[(run.start + i) % 37].clone()).collect();
        assert_eq!(run.visited, want);
        if let Some(l) = last {
            assert_eq!(run.start, (l + 10) % 37);
        }
        last = Some(run.start);
        seen.extend(run.visited);
    }
    assert_eq!(
        seen.len(),
        37,
        "every candidate in a first section within 4 runs"
    );
    // 600 ms per reading: the first section runs to its end though 4 s passed in it
    h.set_tick(chrono::Duration::milliseconds(600));
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 37, "visited": 10, "written": 0, "skipped": 0, "left": 27 })
    );
    // 300 ms: the second section starts at 3.3 s and runs; the third would start at 6.9 s
    h.set_tick(chrono::Duration::milliseconds(300));
    assert_eq!(watch_at(&h, AT).unwrap()["visited"], 20);
    // 700 ms: the tenth mailing comes at 7 s and is neither visited nor written
    let h = Fake::new();
    let ids: Vec<String> = (0..12).map(|i| put_handing(&h, i, "resting")).collect();
    h.set_tick(chrono::Duration::milliseconds(700));
    let run = watch_run(&h, "1970-01-01T00:00:00+00:00", true).unwrap();
    assert_eq!((run.start, run.visited.len(), run.written.len()), (0, 9, 9));
    for (i, id) in ids.iter().enumerate() {
        assert_eq!(empty(&h, id, "handRestingSince"), i >= 9, "{id}");
    }
}

// A run writes without expected versions, but a write that attaches a task expects the version
// it read; a write that fails discards the whole run, also what it wrote at other mailings; a
// mailing whose write fails lastingly discards every run that reaches it, and no other; anyone
// but the carrier is refused.
#[test]
fn watch_writes_without_versions_but_for_an_attach_and_fails_whole() {
    let h = Fake::new();
    let ids: Vec<String> = (0..3).map(|i| put_handing(&h, i, "resting")).collect();
    let n = h.k.borrow().orders.len();
    assert_eq!(watch_at(&h, AT).unwrap()["written"], 3);
    let w = orders_since(&h, n);
    // a write that attaches a task expects the version read
    assert!(w.contains("expectVersions"), "{w}");
    assert!(
        w.contains("\"attach\"") && w.contains("handRestingSince"),
        "{w}"
    );
    // a write that attaches nothing does not
    for id in &ids {
        let g = h.attrs(id, MAILING)["generator"]
            .as_str()
            .unwrap()
            .to_string();
        h.k.borrow_mut()
            .generators
            .insert(g, json!({ "state": "active", "failures": 0 }));
    }
    let n = h.k.borrow().orders.len();
    assert_eq!(
        watch_at(&h, "2026-12-04T13:00:00+00:00").unwrap()["written"],
        3
    );
    let w = orders_since(&h, n);
    assert!(
        w.contains("\"detach\"") && !w.contains("expectVersions"),
        "{w}"
    );
    // a lock on the middle one: the error passes unchanged and nothing of the run stays
    let h = Fake::new();
    let ids2: Vec<String> = (0..3).map(|i| put_handing(&h, i, "resting")).collect();
    h.locked.borrow_mut().insert(ids2[1].clone());
    let e = watch_at(&h, AT).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    for id in &ids2 {
        assert!(
            empty(&h, id, "handRestingSince") && task_of(&h, id).is_none(),
            "{id}"
        );
    }
    // every run fails while every run reaches it
    assert_eq!(
        err_id(&watch_at(&h, "2026-12-04T13:00:00+00:00").unwrap_err()),
        "lock.held"
    );
    // with more candidates than a run reaches, only the runs whose sections hold it
    let h = Fake::new();
    let ids3: Vec<String> = (0..25).map(|i| put_handing(&h, i, "resting")).collect();
    h.locked.borrow_mut().insert(ids3[12].clone());
    h.set_tick(chrono::Duration::milliseconds(400));
    // run 1 starts at 10 and reaches the locked one
    let e = watch_run(&h, "1970-01-01T01:00:00+00:00", true).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    assert!(empty(&h, &ids3[10], "handRestingSince"));
    // run 0 starts at 0 and does not
    let run = watch_run(&h, "1970-01-01T00:00:00+00:00", true).unwrap();
    assert_eq!(run.written, ids3[..10].to_vec());
    // a person may not run it
    let e = h.job(|h| watch::watch(h, &json!({}))).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    assert_eq!(ids.len(), 3);
}

// The first cancel: a read after its write that fails says `more`, so that the caller calls again
// and nothing is left behind unseen; the stop itself stands.
#[test]
fn a_first_cancel_that_cannot_read_again_says_more() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    h.system_get_errors
        .borrow_mut()
        .insert(id.clone(), kernel_error("tenant.busy"));
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["status"].as_str(), r["more"].as_bool()),
        (Some("cancelled"), Some(true)),
        "{r}"
    );
    assert_eq!(h.attrs(&id, MAILING)["status"], "cancelled");
    h.system_get_errors.borrow_mut().clear();
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], false, "{r}");
}

// A task of the module in a structure (`parent`) is left at a stop: the first cancel says `more`,
// the further cancel answers `blocked` and leaves it.
#[test]
fn cancel_leaves_a_blocked_task() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(2));
    check(&h, &id).unwrap();
    h.k.borrow_mut()
        .objects
        .get_mut(&id)
        .unwrap()
        .refs
        .insert("parent".into(), vec!["mb1".into()]);
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(r["more"], true, "{r}");
    let r = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(
        (r["more"].as_bool(), r["task"].as_str()),
        (Some(false), Some("blocked")),
        "{r}"
    );
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 2");
}

// noteChange at a mailing that carries someone else's task part: only the fingerprint is
// emptied, the task part is not written.
#[test]
fn note_change_with_a_foreign_task_writes_only_the_fingerprint() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(2));
    h.k.borrow_mut().objects.get_mut(&id).unwrap().parts.insert(
        TASK.into(),
        json!({ "subject": "mine", "status": "open" })
            .as_object()
            .unwrap()
            .clone(),
    );
    while check(&h, &id).unwrap()["left"] != 0 {}
    assert!(h.attrs(&id, MAILING)["renderedHash"].is_string());
    let n = h.k.borrow().orders.len();
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "body": "Hallo {{ vorname }}" } } }]))
    })
    .unwrap();
    let sys = system_orders_since(&h, n);
    assert_eq!(sys.len(), 1, "{sys:?}");
    let ops = sys[0]["ops"].as_array().unwrap();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert_eq!(ops[0]["types"][MAILING]["renderedHash"], Value::Null);
    assert!(empty(&h, &id, "renderedHash"));
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "mine");
}

// noteChange that loses a race (its write as the carrier meets a concurrent order) undoes the
// author's save; repeated, the save goes through.
#[test]
fn a_note_change_that_loses_a_race_undoes_the_save() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(2));
    while check(&h, &id).unwrap()["left"] != 0 {}
    let before = h.attrs(&id, MAILING);
    let save = |h: &Fake| {
        h.job(|h| {
            h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "body": "Hallo {{ vorname }}" } } }]))
        })
    };
    h.system_order_errors
        .borrow_mut()
        .push_back(kernel_error("order.retry"));
    let e = save(&h).unwrap_err();
    assert_eq!(err_id(&e), "order.retry");
    assert_eq!(h.attrs(&id, MAILING), before);
    save(&h).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["body"], "Hallo {{ vorname }}");
    assert!(empty(&h, &id, "renderedHash"));
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "check_needed");
}

// An operation attaches the task between the run's read and its write: the kernel refuses a
// second attach with `type.already_attached`, which would count as a failure of the schedule; at
// the version read the race ends as `version.changed`, a passing conflict, and the run writes
// nothing.
#[test]
fn watch_loses_an_attach_race_as_a_passing_conflict() {
    let h = Fake::new();
    let id = put_handing(&h, 0, "resting");
    let attach = |id: &str| {
        json!([{ "op": "attach", "id": id, "type": task::TASK,
            "values": { "subject": "handover_stopped", "status": "open",
                        "role": "massmail:approver", "origin": "massmail" } }])
    };
    // a second attach of the same type is refused
    let other = put_handing(&h, 1, "active");
    h.order_as_system(&attach(&other)).unwrap();
    let e = h.order_as_system(&attach(&other)).unwrap_err();
    assert_eq!(err_id(&e), "type.already_attached");
    assert!(!watch::passing(&e));
    h.order_as_system(&Value::Array(task::detach_ops(&other)))
        .unwrap();
    // the race
    h.system_order_races.borrow_mut().push_back(attach(&id));
    let e = watch_at(&h, AT).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert!(watch::passing(&e));
    assert!(empty(&h, &id, "handRestingSince"));
}

// One mailing does not stop the schedule: a mailing the carrier may not write and a mailing it
// cannot read are left out and counted; a passing conflict on reading still fails the run.
#[test]
fn watch_leaves_out_what_it_cannot_read_or_write() {
    let h = Fake::new();
    let ids: Vec<String> = (0..3).map(|i| put_handing(&h, i, "resting")).collect();
    h.deny_system(&format!("{}:write@massmail:Mailing", ids[1]));
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 3, "visited": 3, "written": 2, "skipped": 1, "left": 0 })
    );
    assert!(empty(&h, &ids[1], "handRestingSince") && task_of(&h, &ids[1]).is_none());
    assert!(!empty(&h, &ids[0], "handRestingSince") && !empty(&h, &ids[2], "handRestingSince"));
    // a read that fails for good: left out
    let h = Fake::new();
    let ids: Vec<String> = (0..3).map(|i| put_handing(&h, i, "resting")).collect();
    h.system_get_errors
        .borrow_mut()
        .insert(ids[0].clone(), kernel_error("rights.denied"));
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        (r["written"].as_u64(), r["skipped"].as_u64()),
        (Some(2), Some(1)),
        "{r}"
    );
    // a passing conflict on reading goes out unchanged, and nothing of the run stays
    h.system_get_errors
        .borrow_mut()
        .insert(ids[0].clone(), kernel_error("tenant.busy"));
    for id in &ids[1..] {
        del_attr(&h, id, MAILING, "handRestingSince");
    }
    let e = watch_at(&h, AT).unwrap_err();
    assert_eq!(err_id(&e), "tenant.busy");
    assert!(empty(&h, &ids[1], "handRestingSince"));
    for c in watch::PASSING {
        assert!(watch::passing(&kernel_error(c)), "{c}");
    }
    assert!(!watch::passing(&kernel_error("rights.denied")));
}

// A mailing in two lists is one candidate; a second list with more than 500 hits is read to its
// end as well.
#[test]
fn watch_counts_a_mailing_once_and_reads_every_list_to_its_end() {
    let h = Fake::new();
    // in @handingOver and in @ownTasks (a task of the module left for its structure)
    let both = put_handing(&h, 0, "active");
    let blocked = |h: &Fake, id: &str| {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut(id).unwrap();
        o.parts.insert(
            TASK.into(),
            json!({ "role": "massmail:author", "subject": "x", "status": "open" })
                .as_object()
                .unwrap()
                .clone(),
        );
        o.refs.insert("parent".into(), vec!["mb1".into()]);
    };
    blocked(&h, &both);
    // 501 more in @ownTasks only
    for i in 1..=501 {
        let id = format!("t{i:04}");
        h.put(
            &id,
            "r1",
            MAILING,
            json!({ "name": "n", "status": "draft" }),
        );
        blocked(&h, &id);
    }
    let r = watch_at(&h, AT).unwrap();
    assert_eq!(
        r,
        json!({ "candidates": 502, "visited": 502, "written": 0, "skipped": 0, "left": 0 })
    );
}

// The preparation: `prepare`, `stepPrepare`, `failPrepare`, the hook `checkPreparing`.

use crate::task::PREPARING;

/// The list `bytes` taken in at mailing `id` as the acceptance does it: the content, its SHA-256
/// in `listSha256`, and the file name and media type in `listOptions`.
fn put_list(h: &Fake, id: &str, bytes: &[u8], filename: &str) {
    {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut(id).unwrap();
        o.content = Some((bytes.to_vec(), "text/csv".into()));
        o.filename = Some(filename.into());
    }
    set_attr(h, id, MAILING, "listSha256", json!(sha256_hex(bytes)));
    set_attr(
        h,
        id,
        MAILING,
        "listOptions",
        json!(json!({ "filename": filename, "mediaType": "text/csv" }).to_string()),
    );
}

/// A mailing created with `params` and the list `csv` taken in by `loadRecipients`, without the
/// short way: the part hangs, nothing is read yet.
fn accepted(h: &Fake, params: &Value, csv: &str) -> String {
    let id = new_mailing(h, params);
    h.job(|h| Ok(taken_in(h, &id, csv))).unwrap();
    assert!(has_preparing(h, &id));
    id
}

fn has_preparing(h: &Fake, id: &str) -> bool {
    h.k.borrow().objects[id].parts.contains_key(PREPARING)
}

fn set_prep(h: &Fake, id: &str, k: &str, v: Value) {
    h.k.borrow_mut()
        .objects
        .get_mut(id)
        .unwrap()
        .parts
        .entry(PREPARING.to_string())
        .or_default()
        .insert(k.into(), v);
}

/// One portion as one order of the kernel.
fn step(h: &Fake, id: &str) -> Result<Value, String> {
    h.job(|h| step_prepare(h, &json!({ "id": id })))
}

/// Portions until the answer carries no `more: true`; every answer.
fn step_all(h: &Fake, id: &str) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        let r = step(h, id).unwrap();
        assert!(r["more"].is_boolean(), "{r}");
        let more = r["more"] == json!(true);
        out.push(r);
        if !more {
            return out;
        }
        assert!(out.len() < 1000);
    }
}

fn as_account<T>(h: &Fake, who: &str, f: impl FnOnce() -> T) -> T {
    let me = h.me.borrow().clone();
    *h.me.borrow_mut() = who.into();
    let r = f();
    *h.me.borrow_mut() = me;
    r
}

fn preparing_hooks(h: &Fake) {
    for on in ["create", "update", "delete"] {
        h.hook(PREPARING, on, check_preparing);
    }
}

fn rows_of(h: &Fake, id: &str) -> usize {
    rows_by_seq(h, id).len()
}

// The part is the module's: attached, written and detached by the module only; a write of the
// mailing and the deletion of the whole mailing pass.
#[test]
fn only_the_module_writes_the_part_of_the_preparation() {
    let h = Fake::new();
    mailing_hooks(&h);
    preparing_hooks(&h);
    let id = accepted(&h, &mailing_params(), &list_of(3));
    for who in ["acct-author", "acct-drone"] {
        as_account(&h, who, || {
            for ops in [
                json!([{ "op": "update", "id": id, "types": { PREPARING: { "prepareTries": 0 } } }]),
                json!([{ "op": "detach", "id": id, "type": PREPARING }]),
            ] {
                let e = h.job(|h| h.order(&ops)).unwrap_err();
                assert_eq!(err_id(&e), "massmail.module_only", "{who} {ops}");
            }
        });
    }
    assert!(has_preparing(&h, &id));
    // a template change passes
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Neu {{ vorname }}" } } }]))
    })
    .unwrap();
    // attaching it is refused as well
    let other = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let e = h
        .job(|h| {
            h.order(&json!([{ "op": "attach", "id": other, "type": PREPARING,
                "values": { "prepareSince": AT } }]))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    // the drone's account attaches it neither
    as_account(&h, "acct-drone", || {
        let e = h
            .job(|h| {
                h.order(&json!([{ "op": "attach", "id": other, "type": PREPARING,
                    "values": { "prepareSince": AT } }]))
            })
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only");
    });
    // the other forms of an operation the hook is given: a create naming the type under
    // `types`, an update giving `values` with `type`
    for who in ["acct-author", "acct-drone"] {
        as_account(&h, who, || {
            for (on, op) in [
                (
                    "create",
                    json!({ "op": "create", "types": { PREPARING: { "prepareSince": AT } } }),
                ),
                (
                    "update",
                    json!({ "op": "update", "id": id, "type": PREPARING, "values": { "prepareTries": 0 } }),
                ),
            ] {
                let e = check_preparing(
                    &h,
                    &json!({ "phase": "before", "on": on, "type": PREPARING, "id": id, "op": op }),
                )
                .unwrap_err();
                assert_eq!(err_id(&e), "massmail.module_only", "{who} {op}");
            }
        });
    }
    // the author deletes the whole draft with the part; the kernel asks for `delete` at every type
    // of the object, so the profile holds it at the part, and the hook refuses only a lone detach
    h.job(|h| h.order(&json!([{ "op": "delete", "id": id }])))
        .unwrap();
    assert!(!h.k.borrow().objects.contains_key(&id));
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm");
    let module = std::fs::read_to_string(format!("{root}/module.ts")).unwrap();
    let author = &module[module.find("{ name: \"author\"").unwrap()..];
    let author = &author[..author.find("] },").unwrap()];
    assert!(
        author.contains("{ sign: \"+\", art: [\"delete\"], types: [\"massmail:Preparing\"], room: \"massmail\" }"),
        "{author}"
    );
    as_account(&h, "acct-author", || {
        let e = check_preparing(
            &h,
            &json!({ "phase": "before", "on": "delete", "type": PREPARING, "id": other,
                     "op": { "op": "detach", "id": other, "type": PREPARING } }),
        )
        .unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only");
        check_preparing(
            &h,
            &json!({ "phase": "before", "on": "delete", "type": PREPARING, "id": other,
                     "op": { "op": "delete", "id": other } }),
        )
        .unwrap();
    });
}

// The hooks of `tasks` read the mailing in the identity of the order, and the account of the
// operations drone sees it only through the part. The portion that checks the last row therefore
// brings the task in step with the part still hanging, and the next portion only detaches the
// part. A person who may read the mailing gets both in one portion. A cancelled mailing loses its
// task before the part.
#[test]
fn the_drone_finishes_a_preparation_it_sees_only_through_the_part() {
    let h = Fake::new();
    h.sees_only
        .borrow_mut()
        .insert("acct-drone".into(), PREPARING.into());
    let id = accepted(&h, &mailing_params(), &list_of(60));
    h.denied.borrow_mut().push("read@massmail:Mailing".into());
    let answers = as_account(&h, "acct-drone", || step_all(&h, &id));
    let last = answers.last().unwrap();
    assert_eq!(last["more"], false, "{answers:?}");
    let before = &answers[answers.len() - 2];
    assert_eq!(before["more"], true);
    assert_eq!(before["task"], "attached");
    assert!(last.get("task").is_none(), "{last}");
    assert!(!has_preparing(&h, &id));
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 60);
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 60");
    // the same last portion in one order would have been refused by the hook of `tasks`
    let other = accepted(&h, &mailing_params(), &list_of(60));
    h.denied.borrow_mut().retain(|d| d != "read@massmail:Mailing");
    let e = as_account(&h, "acct-drone", || {
        loop {
            match step(&h, &other) {
                Ok(r) if r["more"] == true => continue,
                Ok(r) => break Ok(r),
                Err(e) => break Err(e),
            }
        }
    })
    .unwrap_err();
    assert_eq!(err_id(&e), "object.not_found");
    // by a person who may read the mailing: done in one portion
    let mine = accepted(&h, &mailing_params(), &list_of(60));
    let answers = step_all(&h, &mine);
    assert_eq!(answers.last().unwrap()["task"], "attached");
    assert!(!has_preparing(&h, &mine));
    // a cancelled mailing: the task goes before the part, so the drone may take both off
    h.denied.borrow_mut().push("read@massmail:Mailing".into());
    let c = accepted(&h, &mailing_params(), &list_of(60));
    as_account(&h, "acct-drone", || {
        for _ in 0..3 {
            assert_eq!(step(&h, &c).unwrap()["more"], true);
        }
    });
    set_attr(&h, &c, MAILING, "status", json!("cancelled"));
    h.job(|h| {
        h.order_as_system(&json!([{ "op": "attach", "id": c, "type": task::TASK,
            "values": { "subject": "x", "status": "open", "role": "massmail:author", "origin": "massmail" } }]))
    })
    .unwrap();
    let r = as_account(&h, "acct-drone", || step(&h, &c)).unwrap();
    assert_eq!(r["more"], false);
    assert!(!has_preparing(&h, &c) && task_of(&h, &c).is_none());
}

// 2000 rows in portions of 40 and 25; `more` is always a boolean; the last portion detaches the
// part and attaches the task to approve. The order of the rows is the one loadRecipients gives.
#[test]
fn step_prepare_loads_and_checks_2000_rows() {
    let h = Fake::new();
    let id = accepted(&h, &mailing_params(), &list_of(2000));
    let answers = step_all(&h, &id);
    assert_eq!(answers.len(), 1 + 49 + 80, "{}", answers.len());
    let a = h.attrs(&id, MAILING);
    assert_eq!(
        (
            a["rows"].as_u64(),
            a["loaded"].as_u64(),
            a["checkedSeq"].as_u64()
        ),
        (Some(2000), Some(2000), Some(2000))
    );
    assert_eq!(a["checkFailed"], 0);
    assert_eq!(a["status"], "draft");
    assert!(
        answers[..50]
            .iter()
            .all(|r| r["prepare"]["phase"] == "load" || r["prepare"]["phase"] == "check")
    );
    assert!(answers[50..129].iter().all(|r| r["rendered"] == 25));
    let rows = rows_by_seq(&h, &id);
    assert_eq!(rows.len(), 2000);
    assert!(rows.iter().enumerate().all(|(i, r)| r.0 == i as u64 + 1));
    assert!(!has_preparing(&h, &id));
    let last = answers.last().unwrap();
    assert_eq!(last["more"], false);
    assert_eq!(last["prepare"]["state"], "none");
    assert!(
        task_of(&h, &id).unwrap()["subject"]
            .as_str()
            .unwrap()
            .starts_with("approve")
    );
    // nothing left: a further portion is refused
    assert_eq!(
        err_id(&step(&h, &id).unwrap_err()),
        "massmail.not_preparing"
    );
}

// The short way of loadRecipients and the portions give the same rows in the same order.
#[test]
fn the_short_way_orders_the_rows_as_the_portions() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    p["skipColumn"] = json!("senden");
    let files = ["c.pdf", "", "./a.pdf", "a.pdf", "b.pdf", ""];
    let mut csv = format!("{HEADER};datei;senden\n");
    for i in 0..24 {
        let skip = if i % 19 == 7 { "nein" } else { "ja" };
        csv.push_str(&format!(
            "r{i}@example.org;;R{i};N{};;1;{};{skip}\n",
            i % 4,
            files[i % files.len()]
        ));
    }
    let short = new_mailing(&h, &p);
    let up = h.upload(csv.as_bytes());
    load_recipients(&h, &json!({ "id": short, "upload": up })).unwrap();
    assert!(!has_preparing(&h, &short));
    let new = accepted(&h, &p, &csv);
    step_all(&h, &new);
    assert_eq!(rows_by_seq(&h, &short), rows_by_seq(&h, &new));
    assert_eq!(h.attrs(&new, MAILING)["skipped"], 1);
    for k in ["columns", "skipped", "rows", "listOptions", "listSha256"] {
        assert_eq!(
            h.attrs(&new, MAILING)[k],
            h.attrs(&short, MAILING)[k],
            "{k}"
        );
    }
}

// A portion repeated after a lost answer creates nothing twice; it writes at the version read.
// Every portion that works renews `prepareSince` and empties the count of tries.
#[test]
fn a_repeated_portion_creates_nothing_twice_and_renews_the_part() {
    let h = Fake::new();
    h.set_now(chrono::DateTime::parse_from_rfc3339(AT).unwrap().into());
    let id = accepted(&h, &mailing_params(), &list_of(100));
    let n = h.k.borrow().orders.len();
    step(&h, &id).unwrap();
    assert!(orders_since(&h, n).contains("expectVersions"));
    // the answer was lost: the drone calls again
    step(&h, &id).unwrap();
    let rows = rows_by_seq(&h, &id);
    assert_eq!(rows.len(), 80);
    let seqs: std::collections::BTreeSet<u64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(seqs.len(), 80);
    // two portions at once: one reads the mailing, the other runs through in between; the first
    // then writes at the version it read and the kernel refuses it
    let stale = h.get_as_system(&id).unwrap();
    step(&h, &id).unwrap();
    assert_eq!(rows_of(&h, &id), 100);
    let e = h
        .job(|h| crate::prepare::portion(h, &id, &stale, h.now()))
        .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert_eq!(rows_of(&h, &id), 100);
    // tries, retry time and error emptied, the time renewed
    set_prep(&h, &id, "prepareTries", json!(2));
    set_prep(&h, &id, "prepareRetryAfter", json!(AT));
    set_prep(&h, &id, "prepareError", json!("module.timeout: x"));
    h.set_now(
        chrono::DateTime::parse_from_rfc3339("2026-12-04T12:05:00+00:00")
            .unwrap()
            .into(),
    );
    step(&h, &id).unwrap();
    let p = h.attrs(&id, PREPARING);
    assert_eq!(p["prepareSince"], "2026-12-04T12:05:00Z");
    for k in ["prepareTries", "prepareRetryAfter", "prepareError"] {
        assert!(p.get(k).is_none_or(Value::is_null), "{k}: {p:?}");
    }
    assert_eq!(rows_of(&h, &id), 100);
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 25);
}

/// The preparation of `csv` (or of `bytes` set up by `setup`) ends in the error state with
/// `error_id`; no row, the task `prepare_failed` to the author. Answers `prepareError`.
fn fails_with(
    h: &Fake,
    params: &Value,
    csv: &str,
    setup: impl Fn(&Fake, &str),
    error_id: &str,
) -> String {
    let id = accepted(h, params, csv);
    setup(h, &id);
    let r = step(h, &id).unwrap();
    assert_eq!(r["more"], false, "{r}");
    assert_eq!(r["prepare"]["state"], "failed", "{r}");
    assert_eq!(r["prepare"]["error"]["error_id"], error_id, "{r}");
    let p = h.attrs(&id, PREPARING);
    assert_eq!(p["prepareStatus"], "failed");
    assert_eq!(rows_of(h, &id), 0);
    let a = h.attrs(&id, MAILING);
    assert!(a.get("rows").is_none_or(Value::is_null), "{a:?}");
    let t = task_of(h, &id).unwrap();
    assert_eq!(t["subject"], format!("prepare_failed · {error_id}"));
    assert_eq!(t["role"], "massmail:author");
    assert_eq!(ends(h, &id, "assignees"), ["acct-author"]);
    let w = task::wanted(&h.get_as_system(&id).unwrap(), h.now()).unwrap();
    assert_eq!(
        (w.state.key(), w.state.role()),
        ("prepare_failed", "massmail:author")
    );
    // a further portion is refused
    assert_eq!(err_id(&step(h, &id).unwrap_err()), "massmail.not_preparing");
    p["prepareError"].as_str().unwrap().to_string()
}

// Each final error of the list: the error state, no row, the task to the author; the error names
// line numbers and columns, never a value of the list.
#[test]
fn final_errors_of_the_list_are_written_by_the_portion() {
    let h = Fake::new();
    let p = mailing_params();
    let none = |_: &Fake, _: &str| {};
    // over 16 MiB: not read
    let e = fails_with(
        &h,
        &p,
        &list_of(2),
        |h, id| {
            h.content_sizes
                .borrow_mut()
                .insert(id.into(), 16 * 1024 * 1024 + 1);
        },
        "massmail.list_too_large",
    );
    assert!(e.contains("16 MiB"), "{e}");
    // the kernel refuses to give it
    fails_with(
        &h,
        &p,
        &list_of(2),
        |h, id| {
            h.content_errors
                .borrow_mut()
                .insert(id.into(), kernel_error("module.content_too_large"));
        },
        "massmail.list_too_large",
    );
    // not readable: a line with more cells than columns
    let e = fails_with(
        &h,
        &p,
        &format!("{HEADER}\na@example.org;;A;B;;1;geheim-wert\n"),
        none,
        "massmail.bad_list",
    );
    assert!(e.contains("line 2") && !e.contains("geheim"), "{e}");
    // missing columns, named
    let e = fails_with(
        &h,
        &p,
        "to;vorname\nx@example.org;X\n",
        none,
        "massmail.missing_columns",
    );
    assert!(
        e.contains("cc") && e.contains("nachname") && !e.contains("x@example.org"),
        "{e}"
    );
    // unusable rows: numbers and columns only
    let mut csv = list_of(2);
    csv.push_str("geheim-adresse;;G;N;;1\n;;Leer;N;;1\n");
    let e = fails_with(&h, &p, &csv, none, "massmail.bad_rows");
    assert!(
        e.contains("line 4") && e.contains("`to`") && e.contains("line 5"),
        "{e}"
    );
    assert!(!e.contains("geheim") && !e.contains("Leer"), "{e}");
    // no row left
    fails_with(&h, &p, &format!("{HEADER}\n"), none, "massmail.no_rows");
    // 2001 rows
    fails_with(&h, &p, &list_of(2001), none, "massmail.too_many_rows");
    // not the content taken in
    fails_with(
        &h,
        &p,
        &list_of(2),
        |h, id| set_attr(h, id, MAILING, "listSha256", json!("0".repeat(64))),
        "massmail.changed",
    );
    // a content over the limit is not read
    let id = accepted(&h, &p, &list_of(2));
    h.content_sizes
        .borrow_mut()
        .insert(id.clone(), 17 * 1024 * 1024);
    let before = h.content_reads.borrow().get(&id).copied().unwrap_or(0);
    step(&h, &id).unwrap();
    assert_eq!(
        h.content_reads.borrow().get(&id).copied().unwrap_or(0),
        before
    );
    // a read that fails otherwise is passed on: the drone repeats
    let id = accepted(&h, &p, &list_of(2));
    h.content_errors
        .borrow_mut()
        .insert(id.clone(), kernel_error("module.timeout"));
    assert_eq!(err_id(&step(&h, &id).unwrap_err()), "module.timeout");
    assert!(h.attrs(&id, PREPARING).get("prepareStatus").is_none());
}

// failPrepare counts the tries, waits after a retry and puts the part into its error state with
// the third try or `failed`.
#[test]
fn fail_prepare_counts_and_gives_up() {
    let h = Fake::new();
    h.set_now(chrono::DateTime::parse_from_rfc3339(AT).unwrap().into());
    let id = accepted(&h, &mailing_params(), &list_of(3));
    let fail = |h: &Fake, p: Value| h.job(|h| fail_prepare(h, &p));
    // status first must be one of two, after the mailing and the part
    let e = fail(&h, json!({ "id": id, "status": "later" })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_params");
    let r = fail(&h, json!({ "id": id, "status": "retry", "errorId": "module.timeout", "description": "too slow" })).unwrap();
    assert_eq!(r["prepare"]["state"], "waiting", "{r}");
    assert!(r.get("more").is_none());
    let p = h.attrs(&id, PREPARING);
    assert_eq!(p["prepareTries"], 1);
    assert_eq!(p["prepareRetryAfter"], "2026-12-04T12:01:00Z");
    assert_eq!(p["prepareError"], "module.timeout: too slow");
    fail(
        &h,
        json!({ "id": id, "status": "retry", "errorId": "Not An Id!", "description": "x" }),
    )
    .unwrap();
    let p = h.attrs(&id, PREPARING);
    assert_eq!(p["prepareTries"], 2);
    assert_eq!(p["prepareRetryAfter"], "2026-12-04T12:02:00Z");
    assert_eq!(p["prepareError"], "massmail.unknown: x");
    assert!(task_of(&h, &id).is_none());
    // the third try
    fail(
        &h,
        json!({ "id": id, "status": "retry", "errorId": "module.timeout" }),
    )
    .unwrap();
    let p = h.attrs(&id, PREPARING);
    assert_eq!(
        (p["prepareTries"].as_u64(), p["prepareStatus"].as_str()),
        (Some(3), Some("failed"))
    );
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "prepare_failed · module.timeout"
    );
    // in the error state, and without the part
    let e = fail(&h, json!({ "id": id, "status": "retry" })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_preparing");
    assert_eq!(status("massmail.not_preparing"), 409);
    let other = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let e = fail(&h, json!({ "id": other, "status": "later" })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_preparing");
    // `failed` at once
    let id = accepted(&h, &mailing_params(), &list_of(3));
    fail(
        &h,
        json!({ "id": id, "status": "failed", "errorId": "lock.lost" }),
    )
    .unwrap();
    assert_eq!(h.attrs(&id, PREPARING)["prepareStatus"], "failed");
    assert_eq!(h.attrs(&id, PREPARING)["prepareTries"], 1);
    // prepare takes it up again
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    let p = h.attrs(&id, PREPARING);
    assert!(p.get("prepareStatus").is_none_or(Value::is_null), "{p:?}");
    assert!(p.get("prepareTries").is_none_or(Value::is_null), "{p:?}");
    assert!(task_of(&h, &id).is_none());
}

// The order of the checks: a mailing, the part, then the right.
#[test]
fn step_prepare_checks_mailing_and_part_before_the_right() {
    let h = Fake::new();
    let id = accepted(&h, &mailing_params(), &list_of(3));
    let plain = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    asset(
        &h,
        "a1",
        &id,
        "mailing",
        "x.png",
        "asset",
        b"x",
        "image/png",
        None,
    );
    h.deny("write@massmail:Preparing");
    h.deny("write@massmail:Mailing");
    as_account(&h, "acct-nobody", || {
        for (target, want) in [
            ("a1", "massmail.not_a_mailing"),
            ("nothing", "massmail.not_a_mailing"),
            (plain.as_str(), "massmail.not_preparing"),
            (id.as_str(), "rights.denied"),
        ] {
            let e = step(&h, target).unwrap_err();
            assert_eq!(err_id(&e), want, "{target}");
            let e = h
                .job(|h| fail_prepare(h, &json!({ "id": target, "status": "x" })))
                .unwrap_err();
            assert_eq!(err_id(&e), want, "{target}");
        }
    });
    assert_eq!(status("massmail.not_a_mailing"), 404);
    // either right lets the drone work
    h.denied
        .borrow_mut()
        .retain(|d| d != "write@massmail:Preparing");
    as_account(&h, "acct-drone", || step_all(&h, &id));
    // and once the part is gone it hears `not_preparing`
    h.denied
        .borrow_mut()
        .push("write@massmail:Preparing".into());
    as_account(&h, "acct-drone", || {
        assert_eq!(
            err_id(&step(&h, &id).unwrap_err()),
            "massmail.not_preparing"
        )
    });
}

// The filters of the drone over the states of the part.
#[test]
fn the_filters_of_the_drone_follow_the_part() {
    let h = Fake::new();
    h.set_now(chrono::DateTime::parse_from_rfc3339(AT).unwrap().into());
    let states = [
        ("p-new", json!({ "prepareSince": AT })),
        (
            "p-wait",
            json!({ "prepareSince": AT, "prepareTries": 1, "prepareRetryAfter": "2026-12-04T12:01:00Z" }),
        ),
        (
            "p-due",
            json!({ "prepareSince": AT, "prepareTries": 2, "prepareRetryAfter": "2026-12-04T11:59:00Z" }),
        ),
        (
            "p-failed",
            json!({ "prepareSince": AT, "prepareTries": 1, "prepareStatus": "failed" }),
        ),
        ("p-third", json!({ "prepareSince": AT, "prepareTries": 3 })),
    ];
    for (id, p) in &states {
        h.put(id, "r1", MAILING, json!({ "status": "draft" }));
        h.k.borrow_mut()
            .objects
            .get_mut(*id)
            .unwrap()
            .parts
            .insert(PREPARING.into(), p.as_object().unwrap().clone());
    }
    let found = |f: &str| -> Vec<String> {
        items(
            &h.query_as_system(PREPARING, &json!({ "where": f, "limit": 50 }))
                .unwrap(),
        )
        .0
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_string())
        .collect()
    };
    assert_eq!(
        found("@massmail:needsPrepare"),
        ["p-due", "p-new", "p-wait"]
    );
    assert_eq!(found("@massmail:readyToPrepare"), ["p-due", "p-new"]);
    assert_eq!(found("@massmail:preparing").len(), 5);
    // after the time of the retry
    h.set_now(
        chrono::DateTime::parse_from_rfc3339("2026-12-04T12:01:00+00:00")
            .unwrap()
            .into(),
    );
    assert_eq!(
        found("@massmail:readyToPrepare"),
        ["p-due", "p-new", "p-wait"]
    );
}

// A draft in `rendering` from before the preparation: taken up, worked through, never written as
// `rendering`.
#[test]
fn the_preparation_does_not_write_rendering() {
    let h = Fake::new();
    // checked in part, as a loop of 0.2.0 left it
    let id = with_list(&h, &mailing_params(), &list_of(30));
    check(&h, &id).unwrap();
    {
        let mut k = h.k.borrow_mut();
        let o = k.objects.get_mut(&id).unwrap();
        o.parts.remove(crate::task::PREPARING);
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("status".into(), json!("rendering"));
    }
    put_list(&h, &id, list_of(30).as_bytes(), "list.csv");
    let n = h.k.borrow().orders.len();
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    set_attr(&h, &id, MAILING, "status", json!("rendering"));
    h.job(|h| {
        fail_prepare(
            h,
            &json!({ "id": id, "status": "retry", "errorId": "module.timeout" }),
        )
    })
    .unwrap();
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    set_attr(&h, &id, MAILING, "status", json!("rendering"));
    let answers = step_all(&h, &id);
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["rendered"], 5);
    assert!(!orders_since(&h, n).contains("\"rendering\""));
    assert_eq!(h.attrs(&id, MAILING)["status"], "draft");
    let p = h.job(|h| progress(h, &json!({ "id": id }))).unwrap();
    assert_eq!(p["status"], "draft", "{p}");
    assert_eq!(p["prepare"]["state"], "none", "{p}");
}

// A checked draft from before the preparation, with failed rows and no `checkFailed`: the portion
// that finds it done counts them. An approved mailing without `failedRows` goes on.
#[test]
fn the_done_portion_counts_failed_rows_of_an_older_draft() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    check(&h, &id).unwrap();
    check(&h, &id).unwrap();
    let d = by_status(&h, "rendered")[0].clone();
    h.k.borrow_mut()
        .objects
        .get_mut(&d)
        .unwrap()
        .parts
        .get_mut(DELIVERY)
        .unwrap()
        .insert("status".into(), json!("renderFailed"));
    del_attr(&h, &id, MAILING, "checkFailed");
    put_list(&h, &id, list_of(30).as_bytes(), "list.csv");
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    let n = h.k.borrow().orders.len();
    let answers = step_all(&h, &id);
    assert_eq!(answers.len(), 1);
    assert!(!orders_since(&h, n).contains(DELIVERY));
    assert_eq!(h.attrs(&id, MAILING)["checkFailed"], 1);
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "rows_failed · 1/30");
    // approved without failedRows
    let id = approved_n(&h, 30);
    del_attr(&h, &id, MAILING, "failedRows");
    batch(&h, &id, json!({})).unwrap();
}

// prepare: a change sets the checked rows back in portions of 50; up to 25 rows are checked within
// the call; a checked, unchanged mailing writes no row; and its refusals.
#[test]
fn prepare_checks_again_after_a_change_and_small_lists_at_once() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = with_list(&h, &mailing_params(), &list_of(60));
    while check(&h, &id).unwrap()["left"] != 0 {}
    put_list(&h, &id, list_of(60).as_bytes(), "list.csv");
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Neu {{ vorname }}" } } }]))
    })
    .unwrap();
    // approve names prepare
    let e = h
        .job(|h| approve(h, &json!({ "id": id, "count": 60 })))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    assert!(e.contains("prepare"), "{e}");
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    // approve while it is prepared
    let e = h
        .job(|h| approve(h, &json!({ "id": id, "count": 60 })))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.loading");
    let answers = step_all(&h, &id);
    let reset: Vec<Value> = answers.iter().map(|r| r["reset"].clone()).collect();
    assert_eq!(&reset[..2], [json!(50), json!(10)]);
    let rendered: Vec<Value> = answers[2..].iter().map(|r| r["rendered"].clone()).collect();
    assert_eq!(rendered, [json!(25), json!(25), json!(10)]);
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 60);
    // checked and unchanged: the first portion ends without writing a row
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    let n = h.k.borrow().orders.len();
    assert_eq!(step_all(&h, &id).len(), 1);
    assert!(!orders_since(&h, n).contains(DELIVERY));
    // up to 25 rows: checked within the call, without the part
    let small = older(&h, &mailing_params(), &list_of(5));
    put_list(&h, &small, list_of(5).as_bytes(), "list.csv");
    let r = h.job(|h| prepare(h, &json!({ "id": small }))).unwrap();
    assert!(!has_preparing(&h, &small));
    assert_eq!(r["prepare"]["state"], "none", "{r}");
    assert_eq!(h.attrs(&small, MAILING)["checkedSeq"], 5);
    assert_eq!(
        by_status(&h, "rendered")
            .iter()
            .filter(|d| h.attrs(d, DELIVERY)["mailingId"] == json!(small))
            .count(),
        5
    );
    assert!(
        task_of(&h, &small).unwrap()["subject"]
            .as_str()
            .unwrap()
            .starts_with("approve")
    );
    // again: no row written
    let n = h.k.borrow().orders.len();
    h.job(|h| prepare(h, &json!({ "id": small }))).unwrap();
    assert!(!orders_since(&h, n).contains(DELIVERY));
    // a read that fails within the call leaves it to the drone
    set_attr(
        &h,
        &small,
        MAILING,
        "subject",
        json!("Anders {{ vorname }}"),
    );
    del_attr(&h, &small, MAILING, "renderedHash");
    h.system_get_errors
        .borrow_mut()
        .insert("lh1".into(), kernel_error("module.timeout"));
    h.job(|h| prepare(h, &json!({ "id": small }))).unwrap();
    assert!(has_preparing(&h, &small));
    h.system_get_errors.borrow_mut().clear();
    // the refusals
    let fresh = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let e = h.job(|h| prepare(h, &json!({ "id": fresh }))).unwrap_err();
    assert_eq!(err_id(&e), "massmail.no_rows");
    let done = approved_n(&h, 3);
    let e = h.job(|h| prepare(h, &json!({ "id": done }))).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_draft");
    h.deny("write@massmail:Mailing");
    let e = h.job(|h| prepare(h, &json!({ "id": small }))).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
}

// Cancelled, stalled, watched: the part goes with the draft, a preparation without a portion for an
// hour gives the author a task, `watch` passes over one at work.
#[test]
fn a_preparation_stalls_and_goes_with_a_cancelled_mailing() {
    let h = Fake::new();
    let t0: chrono::DateTime<chrono::Utc> =
        chrono::DateTime::parse_from_rfc3339(AT).unwrap().into();
    h.set_now(t0);
    // a task of the module gives way to the preparation
    let id = older(&h, &mailing_params(), &list_of(30));
    h.job(|h| task::sync_task(h, &id).map(|o| json!(o.as_str())))
        .unwrap();
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "check_needed");
    put_list(&h, &id, list_of(30).as_bytes(), "list.csv");
    h.job(|h| prepare(h, &json!({ "id": id }))).unwrap();
    assert!(task_of(&h, &id).is_none());
    // stalled after 60 minutes, not before
    h.set_now(t0 + chrono::Duration::minutes(59));
    watch_at(&h, "2026-12-04T12:59:00+00:00").unwrap();
    assert!(task_of(&h, &id).is_none());
    h.set_now(t0 + chrono::Duration::minutes(61));
    watch_at(&h, "2026-12-04T13:01:00+00:00").unwrap();
    let t = task_of(&h, &id).unwrap();
    assert_eq!(t["subject"], "prepare_stalled · 2026-12-04T12:00:00Z");
    assert_eq!(t["role"], "massmail:author");
    assert_eq!(ends(&h, &id, "assignees"), ["acct-author"]);
    // a portion takes it back
    step(&h, &id).unwrap();
    assert!(task_of(&h, &id).is_none());
    // a part with a portion within the hour: watch does not read it further
    h.set_now(t0 + chrono::Duration::minutes(100));
    let n = h.k.borrow().orders.len();
    let r = watch_at(&h, "2026-12-04T13:40:00+00:00").unwrap();
    assert_eq!(r["written"], 0, "{r}");
    assert_eq!(h.k.borrow().orders.len(), n);
    // stepPrepare at a cancelled mailing detaches the part
    set_attr(&h, &id, MAILING, "status", json!("cancelled"));
    let r = step(&h, &id).unwrap();
    assert_eq!(r["more"], false);
    assert!(!has_preparing(&h, &id));
    // watch does the same
    let other = accepted(&h, &mailing_params(), &list_of(3));
    set_attr(&h, &other, MAILING, "status", json!("cancelled"));
    watch_at(&h, "2026-12-04T14:40:00+00:00").unwrap();
    assert!(!has_preparing(&h, &other));
    // the first cancel says more while the part hangs, the further one takes it off
    let third = accepted(&h, &mailing_params(), &list_of(3));
    let r = h.job(|h| cancel(h, &json!({ "id": third }))).unwrap();
    assert_eq!(r["more"], true, "{r}");
    assert!(has_preparing(&h, &third));
    let r = h.job(|h| cancel(h, &json!({ "id": third }))).unwrap();
    assert_eq!(r["more"], false, "{r}");
    assert!(!has_preparing(&h, &third));
}

// Locks: the author writes between two portions; a portion that lost the race fails and works
// when repeated; while a portion holds the lock, writing and cancel are refused.
#[test]
fn the_author_writes_between_portions() {
    let h = Fake::new();
    mailing_hooks(&h);
    let id = accepted(&h, &mailing_params(), &list_of(100));
    step(&h, &id).unwrap();
    // the drone has read the mailing for its next portion when the author writes
    let stale = h.get_as_system(&id).unwrap();
    h.job(|h| {
        h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "name": "Anders" } } }]))
    })
    .unwrap();
    let e = h
        .job(|h| crate::prepare::portion(h, &id, &stale, h.now()))
        .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert_eq!(rows_of(&h, &id), 40);
    // repeated, it reads afresh and works
    step(&h, &id).unwrap();
    assert_eq!(rows_of(&h, &id), 80);
    // a portion holds the lock
    h.locked.borrow_mut().insert(id.clone());
    let e = h
        .job(|h| {
            h.order(&json!([{ "op": "update", "id": id, "types": { MAILING: { "name": "X" } } }]))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    let e = h.job(|h| cancel(h, &json!({ "id": id }))).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    h.locked.borrow_mut().clear();
    step_all(&h, &id);
    assert_eq!(h.attrs(&id, MAILING)["name"], "Anders");
}

// Taking a list in.

/// The answer of `loadRecipients` has the same fields whichever way it went.
fn answer_keys(r: &Value) -> Vec<String> {
    let mut k: Vec<String> = r
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| *k != "task")
        .cloned()
        .collect();
    k.sort();
    k
}

// A content over 256 KiB is not read in the call: the part is attached and the answer is
// `{mailing, prepare}`; without upload, `massmail.bad_params`. The content is taken first, then
// size and SHA-256 come from the object view; `listSha256` is the kernel's value.
#[test]
fn a_large_list_is_taken_in_without_reading_it() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let e = load_recipients(&h, &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_params");
    assert!(
        e.contains("\"param\":\"upload\"") && e.contains("prepare"),
        "{e}"
    );
    h.content_sizes
        .borrow_mut()
        .insert(id.clone(), crate::prepare::SHORT_LIST + 1);
    let before = h.k.borrow().orders.len();
    let up = h.upload(list_of(3).as_bytes());
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    assert_eq!(answer_keys(&r), ["mailing", "prepare"], "{r}");
    assert_eq!(r["prepare"]["state"], "working");
    assert!(
        h.content_reads.borrow().get(&id).is_none(),
        "the list was read"
    );
    assert!(has_preparing(&h, &id));
    assert!(deliveries(&h).is_empty());
    // first the content (by the caller), then the carrier's write
    {
        let k = h.k.borrow();
        let o = &k.orders[before..];
        assert!(!o[0].0 && o[0].1.to_string().contains("\"content\""));
        assert!(o[1].0);
    }
    let view = h.view(&id).unwrap();
    assert_eq!(
        h.attrs(&id, MAILING)["listSha256"],
        view["content"]["sha256"]
    );
    // over 16 MiB: taken in all the same, the first portion ends in list_too_large unread
    let big = new_mailing(&h, &mailing_params());
    h.content_sizes
        .borrow_mut()
        .insert(big.clone(), (16 << 20) + 1);
    let up = h.upload(list_of(3).as_bytes());
    h.job(|h| load_recipients(h, &json!({ "id": big, "upload": up })))
        .unwrap();
    let r = step(&h, &big).unwrap();
    assert_eq!(r["prepare"]["error"]["error_id"], "massmail.list_too_large");
    assert!(h.content_reads.borrow().get(&big).is_none());
}

// The short way: up to 25 rows are loaded and checked within the call, without the part, with the
// task to approve; 26 rows are only taken in. The answer has the same fields both times.
#[test]
fn a_small_list_is_loaded_and_checked_within_the_call() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(list_of(25).as_bytes());
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    let a = h.attrs(&id, MAILING);
    assert_eq!(
        (
            a["rows"].as_u64(),
            a["loaded"].as_u64(),
            a["checkedSeq"].as_u64(),
            a["checkFailed"].as_u64()
        ),
        (Some(25), Some(25), Some(25), Some(0))
    );
    assert!(a["renderedHash"].is_string());
    assert!(!has_preparing(&h, &id));
    assert_eq!(r["prepare"]["state"], "none", "{r}");
    assert_eq!(task_of(&h, &id).unwrap()["subject"], "approve · 25");
    // the fingerprint is the one a check by hand would find: approve takes it
    h.job(|h| approve(h, &json!({ "id": id, "count": 25, "autoSend": false })))
        .unwrap();
    // 26 rows: taken in only
    let id26 = new_mailing(&h, &mailing_params());
    let up = h.upload(list_of(26).as_bytes());
    let r26 = h
        .job(|h| load_recipients(h, &json!({ "id": id26, "upload": up })))
        .unwrap();
    assert!(has_preparing(&h, &id26));
    assert!(h.attrs(&id26, MAILING).get("rows").is_none());
    assert_eq!(r26["prepare"]["state"], "working");
    assert_eq!(answer_keys(&r), answer_keys(&r26));
}

// The short way with a list that has errors: the part in its error state, no row. A read that
// fails at an asset, or the time budget: only taken in, nothing of the short way written, the call
// works.
#[test]
fn the_short_way_records_list_errors_and_leaves_the_rest_to_the_portions() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(format!("{HEADER}\nnot an address;;A;B;;1\n").as_bytes());
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    assert_eq!(r["prepare"]["state"], "failed", "{r}");
    assert_eq!(r["prepare"]["error"]["error_id"], "massmail.bad_rows");
    assert!(deliveries(&h).is_empty());
    assert_eq!(
        task_of(&h, &id).unwrap()["subject"],
        "prepare_failed · massmail.bad_rows"
    );
    // an asset of the letterhead that cannot be read
    let id = new_mailing(&h, &mailing_params());
    h.content_errors
        .borrow_mut()
        .insert("as1".into(), kernel_error("rights.denied"));
    let up = h.upload(list_of(3).as_bytes());
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    h.content_errors.borrow_mut().clear();
    assert_eq!(r["prepare"]["state"], "working", "{r}");
    assert!(has_preparing(&h, &id));
    let a = h.attrs(&id, MAILING);
    assert!(a.get("rows").is_none() && a.get("renderedHash").is_none());
    assert!(deliveries(&h).is_empty());
    // more than 2 s: one second per reading of the clock
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(list_of(3).as_bytes());
    h.set_tick(chrono::Duration::seconds(1));
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    h.set_tick(chrono::Duration::zero());
    assert_eq!(r["prepare"]["state"], "working", "{r}");
    assert!(h.attrs(&id, MAILING).get("rows").is_none());
    assert!(deliveries(&h).is_empty());
}

// A new list after the error state works; with rows created it is `massmail.already_loaded`;
// `listOptions` carries the file name and media type; `listSha256` is the kernel's value.
#[test]
fn a_new_list_replaces_one_in_its_error_state() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(b"to;vorname\nanna@example.org;Anna\n");
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(h.attrs(&id, PREPARING)["prepareStatus"], "failed");
    let csv = list_of(3);
    let up = h.upload(csv.as_bytes());
    let r = h
        .job(|h| {
            load_recipients(
                h,
                &json!({ "id": id, "upload": up, "filename": "liste.txt", "mediaType": "text/csv" }),
            )
        })
        .unwrap();
    assert_eq!(r["prepare"]["state"], "none", "{r}");
    assert!(!has_preparing(&h, &id));
    assert!(
        task_of(&h, &id).unwrap()["subject"]
            .as_str()
            .unwrap()
            .starts_with("approve")
    );
    let a = h.attrs(&id, MAILING);
    let opts: Value = serde_json::from_str(a["listOptions"].as_str().unwrap()).unwrap();
    assert_eq!(
        (&opts["filename"], &opts["mediaType"], &opts["format"]),
        (&json!("liste.txt"), &json!("text/csv"), &json!("csv"))
    );
    assert_eq!(a["listSha256"], h.view(&id).unwrap()["content"]["sha256"]);
    assert_eq!(a["listSha256"], json!(sha256_hex(csv.as_bytes())));
    let up = h.upload(csv.as_bytes());
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
    // taken in without the short way and its rows created by a portion: refused as well
    let id = accepted(&h, &mailing_params(), &list_of(60));
    step(&h, &id).unwrap();
    let up = h.upload(csv.as_bytes());
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
    // a draft of 0.2.0 loaded in one call (no `loaded`) counts as loaded
    let id = older(&h, &mailing_params(), &list_of(3));
    {
        let mut k = h.k.borrow_mut();
        k.objects
            .get_mut(&id)
            .unwrap()
            .parts
            .get_mut(MAILING)
            .unwrap()
            .remove("loaded");
    }
    let up = h.upload(csv.as_bytes());
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
}

// renderBatch is gone: `massmail.unknown_operation` with the way instead, nothing written; no
// write of the module sets the status `rendering` any more.
#[test]
fn render_batch_is_gone_and_nothing_writes_rendering() {
    let h = Fake::new();
    let id = loaded(&h);
    let before = h.k.borrow().orders.len();
    let e = render_batch(&h, &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.unknown_operation");
    let v: Value = serde_json::from_str(&e).unwrap();
    assert_eq!(v["status"], 400);
    let hint = v["hint"].as_str().unwrap();
    assert!(
        hint.contains("prepare") && hint.contains("stepPrepare"),
        "{hint}"
    );
    assert_eq!(h.k.borrow().orders.len(), before);
    // the whole way, from taking in to the hand-over and a stop: no write names `rendering`
    let id = approved_n(&h, 60);
    batch(&h, &id, json!({})).unwrap();
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    let small = approved_n(&h, 3);
    set_attr(&h, &small, MAILING, "subject", json!("Neu {{ vorname }}"));
    let all: String =
        h.k.borrow()
            .orders
            .iter()
            .map(|(_, o)| o.to_string())
            .collect();
    assert!(!all.contains("\"rendering\""));
    // and no code of the module writes it: the only places that name it read it
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    for f in [
        "mailing.rs",
        "prepare.rs",
        "dispatch.rs",
        "task.rs",
        "watch.rs",
        "entry.rs",
    ] {
        let text = std::fs::read_to_string(format!("{src}/{f}")).unwrap();
        for (i, l) in text.lines().enumerate() {
            if l.contains("\"rendering\"") {
                assert!(
                    !l.contains(": \"rendering\"") && !l.contains("json!(\"rendering\")"),
                    "{f}:{}: {l}",
                    i + 1
                );
            }
        }
    }
}
