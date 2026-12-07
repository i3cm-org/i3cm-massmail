//! The MIME message of one recipient: headers, text and HTML parts, inline images, attachments.

use std::time::SystemTime;

use i3cm_text::mail::Rendered;
use lettre::Message;
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};

type Result<T> = std::result::Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

fn ct(mime: &str) -> Result<ContentType> {
    ContentType::parse(mime).map_err(|e| format!("media type `{mime}`: {e}"))
}

fn lettre_err(e: lettre::error::Error) -> String {
    format!("message: {e}")
}

/// Sender and recipients. `bcc` goes only into the envelope, never into the message.
#[derive(Clone, Debug, Default)]
pub struct Envelope {
    pub from: Option<Mailbox>,
    /// `From` becomes this address and `Sender` is `from`.
    pub on_behalf_of: Option<Mailbox>,
    pub reply_to: Vec<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub bcc: Vec<Mailbox>,
}

impl Envelope {
    /// Envelope recipients, each address once (case ignored), in the order to, cc, bcc.
    pub fn rcpt(&self) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        self.to
            .iter()
            .chain(&self.cc)
            .chain(&self.bcc)
            .map(|m| m.email.to_string())
            .filter(|a| seen.insert(a.to_ascii_lowercase()))
            .collect()
    }
}

/// Headers beyond the addresses.
#[derive(Clone, Debug, Default)]
pub struct Headers {
    /// `Message-ID` without angle brackets; generated in the sender's domain when missing.
    pub message_id: Option<String>,
    /// `Date`; now when missing.
    pub date: Option<SystemTime>,
    /// `X-SES-CONFIGURATION-SET`: SES publishes events for this configuration set.
    pub ses_configuration_set: Option<String>,
    /// `X-SES-MESSAGE-TAGS` (`name=value, …`): lets events be matched to the mail.
    pub ses_tags: Option<String>,
    /// `X-Massmail-Original-Recipients` of a test mail redirected to another address.
    pub original_recipients: Option<String>,
}

pub struct FileAttachment {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub mime: String,
}

/// The built message: the bytes, its `Message-ID` (without brackets) and the envelope recipients.
pub struct Built {
    pub eml: Vec<u8>,
    pub message_id: String,
    pub rcpt: Vec<String>,
}

fn raw(name: &'static str, value: &str) -> Result<HeaderValue> {
    if value.chars().any(|c| c.is_control()) {
        bail!("header {name} contains control characters");
    }
    Ok(HeaderValue::new(
        HeaderName::new_from_ascii_str(name),
        value.to_string(),
    ))
}

