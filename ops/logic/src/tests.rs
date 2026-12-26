//! The operations and hooks against the fake kernel of `crate::fake`.

use serde_json::{Map, Value, json};

use crate::fake::*;
use crate::state::State;
use crate::watch::MAX_PROBES;
use crate::*;

fn err_id(e: &str) -> String {
    serde_json::from_str::<Value>(e).unwrap()["error_id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn err_params(e: &str) -> Value {
    serde_json::from_str::<Value>(e).unwrap()["params"].clone()
}

fn mailing_params() -> Value {
    json!({
        "name": "Annual meeting", "mailbox": "mb1", "letterhead": "lh1", "fromName": "Example Club",
        "subject": "Invitation for {{ vorname }}", "body": String::from_utf8(ex("message.md")).unwrap(),
        "toColumns": ["to"], "ccColumns": ["cc"], "sesConfigurationSet": "massmail",
    })
}

const HEADER: &str = "to;cc;vorname;nachname;funktion;datum";

/// A list of `n` recipients.
fn list_of(n: usize) -> String {
    let mut s = format!("{HEADER}\n");
    for i in 0..n {
        s.push_str(&format!("r{i:04}@example.org;;R{i};N;;1\n"));
    }
    s
}

fn new_mailing(h: &Fake, params: &Value) -> String {
    h.as_("acct-author");
    h.run("createMailing", params).unwrap()["mailing"]
        .as_str()
        .unwrap()
        .to_string()
}

fn accept(h: &Fake, id: &str, csv: &str) -> Result<Value, String> {
    h.as_("acct-author");
    let up = h.upload(csv.as_bytes());
    h.run(
        "acceptList",
        &json!({ "id": id, "upload": up, "filename": "list.csv" }),
    )
}

/// The preparation worked through by the drone.
fn prepare_all(h: &Fake, id: &str) -> Vec<Value> {
    h.as_("acct-drone");
    let mut answers = Vec::new();
    loop {
        let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
        let more = r["more"] == json!(true);
        answers.push(r);
        if !more {
            break;
        }
    }
    h.as_("acct-author");
    answers
}

fn state_of(h: &Fake, id: &str) -> String {
    h.as_("acct-author");
    h.run("progress", &json!({ "id": id })).unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A prepared mailing of `params` with the list `csv`.
fn prepared(h: &Fake, params: &Value, csv: &str) -> String {
    let id = new_mailing(h, params);
    accept(h, &id, csv).unwrap();
    prepare_all(h, &id);
    id
}

fn recipients_of(h: &Fake, id: &str) -> Vec<String> {
    h.of_type(RECIPIENT)
        .into_iter()
        .filter(|m| h.attrs(m, RECIPIENT)["mailingId"] == json!(id))
        .collect()
}

fn task_of(h: &Fake, id: &str) -> Option<(String, String)> {
    let a = h.attrs(id, task::TASK);
    if a.is_empty() {
        return None;
    }
    Some((
        a["subject"]
            .as_str()
            .unwrap()
            .split(" · ")
            .next()
            .unwrap()
            .to_string(),
        a["role"].as_str().unwrap().to_string(),
    ))
}

fn approve(h: &Fake, id: &str, count: u64) -> Result<Value, String> {
    h.as_("acct-approver");
    let fingerprint = h.attrs(id, PREPARED).get("fingerprint").cloned();
    let r = h.run(
        "approve",
        &json!({ "id": id, "count": count, "fingerprint": fingerprint }),
    );
    h.as_("acct-author");
    r
}

fn hand_over_all(h: &Fake, id: &str) {
    h.as_("acct-drone");
    while h.run("stepHandOver", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    h.as_("acct-author");
}

// ---------- preparing ----------

#[test]
fn a_list_is_prepared_in_portions_one_mail_per_row() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let r = accept(&h, &id, &list_of(60)).unwrap();
    assert_eq!(r["prepared"], json!(false));
    assert_eq!(state_of(&h, &id), "preparing");
    assert_eq!(task_of(&h, &id), None);
    let answers = prepare_all(&h, &id);
    assert_eq!(answers.len(), 3);
    assert!(answers.iter().all(|a| a["tx"] == json!("")));
    assert_eq!(answers[0]["progress"], json!({ "done": 25, "total": 60 }));
    assert_eq!(recipients_of(&h, &id).len(), 60);
    assert_eq!(h.of_type(CAMPAIGN).len(), 1);
    assert!(!h.carries(&id, PREPARING));
    let p = h.attrs(&id, PREPARED);
    assert_eq!(p["total"], 60);
    assert_eq!(p["errorRows"], 0);
    assert_eq!(state_of(&h, &id), "checked");
    assert_eq!(
        task_of(&h, &id),
        Some(("approve".into(), task::ROLE_APPROVER.into()))
    );
    // the progress object follows the work
    let pr = h.of_type(PROGRESS);
    assert_eq!(pr.len(), 1);
    assert_eq!(h.attrs(&pr[0], PROGRESS)["done"], 60);
}

#[test]
fn a_short_list_is_prepared_within_accept() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    let r = accept(&h, &id, &csv).unwrap();
    assert_eq!(r["prepared"], json!(true));
    assert_eq!(r["state"], json!("checked"));
    assert_eq!(recipients_of(&h, &id).len(), 2);
}

#[test]
fn a_failed_portion_writes_nothing_and_is_repeated() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    // the second portion fails at its third mail
    h.answer("mail:compose", Ok(json!({ "mail": null })));
    let e = h.run("stepPrepare", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_answer");
    assert_eq!(h.attrs(&id, PREPARING)["done"], 25);
    assert_eq!(recipients_of(&h, &id).len(), 25);
    let r = h
        .run(
            "failPrepare",
            &json!({ "id": id, "kind": "retry", "error": e }),
        )
        .unwrap();
    assert_eq!(r["rolledBack"], json!(false));
    assert_eq!(task_of(&h, &id), None);
    prepare_all(&h, &id);
    assert_eq!(recipients_of(&h, &id).len(), 60);
    let mut lines: Vec<u64> = recipients_of(&h, &id)
        .iter()
        .map(|m| h.attrs(m, RECIPIENT)["line"].as_u64().unwrap())
        .collect();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), 60);
}

#[test]
fn the_author_stops_a_preparation_and_the_mails_go() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    h.as_("acct-author");
    h.client_order(json!([{ "op": "detach", "id": id, "type": PREPARING }]))
        .unwrap();
    assert!(h.carries(&id, DISCARDING));
    assert_eq!(state_of(&h, &id), "discarding");
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(recipients_of(&h, &id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
    assert_eq!(task_of(&h, &id), None);
}

#[test]
fn an_error_of_the_list_is_a_task_for_the_author() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let csv = "to;vorname\na@example.org;A\n".to_string();
    let mut long = csv.clone();
    for i in 0..30 {
        long.push_str(&format!("x{i}@example.org;X\n"));
    }
    accept(&h, &id, &long).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], json!(false));
    assert!(
        r["listError"]
            .as_str()
            .unwrap()
            .starts_with("massmail.missing_columns")
    );
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "prepare_failed");
    assert_eq!(
        task_of(&h, &id),
        Some(("fix_list".into(), task::ROLE_AUTHOR.into()))
    );
    assert_eq!(
        h.view(&id).unwrap()["references"]["assignees"],
        json!(["acct-author"])
    );
    // another list mends it
    accept(&h, &id, &list_of(30)).unwrap();
    assert_eq!(state_of(&h, &id), "preparing");
    assert_eq!(task_of(&h, &id), None);
    assert_eq!(h.of_type(LIST).len(), 1, "the old list is deleted");
}

#[test]
fn a_list_too_large_is_split() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(mailing::MAX_ROWS + 1)).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert!(
        r["listError"]
            .as_str()
            .unwrap()
            .starts_with("massmail.list_too_large")
    );
    assert_eq!(state_of(&h, &id), "prepare_failed");
}

#[test]
fn one_mail_per_line_is_checked_at_the_end_of_an_order() {
    let h = Fake::new();
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    let id = prepared(&h, &mailing_params(), &csv);
    h.put("mx", MAIL_ROOM, MAIL, json!({ "title": "x" }));
    let r = h.job(|| {
        h.order_as_system(&json!([{ "op": "attach", "id": "mx", "type": RECIPIENT,
            "values": { "mailingId": id, "line": 2 } }]))
    });
    assert_eq!(err_id(&r.unwrap_err()), "massmail.duplicate_line");
    // a row without a mail for a line that has a mail is refused as well
    let r = h.job(|| {
        h.order_as_system(&json!([
            { "op": "create", "ref": "r", "room": MODULE_ROOM, "types": { ROW: { "mailingId": id, "line": 3, "skipped": "x" } } },
            { "op": "link", "reference": LINK_ROW, "from": "r", "to": id },
        ]))
    });
    assert_eq!(err_id(&r.unwrap_err()), "massmail.duplicate_line");
    // and a row for a line beyond the list breaks the count
    let r = h.job(|| {
        h.order_as_system(&json!([
            { "op": "create", "ref": "r", "room": MODULE_ROOM, "types": { ROW: { "mailingId": id, "line": 9, "skipped": "x" } } },
            { "op": "link", "reference": LINK_ROW, "from": "r", "to": id },
        ]))
    });
    let e = r.unwrap_err();
    assert_eq!(err_id(&e), "massmail.mails_mismatch");
    assert_eq!(err_params(&e)["rows"], json!(1));
}

#[test]
fn the_drone_reads_no_mailing_but_works_through_the_carrier() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(30)).unwrap();
    // the drone may write the work type only, not the mailing
    h.deny("acct-drone", &format!("write@{MAILING}"));
    h.deny("acct-drone", &format!("create@{}", task::TASK));
    prepare_all(&h, &id);
    assert_eq!(
        task_of(&h, &id),
        Some(("approve".into(), task::ROLE_APPROVER.into()))
    );
    // someone who may not write the work type gets nothing
    h.deny("acct-other", &format!("write@{PREPARING}"));
    h.deny("acct-other", &format!("write@{MAILING}"));
    h.as_("acct-other");
    let e = h.run("stepPrepare", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_preparing");
}

// ---------- the mail of a row ----------

#[test]
fn every_row_becomes_a_finished_mail_at_mail() {
    let h = Fake::new();
    let csv = "to;cc;vorname;nachname;funktion;datum;iban\nanna@example.org;;Anna;Stern;;1;DE00\n";
    let id = prepared(&h, &mailing_params(), csv);
    let calls = h.calls_of("mail:compose");
    assert_eq!(calls.len(), 1);
    let c = &calls[0];
    assert_eq!(c["mailbox"], json!("mb1"));
    assert_eq!(c["campaign"], json!(id));
    assert_eq!(c["key"], json!("2"));
    assert!(c.get("campaignKey").is_none());
    assert_eq!(c["archive"], json!(false));
    assert_eq!(c["sentCopy"], json!(false));
    for k in ["assets", "letterhead", "list", "html", "text"] {
        assert!(c.get(k).is_none(), "{k} goes to mail");
    }
    let mail = &recipients_of(&h, &id)[0];
    let r = h.attrs(mail, RECIPIENT);
    assert_eq!(r["line"], 2);
    let values: Value = serde_json::from_str(r["values"].as_str().unwrap()).unwrap();
    assert!(
        values.get("iban").is_none(),
        "only the columns the mail uses"
    );
    assert_eq!(values["vorname"], json!("Anna"));
    assert!(r["partsHash"].as_str().is_some());
    let original = String::from_utf8(h.content_as_system(mail).unwrap()).unwrap();
    let lower = original.to_ascii_lowercase();
    assert!(lower.contains("x-ses-configuration-set: massmail"));
    assert!(lower.contains("x-ses-message-tags"));
    assert!(original.contains("anna@example.org"));
    assert!(original.contains("Invitation for Anna"));
    assert_eq!(h.attrs(mail, MAIL)["campaignKey"], json!("2"));
    // the original is named by its ticket and the SHA-256 of its bytes
    assert_eq!(
        c["original"]["sha256"],
        json!(sha256_hex(original.as_bytes()))
    );
    assert!(c["original"]["ticket"].as_str().is_some());
    // the mailing names the module's carrier as the account that stores its mails
    assert_eq!(h.attrs(&id, MAILING)["dispatcher"], json!(CARRIER));
}

fn header_of(original: &str, name: &str) -> Vec<String> {
    header_addresses(original, name)
}

#[test]
fn blind_copies_reach_the_envelope_but_never_the_message() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["bccColumns"] = json!(["bcc"]);
    let csv = "to;cc;bcc;vorname;nachname;funktion;datum\n\
        anna@example.org;carl@example.org;bea@example.org;Anna;Stern;;1\n";
    let id = prepared(&h, &p, csv);
    let c = &h.calls_of("mail:compose")[0];
    assert_eq!(c["to"], json!(["anna@example.org"]));
    assert_eq!(c["cc"], json!(["carl@example.org"]));
    assert_eq!(c["bcc"], json!(["bea@example.org"]));
    let mail = &recipients_of(&h, &id)[0];
    let original = String::from_utf8(h.content_as_system(mail).unwrap()).unwrap();
    assert_eq!(header_of(&original, "To"), ["anna@example.org"]);
    assert_eq!(header_of(&original, "Cc"), ["carl@example.org"]);
    assert!(header_of(&original, "Bcc").is_empty());
    assert!(!original.contains("bea@example.org"));
    assert_eq!(
        h.attrs(mail, MAIL)["envelope"],
        json!(["anna@example.org", "carl@example.org", "bea@example.org"])
    );
}

/// `mail:compose` with a finished original as the module calls it, in a job of its own.
fn compose_original(h: &Fake, message: &str, extra: Value) -> Result<Value, String> {
    let ticket = h.upload(message.as_bytes());
    let mut p = json!({ "mailbox": "mb1", "campaign": "mg", "key": "1",
        "original": { "ticket": ticket, "sha256": sha256_hex(message.as_bytes()) },
        "to": ["x@example.org"], "cc": [], "bcc": [] });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    h.job(|| h.call_as_system("mail:compose", &p))
}

