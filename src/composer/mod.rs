//! Rich composer helpers.
//!
//! The editing surface is plain text with lightweight markup, because
//! Slint's text input cannot render mixed inline styles while editing.
//! Formatting is expressed with Markdown-style markers (`**bold**`,
//! `*italic*`, `__underline__`), rendered live with Slint's `StyledText`
//! preview, and converted to real HTML for outgoing mail.
//!
//! Everything here is pure string processing so it is fully unit-testable.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Underline,
}

impl Format {
    pub fn from_str(value: &str) -> Option<Format> {
        match value {
            "bold" => Some(Format::Bold),
            "italic" => Some(Format::Italic),
            "underline" => Some(Format::Underline),
            _ => None,
        }
    }

    pub fn marker(self) -> &'static str {
        match self {
            Format::Bold => "**",
            Format::Italic => "*",
            Format::Underline => "__",
        }
    }
}

const BOLD: &str = "**";
const UNDERLINE: &str = "__";
const ITALIC: &str = "*";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
}

fn clamp_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// Toggle a format around a byte-offset selection.
///
/// Returns the new text and the selection to restore (the formatted content
/// stays selected, or the caret sits between a freshly inserted marker pair).
pub fn toggle_format(
    text: &str,
    start: usize,
    end: usize,
    format: Format,
) -> (String, usize, usize) {
    let low = clamp_boundary(text, start.min(end));
    let high = clamp_boundary(text, start.max(end));
    let marker = format.marker();

    // No selection: insert an empty marker pair and put the caret inside.
    if low == high {
        let mut out = String::with_capacity(text.len() + marker.len() * 2);
        out.push_str(&text[..low]);
        out.push_str(marker);
        out.push_str(marker);
        out.push_str(&text[low..]);
        let caret = low + marker.len();
        return (out, caret, caret);
    }

    let selection = &text[low..high];

    // Markers included in the selection: unwrap them.
    if selection.len() >= marker.len() * 2
        && selection.starts_with(marker)
        && selection.ends_with(marker)
    {
        let inner = &selection[marker.len()..selection.len() - marker.len()];
        let mut out = String::with_capacity(text.len() - marker.len() * 2);
        out.push_str(&text[..low]);
        out.push_str(inner);
        out.push_str(&text[high..]);
        return (out, low, low + inner.len());
    }

    // Markers just outside the selection: unwrap those too.
    if low >= marker.len()
        && text[..low].ends_with(marker)
        && text[high..].starts_with(marker)
    {
        let mut out = String::with_capacity(text.len() - marker.len() * 2);
        out.push_str(&text[..low - marker.len()]);
        out.push_str(selection);
        out.push_str(&text[high + marker.len()..]);
        return (
            out,
            low - marker.len(),
            high - marker.len(),
        );
    }

    // Wrap the selection.
    let mut out = String::with_capacity(text.len() + marker.len() * 2);
    out.push_str(&text[..low]);
    out.push_str(marker);
    out.push_str(selection);
    out.push_str(marker);
    out.push_str(&text[high..]);
    (out, low + marker.len(), high + marker.len())
}

