//! SES events as they arrive in SQS, and the `recordEvent` call they become.

use serde_json::{Value, json};

/// The SES tag that names the delivery (set by the massmail module when it builds the mail).
pub const DELIVERY_TAG: &str = "massmail-delivery";

/// What one queue message means.
#[derive(Debug, PartialEq)]
pub enum Parsed {
    /// An event for a delivery of the massmail module: the parameters of `recordEvent`.
    Record(Value),
    /// An SES event without the tag: sent by something else through the same configuration set.
    Foreign,
    /// An SNS notice that is no event ("Successfully validated SNS topic …").
    Notice,
}

fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for p in path {
        cur = cur.get(*p)?;
    }
    cur.as_str().filter(|s| !s.is_empty())
}

fn addresses(list: &Value, field: Option<&str>) -> Vec<String> {
    list.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| match field {
                    Some(f) => r.get(f).and_then(Value::as_str),
                    None => r.as_str(),
                })
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// SES names (event publishing `eventType`, identity notifications `notificationType`) to the
/// kinds of `recordEvent`.
fn kind(name: &str) -> Option<&'static str> {
    Some(match name {
        "Bounce" => "bounce",
        "Complaint" => "complaint",
        "Delivery" => "delivery",
        "Reject" => "reject",
        "DeliveryDelay" => "deliveryDelay",
        "Send" => "send",
        "Open" => "open",
        "Click" => "click",
        "Rendering Failure" => "renderingFailure",
        _ => return None,
    })
}