/// A mailing `mg` that names the carrier as its dispatcher, for calls of `mail:compose`.
fn released_mailing(h: &Fake) {
    h.put("mg", MODULE_ROOM, MAILING, json!({ "dispatcher": CARRIER }));
    h.edit("mg", |o| {
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
}

const ORIGINAL: &str = "From: Club <board@example.org>\r\nTo: x@example.org\r\nSubject: s\r\nMessage-ID: <1@example.org>\r\n\r\nbody\r\n";

#[test]
fn mail_stores_a_finished_original_that_fits_the_mailbox() {
    let h = Fake::new();
    released_mailing(&h);
    // the display name of the sender is free
    let r = compose_original(&h, ORIGINAL, json!({})).unwrap();
    assert_eq!(r["sendStatus"], json!("draft"));
    assert_eq!(r["contentHash"], json!(sha256_hex(ORIGINAL.as_bytes())));
    assert_eq!(r["messageId"], json!("<1@example.org>"));
    // the same key again comes back as existing
    let again = compose_original(&h, ORIGINAL, json!({})).unwrap();
    assert_eq!(again["existing"], json!(true));
    assert_eq!(again["mail"], r["mail"]);
}

#[test]
fn mail_refuses_recipients_that_differ_from_the_message() {
    let h = Fake::new();
    released_mailing(&h);
    let e = compose_original(&h, ORIGINAL, json!({ "to": ["y@example.org"] })).unwrap_err();
    assert_eq!(err_id(&e), "mail.header_mismatch");
    assert_eq!(err_params(&e)["header"], json!("To"));
    // a From other than the mailbox's sender address
    let other = ORIGINAL.replace("board@example.org", "other@example.org");
    let e = compose_original(&h, &other, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "mail.header_mismatch");
    assert_eq!(err_params(&e)["header"], json!("From"));
    assert_eq!(err_params(&e)["expected"], json!(["board@example.org"]));
    // a Bcc header never
    let blind = ORIGINAL.replace("Subject: s", "Bcc: b@example.org\r\nSubject: s");
    let e = compose_original(&h, &blind, json!({ "bcc": ["b@example.org"] })).unwrap_err();
    assert_eq!(err_params(&e)["header"], json!("Bcc"));
}

#[test]
fn mail_stores_no_mail_without_an_original_or_with_build_parameters() {
    let h = Fake::new();
    released_mailing(&h);
    let e = compose_original(&h, ORIGINAL, json!({ "original": null })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    let e = compose_original(&h, ORIGINAL, json!({ "subject": "s" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    let e = compose_original(&h, ORIGINAL, json!({ "key": null })).unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    // another SHA-256 than the upload's
    let ticket = h.upload(ORIGINAL.as_bytes());
    let e = compose_original(
        &h,
        ORIGINAL,
        json!({ "original": { "ticket": ticket, "sha256": "0".repeat(64) } }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.bad_params");
    assert!(h.of_type(MAIL).is_empty());
}

#[test]
fn mail_stores_the_mails_of_a_campaign_only_for_its_dispatcher() {
    let h = Fake::new();
    h.put(
        "mg",
        MODULE_ROOM,
        MAILING,
        json!({ "dispatcher": "acct-other" }),
    );
    h.edit("mg", |o| {
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
    let e = compose_original(&h, ORIGINAL, json!({})).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_not_released");
    // nor from another mailbox than the mailing's
    released_mailing(&h);
    h.put(
        "mb2",
        MAIL_ROOM,
        MAILBOX,
        json!({ "account": "board@example.org" }),
    );
    let e = compose_original(&h, ORIGINAL, json!({ "mailbox": "mb2" })).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_not_released");
}

#[test]
fn a_mail_of_the_campaign_is_written_only_with_the_marker_right() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(1));
    let mail = recipients_of(&h, &id)[0].clone();
    // the carrier holds the marker: it may write the unsent mail
    h.job(|| {
        h.order_as_system(
            &json!([{ "op": "update", "id": mail, "types": { MAIL: { "title": "t" } } }]),
        )
    })
    .unwrap();
    // without it, nobody does; attaching stays free
    h.deny(CARRIER, CAMPAIGN_WRITE);
    let e = h
        .job(|| {
            h.order_as_system(
                &json!([{ "op": "update", "id": mail, "types": { MAIL: { "title": "u" } } }]),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.deny("acct-other", CAMPAIGN_WRITE);
    h.as_("acct-other");
    let e = h
        .client_order(json!([{ "op": "update", "id": mail, "types": { MAIL: { "title": "u" } } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
}

#[test]
fn a_mail_already_stored_for_a_line_fails_the_portion() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(30)).unwrap();
    h.answer(
        "mail:compose",
        Ok(json!({ "mail": "o-old", "existing": true, "sendStatus": "draft" })),
    );
    h.as_("acct-drone");
    let e = h.run("stepPrepare", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.key_taken");
    assert_eq!(h.attrs(&id, PREPARING)["done"], 0);
}

#[test]
fn a_mailing_prepared_again_gets_new_message_ids() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    let message_ids = |h: &Fake| -> Vec<String> {
        let mut v: Vec<String> = recipients_of(h, &id)
            .iter()
            .map(|m| {
                let o = String::from_utf8(h.content_as_system(m).unwrap()).unwrap();
                o.split("\r\n")
                    .find(|l| l.to_ascii_lowercase().starts_with("message-id:"))
                    .unwrap()
                    .to_string()
            })
            .collect();
        v.sort();
        v
    };
    let first = message_ids(&h);
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|m| m.contains(&id)));
    // a new preparation, started later, makes new ones
    *h.tick.borrow_mut() = 1000;
    h.run("discard", &json!({ "id": id, "then": "prepare" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    prepare_all(&h, &id);
    *h.tick.borrow_mut() = 0;
    let second = message_ids(&h);
    assert_eq!(second.len(), 2);
    for m in &second {
        assert!(!first.contains(m), "{m}");
    }
}

fn rows_of(h: &Fake, id: &str) -> Vec<String> {
    let mut v: Vec<String> = h
        .of_type(ROW)
        .into_iter()
        .filter(|r| h.attrs(r, ROW)["mailingId"] == json!(id))
        .collect();
    v.sort_by_key(|r| h.attrs(r, ROW)["line"].as_u64());
    v
}

const SKIP_LIST: &str = "to;cc;vorname;nachname;funktion;datum;send\nanna@example.org;;A;N;;1;ja\nnot-an-address;;B;N;;1;ja\nc@example.org;;C;N;;1;nein\n";

fn skip_params() -> Value {
    let mut p = mailing_params();
    p["skipColumn"] = json!("send");
    p
}

#[test]
fn a_row_without_address_and_a_skipped_row_become_no_mail() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let p = h.attrs(&id, PREPARED);
    assert_eq!(p["total"], 3);
    assert_eq!(p["errorRows"], 1);
    assert_eq!(p["skippedRows"], 1);
    assert_eq!(state_of(&h, &id), "checked_with_errors");
    assert_eq!(
        task_of(&h, &id),
        Some(("fix_rows".into(), task::ROLE_AUTHOR.into()))
    );
    // one mail, and no mail without an original
    assert_eq!(recipients_of(&h, &id).len(), 1);
    assert_eq!(h.calls_of("mail:compose").len(), 1);
    assert!(
        h.calls_of("mail:compose")
            .iter()
            .all(|c| c["original"].is_object())
    );
    let rows = rows_of(&h, &id);
    assert_eq!(rows.len(), 2);
    let (bad, left) = (h.attrs(&rows[0], ROW), h.attrs(&rows[1], ROW));
    assert_eq!(bad["line"], 3);
    assert!(bad["error"].as_str().unwrap().starts_with("massmail."));
    assert_eq!(left["line"], 4);
    assert_eq!(left["skipped"], json!("column"));
    assert!(left["values"].as_str().unwrap().contains("nein"));
    // part of the mailing
    assert_eq!(
        h.view(&rows[0]).unwrap()["references"]["mailing"],
        json!([id])
    );
    // progress shows them
    let pr = h.run("progress", &json!({ "id": id })).unwrap();
    assert_eq!(pr["rows"].as_array().unwrap().len(), 2);
    assert_eq!(pr["rows"][1], json!({ "line": 4, "skipped": "column" }));
    assert_eq!(pr["rowsMore"], json!(false));
    let e = approve(&h, &id, 1).unwrap_err();
    assert_eq!(err_id(&e), "massmail.render_failed_rows");
}

#[test]
fn nobody_but_the_module_writes_a_row() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let row = rows_of(&h, &id)[0].clone();
    for op in [
        json!({ "op": "update", "id": row, "types": { ROW: { "skipped": "x" } } }),
        json!({ "op": "delete", "id": row }),
        json!({ "op": "create", "ref": "r", "room": MODULE_ROOM, "types": { ROW: { "mailingId": id, "line": 9 } } }),
    ] {
        let e = h.client_order(json!([op])).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{op}");
    }
    // nor is the mailing deleted while it has rows
    let e = h
        .client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.has_deliveries");
}

#[test]
fn the_author_leaves_a_faulty_row_out_and_the_mailing_is_checked() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let before = h.attrs(&id, PREPARED)["fingerprint"].clone();
    let r = h
        .run(
            "skip",
            &json!({ "id": id, "line": 3, "reason": "no address" }),
        )
        .unwrap();
    assert_eq!(r["changed"], json!(true));
    assert_eq!(r["state"], json!("checked"));
    let p = h.attrs(&id, PREPARED);
    assert_eq!(p["errorRows"], 0);
    assert_eq!(p["skippedRows"], 2);
    assert_ne!(p["fingerprint"], before);
    let row = h.attrs(&rows_of(&h, &id)[0], ROW);
    assert_eq!(row["skipped"], json!("no address"));
    assert_eq!(
        task_of(&h, &id),
        Some(("approve".into(), task::ROLE_APPROVER.into()))
    );
    // the same again changes nothing
    let r = h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    assert_eq!(r["changed"], json!(false));
    approve(&h, &id, 1).unwrap();
}

#[test]
fn skip_deletes_the_mail_and_unskip_builds_it_again() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let first = recipients_of(&h, &id)[0].clone();
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    assert!(recipients_of(&h, &id).is_empty());
    assert!(!h.exists(&first));
    let rows = rows_of(&h, &id);
    assert_eq!(rows.len(), 3);
    assert_eq!(h.attrs(&rows[0], ROW)["skipped"], json!("author"));
    assert_eq!(h.attrs(&id, PREPARED)["skippedRows"], 2);
    // taken in again: a new mail, the row is gone
    let r = h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(true));
    let mails = recipients_of(&h, &id);
    assert_eq!(mails.len(), 1);
    assert_eq!(h.attrs(&mails[0], RECIPIENT)["line"], 2);
    assert_eq!(rows_of(&h, &id).len(), 2);
    assert_eq!(h.attrs(&id, PREPARED)["skippedRows"], 1);
    // a row the skip column leaves out is taken in as well
    h.run("unskip", &json!({ "id": id, "line": 4 })).unwrap();
    assert_eq!(recipients_of(&h, &id).len(), 2);
    assert_eq!(h.attrs(&id, PREPARED)["skippedRows"], 0);
    // a faulty row taken in again stays an error
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    let r = h.run("unskip", &json!({ "id": id, "line": 3 })).unwrap();
    assert!(r["error"].as_str().is_some());
    assert_eq!(h.attrs(&id, PREPARED)["errorRows"], 1);
    let row = h.attrs(&rows_of(&h, &id)[0], ROW);
    assert!(row.get("skipped").is_none());
    assert!(row["error"].as_str().is_some());
    assert_eq!(state_of(&h, &id), "checked_with_errors");
}

#[test]
fn skip_and_unskip_only_for_a_checked_mailing_and_its_writers() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let e = h.run("skip", &json!({ "id": id, "line": 99 })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.no_line");
    let e = h.run("skip", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_params");
    h.deny("acct-other", &format!("write@{MAILING}"));
    h.as_("acct-other");
    let e = h.run("skip", &json!({ "id": id, "line": 2 })).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.as_("acct-author");
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    approve(&h, &id, 1).unwrap();
    let e = h
        .run("unskip", &json!({ "id": id, "line": 3 }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_checked");
}

#[test]
fn the_size_rule_makes_a_row_error() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["maxMailSizeKb"] = json!(1);
    let id = prepared(&h, &p, &list_of(3));
    assert_eq!(h.attrs(&id, PREPARED)["errorRows"], 3);
    assert!(recipients_of(&h, &id).is_empty());
    let r = h.attrs(&rows_of(&h, &id)[0], ROW);
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .starts_with("massmail.too_large")
    );
}

#[test]
fn discarding_deletes_the_rows_without_a_mail_too() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(rows_of(&h, &id).is_empty());
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn nobody_hands_over_before_the_approval_or_deposits_a_mail() {
    let h = Fake::new();
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    let id = prepared(&h, &mailing_params(), &csv);
    let mail = recipients_of(&h, &id)[0].clone();
    h.as_("acct-author");
    for t in [SEND_ORDER, DEPOSIT_ORDER] {
        let e = h
            .client_order(json!([{ "op": "attach", "id": mail, "type": t, "values": {} }]))
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{t}");
    }
    // the carrier neither, before the approval
    let e = h
        .job(|| {
            h.order_as_system(
                &json!([{ "op": "attach", "id": mail, "type": SEND_ORDER, "values": {} }]),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    // the part of the row is the module's
    let e = h
        .client_order(
            json!([{ "op": "update", "id": mail, "types": { RECIPIENT: { "values": "{}" } } }]),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

#[test]
fn no_package_and_no_generator_any_more() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(30));
    approve(&h, &id, 30).unwrap();
    hand_over_all(&h, &id);
    assert!(h.calls_of("mail:sendRendered").is_empty());
    assert!(h.generator_requests.borrow().is_empty());
    for op in ["renderBatch", "sendBatch", "cancel", "acknowledge"] {
        let e = h.run(op, &json!({ "id": id })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.unknown_operation");
    }
}

// ---------- approving and handing over ----------

#[test]
fn only_a_person_starts_approve_and_no_module_code() {
    let module =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm/module.ts"))
            .unwrap();
    let line = module
        .lines()
        .find(|l| l.contains("name: \"approve\""))
        .unwrap();
    assert!(line.contains("humanOnly: true"), "{line}");
}

#[test]
fn the_carrier_reads_the_failures_of_the_work() {
    let module =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm/module.ts"))
            .unwrap();
    let keeper = &module[module.find("name: \"keeper\"").unwrap()..];
    let keeper = &keeper[..keeper.find("] },").unwrap()];
    let read = keeper
        .lines()
        .find(|l| l.contains("art: [\"read\"]") && l.contains("massmail:"))
        .unwrap();
    for t in [
        PREPARING_FAILURE,
        DISCARDING_FAILURE,
        HANDOVER_FAILURE,
        STOPPING_FAILURE,
    ] {
        assert!(read.contains(&format!("\"{t}\"")), "{t}");
    }
}

#[test]
fn approve_needs_a_person_the_count_and_four_eyes() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["fourEyes"] = json!(true);
    let id = prepared(&h, &p, &list_of(5));
    for acct in ["acct-drone", "acct-agent"] {
        h.as_(acct);
        let e = h
            .run("approve", &json!({ "id": id, "count": 5 }))
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.human_required");
    }
    h.as_("acct-author");
    let fp = h.attrs(&id, PREPARED)["fingerprint"].clone();
    let e = h
        .run(
            "approve",
            &json!({ "id": id, "count": 5, "fingerprint": fp }),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.four_eyes");
    // without the fingerprint of the prepared mails shown, nobody approves
    h.as_("acct-approver");
    let e = h
        .run("approve", &json!({ "id": id, "count": 5 }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.fingerprint_required");
    h.as_("acct-author");
    let e = approve(&h, &id, 4).unwrap_err();
    assert_eq!(err_id(&e), "massmail.count_mismatch");
    assert_eq!(err_params(&e)["expected"], 5);
    let r = approve(&h, &id, 5).unwrap();
    assert_eq!(r["state"], json!("handing_over"));
    assert!(h.carries(&id, APPROVED) && h.carries(&id, HANDOVER));
    assert_eq!(task_of(&h, &id), None, "the approve task is gone");
    let list = h.view(&id).unwrap()["references"]["list"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert!(h.view(&list).unwrap()["frozen"] == json!(true));
}

#[test]
fn the_hand_over_gives_every_valid_mail_the_order_to_send() {
    let h = Fake::new();
    let mut p = mailing_params();
    p["skipColumn"] = json!("send");
    let mut csv = String::from("to;cc;vorname;nachname;funktion;datum;send\n");
    for i in 0..120 {
        let send = if i % 10 == 0 { "nein" } else { "ja" };
        csv.push_str(&format!("r{i:03}@example.org;;R;N;;1;{send}\n"));
    }
    let id = prepared(&h, &p, &csv);
    approve(&h, &id, 108).unwrap();
    // no order before the drone works
    assert!(h.of_type(SEND_ORDER).is_empty());
    h.as_("acct-drone");
    let r = h.run("stepHandOver", &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], json!(true));
    hand_over_all(&h, &id);
    let ordered = h.of_type(SEND_ORDER);
    assert_eq!(ordered.len(), 108);
    assert_eq!(rows_of(&h, &id).len(), 12);
    assert!(!h.carries(&id, HANDOVER));
    assert_eq!(state_of(&h, &id), "sending");
    assert_eq!(task_of(&h, &id), None);
}

#[test]
fn a_stale_approval_hands_nothing_over() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let r = approve(&h, &id, 3).unwrap();
    let a = r["approval"].as_str().unwrap().to_string();
    h.edit(&a, |o| {
        o.parts
            .get_mut(APPROVAL)
            .unwrap()
            .insert("fingerprint".into(), json!("other"));
    });
    h.as_("acct-drone");
    let e = h.run("stepHandOver", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.approval_mismatch");
    assert_eq!(err_params(&e)["final"], json!(true));
    assert!(h.of_type(SEND_ORDER).is_empty());
}

#[test]
fn an_approval_stands_only_with_its_mailing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.as_("acct-approver");
    let e = h
        .client_order(json!([
            { "op": "create", "ref": "a", "room": MODULE_ROOM, "types": { APPROVAL: { "mailingId": id, "count": 3, "at": "2026-12-24T12:00:00Z" } } },
            { "op": "link", "reference": LINK_APPROVAL, "from": "a", "to": id },
        ]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.approval_mismatch");
    // nor does anyone attach Approved but the module
    let e = h
        .client_order(json!([{ "op": "attach", "id": id, "type": APPROVED, "values": { "at": "2026-12-24T12:00:00Z" } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

// ---------- states ----------

fn view_with(types: &[(&str, Value)]) -> Value {
    let mut parts = vec![json!({ "type": MAILING, "attributes": {} })];
    parts.extend(
        types
            .iter()
            .map(|(t, a)| json!({ "type": t, "attributes": a })),
    );
    json!({ "id": "m", "parts": parts })
}

#[test]
fn the_state_follows_from_the_subtypes() {
    type Case<'a> = (Vec<(&'a str, Value)>, Option<&'a str>, State);
    let cases: Vec<Case> = vec![
        (vec![], None, State::Draft),
        (vec![(PREPARING, json!({}))], None, State::Preparing),
        (
            vec![(PREPARING, json!({ "listError": "x: y" }))],
            None,
            State::PrepareFailed,
        ),
        (
            vec![(PREPARING, json!({})), (PREPARING_FAILURE, json!({}))],
            None,
            State::PrepareFailed,
        ),
        (
            vec![(PREPARED, json!({ "input": "i" }))],
            Some("i"),
            State::Checked,
        ),
        (
            vec![(PREPARED, json!({ "input": "i", "errorRows": 1 }))],
            Some("i"),
            State::CheckedWithErrors,
        ),
        (
            vec![(PREPARED, json!({ "input": "i" }))],
            Some("j"),
            State::Changed,
        ),
        (
            vec![(PREPARED, json!({})), (DISCARDING, json!({}))],
            None,
            State::Discarding,
        ),
        (
            vec![(DISCARDING, json!({})), (DISCARDING_FAILURE, json!({}))],
            None,
            State::DiscardFailed,
        ),
        (
            vec![
                (PREPARED, json!({})),
                (APPROVED, json!({})),
                (HANDOVER, json!({})),
            ],
            None,
            State::HandingOver,
        ),
        (
            vec![
                (APPROVED, json!({})),
                (HANDOVER, json!({})),
                (HANDOVER_FAILURE, json!({})),
            ],
            None,
            State::HandOverFailed,
        ),
        (vec![(APPROVED, json!({}))], None, State::Sending),
        (
            vec![(APPROVED, json!({})), (STOPPING, json!({}))],
            None,
            State::Stopped,
        ),
        (
            vec![(APPROVED, json!({})), (STOPPING, json!({ "final": true }))],
            None,
            State::Ending,
        ),
        (
            vec![(APPROVED, json!({})), (CLOSED, json!({}))],
            None,
            State::Closed,
        ),
    ];
    for (types, input, want) in cases {
        assert_eq!(state::state(&view_with(&types), input), want, "{types:?}");
    }
}

#[test]
fn the_state_is_no_field_any_more() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    for (k, v) in [
        ("status", json!("approved")),
        ("checkedSeq", json!(3)),
        ("generator", json!("g")),
    ] {
        let e = h
            .client_order(json!([{ "op": "update", "id": id, "types": { MAILING: { k: v } } }]))
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{k}");
    }
    let e = h
        .client_order(json!([{ "op": "attach", "id": id, "type": PREPARED, "values": {} }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

#[test]
fn a_change_of_the_template_wants_a_new_preparation() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.client_order(json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "New {{ vorname }}" } } }]))
        .unwrap();
    assert_eq!(state_of(&h, &id), "changed");
    assert_eq!(
        task_of(&h, &id),
        Some(("prepare_again".into(), task::ROLE_AUTHOR.into()))
    );
    let e = approve(&h, &id, 3).unwrap_err();
    assert_eq!(err_id(&e), "massmail.changed");
    // discard and prepare anew
    h.run("discard", &json!({ "id": id, "then": "prepare" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    prepare_all(&h, &id);
    assert_eq!(state_of(&h, &id), "checked");
    approve(&h, &id, 3).unwrap();
}

#[test]
fn a_change_of_the_inputs_during_the_preparation_makes_it_changed() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    let kept = h.attrs(&id, PREPARING)["input"].clone();
    assert!(kept.as_str().is_some_and(|s| !s.is_empty()));
    h.edit("lh1", |o| {
        o.parts
            .get_mut(LETTERHEAD)
            .unwrap()
            .insert("description".into(), json!("new"));
    });
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(h.attrs(&id, PREPARING)["input"], kept);
    prepare_all(&h, &id);
    assert_eq!(h.attrs(&id, PREPARED)["input"], kept);
    assert_eq!(state_of(&h, &id), "changed");
    assert_eq!(
        err_id(&approve(&h, &id, 60).unwrap_err()),
        "massmail.changed"
    );
}

#[test]
fn a_change_of_the_letterhead_shows_at_the_next_watch() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.edit("lh1", |o| {
        o.parts
            .get_mut(LETTERHEAD)
            .unwrap()
            .insert("description".into(), json!("new"));
    });
    assert_eq!(task_of(&h, &id).unwrap().0, "approve");
    assert_eq!(state_of(&h, &id), "changed");
    h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "prepare_again");
}

#[test]
fn an_approved_mailing_does_not_change() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    let e = h
        .client_order(
            json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "x" } } }]),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
    let e = h
        .client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mailing_fixed");
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.approved");
}

#[test]
fn the_filters_find_the_work() {
    let h = Fake::new();
    let a = new_mailing(&h, &mailing_params());
    accept(&h, &a, &list_of(30)).unwrap();
    let b = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &b, 3).unwrap();
    let found = |f: &str| -> Vec<String> {
        let r = h
            .query_as_system("", &json!({ "where": format!("@massmail:{f}") }))
            .unwrap();
        items(&r).0.iter().map(id_of).collect()
    };
    assert_eq!(found("readyToPrepare"), vec![a.clone()]);
    assert_eq!(found("readyToHandOver"), vec![b.clone()]);
    assert!(found("readyToDiscard").is_empty());
    assert!(found("readyToCancel").is_empty());
    h.run("stop", &json!({ "id": b, "final": true })).unwrap();
    assert_eq!(found("readyToCancel"), vec![b.clone()]);
}

#[test]
fn a_mailing_whose_mails_are_out_is_closed_and_frozen_after_its_task() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(4));
    approve(&h, &id, 4).unwrap();
    hand_over_all(&h, &id);
    // mails still on their way: not closed
    h.run_as_system("watch", &json!({})).unwrap();
    assert!(!h.carries(&id, CLOSED));
    assert_eq!(h.send_all(&["3"]), 4);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1);
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("sent"));
    assert_eq!(c["mails"], 4);
    assert_eq!(c["sent"], 3);
    assert_eq!(c["failed"], 1);
    assert_eq!(
        task_of(&h, &id),
        Some(("closed".into(), task::ROLE_AUTHOR.into()))
    );
    h.run_as_system("watch", &json!({})).unwrap();
    assert!(h.view(&id).unwrap()["frozen"] == json!(false));
    // a task with a role is never set done: the author confirms the closing
    let e = h
        .client_order(
            json!([{ "op": "update", "id": id, "types": { task::TASK: { "status": "done" } } }]),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.status_reserved");
    h.as_("acct-other");
    h.deny("acct-other", &format!("write@{MAILING}"));
    let e = h.run("confirmClose", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.as_("acct-author");
    let r = h.run("confirmClose", &json!({ "id": id })).unwrap();
    assert_eq!(r["closedBy"], json!("acct-author"));
    assert!(!h.carries(&id, task::TASK));
    assert_eq!(h.attrs(&id, CLOSED)["closedBy"], json!("acct-author"));
    assert!(h.attrs(&id, CLOSED)["closedAt"].is_string());
    // no new task, and watch freezes the mailing
    assert_eq!(task_of(&h, &id), None);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert!(h.view(&id).unwrap()["frozen"] == json!(true));
    assert!(!h.carries(&id, task::TASK));
    // confirming again answers as it is
    let again = h.run("confirmClose", &json!({ "id": id })).unwrap();
    assert_eq!(again["closedBy"], json!("acct-author"));
}

#[test]
fn only_a_closed_mailing_is_confirmed() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    let e = h.run("confirmClose", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_closed");
}

#[test]
fn watch_runs_for_the_module_only() {
    let h = Fake::new();
    let e = h.run("watch", &json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

// ---------- stopping ----------

#[test]
fn stopping_pauses_the_campaign_and_resuming_resumes_it() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(4));
    approve(&h, &id, 4).unwrap();
    hand_over_all(&h, &id);
    // attached directly, without the operation
    h.client_order(json!([{ "op": "attach", "id": id, "type": STOPPING, "values": { "at": "2026-12-24T12:00:00Z" } }]))
        .unwrap();
    assert_eq!(h.calls_of("mail:pauseCampaign").len(), 1);
    assert_eq!(state_of(&h, &id), "stopped");
    assert_eq!(h.send_all(&[]), 0);
    h.run("resume", &json!({ "id": id })).unwrap();
    assert_eq!(h.calls_of("mail:resumeCampaign").len(), 1);
    assert_eq!(h.send_all(&[]), 4);
}

#[test]
fn ending_withdraws_in_sections_and_closes() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(5));
    approve(&h, &id, 5).unwrap();
    hand_over_all(&h, &id);
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    assert_eq!(state_of(&h, &id), "ending");
    h.as_("acct-drone");
    let mut steps = 0;
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {
        steps += 1;
        assert!(steps < 10);
    }
    assert!(steps >= 2, "in sections");
    // repeating does no harm
    assert_eq!(
        h.run("stepCancel", &json!({ "id": id })).unwrap()["more"],
        json!(false)
    );
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("ended"));
    assert_eq!(c["cancelled"], 5);
    assert!(!h.carries(&id, STOPPING));
    assert!(h.of_type(SEND_ORDER).is_empty());
    assert_eq!(state_of(&h, &id), "closed");
}

#[test]
fn ending_during_the_hand_over_hands_nothing_further() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(120));
    approve(&h, &id, 120).unwrap();
    h.as_("acct-drone");
    h.run("stepHandOver", &json!({ "id": id })).unwrap();
    let handed = h.of_type(SEND_ORDER).len();
    h.as_("acct-approver");
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepHandOver", &json!({ "id": id })).unwrap();
    assert_eq!(r["stopped"], json!(true));
    assert_eq!(h.of_type(SEND_ORDER).len(), handed);
    assert!(!h.carries(&id, HANDOVER));
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("ended"));
}

#[test]
fn only_who_may_stops() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let e = h.run("stop", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_stoppable");
    approve(&h, &id, 3).unwrap();
    h.deny("acct-other", &format!("create@{STOPPING}"));
    h.as_("acct-other");
    let e = h.run("stop", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.as_("acct-approver");
    h.run("stop", &json!({ "id": id })).unwrap();
    // an ending is not undone
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    let e = h
        .client_order(json!([{ "op": "detach", "id": id, "type": STOPPING }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

// ---------- tasks ----------

#[test]
fn the_task_check_refuses_a_task_that_does_not_fit() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.muted.borrow_mut().insert("syncTask".into());
    let e = accept(&h, &id, &String::from_utf8(ex("recipients.csv")).unwrap()).unwrap_err();
    assert_eq!(err_id(&e), "massmail.task_mismatch");
    assert!(h.of_type(LIST).is_empty(), "the whole order is undone");
}

/// `n` open mailings that are being handed over: watch lists them and leaves them as they are.
fn handing_over(h: &Fake, n: usize) {
    for i in 0..n {
        let id = format!("ho{i:05}");
        h.put(&id, "r1", MAILING, json!({ "name": "x" }));
        h.edit(&id, |o| {
            for (t, v) in [
                (APPROVED, json!({ "at": "2026-01-01T00:00:00Z" })),
                (HANDOVER, json!({ "since": "2026-01-01T00:00:00Z" })),
            ] {
                o.parts.insert(t.into(), v.as_object().cloned().unwrap());
            }
        });
    }
}

#[test]
fn watch_pages_through_more_mailings_than_one_page() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.edit(&id, |o| {
        o.parts.remove(task::TASK);
    });
    handing_over(&h, 2100);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    // mailings being handed over have no work for watch: listed, not visited
    assert_eq!(r["visited"], json!(1));
    assert_eq!(r["left"], json!(0));
    assert_eq!(r["tasks"], json!(1));
    assert_eq!(task_of(&h, &id).unwrap().0, "approve");
}

#[test]
fn watch_works_the_oldest_first_and_leaves_frozen_ones_out() {
    let h = Fake::new();
    let ids: Vec<String> = (0..3)
        .map(|_| prepared(&h, &mailing_params(), &list_of(2)))
        .collect();
    for (id, at) in ids.iter().zip(["2026-03-01", "2026-01-01", "2026-02-01"]) {
        h.edit(id, |o| {
            o.parts.remove(task::TASK);
            o.parts
                .get_mut(PREPARED)
                .unwrap()
                .insert("at".into(), json!(format!("{at}T00:00:00Z")));
        });
    }
    h.edit(&ids[2], |o| o.frozen = true);
    let r = h.run_as_system("watch", &json!({ "max": 1 })).unwrap();
    assert_eq!(r["visited"], 1);
    assert_eq!(r["left"], 1);
    assert!(task_of(&h, &ids[1]).is_some());
    assert!(task_of(&h, &ids[0]).is_none());
    let r = h.run_as_system("watch", &json!({ "max": 1 })).unwrap();
    assert_eq!(r["visited"], 2);
    assert!(task_of(&h, &ids[0]).is_some());
    assert!(task_of(&h, &ids[2]).is_none());
}

#[test]
fn watch_stops_when_its_time_is_up() {
    let h = Fake::new();
    for _ in 0..20 {
        prepared(&h, &mailing_params(), &list_of(1));
    }
    *h.tick.borrow_mut() = 1000;
    let r = h.run_as_system("watch", &json!({})).unwrap();
    let visited = r["visited"].as_u64().unwrap();
    assert!(visited > 0 && visited < 10, "{r}");
    assert_eq!(r["left"].as_u64().unwrap(), 20 - visited);
}

#[test]
fn watch_repairs_a_missing_task_once() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.edit(&id, |o| {
        o.parts.remove(task::TASK);
    });
    h.run_as_system("watch", &json!({})).unwrap();
    h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "approve");
}

#[test]
fn a_foreign_task_is_left_alone() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.edit(&id, |o| {
        let mut a = serde_json::Map::new();
        a.insert("subject".into(), json!("call the printer"));
        a.insert("role".into(), json!("other:clerk"));
        a.insert("status".into(), json!("open"));
        o.parts.insert(task::TASK.into(), a);
    });
    accept(&h, &id, &String::from_utf8(ex("recipients.csv")).unwrap()).unwrap();
    assert_eq!(h.attrs(&id, task::TASK)["role"], json!("other:clerk"));
}

#[test]
fn transaction_hooks_only_read() {
    let ops: Vec<String> = declared_hooks()
        .into_iter()
        .filter(|h| h.phase == "transaction")
        .map(|h| h.op)
        .collect();
    assert!(!ops.is_empty());
    for op in ops {
        assert!(
            ["checkTask", "checkDeliveries", "checkApproval"].contains(&op.as_str()),
            "{op}"
        );
    }
}

// ---------- discarding ----------

/// The author attaches `Discarding` directly while the preparation is half done.
fn discard_directly_while_preparing(h: &Fake, then: &str) -> String {
    let id = new_mailing(h, &mailing_params());
    accept(h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(recipients_of(h, &id).len(), 25);
    h.as_("acct-author");
    let e = h
        .client_order(json!([{ "op": "attach", "id": id, "type": DISCARDING,
            "values": { "then": then, "phase": "campaign", "portion": 7 } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    h.client_order(
        json!([{ "op": "attach", "id": id, "type": DISCARDING, "values": { "then": then } }]),
    )
    .unwrap();
    assert!(!h.carries(&id, PREPARING));
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("cancel"));
    h.as_("acct-drone");
    assert_eq!(
        h.run("stepPrepare", &json!({ "id": id })).unwrap()["more"],
        json!(false)
    );
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    h.as_("acct-author");
    assert!(recipients_of(h, &id).is_empty());
    id
}

#[test]
fn discarding_attached_directly_during_preparation_ends_it_then_draft() {
    let h = Fake::new();
    let id = discard_directly_while_preparing(&h, "draft");
    assert!(!h.carries(&id, PREPARING));
    assert!(!h.carries(&id, DISCARDING));
    assert_eq!(state_of(&h, &id), "draft");
    h.as_("acct-drone");
    assert_eq!(
        h.run("stepPrepare", &json!({ "id": id })).unwrap()["more"],
        json!(false)
    );
    assert!(recipients_of(&h, &id).is_empty());
}

#[test]
fn discarding_attached_directly_during_preparation_ends_it_then_prepare() {
    let h = Fake::new();
    let id = discard_directly_while_preparing(&h, "prepare");
    assert_eq!(state_of(&h, &id), "preparing");
    assert_eq!(h.attrs(&id, PREPARING)["done"], json!(0));
    prepare_all(&h, &id);
    assert_eq!(state_of(&h, &id), "checked");
    assert_eq!(h.attrs(&id, PREPARED)["total"], json!(60));
    assert_eq!(recipients_of(&h, &id).len(), 60);
}

#[test]
fn the_check_of_the_mails_looks_only_at_mails_that_got_their_row() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mail = recipients_of(&h, &id)[0].clone();
    // a wrong count shows only when the check runs
    h.edit(&id, |o| {
        o.parts
            .get_mut(PREPARED)
            .unwrap()
            .insert("total".into(), json!(9));
    });
    let entry = |kinds: Value, attached: Value| {
        json!({ "phase": "transaction", "type": RECIPIENT, "changed": [
            { "id": mail, "kinds": kinds, "deleted": false, "attached": attached, "detached": [], "by": "acct-drone" } ] })
    };
    h.run_as_system(
        "checkDeliveries",
        &entry(json!(["attach"]), json!([SEND_ORDER])),
    )
    .unwrap();
    h.run_as_system(
        "checkDeliveries",
        &entry(json!(["attach"]), json!([SEND_LOG])),
    )
    .unwrap();
    for (k, a) in [
        (json!(["attach"]), json!([RECIPIENT])),
        (json!(["create"]), json!([])),
    ] {
        let e = h
            .run_as_system("checkDeliveries", &entry(k, a))
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.mails_mismatch");
    }
}

#[test]
fn a_prepared_mailing_has_as_many_mails_as_rows() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.put("mx", "r-mail", MAIL, json!({ "campaign": id }));
    let e = h
        .job(|| {
            h.order_as_system(&json!([{ "op": "attach", "id": "mx", "type": RECIPIENT,
                "values": { "mailingId": id, "line": 99 } }]))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.mails_mismatch");
    assert_eq!(err_params(&e)["mails"], json!(4));
}

#[test]
fn a_step_of_discarding_leaves_an_approved_mailing_alone() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    // discarding that came in together with the approval
    h.edit(&id, |o| {
        o.parts.insert(
            DISCARDING.into(),
            json!({ "then": "draft", "phase": "cancel", "portion": 0 })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    h.as_("acct-drone");
    let r = h.run("stepDiscard", &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], json!(false));
    assert!(!h.carries(&id, DISCARDING));
    assert!(h.carries(&id, APPROVED));
    assert_eq!(recipients_of(&h, &id).len(), 3);
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    assert!(h.calls_of("mail:deleteCampaign").is_empty());
    h.as_("acct-author");
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.approved");
}

#[test]
fn discarding_with_delete_takes_list_progress_and_campaign() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(30));
    let e = h
        .client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.has_deliveries");
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(!h.exists(&id));
    assert!(h.of_type(LIST).is_empty());
    assert!(h.of_type(PROGRESS).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert!(h.of_type(MAIL).is_empty());
}

#[test]
fn discarding_cancels_releases_deletes_the_mails_and_then_the_campaign() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(60));
    // cancelled mails the campaign still counts in its send window
    for m in recipients_of(&h, &id) {
        h.edit(&m, |o| {
            let a = o.parts.get_mut(MAIL).unwrap();
            a.insert("inWindow".into(), json!(true));
            a.insert("sendStatus".into(), json!("cancelled"));
        });
    }
    h.calls.borrow_mut().clear();
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    let mut phases = Vec::new();
    loop {
        let r = h.run("stepDiscard", &json!({ "id": id })).unwrap();
        phases.push(r["phase"].as_str().unwrap().to_string());
        if r["more"] != json!(true) {
            break;
        }
    }
    // more than 50 to release: released while the prepared mails are there; the last 10 once no
    // other mail is open, which deletes the campaign as well
    assert_eq!(
        phases,
        ["release", "release", "mails", "mails", "mails", "done"]
    );
    let calls: Vec<String> = h
        .calls
        .borrow()
        .iter()
        .filter(|(op, _)| op.contains("Campaign"))
        .map(|(op, p)| {
            if p.get("probe").is_some() {
                format!("{op}?")
            } else {
                op.clone()
            }
        })
        .collect();
    assert_eq!(
        calls,
        [
            "mail:cancelCampaign",
            "mail:deleteCampaign?",
            "mail:deleteCampaign",
            "mail:deleteCampaign?",
            "mail:deleteCampaign",
            "mail:deleteCampaign?",
            "mail:deleteCampaign?",
            "mail:deleteCampaign?",
            "mail:deleteCampaign?",
        ]
    );
    assert!(recipients_of(&h, &id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_few_mails_in_the_window_are_released_after_the_others_are_deleted() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(10));
    for m in recipients_of(&h, &id).iter().take(3) {
        h.edit(m, |o| {
            let a = o.parts.get_mut(MAIL).unwrap();
            a.insert("inWindow".into(), json!(true));
            a.insert("sendStatus".into(), json!("cancelled"));
        });
    }
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    // releasing the last of them would make mail delete the campaign, which it refuses while
    // the other mails are open: those go first
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(recipients_of(&h, &id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_held_mail_while_releasing_is_tried_again_later() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    for m in recipients_of(&h, &id) {
        h.edit(&m, |o| {
            let a = o.parts.get_mut(MAIL).unwrap();
            a.insert("inWindow".into(), json!(true));
            a.insert("sendStatus".into(), json!("cancelled"));
        });
    }
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    h.answer(
        "mail:deleteCampaign",
        Err(
            json!({ "error_id": "lock.held", "description": "held", "params": {}, "status": 409 })
                .to_string(),
        ),
    );
    let e = h.run("stepDiscard", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("cancel"));
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(recipients_of(&h, &id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
}

#[test]
fn discarding_without_a_campaign() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    for c in h.of_type(CAMPAIGN) {
        h.k.borrow_mut().objects.remove(&c);
    }
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_campaign_in_use_is_not_deleted() {
    let h = Fake::new();
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    let id = prepared(&h, &mailing_params(), &csv);
    h.as_("acct-drone");
    let e = h
        .job(|| {
            h.call_as_system(
                "mail:deleteCampaign",
                &json!({ "mailbox": "mb1", "campaign": id }),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_in_use");
    let p = err_params(&e);
    for k in ["open", "sent", "failed", "more", "until"] {
        assert!(p.get(k).is_some(), "{k}");
    }
}

// ---------- preview and progress ----------

#[test]
fn preview_builds_one_mail_and_stores_nothing() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let r = h
        .run("preview", &json!({ "id": id, "row": { "to": "x@example.org", "cc": "", "vorname": "Xaver", "nachname": "Y", "funktion": "", "datum": "1" } }))
        .unwrap();
    assert!(r["subject"].as_str().unwrap().contains("Xaver"));
    assert!(h.of_type(MAIL).is_empty());
    let csv = String::from_utf8(ex("recipients.csv")).unwrap();
    accept(&h, &id, &csv).unwrap();
    let r = h.run("preview", &json!({ "id": id, "line": 3 })).unwrap();
    assert!(r["subject"].as_str().unwrap().contains("Bob"));
}

// ---------- upgrade ----------

#[test]
fn the_upgrade_brings_older_mailings_into_the_new_form() {
    let h = Fake::new();
    // a finished mailing of 0.3.0
    h.put(
        "old1",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "old", "subject": "s", "body": "b", "status": "approved", "rows": 2, "handedSeq": 2, "generator": "g1", "handedAt": "2026-12-01T00:00:00Z" }),
    );
    // a draft with its list as content and rows
    h.put(
        "old2",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "draft", "subject": "s", "body": "b", "status": "draft", "rows": 2, "toColumns": ["to"], "listOptions": "{\"format\":\"csv\"}", "dispatcher": "acct-approver" }),
    );
    h.edit("old2", |o| {
        o.content = Some((
            b"to\na@example.org\n".to_vec(),
            "text/csv".into(),
            "list.csv".into(),
        ));
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
    for i in 0..2 {
        h.put(
            &format!("d{i}"),
            MODULE_ROOM,
            DELIVERY,
            json!({ "mailingId": "old2", "line": i + 2 }),
        );
    }
    let mut more = true;
    let mut state = Value::Null;
    while more {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        more = r["more"] == json!(true);
        state = r["state"].clone();
    }
    assert_eq!(h.attrs("old1", CLOSED)["reason"], json!("sent"));
    // no mailing keeps `status`: mail would ask it for an approval when it sends
    for m in h.of_type(MAILING) {
        assert!(h.attrs(&m, MAILING).get("status").is_none(), "{m}");
    }
    assert_eq!(h.attrs("old1", MAILING)["rows"], 2);
    assert!(h.view("old1").unwrap()["frozen"] == json!(true));
    assert!(!h.carries("old1", task::TASK));
    assert_eq!(h.generator_requests.borrow().len(), 1);
    assert!(h.of_type(DELIVERY).is_empty());
    assert!(h.attrs("old2", MAILING).get("status").is_none());
    assert!(h.carries("old2", PREPARING));
    // the preparation names the carrier; no order both empties and sets it
    assert_eq!(h.attrs("old2", MAILING)["dispatcher"], json!(CARRIER));
    assert!(!h.hook_runs.borrow().iter().any(|(op, p)| {
        op == "checkMailing"
            && p["id"] == json!("old2")
            && p.pointer(&format!("/op/types/{MAILING}"))
                .and_then(|v| v.get("dispatcher"))
                == Some(&Value::Null)
    }));
    let list = h.view("old2").unwrap()["references"]["list"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(h.content_as_system(&list).unwrap(), b"to\na@example.org\n");
}

#[test]
fn the_upgrade_waits_for_a_hand_over_of_the_older_version() {
    let h = Fake::new();
    h.put(
        "old1",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "old", "subject": "s", "body": "b", "status": "approved", "rows": 5, "handedSeq": 2 }),
    );
    let e = h
        .run_as_system("upgradeStock", &json!({ "on": "upgrade" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.upgrade_pending");
    assert!(!h.carries("old1", CLOSED));
}

#[test]
fn a_portion_the_drone_repeats_is_not_done_twice() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(r["portion"], 1);
    let r = h
        .run("stepPrepare", &json!({ "id": id, "tx": "", "portion": 2 }))
        .unwrap();
    assert!(r.get("repeated").is_none());
    assert_eq!(r["portion"], 2);
    assert_eq!(recipients_of(&h, &id).len(), 50);
    // the answer of portion 2 was lost: the drone calls it again
    let r = h
        .run("stepPrepare", &json!({ "id": id, "tx": "", "portion": 2 }))
        .unwrap();
    assert_eq!(r["repeated"], json!(true));
    assert_eq!(recipients_of(&h, &id).len(), 50);
    // after a break the drone starts a new run without tx: portion 1 again
    let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(r["portion"], 1);
    assert_eq!(r["more"], json!(false));
    assert_eq!(recipients_of(&h, &id).len(), 60);
    // the cleanup op takes the error as the drone gives it
    let r = h
        .run(
            "failStep",
            &json!({ "id": id, "kind": "failed", "error": { "id": "x.y", "message": "m" } }),
        )
        .unwrap();
    assert_eq!(r["rolledBack"], json!(false));
}

// ---------- smaller findings ----------

fn module_ts() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm/module.ts")).unwrap()
}

fn profile_rows(module: &str, name: &str) -> Vec<String> {
    let p = &module[module.find(&format!("name: \"{name}\"")).unwrap()..];
    let p = &p[..p.find("] },").unwrap()];
    p.lines()
        .filter(|l| l.contains("sign:"))
        .map(String::from)
        .collect()
}

#[test]
fn author_and_approver_hold_only_the_rights_of_their_steps() {
    let module = module_ts();
    let author = profile_rows(&module, "author");
    let row = |rows: &[String], t: &str| {
        rows.iter()
            .filter(|r| r.contains(&format!("\"{t}\"")))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(row(&author, PREPARING).len(), 1);
    assert!(row(&author, PREPARING)[0].contains("art: [\"delete\"]"));
    assert!(row(&author, DISCARDING)[0].contains("art: [\"create\"]"));
    let approver = profile_rows(&module, "approver");
    assert!(row(&approver, HANDOVER).is_empty());
}

#[test]
fn discarding_to_delete_needs_the_right_to_delete() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.deny("acct-author", &format!("delete@{MAILING}"));
    let e = h
        .run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
}

#[test]
fn every_status_of_the_module_passes_the_kernel() {
    for id in [
        "rights.denied",
        "massmail.not_a_mailing",
        "massmail.mails_mismatch",
        "massmail.too_many_open",
        "massmail.not_closed",
        "massmail.bad_template",
        "massmail.whatever",
    ] {
        assert!(STATUSES.contains(&status(id)), "{id}");
    }
    assert_eq!(status("rights.denied"), 404);
}

#[test]
fn the_hand_over_skips_a_mail_that_has_its_log_already() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    let mails = recipients_of(&h, &id);
    h.edit(&mails[0], |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "sent" }).as_object().cloned().unwrap(),
        );
        o.frozen = true;
    });
    hand_over_all(&h, &id);
    assert!(!h.carries(&mails[0], SEND_ORDER));
    assert!(h.carries(&mails[1], SEND_ORDER));
    assert!(h.carries(&mails[2], SEND_ORDER));
}

#[test]
fn an_input_gone_makes_the_mailing_changed() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.k.borrow_mut().objects.remove("lh1");
    h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "prepare_again");
}

#[test]
fn a_list_of_exactly_the_short_rows_is_prepared_within_accept() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let r = accept(&h, &id, &list_of(prepare::SHORT_ROWS)).unwrap();
    assert_eq!(r["prepared"], json!(true));
    assert_eq!(state_of(&h, &id), "checked");
}

#[test]
fn a_failed_short_way_still_takes_the_list_in() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.edit("mb1", |o| {
        let a = o.parts.get_mut(MAILBOX).unwrap();
        for k in ["sendFrom", "smtpAccount", "account"] {
            a.remove(k);
        }
    });
    let r = accept(&h, &id, &list_of(3)).unwrap();
    assert_eq!(r["prepared"], json!(false));
    assert!(h.carries(&id, PREPARING));
    assert_eq!(h.of_type(LIST).len(), 1);
    assert!(recipients_of(&h, &id).is_empty());
}

#[test]
fn a_list_linked_directly_is_prepared() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let up = h.upload(list_of(3).as_bytes());
    h.client_order(json!([
        { "op": "create", "ref": "l", "room": "r1", "types": { LIST: { "name": "list.csv", "mailingId": id } } },
        { "op": "content", "id": "l", "ticket": up, "mediaType": "text/csv", "filename": "list.csv" },
        { "op": "link", "reference": LINK_LIST, "from": id, "to": "l" }
    ]))
    .unwrap();
    assert!(h.carries(&id, PREPARING));
    prepare_all(&h, &id);
    assert_eq!(state_of(&h, &id), "checked");
    assert_eq!(recipients_of(&h, &id).len(), 3);
}

#[test]
fn a_mailbox_unlinked_from_a_checked_mailing_makes_it_changed() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.client_order(json!([{ "op": "unlink", "id": id, "end": "mailbox" }]))
        .unwrap();
    assert_eq!(state_of(&h, &id), "changed");
    assert_eq!(task_of(&h, &id).unwrap().0, "prepare_again");
}

