//! The one call the drone makes to i3cm: `massmail:recordEvent`. A small client of its own; the
//! kernel's client library for drones is meant to replace it.

use std::time::Duration;

use serde_json::Value;

/// How the kernel answered.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// Recorded (or recorded before: `duplicate`).
    Done(Value),
    /// The delivery no longer exists: the event can never be recorded.
    Gone(String),
    /// The drone's access is wrong (401, 403 for the operation): stop.
    Fatal(String),
    /// Anything else: try again with the next receive.
    Later(String),
}

pub trait Kernel {
    fn record_event(&self, params: &Value) -> Answer;
}

pub struct Client {
    agent: ureq::Agent,
    url: String,
    token: String,
}

impl Client {
    /// `server` is the kernel's base URL; `token` the drone's bearer token.
    pub fn new(server: &str, token: String) -> Result<Self, String> {
        let u = url::Url::parse(server).map_err(|_| "--server is not a URL".to_string())?;
        let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if u.scheme() != "https" && !local {
            return Err("--server must be https (http only for localhost)".into());
        }
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).http_status_as_error(false).build().into();
        Ok(Client { agent, url: format!("{}/v1/modules/massmail/ops/recordEvent", server.trim_end_matches('/')), token })
    }
}

/// The answer of the kernel, classified.
pub fn classify(status: u16, text: &str) -> Answer {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let id = v.get("error_id").and_then(Value::as_str).unwrap_or_default().to_string();
    match status {
        200..=299 => Answer::Done(v),
        401 => Answer::Fatal("the token was refused (401)".into()),
        403 => Answer::Fatal(format!("the drone may not record events (403 {id}); it needs the profile massmail:eventSink")),
        404 if id == "massmail.not_a_delivery" => Answer::Gone(id),
        404 if id == "massmail.not_event_sink" => Answer::Fatal("the drone may not record events; it needs the profile massmail:eventSink".into()),
        _ => Answer::Later(format!("HTTP {status} {id}")),
    }
}

impl Kernel for Client {
    fn record_event(&self, params: &Value) -> Answer {
        let key = format!("ses-event-{}", params["eventKey"].as_str().unwrap_or_default());
        let r = self
            .agent
            .post(&self.url)
            .header("authorization", &format!("Bearer {}", self.token))
            .header("idempotency-key", &key)
            .header("content-type", "application/json")
            .send(params.to_string().as_bytes());
        match r {
            Err(e) => Answer::Later(format!("i3cm: {e}")),
            Ok(mut resp) => {
                let status = resp.status().as_u16();
                let text = resp.body_mut().read_to_string().unwrap_or_default();
                classify(status, &text)
            }
        }
    }
}
