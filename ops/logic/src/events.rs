//! What the mail provider reports after sending (Amazon SES over SNS/SQS): bounces, complaints,
//! deliveries. The event drone (`i3cm-ses-events`) finds the delivery by the SES tag
//! `massmail-delivery` and calls `recordEvent`.

use serde_json::{Map, Value, json};

use crate::*;

/// Kinds of events and the outcome each sets on the delivery (`None`: recorded only).
fn outcome(kind: &str, sub: Option<&str>) -> Option<&'static str> {
    match kind {
        "delivery" => Some("delivered"),
        // a transient bounce is no final word: the provider tries again
        "bounce" if sub != Some("Transient") => Some("bounced"),
        "complaint" => Some("complained"),
        "reject" => Some("bounced"),
        _ => None,
    }
}

/// Outcomes ranked: a later, weaker event does not overwrite a stronger one.
fn rank(o: Option<&str>) -> u8 {
    match o {
        Some("complained") => 3,
        Some("bounced") => 2,
        Some("delivered") => 1,
        _ => 0,
    }
}

/// `recordEvent {delivery, kind, eventKey, at?, subType?, recipients?, diagnostic?, messageId?}`:
/// stores one `massmail:Event` at the delivery and sets its `outcome` (delivered, bounced,
/// complained). `kind` is delivery, bounce, complaint, reject, deliveryDelay, send, open, click or
/// renderingFailure; `eventKey` is the provider's id of the event (the SNS message id), so a
/// repeated report is recorded once (`duplicate: true`). Only the event sink (create on
/// `massmail:Event`) reports.
pub fn record_event(host: &dyn Host, params: &Value) -> Result<Value, String> {
    let delivery = str_param(params, "delivery").ok_or_else(|| {
        bad(
            "delivery",
            "delivery is required",
            "give the id from the SES tag massmail-delivery",
        )
    })?;
    let kind = str_param(params, "kind").ok_or_else(|| {
        bad(
            "kind",
            "kind is required",
            "for example bounce, complaint or delivery",
        )
    })?;
    const KINDS: [&str; 9] = [
        "delivery",
        "bounce",
        "complaint",
        "reject",
        "deliveryDelay",
        "send",
        "open",
        "click",
        "renderingFailure",
    ];
    if !KINDS.contains(&kind.as_str()) {
        return Err(bad(
            "kind",
            "unknown kind",
            &format!("one of {}", KINDS.join(", ")),
        ));
    }
    let key = str_param(params, "eventKey").ok_or_else(|| {
        bad(
            "eventKey",
            "eventKey is required",
            "give the provider's id of the event (SNS MessageId)",
        )
    })?;
    if key.len() > 200
        || key
            .chars()
            .any(|c| c.is_control() || c == '\'' || c == '\\')
    {
        return Err(bad(
            "eventKey",
            "eventKey is not a plain id",
            "give the SNS MessageId as it came",
        ));
    }
    if !host.may(&delivery, "create@massmail:Event")? {
        return Err(error(
            "massmail.not_event_sink",
            "you may not record events here",
            json!({ "id": delivery, "hint": "events are recorded by the event drone (profile eventSink)" }),
        ));
    }
    let view = host.get_as_system(&delivery).map_err(|_| error("massmail.not_a_delivery", "no such delivery", json!({ "id": delivery, "hint": "the tag names a delivery that is gone; delete the event" })))?;
    let attrs = part(&view, DELIVERY).ok_or_else(|| {
        error(
            "massmail.not_a_delivery",
            "the object is not a delivery",
            json!({ "id": delivery, "hint": "check the tag massmail-delivery" }),
        )
    })?;
    let found = host.query_as_system(
        EVENT,
        &json!({ "where": format!("eventKey = '{key}'"), "limit": 1 }),
    )?;
    if let Some(e) = items(&found).0.first() {
        return Ok(json!({ "event": e.get("id"), "delivery": delivery, "duplicate": true }));
    }
    let sub = str_param(params, "subType").map(|s| line(&s, 100));
    let at = str_param(params, "at")
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
        .map(|t| stamp(t.with_timezone(&chrono::Utc)))
        .unwrap_or_else(|| stamp(host.now()));
    let mut e = Map::new();
    e.insert("deliveryId".into(), json!(delivery));
    e.insert("kind".into(), json!(kind));
    e.insert("eventKey".into(), json!(key));
    e.insert("at".into(), json!(at));
    if let Some(s) = &sub {
        e.insert("subType".into(), json!(s));
    }
    let recipients: Vec<String> = params
        .get("recipients")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .take(50)
                .map(|s| line(s, 320))
                .collect()
        })
        .unwrap_or_default();
    if !recipients.is_empty() {
        e.insert("recipients".into(), json!(recipients));
    }
    if let Some(d) = params
        .get("diagnostic")
        .and_then(Value::as_str)
        .map(|s| line(s, 2000))
        .filter(|s| !s.is_empty())
    {
        e.insert("diagnostic".into(), json!(d));
    }
    if let Some(m) = str_param(params, "messageId") {
        e.insert("providerMessageId".into(), json!(line(&m, 300)));
    }
    let room = view
        .get("room")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut ops = vec![
        json!({ "op": "create", "ref": "e", "room": room, "types": { EVENT: e } }),
        json!({ "op": "link", "reference": LINK_EVENT, "from": "e", "to": delivery }),
    ];
    let new = outcome(&kind, sub.as_deref());
    let old = attr_str(attrs, "outcome");
    let set = new.is_some() && rank(new) > rank(old.as_deref());
    if set {
        ops.push(json!({ "op": "update", "id": delivery, "types": { DELIVERY: { "outcome": new, "outcomeAt": at } } }));
    }
    let r = host.order_as_system(&Value::Array(ops))?;
    Ok(
        json!({ "event": r.get("e"), "delivery": delivery, "outcome": if set { new.map(String::from) } else { old } }),
    )
}