/// A mailing sent and closed, not yet confirmed.
fn closed_mailing(h: &Fake) -> String {
    let id = prepared(h, &mailing_params(), &list_of(2));
    approve(h, &id, 2).unwrap();
    hand_over_all(h, &id);
    h.send_all(&[]);
    h.run_as_system("watch", &json!({})).unwrap();
    h.as_("acct-author");
    assert!(h.carries(&id, CLOSED));
    id
}

#[test]
fn a_mailing_that_cannot_be_frozen_does_not_stop_the_others() {
    let h = Fake::new();
    let stuck = closed_mailing(&h);
    let fine = closed_mailing(&h);
    for id in [&stuck, &fine] {
        h.run("confirmClose", &json!({ "id": id })).unwrap();
    }
    h.edit(&stuck, |o| {
        o.parts.insert(
            PREPARING_FAILURE.into(),
            json!({ "error": "x" }).as_object().cloned().unwrap(),
        );
    });
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert_eq!(r["unfreezable"], 1);
    assert!(h.view(&fine).unwrap()["frozen"] == json!(true));
    assert!(h.view(&stuck).unwrap()["frozen"] == json!(false));
}

#[test]
fn watch_visits_only_mailings_with_work() {
    let h = Fake::new();
    closed_mailing(&h);
    // closed, its task in step, not confirmed: nothing to do
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["visited"], 0);
}

#[test]
fn discarding_attached_to_delete_needs_the_right_to_delete() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.deny("acct-author", &format!("delete@{MAILING}"));
    let e = h
        .client_order(json!([{ "op": "attach", "id": id, "type": DISCARDING, "values": { "then": "delete" } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    h.client_order(
        json!([{ "op": "attach", "id": id, "type": DISCARDING, "values": { "then": "draft" } }]),
    )
    .unwrap();
}

#[test]
fn the_short_way_passes_on_errors_that_are_not_the_modules() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.answer(
        "mail:compose",
        Err(json!({ "error_id": "mail.campaign_busy", "description": "busy", "params": {}, "status": 409 })
            .to_string()),
    );
    let e = accept(&h, &id, &list_of(3)).unwrap_err();
    assert_eq!(err_id(&e), "mail.campaign_busy");
    assert!(h.of_type(LIST).is_empty());
}

#[test]
fn the_task_goes_also_with_ends_the_carrier_cannot_read() {
    let h = Fake::new();
    let id = closed_mailing(&h);
    h.put("grp1", "r-other", "base:Group", json!({ "name": "g" }));
    h.edit(&id, |o| {
        o.refs.insert("escalateTo".into(), vec!["grp1".into()]);
    });
    h.unreadable.borrow_mut().insert("grp1".into());
    h.run("confirmClose", &json!({ "id": id })).unwrap();
    assert!(!h.carries(&id, task::TASK));
}

#[test]
fn the_campaign_is_deleted_only_when_no_mail_of_it_is_open() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    // a mail of the campaign that is not one of the prepared mails, sent and not frozen yet: it
    // is mail's until it freezes
    h.put(
        "mx",
        "r-mail",
        MAIL,
        json!({ "campaign": id, "queueMailbox": "mb1" }),
    );
    h.edit("mx", |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "sent" }).as_object().cloned().unwrap(),
        );
    });
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    let e = loop {
        match h.run("stepDiscard", &json!({ "id": id })) {
            Ok(r) if r["more"] == json!(true) => continue,
            Ok(r) => panic!("{r}"),
            Err(e) => break e,
        }
    };
    assert_eq!(err_id(&e), "massmail.campaign_open");
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("mails"));
    assert!(recipients_of(&h, &id).is_empty());
    let deletes = |h: &Fake| {
        h.calls_of("mail:deleteCampaign")
            .iter()
            .filter(|c| c.get("probe").is_none())
            .count()
    };
    let before = deletes(&h);
    // once it is withdrawn, the campaign goes
    h.edit("mx", |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "withdrawn" })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert_eq!(deletes(&h), before + 1);
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

// ---------- hand-over and ending ----------

#[test]
fn mails_sent_between_portions_of_the_hand_over_do_not_disturb_it() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(60));
    approve(&h, &id, 60).unwrap();
    h.as_("acct-drone");
    h.run("stepHandOver", &json!({ "id": id })).unwrap();
    let first = h.send_all(&[]);
    assert!(first > 0 && first < 60);
    hand_over_all(&h, &id);
    assert!(!h.carries(&id, HANDOVER));
    assert_eq!(h.send_all(&[]), 60 - first);
    h.run_as_system("watch", &json!({})).unwrap();
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["sent"], 60);
    assert_eq!(c["handed"], 60);
}

#[test]
fn a_stop_during_the_hand_over_pauses_and_the_hand_over_goes_on() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(60));
    approve(&h, &id, 60).unwrap();
    h.as_("acct-drone");
    h.run("stepHandOver", &json!({ "id": id })).unwrap();
    h.as_("acct-approver");
    h.run("stop", &json!({ "id": id })).unwrap();
    assert_eq!(h.calls_of("mail:pauseCampaign").len(), 1);
    hand_over_all(&h, &id);
    assert_eq!(h.of_type(SEND_ORDER).len(), 60);
    assert_eq!(h.send_all(&[]), 0, "paused");
    h.as_("acct-approver");
    h.run("resume", &json!({ "id": id })).unwrap();
    assert_eq!(h.send_all(&[]), 60);
}

#[test]
fn a_step_of_ending_can_be_repeated() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(9));
    approve(&h, &id, 9).unwrap();
    hand_over_all(&h, &id);
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepCancel", &json!({ "id": id })).unwrap();
    assert_eq!(r["portion"], 1);
    // the answer was lost: the drone repeats portion 2
    for _ in 0..2 {
        let r = h
            .run("stepCancel", &json!({ "id": id, "portion": 2 }))
            .unwrap();
        assert_eq!(r["portion"], 2);
    }
    // a refusal of mail writes nothing; the next call goes on
    h.answer(
        "mail:cancelCampaign",
        Err(json!({ "error_id": "mail.campaign_busy", "description": "busy", "params": {}, "status": 409 })
            .to_string()),
    );
    assert_eq!(
        err_id(&h.run("stepCancel", &json!({ "id": id })).unwrap_err()),
        "mail.campaign_busy"
    );
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert_eq!(h.attrs(&id, CLOSED)["cancelled"], 9);
    let again = h
        .run("stepCancel", &json!({ "id": id, "portion": 9 }))
        .unwrap();
    assert_eq!(again["more"], json!(false));
    assert_eq!(h.attrs(&id, CLOSED)["cancelled"], 9);
}

#[test]
fn a_list_is_taken_in_after_a_failed_preparation() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    // the kernel gave up on the preparation before any mail was made
    h.edit(&id, |o| {
        o.parts.insert(
            PREPARING_FAILURE.into(),
            json!({ "error": "module.timeout" })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    assert_eq!(state_of(&h, &id), "prepare_failed");
    let r = accept(&h, &id, &list_of(3)).unwrap();
    // the new list is taken in and the preparation starts afresh; while the failure hangs (the
    // kernel alone takes it off), nothing is prepared and nothing is said to be
    assert_eq!(r["prepared"], json!(false));
    assert_eq!(h.of_type(LIST).len(), 1, "the old list is gone");
    assert_eq!(h.attrs(&id, PREPARING)["done"], json!(0));
    assert!(recipients_of(&h, &id).is_empty());
    // once the kernel took the failure off, the drone prepares the new list
    h.edit(&id, |o| {
        o.parts.remove(PREPARING_FAILURE);
    });
    prepare_all(&h, &id);
    assert_eq!(recipients_of(&h, &id).len(), 3);
    assert_eq!(state_of(&h, &id), "checked");
}

#[test]
fn a_closed_mailing_counts_its_rows_and_freezes_them_with_it() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    approve(&h, &id, 1).unwrap();
    hand_over_all(&h, &id);
    h.send_all(&[]);
    h.run_as_system("watch", &json!({})).unwrap();
    h.as_("acct-author");
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["mails"], 1);
    assert_eq!(c["sent"], 1);
    assert_eq!(c["skippedRows"], 2);
    assert_eq!(c["errorRows"], 0);
    h.run("confirmClose", &json!({ "id": id })).unwrap();
    h.run_as_system("watch", &json!({})).unwrap();
    assert!(h.view(&id).unwrap()["frozen"] == json!(true));
    for r in rows_of(&h, &id) {
        assert!(h.view(&r).unwrap()["frozen"] == json!(true));
    }
}

// ---------- calls of mail that stand while the operation fails ----------

/// The mails at `mail` of a mailing's campaign, with or without a row.
fn campaign_mails(h: &Fake, id: &str) -> Vec<String> {
    h.of_type(MAIL)
        .into_iter()
        .filter(|m| h.attrs(m, MAIL).get("campaign") == Some(&json!(id)))
        .collect()
}

#[test]
fn an_unskip_whose_order_fails_leaves_no_mail_at_mail() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let before = campaign_mails(&h, &id);
    // the order fails: the job with the call of mail is undone as a whole
    *h.order_fails.borrow_mut() = 1;
    let e = h
        .run("unskip", &json!({ "id": id, "line": 4 }))
        .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert_eq!(campaign_mails(&h, &id), before);
    assert_eq!(
        h.attrs(&rows_of(&h, &id)[1], ROW)["skipped"],
        json!("column")
    );
    let r = h.run("unskip", &json!({ "id": id, "line": 4 })).unwrap();
    assert_eq!(r["changed"], json!(true));
    assert_eq!(campaign_mails(&h, &id).len(), before.len() + 1);
    assert_eq!(h.attrs(&id, PREPARED)["skippedRows"], 0);
}

#[test]
fn a_portion_whose_order_fails_is_repeated_without_a_second_mail() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(30)).unwrap();
    h.as_("acct-drone");
    *h.order_fails.borrow_mut() = 1;
    let e = h.run("stepPrepare", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert!(campaign_mails(&h, &id).is_empty());
    prepare_all(&h, &id);
    assert_eq!(campaign_mails(&h, &id).len(), 30);
    assert_eq!(recipients_of(&h, &id).len(), 30);
    assert_eq!(state_of(&h, &id), "checked");
    approve(&h, &id, 30).unwrap();
}

#[test]
fn a_mail_left_without_its_row_is_stored_again() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    // the mail of line 2, left at mail without its row (as an older version could leave it)
    let m = recipients_of(&h, &id)
        .into_iter()
        .find(|m| h.attrs(m, RECIPIENT)["line"] == 2)
        .unwrap();
    let mut o = h.k.borrow().objects[&m].clone();
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    assert!(!h.exists(&m));
    o.parts.remove(RECIPIENT);
    h.k.borrow_mut().objects.insert(m.clone(), o);
    h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert!(!h.exists(&m));
    assert_eq!(campaign_mails(&h, &id).len(), 2);
    assert_eq!(recipients_of(&h, &id).len(), 2);
}

#[test]
fn discarding_deletes_a_mail_stored_without_its_row() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    h.put(
        "orph",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": id, "campaignKey": "4", "campaignSlot": format!("{id}|4"), "queueMailbox": "mb1", "sendStatus": "draft" }),
    );
    assert_eq!(campaign_mails(&h, &id).len(), 2);
    h.run("discard", &json!({ "id": id, "then": "prepare" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(campaign_mails(&h, &id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    // prepared anew, and approved
    prepare_all(&h, &id);
    assert_eq!(campaign_mails(&h, &id).len(), 1);
    h.as_("acct-author");
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    approve(&h, &id, 1).unwrap();
}

#[test]
fn a_key_mail_holds_for_another_row_is_refused() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    let other = recipients_of(&h, &id)
        .into_iter()
        .find(|m| h.attrs(m, RECIPIENT)["line"] == 3)
        .unwrap();
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    // mail answers a mail that carries the row of line 3 for the key of line 2
    h.answer(
        "mail:compose",
        Ok(json!({ "mail": other, "existing": true, "sendStatus": "draft" })),
    );
    let e = h
        .run("unskip", &json!({ "id": id, "line": 2 }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.key_taken");
    // a mail that carries this very row already is done
    let r = h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(true));
    let mine = recipients_of(&h, &id)
        .into_iter()
        .find(|m| h.attrs(m, RECIPIENT)["line"] == 2)
        .unwrap();
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    h.put("mz", MAIL_ROOM, MAIL, json!({ "campaign": id }));
    h.edit("mz", |o| {
        o.parts.insert(
            RECIPIENT.into(),
            json!({ "mailingId": id, "line": 2 })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    assert!(!h.exists(&mine));
    h.answer(
        "mail:compose",
        Ok(json!({ "mail": "mz", "existing": true, "sendStatus": "draft" })),
    );
    let r = h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(true));
    assert_eq!(h.attrs("mz", RECIPIENT)["line"], 2);
}

// ---------- approving what was seen ----------

#[test]
fn the_approval_names_the_fingerprint_it_saw() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let seen = h.run("progress", &json!({ "id": id })).unwrap()["prepared"]["fingerprint"].clone();
    assert!(seen.is_string());
    assert_eq!(
        h.run("preview", &json!({ "id": id })).unwrap()["fingerprint"],
        seen
    );
    // left out and taken in again: the same number, other mails
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    let between = h.attrs(&id, PREPARED)["fingerprint"].clone();
    assert_ne!(between, seen);
    h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    let now = h.attrs(&id, PREPARED)["fingerprint"].clone();
    assert_ne!(now, seen);
    assert_ne!(now, between);
    h.as_("acct-approver");
    let e = h
        .run(
            "approve",
            &json!({ "id": id, "count": 3, "fingerprint": seen }),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.fingerprint_mismatch");
    h.run(
        "approve",
        &json!({ "id": id, "count": 3, "fingerprint": now }),
    )
    .unwrap();
}

#[test]
fn an_old_count_after_a_skip_is_refused() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    let e = approve(&h, &id, 3).unwrap_err();
    assert_eq!(err_id(&e), "massmail.count_mismatch");
    assert_eq!(err_params(&e)["expected"], json!(2));
    approve(&h, &id, 2).unwrap();
}

#[test]
fn skip_and_unskip_again_change_nothing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    // a line with a mail is taken in already
    let r = h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(false));
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    let fp = h.attrs(&id, PREPARED)["fingerprint"].clone();
    let r = h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(false));
    assert_eq!(h.attrs(&id, PREPARED)["fingerprint"], fp);
    h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    let fp = h.attrs(&id, PREPARED)["fingerprint"].clone();
    let r = h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert_eq!(r["changed"], json!(false));
    assert_eq!(h.attrs(&id, PREPARED)["fingerprint"], fp);
    assert_eq!(recipients_of(&h, &id).len(), 3);
    // two builds of a row get two message ids, also within the same moment
    let ids: Vec<String> = h
        .calls_of("mail:compose")
        .iter()
        .map(|c| c["original"]["ticket"].as_str().unwrap().to_string())
        .map(|t| {
            let m = String::from_utf8(h.k.borrow().uploads[&t].clone()).unwrap();
            m.split("\r\n")
                .find(|l| l.to_ascii_lowercase().starts_with("message-id:"))
                .unwrap()
                .to_string()
        })
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn skip_and_unskip_are_refused_while_preparing_discarding_or_changed() {
    let h = Fake::new();
    // preparing
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(30)).unwrap();
    for op in ["skip", "unskip"] {
        let e = h.run(op, &json!({ "id": id, "line": 2 })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.not_checked", "{op}");
    }
    prepare_all(&h, &id);
    // changed
    h.client_order(
        json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Other" } } }]),
    )
    .unwrap();
    for op in ["skip", "unskip"] {
        let e = h.run(op, &json!({ "id": id, "line": 2 })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.changed", "{op}");
    }
    // discarding
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    for op in ["skip", "unskip"] {
        let e = h.run(op, &json!({ "id": id, "line": 2 })).unwrap_err();
        assert_eq!(err_id(&e), "massmail.not_checked", "{op}");
    }
}

/// A mailing of an older version with `status`, linked to mb1, and `queued` mails of its campaign
/// at mail with the order to send.
fn legacy_with_queued(h: &Fake, id: &str, status: &str, queued: usize) {
    h.put(
        id,
        MODULE_ROOM,
        MAILING,
        json!({ "name": id, "subject": "s", "body": "b", "status": status, "rows": queued, "handedSeq": queued }),
    );
    h.edit(id, |o| {
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
    h.put(
        &format!("{id}-c"),
        MAIL_ROOM,
        CAMPAIGN,
        json!({ "mailing": id, "queueMailbox": "mb1" }),
    );
    for i in 0..queued {
        let m = format!("{id}-m{i}");
        h.put(
            &m,
            MAIL_ROOM,
            MAIL,
            json!({ "campaign": id, "campaignKey": i.to_string(), "queueMailbox": "mb1", "sendStatus": "queued" }),
        );
        h.edit(&m, |o| {
            o.parts.insert(SEND_ORDER.into(), Map::new());
        });
    }
}

/// The lifecycle hook alone, section by section; answers its last state.
fn upgrade_only(h: &Fake) -> Value {
    let mut state = Value::Null;
    for _ in 0..10_000 {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        state = r["state"].clone();
        if r["more"] != json!(true) {
            return state;
        }
    }
    panic!("the upgrade does not end");
}

/// The mailings of an older version not brought over yet, by id, with their reason.
fn still_waiting(h: &Fake) -> Value {
    let mut out: Vec<Value> = h
        .of_type(MAILING)
        .into_iter()
        .filter(|m| h.attrs(m, MAILING).get("status").is_some())
        .map(|m| json!({ "id": m, "reason": h.attrs(&m, MAILING).get("upgradeWaiting") }))
        .collect();
    out.sort_by_key(|w| w["id"].as_str().unwrap_or_default().to_string());
    Value::Array(out)
}

/// The upgrade, then `watchUpgrade` every five minutes for a while (a run that fails is the
/// run lost); answers `{waiting}`: the mailings still not brought over, with their reason.
fn upgrade_all(h: &Fake) -> Value {
    upgrade_only(h);
    for _ in 0..60 {
        if still_waiting(h) == json!([]) {
            break;
        }
        h.advance(upgrade::WATCH_TURN_SECS);
        let _ = h.run_as_system("watchUpgrade", &json!({}));
    }
    json!({ "waiting": still_waiting(h) })
}

#[test]
fn the_upgrade_withdraws_what_a_mailing_not_approved_still_has_queued() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 3);
    legacy_with_queued(&h, "od", "draft", 2);
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    for id in ["oc", "od"] {
        assert!(h.attrs(id, MAILING).get("status").is_none(), "{id}");
    }
    assert!(h.view("oc").unwrap()["frozen"] == json!(true));
    // nothing held back goes out
    assert_eq!(h.send_all(&[]), 0);
    let cancels: Vec<String> = h
        .calls_of("mail:cancelCampaign")
        .iter()
        .map(|c| c["campaign"].as_str().unwrap().to_string())
        .collect();
    assert!(cancels.contains(&"oc".to_string()) && cancels.contains(&"od".to_string()));
    // the cancelled campaigns are gone: a new preparation starts its own
    assert!(h.of_type(CAMPAIGN).is_empty());
}

#[test]
fn a_draft_of_an_older_version_is_prepared_approved_and_sent_after_the_upgrade() {
    for queued in [0, 2] {
        let h = Fake::new();
        legacy_with_queued(&h, "od", "draft", queued);
        if queued == 0 {
            // no campaign at mail: nothing to cancel, and none created
            h.k.borrow_mut().objects.remove("od-c");
        }
        h.edit("od", |o| {
            o.content = Some((
                b"to\na@example.org\nb@example.org\n".to_vec(),
                "text/csv".into(),
                "list.csv".into(),
            ));
            let a = o.parts.get_mut(MAILING).unwrap();
            a.insert("toColumns".into(), json!(["to"]));
            a.insert("listOptions".into(), json!("{\"format\":\"csv\"}"));
        });
        upgrade_all(&h);
        assert_eq!(h.calls_of("mail:cancelCampaign").is_empty(), queued == 0);
        assert!(h.attrs("od", MAILING).get("status").is_none());
        prepare_all(&h, "od");
        assert_eq!(state_of(&h, "od"), "checked", "{queued}");
        approve(&h, "od", 2).unwrap();
        hand_over_all(&h, "od");
        // the two new mails go out, none of the old ones
        assert_eq!(h.send_all(&[]), 2);
    }
}

#[test]
fn a_mail_of_an_older_version_without_a_mailbox_keeps_the_status() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 1);
    // one more mail of the campaign that names no mailbox
    h.put(
        "oc-x",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": "oc", "sendStatus": "queued" }),
    );
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"][0]["id"], json!("oc"));
    assert_eq!(state["waiting"][0]["reason"], json!("no_mailbox:oc-x"));
    assert_eq!(h.attrs("oc", MAILING)["status"], json!("cancelled"));
    assert_eq!(
        h.attrs("oc", MAILING)["upgradeWaiting"],
        json!("no_mailbox:oc-x")
    );
    // once mail withdrew it, the hourly check brings the mailing over
    h.edit("oc-x", |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "withdrawn" })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    let r = h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(r["migrated"], 1);
    assert!(h.attrs("oc", MAILING).get("status").is_none());
    assert!(h.attrs("oc", MAILING).get("upgradeWaiting").is_none());
}

#[test]
fn the_hourly_check_tries_the_waiting_mailings_in_turn() {
    let h = Fake::new();
    for id in ["oa", "ob", "oc"] {
        legacy_with_queued(&h, id, "approved", 1);
    }
    upgrade_all(&h);
    let at = |h: &Fake, id: &str| h.attrs(id, MAILING)["upgradeWaitingAt"].clone();
    // one per run, in turn by the hour: within three hours every one is tried
    let mut tried = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let before: Vec<Value> = ["oa", "ob", "oc"].iter().map(|id| at(&h, id)).collect();
        h.advance(upgrade::WATCH_TURN_SECS);
        let r = h.run_as_system("watchUpgrade", &json!({})).unwrap();
        assert_eq!(r["waiting"], 3);
        let now: Vec<&str> = ["oa", "ob", "oc"]
            .iter()
            .zip(&before)
            .filter(|(id, b)| at(&h, id) != **b)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(now.len(), upgrade::WATCH_MAILINGS);
        tried.extend(now);
    }
    assert_eq!(tried.len(), 3);
    assert_eq!(h.send_all(&[]), 3);
    let mut migrated = 0;
    for _ in 0..3 {
        h.advance(upgrade::WATCH_TURN_SECS);
        migrated += h.run_as_system("watchUpgrade", &json!({})).unwrap()["migrated"]
            .as_u64()
            .unwrap();
    }
    assert_eq!(migrated, 3);
}