/// 32 hex digits from the OS-seeded hasher (no extra dependency).
fn random_hex() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut out = String::new();
    for i in 0..2u8 {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u8(i);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

pub fn content_type_for(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    match lower.rsplit('.').next().unwrap_or("") {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "ics" => "text/calendar",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "odt" => "application/vnd.oasis.opendocument.text",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Build the `.eml`. Without `Bcc` header: blind copies are envelope recipients only.
pub fn build_eml(
    env: &Envelope,
    r: &Rendered,
    attachments: &[FileAttachment],
    h: &Headers,
) -> Result<Built> {
    let from = env.from.clone().ok_or("no sender address")?;
    if env.to.is_empty() {
        bail!("no To address");
    }
    let message_id = match &h.message_id {
        Some(id) => {
            let id = id
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_string();
            if id.is_empty()
                || !id.contains('@')
                || id.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                bail!("invalid Message-ID `{id}`");
            }
            id
        }
        None => format!("massmail.{}@{}", random_hex(), from.email.domain()),
    };
    let mut b = Message::builder()
        .subject(r.subject.clone())
        .message_id(Some(format!("<{message_id}>")))
        .date(h.date.unwrap_or_else(SystemTime::now));
    b = match &env.on_behalf_of {
        Some(principal) => b.from(principal.clone()).sender(from.clone()),
        None => b.from(from.clone()),
    };
    for rt in &env.reply_to {
        b = b.reply_to(rt.clone());
    }
    for m in &env.to {
        b = b.to(m.clone());
    }
    for m in &env.cc {
        b = b.cc(m.clone());
    }
    if let Some(cs) = &h.ses_configuration_set {
        b = b.raw_header(raw("X-SES-CONFIGURATION-SET", cs)?);
    }
    if let Some(tags) = &h.ses_tags {
        b = b.raw_header(raw("X-SES-MESSAGE-TAGS", tags)?);
    }
    if let Some(orig) = &h.original_recipients {
        b = b.raw_header(raw("X-Massmail-Original-Recipients", orig)?);
    }
    b = b.raw_header(raw("Auto-Submitted", "auto-generated")?);

    let text = SinglePart::plain(r.text.clone());
    let content: MultiPart = match &r.html {
        Some(html) => {
            let html_part = SinglePart::html(html.clone());
            if r.images.is_empty() {
                MultiPart::alternative()
                    .singlepart(text)
                    .singlepart(html_part)
            } else {
                let mut related = MultiPart::related().singlepart(html_part);
                for img in &r.images {
                    let ct = ct(&img.media_type)?;
                    let part =
                        Attachment::new_inline_with_name(img.cid.clone(), img.filename.clone())
                            .body(img.bytes.clone(), ct);
                    related = related.singlepart(part);
                }
                MultiPart::alternative().singlepart(text).multipart(related)
            }
        }
        None if attachments.is_empty() => {
            let msg = b.singlepart(text).map_err(lettre_err)?;
            return Ok(Built {
                eml: msg.formatted(),
                message_id,
                rcpt: env.rcpt(),
            });
        }
        None => MultiPart::mixed().singlepart(text),
    };
    let msg = if attachments.is_empty() {
        b.multipart(content).map_err(lettre_err)?
    } else {
        let mut mixed = if r.html.is_some() {
            MultiPart::mixed().multipart(content)
        } else {
            content
        };
        for a in attachments {
            let ct = ct(&a.mime)?;
            mixed = mixed.singlepart(Attachment::new(a.filename.clone()).body(a.bytes.clone(), ct));
        }
        b.multipart(mixed).map_err(lettre_err)?
    };
    Ok(Built {
        eml: msg.formatted(),
        message_id,
        rcpt: env.rcpt(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use i3cm_text::mail::{Assets, Format, Template, render};

    fn mb(s: &str) -> Mailbox {
        s.parse().unwrap()
    }

    #[test]
    fn bcc_only_in_envelope_and_headers_set() {
        let t = Template::new(Format::Md, "Hallo **Welt**", "Grüße");
        let r = render(&t, &Default::default(), &Assets::default()).unwrap();
        let env = Envelope {
            from: Some(mb("Club <info@club.example>")),
            to: vec![mb("a@x.example")],
            cc: vec![mb("A@x.example"), mb("c@x.example")],
            bcc: vec![mb("b@x.example")],
            ..Default::default()
        };
        let h = Headers {
            message_id: Some("<m1@club.example>".into()),
            ses_configuration_set: Some("cs".into()),
            ses_tags: Some("massmail-delivery=d1".into()),
            ..Default::default()
        };
        let b = build_eml(&env, &r, &[], &h).unwrap();
        let s = String::from_utf8_lossy(&b.eml);
        assert!(!s.to_ascii_lowercase().contains("\nbcc:"), "{s}");
        assert!(s.contains("Message-ID: <m1@club.example>"), "{s}");
        assert!(s.contains("X-SES-CONFIGURATION-SET: cs"));
        assert!(s.contains("X-SES-MESSAGE-TAGS: massmail-delivery=d1"));
        assert!(s.contains("multipart/alternative"));
        assert_eq!(b.message_id, "m1@club.example");
        assert_eq!(b.rcpt, vec!["a@x.example", "c@x.example", "b@x.example"]);
    }

    #[test]
    fn generated_message_id_in_sender_domain() {
        let t = Template::new(Format::Txt, "x", "s");
        let r = render(&t, &Default::default(), &Assets::default()).unwrap();
        let env = Envelope {
            from: Some(mb("info@club.example")),
            to: vec![mb("a@x.example")],
            ..Default::default()
        };
        let b = build_eml(
            &env,
            &r,
            &[FileAttachment {
                filename: "a.pdf".into(),
                bytes: b"%PDF".to_vec(),
                mime: "application/pdf".into(),
            }],
            &Headers::default(),
        )
        .unwrap();
        assert!(b.message_id.ends_with("@club.example"));
        assert!(String::from_utf8_lossy(&b.eml).contains("multipart/mixed"));
    }

    #[test]
    fn control_characters_in_headers_are_refused() {
        let t = Template::new(Format::Txt, "x", "s");
        let r = render(&t, &Default::default(), &Assets::default()).unwrap();
        let env = Envelope {
            from: Some(mb("i@c.example")),
            to: vec![mb("a@x.example")],
            ..Default::default()
        };
        let h = Headers {
            ses_tags: Some("a=b\r\nBcc: evil@x".into()),
            ..Default::default()
        };
        assert!(build_eml(&env, &r, &[], &h).is_err());
    }
}
