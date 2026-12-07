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

/// A mailing created with `params` and the list `csv` loaded completely (as many calls of
/// `loadRecipients` as it takes).
fn with_list(h: &Fake, params: &Value, csv: &str) -> String {
    let id = create_mailing(h, params).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(csv.as_bytes());
    let mut r = load_recipients(h, &json!({ "id": id, "upload": up })).unwrap();
    while r["left"].as_u64().unwrap() > 0 {
        r = load_recipients(h, &json!({ "id": id })).unwrap();
    }
    id
}

/// A list of `n` recipients.
fn list_of(n: usize) -> String {
    let mut s = format!("{HEADER}\n");
    for i in 0..n {
        s.push_str(&format!("r{i}@example.org;;R{i};N;;1\n"));
    }
    s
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

#[test]
fn load_stores_one_row_per_recipient() {
    let h = Fake::new();
    let id = loaded(&h);
    let ds = deliveries(&h);
    assert_eq!(ds.len(), 2);
    let a = h.attrs(&ds[1], DELIVERY);
    assert_eq!(a["status"], "pending");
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
    for bad in ["not an address", "Ann <a@b@example.org>", "a b@example.org"] {
        let up = h.upload(format!("{HEADER}\n{bad};;A;B;;1\n").as_bytes());
        assert_eq!(
            err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
            "massmail.bad_rows",
            "{bad}"
        );
    }
    let up = h.upload(format!("{HEADER}\n").as_bytes());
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
fn load_takes_named_addresses_and_several_per_cell() {
    let h = Fake::new();
    let id = with_list(
        &h,
        &mailing_params(),
        &format!("{HEADER}\nAnn <ann@example.org>;\"c1@example.org, c2@example.org\";A;B;;1\n"),
    );
    render_batch(&h, &json!({ "id": id })).unwrap();
    let p = preview(&h, &json!({ "id": id })).unwrap();
    assert_eq!(p["to"], json!(["ann@example.org"]));
    assert_eq!(p["cc"], json!(["c1@example.org", "c2@example.org"]));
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
    let up = h.upload(
        format!("{HEADER};senden\na@example.org;;A;B;;1;ja\nb@example.org;;B;C;;1;nein\n")
            .as_bytes(),
    );
    let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(
        (r["rows"].as_u64(), r["skipped"].as_u64()),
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

// 2000 rows in portions of 40; the first call writes 40 rows and the mailing twice.
#[test]
fn load_in_portions_of_40() {
    let h = Fake::new();
    let id = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let v0 = h.view(&id).unwrap()["_version"].as_i64().unwrap();
    let up = h.upload(list_of(2000).as_bytes());
    let before = h.k.borrow().orders.len();
    let r = h
        .job(|h| load_recipients(h, &json!({ "id": id, "upload": up })))
        .unwrap();
    assert_eq!(
        (r["rows"].as_u64(), r["loaded"].as_u64(), r["left"].as_u64()),
        (Some(2000), Some(40), Some(1960)),
        "{r}"
    );
    assert!(r["fields"].as_array().is_some_and(|f| !f.is_empty()), "{r}");
    // 40 rows and the mailing; the mailing twice: the content by the caller at the version read,
    // then the attributes by the carrier at the version the content gave it
    assert_eq!(*h.last_writes.borrow(), 41);
    {
        let k = h.k.borrow();
        let orders = &k.orders[before..];
        assert_eq!(orders.len(), 2);
        let (sys, content) = &orders[0];
        assert!(!*sys && content["ops"][0]["op"] == "content", "{content}");
        assert_eq!(content["expectVersions"][&id], json!(v0));
        let (sys, rows) = &orders[1];
        assert!(*sys);
        assert_eq!(rows["expectVersions"][&id], json!(v0 + 1));
        let creates = rows["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["op"] == "create")
            .count();
        assert_eq!(creates, 40);
    }
    assert_eq!(h.view(&id).unwrap()["_version"], json!(v0 + 2));
    let m = h.attrs(&id, MAILING);
    assert_eq!(
        (m["rows"].as_u64(), m["loaded"].as_u64()),
        (Some(2000), Some(40))
    );
    let opts: Value = serde_json::from_str(m["listOptions"].as_str().unwrap()).unwrap();
    assert_eq!(opts["format"], "csv");
    assert_eq!(opts["toColumns"], json!(["to"]));
    assert_eq!(opts["ccColumns"], json!(["cc"]));
    // the rest, 40 per call, until left is 0
    let mut calls = 1;
    let mut left = 1960;
    while left > 0 {
        let r = h.job(|h| load_recipients(h, &json!({ "id": id }))).unwrap();
        assert!(*h.last_writes.borrow() <= 41);
        let l = r["left"].as_u64().unwrap();
        assert_eq!(l, left - 40.min(left), "{r}");
        left = l;
        calls += 1;
    }
    assert_eq!(calls, 50);
    let rows = rows_by_seq(&h, &id);
    assert_eq!(rows.len(), 2000);
    assert!(rows.iter().enumerate().all(|(i, r)| r.0 == i as u64 + 1));
    let mut lines: Vec<u64> = rows.iter().map(|r| r.1).collect();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), 2000, "no row twice");
    assert_eq!(h.attrs(&id, MAILING)["loaded"], 2000);
    // a further call writes nothing; a second list is refused
    let r = h.job(|h| load_recipients(h, &json!({ "id": id }))).unwrap();
    assert_eq!((r["left"].as_u64(), *h.last_writes.borrow()), (Some(0), 0));
    let up = h.upload(list_of(3).as_bytes());
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap_err()),
        "massmail.already_loaded"
    );
}

// While the list is loaded, the mailing cannot be checked, and a changed list is refused.
#[test]
fn a_list_being_loaded_is_not_checked_and_must_not_change() {
    let h = Fake::new();
    let id = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    let up = h.upload(list_of(100).as_bytes());
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(
        err_id(&render_batch(&h, &json!({ "id": id })).unwrap_err()),
        "massmail.loading"
    );
    // without upload before any list: the upload is missing
    let other = create_mailing(&h, &mailing_params()).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": other })).unwrap_err()),
        "massmail.bad_params"
    );
    // the content of the mailing replaced in between
    h.k.borrow_mut().objects.get_mut(&id).unwrap().content =
        Some((list_of(101).into_bytes(), "text/csv".into()));
    let n = deliveries(&h).len();
    assert_eq!(
        err_id(&load_recipients(&h, &json!({ "id": id })).unwrap_err()),
        "massmail.changed"
    );
    assert_eq!(deliveries(&h).len(), n);
}

