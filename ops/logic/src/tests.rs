//! The operations against the fake kernel of `crate::fake`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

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
