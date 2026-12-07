//! The contract with the sending drone (an SMTP drone that works one job at a time): `sendJob`
//! hands out one queued delivery, `sent` takes the report. The module itself never sends.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::*;

fn not_a_delivery(id: &str) -> String {
    error(
        "massmail.not_a_delivery",
        "the object is not a delivery",
        json!({ "id": id, "hint": "give the id of a massmail:Delivery" }),
    )
}

/// The wait before the next try after `retry`: 1, 2, 4 … minutes, at most 6 hours.
pub fn retry_wait(attempts: u64) -> chrono::Duration {
    let minutes = 1i64 << attempts.saturating_sub(1).min(9);
    chrono::Duration::minutes(minutes.min(360))
}

/// `sendJob {id}`: what the sending drone needs for one queued delivery: the message (`eml`,
/// base64), the envelope recipients (`rcpt`, fixed when the mail was built), the mailbox to send
/// from (of the mailing) and `messageId`. It reads in the caller's identity; a delivery of a
/// cancelled mailing is refused.
pub fn send_job(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued delivery")?;
    let view = host.get(&id)?;
    let attrs = part(&view, DELIVERY).ok_or_else(|| not_a_delivery(&id))?;
    let current = attr_str(attrs, "status");
    if current.as_deref() != Some("queued") {
        return Err(error(
            "massmail.not_queued",
            "the delivery is not queued for sending",
            json!({ "id": id, "status": current, "hint": "take deliveries from the filter readyToSend" }),
        ));
    }
    let mailing = refs(&view, "mailing")
        .into_iter()
        .next()
        .or_else(|| attr_str(attrs, "mailingId"))
        .ok_or_else(|| not_a_delivery(&id))?;
    let mv = host.get(&mailing)?;
    let ma = part(&mv, MAILING).ok_or_else(|| not_a_delivery(&id))?;
    if attr_str(ma, "status").as_deref() != Some("approved") {
        return Err(error(
            "massmail.cancelled",
            "the mailing is not approved (any more)",
            json!({ "id": id, "mailing": mailing, "hint": "report it as failed" }),
        ));
    }
    let mb = refs(&mv, "mailbox").into_iter().next().ok_or_else(|| {
        error(
            "massmail.no_sender",
            "the mailing has no mailbox",
            json!({ "id": mailing, "hint": "report it as failed" }),
        )
    })?;
    let rcpt = attr_list(attrs, "rcpt");
    if rcpt.is_empty() {
        return Err(error(
            "massmail.no_recipient",
            "the delivery has no recipient",
            json!({ "id": id, "hint": "report it as failed" }),
        ));
    }
    let eml = host.content(&id)?;
    Ok(
        json!({ "eml": B64.encode(&eml), "rcpt": rcpt, "mailbox": mb, "messageId": attr_str(attrs, "messageId") }),
    )
}

/// `sent {id, status, at?, error?, smtpResponse?}`: the drone's report on one delivery. `sent`
/// (or `done`) and `failed` are final; `retry` keeps it queued and parks it for a while
/// (`retryAfter`). Only the dispatcher (write on `massmail:Delivery`) reports; the delivery is
/// written by the carrier, guarded by its version so that two reports do not both count.
pub fn sent(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let id = id_param(params, "give the id of the queued delivery")?;
    let status = match str_param(params, "status").as_deref() {
        Some("sent" | "done") => "sent",
        Some("failed") => "failed",
        Some("retry") => "retry",
        _ => {
            return Err(bad(
                "status",
                "status must be sent (or done), failed or retry",
                "report sent, failed (giving up) or retry (trying again later)",
            ));
        }
    };
    let at = match str_param(params, "at") {
        None => host.now(),
        Some(s) => DateTime::parse_from_rfc3339(&s)
            .map_err(|_| {
                bad(
                    "at",
                    "at is not an RFC 3339 time",
                    "for example 2026-12-04T19:00:00Z",
                )
            })?
            .with_timezone(&Utc),
    };
    let not_dispatcher = || {
        error(
            "massmail.not_dispatcher",
            "the delivery is not queued for you",
            json!({ "id": id, "hint": "report only deliveries taken from the filter readyToSend, as the sending drone" }),
        )
    };
    let view = host.get(&id).map_err(|_| not_dispatcher())?;
    let attrs = part(&view, DELIVERY).ok_or_else(|| not_a_delivery(&id))?;
    let current = attr_str(attrs, "status");
    if current.as_deref() != Some("queued") {
        return Err(error(
            "massmail.not_queued",
            "the delivery is not queued for sending",
            json!({ "id": id, "status": current, "hint": "nothing to report: it was reported already, cancelled or never queued" }),
        ));
    }
    if !host.may(&id, "write@massmail:Delivery")? {
        return Err(not_dispatcher());
    }
    let attempts = attrs
        .get("sendAttempts")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        + 1;
    let mut a = Map::new();
    a.insert("sendAttempts".into(), json!(attempts));
    match status {
        "sent" => {
            a.insert("status".into(), json!("sent"));
            a.insert("sentAt".into(), json!(stamp(at)));
            a.insert("retryAfter".into(), Value::Null);
            a.insert("sendError".into(), Value::Null);
        }
        "failed" => {
            a.insert("status".into(), json!("failed"));
            a.insert("retryAfter".into(), Value::Null);
        }
        // the wait counts from now, not from `at`, so a wrong clock of the drone cannot park it
        _ => {
            a.insert(
                "retryAfter".into(),
                json!(stamp(host.now() + retry_wait(attempts))),
            );
        }
    }
    if let Some(e) = params
        .get("error")
        .and_then(Value::as_str)
        .map(|s| line(s, 2000))
        .filter(|s| !s.is_empty())
    {
        a.insert("sendError".into(), json!(e));
    }
    if let Some(r) = params
        .get("smtpResponse")
        .and_then(Value::as_str)
        .map(|s| line(s, 2000))
        .filter(|s| !s.is_empty())
    {
        a.insert("smtpResponse".into(), json!(r));
    }
    let ops = json!([{ "op": "update", "id": id, "types": { DELIVERY: a } }]);
    match view.get("_version").and_then(Value::as_i64) {
        Some(v) => host.order_as_system(&json!({ "ops": ops, "expectVersions": { &id: v } }))?,
        None => host.order_as_system(&ops)?,
    };
    let new_status = if status == "retry" { "queued" } else { status };
    Ok(json!({ "delivery": id, "status": new_status, "sendAttempts": attempts }))
}