// Rows naming the same file follow each other; the following calls read
// the list with the options of the first call, and the hook keeps those columns while loading.
#[test]
fn seq_puts_rows_with_the_same_file_together() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["attachmentColumn"] = json!("datei");
    p["skipColumn"] = json!("senden");
    let id = create_mailing(&h, &p).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string();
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
    let r = load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    assert_eq!(
        (r["rows"].as_u64(), r["skipped"].as_u64()),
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
    // changed past the hook anyway: the following calls keep the options of the first
    set_attr(&h, &id, MAILING, "attachmentColumn", json!("nachname"));
    set_attr(&h, &id, MAILING, "skipColumn", json!("vorname"));
    let mut left = r["left"].as_u64().unwrap();
    while left > 0 {
        left = load_recipients(&h, &json!({ "id": id })).unwrap()["left"]
            .as_u64()
            .unwrap();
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
fn render_batch_checks_in_portions_and_stores_no_message() {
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
        assert_eq!(a["partsHash"].as_str().unwrap().len(), 64);
        assert!(a["bytes"].as_u64().unwrap() > 0);
        assert!(a.get("file").is_none() && a.get("rcpt").is_none());
        // no message, no upload
        assert!(h.k.borrow().objects[&d].content.is_none());
    }
    assert!(!h.k.borrow().orders.iter().any(|(_, o)| o.to_string().contains("\"content\"") && o.to_string().contains(DELIVERY)));
    // nothing pending: a further batch checks nothing
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["rendered"], 0);
}