/// Reads one SQS message body: an SNS notification whose `Message` holds the SES event, or (raw
/// message delivery) the SES event itself. `sqs_id` is the SQS MessageId, the event key when
/// there is no SNS MessageId.
pub fn parse(body: &str, sqs_id: &str) -> Result<Parsed, String> {
    let outer: Value = serde_json::from_str(body).map_err(|_| "the queue message is not JSON".to_string())?;
    let (ev, key) = match outer.get("Message").and_then(Value::as_str) {
        Some(m) => match serde_json::from_str::<Value>(m) {
            Ok(v) => (v, s(&outer, &["MessageId"]).unwrap_or(sqs_id).to_string()),
            Err(_) => return Ok(Parsed::Notice),
        },
        None => (outer.clone(), sqs_id.to_string()),
    };
    let name = s(&ev, &["eventType"]).or_else(|| s(&ev, &["notificationType"])).unwrap_or_default();
    if name == "AmazonSnsSubscriptionSucceeded" {
        return Ok(Parsed::Notice);
    }
    let Some(kind) = kind(name) else {
        return Err(format!("unknown SES event type `{name}`"));
    };
    let delivery = ev
        .get("mail")
        .and_then(|m| m.get("tags"))
        .and_then(|t| t.get(DELIVERY_TAG))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty());
    let Some(delivery) = delivery else {
        return Ok(Parsed::Foreign);
    };
    if key.is_empty() {
        return Err("the event has no message id".into());
    }
    let destination = addresses(&ev["mail"]["destination"], None);
    let (sub, mut recipients, at, diagnostic) = match kind {
        "bounce" => {
            let list = ev["bounce"]["bouncedRecipients"].as_array().cloned().unwrap_or_default();
            let diag = list.iter().filter_map(|r| r.get("diagnosticCode").and_then(Value::as_str)).collect::<Vec<_>>().join("; ");
            (s(&ev, &["bounce", "bounceType"]), addresses(&ev["bounce"]["bouncedRecipients"], Some("emailAddress")), s(&ev, &["bounce", "timestamp"]), Some(diag))
        }
        "complaint" => (
            s(&ev, &["complaint", "complaintFeedbackType"]),
            addresses(&ev["complaint"]["complainedRecipients"], Some("emailAddress")),
            s(&ev, &["complaint", "timestamp"]),
            None,
        ),
        "delivery" => (None, addresses(&ev["delivery"]["recipients"], None), s(&ev, &["delivery", "timestamp"]), s(&ev, &["delivery", "smtpResponse"]).map(String::from)),
        "deliveryDelay" => (
            s(&ev, &["deliveryDelay", "delayType"]),
            addresses(&ev["deliveryDelay"]["delayedRecipients"], Some("emailAddress")),
            s(&ev, &["deliveryDelay", "timestamp"]),
            None,
        ),
        "reject" => (s(&ev, &["reject", "reason"]), Vec::new(), s(&ev, &["mail", "timestamp"]), None),
        "renderingFailure" => (None, Vec::new(), s(&ev, &["mail", "timestamp"]), s(&ev, &["failure", "errorMessage"]).map(String::from)),
        _ => (None, Vec::new(), s(&ev, &["mail", "timestamp"]), None),
    };
    if recipients.is_empty() {
        recipients = destination;
    }
    let mut p = json!({ "delivery": delivery, "kind": kind, "eventKey": key, "recipients": recipients });
    if let Some(sub) = sub {
        p["subType"] = json!(sub);
    }
    if let Some(at) = at {
        p["at"] = json!(at);
    }
    if let Some(d) = diagnostic.filter(|d| !d.is_empty()) {
        p["diagnostic"] = json!(d);
    }
    if let Some(m) = s(&ev, &["mail", "messageId"]) {
        p["messageId"] = json!(m);
    }
    Ok(Parsed::Record(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sns(inner: &Value) -> String {
        json!({ "Type": "Notification", "MessageId": "sns-1", "Message": inner.to_string() }).to_string()
    }

    fn tagged(extra: Value) -> Value {
        let mut v = json!({ "mail": { "messageId": "0100abc", "timestamp": "2026-12-04T10:00:00.000Z", "destination": ["anna@example.org"],
            "tags": { "massmail-delivery": ["o42"], "massmail-mailing": ["o7"], "ses:configuration-set": ["massmail"] } } });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn record(p: Parsed) -> Value {
        match p {
            Parsed::Record(v) => v,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn bounce_from_event_publishing() {
        let ev = tagged(json!({ "eventType": "Bounce", "bounce": { "bounceType": "Permanent", "bounceSubType": "General", "timestamp": "2026-12-04T10:01:00.000Z",
            "bouncedRecipients": [{ "emailAddress": "anna@example.org", "diagnosticCode": "smtp; 550 5.1.1 user unknown" }] } }));
        let p = record(parse(&sns(&ev), "sqs-1").unwrap());
        assert_eq!(p["delivery"], "o42");
        assert_eq!(p["kind"], "bounce");
        assert_eq!(p["subType"], "Permanent");
        assert_eq!(p["eventKey"], "sns-1");
        assert_eq!(p["recipients"], json!(["anna@example.org"]));
        assert_eq!(p["diagnostic"], "smtp; 550 5.1.1 user unknown");
        assert_eq!(p["at"], "2026-12-04T10:01:00.000Z");
        assert_eq!(p["messageId"], "0100abc");
    }

    #[test]
    fn complaint_raw_delivery_keys_by_sqs_id_and_falls_back_to_destination() {
        let ev = tagged(json!({ "notificationType": "Complaint", "complaint": { "complaintFeedbackType": "abuse" } }));
        let p = record(parse(&ev.to_string(), "sqs-9").unwrap());
        assert_eq!((p["kind"].as_str(), p["eventKey"].as_str(), p["subType"].as_str()), (Some("complaint"), Some("sqs-9"), Some("abuse")));
        assert_eq!(p["recipients"], json!(["anna@example.org"]));
    }

    #[test]
    fn delivery_and_delay_and_reject() {
        let p = record(parse(&sns(&tagged(json!({ "eventType": "Delivery", "delivery": { "recipients": ["anna@example.org"], "smtpResponse": "250 ok" } }))), "q").unwrap());
        assert_eq!((p["kind"].as_str(), p["diagnostic"].as_str()), (Some("delivery"), Some("250 ok")));
        let p = record(parse(&sns(&tagged(json!({ "eventType": "DeliveryDelay", "deliveryDelay": { "delayType": "MailboxFull", "delayedRecipients": [{ "emailAddress": "a@example.org" }] } }))), "q").unwrap());
        assert_eq!((p["kind"].as_str(), p["subType"].as_str()), (Some("deliveryDelay"), Some("MailboxFull")));
        let p = record(parse(&sns(&tagged(json!({ "eventType": "Reject", "reject": { "reason": "Bad content" } }))), "q").unwrap());
        assert_eq!((p["kind"].as_str(), p["subType"].as_str()), (Some("reject"), Some("Bad content")));
        let p = record(parse(&sns(&tagged(json!({ "eventType": "Rendering Failure", "failure": { "errorMessage": "x" } }))), "q").unwrap());
        assert_eq!(p["kind"], "renderingFailure");
    }

    #[test]
    fn untagged_notices_and_garbage() {
        let foreign = json!({ "eventType": "Bounce", "bounce": {}, "mail": { "tags": { "other": ["x"] } } });
        assert_eq!(parse(&sns(&foreign), "q").unwrap(), Parsed::Foreign);
        let notice = json!({ "Type": "Notification", "MessageId": "n1", "Message": "Successfully validated SNS topic for Amazon SES event publishing." }).to_string();
        assert_eq!(parse(&notice, "q").unwrap(), Parsed::Notice);
        assert!(parse("not json", "q").is_err());
        assert!(parse(&json!({ "eventType": "Strange", "mail": {} }).to_string(), "q").is_err());
    }
}
