//! One round: receive, record, delete. A message is deleted only after the kernel recorded it
//! (or when it can never be recorded); everything else returns to the queue after its
//! visibility timeout, and SQS moves it to the dead-letter queue after `maxReceiveCount`.

use serde_json::Value;

use crate::event::{Parsed, parse};
use crate::kernel::{Answer, Kernel};
use crate::sqs::Queue;

#[derive(Debug, Default, PartialEq)]
pub struct Tally {
    pub recorded: u32,
    pub duplicate: u32,
    pub gone: u32,
    pub foreign: u32,
    pub notices: u32,
    pub kept: u32,
}

/// What to do with SES events that name no delivery of the module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Foreign {
    Keep,
    Delete,
}

/// Plans of a dry run: what would be recorded, nothing changed.
pub fn dry(bodies: &[(String, String)]) -> Vec<Result<Parsed, String>> {
    bodies.iter().map(|(id, b)| parse(b, id)).collect()
}

/// One round. `Err` only for a fatal answer of the kernel (wrong access): the drone stops.
pub fn round(queue: &dyn Queue, kernel: &dyn Kernel, wait: u32, foreign: Foreign, log: &mut dyn FnMut(&str)) -> Result<Tally, String> {
    let mut t = Tally::default();
    let messages = match queue.receive(wait) {
        Ok(m) => m,
        Err(e) => {
            log(&format!("receive: {e}"));
            return Ok(t);
        }
    };
    for m in messages {
        let delete = match parse(&m.body, &m.id) {
            Err(e) => {
                log(&format!("message {}: {e}; left in the queue", m.id));
                false
            }
            Ok(Parsed::Notice) => {
                t.notices += 1;
                true
            }
            Ok(Parsed::Foreign) => {
                t.foreign += 1;
                foreign == Foreign::Delete
            }
            Ok(Parsed::Record(p)) => match kernel.record_event(&p) {
                Answer::Done(v) => {
                    if v.get("duplicate").and_then(Value::as_bool) == Some(true) {
                        t.duplicate += 1;
                    } else {
                        t.recorded += 1;
                    }
                    true
                }
                Answer::Gone(id) => {
                    log(&format!("message {}: delivery {} unknown ({id}); deleted", m.id, p["delivery"].as_str().unwrap_or_default()));
                    t.gone += 1;
                    true
                }
                Answer::Fatal(e) => return Err(e),
                Answer::Later(e) => {
                    log(&format!("message {}: {e}; left in the queue", m.id));
                    false
                }
            },
        };
        if delete {
            if let Err(e) = queue.delete(&m.receipt) {
                // recorded already: the next receive records it again as a duplicate
                log(&format!("message {}: delete failed: {e}", m.id));
                t.kept += 1;
            }
        } else {
            t.kept += 1;
        }
    }
    Ok(t)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use crate::kernel::classify;
    use crate::sqs::Message;

    struct FakeQueue {
        messages: RefCell<Vec<Message>>,
        deleted: RefCell<Vec<String>>,
    }

    impl Queue for FakeQueue {
        fn receive(&self, _wait: u32) -> Result<Vec<Message>, String> {
            Ok(self.messages.borrow_mut().drain(..).collect())
        }
        fn delete(&self, receipt: &str) -> Result<(), String> {
            self.deleted.borrow_mut().push(receipt.into());
            Ok(())
        }
    }

    struct FakeKernel(Box<dyn Fn(&Value) -> Answer>, RefCell<Vec<Value>>);

    impl Kernel for FakeKernel {
        fn record_event(&self, p: &Value) -> Answer {
            self.1.borrow_mut().push(p.clone());
            (self.0)(p)
        }
    }

    fn msg(id: &str, delivery: Option<&str>) -> Message {
        let mut mail = json!({ "destination": ["a@example.org"], "tags": {} });
        if let Some(d) = delivery {
            mail["tags"]["massmail-delivery"] = json!([d]);
        }
        let inner = json!({ "eventType": "Bounce", "bounce": { "bounceType": "Permanent", "bouncedRecipients": [{ "emailAddress": "a@example.org" }] }, "mail": mail });
        Message { id: id.into(), receipt: format!("r-{id}"), body: json!({ "Type": "Notification", "MessageId": format!("sns-{id}"), "Message": inner.to_string() }).to_string() }
    }

    fn queue(ms: Vec<Message>) -> FakeQueue {
        FakeQueue { messages: RefCell::new(ms), deleted: RefCell::new(vec![]) }
    }

    #[test]
    fn records_then_deletes_and_keeps_what_failed() {
        let q = queue(vec![msg("1", Some("o1")), msg("2", Some("gone")), msg("3", Some("busy")), msg("4", None),
            Message { id: "5".into(), receipt: "r-5".into(), body: "garbage".into() }]);
        let k = FakeKernel(Box::new(|p| match p["delivery"].as_str().unwrap() {
            "gone" => Answer::Gone("massmail.not_a_delivery".into()),
            "busy" => Answer::Later("HTTP 503".into()),
            _ => Answer::Done(json!({ "event": "e1" })),
        }), RefCell::new(vec![]));
        let mut lines = vec![];
        let t = round(&q, &k, 0, Foreign::Keep, &mut |l| lines.push(l.to_string())).unwrap();
        assert_eq!(t, Tally { recorded: 1, gone: 1, foreign: 1, kept: 3, ..Default::default() });
        assert_eq!(*q.deleted.borrow(), vec!["r-1", "r-2"]);
        assert_eq!(k.1.borrow()[0]["eventKey"], "sns-1");
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines.iter().all(|l| !l.contains("Bearer")));
    }

    #[test]
    fn foreign_delete_and_duplicates() {
        let q = queue(vec![msg("1", Some("o1")), msg("4", None)]);
        let k = FakeKernel(Box::new(|_| Answer::Done(json!({ "duplicate": true }))), RefCell::new(vec![]));
        let t = round(&q, &k, 0, Foreign::Delete, &mut |_| {}).unwrap();
        assert_eq!((t.duplicate, t.foreign, t.kept), (1, 1, 0));
        assert_eq!(q.deleted.borrow().len(), 2);
    }

    #[test]
    fn fatal_answer_stops_without_deleting() {
        let q = queue(vec![msg("1", Some("o1"))]);
        let k = FakeKernel(Box::new(|_| Answer::Fatal("401".into())), RefCell::new(vec![]));
        assert!(round(&q, &k, 0, Foreign::Keep, &mut |_| {}).is_err());
        assert!(q.deleted.borrow().is_empty());
    }

    #[test]
    fn kernel_answers_are_classified() {
        assert!(matches!(classify(200, r#"{"event":"e"}"#), Answer::Done(_)));
        assert!(matches!(classify(404, r#"{"error_id":"massmail.not_a_delivery"}"#), Answer::Gone(_)));
        assert!(matches!(classify(404, r#"{"error_id":"massmail.not_event_sink"}"#), Answer::Fatal(_)));
        assert!(matches!(classify(401, ""), Answer::Fatal(_)));
        assert!(matches!(classify(403, r#"{"error_id":"rights.denied"}"#), Answer::Fatal(_)));
        assert!(matches!(classify(409, r#"{"error_id":"version.changed"}"#), Answer::Later(_)));
        assert!(matches!(classify(503, "x"), Answer::Later(_)));
        assert!(matches!(classify(400, r#"{"error_id":"massmail.bad_params"}"#), Answer::Later(_)));
    }
}