#[test]
fn a_mailing_withdrawn_in_several_sections_keeps_its_status_until_then() {
    let h = Fake::new();
    *h.cancel_section.borrow_mut() = 1;
    legacy_with_queued(&h, "oc", "cancelled", 25);
    // the upgrade leaves it to watchUpgrade, whose first run withdraws 20 and keeps the status
    let state = upgrade_only(&h);
    assert_eq!(state["waiting"][0]["reason"], json!(upgrade::PENDING));
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(h.attrs("oc", MAILING)["status"], json!("cancelled"));
    assert_eq!(
        h.attrs("oc", MAILING)["upgradeWaiting"],
        json!("cancelling")
    );
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    assert!(h.attrs("oc", MAILING).get("status").is_none());
    assert_eq!(h.send_all(&[]), 0);
}

#[test]
fn an_approved_mailing_still_sending_keeps_its_status_until_its_mails_are_out() {
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "approved", 3);
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"][0]["id"], json!("oa"));
    assert_eq!(h.attrs("oa", MAILING)["status"], json!("approved"));
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    // nothing works on it meanwhile, and it tells why
    let p = h.run("progress", &json!({ "id": "oa" })).unwrap();
    assert_eq!(p["state"], json!("upgrade_pending"));
    assert!(
        p["upgradeWaiting"]["reason"]
            .as_str()
            .unwrap()
            .starts_with("queued:")
    );
    assert!(p["upgradeWaiting"]["at"].is_string());
    let e = h.run("preview", &json!({ "id": "oa" })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.upgrade_pending");
    assert_eq!(err_params(&e)["waiting"], p["upgradeWaiting"]);
    // its mails go out as approved; the hourly check brings it over then
    assert_eq!(h.send_all(&[]), 3);
    let r = h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(r["migrated"], 1);
    assert!(h.attrs("oa", MAILING).get("status").is_none());
    assert_eq!(h.attrs("oa", CLOSED)["reason"], json!("sent"));
}

#[test]
fn the_module_never_writes_a_status() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    hand_over_all(&h, &id);
    assert!(h.attrs(&id, MAILING).get("status").is_none());
    assert_eq!(h.send_all(&[]), 3);
}

#[test]
fn the_probe_of_mail_reads_at_most_a_hundred_open_mails() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(120));
    let r = h
        .call_as_system(
            "mail:deleteCampaign",
            &json!({ "mailbox": "mb1", "campaign": id, "probe": true }),
        )
        .unwrap();
    assert_eq!(r["open"], json!(OPEN_READ));
    assert_eq!(r["more"], json!(true));
    assert_eq!(r["until"], Value::Null);
    assert_eq!(r["deletable"], json!(false));
}

#[test]
fn a_mail_left_with_another_message_is_stored_again() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    // a mail of the key of line 4 without its row, with another message
    h.put(
        "orph",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": id, "campaignKey": "4", "campaignSlot": format!("{id}|4"), "queueMailbox": "mb1", "sendStatus": "draft" }),
    );
    h.edit("orph", |o| {
        o.content = Some((
            b"From: x@example.org\r\nSubject: old\r\n\r\nold\r\n".to_vec(),
            "message/rfc822".into(),
            "mail.eml".into(),
        ));
    });
    h.run("unskip", &json!({ "id": id, "line": 4 })).unwrap();
    assert!(!h.exists("orph"));
    let mine = recipients_of(&h, &id)
        .into_iter()
        .find(|m| h.attrs(m, RECIPIENT)["line"] == 4)
        .unwrap();
    assert_ne!(mine, "orph");
    // one given the order to send already is never touched
    h.run("skip", &json!({ "id": id, "line": 4 })).unwrap();
    h.put(
        "sent",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": id, "campaignKey": "4", "campaignSlot": format!("{id}|4"), "queueMailbox": "mb1", "sendStatus": "queued" }),
    );
    h.edit("sent", |o| {
        o.parts.insert(SEND_ORDER.into(), Map::new());
    });
    let e = h
        .run("unskip", &json!({ "id": id, "line": 4 }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.key_taken");
    assert!(h.exists("sent"));
}

#[test]
fn skip_and_unskip_bring_the_task_in_step_in_their_own_order() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    // line 3 has no address: a faulty row, the author's task
    assert_eq!(task_of(&h, &id).unwrap().0, "fix_rows");
    // the order of skip writes the task too: the transaction hook that checks the task fits
    // the state runs on that order and passes
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "approve");
    assert_eq!(state_of(&h, &id), "checked");
    h.run("unskip", &json!({ "id": id, "line": 3 })).unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "fix_rows");
}

#[test]
fn a_row_taken_in_twice_at_one_moment_gets_two_message_ids() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    let ids = |h: &Fake| -> Vec<String> {
        h.calls_of("mail:compose")
            .iter()
            .filter(|c| c["key"] == json!("2"))
            .map(|c| {
                let t = c["original"]["ticket"].as_str().unwrap().to_string();
                let m = String::from_utf8(h.k.borrow().uploads[&t].clone()).unwrap();
                m.split("\r\n")
                    .find(|l| l.to_ascii_lowercase().starts_with("message-id:"))
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    *h.tick.borrow_mut() = 0;
    for _ in 0..2 {
        h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
        h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    }
    let all = ids(&h);
    assert_eq!(all.len(), 3);
    let mut unique = all.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3);
}

#[test]
fn the_upgrade_deletes_the_mails_that_never_went_out_and_then_the_campaign() {
    for status in ["draft", "cancelled"] {
        let h = Fake::new();
        legacy_with_queued(&h, "od", status, 1);
        // a draft and a failed mail of the campaign: nothing holds them, they keep the campaign
        for (m, s) in [("od-d", "draft"), ("od-f", "failed")] {
            h.put(
                m,
                MAIL_ROOM,
                MAIL,
                json!({ "campaign": "od", "queueMailbox": "mb1", "sendStatus": s }),
            );
        }
        let state = upgrade_all(&h);
        assert_eq!(state["waiting"], json!([]), "{status}");
        assert!(h.attrs("od", MAILING).get("status").is_none());
        assert_eq!(h.send_all(&[]), 0);
        if status == "draft" {
            // prepared anew with a new campaign
            assert!(!h.exists("od-d") && !h.exists("od-f"));
            assert!(h.of_type(CAMPAIGN).is_empty(), "{status}");
        } else {
            // closed: its mails stay as records at mail, under its cancelled campaign
            assert!(h.exists("od-d") && h.exists("od-f"));
            assert_eq!(h.attrs("od-c", CAMPAIGN)["cancelled"], json!(true));
            assert!(h.view("od").unwrap()["frozen"] == json!(true));
        }
    }
}

#[test]
fn a_mail_sent_but_not_frozen_keeps_a_draft_waiting_and_discard_tries_again() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 0);
    h.put(
        "od-s",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": "od", "queueMailbox": "mb1", "sendStatus": "sent" }),
    );
    h.edit("od-s", |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "sent" }).as_object().cloned().unwrap(),
        );
    });
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"][0]["reason"], json!("campaign:mb1"));
    // discard tries once more: still waiting
    let r = h
        .run("discard", &json!({ "id": "od", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("upgrade_pending"));
    assert_eq!(r["upgradeWaiting"]["reason"], json!("campaign:mb1"));
    // once mail froze the sent mail, discard brings the mailing over
    h.edit("od-s", |o| o.frozen = true);
    let r = h
        .run("discard", &json!({ "id": "od", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("draft"));
    let a = h.attrs("od", MAILING);
    assert!(a.get("status").is_none() && a.get("upgradeWaiting").is_none());
    assert!(h.of_type(CAMPAIGN).is_empty());
}

#[test]
fn an_error_of_the_modules_own_is_kept_as_the_reason() {
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "cancelled", 1);
    upgrade_only(&h);
    // mail answers no probe: the module's own error, kept as the reason
    h.answer("mail:deleteCampaign", Ok(json!({ "campaign": "x" })));
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(
        h.attrs("oa", MAILING)["upgradeWaiting"],
        json!("error:massmail.bad_answer")
    );
    assert!(h.attrs("oa", MAILING)["upgradeWaitingAt"].is_string());
    h.advance(upgrade::WATCH_TURN_SECS);
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert!(h.attrs("oa", MAILING).get("status").is_none());
}

#[test]
fn the_hourly_check_goes_on_in_turn_after_a_failed_call() {
    let h = Fake::new();
    // each with a mail queued in the way of an older version, which cancelling does not reach
    for id in ["oa", "ob"] {
        legacy_with_queued(&h, id, "cancelled", 0);
        h.put(
            &format!("{id}-q"),
            MAIL_ROOM,
            MAIL,
            json!({ "campaign": id, "queueMailbox": "mb1", "sendStatus": "queued" }),
        );
    }
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"].as_array().unwrap().len(), 2);
    // every call of mail for oa fails: the run of its hour is discarded, nothing is written;
    // the run of the next hour tries ob
    h.failing_campaigns.borrow_mut().insert("oa".into());
    let at = |id: &str| h.attrs(id, MAILING)["upgradeWaitingAt"].clone();
    let (mut failed, mut ran) = (0, 0);
    for _ in 0..2 {
        let (a, b) = (at("oa"), at("ob"));
        h.advance(upgrade::WATCH_TURN_SECS);
        match h.run_as_system("watchUpgrade", &json!({})) {
            Err(e) => {
                assert_eq!(err_id(&e), "lock.held");
                assert_eq!((at("oa"), at("ob")), (a, b));
                failed += 1;
            }
            Ok(r) => {
                assert_eq!(r["waiting"], 2);
                assert_eq!(at("oa"), a);
                assert_ne!(at("ob"), b);
                ran += 1;
            }
        }
    }
    assert_eq!((failed, ran), (1, 1));
    // once mail withdrew the mails and answers again, both come over
    for id in ["oa-q", "ob-q"] {
        h.edit(id, |o| {
            o.parts.insert(
                SEND_LOG.into(),
                json!({ "outcome": "withdrawn" })
                    .as_object()
                    .cloned()
                    .unwrap(),
            );
        });
    }
    h.failing_campaigns.borrow_mut().clear();
    let mut migrated = 0;
    for _ in 0..2 {
        h.advance(upgrade::WATCH_TURN_SECS);
        migrated += h.run_as_system("watchUpgrade", &json!({})).unwrap()["migrated"]
            .as_u64()
            .unwrap();
    }
    assert_eq!(migrated, 2);
}

#[test]
fn mailings_whose_calls_keep_failing_hold_neither_the_upgrade_nor_the_others() {
    for failing in [1usize, 2, 30] {
        let h = Fake::new();
        let ids: Vec<String> = (0..=failing).map(|i| format!("o{i:02}")).collect();
        for id in &ids {
            legacy_with_queued(&h, id, "cancelled", 1);
        }
        // every call of mail fails for all but the last
        for id in &ids[..failing] {
            h.failing_campaigns.borrow_mut().insert(id.clone());
        }
        // the upgrade makes no call of mail: it ends at once and leaves them all waiting
        let state = upgrade_only(&h);
        assert_eq!(state["waitingCount"], json!(failing + 1));
        assert!(h.calls.borrow().is_empty());
        // watchUpgrade tries one per run, in turn: a failed call loses only that run
        let (mut failed, mut runs) = (0, 0);
        while h.attrs(&ids[failing], MAILING).get("status").is_some() {
            h.advance(upgrade::WATCH_TURN_SECS);
            if h.run_as_system("watchUpgrade", &json!({})).is_err() {
                failed += 1;
            }
            runs += 1;
            assert!(runs <= failing + 1, "{failing}");
        }
        assert_eq!(failed, runs - 1);
        for id in &ids[..failing] {
            assert_eq!(h.attrs(id, MAILING)["status"], json!("cancelled"));
            assert_eq!(
                h.attrs(id, MAILING)["upgradeWaiting"],
                json!(upgrade::PENDING)
            );
        }
        assert_eq!(h.send_all(&[]), 0);
        // once mail answers, they come over
        h.failing_campaigns.borrow_mut().clear();
        assert_eq!(upgrade_all(&h)["waiting"], json!([]));
        assert_eq!(h.send_all(&[]), 0);
    }
}

#[test]
fn a_second_upgrade_leaves_waiting_mailings_waiting() {
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "approved", 1);
    legacy_with_queued(&h, "oc", "cancelled", 1);
    upgrade_only(&h);
    let before: Vec<_> = ["oa", "oc"].iter().map(|id| h.attrs(id, MAILING)).collect();
    h.advance(upgrade::WATCH_TURN_SECS);
    // a later version of the module runs its upgrade: the waiting ones stay as they are
    let state = upgrade_only(&h);
    assert_eq!(state["waitingCount"], json!(2));
    let after: Vec<_> = ["oa", "oc"].iter().map(|id| h.attrs(id, MAILING)).collect();
    assert_eq!(before, after);
    assert!(h.calls.borrow().is_empty());
}

#[test]
fn the_upgrade_walks_many_mailings_in_sections_by_a_cursor() {
    let h = Fake::new();
    let n = 3 * upgrade::SECTION + 7;
    for i in 0..n {
        // a finished mailing without anything at mail, and every third one with a queued mail
        let id = format!("o{i:03}");
        legacy_with_queued(&h, &id, "approved", usize::from(i % 3 == 0));
    }
    let mut state = Value::Null;
    let mut sections = 0;
    loop {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        sections += 1;
        state = r["state"].clone();
        if r["more"] != json!(true) {
            break;
        }
    }
    assert_eq!(sections, n.div_ceil(upgrade::SECTION));
    let waiting = n.div_ceil(3);
    assert_eq!(state["done"], json!(n - waiting));
    assert_eq!(state["waitingCount"], json!(waiting));
    assert!(
        state["waiting"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("queued:")
    );
}

#[test]
fn a_queued_mail_of_an_older_version_without_the_order_keeps_the_status() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 0);
    // queued in the way of an older version, from the mailbox, without mail:SendOrder: the
    // cancelling of mail does not reach it
    h.put(
        "oc-q",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": "oc", "queueMailbox": "mb1", "sendStatus": "queued" }),
    );
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"][0]["reason"], json!("queued:oc-q"));
    assert_eq!(h.attrs("oc", MAILING)["status"], json!("cancelled"));
    assert!(h.exists("oc-q"));
}

#[test]
fn a_campaign_with_too_many_mails_to_count_waits() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 0);
    for i in 0..=upgrade::COUNT_MAX {
        h.put(
            &format!("oc-w{i}"),
            MAIL_ROOM,
            MAIL,
            json!({ "campaign": "oc", "queueMailbox": "mb1", "sendStatus": "withdrawn" }),
        );
    }
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"][0]["reason"], json!("counting"));
    assert_eq!(h.attrs("oc", MAILING)["status"], json!("cancelled"));
}

/// `n` mails of the campaign of `id` with `sendStatus` `s`, from mb1, without the order to send.
fn campaign_mails_with(h: &Fake, id: &str, n: usize, s: &str) {
    for i in 0..n {
        h.put(
            &format!("{id}-{s}{i:05}"),
            MAIL_ROOM,
            MAIL,
            json!({ "campaign": id, "queueMailbox": "mb1", "sendStatus": s }),
        );
    }
}

#[test]
fn a_draft_with_too_many_mails_to_count_deletes_them_try_by_try() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 0);
    campaign_mails_with(&h, "od", upgrade::COUNT_MAX + 1, "draft");
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    assert!(h.mails_of("od").is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert!(h.attrs("od", MAILING).get("status").is_none());
}

#[test]
fn more_mails_that_never_went_out_than_one_try_deletes() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 0);
    campaign_mails_with(&h, "od", 450, "failed");
    upgrade_only(&h);
    // 200 per try; the reason and the time tell of the progress
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(h.mails_of("od").len(), 250);
    assert_eq!(h.attrs("od", MAILING)["status"], json!("draft"));
    assert_eq!(h.attrs("od", MAILING)["upgradeWaiting"], json!("unsent"));
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    assert!(h.mails_of("od").is_empty());
    assert!(h.attrs("od", MAILING).get("status").is_none());
}

#[test]
fn a_failed_mail_with_the_order_to_send_is_not_deleted() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 0);
    h.put(
        "od-f",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": "od", "queueMailbox": "mb1", "sendStatus": "failed" }),
    );
    h.edit("od-f", |o| {
        o.parts.insert(SEND_ORDER.into(), Map::new());
    });
    // mail does not withdraw it yet (busy): it keeps the order to send
    upgrade_only(&h);
    h.answer(
        "mail:cancelCampaign",
        Ok(json!({ "cancelled": 0, "more": false })),
    );
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert!(h.exists("od-f") && h.carries("od-f", SEND_ORDER));
    assert_eq!(
        h.attrs("od", MAILING)["upgradeWaiting"],
        json!("queued:od-f")
    );
    assert_eq!(h.attrs("od", MAILING)["status"], json!("draft"));
}

#[test]
fn a_cancelled_mailing_with_only_failed_mails_gets_a_cancelled_campaign() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 0);
    h.k.borrow_mut().objects.remove("oc-c");
    campaign_mails_with(&h, "oc", 2, "failed");
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    assert!(h.attrs("oc", MAILING).get("status").is_none());
    // its status is gone: a cancelled campaign at mail stops a later sending of its mails
    let c = h.of_type(CAMPAIGN);
    assert_eq!(c.len(), 1);
    assert_eq!(h.attrs(&c[0], CAMPAIGN)["cancelled"], json!(true));
    assert_eq!(h.mails_of("oc").len(), 2);
}

#[test]
fn discarding_an_old_mailing_follows_its_status() {
    // approved: refused
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "approved", 1);
    let e = h
        .run("discard", &json!({ "id": "oa", "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.approved");
    // cancelled: closed and frozen
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 1);
    let r = h
        .run("discard", &json!({ "id": "oc", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("closed"));
    assert_eq!(h.attrs("oc", CLOSED)["reason"], json!("ended"));
    assert!(h.view("oc").unwrap()["frozen"] == json!(true));
    assert_eq!(h.send_all(&[]), 0);
}

#[test]
fn watch_upgrade_runs_for_the_module_only() {
    let h = Fake::new();
    let e = h.run("watchUpgrade", &json!({})).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

#[test]
fn the_carrier_cancels_and_deletes_the_campaign_of_a_mailing_another_dispatched() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 2);
    // the older version named the approving person as the dispatcher
    h.edit("od", |o| {
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("dispatcher".into(), json!("acct-approver"));
    });
    // nobody else may: neither dispatcher nor holding the marker
    h.deny("acct-other", CAMPAIGN_WRITE);
    h.as_("acct-other");
    let e = h
        .job(|| {
            h.call(
                "mail:cancelCampaign",
                &json!({ "mailbox": "mb1", "campaign": "od" }),
            )
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "mail.not_campaign_dispatcher");
    // the carrier holds the marker
    let state = upgrade_all(&h);
    assert_eq!(state["waiting"], json!([]));
    assert!(h.attrs("od", MAILING).get("status").is_none());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(h.send_all(&[]), 0);
}

/// Runs `stepDiscard` as the drone until it is done; answers the phases.
fn discard_steps(h: &Fake, id: &str) -> Vec<String> {
    h.as_("acct-drone");
    let mut phases = Vec::new();
    loop {
        let r = h.run("stepDiscard", &json!({ "id": id })).unwrap();
        phases.push(r["phase"].as_str().unwrap().to_string());
        if r["more"] != json!(true) {
            break;
        }
    }
    h.as_("acct-author");
    phases
}

#[test]
fn discarding_after_a_change_of_the_mailbox_deletes_the_mails_in_every_mailbox() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.put(
        "mb2",
        MAIL_ROOM,
        MAILBOX,
        json!({ "name": "Other", "server": "imap.example.org", "account": "board@example.org" }),
    );
    h.client_order(json!([
        { "op": "unlink", "id": id, "end": "mailbox" },
        { "op": "link", "reference": "massmail:Mailing.mailbox", "from": id, "to": "mb2" }
    ]))
    .unwrap();
    assert_eq!(state_of(&h, &id), "changed");
    h.calls.borrow_mut().clear();
    h.run("discard", &json!({ "id": id, "then": "prepare" }))
        .unwrap();
    discard_steps(&h, &id);
    // cancelled in both mailboxes, the mails of mb1 and their campaign gone
    let boxes: Vec<String> = h
        .calls_of("mail:cancelCampaign")
        .iter()
        .map(|c| c["mailbox"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(boxes, ["mb2", "mb1"]);
    assert!(h.mails_of(&id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    // prepared anew from mb2: one mail per row
    prepare_all(&h, &id);
    assert_eq!(state_of(&h, &id), "checked");
    let mails = h.mails_of(&id);
    assert_eq!(mails.len(), 3);
    assert!(
        mails
            .iter()
            .all(|m| h.attrs(m, MAIL)["queueMailbox"] == json!("mb2"))
    );
}

#[test]
fn discarding_works_without_a_linked_mailbox() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.client_order(json!([{ "op": "unlink", "id": id, "end": "mailbox" }]))
        .unwrap();
    assert_eq!(task_of(&h, &id).unwrap().0, "prepare_again");
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    assert_eq!(discard_steps(&h, &id).last().unwrap(), "done");
    assert!(h.mails_of(&id).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn mails_in_the_window_and_a_sent_one_not_frozen_keep_the_campaign_open() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(10));
    let mails = recipients_of(&h, &id);
    for m in mails.iter().take(3) {
        h.edit(m, |o| {
            let a = o.parts.get_mut(MAIL).unwrap();
            a.insert("inWindow".into(), json!(true));
            a.insert("sendStatus".into(), json!("cancelled"));
        });
    }
    h.edit(&mails[3], |o| {
        o.parts.insert(
            SEND_LOG.into(),
            json!({ "outcome": "sent" }).as_object().cloned().unwrap(),
        );
    });
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    let mut last = Ok(Value::Null);
    for _ in 0..10 {
        last = h.run("stepDiscard", &json!({ "id": id }));
        if last.is_err() {
            break;
        }
    }
    // mail would refuse to delete the campaign with the last of them: the step says so
    let e = last.unwrap_err();
    assert_eq!(err_id(&e), "massmail.campaign_open");
    assert_eq!(h.mails_of(&id).len(), 4);
    assert!(h.carries(&id, DISCARDING));
}

#[test]
fn watch_goes_on_while_the_calls_for_an_old_mailing_fail() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 0);
    h.put(
        "oc-q",
        MAIL_ROOM,
        MAIL,
        json!({ "campaign": "oc", "queueMailbox": "mb1", "sendStatus": "queued" }),
    );
    upgrade_all(&h);
    // the mailbox its mails name is gone at mail: every call for it fails
    h.failing_campaigns.borrow_mut().insert("oc".into());
    let id = prepared(&h, &mailing_params(), &list_of(2));
    approve(&h, &id, 2).unwrap();
    hand_over_all(&h, &id);
    assert_eq!(h.send_all(&[]), 2);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1);
    assert!(h.carries(&id, CLOSED));
}

#[test]
fn prepared_mails_without_a_fingerprint_are_not_approved() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.edit(&id, |o| {
        o.parts
            .get_mut(PREPARED)
            .unwrap()
            .insert("fingerprint".into(), json!(""));
    });
    h.as_("acct-approver");
    let e = h
        .run(
            "approve",
            &json!({ "id": id, "count": 2, "fingerprint": "" }),
        )
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.not_approvable");
    assert!(!h.carries(&id, APPROVED));
}

