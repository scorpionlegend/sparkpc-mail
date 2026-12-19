//! Parsing of incoming RFC 5322 / MIME messages.

use crate::database::StoredAttachment;
use mail_parser::{MessageParser, MimeHeaders};

#[derive(Default)]
pub struct ParsedMail {
    pub subject: String,
    pub sender: String,
    pub sender_address: String,
    pub recipients: String,
    pub cc: String,
    pub date: String,
    pub body_text: String,
    pub body_html: String,
    pub attachments: Vec<StoredAttachment>,
}

pub fn parse(raw: &[u8]) -> ParsedMail {
    let mut out = ParsedMail::default();
    let Some(message) = MessageParser::default().parse(raw) else {
        return out;
    };

    out.subject = message.subject().unwrap_or_default().to_string();

    if let Some(from) = message.from().and_then(|address| address.first()) {
        out.sender = from.name().unwrap_or_default().to_string();
        out.sender_address = from.address().unwrap_or_default().to_string();
        if out.sender.is_empty() {
            out.sender = out.sender_address.clone();
        }
    }

    out.recipients = message
        .to()
        .and_then(|address| address.first())
        .and_then(|address| address.address())
        .unwrap_or_default()
        .to_string();
    out.cc = message
        .cc()
        .and_then(|address| address.first())
        .and_then(|address| address.address())
        .unwrap_or_default()
        .to_string();

    out.date = message
        .date()
        .map(|date| {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                date.year, date.month, date.day, date.hour, date.minute
            )
        })
        .unwrap_or_default();

    out.body_text = message
        .body_text(0)
        .map(|text| text.into_owned())
        .unwrap_or_default();
    out.body_html = message
        .body_html(0)
        .map(|html| html.into_owned())
        .unwrap_or_default();
    if out.body_text.is_empty() && !out.body_html.is_empty() {
        // Plain-text fallback until the HTML renderer lands in Phase 3.
        out.body_text = html_to_text(&out.body_html);
    }

    for part in message.attachments() {
        let mime = part
            .content_type()
            .map(|content_type| {
                format!(
                    "{}/{}",
                    content_type.ctype(),
                    content_type.subtype().unwrap_or("octet-stream")
                )
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        out.attachments.push(StoredAttachment {
            filename: part
                .attachment_name()
                .unwrap_or("attachment")
                .to_string(),
            mime,
            data: part.contents().to_vec(),
        });
    }

    out
}

/// Very small HTML-to-text fallback: strips tags and decodes common entities.
fn html_to_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = concat!(
        "From: Alice Example <alice@example.com>\r\n",
        "To: bob@example.com\r\n",
        "Cc: carol@example.com\r\n",
        "Subject: =?utf-8?B?SGVsbG8g8J+Mjw==?=\r\n",
        "Date: Fri, 18 Dec 2026 10:00:00 +0000\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
        "\r\n",
        "--b\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "Hello body\r\n",
        "--b\r\n",
        "Content-Type: application/octet-stream\r\n",
        "Content-Disposition: attachment; filename=\"file.bin\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "AAEC\r\n",
        "--b--\r\n",
    );

    #[test]
    fn parses_headers_body_and_attachment() {
        let parsed = parse(SAMPLE.as_bytes());
        assert_eq!(parsed.subject, "Hello 🌏");
        assert_eq!(parsed.sender, "Alice Example");
        assert_eq!(parsed.sender_address, "alice@example.com");
        assert_eq!(parsed.recipients, "bob@example.com");
        assert_eq!(parsed.cc, "carol@example.com");
        assert!(parsed.date.starts_with("2026-12-18"));
        assert_eq!(parsed.body_text.trim(), "Hello body");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].filename, "file.bin");
        assert_eq!(parsed.attachments[0].data, vec![0, 1, 2]);
    }

    #[test]
    fn html_only_mail_gets_a_text_fallback() {
        let raw = concat!(
            "From: news@example.com\r\n",
            "Subject: HTML\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<p>Hello <b>world</b>&nbsp;!</p>",
        );
        let parsed = parse(raw.as_bytes());
        // mail-parser may already convert HTML into a text body; accept
        // either its conversion or our fallback as long as the words survive.
        assert!(parsed.body_text.contains("Hello"));
        assert!(parsed.body_text.contains("world"));
        assert!(parsed.body_text.contains('!'));
    }

    #[test]
    fn garbage_does_not_panic() {
        let parsed = parse(b"\xff\xfe not an email");
        assert!(parsed.subject.is_empty());
    }
}
