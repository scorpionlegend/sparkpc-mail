//! Building and sending messages over SMTP.

use super::Credential;
use crate::accounts::{Account, Security};
use anyhow::{Context, Result};
use lettre::message::{header, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{Message, SmtpTransport, Transport};

#[derive(Clone, Debug, Default)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct OutgoingMessage {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub text: String,
    pub html: Option<String>,
    pub attachments: Vec<OutgoingAttachment>,
}

fn parse_mailbox(value: &str) -> Result<Mailbox> {
    value
        .trim()
        .parse::<Mailbox>()
        .with_context(|| format!("invalid email address: {value}"))
}

/// Build the RFC 5322 message. Returns the raw bytes as well so the caller
/// can append a copy to the Sent folder.
pub fn build(account: &Account, outgoing: &OutgoingMessage) -> Result<(Message, Vec<u8>)> {
    let from = Mailbox::new(
        Some(account.display_name.clone()),
        account
            .email
            .parse()
            .with_context(|| format!("invalid account address: {}", account.email))?,
    );

    let mut builder = Message::builder().from(from).subject(&outgoing.subject);
    for address in &outgoing.to {
        builder = builder.to(parse_mailbox(address)?);
    }
    for address in &outgoing.cc {
        builder = builder.cc(parse_mailbox(address)?);
    }

    let text_part = SinglePart::plain(outgoing.text.clone());
    let body = match &outgoing.html {
        Some(html) => MultiPart::alternative()
            .singlepart(text_part)
            .singlepart(SinglePart::html(html.clone())),
        None => MultiPart::alternative().singlepart(text_part),
    };

    let message = if outgoing.attachments.is_empty() {
        builder.multipart(body)?
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for attachment in &outgoing.attachments {
            let content_type: header::ContentType = attachment
                .mime
                .parse()
                .unwrap_or_else(|_| header::ContentType::parse("application/octet-stream").unwrap());
            mixed = mixed.singlepart(
                SinglePart::builder()
                    .header(content_type)
                    .header(header::ContentDisposition::attachment(&attachment.filename))
                    .body(attachment.data.clone()),
            );
        }
        builder.multipart(mixed)?
    };

    let raw = message.formatted();
    Ok((message, raw))
}

/// Send a message. Returns the raw message bytes for the Sent copy.
pub fn send(
    account: &Account,
    credential: &Credential,
    outgoing: &OutgoingMessage,
) -> Result<Vec<u8>> {
    let (message, raw) = build(account, outgoing)?;

    let credentials = match credential {
        Credential::Password(password) => {
            Credentials::new(account.username.clone(), (*password).to_string())
        }
        Credential::OAuth2(token) => {
            Credentials::new(account.username.clone(), (*token).to_string())
        }
    };

    let transport = match account.smtp.security {
        Security::Tls => SmtpTransport::relay(&account.smtp.host),
        Security::StartTls => SmtpTransport::starttls_relay(&account.smtp.host),
    }
    .with_context(|| format!("invalid SMTP host: {}", account.smtp.host))?;

    let mut transport = transport
        .port(account.smtp.port)
        .credentials(credentials);
    if matches!(credential, Credential::OAuth2(_)) {
        transport = transport.authentication(vec![Mechanism::Xoauth2]);
    }
    let mailer = transport.build();

    mailer
        .send(&message)
        .context("the SMTP server rejected the message")?;
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Provider;

    fn account() -> Account {
        Account::new("sender@example.com", "Sender Name", Provider::Imap)
    }

    #[test]
    fn builds_plain_message_with_headers() {
        let outgoing = OutgoingMessage {
            to: vec!["bob@example.com".into()],
            cc: vec!["carol@example.com".into()],
            subject: "Hello".into(),
            text: "Body text".into(),
            ..Default::default()
        };
        let (_, raw) = build(&account(), &outgoing).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(
            text.contains("From: \"Sender Name\" <sender@example.com>"),
            "raw message:\n{text}"
        );
        assert!(text.contains("To: bob@example.com"));
        assert!(text.contains("Cc: carol@example.com"));
        assert!(text.contains("Subject: Hello"));
        assert!(text.contains("Body text"));
    }

    #[test]
    fn builds_multipart_with_attachment() {
        let outgoing = OutgoingMessage {
            to: vec!["bob@example.com".into()],
            subject: "With file".into(),
            text: "See attached".into(),
            html: Some("<p>See attached</p>".into()),
            attachments: vec![OutgoingAttachment {
                filename: "notes.txt".into(),
                mime: "text/plain".into(),
                data: b"file contents".to_vec(),
            }],
            ..Default::default()
        };
        let (_, raw) = build(&account(), &outgoing).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/mixed"));
        assert!(text.contains("filename=\"notes.txt\""));
        assert!(text.contains("text/html"));
    }

    #[test]
    fn rejects_bad_recipients() {
        let outgoing = OutgoingMessage {
            to: vec!["not an address".into()],
            subject: "x".into(),
            text: "y".into(),
            ..Default::default()
        };
        assert!(build(&account(), &outgoing).is_err());
    }
}