#[test]
fn discarding_reads_past_mails_already_sent() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(30));
    let mut mails = h.mails_of(&id);
    mails.sort();
    // the first 25 by id are sent and not frozen yet
    for m in &mails[..25] {
        h.edit(m, |o| {
            o.parts.insert(
                SEND_LOG.into(),
                json!({ "outcome": "sent" }).as_object().cloned().unwrap(),
            );
        });
    }
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    let mut last = Ok(Value::Null);
    for _ in 0..10 {
        last = h.run("stepDiscard", &json!({ "id": id }));
        if last.is_err() {
            break;
        }
    }
    // the five never sent are deleted; the sent ones keep the campaign open
    assert_eq!(err_id(&last.unwrap_err()), "massmail.campaign_open");
    assert_eq!(h.mails_of(&id).len(), 25);
}

#[test]
fn discarding_refuses_mails_in_more_mailboxes_than_it_works() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    for i in 0..20 {
        h.put(
            &format!("x{i:02}"),
            MAIL_ROOM,
            MAIL,
            json!({ "campaign": id, "queueMailbox": format!("mbx{i:02}"), "sendStatus": "draft" }),
        );
    }
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.too_many_mailboxes");
    assert!(!h.carries(&id, DISCARDING));
    // twenty mailboxes in all are worked
    h.k.borrow_mut().objects.remove("x19");
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    discard_steps(&h, &id);
    assert!(h.mails_of(&id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn discard_of_an_old_mailing_works_within_its_time_and_answers_the_state() {
    let h = Fake::new();
    legacy_with_queued(&h, "od", "draft", 0);
    campaign_mails_with(&h, "od", 2000, "draft");
    upgrade_only(&h);
    // every reading of the clock takes a second: the call stops once its time is up
    *h.tick.borrow_mut() = 1000;
    let r = h
        .run("discard", &json!({ "id": "od", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("upgrade_pending"));
    assert_eq!(r["upgradeWaiting"]["reason"], json!("unsent"));
    let left = h.mails_of("od").len();
    assert!(left < 2000 && left > 0, "{left}");
    // without the clock running on, it goes on to the end
    *h.tick.borrow_mut() = 0;
    let r = h
        .run("discard", &json!({ "id": "od", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("draft"));
    assert!(h.mails_of("od").is_empty());
}

#[test]
fn a_section_of_the_upgrade_stops_when_its_time_is_up_and_the_next_goes_on() {
    let h = Fake::new();
    let n = 40;
    for i in 0..n {
        legacy_with_queued(&h, &format!("o{i:02}"), "approved", 0);
    }
    *h.tick.borrow_mut() = 500;
    let p = json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0" });
    let r = h.run_as_system("upgradeStock", &p).unwrap();
    assert_eq!(r["more"], json!(true));
    let first = r["state"]["done"].as_u64().unwrap() as usize;
    assert!(first > 0 && first < upgrade::SECTION, "{first}");
    assert_eq!(r["state"]["page"].as_array().unwrap().len(), first);
    let mut r = r;
    while r["more"] == json!(true) {
        let mut q = p.clone();
        q["state"] = r["state"].clone();
        r = h.run_as_system("upgradeStock", &q).unwrap();
    }
    let state = r["state"].clone();
    assert_eq!(state["done"], json!(n));
    assert_eq!(state["waitingCount"], json!(0));
    assert!(
        h.of_type(MAILING)
            .iter()
            .all(|m| h.attrs(m, MAILING).get("status").is_none())
    );
}

#[test]
fn a_draft_with_many_rows_continues_the_page_without_counting_twice() {
    let h = Fake::new();
    // waiting, and so still listed when the page is read again
    legacy_with_queued(&h, "oa", "approved", 1);
    h.put(
        "ob",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "ob", "subject": "s", "body": "b", "status": "draft", "rows": 450 }),
    );
    for i in 0..450 {
        h.put(
            &format!("d{i:03}"),
            MODULE_ROOM,
            DELIVERY,
            json!({ "mailingId": "ob", "line": i + 2 }),
        );
    }
    let mut state = Value::Null;
    let mut sections = 0;
    loop {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        sections += 1;
        state = r["state"].clone();
        if r["more"] != json!(true) {
            break;
        }
        assert_eq!(state["page"], json!(["oa"]));
    }
    // 200, 200 and 50 rows, then the draft comes over
    assert_eq!(sections, 4);
    assert!(h.of_type(DELIVERY).is_empty());
    assert_eq!(state["done"], json!(1));
    assert_eq!(state["waitingCount"], json!(1));
    assert_eq!(state["waiting"].as_array().unwrap().len(), 1);
    assert!(h.attrs("ob", MAILING).get("status").is_none());
}

#[test]
fn a_finished_old_mailing_keeps_no_dispatcher() {
    for status in ["approved", "cancelled"] {
        let h = Fake::new();
        legacy_with_queued(&h, "oc", status, 0);
        h.edit("oc", |o| {
            o.parts
                .get_mut(MAILING)
                .unwrap()
                .insert("dispatcher".into(), json!("acct-approver"));
        });
        upgrade_only(&h);
        assert!(h.carries("oc", CLOSED), "{status}");
        assert!(
            h.attrs("oc", MAILING).get("dispatcher").is_none(),
            "{status}"
        );
    }
}

#[test]
fn an_approved_old_mailing_with_more_mails_than_the_hook_reads_waits() {
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "approved", 0);
    campaign_mails_with(&h, "oa", upgrade::HOOK_READ + 1, "sent");
    let state = upgrade_only(&h);
    assert_eq!(state["waiting"][0]["reason"], json!("counting"));
    assert_eq!(h.attrs("oa", MAILING)["status"], json!("approved"));
    // watchUpgrade reads more of them and brings it over
    h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert!(h.attrs("oa", MAILING).get("status").is_none());
}

#[test]
fn watch_upgrade_leaves_a_mailing_without_a_reason_to_the_hook() {
    let h = Fake::new();
    // put back after the upgrade ran: a status, no reason
    legacy_with_queued(&h, "oc", "cancelled", 0);
    let r = h.run_as_system("watchUpgrade", &json!({})).unwrap();
    assert_eq!(r["waiting"], 0);
    assert_eq!(h.attrs("oc", MAILING)["status"], json!("cancelled"));
    // the hook of a later version works it as new
    upgrade_only(&h);
    assert!(h.attrs("oc", MAILING).get("status").is_none());
}

#[test]
fn discard_of_an_old_mailing_without_a_reason() {
    // not approved: brought over
    let h = Fake::new();
    legacy_with_queued(&h, "oc", "cancelled", 1);
    let r = h
        .run("discard", &json!({ "id": "oc", "then": "draft" }))
        .unwrap();
    assert_eq!(r["state"], json!("closed"));
    assert!(h.attrs("oc", MAILING).get("status").is_none());
    // approved: refused, it waits for the hook of the next version
    let h = Fake::new();
    legacy_with_queued(&h, "oa", "approved", 1);
    let e = h
        .run("discard", &json!({ "id": "oa", "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.approved");
    assert_eq!(h.attrs("oa", MAILING)["status"], json!("approved"));
}

#[test]
fn a_section_whose_time_is_up_at_once_still_works_one_mailing() {
    let h = Fake::new();
    for i in 0..3 {
        legacy_with_queued(&h, &format!("o{i}"), "approved", 0);
    }
    // every reading of the clock takes longer than the budget of a section
    *h.tick.borrow_mut() = upgrade::BUDGET_MS + 1;
    let mut state = Value::Null;
    for n in 1..=3u64 {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        state = r["state"].clone();
        assert_eq!(state["done"], json!(n));
    }
    assert!(
        h.of_type(MAILING)
            .iter()
            .all(|m| h.attrs(m, MAILING).get("status").is_none())
    );
}

#[test]
fn the_page_keeps_only_the_mailings_still_listed() {
    let h = Fake::new();
    h.put(
        "ob",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "ob", "subject": "s", "body": "b", "status": "draft", "rows": 450 }),
    );
    for i in 0..450 {
        h.put(
            &format!("d{i:03}"),
            MODULE_ROOM,
            DELIVERY,
            json!({ "mailingId": "ob", "line": i + 2 }),
        );
    }
    // a page that names a mailing brought over meanwhile
    let state =
        json!({ "after": null, "page": ["oa-gone"], "done": 1, "waiting": [], "waitingCount": 0 });
    let r = h
        .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
        .unwrap();
    assert_eq!(r["more"], json!(true));
    assert_eq!(r["state"]["page"], json!([]));
    assert_eq!(r["state"]["done"], json!(1));
}

// ---------- hooks as the kernel runs them ----------

/// Whether hook `op` ran for event `on` as the hook of type `t`.
fn hook_ran(h: &Fake, op: &str, on: &str, t: &str) -> bool {
    h.hook_runs
        .borrow()
        .iter()
        .any(|(o, p)| o == op && p["on"] == json!(on) && p["type"] == json!(t))
}

#[test]
fn mail_writes_the_mails_of_a_mailing_past_the_hook_of_the_row() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mail = recipients_of(&h, &id)[0].clone();
    // mail's carrier updates a campaign mail and attaches and detaches its log: the kernel runs
    // the hooks of every type of the mail, `massmail:Recipient` included
    h.as_(MAIL_CARRIER);
    h.client_order(json!([
        { "op": "update", "id": mail, "types": { MAIL: { "inWindow": false, "sendStatus": "draft" } } },
        { "op": "attach", "id": mail, "type": SEND_LOG, "values": { "outcome": "withdrawn" } },
        { "op": "update", "id": mail, "types": { SEND_LOG: { "outcome": "withdrawn" } } },
        { "op": "detach", "id": mail, "type": SEND_LOG },
    ]))
    .unwrap();
    assert!(hook_ran(&h, "checkRecipient", "update", RECIPIENT));
    assert!(hook_ran(&h, "checkRecipient", "attach", RECIPIENT));
    // but the row, the order to send, the archive and the whole mail stay the module's
    for ops in [
        json!([{ "op": "update", "id": mail, "types": { RECIPIENT: { "values": "{}" } } }]),
        json!([{ "op": "update", "id": mail, "types": { MAIL: { "inWindow": false }, RECIPIENT: { "line": 9 } } }]),
        json!([{ "op": "attach", "id": mail, "type": SEND_ORDER, "values": {} }]),
        json!([{ "op": "attach", "id": mail, "type": DEPOSIT_ORDER, "values": {} }]),
        json!([{ "op": "detach", "id": mail, "type": RECIPIENT }]),
        json!([{ "op": "delete", "id": mail }]),
    ] {
        let e = h.client_order(ops.clone()).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{ops}");
    }
    assert!(h.exists(&mail) && h.carries(&mail, RECIPIENT));
    // sending and ending go through the same hooks, as mail's carrier
    approve(&h, &id, 3).unwrap();
    hand_over_all(&h, &id);
    assert_eq!(h.send_all(&["1"]), 3);
    for m in recipients_of(&h, &id) {
        assert!(!h.carries(&m, SEND_ORDER));
        assert!(h.carries(&m, SEND_LOG));
    }
}

#[test]
fn the_send_order_is_attached_by_anyone_once_the_mailing_may_send() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(4));
    let mails = recipients_of(&h, &id);
    let attach = |who: &str, mail: &str| {
        h.as_(who);
        let r = h.client_order(
            json!([{ "op": "attach", "id": mail, "type": SEND_ORDER, "values": {} }]),
        );
        h.as_("acct-author");
        r
    };
    // not approved: refused, whoever attaches it (the module's carrier, mail's, a person)
    for who in [CARRIER, MAIL_CARRIER, "acct-approver"] {
        let e = attach(who, &mails[0]).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{who}");
    }
    assert!(!h.carries(&mails[0], SEND_ORDER));
    // approved: `mail` writes the order as its own carrier, also when a person triggers it
    approve(&h, &id, 4).unwrap();
    attach(MAIL_CARRIER, &mails[0]).unwrap();
    attach("acct-approver", &mails[1]).unwrap();
    assert!(h.carries(&mails[0], SEND_ORDER) && h.carries(&mails[1], SEND_ORDER));
    // stopped counts as approved: resuming sends on
    h.run("stop", &json!({ "id": id })).unwrap();
    assert_eq!(state_of(&h, &id), "stopped");
    attach(MAIL_CARRIER, &mails[2]).unwrap();
    // ending: no more
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    assert_eq!(state_of(&h, &id), "ending");
    let e = attach(MAIL_CARRIER, &mails[3]).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    assert!(!h.carries(&mails[3], SEND_ORDER));
}

#[test]
fn a_mailing_of_an_older_version_approved_there_may_send() {
    let h = Fake::new();
    let mailing = |id: &str, status: &str| {
        h.put(
            id,
            MODULE_ROOM,
            MAILING,
            json!({ "name": "old", "subject": "s", "body": "b", "status": status, "rows": 1, "handedSeq": 1 }),
        );
        let mail = format!("{id}-m");
        h.put(&mail, MODULE_ROOM, MAIL, json!({ "campaign": id }));
        h.edit(&mail, |o| {
            o.parts.insert(
                RECIPIENT.into(),
                json!({ "mailingId": id, "line": 2 })
                    .as_object()
                    .cloned()
                    .unwrap(),
            );
        });
        mail
    };
    let approved = mailing("old1", "approved");
    let draft = mailing("old2", "draft");
    let cancelled = mailing("old3", "cancelled");
    let closed = mailing("old4", "approved");
    h.edit("old4", |o| {
        o.parts.insert(CLOSED.into(), Map::new());
    });
    h.as_(MAIL_CARRIER);
    let attach = |mail: &str| {
        h.client_order(json!([{ "op": "attach", "id": mail, "type": SEND_ORDER, "values": {} }]))
    };
    attach(&approved).unwrap();
    for m in [draft, cancelled, closed] {
        let e = attach(&m).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{m}");
    }
}