/// Split one line into styled chunks. Unmatched markers simply toggle style.
fn segments(line: &str) -> Vec<(String, Style)> {
    let mut out = Vec::new();
    let mut style = Style::default();
    let mut buffer = String::new();
    let mut rest = line;

    while !rest.is_empty() {
        if rest.starts_with(BOLD) {
            if !buffer.is_empty() {
                out.push((std::mem::take(&mut buffer), style));
            }
            style.bold = !style.bold;
            rest = &rest[BOLD.len()..];
        } else if rest.starts_with(UNDERLINE) {
            if !buffer.is_empty() {
                out.push((std::mem::take(&mut buffer), style));
            }
            style.underline = !style.underline;
            rest = &rest[UNDERLINE.len()..];
        } else if rest.starts_with(ITALIC) {
            if !buffer.is_empty() {
                out.push((std::mem::take(&mut buffer), style));
            }
            style.italic = !style.italic;
            rest = &rest[ITALIC.len()..];
        } else {
            let ch = rest.chars().next().unwrap();
            buffer.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    if !buffer.is_empty() {
        out.push((buffer, style));
    }
    out
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn push_styled(html: &mut String, chunk: &str, style: Style) {
    if style.bold {
        html.push_str("<b>");
    }
    if style.italic {
        html.push_str("<i>");
    }
    if style.underline {
        html.push_str("<u>");
    }
    html.push_str(&escape_html(chunk));
    if style.underline {
        html.push_str("</u>");
    }
    if style.italic {
        html.push_str("</i>");
    }
    if style.bold {
        html.push_str("</b>");
    }
}

/// Convert the composer markup to an HTML fragment suitable for the
/// `text/html` MIME part. Everything is escaped; no raw user HTML passes.
pub fn to_html(text: &str) -> String {
    let mut html = String::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            html.push_str("<br>");
            continue;
        }
        html.push_str("<p>");
        for (chunk, style) in segments(line) {
            push_styled(&mut html, &chunk, style);
        }
        html.push_str("</p>");
    }
    html
}

/// Plain-text alternative: the same text with the formatting markers removed.
pub fn to_plain_text(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            segments(line.trim_end_matches('\r'))
                .into_iter()
                .map(|(chunk, _)| chunk)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_renders_supported_formats() {
        let html = to_html("Hello **bold** and *italic* and __under__");
        assert!(html.contains("<b>bold</b>"));
        assert!(html.contains("<i>italic</i>"));
        assert!(html.contains("<u>under</u>"));
        assert!(html.starts_with("<p>Hello "));
    }

    #[test]
    fn html_escapes_user_content() {
        let html = to_html("<script>alert('x')</script> & more");
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&amp; more"));
    }

    #[test]
    fn html_supports_nested_styles() {
        let html = to_html("**bold *and italic***");
        // Bold and italic are both applied; tags may be emitted per segment.
        assert!(html.contains("<b>bold </b>"));
        assert!(html.contains("<b><i>and italic</i></b>"));
    }

    #[test]
    fn blank_lines_become_breaks() {
        let html = to_html("first\n\nsecond");
        assert_eq!(html, "<p>first</p><br><p>second</p>");
    }

    #[test]
    fn plain_text_strips_markers() {
        assert_eq!(to_plain_text("**bold** and *it* and __u__"), "bold and it and u");
        assert_eq!(to_plain_text("line one\nline two"), "line one\nline two");
    }

    #[test]
    fn toggle_wraps_and_keeps_content_selected() {
        let (text, start, end) = toggle_format("hello world", 6, 11, Format::Bold);
        assert_eq!(text, "hello **world**");
        assert_eq!((start, end), (8, 13));
    }

    #[test]
    fn toggle_unwraps_when_selection_includes_markers() {
        let (text, start, end) = toggle_format("hello **world**", 6, 15, Format::Bold);
        assert_eq!(text, "hello world");
        assert_eq!((start, end), (6, 11));
    }

    #[test]
    fn toggle_unwraps_markers_around_selection() {
        let (text, start, end) = toggle_format("hello **world**", 8, 13, Format::Bold);
        assert_eq!(text, "hello world");
        assert_eq!((start, end), (6, 11));
    }

    #[test]
    fn toggle_without_selection_inserts_pair_and_caret_inside() {
        let (text, start, end) = toggle_format("ab", 1, 1, Format::Italic);
        assert_eq!(text, "a**b");
        assert_eq!((start, end), (2, 2));
    }

    #[test]
    fn toggle_respects_utf8_boundaries() {
        // "héllo": é is two bytes; a selection inside it snaps back.
        let text = "héllo";
        let (_, start, _) = toggle_format(text, 2, 4, Format::Bold);
        assert!(text.is_char_boundary(start));
    }

    #[test]
    fn format_names_roundtrip() {
        for format in [Format::Bold, Format::Italic, Format::Underline] {
            let name = match format {
                Format::Bold => "bold",
                Format::Italic => "italic",
                Format::Underline => "underline",
            };
            assert_eq!(Format::from_str(name), Some(format));
        }
        assert_eq!(Format::from_str("strike"), None);
    }
}