#[test]
fn render_batch_takes_at_most_25() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    for bad in [json!(26), json!(0), json!("5")] {
        assert_eq!(
            err_id(&render_batch(&h, &json!({ "id": id, "limit": bad })).unwrap_err()),
            "massmail.bad_params",
            "{bad}"
        );
    }
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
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
fn render_batch_fails_rows_mail_would_refuse() {
    // too large
    let h = Fake::new();
    let mut p = mailing_params();
    p["maxMailSizeKb"] = json!(1);
    with_list(&h, &p, &list_of(1));
    let id = h.of_type(MAILING)[0].clone();
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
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
    render_batch(&h, &json!({ "id": id })).unwrap();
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
    render_batch(&h, &json!({ "id": id })).unwrap();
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

    // a key that cannot stand in the SES tags (here: a control character) fails its row
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(1));
    let d = deliveries(&h)[0].clone();
    let o = h.k.borrow_mut().objects.remove(&d).unwrap();
    h.k.borrow_mut().objects.insert("bad\nkey".into(), o);
    render_batch(&h, &json!({ "id": id })).unwrap();
    let a = h.attrs("bad\nkey", DELIVERY);
    assert_eq!(a["status"], "renderFailed");
    assert!(
        a["renderError"].as_str().unwrap().contains("SES tag"),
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
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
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
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    render_batch(&h, &json!({ "id": id })).unwrap();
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
    load_recipients(&h, &json!({ "id": id, "upload": up })).unwrap();
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["rendered"], 5);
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
        render_batch(&h, &json!({ "id": id })).unwrap();
    }
    assert_eq!(by_status(&h, "rendered").len(), 60);
    let old = h.attrs(&id, MAILING)["renderedHash"].clone();
    set_attr(&h, &id, MAILING, "subject", json!("Neu für {{ vorname }}"));
    let r = h.job(|h| render_batch(h, &json!({ "id": id }))).unwrap();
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
    // nothing checked yet, the fingerprint stays the old one
    assert_eq!(h.attrs(&id, MAILING)["renderedHash"], old);
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    // left counts the rows still to check, so a loop until left is 0 goes on
    assert_eq!(
        (r["reset"].as_u64(), r["left"].as_u64()),
        (Some(10), Some(60)),
        "{r}"
    );
    // now it checks again
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(25), Some(35)),
        "{r}"
    );
    assert_ne!(h.attrs(&id, MAILING)["renderedHash"], old);
}

// renderBatch reads only the rows it checks (after checkedSeq), as the carrier; progress reads only
// the rows that failed.
#[test]
fn render_batch_reads_only_the_next_rows() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(120));
    // the caller cannot read the rows: the module reads them as the carrier
    for d in deliveries(&h) {
        h.hidden.borrow_mut().insert(d);
    }
    let before = h.reads_of(DELIVERY);
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(25), Some(95))
    );
    assert_eq!(h.reads_of(DELIVERY) - before, 25);
    assert_eq!(h.attrs(&id, MAILING)["checkedSeq"], 25);
    let before = h.reads_of(DELIVERY);
    let r = render_batch(&h, &json!({ "id": id, "limit": 10 })).unwrap();
    assert_eq!(r["left"], 85);
    assert_eq!(h.reads_of(DELIVERY) - before, 10);
    // the rows checked are the ones in seq order
    let mut checked: Vec<u64> = by_status(&h, "rendered")
        .iter()
        .map(|d| h.attrs(d, DELIVERY)["seq"].as_u64().unwrap())
        .collect();
    checked.sort();
    assert_eq!(checked, (1..=35).collect::<Vec<u64>>());
    let before = h.reads_of(DELIVERY);
    let p = progress(&h, &json!({ "id": id })).unwrap();
    assert_eq!(h.reads_of(DELIVERY), before);
    assert_eq!(
        p["deliveries"],
        json!({ "pending": 85, "rendered": 35, "renderFailed": 0, "failed": 0 })
    );
    assert_eq!(
        (p["loaded"].as_u64(), p["checked"].as_u64()),
        (Some(120), Some(35))
    );
}