#[test]
fn a_writer_changes_a_mailing_past_the_hooks_of_its_state() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    // the template of a prepared mailing: the update runs the hook of `Prepared` as well
    h.as_("acct-author");
    h.client_order(json!([{ "op": "update", "id": id, "types": { MAILING: { "subject": "Hello {{ vorname }}" } } }]))
        .unwrap();
    assert!(hook_ran(&h, "checkModuleOnly", "update", PREPARED));
    assert_eq!(state_of(&h, &id), "changed");
    // the part of the state itself stays the module's
    let e = h
        .client_order(json!([{ "op": "update", "id": id, "types": { PREPARED: { "total": 9 } } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    // prepared again, approved and handed over: `final` set at `Stopping` directly runs the hooks
    // of `Approved` too
    h.run("discard", &json!({ "id": id, "then": "prepare" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    prepare_all(&h, &id);
    approve(&h, &id, 3).unwrap();
    hand_over_all(&h, &id);
    h.as_("acct-approver");
    h.client_order(json!([{ "op": "attach", "id": id, "type": STOPPING, "values": { "at": "2026-12-24T12:00:00Z" } }]))
        .unwrap();
    h.client_order(json!([{ "op": "update", "id": id, "types": { STOPPING: { "final": true } } }]))
        .unwrap();
    assert!(hook_ran(&h, "checkModuleOnly", "update", APPROVED));
    assert_eq!(state_of(&h, &id), "ending");
    h.as_("acct-approver");
    let e = h
        .client_order(json!([{ "op": "update", "id": id, "types": { APPROVED: { "count": 1 } } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

#[test]
fn the_task_follows_a_type_attached_or_detached_by_a_person() {
    let h = Fake::new();
    // detached: the author stops a failed preparation, the task to fix the list goes
    let id = new_mailing(&h, &mailing_params());
    let mut csv = String::from("to;vorname\na@example.org;A\n");
    for i in 0..30 {
        csv.push_str(&format!("x{i}@example.org;X\n"));
    }
    accept(&h, &id, &csv).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(
        task_of(&h, &id),
        Some(("fix_list".into(), task::ROLE_AUTHOR.into()))
    );
    h.as_("acct-author");
    h.client_order(json!([{ "op": "detach", "id": id, "type": PREPARING }]))
        .unwrap();
    assert!(hook_ran(&h, "syncTask", "detach", MAILING));
    assert_eq!(state_of(&h, &id), "draft");
    assert_eq!(task_of(&h, &id), None);
    // attached: the author discards a checked mailing directly, the task to approve goes
    let id = prepared(&h, &mailing_params(), &list_of(3));
    assert_eq!(
        task_of(&h, &id),
        Some(("approve".into(), task::ROLE_APPROVER.into()))
    );
    h.as_("acct-author");
    h.client_order(
        json!([{ "op": "attach", "id": id, "type": DISCARDING, "values": { "then": "draft" } }]),
    )
    .unwrap();
    assert!(hook_ran(&h, "syncTask", "attach", MAILING));
    assert_eq!(state_of(&h, &id), "discarding");
    assert_eq!(task_of(&h, &id), None);
}

#[test]
fn the_order_to_send_is_refused_at_a_closed_mailing_and_without_a_mailing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    hand_over_all(&h, &id);
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    h.as_("acct-drone");
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert_eq!(state_of(&h, &id), "closed");
    // approved, but closed: no mail of it gets its order again
    let mail = recipients_of(&h, &id)[0].clone();
    assert!(!h.carries(&mail, SEND_ORDER));
    h.as_(MAIL_CARRIER);
    let e = h
        .client_order(json!([{ "op": "attach", "id": mail, "type": SEND_ORDER, "values": {} }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    // a mail whose mailing is missing
    h.put("orphan", MODULE_ROOM, MAIL, json!({ "campaign": "gone" }));
    h.edit("orphan", |o| {
        o.parts.insert(
            RECIPIENT.into(),
            json!({ "mailingId": "gone", "line": 2 })
                .as_object()
                .cloned()
                .unwrap(),
        );
    });
    let e = h
        .client_order(json!([{ "op": "attach", "id": "orphan", "type": SEND_ORDER, "values": {} }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    assert!(!h.carries("orphan", SEND_ORDER));
}

/// The rights of a profile in `i3cm/module.ts`: each entry `{ sign, art: [..], types: [..] }` as
/// its arts and types, whatever the layout of the file.
fn profile_rights(name: &str) -> Vec<(Vec<String>, Vec<String>)> {
    let module =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../i3cm/module.ts"))
            .unwrap();
    let flat: String = module.split_whitespace().collect();
    let start = flat.find(&format!("name:\"{name}\"")).expect("profile");
    let rest = &flat[start..];
    // the profile ends where the next one (or the list) begins
    let end = rest[1..]
        .find("{name:")
        .map_or_else(|| rest.find("];").unwrap_or(rest.len()), |i| i + 1);
    let list = |entry: &str, key: &str| -> Vec<String> {
        let Some(i) = entry.find(&format!("{key}:[")) else {
            return Vec::new();
        };
        let tail = &entry[i + key.len() + 2..];
        tail[..tail.find(']').unwrap()]
            .split(',')
            .map(|x| x.trim_matches('"').to_string())
            .filter(|x| !x.is_empty())
            .collect()
    };
    rest[..end]
        .split("{sign:")
        .skip(1)
        .map(|e| (list(e, "art"), list(e, "types")))
        .collect()
}

#[test]
fn the_carrier_neither_writes_documents_nor_attachments_of_mails() {
    let rights = profile_rights("keeper");
    assert!(rights.len() > 3, "{rights:?}");
    for t in ["dms:Document", "mail:MailAttachment"] {
        let arts: std::collections::BTreeSet<&str> = rights
            .iter()
            .filter(|(_, types)| types.iter().any(|x| x == t))
            .flat_map(|(arts, _)| arts.iter().map(String::as_str))
            .collect();
        assert_eq!(
            arts,
            std::collections::BTreeSet::from(["read", "create", "delete"]),
            "{t}: {rights:?}"
        );
    }
    // the mails themselves stay writable
    assert!(
        rights
            .iter()
            .any(|(arts, types)| types.iter().any(|x| x == "mail:Mail")
                && arts.iter().any(|a| a == "write"))
    );
}

// ---------- a campaign that went at mail ----------

/// An approved mailing of `n` mails, handed over completely.
fn sending(h: &Fake, n: usize) -> String {
    let id = prepared(h, &mailing_params(), &list_of(n));
    approve(h, &id, n as u64).unwrap();
    hand_over_all(h, &id);
    assert_eq!(state_of(h, &id), "sending");
    id
}

/// `mail:cancelCampaign` called by an account that may write campaigns at `mail`, past the module.
fn cancel_at_mail(h: &Fake, id: &str) -> Value {
    h.as_("acct-other");
    let r = h
        .call(
            "mail:cancelCampaign",
            &json!({ "mailbox": "mb1", "campaign": id }),
        )
        .unwrap();
    h.as_("acct-author");
    r
}

#[test]
fn cancelling_a_campaign_leaves_its_mails_draft() {
    let h = Fake::new();
    let id = sending(&h, 3);
    *h.cancel_section.borrow_mut() = 10;
    assert_eq!(cancel_at_mail(&h, &id)["more"], json!(false));
    for m in recipients_of(&h, &id) {
        assert!(!h.carries(&m, SEND_ORDER));
        assert_eq!(h.attrs(&m, SEND_LOG)["outcome"], json!("withdrawn"));
        assert_eq!(h.attrs(&m, MAIL)["sendStatus"], json!("draft"));
    }
}

#[test]
fn watch_ends_a_mailing_whose_campaign_was_cancelled_in_part_at_mail() {
    let h = Fake::new();
    let id = sending(&h, 5);
    // one section of 2 withdrawn; the others keep their order, held back by the campaign
    assert_eq!(cancel_at_mail(&h, &id)["more"], json!(true));
    assert_eq!(h.of_type(SEND_ORDER).len(), 3);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(r["closed"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    assert_eq!(h.attrs(&id, STOPPING)["final"], json!(true));
    assert_eq!(h.send_all(&[]), 0);
    // the drone ends it as any ending
    h.as_("acct-drone");
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("ended"));
    assert_eq!(c["cancelled"], 5);
    assert_eq!(c["sent"], 0);
    assert!(h.of_type(SEND_ORDER).is_empty());
}

#[test]
fn watch_closes_a_mailing_whose_campaign_was_cancelled_or_deleted_at_mail() {
    for delete in [false, true] {
        let h = Fake::new();
        let id = sending(&h, 4);
        *h.cancel_section.borrow_mut() = 10;
        cancel_at_mail(&h, &id);
        if delete {
            h.as_("acct-other");
            h.call(
                "mail:deleteCampaign",
                &json!({ "mailbox": "mb1", "campaign": id }),
            )
            .unwrap();
            assert!(h.of_type(CAMPAIGN).is_empty());
        }
        let r = h.run_as_system("watch", &json!({})).unwrap();
        assert_eq!(r["closed"], 1, "{delete} {r}");
        assert_eq!(r["ended"], 1, "{delete} {r}");
        let c = h.attrs(&id, CLOSED);
        assert_eq!(c["reason"], json!("ended"), "{delete}");
        assert_eq!(c["cancelled"], 4, "{delete}");
        assert_eq!(c["sent"], 0, "{delete}");
        assert_eq!(state_of(&h, &id), "closed");
    }
}

#[test]
fn watch_ends_a_stopped_mailing_whose_campaign_was_cancelled_at_mail() {
    let h = Fake::new();
    let id = sending(&h, 5);
    h.run("stop", &json!({ "id": id })).unwrap();
    assert_eq!(state_of(&h, &id), "stopped");
    // a stopped mailing with its campaign is left as it is
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "stopped");
    cancel_at_mail(&h, &id);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    h.as_("acct-drone");
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("ended"));
    assert_eq!(h.attrs(&id, CLOSED)["cancelled"], 5);
}

#[test]
fn watch_closes_as_sent_a_mailing_whose_campaign_went_after_its_mails() {
    let h = Fake::new();
    let id = sending(&h, 3);
    assert_eq!(h.send_all(&[]), 3);
    // the sent mails are frozen: the campaign may go at mail before the hourly check
    h.as_("acct-other");
    h.call(
        "mail:deleteCampaign",
        &json!({ "mailbox": "mb1", "campaign": id }),
    )
    .unwrap();
    assert!(h.of_type(CAMPAIGN).is_empty());
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("sent"));
}

/// The campaign of a mailing taken away directly, as an administrator (or another version of
/// `mail`) might, whatever mails of it are left.
fn drop_campaign(h: &Fake, id: &str) {
    for c in h.of_type(CAMPAIGN) {
        if h.attrs(&c, CAMPAIGN)["mailing"] == json!(id) {
            h.k.borrow_mut().objects.remove(&c);
        }
    }
}

/// The campaigns of a mailing, out of the module's sight (a room its rights do not reach).
fn veil_campaign(h: &Fake, id: &str) {
    for c in h.of_type(CAMPAIGN) {
        if h.attrs(&c, CAMPAIGN)["mailing"] == json!(id) {
            h.veiled.borrow_mut().insert(c);
        }
    }
}

#[test]
fn watch_decides_nothing_on_a_campaign_read_that_fails() {
    let h = Fake::new();
    let open = sending(&h, 3);
    let stopped = sending(&h, 2);
    h.run("stop", &json!({ "id": stopped })).unwrap();
    h.failing_queries.borrow_mut().insert(CAMPAIGN.into());
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(r["closed"], 0, "{r}");
    assert_eq!(state_of(&h, &open), "sending");
    assert_eq!(state_of(&h, &stopped), "stopped");
    assert_eq!(h.of_type(SEND_ORDER).len(), 5);
    assert!(h.calls_of("mail:deleteCampaign").is_empty());
    // a sending mailing whose mails are all out still closes, by its mails alone
    assert_eq!(h.send_all(&[]), 3);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(h.attrs(&open, CLOSED)["reason"], json!("sent"));
    assert_eq!(state_of(&h, &stopped), "stopped");
}

#[test]
fn watch_leaves_a_mailing_whose_campaign_it_does_not_see_while_mail_has_it() {
    let h = Fake::new();
    let open = sending(&h, 3);
    let stopped = sending(&h, 2);
    h.run("stop", &json!({ "id": stopped })).unwrap();
    veil_campaign(&h, &open);
    veil_campaign(&h, &stopped);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(r["closed"], 0, "{r}");
    assert_eq!(r["unconfirmed"], 2, "{r}");
    assert_eq!(state_of(&h, &open), "sending");
    assert_eq!(state_of(&h, &stopped), "stopped");
    assert_eq!(h.of_type(SEND_ORDER).len(), 5);
    // mail was asked, and only looked
    let probes = h.calls_of("mail:deleteCampaign");
    assert_eq!(probes.len(), 2, "{probes:?}");
    assert!(probes.iter().all(|p| p["probe"] == json!(true)));
    assert_eq!(h.of_type(CAMPAIGN).len(), 2);
    // without rights at mail, mail answers `allowed: false`: nothing is decided
    h.deny_at(CARRIER, MAIL_ROOM, &format!("create@{MAIL}"));
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["unconfirmed"], 2, "{r}");
    assert_eq!(h.calls_of("mail:deleteCampaign").len(), 4);
    assert_eq!(state_of(&h, &open), "sending");
    // its mails all out, the sending one closes by its mails alone, unasked
    h.denied_at.borrow_mut().clear();
    assert_eq!(h.send_all(&[]), 3);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(h.attrs(&open, CLOSED)["reason"], json!("sent"));
    assert_eq!(state_of(&h, &stopped), "stopped");
}

#[test]
fn watch_asks_mail_only_in_a_run_that_wrote_nothing_else() {
    let h = Fake::new();
    let done = sending(&h, 1);
    assert_eq!(h.send_all(&[]), 1);
    let gone = sending(&h, 2);
    drop_campaign(&h, &gone);
    // `gone` lost its campaign with orders open: the run closes `done` and leaves the question
    // to mail to the next run
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(r["unconfirmed"], 1, "{r}");
    assert!(h.calls_of("mail:deleteCampaign").is_empty());
    assert_eq!(h.attrs(&done, CLOSED)["reason"], json!("sent"));
    assert_eq!(state_of(&h, &gone), "sending");
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(h.calls_of("mail:deleteCampaign").len(), 1);
    assert_eq!(state_of(&h, &gone), "ending");
}

#[test]
fn watch_ends_a_mailing_with_open_orders_whose_campaign_mail_confirms_gone() {
    let h = Fake::new();
    let id = sending(&h, 3);
    drop_campaign(&h, &id);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(r["unconfirmed"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    assert_eq!(h.attrs(&id, STOPPING)["final"], json!(true));
    h.as_("acct-drone");
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("ended"));
    assert_eq!(c["cancelled"], 3);
    assert!(h.of_type(SEND_ORDER).is_empty());
}

#[test]
fn watch_ends_a_stopped_mailing_whose_campaign_mail_confirms_gone() {
    // with orders open: ending
    let h = Fake::new();
    let id = sending(&h, 3);
    h.run("stop", &json!({ "id": id })).unwrap();
    drop_campaign(&h, &id);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    // all sent before the stop, the campaign deleted after: closed as sent
    let h = Fake::new();
    let id = sending(&h, 3);
    assert_eq!(h.send_all(&[]), 3);
    h.run("stop", &json!({ "id": id })).unwrap();
    h.as_("acct-other");
    h.call(
        "mail:deleteCampaign",
        &json!({ "mailbox": "mb1", "campaign": id }),
    )
    .unwrap();
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("sent"));
    assert_eq!(h.attrs(&id, CLOSED)["sent"], 3);
}

#[test]
fn a_campaign_cancelled_after_all_mails_went_closes_as_sent() {
    for stop in [false, true] {
        let h = Fake::new();
        let id = sending(&h, 3);
        assert_eq!(h.send_all(&[]), 3);
        if stop {
            h.run("stop", &json!({ "id": id })).unwrap();
        }
        assert_eq!(cancel_at_mail(&h, &id)["cancelled"], 0);
        let r = h.run_as_system("watch", &json!({})).unwrap();
        assert_eq!(r["closed"], 1, "{stop} {r}");
        assert_eq!(r["ended"], 0, "{stop} {r}");
        let c = h.attrs(&id, CLOSED);
        assert_eq!(c["reason"], json!("sent"), "{stop}");
        assert_eq!(c["sent"], 3, "{stop}");
    }
}

#[test]
fn a_stopped_mailing_watched_and_resumed_goes_on() {
    let h = Fake::new();
    let id = sending(&h, 3);
    h.run("stop", &json!({ "id": id })).unwrap();
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "stopped");
    h.run("resume", &json!({ "id": id })).unwrap();
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(r["closed"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "sending");
    assert_eq!(h.of_type(SEND_ORDER).len(), 3);
    assert_eq!(h.send_all(&[]), 3);
    h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("sent"));
}

#[test]
fn a_stopped_mailing_without_mails_is_not_ended_for_want_of_a_campaign() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    h.run("skip", &json!({ "id": id, "line": 3 })).unwrap();
    assert!(recipients_of(&h, &id).is_empty());
    // a mailing of no mail can be approved (count 0)
    approve(&h, &id, 0).unwrap();
    hand_over_all(&h, &id);
    h.run("stop", &json!({ "id": id })).unwrap();
    drop_campaign(&h, &id);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 0, "{r}");
    assert_eq!(r["closed"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "stopped");
    assert!(h.calls_of("mail:deleteCampaign").is_empty());
    h.run("resume", &json!({ "id": id })).unwrap();
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["closed"], 1, "{r}");
    assert_eq!(h.attrs(&id, CLOSED)["reason"], json!("sent"));
}

/// `n` sending mailings, approved a minute apart (so that `watch` works them in this order).
fn sending_in_turn(h: &Fake, n: usize, mails: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            h.advance(60);
            sending(h, mails)
        })
        .collect()
}

#[test]
fn watch_makes_at_most_max_probes_calls_in_a_run() {
    let h = Fake::new();
    let ids = sending_in_turn(&h, 4, 1);
    for id in &ids {
        veil_campaign(&h, id);
    }
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["unconfirmed"], 4, "{r}");
    assert_eq!(h.calls_of("mail:deleteCampaign").len(), MAX_PROBES);
    for id in &ids {
        assert_eq!(state_of(&h, id), "sending");
    }
}

#[test]
fn a_failing_probe_aborts_the_run_and_decides_nothing() {
    let h = Fake::new();
    let id = sending(&h, 2);
    drop_campaign(&h, &id);
    h.failing_campaigns.borrow_mut().insert(id.clone());
    let e = h.run_as_system("watch", &json!({})).unwrap_err();
    assert_eq!(err_id(&e), "lock.held");
    assert_eq!(state_of(&h, &id), "sending");
    assert_eq!(h.of_type(SEND_ORDER).len(), 2);
    h.failing_campaigns.borrow_mut().clear();
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
}

#[test]
fn watch_asks_no_further_once_a_probe_ended_a_mailing() {
    let h = Fake::new();
    let ids = sending_in_turn(&h, 2, 1);
    for id in &ids {
        drop_campaign(&h, id);
    }
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(r["unconfirmed"], 1, "{r}");
    assert_eq!(h.calls_of("mail:deleteCampaign").len(), 1);
    let states: Vec<String> = ids.iter().map(|id| state_of(&h, id)).collect();
    assert!(states.contains(&"ending".to_string()), "{states:?}");
    assert!(states.contains(&"sending".to_string()), "{states:?}");
    // the next run asks for the other (the ending one is no longer asked about)
    h.advance(3600);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    for id in &ids {
        assert_eq!(state_of(&h, id), "ending");
    }
}

#[test]
fn only_the_answer_campaign_null_of_a_probe_ends_a_mailing() {
    let h = Fake::new();
    let id = sending(&h, 2);
    drop_campaign(&h, &id);
    for answer in [
        json!({ "probe": true, "campaign": "c9", "deletable": false }),
        json!({ "campaign": null }),
        json!({ "probe": true }),
        json!({ "probe": true, "campaign": 7 }),
        json!({ "probe": true, "allowed": false, "reason": "mail.not_sender", "campaign": null }),
        json!({ "probe": true, "allowed": "true", "campaign": null }),
    ] {
        h.answer("mail:deleteCampaign", Ok(answer.clone()));
        let r = h.run_as_system("watch", &json!({})).unwrap();
        assert_eq!(r["ended"], 0, "{answer} {r}");
        assert_eq!(r["unconfirmed"], 1, "{answer} {r}");
        assert_eq!(state_of(&h, &id), "sending", "{answer}");
    }
    assert_eq!(h.calls_of("mail:deleteCampaign").len(), 6);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
}

#[test]
fn a_probe_answer_without_allowed_is_taken_as_before() {
    // an older mail does not say `allowed`: its answer `campaign: null` ends the mailing
    let h = Fake::new();
    let id = sending(&h, 2);
    drop_campaign(&h, &id);
    h.answer(
        "mail:deleteCampaign",
        Ok(json!({ "probe": true, "campaign": null, "mailing": id, "mailbox": "mb1",
            "releasable": 0, "open": 0, "sent": 0, "failed": 0, "more": false, "deletable": false })),
    );
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(r["unconfirmed"], 0, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
}

#[test]
fn a_mailing_stopped_half_way_through_its_hand_over_closes_as_ended() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(120));
    approve(&h, &id, 120).unwrap();
    h.as_("acct-drone");
    assert_eq!(
        h.run("stepHandOver", &json!({ "id": id })).unwrap()["more"],
        json!(true)
    );
    h.as_("acct-author");
    let handed = h.of_type(SEND_ORDER).len();
    assert!(handed > 0 && handed < 120, "{handed}");
    assert_eq!(h.send_all(&[]), handed);
    h.run("stop", &json!({ "id": id })).unwrap();
    assert_eq!(state_of(&h, &id), "stopped");
    assert!(h.carries(&id, HANDOVER));
    drop_campaign(&h, &id);
    // its campaign gone, the mailing ends: the mails never handed over are deleted, then it closes
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(
        (r["closed"].clone(), r["ended"].clone()),
        (json!(0), json!(1)),
        "{r}"
    );
    assert_eq!(state_of(&h, &id), "ending");
    h.as_("acct-drone");
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    h.as_("acct-author");
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("ended"));
    assert_eq!(c["sent"], json!(handed));
    assert_eq!(c["cancelled"], 0);
    assert_eq!(c["mails"], json!(120));
    assert_eq!(recipients_of(&h, &id).len(), handed);
}

#[test]
fn mailings_never_confirmed_do_not_keep_a_deleted_campaign_from_being_confirmed() {
    // four whose campaign mail still has (each costs a call), then one really deleted: the start
    // of the list moves on every hour, so it is asked within ceil(5 / MAX_PROBES) runs
    let h = Fake::new();
    let ids = sending_in_turn(&h, 5, 1);
    for id in &ids[..4] {
        veil_campaign(&h, id);
    }
    drop_campaign(&h, &ids[4]);
    let bound = ids.len().div_ceil(MAX_PROBES);
    let mut runs = 0;
    while state_of(&h, &ids[4]) != "ending" {
        assert!(runs < bound, "not confirmed within {bound} runs");
        let before = h.calls_of("mail:deleteCampaign").len();
        h.run_as_system("watch", &json!({})).unwrap();
        assert!(h.calls_of("mail:deleteCampaign").len() - before <= MAX_PROBES);
        runs += 1;
        h.advance(3600);
    }
    for id in &ids[..4] {
        assert_eq!(state_of(&h, id), "sending");
    }

    // four mail answers `allowed: false` for (a mailbox in a room where the carrier holds no
    // rights at `mail`) cost a call each as well: the deleted one is still confirmed in time
    let h = Fake::new();
    h.put(
        "mb-private",
        "r-private",
        MAILBOX,
        json!({ "name": "Private", "account": "me@example.org" }),
    );
    h.deny_at(CARRIER, "r-private", &format!("create@{MAIL}"));
    let ids = sending_in_turn(&h, 5, 1);
    for id in &ids[..4] {
        h.edit(id, |o| {
            o.refs.insert("mailbox".into(), vec!["mb-private".into()]);
        });
        veil_campaign(&h, id);
    }
    drop_campaign(&h, &ids[4]);
    let mut runs = 0;
    while state_of(&h, &ids[4]) != "ending" {
        assert!(runs < bound, "not confirmed within {bound} runs");
        let before = h.calls_of("mail:deleteCampaign").len();
        let r = h.run_as_system("watch", &json!({})).unwrap();
        let made = h.calls_of("mail:deleteCampaign").len() - before;
        assert!(made <= MAX_PROBES, "{r}");
        runs += 1;
        h.advance(3600);
    }
    for id in &ids[..4] {
        assert_eq!(state_of(&h, id), "sending");
    }
}

#[test]
fn a_probe_mail_answers_allowed_false_leaves_the_mailing_unconfirmed() {
    let mail_art = format!("create@{MAIL}");
    let setup = || {
        let h = Fake::new();
        let id = sending(&h, 2);
        // the mailbox lies in one room and points to another: mail asks at the one it points to
        h.edit("mb1", |o| {
            o.refs.insert("room".into(), vec!["r-home".into()]);
        });
        drop_campaign(&h, &id);
        (h, id)
    };
    // the probe is asked whatever the carrier's rights; mail answers, and says `allowed`
    let refused = |h: &Fake, id: &str, reason: &str| {
        let r = h.run_as_system("watch", &json!({})).unwrap();
        assert_eq!(r["unconfirmed"], 1, "{r}");
        assert_eq!(r["ended"], 0, "{r}");
        assert_eq!(h.calls_of("mail:deleteCampaign").len(), 1);
        let a = h
            .call_as_system(
                "mail:deleteCampaign",
                &json!({ "mailbox": "mb1", "campaign": id, "probe": true }),
            )
            .unwrap();
        assert_eq!(a["allowed"], json!(false), "{a}");
        assert_eq!(a["reason"], json!(reason), "{a}");
        assert_eq!(state_of(h, id), "sending");
    };
    // no rights where it lies, all where it points to: allowed, and ended
    let (h, id) = setup();
    h.deny_at(CARRIER, MAIL_ROOM, &mail_art);
    h.deny_at(CARRIER, MAIL_ROOM, CAMPAIGN_WRITE);
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    // all rights where it lies, none where it points to: refused as data
    let (h, id) = setup();
    h.deny_at(CARRIER, "r-home", &mail_art);
    refused(&h, &id, "mail.not_sender");
    // without the marker there, the dispatcher of the mailing is still allowed
    let (h, id) = setup();
    h.deny_at(CARRIER, "r-home", CAMPAIGN_WRITE);
    h.deny_at(CARRIER, "r-home", "create@mail:SendRight");
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
    // neither marker, nor dispatcher, nor sender: refused as data
    let (h, id) = setup();
    h.deny_at(CARRIER, "r-home", CAMPAIGN_WRITE);
    h.deny_at(CARRIER, "r-home", "create@mail:SendRight");
    h.edit(&id, |o| {
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("dispatcher".into(), json!("acct-approver"));
    });
    refused(&h, &id, "mail.not_campaign_dispatcher");
    // the sender of the mailbox is allowed without being the dispatcher
    let (h, id) = setup();
    h.deny_at(CARRIER, "r-home", CAMPAIGN_WRITE);
    h.edit(&id, |o| {
        o.parts
            .get_mut(MAILING)
            .unwrap()
            .insert("dispatcher".into(), json!("acct-approver"));
    });
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["ended"], 1, "{r}");
    assert_eq!(state_of(&h, &id), "ending");
}

#[test]
fn a_probe_is_allowed_only_without_allowed_or_with_allowed_true() {
    for p in [
        json!({ "probe": true, "campaign": null }),
        json!({ "probe": true, "allowed": true, "campaign": "c1", "releasable": 3 }),
    ] {
        assert_eq!(probe_allowed(p.clone()), Ok(p));
    }
    let status_of = |e: &str| serde_json::from_str::<Value>(e).unwrap()["status"].clone();
    // a refusal carries no counters and no `deletable`
    let e = probe_allowed(
        json!({ "probe": true, "allowed": false, "reason": "mail.not_sender",
        "mailing": "m1", "mailbox": "mb1", "hint": "ask for the right" }),
    )
    .unwrap_err();
    assert_eq!(err_id(&e), "mail.not_sender");
    assert_eq!(status_of(&e), json!(403));
    assert_eq!(err_params(&e)["mailing"], json!("m1"));
    assert_eq!(err_params(&e)["mailbox"], json!("mb1"));
    assert_eq!(
        serde_json::from_str::<Value>(&e).unwrap()["hint"],
        json!("ask for the right")
    );
    // without a reason: `rights.denied`, with the status the module maps it to
    for allowed in [
        json!(false),
        json!("true"),
        json!("false"),
        json!(1),
        json!(null),
        json!({}),
    ] {
        let e = probe_allowed(json!({ "probe": true, "allowed": allowed, "releasable": 0 }))
            .unwrap_err();
        assert_eq!(err_id(&e), "rights.denied", "{allowed}");
        assert_eq!(status_of(&e), json!(status("rights.denied")), "{allowed}");
        assert_eq!(status_of(&e), json!(404), "{allowed}");
    }
}

#[test]
fn discarding_on_a_probe_not_allowed_fails_and_releases_and_deletes_nothing() {
    for (answer, id_expected) in [
        (
            json!({ "probe": true, "allowed": false, "reason": "mail.not_sender", "mailing": "x", "mailbox": "mb1" }),
            "mail.not_sender",
        ),
        // not a boolean, and without the counters: never read as nothing to release
        (json!({ "probe": true, "allowed": "no" }), "rights.denied"),
    ] {
        let h = Fake::new();
        let id = prepared(&h, &mailing_params(), &list_of(3));
        for m in recipients_of(&h, &id).iter().take(1) {
            h.edit(m, |o| {
                let a = o.parts.get_mut(MAIL).unwrap();
                a.insert("inWindow".into(), json!(true));
                a.insert("sendStatus".into(), json!("cancelled"));
            });
        }
        let mails = recipients_of(&h, &id);
        let campaigns = h.of_type(CAMPAIGN);
        assert!(!campaigns.is_empty());
        h.run("discard", &json!({ "id": id, "then": "draft" }))
            .unwrap();
        h.as_("acct-drone");
        h.calls.borrow_mut().clear();
        h.answer("mail:deleteCampaign", Ok(answer.clone()));
        let e = h.run("stepDiscard", &json!({ "id": id })).unwrap_err();
        assert_eq!(err_id(&e), id_expected, "{answer}");
        assert_eq!(
            h.attrs(&id, DISCARDING)["phase"],
            json!("cancel"),
            "{answer}"
        );
        assert_eq!(recipients_of(&h, &id), mails, "{answer}");
        assert_eq!(h.of_type(CAMPAIGN), campaigns, "{answer}");
        // the probe was the only call of deleteCampaign: nothing released
        let deletes = h.calls_of("mail:deleteCampaign");
        assert_eq!(deletes.len(), 1, "{answer}");
        assert_eq!(deletes[0]["probe"], json!(true), "{answer}");
        // once mail allows it, discarding goes on to the end
        while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
        assert!(recipients_of(&h, &id).is_empty());
        assert!(h.of_type(CAMPAIGN).is_empty());
        assert_eq!(state_of(&h, &id), "draft");
    }
}

#[test]
fn the_upgrade_on_a_probe_not_allowed_leaves_the_mailing_waiting_with_the_reason() {
    for (answer, why) in [
        (
            json!({ "probe": true, "allowed": false, "reason": "mail.not_sender", "mailing": "oa", "mailbox": "mb2" }),
            "error:mail.not_sender",
        ),
        (
            json!({ "probe": true, "allowed": "no" }),
            "error:rights.denied",
        ),
    ] {
        let h = Fake::new();
        legacy_with_queued(&h, "oa", "cancelled", 1);
        // a second mailbox no mail names: probed after the campaign of the first was cancelled
        h.edit("oa", |o| {
            o.refs
                .insert("mailbox".into(), vec!["mb1".into(), "mb2".into()]);
        });
        upgrade_only(&h);
        h.calls.borrow_mut().clear();
        h.answer("mail:deleteCampaign", Ok(answer.clone()));
        h.advance(upgrade::WATCH_TURN_SECS);
        h.run_as_system("watchUpgrade", &json!({})).unwrap();
        let a = h.attrs("oa", MAILING);
        assert_eq!(a["upgradeWaiting"], json!(why), "{answer}");
        assert!(a["upgradeWaitingAt"].is_string());
        assert_eq!(a["status"], json!("cancelled"), "{answer}");
        // the cancel made before stays, nothing is deleted, nothing goes out
        assert!(
            h.calls_of("mail:cancelCampaign")
                .iter()
                .any(|c| c["mailbox"] == json!("mb1")),
            "{answer}"
        );
        let deletes = h.calls_of("mail:deleteCampaign");
        assert_eq!(deletes.len(), 1, "{answer}");
        assert_eq!(deletes[0]["probe"], json!(true));
        assert_eq!(deletes[0]["mailbox"], json!("mb2"));
        assert!(h.view("oa-c").is_ok(), "{answer}");
        assert!(h.view("oa-m0").is_ok(), "{answer}");
        assert_eq!(h.send_all(&[]), 0);
        // once mail allows it, the mailing comes over
        h.advance(upgrade::WATCH_TURN_SECS);
        h.run_as_system("watchUpgrade", &json!({})).unwrap();
        assert!(h.attrs("oa", MAILING).get("status").is_none(), "{answer}");
    }
}

// ---------- deleting objects that carry a task ----------

/// A task of someone else on `id`, without a role (a person's): assigned to `acct-other`, with
/// an escalation target and a record of an escalation.
fn foreign_task(h: &Fake, id: &str) {
    h.edit(id, |o| {
        let a = json!({ "subject": "call the printer", "status": "open" });
        o.parts
            .insert(task::TASK.into(), a.as_object().cloned().unwrap());
        let e = json!({ "escalationAt": "2026-12-20T00:00:00Z", "escalationReason": "overdue" });
        o.parts
            .insert(TASK_ESCALATION.into(), e.as_object().cloned().unwrap());
        o.refs.insert("assignees".into(), vec!["acct-other".into()]);
        o.refs
            .insert("escalateTo".into(), vec!["acct-approver".into()]);
    });
    h.edit("acct-other", |o| {
        o.refs
            .entry("assignedTasks".into())
            .or_default()
            .push(id.into());
    });
    assert!(h.carries(id, TASK_OPEN));
}

#[test]
fn the_carrier_deletes_an_object_with_a_task_only_after_detaching_it() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    foreign_task(&h, &id);
    // the kernel asks `delete` on the marker too, on which the carrier holds no right
    let e = h
        .job(|| h.order_as_system(&json!([{ "op": "delete", "id": id }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    let refused = err_params(&e)["type"].as_str().unwrap().to_string();
    assert!(
        [TASK_OPEN, TASK_ESCALATION].contains(&refused.as_str()),
        "{refused}"
    );
    // a task whose ends are still linked is not detached
    let e = h
        .job(|| h.order_as_system(&json!([{ "op": "detach", "id": id, "type": task::TASK }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "reference.type_lost");
    assert!(h.exists(&id));
    // without a task, the operations are the delete alone
    let plain = h.view("lh1").unwrap();
    assert_eq!(
        task::delete_ops(&plain),
        vec![json!({ "op": "delete", "id": "lh1" })]
    );
    // with it, the ends are unlinked and the task detached first, in the same order
    let ops = task::delete_ops(&h.get_as_system(&id).unwrap());
    assert_eq!(ops.last(), Some(&json!({ "op": "delete", "id": id })));
    assert_eq!(
        ops[ops.len() - 2],
        json!({ "op": "detach", "id": id, "type": task::TASK })
    );
    h.job(|| h.order_as_system(&Value::Array(ops.clone())))
        .unwrap();
    assert!(!h.exists(&id));
    assert!(
        h.view("acct-other").unwrap()["references"]
            .get("assignedTasks")
            .is_none()
    );
}

#[test]
fn detaching_the_task_takes_the_marker_and_the_escalation_with_it() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    foreign_task(&h, &id);
    h.edit(&id, |o| {
        o.parts.remove(task::TASK);
        o.parts.insert(
            task::TASK.into(),
            json!({ "subject": "x", "status": "open" })
                .as_object()
                .cloned()
                .unwrap(),
        );
        o.refs.clear();
    });
    h.job(|| h.order_as_system(&json!([{ "op": "detach", "id": id, "type": task::TASK }])))
        .unwrap();
    assert!(!h.carries(&id, TASK_OPEN));
    assert!(!h.carries(&id, TASK_ESCALATION));
    assert!(h.exists(&id));
}

#[test]
fn discarding_with_delete_takes_a_foreign_task_with_the_mailing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.edit(&id, |o| {
        o.parts.remove(task::TASK);
        o.refs.remove("assignees");
    });
    foreign_task(&h, &id);
    // the list and the progress object carry a task of someone else too
    let list = h.of_type(LIST)[0].clone();
    foreign_task(&h, &list);
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    h.as_("acct-drone");
    loop {
        for p in h.of_type(PROGRESS) {
            if !h.carries(&p, task::TASK) {
                foreign_task(&h, &p);
            }
        }
        if h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] != json!(true) {
            break;
        }
    }
    assert!(!h.exists(&id));
    assert!(h.of_type(LIST).is_empty());
    assert!(h.of_type(PROGRESS).is_empty());
    assert!(h.of_type(MAIL).is_empty());
    assert!(h.of_type(task::TASK).is_empty());
    assert!(h.of_type(TASK_OPEN).is_empty());
    // the letterhead and the mailbox stay as they were
    assert!(h.exists("lh1") && h.exists("mb1"));
    assert!(h.carries("lh1", LETTERHEAD));
}

#[test]
fn discarding_with_delete_takes_an_own_task_left_by_timing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(5));
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    assert_eq!(task_of(&h, &id), None);
    h.as_("acct-drone");
    loop {
        // the module's own task, still there (as a hook that came late would leave it) before
        // every step: the last one deletes the mailing with it
        if h.exists(&id) && !h.carries(&id, task::TASK) {
            h.edit(&id, |o| {
                let a = json!({ "subject": "approve · 5", "role": task::ROLE_APPROVER, "status": "open", "origin": task::ORIGIN });
                o.parts
                    .insert(task::TASK.into(), a.as_object().cloned().unwrap());
                o.refs.insert("assignees".into(), vec!["acct-approver".into()]);
            });
        }
        if h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] != json!(true) {
            break;
        }
    }
    assert!(!h.exists(&id));
    assert!(h.of_type(LIST).is_empty());
    assert!(h.of_type(PROGRESS).is_empty());
    assert!(h.of_type(task::TASK).is_empty());
}

#[test]
fn deleting_a_draft_takes_its_lists_with_their_tasks() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let csv = "to;vorname\na@example.org;A\n".to_string();
    let mut long = csv.clone();
    for i in 0..30 {
        long.push_str(&format!("x{i}@example.org;X\n"));
    }
    accept(&h, &id, &long).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(state_of(&h, &id), "prepare_failed");
    // the old list carries a task: taking another list in deletes it all the same
    let old = h.of_type(LIST)[0].clone();
    foreign_task(&h, &old);
    accept(&h, &id, &list_of(30)).unwrap();
    assert!(!h.exists(&old));
    assert_eq!(h.of_type(LIST).len(), 1);
    // the author deletes the mailing (no mails made yet): its list goes with it, task and all
    let list = h.of_type(LIST)[0].clone();
    foreign_task(&h, &list);
    h.as_("acct-author");
    h.client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap();
    assert!(!h.exists(&id));
    assert!(!h.exists(&list));
}

#[test]
fn unskip_deletes_a_row_that_carries_a_task() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    h.run("skip", &json!({ "id": id, "line": 2 })).unwrap();
    let row = rows_of(&h, &id)
        .into_iter()
        .find(|r| h.attrs(r, ROW)["line"] == json!(2))
        .unwrap();
    foreign_task(&h, &row);
    h.run("unskip", &json!({ "id": id, "line": 2 })).unwrap();
    assert!(!h.exists(&row));
    assert_eq!(recipients_of(&h, &id).len(), 1);
}

#[test]
fn the_upgrade_deletes_old_rows_that_carry_a_task() {
    let h = Fake::new();
    h.put(
        "old2",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "draft", "subject": "s", "body": "b", "status": "draft", "rows": 1, "toColumns": ["to"], "listOptions": "{\"format\":\"csv\"}" }),
    );
    h.edit("old2", |o| {
        o.content = Some((
            b"to\na@example.org\n".to_vec(),
            "text/csv".into(),
            "list.csv".into(),
        ));
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
    h.put(
        "d0",
        MODULE_ROOM,
        DELIVERY,
        json!({ "mailingId": "old2", "line": 2 }),
    );
    foreign_task(&h, "d0");
    let mut more = true;
    let mut state = Value::Null;
    while more {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        more = r["more"] == json!(true);
        state = r["state"].clone();
    }
    assert!(h.of_type(DELIVERY).is_empty());
    assert!(h.carries("old2", PREPARING));
}

#[test]
fn discarding_deletes_rows_that_carry_a_task() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let rows = rows_of(&h, &id);
    assert!(!rows.is_empty());
    foreign_task(&h, &rows[0]);
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    h.as_("acct-drone");
    while h.run("stepDiscard", &json!({ "id": id })).unwrap()["more"] == json!(true) {}
    assert!(rows_of(&h, &id).is_empty());
    assert!(h.of_type(task::TASK).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_task_with_the_role_of_another_module_is_left_and_the_delete_fails() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    h.edit(&id, |o| {
        o.refs.remove("assignees");
        let a = json!({ "subject": "call the printer", "role": "other:clerk", "status": "open" });
        o.parts
            .insert(task::TASK.into(), a.as_object().cloned().unwrap());
    });
    // only the other module's carrier detaches it; the module does not try
    let e = h
        .job(|| h.order_as_system(&json!([{ "op": "detach", "id": id, "type": task::TASK }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.part_reserved");
    assert_eq!(
        task::delete_ops(&h.get_as_system(&id).unwrap()),
        vec![json!({ "op": "delete", "id": id })]
    );
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    h.as_("acct-drone");
    let e = loop {
        match h.run("stepDiscard", &json!({ "id": id })) {
            Ok(r) if r["more"] == json!(true) => {}
            Ok(r) => panic!("the delete went through: {r}"),
            Err(e) => break e,
        }
    };
    assert_eq!(err_id(&e), "rights.denied");
    assert!(h.exists(&id));
    assert!(h.carries(&id, task::TASK));
}

#[test]
fn a_person_does_not_detach_the_modules_task() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    assert!(h.carries(&id, task::TASK));
    h.as_("acct-author");
    let e = h
        .client_order(json!([{ "op": "detach", "id": id, "type": task::TASK }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "tasks.part_reserved");
}

#[test]
fn the_ends_of_a_task_are_unlinked_by_their_reference() {
    for op in task::delete_ops(&json!({ "id": "x", "types": [task::TASK] })) {
        if op["op"] == json!("unlink") {
            assert_eq!(
                op["reference"],
                json!(format!("{}.{}", task::TASK, op["end"].as_str().unwrap()))
            );
        }
    }
}

// ---------- freezing asks `freeze` on every type ----------

#[test]
fn the_carrier_may_freeze_every_type_a_closed_mailing_carries() {
    let h = Fake::new();
    let id = closed_mailing(&h);
    h.run("confirmClose", &json!({ "id": id })).unwrap();
    let types: Vec<String> = h.view(&id).unwrap()["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect();
    for t in [MAILING, PREPARED, APPROVED, CLOSED] {
        assert!(types.iter().any(|x| x == t), "{t}: {types:?}");
    }
    // the profile `keeper` gives `freeze` on each of them, so the kernel freezes the mailing
    let rights = profile_rights("keeper");
    for t in &types {
        assert!(
            rights
                .iter()
                .any(|(arts, ts)| arts.iter().any(|a| a == "freeze") && ts.iter().any(|x| x == t)),
            "no freeze on {t}"
        );
    }
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert!(h.view(&id).unwrap()["frozen"] == json!(true));
}

#[test]
fn a_freeze_the_carrier_may_not_make_leaves_the_others_to_watch() {
    let h = Fake::new();
    let stuck = closed_mailing(&h);
    let fine = closed_mailing(&h);
    for id in [&stuck, &fine] {
        h.run("confirmClose", &json!({ "id": id })).unwrap();
    }
    // a type on one mailing the carrier may not freeze
    h.edit(&stuck, |o| {
        o.parts.insert("other:Note".into(), Map::new());
    });
    let e = h
        .job(|| h.order_as_system(&json!([{ "op": "freeze", "id": stuck }])))
        .unwrap_err();
    assert_eq!(err_id(&e), "rights.denied");
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert_eq!(r["unfreezable"], 1);
    assert!(h.view(&fine).unwrap()["frozen"] == json!(true));
    assert!(h.view(&stuck).unwrap()["frozen"] == json!(false));
    // retried in the next run once the type is gone
    h.edit(&stuck, |o| {
        o.parts.remove("other:Note");
    });
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert!(h.view(&stuck).unwrap()["frozen"] == json!(true));
}

#[test]
fn the_upgrade_freezes_a_finished_mailing_of_an_older_version() {
    let h = Fake::new();
    h.put(
        "old1",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "old", "subject": "s", "body": "b", "status": "approved", "rows": 1, "handedSeq": 1, "handedAt": "2026-12-01T00:00:00Z" }),
    );
    h.put(
        "d0",
        MODULE_ROOM,
        DELIVERY,
        json!({ "mailingId": "old1", "line": 2 }),
    );
    h.edit("d0", |o| {
        o.refs.insert("mailing".into(), vec!["old1".into()]);
    });
    let mut more = true;
    let mut state = Value::Null;
    while more {
        let r = h
            .run_as_system("upgradeStock", &json!({ "on": "upgrade", "module": "massmail", "from": "0.3.0", "to": "0.4.0", "state": state }))
            .unwrap();
        more = r["more"] == json!(true);
        state = r["state"].clone();
    }
    assert!(h.carries("old1", CLOSED));
    assert!(h.view("old1").unwrap()["frozen"] == json!(true));
    // without `freeze` on `Closed` the kernel refuses it
    assert!(
        profile_rights("keeper")
            .iter()
            .any(|(arts, ts)| arts.iter().any(|a| a == "freeze") && ts.iter().any(|x| x == CLOSED))
    );
}

#[test]
fn the_list_is_frozen_at_the_approval() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(2));
    let list = h.view(&id).unwrap()["references"]["list"][0]
        .as_str()
        .unwrap()
        .to_string();
    approve(&h, &id, 2).unwrap();
    assert!(h.view(&list).unwrap()["frozen"] == json!(true));
    assert!(h.carries(&id, APPROVED));
}

#[test]
fn a_type_the_carrier_cannot_read_keeps_the_mailing_unfrozen_and_watch_goes_on() {
    let h = Fake::new();
    let stuck = closed_mailing(&h);
    let fine = closed_mailing(&h);
    for id in [&stuck, &fine] {
        h.run("confirmClose", &json!({ "id": id })).unwrap();
    }
    // a type of another module the carrier can neither read nor freeze: the view does not show
    // it, the kernel asks `freeze` on it all the same
    h.edit(&stuck, |o| {
        o.parts.insert("other:Secret".into(), Map::new());
    });
    h.unreadable_types
        .borrow_mut()
        .insert("other:Secret".into());
    assert!(
        !h.view(&stuck).unwrap()["types"]
            .as_array()
            .unwrap()
            .contains(&json!("other:Secret"))
    );
    let r = h.run_as_system("watch", &json!({})).unwrap();
    assert_eq!(r["frozen"], 1);
    assert_eq!(r["unfreezable"], 1);
    assert!(h.view(&fine).unwrap()["frozen"] == json!(true));
    assert!(h.view(&stuck).unwrap()["frozen"] == json!(false));
}

// ---------- references protect what is deleted ----------

/// A live document of another module that points to `target` through its field `source`.
fn foreign_reference(h: &Fake, doc: &str, target: &str) {
    h.put(doc, MODULE_ROOM, "dms:Document", json!({ "name": "note" }));
    h.edit(doc, |o| {
        o.refs.insert("source".into(), vec![target.into()]);
    });
}

fn unlink_source(h: &Fake, doc: &str) {
    h.as_("acct-author");
    h.client_order(json!([{ "op": "unlink", "id": doc, "end": "source" }]))
        .unwrap();
}

/// Runs `stepDiscard` once as the drone.
fn discard_step(h: &Fake, id: &str) -> Result<Value, String> {
    h.as_("acct-drone");
    let r = h.run("stepDiscard", &json!({ "id": id }));
    h.as_("acct-author");
    r
}

#[test]
fn discard_is_refused_while_a_live_reference_points_to_a_mail_and_writes_nothing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(30));
    let mails = recipients_of(&h, &id);
    assert_eq!(mails.len(), 30);
    // one of the last mails, which a later portion would delete
    let held = mails[27].clone();
    foreign_reference(&h, "doc1", &held);
    h.calls.borrow_mut().clear();
    // the probe names it and writes nothing
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "draft", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["probe"], json!(true));
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(
        p["blockers"],
        json!([{ "object": "doc1", "type": "dms:Document", "field": "source", "target": held }])
    );
    assert_eq!(p["total"], json!(1));
    assert_eq!(p["moreHidden"], json!(false));
    assert!(!h.carries(&id, DISCARDING));
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    assert_eq!(err_params(&e)["blockers"][0]["target"], json!(held));
    assert!(serde_json::from_str::<Value>(&e).unwrap()["status"] == json!(409));
    // nothing written, nothing cancelled, nothing deleted
    assert!(!h.carries(&id, DISCARDING));
    assert_eq!(recipients_of(&h, &id), mails);
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    assert_eq!(state_of(&h, &id), "checked");
    // a bad probe
    let e = h
        .run("discard", &json!({ "id": id, "probe": "yes" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.bad_params");
    // resolved, it goes through
    unlink_source(&h, "doc1");
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "draft", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["allowed"], json!(true));
    assert_eq!(p["blockers"], json!([]));
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    discard_steps(&h, &id);
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
    assert!(h.exists("doc1"));
}

#[test]
fn references_the_caller_cannot_read_are_only_counted_as_hidden() {
    // one the module's carrier cannot read either: the kernel says only that there are more
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    foreign_reference(&h, "doc1", &recipients_of(&h, &id)[0]);
    h.unreadable.borrow_mut().insert("doc1".into());
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    let p = err_params(&e);
    assert_eq!(p["blockers"], json!([]));
    assert_eq!(p["moreHidden"], json!(true));
    // one the carrier reads and the caller does not: not named to the caller
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    foreign_reference(&h, "doc2", &recipients_of(&h, &id)[1]);
    h.hidden.borrow_mut().insert("doc2".into());
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    let p = err_params(&e);
    assert_eq!(p["blockers"], json!([]));
    assert_eq!(p["total"], json!(0));
    assert_eq!(p["moreHidden"], json!(true));
    assert!(!h.carries(&id, DISCARDING));
}

#[test]
fn a_reference_made_after_discard_began_fails_the_step_and_deletes_nothing_of_it() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(30));
    let first = recipients_of(&h, &id)[0].clone();
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    // before the first step: the first step asks again and cancels nothing
    foreign_reference(&h, "doc1", &first);
    h.calls.borrow_mut().clear();
    let e = discard_step(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    // the error of a step stays at the mailing for everyone who reads it: it names nothing
    let p = err_params(&e);
    assert_eq!(p["blockers"], json!([]));
    assert_eq!(
        (p["total"].clone(), p["moreHidden"].clone()),
        (json!(0), json!(true))
    );
    assert!(!e.contains("doc1"));
    assert!(h.calls_of("mail:cancelCampaign").is_empty());
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("cancel"));
    assert_eq!(recipients_of(&h, &id).len(), 30);
    unlink_source(&h, "doc1");
    // the first portion goes; then a reference to one of those left
    let r = discard_step(&h, &id).unwrap();
    assert_eq!(r["phase"], json!("mails"));
    let left = recipients_of(&h, &id);
    assert_eq!(left.len(), 5);
    foreign_reference(&h, "doc2", &left[4]);
    let e = discard_step(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    assert!(!e.contains(&left[4]) && !e.contains("doc2"));
    // the caller learns those it may read by a probe
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["blockers"][0]["target"], json!(left[4]));
    // nothing of the portion deleted, the phase as it was
    assert_eq!(recipients_of(&h, &id), left);
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("mails"));
    unlink_source(&h, "doc2");
    discard_steps(&h, &id);
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn deleting_waits_for_a_reference_to_the_mailing_and_keeps_its_campaign_meanwhile() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    // with then draft a reference to the mailing does not matter
    foreign_reference(&h, "doc0", &id);
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "draft", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["allowed"], json!(true));
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "delete", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(p["blockers"][0]["target"], json!(id));
    unlink_source(&h, "doc0");
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    // the mails go; then the mailing gets a reference before its campaign is deleted
    let r = discard_step(&h, &id).unwrap();
    assert_eq!(r["phase"], json!("mails"));
    assert!(recipients_of(&h, &id).is_empty());
    let campaigns = h.of_type(CAMPAIGN);
    assert_eq!(campaigns.len(), 1);
    foreign_reference(&h, "doc1", &id);
    let e = discard_step(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    assert!(h.exists(&id));
    assert_eq!(h.of_type(CAMPAIGN), campaigns);
    assert_eq!(h.of_type(LIST).len(), 1);
    unlink_source(&h, "doc1");
    discard_steps(&h, &id);
    assert!(!h.exists(&id));
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert!(h.of_type(LIST).is_empty());
    assert!(h.of_type(PROGRESS).is_empty());
}

