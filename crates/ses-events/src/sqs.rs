//! A small SQS client (AWS JSON 1.0 protocol, signed with SigV4) on top of ureq. The keys come
//! from the environment (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`) and are
//! never written anywhere.

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{SignableBody, SignableRequest, SigningSettings, sign};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use serde_json::{Value, json};

/// One received message: SQS MessageId, receipt handle, body.
pub struct Message {
    pub id: String,
    pub receipt: String,
    pub body: String,
}

/// What the drone needs from a queue.
pub trait Queue {
    fn receive(&self, wait: u32) -> Result<Vec<Message>, String>;
    fn delete(&self, receipt: &str) -> Result<(), String>;
}

pub struct Sqs {
    agent: ureq::Agent,
    endpoint: String,
    host: String,
    region: String,
    queue_url: String,
    identity: Identity,
}

impl Sqs {
    /// `queue_url` as SQS gives it (`https://sqs.<region>.amazonaws.com/<account>/<name>`);
    /// `region` defaults to the one in the host name.
    pub fn new(queue_url: &str, region: Option<&str>) -> Result<Self, String> {
        let url = url::Url::parse(queue_url).map_err(|_| "--queue-url is not a URL".to_string())?;
        if url.scheme() != "https" {
            return Err("--queue-url must be https".into());
        }
        let host = url.host_str().ok_or("--queue-url has no host")?.to_string();
        let region = match region {
            Some(r) => r.to_string(),
            None => host.split('.').nth(1).filter(|_| host.starts_with("sqs.")).ok_or("give --region")?.to_string(),
        };
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let (Some(key), Some(secret)) = (var("AWS_ACCESS_KEY_ID"), var("AWS_SECRET_ACCESS_KEY")) else {
            return Err("AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY must be set".into());
        };
        let identity: Identity = Credentials::new(key, secret, var("AWS_SESSION_TOKEN"), None, "i3cm-ses-events").into();
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into();
        Ok(Sqs { agent, endpoint: format!("https://{host}/"), host, region, queue_url: queue_url.to_string(), identity })
    }

    fn call(&self, action: &str, body: &Value) -> Result<Value, String> {
        let body = body.to_string();
        let target = format!("AmazonSQS.{action}");
        let headers = [("host", self.host.as_str()), ("content-type", "application/x-amz-json-1.0"), ("x-amz-target", target.as_str())];
        let params = v4::SigningParams::builder()
            .identity(&self.identity)
            .region(&self.region)
            .name("sqs")
            .time(SystemTime::now())
            .settings(SigningSettings::default())
            .build()
            .map_err(|e| format!("signing parameters: {e}"))?
            .into();
        let signable = SignableRequest::new("POST", &self.endpoint, headers.iter().copied(), SignableBody::Bytes(body.as_bytes()))
            .map_err(|e| format!("signable request: {e}"))?;
        let (instructions, _) = sign(signable, &params).map_err(|e| format!("signing: {e}"))?.into_parts();
        let mut req = self.agent.post(&self.endpoint).header("content-type", "application/x-amz-json-1.0").header("x-amz-target", &target);
        for (k, v) in instructions.headers() {
            req = req.header(k, v);
        }
        let mut resp = req.send(body.as_bytes()).map_err(|e| format!("SQS {action}: {e}"))?;
        let status = resp.status();
        let text = resp.body_mut().read_to_string().map_err(|e| format!("SQS {action}: {e}"))?;
        if !status.is_success() {
            let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let kind = v["__type"].as_str().unwrap_or_default();
            let msg = v["message"].as_str().or_else(|| v["Message"].as_str()).unwrap_or_default();
            return Err(format!("SQS {action}: HTTP {} {kind} {msg}", status.as_u16()));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|_| format!("SQS {action}: the answer is not JSON"))
    }
}

impl Queue for Sqs {
    fn receive(&self, wait: u32) -> Result<Vec<Message>, String> {
        let v = self.call("ReceiveMessage", &json!({ "QueueUrl": self.queue_url, "MaxNumberOfMessages": 10, "WaitTimeSeconds": wait.min(20) }))?;
        Ok(v["Messages"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        Some(Message {
                            id: m["MessageId"].as_str().unwrap_or_default().to_string(),
                            receipt: m["ReceiptHandle"].as_str()?.to_string(),
                            body: m["Body"].as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    fn delete(&self, receipt: &str) -> Result<(), String> {
        self.call("DeleteMessage", &json!({ "QueueUrl": self.queue_url, "ReceiptHandle": receipt })).map(|_| ())
    }
}