// A row missing past the hook is noticed where renderBatch reads it.
#[test]
fn a_missing_row_stops_render_batch() {
    let h = Fake::new();
    let id = with_list(&h, &mailing_params(), &list_of(30));
    let gone = deliveries(&h)
        .into_iter()
        .find(|d| h.attrs(d, DELIVERY)["seq"] == 7)
        .unwrap();
    h.k.borrow_mut().objects.remove(&gone);
    let e = render_batch(&h, &json!({ "id": id })).unwrap_err();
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
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["rendered"].as_u64(), r["left"].as_u64()),
        (Some(2), Some(8)),
        "{r}"
    );
    // the budget used up at once: exactly one row, and left goes down
    h.set_tick(chrono::Duration::seconds(5));
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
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
    h.job(|h| render_batch(h, &json!({ "id": id }))).unwrap();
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
    render_batch(h, &json!({ "id": id })).unwrap();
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
    let id = loaded(&h);
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.render_failed_rows"
    );
    render_batch(&h, &json!({ "id": id })).unwrap();
    // a change after checking: the subject
    set_attr(&h, &id, MAILING, "subject", json!("Neu"));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    // checking again: first the reset, then the check
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(
        (r["restarted"].as_bool(), r["reset"].as_u64()),
        (Some(true), Some(2)),
        "{r}"
    );
    let r = render_batch(&h, &json!({ "id": id })).unwrap();
    assert_eq!(r["rendered"], 2, "{r}");
    // a changed asset of the letterhead counts as well
    h.k.borrow_mut().objects.get_mut("as1").unwrap().content =
        Some((b"p { color: red }".to_vec(), "text/css".into()));
    assert_eq!(
        err_id(&approve(&h, &json!({ "id": id, "count": 2 })).unwrap_err()),
        "massmail.changed"
    );
    render_batch(&h, &json!({ "id": id })).unwrap();
    render_batch(&h, &json!({ "id": id })).unwrap();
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
    render_batch(&h, &json!({ "id": id })).unwrap();
    render_batch(&h, &json!({ "id": id })).unwrap();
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
        render_batch(&h, &json!({ "id": id })).unwrap();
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
    while render_batch(&h, &json!({ "id": id })).unwrap()["left"] != 0 {}
    assert_eq!(by_status(&h, "rendered").len(), 45);
    // a change resets the rows: the carrier writes them again
    set_attr(&h, &id, MAILING, "subject", json!("Neu für {{ vorname }}"));
    while render_batch(&h, &json!({ "id": id })).unwrap()["left"] != 0 {}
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
    // again: nothing more to write
    h.job(|h| cancel(h, &json!({ "id": id }))).unwrap();
    assert_eq!(*h.last_writes.borrow(), 0);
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
    let profiles = module.matches("{ name: \"").count()
        - module.matches("{ name: \"system\"").count()
        - module.matches("op: ").count();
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
    // from step 3: the hook checkRow on create, update and delete of a row, run as a hook only
    for on in ["create", "update", "delete"] {
        let line = format!(
            "{{ type: \"massmail:Delivery\", on: \"{on}\", phase: \"before\", op: \"checkRow\" }}"
        );
        assert!(module.contains(&line), "no hook {line}");
    }
    assert!(module.contains("{ name: \"checkRow\", impersonates: [\"system\"], hookOnly: true }"));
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