#[test]
fn an_open_clone_keeps_its_source_until_its_origin_is_unlinked_at_the_clone() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    h.put("cl1", MODULE_ROOM, MAILING, json!({ "name": "Copy" }));
    h.edit("cl1", |o| {
        o.refs.insert("clonedFrom".into(), vec![id.clone()]);
    });
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "delete", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(
        p["blockers"],
        json!([{ "object": "cl1", "type": MAILING, "field": "clonedFrom", "target": id, "clone": true, "mayUnlink": true }])
    );
    // who may write one type of the clone may end the link there, also without the right on
    // every type of it (a part the author does not write)
    h.deny_at("acct-author", "cl1", "write");
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "delete", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["blockers"][0]["mayUnlink"], json!(true));
    // who may not write the clone is told so
    h.deny_at("acct-author", "cl1", &format!("write@{MAILING}"));
    let e = h
        .run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    assert_eq!(err_params(&e)["blockers"][0]["mayUnlink"], json!(false));
    // the module never unlinks the origin itself
    assert_eq!(
        refs(&h.view("cl1").unwrap(), "clonedFrom"),
        vec![id.clone()]
    );
    // discarding back to a draft keeps the mailing: the clone does not matter
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    discard_steps(&h, &id);
    assert_eq!(state_of(&h, &id), "draft");
    // a draft without mails is deleted directly: the kernel refuses while the clone points to it
    let e = h
        .client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "object.referenced");
    assert_eq!(err_params(&e)["blockers"][0]["object"], json!("cl1"));
    assert!(h.exists(&id));
    assert_eq!(h.of_type(LIST).len(), 1);
    // the origin unlinked at the clone, the source goes and the clone stays
    h.client_order(json!([{ "op": "unlink", "id": "cl1", "end": "clonedFrom" }]))
        .unwrap();
    h.client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap();
    assert!(!h.exists(&id));
    assert!(h.exists("cl1"));
    assert!(h.of_type(LIST).is_empty());
}

#[test]
fn frozen_objects_hold_nothing() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    foreign_reference(&h, "doc1", &recipients_of(&h, &id)[0]);
    h.edit("doc1", |o| o.frozen = true);
    h.put(
        "cl1",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "Copy, closed" }),
    );
    h.edit("cl1", |o| {
        o.refs.insert("clonedFrom".into(), vec![id.clone()]);
        o.frozen = true;
    });
    let p = h
        .run(
            "discard",
            &json!({ "id": id, "then": "delete", "probe": true }),
        )
        .unwrap();
    assert_eq!(p["allowed"], json!(true));
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    discard_steps(&h, &id);
    assert!(!h.exists(&id));
    assert!(h.exists("doc1") && h.exists("cl1"));
    assert!(h.of_type(MAIL).is_empty());
    assert!(h.of_type(CAMPAIGN).is_empty());
}

#[test]
fn the_campaign_the_list_and_older_lists_go_with_the_mailing_unless_held() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(30)).unwrap();
    let first = h.of_type(LIST);
    assert_eq!(first.len(), 1);
    // a list something else points to stays when it is replaced, and that is no error
    foreign_reference(&h, "doc1", &first[0]);
    let to_draft = |h: &Fake| {
        h.client_order(json!([{ "op": "detach", "id": id, "type": PREPARING }]))
            .unwrap();
    };
    to_draft(&h);
    accept(&h, &id, &list_of(30)).unwrap();
    assert_eq!(h.of_type(LIST).len(), 2);
    unlink_source(&h, "doc1");
    // now it goes with the next replacement, and so does the one replaced
    to_draft(&h);
    accept(&h, &id, &list_of(30)).unwrap();
    let lists = h.of_type(LIST);
    assert_eq!(lists.len(), 1);
    assert!(!lists.contains(&first[0]));
    prepare_all(&h, &id);
    // an older list left of the mailing (an earlier version kept it), one held, and the progress
    h.put(
        "l-old",
        MODULE_ROOM,
        LIST,
        json!({ "name": "old.csv", "mailingId": id }),
    );
    h.put(
        "l-held",
        MODULE_ROOM,
        LIST,
        json!({ "name": "held.csv", "mailingId": id }),
    );
    foreign_reference(&h, "doc2", "l-held");
    assert_eq!(h.of_type(PROGRESS).len(), 1);
    assert_eq!(h.of_type(CAMPAIGN).len(), 1);
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    discard_steps(&h, &id);
    assert!(!h.exists(&id));
    assert!(h.of_type(CAMPAIGN).is_empty());
    assert!(h.of_type(MAIL).is_empty());
    assert!(h.of_type(PROGRESS).is_empty());
    assert_eq!(h.of_type(LIST), vec!["l-held".to_string()]);
}

#[test]
fn a_list_linked_directly_takes_the_place_of_the_older_ones() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.put(
        "l-old",
        MODULE_ROOM,
        LIST,
        json!({ "name": "old.csv", "mailingId": id }),
    );
    h.put(
        "l-held",
        MODULE_ROOM,
        LIST,
        json!({ "name": "held.csv", "mailingId": id }),
    );
    foreign_reference(&h, "doc1", "l-held");
    let up = h.upload(list_of(3).as_bytes());
    h.client_order(json!([
        { "op": "create", "ref": "l", "room": "r1", "types": { LIST: { "name": "list.csv", "mailingId": id } } },
        { "op": "content", "id": "l", "ticket": up, "mediaType": "text/csv", "filename": "list.csv" },
        { "op": "link", "reference": LINK_LIST, "from": id, "to": "l" }
    ]))
    .unwrap();
    assert!(h.carries(&id, PREPARING));
    assert!(!h.exists("l-old"));
    assert!(h.exists("l-held"));
    let linked = refs(&h.view(&id).unwrap(), "list");
    assert_eq!(linked.len(), 1);
    assert!(h.exists(&linked[0]));
}

#[test]
fn an_approval_stays_as_a_record_but_does_not_hold_its_deleted_mailing() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    // an approval left of an earlier version, still linked
    h.put(
        "ap1",
        MODULE_ROOM,
        APPROVAL,
        json!({ "mailingId": id, "count": 1, "at": "2026-01-01T00:00:00Z" }),
    );
    h.edit("ap1", |o| {
        o.refs.insert("mailing".into(), vec![id.clone()]);
    });
    h.client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap();
    assert!(!h.exists(&id));
    assert!(h.exists("ap1"));
    assert_eq!(h.attrs("ap1", APPROVAL)["mailingId"], json!(id));
    assert!(refs(&h.view("ap1").unwrap(), "mailing").is_empty());
}

#[test]
fn the_kernel_refuses_a_delete_a_live_reference_holds_and_undoes_the_whole_order() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.put(
        "l9",
        MODULE_ROOM,
        LIST,
        json!({ "name": "l.csv", "mailingId": id }),
    );
    foreign_reference(&h, "doc1", &id);
    let e = h
        .client_order(json!([{ "op": "delete", "id": id }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "object.referenced");
    assert_eq!(
        err_params(&e)["blockers"],
        json!([{ "object": "doc1", "type": "dms:Document", "field": "source", "target": id }])
    );
    // the list the hook deleted with it is back
    assert!(h.exists(&id) && h.exists("l9"));
    // what holds it deleted in the same order: both go
    h.client_order(json!([{ "op": "delete", "id": "doc1" }, { "op": "delete", "id": id }]))
        .unwrap();
    assert!(!h.exists(&id) && !h.exists("l9") && !h.exists("doc1"));
}

#[test]
fn a_row_left_out_names_its_reason_as_text_and_points_only_to_its_mailing() {
    let h = Fake::new();
    let id = prepared(&h, &skip_params(), SKIP_LIST);
    let rows = rows_of(&h, &id);
    assert!(!rows.is_empty());
    for r in &rows {
        let v = h.view(r).unwrap();
        let ends: Vec<&String> = v["references"].as_object().unwrap().keys().collect();
        assert!(ends.iter().all(|e| *e == "mailing"), "{v}");
    }
    assert!(
        rows.iter()
            .any(|r| h.attrs(r, ROW).get("skipped").is_some_and(Value::is_string))
    );
    h.run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap();
    discard_steps(&h, &id);
    assert!(!h.exists(&id));
    assert!(rows.iter().all(|r| !h.exists(r)));
}

#[test]
fn the_answer_of_the_kernel_is_read_by_its_names() {
    use crate::references::{SHOWN, read};
    // nothing in the way
    assert!(read(&json!({ "blockers": [], "total": 0, "more_hidden": false })).is_empty());
    // a clone's link, a hidden rest, an open transaction
    let b = read(&json!({ "blockers": [
        { "object": "c1", "type": MAILING, "field": "clonedFrom", "target": "m1" },
        { "object": "d1", "type": "dms:Note", "field": "about", "target": "m1", "transaction": "tx1" }
    ], "total": 2, "more_hidden": true, "total_capped": true }));
    assert_eq!(
        b.blockers,
        vec![
            json!({ "object": "c1", "type": MAILING, "field": "clonedFrom", "target": "m1", "clone": true }),
            json!({ "object": "d1", "type": "dms:Note", "field": "about", "target": "m1", "transaction": "tx1" }),
        ]
    );
    assert_eq!((b.total, b.more_hidden), (2, true));
    // the transaction is named per blocker only; a lower bound of the total stays in the way
    assert!(b.to_value().get("transaction").is_none());
    assert!(b.total_capped && !b.is_empty());
    let mut c =
        read(&json!({ "blockers": [], "total": 0, "more_hidden": false, "total_capped": true }));
    assert!(!c.is_empty());
    c.total_capped = false;
    assert!(c.is_empty());
    // all hidden: still in the way; a person's own settings among them is said so
    let b =
        read(&json!({ "blockers": [], "total": 0, "more_hidden": true, "hidden_settings": true }));
    assert!(!b.is_empty());
    assert_eq!(b.to_value()["hiddenSettings"], json!(true));
    // the approval's link to its mailing is the module's own: unlinked by its hook, not in the way
    let b = read(&json!({ "blockers": [
        { "object": "a1", "type": APPROVAL, "field": "mailing", "target": "m1" }
    ], "total": 1, "more_hidden": false }));
    assert!(b.is_empty());
    // at most as many as the kernel names
    let many: Vec<Value> = (0..150)
        .map(|i| json!({ "object": format!("d{i}"), "type": "dms:Note", "field": "f", "target": "m" }))
        .collect();
    let b = read(&json!({ "blockers": many, "total": 150, "more_hidden": false }));
    assert_eq!(b.blockers.len(), SHOWN);
    assert_eq!(b.total, 150);
}

#[test]
fn a_reference_made_between_the_question_and_the_delete_undoes_the_step() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mails = recipients_of(&h, &id);
    h.run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap();
    // the question sees nothing, the reference is there when the step deletes
    foreign_reference(&h, "doc1", &mails[0]);
    *h.blind_blockers.borrow_mut() = true;
    let e = discard_step(&h, &id).unwrap_err();
    assert_eq!(err_id(&e), "object.referenced");
    assert_eq!(err_params(&e)["blockers"][0]["object"], json!("doc1"));
    // the kernel undid the whole step: the cancel, the phase, the mails
    assert_eq!(recipients_of(&h, &id), mails);
    assert_eq!(h.attrs(&id, DISCARDING)["phase"], json!("cancel"));
    assert!(!h.blocker_questions.borrow().is_empty());
    *h.blind_blockers.borrow_mut() = false;
    unlink_source(&h, "doc1");
    discard_steps(&h, &id);
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_delete_the_kernel_would_refuse_for_another_reason_fails_before_anything_is_written() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mails = recipients_of(&h, &id);
    let refused = kerr("room.not_empty", 409, "the room is not empty", json!({}));
    *h.blockers_error.borrow_mut() = Some(refused);
    let e = h
        .run("discard", &json!({ "id": id, "then": "delete" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "room.not_empty");
    assert!(!h.carries(&id, DISCARDING));
    assert_eq!(recipients_of(&h, &id), mails);
}

#[test]
fn an_object_gone_already_is_left_out_and_a_refusal_about_hidden_ones_counts_as_hidden() {
    use crate::references::probe_delete;
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mails = recipients_of(&h, &id);
    foreign_reference(&h, "doc1", &mails[1]);
    // the kernel does not find one: it is gone, the rest is asked again
    let ids = vec![mails[0].clone(), "ghost".to_string(), mails[1].clone()];
    let b = probe_delete(&h, &ids).unwrap();
    assert_eq!(b.gone, vec!["ghost".to_string()]);
    assert_eq!(b.blockers[0]["object"], json!("doc1"));
    assert_eq!(h.blocker_questions.borrow().last().unwrap().len(), 2);
    assert!(!crate::references::unreferenced(&h, "ghost").unwrap());
    // a refusal about something the carrier cannot read: in the way, nothing named
    unlink_source(&h, "doc1");
    let refused = kerr("blockers.unavailable", 409, "refused", json!({}));
    *h.blockers_error.borrow_mut() = Some(refused);
    let e = h
        .run("discard", &json!({ "id": id, "then": "draft" }))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    let p = err_params(&e);
    assert_eq!(
        (p["blockers"].clone(), p["moreHidden"].clone()),
        (json!([]), json!(true))
    );
    assert!(!h.carries(&id, DISCARDING));
    *h.blockers_error.borrow_mut() = None;
    // more than the kernel names: the caller gets the number named and moreHidden
    let b = crate::references::read(&json!({ "blockers": [
        { "object": "doc1", "type": "dms:Document", "field": "source", "target": mails[0] }
    ], "total": 150, "more_hidden": false }));
    let b = b.for_caller(&h).unwrap();
    assert_eq!((b.total, b.more_hidden), (1, true));
}

#[test]
fn a_probe_at_a_waiting_mailing_of_an_older_version_writes_nothing() {
    let h = Fake::new();
    h.put(
        "old3",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "draft", "subject": "s", "body": "b", "status": "draft" }),
    );
    h.edit("old3", |o| {
        o.refs.insert("mailbox".into(), vec!["mb1".into()]);
    });
    for i in 0..2 {
        h.put(
            &format!("o3d{i}"),
            MODULE_ROOM,
            DELIVERY,
            json!({ "mailingId": "old3", "line": i + 2 }),
        );
    }
    foreign_reference(&h, "doc1", "o3d1");
    // the upgrade does not stay on it: it waits, nothing of it deleted
    upgrade_only(&h);
    assert_eq!(
        h.attrs("old3", MAILING)["upgradeWaiting"],
        json!(upgrade::REFERENCED)
    );
    assert_eq!(h.of_type(DELIVERY).len(), 2);
    let before = h.view("old3").unwrap();
    let p = h
        .run("discard", &json!({ "id": "old3", "probe": true }))
        .unwrap();
    assert_eq!(p["probe"], json!(true));
    assert_eq!(p["state"], json!("upgrade_pending"));
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(p["blockers"][0]["object"], json!("doc1"));
    assert_eq!(h.view("old3").unwrap(), before);
    assert_eq!(h.of_type(DELIVERY).len(), 2);
    // without probe it waits as well, and once resolved it is brought over
    let r = h.run("discard", &json!({ "id": "old3" })).unwrap();
    assert_eq!(r["upgradeWaiting"]["reason"], json!(upgrade::REFERENCED));
    unlink_source(&h, "doc1");
    let r = h.run("discard", &json!({ "id": "old3" })).unwrap();
    assert_eq!(r["state"], json!("draft"));
    assert!(h.of_type(DELIVERY).is_empty());
}

#[test]
fn a_clone_of_a_mailing_carries_no_state_of_its_source() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let hook = |types: Value, from: Value| {
        h.run(
            "checkMailing",
            &json!({ "on": "create", "phase": "before", "type": MAILING, "id": "cl1",
                "clonedFrom": from, "op": { "op": "create", "types": types } }),
        )
    };
    let draft = json!({ MAILING: { "name": "Copy", "subject": "s", "body": "b" } });
    assert!(hook(draft.clone(), json!(id)).is_ok());
    for t in [
        PREPARED, APPROVED, CLOSED, PREPARING, DISCARDING, HANDOVER, STOPPING,
    ] {
        let mut types = draft.clone();
        types[t] = json!({});
        let e = hook(types.clone(), json!(id)).unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{t}");
        // the carrier's clone too
        let e = h
            .run_as_system(
                "checkMailing",
                &json!({ "on": "create", "phase": "before", "type": MAILING, "id": "cl1",
                    "clonedFrom": id, "op": { "op": "create", "types": types } }),
            )
            .unwrap_err();
        assert_eq!(err_id(&e), "massmail.module_only", "{t}");
    }
    // nor the state of an older version
    let mut old = draft.clone();
    old[MAILING]["status"] = json!("approved");
    assert_eq!(
        err_id(&hook(old, json!(id)).unwrap_err()),
        "massmail.module_only"
    );
    // a create without clonedFrom is no clone
    let mut types = draft.clone();
    types[PREPARED] = json!({});
    assert!(hook(types, Value::Null).is_ok());
}

#[test]
fn a_row_of_an_older_version_the_kernel_would_not_delete_does_not_hold_the_upgrade() {
    let h = Fake::new();
    h.put(
        "old4",
        MODULE_ROOM,
        MAILING,
        json!({ "name": "draft", "subject": "s", "body": "b", "status": "draft" }),
    );
    h.put(
        "o4d0",
        MODULE_ROOM,
        DELIVERY,
        json!({ "mailingId": "old4", "line": 2 }),
    );
    let refused = kerr("object.frozen", 409, "frozen", json!({}));
    *h.blockers_error.borrow_mut() = Some(refused);
    upgrade_only(&h);
    assert_eq!(
        h.attrs("old4", MAILING)["upgradeWaiting"],
        json!("error:object.frozen")
    );
    assert!(h.exists("o4d0"));
}

#[test]
fn a_probe_at_a_waiting_cancelled_mailing_asks_nothing() {
    let h = Fake::new();
    legacy_with_queued(&h, "oc2", "cancelled", 1);
    upgrade_only(&h);
    assert_eq!(h.attrs("oc2", MAILING)["upgradeWaiting"], json!("pending"));
    h.blocker_questions.borrow_mut().clear();
    let p = h
        .run("discard", &json!({ "id": "oc2", "probe": true }))
        .unwrap();
    assert_eq!(p["state"], json!("upgrade_pending"));
    assert_eq!(p["allowed"], json!(true));
    assert!(h.blocker_questions.borrow().is_empty());
}

#[test]
fn a_mail_of_a_mailing_is_never_cloned() {
    let h = Fake::new();
    let params = |from: Value| {
        json!({ "on": "create", "phase": "before", "type": RECIPIENT, "id": "mc1",
            "clonedFrom": from, "op": { "op": "create", "types": { RECIPIENT: { "mailingId": "m1", "line": 2 } } } })
    };
    let e = h.run("checkRecipient", &params(json!("m0"))).unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    let e = h
        .run_as_system("checkRecipient", &params(json!("m0")))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
    // the module's own create is no clone
    assert!(
        h.run_as_system("checkRecipient", &params(Value::Null))
            .is_ok()
    );
}

#[test]
fn a_portion_starts_no_further_row_once_its_time_is_up() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    // every reading of the clock takes half a second: a portion ends after a few rows
    *h.tick.borrow_mut() = 500;
    let answers = prepare_all(&h, &id);
    let first = answers[0]["progress"]["done"].as_u64().unwrap();
    assert!(
        first >= 1 && first < prepare::PORTION_ROWS as u64,
        "{first}"
    );
    assert!(answers.len() > 3);
    assert_eq!(recipients_of(&h, &id).len(), 60);
    assert_eq!(state_of(&h, &id), "checked");
    // however slow, every portion makes at least one row
    let id = new_mailing(&h, &mailing_params());
    *h.tick.borrow_mut() = 0;
    accept(&h, &id, &list_of(30)).unwrap();
    *h.tick.borrow_mut() = 10_000;
    h.as_("acct-drone");
    let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
    assert_eq!(r["progress"]["done"], json!(1));
    assert_eq!(r["more"], json!(true));
    h.as_("acct-author");
}

#[test]
fn a_short_list_is_left_to_the_drone_once_the_time_is_up() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    *h.tick.borrow_mut() = 10_000;
    let r = accept(&h, &id, &list_of(prepare::SHORT_ROWS)).unwrap();
    assert_eq!(r["prepared"], json!(false));
    assert_eq!(state_of(&h, &id), "preparing");
    assert_eq!(h.attrs(&id, PREPARING)["done"], json!(1));
    *h.tick.borrow_mut() = 0;
    prepare_all(&h, &id);
    assert_eq!(recipients_of(&h, &id).len(), prepare::SHORT_ROWS);
    assert_eq!(state_of(&h, &id), "checked");
}

#[test]
fn the_check_of_the_lines_reads_only_what_the_order_recorded() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(60)).unwrap();
    h.as_("acct-drone");
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    h.system_gets.borrow_mut().clear();
    h.system_queries.borrow_mut().clear();
    h.run("stepPrepare", &json!({ "id": id })).unwrap();
    h.as_("acct-author");
    let mails = recipients_of(&h, &id);
    assert_eq!(mails.len(), 50);
    // each mail of this portion once at most
    let read: Vec<String> = h
        .system_gets
        .borrow()
        .iter()
        .filter(|g| mails.contains(g))
        .cloned()
        .collect();
    assert!(read.len() <= prepare::PORTION_ROWS, "{}", read.len());
    // and the mails and rows of the mailing only for the lines of the order
    let whole = format!("mailingId = '{id}'");
    for (t, w) in h.system_queries.borrow().iter() {
        if t == RECIPIENT || t == ROW {
            assert!(w != &whole, "{t}: {w}");
        }
    }
    // the check still refuses a line recorded twice
    let dup = mails[30].clone();
    let line = h.attrs(&dup, RECIPIENT)["line"].clone();
    // also when the order changes mails of two mailings, the other one first
    let other = new_mailing(&h, &mailing_params());
    h.put("mx", MAIL_ROOM, MAIL, json!({ "title": "x" }));
    h.put("my", MAIL_ROOM, MAIL, json!({ "title": "y" }));
    let r = h.job(|| {
        h.order_as_system(&json!([
            { "op": "attach", "id": "mx", "type": RECIPIENT, "values": { "mailingId": other, "line": 99 } },
            { "op": "attach", "id": "my", "type": RECIPIENT, "values": { "mailingId": id, "line": line } },
        ]))
    });
    assert_eq!(err_id(&r.unwrap_err()), "massmail.duplicate_line");
}

#[test]
fn two_mails_of_one_mailing_with_the_same_line_in_one_order_are_refused() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.put("mx", MAIL_ROOM, MAIL, json!({ "title": "x" }));
    h.put("my", MAIL_ROOM, MAIL, json!({ "title": "y" }));
    let r = h.job(|| {
        h.order_as_system(&json!([
            { "op": "attach", "id": "mx", "type": RECIPIENT, "values": { "mailingId": id, "line": 7 } },
            { "op": "attach", "id": "my", "type": RECIPIENT, "values": { "mailingId": id, "line": 7 } },
        ]))
    });
    assert_eq!(err_id(&r.unwrap_err()), "massmail.duplicate_line");
}

#[test]
fn the_drone_goes_on_after_a_short_way_stopped_by_time() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    *h.tick.borrow_mut() = 10_000;
    let r = accept(&h, &id, &list_of(prepare::SHORT_ROWS)).unwrap();
    assert_eq!(r["prepared"], json!(false));
    *h.tick.borrow_mut() = 0;
    assert_eq!(h.attrs(&id, PREPARING)["done"], json!(1));
    // the drone's run goes on with its second portion: not taken for one written already
    h.as_("acct-drone");
    let r = h
        .run("stepPrepare", &json!({ "id": id, "portion": 2 }))
        .unwrap();
    assert!(r.get("repeated").is_none(), "{r}");
    assert_eq!(r["more"], json!(false));
    assert_eq!(r["progress"]["done"], json!(prepare::SHORT_ROWS));
    h.as_("acct-author");
    assert_eq!(recipients_of(&h, &id).len(), prepare::SHORT_ROWS);
    assert_eq!(state_of(&h, &id), "checked");
}

/// An asset of `owner` (linked over `end`) with content, as a client adds one.
fn put_asset(h: &Fake, id: &str, owner: &str, end: &str, name: &str, role: &str) {
    h.put(
        id,
        MODULE_ROOM,
        ASSET,
        json!({ "ownerId": owner, "name": name, "role": role }),
    );
    h.edit(id, |o| {
        o.content = Some((
            b"%PDF-1.4 x".to_vec(),
            "application/pdf".into(),
            name.into(),
        ));
        o.refs.insert(end.into(), vec![owner.into()]);
    });
}

/// The kernel's clone of an asset: its values (`ownerId` of the source, as a kernel without the
/// mark would take it over), hanging at `whole`; then the create hook with `clonedFrom`.
fn clone_asset(h: &Fake, from: &str, id: &str, whole: &str, end: &str) {
    let a = h.attrs(from, ASSET);
    put_asset(
        h,
        id,
        a["ownerId"].as_str().unwrap(),
        end,
        a["name"].as_str().unwrap(),
        a["role"].as_str().unwrap(),
    );
    h.edit(id, |o| {
        o.refs.insert(end.into(), vec![whole.into()]);
    });
    h.run(
        "onAssetCloned",
        &json!({ "on": "create", "phase": "after", "type": ASSET, "id": id, "clonedFrom": from,
            "op": { "op": "create", "types": { ASSET: { "name": a["name"], "role": a["role"] } } } }),
    )
    .unwrap();
}

fn fingerprint(h: &Fake, id: &str) -> String {
    let m = mailing::load(h, id, true).unwrap();
    mailing::input_fingerprint(h, &m).unwrap()
}

fn attachments(h: &Fake, id: &str) -> usize {
    let m = mailing::load(h, id, true).unwrap();
    entry::inputs(h, &m, true).unwrap().attachments.len()
}

#[test]
fn a_cloned_asset_belongs_to_the_clone_and_leaves_the_source_as_it_was() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    put_asset(&h, "img1", &id, "mailing", "logo2.png", "asset");
    put_asset(&h, "att1", &id, "mailing", "agenda.pdf", "attachment");
    let source = fingerprint(&h, &id);
    assert_eq!(attachments(&h, &id), 1);
    // the clone of the mailing, with its assets cloned along
    let cl = new_mailing(&h, &mailing_params());
    let bare = fingerprint(&h, &cl);
    clone_asset(&h, "img1", "img1c", &cl, "mailing");
    clone_asset(&h, "att1", "att1c", &cl, "mailing");
    assert_eq!(h.attrs("img1c", ASSET)["ownerId"], json!(cl));
    assert_eq!(h.attrs("att1c", ASSET)["ownerId"], json!(cl));
    assert_eq!(attachments(&h, &cl), 1);
    assert_ne!(fingerprint(&h, &cl), bare);
    // the source neither counts the copies nor changes
    assert_eq!(fingerprint(&h, &id), source);
    assert_eq!(attachments(&h, &id), 1);
    // an asset that names an owner it does not hang at counts for nobody
    put_asset(&h, "stray", &id, "mailing", "stray.pdf", "attachment");
    h.edit("stray", |o| {
        o.refs.insert("mailing".into(), vec![cl.clone()]);
    });
    assert_eq!(fingerprint(&h, &id), source);
    assert_eq!(attachments(&h, &id), 1);
}

#[test]
fn a_cloned_letterhead_takes_its_assets_along() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    let source = fingerprint(&h, &id);
    let lh = h.view("lh1").unwrap();
    h.put(
        "lh2",
        MODULE_ROOM,
        LETTERHEAD,
        part(&lh, LETTERHEAD).cloned().map(Value::Object).unwrap(),
    );
    clone_asset(&h, "as0", "as0c", "lh2", "letterhead");
    clone_asset(&h, "as1", "as1c", "lh2", "letterhead");
    assert_eq!(h.attrs("as0c", ASSET)["ownerId"], json!("lh2"));
    assert_eq!(fingerprint(&h, &id), source);
    // a mailing of the clone finds the assets of its letterhead
    let other = new_mailing(&h, &mailing_params());
    h.edit(&other, |o| {
        o.refs.insert("letterhead".into(), vec!["lh2".into()]);
    });
    let m = mailing::load(&h, &other, true).unwrap();
    let fp_clone = mailing::input_fingerprint(&h, &m).unwrap();
    h.edit("as0c", |o| {
        o.version += 1;
    });
    assert_ne!(fingerprint(&h, &other), fp_clone);
    // a create that is no clone is left alone
    h.run(
        "onAssetCloned",
        &json!({ "on": "create", "phase": "after", "type": ASSET, "id": "as0c", "clonedFrom": null }),
    )
    .unwrap();
}

#[test]
fn a_mailing_that_keeps_an_old_list_as_content_is_not_cloned() {
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    h.edit(&id, |o| {
        o.content = Some((
            b"to\na@example.org\n".to_vec(),
            "text/csv".into(),
            "list.csv".into(),
        ));
    });
    let p = json!({ "on": "create", "phase": "before", "type": MAILING, "id": "cl1",
        "clonedFrom": id, "op": { "op": "create", "types": { MAILING: { "name": "Copy", "subject": "s", "body": "b" } } } });
    assert_eq!(
        err_id(&h.run("checkMailing", &p).unwrap_err()),
        "massmail.module_only"
    );
    assert_eq!(
        err_id(&h.run_as_system("checkMailing", &p).unwrap_err()),
        "massmail.module_only"
    );
    // a source the module cannot read is refused as well
    let mut p = p;
    p["clonedFrom"] = json!("gone");
    assert_eq!(
        err_id(&h.run("checkMailing", &p).unwrap_err()),
        "massmail.module_only"
    );
}

// ---------- time budgets and bounded questions ----------

#[test]
fn a_portion_of_the_hand_over_stops_once_its_time_is_spent() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(6));
    approve(&h, &id, 6).unwrap();
    h.as_("acct-drone");
    // every reading of the clock moves it on by the whole time of a portion
    *h.tick.borrow_mut() = mailing::STEP_MS;
    let r = h.run("stepHandOver", &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], json!(true));
    assert_eq!(r["progress"]["done"], json!(1));
    assert_eq!(h.of_type(SEND_ORDER).len(), 1, "at least one, no more");
    let mut calls = 1;
    while h.run("stepHandOver", &json!({ "id": id })).unwrap()["more"] == json!(true) {
        calls += 1;
        assert!(calls < 20);
    }
    *h.tick.borrow_mut() = 0;
    // one call per mail: five answered more, the sixth not
    assert_eq!(calls, 5);
    assert_eq!(h.of_type(SEND_ORDER).len(), 6);
    assert!(!h.carries(&id, HANDOVER));
    // with time left a portion goes on to its bound
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(6));
    approve(&h, &id, 6).unwrap();
    h.as_("acct-drone");
    let r = h.run("stepHandOver", &json!({ "id": id })).unwrap();
    assert_eq!(r["more"], json!(false));
    assert_eq!(h.of_type(SEND_ORDER).len(), 6);
}

#[test]
fn a_step_of_discarding_deletes_mails_while_its_time_lasts() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(4));
    h.run("discard", &json!({ "id": id })).unwrap();
    *h.tick.borrow_mut() = mailing::STEP_MS;
    let phases = discard_steps(&h, &id);
    *h.tick.borrow_mut() = 0;
    // one mail per step of `mails`
    assert_eq!(
        phases.iter().filter(|p| *p == "mails").count(),
        4,
        "{phases:?}"
    );
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn discard_asks_about_a_sample_and_the_steps_about_the_rest() {
    let h = Fake::new();
    let n = discard::SAMPLE + 20;
    let id = prepared(&h, &mailing_params(), &list_of(n));
    let mut mails = recipients_of(&h, &id);
    mails.sort();
    assert_eq!(mails.len(), n);
    // a reference to a mail beyond the sample
    let last = mails.last().unwrap().clone();
    foreign_reference(&h, "doc1", &last);
    h.blocker_questions.borrow_mut().clear();
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["allowed"], json!(true));
    assert_eq!(p["more"], json!(true));
    assert!(
        h.blocker_questions
            .borrow()
            .iter()
            .all(|q| q.len() <= discard::SAMPLE)
    );
    // one within it is named
    foreign_reference(&h, "doc2", &mails[0]);
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(p["blockers"][0]["object"], json!("doc2"));
    unlink_source(&h, "doc2");
    // discarding starts; the step that reaches the mail beyond the sample stops there
    h.run("discard", &json!({ "id": id })).unwrap();
    let mut refused = None;
    for _ in 0..40 {
        match discard_step(&h, &id) {
            Ok(r) if r["more"] == json!(true) => {}
            Ok(_) => break,
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    assert_eq!(err_id(&refused.unwrap()), "massmail.referenced");
    assert!(h.exists(&last));
    unlink_source(&h, "doc1");
    discard_steps(&h, &id);
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(state_of(&h, &id), "draft");
}

#[test]
fn a_reference_the_carrier_cannot_read_is_named_to_the_caller_who_reads_it() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    let mails = recipients_of(&h, &id);
    // a person's task in a room the carrier does not reach
    foreign_reference(&h, "task1", &mails[1]);
    h.carrier_blind.borrow_mut().insert("task1".into());
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(p["blockers"][0]["object"], json!("task1"));
    assert_eq!(
        (p["total"].clone(), p["moreHidden"].clone()),
        (json!(1), json!(false))
    );
    let e = h.run("discard", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.referenced");
    assert_eq!(err_params(&e)["blockers"][0]["object"], json!("task1"));
    // one the caller cannot read either stays hidden
    h.hidden.borrow_mut().insert("task1".into());
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["allowed"], json!(false));
    assert_eq!(
        (p["blockers"].clone(), p["moreHidden"].clone()),
        (json!([]), json!(true))
    );
    // with nothing in the way the caller is not asked at all
    h.hidden.borrow_mut().remove("task1");
    unlink_source(&h, "task1");
    h.caller_blocker_questions.borrow_mut().clear();
    let p = h
        .run("discard", &json!({ "id": id, "probe": true }))
        .unwrap();
    assert_eq!(p["allowed"], json!(true));
    assert!(h.caller_blocker_questions.borrow().is_empty());
}

#[test]
fn ending_before_the_hand_over_deletes_the_mails_never_handed_over() {
    let h = Fake::new();
    let n = stop::UNSENT_PORTION + 5;
    let id = prepared(&h, &mailing_params(), &list_of(n));
    approve(&h, &id, n as u64).unwrap();
    let mails = recipients_of(&h, &id);
    // one is held by a reference from outside: it stays
    foreign_reference(&h, "doc1", &mails[2]);
    h.as_("acct-approver");
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    h.as_("acct-drone");
    let mut steps = 0;
    loop {
        let r = h.run("stepCancel", &json!({ "id": id })).unwrap();
        steps += 1;
        assert!(steps < 10);
        if r["more"] != json!(true) {
            assert_eq!(r["unsent"], json!(n - 1));
            break;
        }
    }
    assert!(steps >= 2, "in portions");
    h.as_("acct-author");
    assert_eq!(recipients_of(&h, &id), vec![mails[2].clone()]);
    let c = h.attrs(&id, CLOSED);
    assert_eq!(c["reason"], json!("ended"));
    assert_eq!(
        (c["mails"].clone(), c["handed"].clone()),
        (json!(n), json!(0))
    );
    assert!(!h.carries(&id, STOPPING));
    // a person cannot write the module's numbers at the stopping
    let other = prepared(&h, &mailing_params(), &list_of(2));
    approve(&h, &other, 2).unwrap();
    h.as_("acct-approver");
    let e = h
        .client_order(json!([{ "op": "attach", "id": other, "type": STOPPING,
            "values": { "at": "2026-12-01T00:00:00Z", "final": true, "unsent": 9 } }]))
        .unwrap_err();
    assert_eq!(err_id(&e), "massmail.module_only");
}

#[test]
fn ending_deletes_the_mails_never_handed_over_while_its_time_lasts() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(3));
    approve(&h, &id, 3).unwrap();
    h.as_("acct-approver");
    h.run("stop", &json!({ "id": id, "final": true })).unwrap();
    h.as_("acct-drone");
    *h.tick.borrow_mut() = mailing::STEP_MS;
    let mut steps = 0;
    while h.run("stepCancel", &json!({ "id": id })).unwrap()["more"] == json!(true) {
        steps += 1;
        assert!(steps < 20);
    }
    *h.tick.borrow_mut() = 0;
    // the section of `mail` spends the time of the first step; then one mail per step
    assert!(steps >= 3, "{steps}");
    h.as_("acct-author");
    assert!(recipients_of(&h, &id).is_empty());
    assert_eq!(h.attrs(&id, CLOSED)["mails"], json!(3));
    // the campaign can go at `mail`
    let r = h
        .job(|| {
            h.call_as_system(
                "mail:deleteCampaign",
                &json!({ "mailbox": "mb1", "campaign": id, "probe": true }),
            )
        })
        .unwrap();
    assert_eq!(r["deletable"], json!(true), "{r}");
}

#[test]
fn the_last_call_of_a_long_preparation_marks_it_prepared_and_counts() {
    let h = Fake::new();
    let n = prepare::APART_ROWS + 1;
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(n)).unwrap();
    let answers = prepare_all(&h, &id);
    let last = answers.last().unwrap();
    let before = &answers[answers.len() - 2];
    // the portion before wrote the last rows and said more; the last call wrote none
    assert_eq!(before["more"], json!(true));
    assert_eq!(before["progress"]["done"], json!(n));
    assert_eq!(last["more"], json!(false));
    assert_eq!(state_of(&h, &id), "checked");
    assert_eq!(recipients_of(&h, &id).len(), n);
    // a count that does not fit refuses the call that marks it prepared
    let h = Fake::new();
    let id = new_mailing(&h, &mailing_params());
    accept(&h, &id, &list_of(n)).unwrap();
    h.as_("acct-drone");
    loop {
        let r = h.run("stepPrepare", &json!({ "id": id })).unwrap();
        if r["progress"]["done"] == json!(n) {
            break;
        }
    }
    let one = recipients_of(&h, &id)[0].clone();
    h.k.borrow_mut().objects.remove(&one);
    let e = h.run("stepPrepare", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "massmail.mails_mismatch");
    h.as_("acct-author");
}

#[test]
fn a_write_committed_between_the_read_of_a_step_and_its_orders_refuses_the_step() {
    let h = Fake::new();
    let id = prepared(&h, &mailing_params(), &list_of(6));
    approve(&h, &id, 6).unwrap();
    h.as_("acct-drone");
    // a stop, say, commits right after the step read the mailing
    *h.race_after_get.borrow_mut() = Some(id.clone());
    let e = h.run("stepHandOver", &json!({ "id": id })).unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
    assert!(h.of_type(SEND_ORDER).is_empty(), "nothing handed over");
    // tried again, it goes on
    hand_over_all(&h, &id);
    assert_eq!(h.of_type(SEND_ORDER).len(), 6);
    // as the kernel: an order that does not lock the mailing is not bound by its version
    let h2 = Fake::new();
    let id2 = prepared(&h2, &mailing_params(), &list_of(2));
    let mail = recipients_of(&h2, &id2)[0].clone();
    let v = crate::mailing::version_of(&h2.view(&id2).unwrap());
    h2.edit(&id2, |_| {});
    h2.job(|| {
        h2.order_as_system(&json!({ "ops": [{ "op": "hold", "id": mail }],
            "expectVersions": { (id2.as_str()): v.clone() } }))
    })
    .unwrap();
    let e = h2
        .job(|| {
            h2.order_as_system(&json!({ "ops": [{ "op": "hold", "id": id2 }],
                "expectVersions": { (id2.as_str()): v } }))
        })
        .unwrap_err();
    assert_eq!(err_id(&e), "version.changed");
}
