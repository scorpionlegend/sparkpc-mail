//! Rich composer backed by the OpenWrite engine.
//!
//! The Slint text input remains the editing surface (Slint has no inline
//! rich-text editor), but the document model, formatting ranges and HTML
//! export are OpenWrite's. Every text edit is diffed into OpenWrite
//! insert/delete operations so formatting survives typing, and B/I/U act on
//! the real selection via `apply_character_format`.

use openwrite::{
    CharacterFormat, CharacterFormatChange, Document, Position, Selection,
};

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
}

pub struct Composer {
    document: Document,
    /// Format applied to newly typed text (toggled with a collapsed caret).
    typing: CharacterFormat,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

impl Composer {
    pub fn new() -> Self {
        Self {
            document: Document::new(),
            typing: CharacterFormat::default(),
        }
    }

    pub fn text(&self) -> String {
        self.document.plain_text()
    }

    pub fn html(&self) -> String {
        openwrite::to_html_fragment(&self.document).unwrap_or_default()
    }

    /// Replace the editor text, turning the change into a minimal
    /// insert/delete so existing formatting is preserved.
    pub fn set_text(&mut self, text: &str) -> openwrite::Result<()> {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let old = self.document.plain_text();
        if old == normalized {
            return Ok(());
        }

        let old_bytes = old.as_bytes();
        let new_bytes = normalized.as_bytes();

        let mut prefix = 0;
        while prefix < old_bytes.len()
            && prefix < new_bytes.len()
            && old_bytes[prefix] == new_bytes[prefix]
        {
            prefix += 1;
        }
        while prefix > 0 && !old.is_char_boundary(prefix) {
            prefix -= 1;
        }

        let mut suffix = 0;
        while suffix < old_bytes.len() - prefix
            && suffix < new_bytes.len() - prefix
            && old_bytes[old_bytes.len() - 1 - suffix] == new_bytes[new_bytes.len() - 1 - suffix]
        {
            suffix += 1;
        }
        while suffix > 0
            && (!old.is_char_boundary(old.len() - suffix)
                || !normalized.is_char_boundary(normalized.len() - suffix))
        {
            suffix -= 1;
        }

        let old_end = old.len() - suffix;
        let new_end = normalized.len() - suffix;

        if old_end > prefix {
            let start = self.position_at(prefix);
            let end = self.position_at(old_end);
            self.document.delete_range(start, end)?;
        }
        if new_end > prefix {
            let at = self.position_at(prefix);
            self.insert_multiline(at, &normalized[prefix..new_end])?;
        }
        Ok(())
    }

    fn insert_multiline(&mut self, position: Position, text: &str) -> openwrite::Result<Position> {
        let format = self.typing.clone();
        let mut position = position;
        let mut parts = text.split('\n');
        if let Some(first) = parts.next() {
            if !first.is_empty() {
                position = self.document.insert_text(position, first, format.clone())?;
            }
        }
        for part in parts {
            position = self.document.insert_paragraph_break(position)?;
            if !part.is_empty() {
                position = self.document.insert_text(position, part, format.clone())?;
            }
        }
        Ok(position)
    }

    /// Map a flat byte offset in the plain text to an OpenWrite position.
    pub fn position_at(&self, flat: usize) -> Position {
        let mut remaining = flat;
        for index in 0..self.document.block_count() {
            let len = self
                .document
                .paragraph(index)
                .map(|paragraph| paragraph.text_len_bytes())
                .unwrap_or(0);
            if remaining <= len {
                return Position::new(index, remaining);
            }
            remaining = remaining.saturating_sub(len + 1);
        }
        Position::end_of(&self.document)
    }

    fn all_formatted(
        &self,
        selection: Selection,
        check: impl Fn(&CharacterFormat) -> bool,
    ) -> bool {
        let start = selection.start();
        let end = selection.end();
        let mut any = false;
        for index in start.block()..=end.block() {
            let Ok(paragraph) = self.document.paragraph(index) else {
                continue;
            };
            let mut offset = 0usize;
            for inline in paragraph.content() {
                let Some(run) = inline.as_text() else {
                    continue;
                };
                let len = run.text().len();
                let run_start = offset;
                let run_end = offset + len;
                offset = run_end;
                let sel_start = if index == start.block() { start.offset() } else { 0 };
                let sel_end = if index == end.block() {
                    end.offset()
                } else {
                    usize::MAX
                };
                if len > 0 && run_start < sel_end && run_end > sel_start {
                    any = true;
                    if !check(run.format()) {
                        return false;
                    }
                }
            }
        }
        any
    }

    /// Toggle bold/italic/underline over a byte range (or set the typing
    /// format when the range is collapsed).
    pub fn apply_format(
        &mut self,
        kind: &str,
        start: usize,
        end: usize,
    ) -> openwrite::Result<()> {
        let Some(format) = Format::from_str(kind) else {
            return Ok(());
        };
        let (start, end) = (start.min(end), start.max(end));

        if start == end {
            match format {
                Format::Bold => self.typing.bold = !self.typing.bold,
                Format::Italic => self.typing.italic = !self.typing.italic,
                Format::Underline => self.typing.underline = !self.typing.underline,
            }
            return Ok(());
        }

        let selection = Selection::new(self.position_at(start), self.position_at(end));
        let change = match format {
            Format::Bold => CharacterFormatChange::Bold(!self.all_formatted(selection, |f| f.bold)),
            Format::Italic => {
                CharacterFormatChange::Italic(!self.all_formatted(selection, |f| f.italic))
            }
            Format::Underline => {
                CharacterFormatChange::Underline(!self.all_formatted(selection, |f| f.underline))
            }
        };
        self.document.apply_character_format(selection, change)
    }

    /// Markdown for the live Slint `StyledText` preview.
    pub fn preview_markdown(&self) -> String {
        let mut out = String::new();
        for index in 0..self.document.block_count() {
            let Ok(paragraph) = self.document.paragraph(index) else {
                continue;
            };
            for inline in paragraph.content() {
                let Some(run) = inline.as_text() else {
                    continue;
                };
                let format = run.format();
                if format.bold {
                    out.push_str("**");
                }
                if format.italic {
                    out.push('*');
                }
                if format.underline {
                    out.push_str("__");
                }
                out.push_str(&escape_markdown(run.text()));
                if format.underline {
                    out.push_str("__");
                }
                if format.italic {
                    out.push('*');
                }
                if format.bold {
                    out.push_str("**");
                }
            }
            if index + 1 < self.document.block_count() {
                out.push('\n');
            }
        }
        out
    }
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '*' | '_' | '\\' | '`') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_then_formatting_exports_html() {
        let mut composer = Composer::new();
        composer.set_text("Hello world").unwrap();
        let plain = composer.html();

        composer.apply_format("bold", 0, 5).unwrap();
        let bold = composer.html();

        assert!(bold.contains("Hello"));
        assert_ne!(plain, bold, "formatting must change the HTML export");
    }

    #[test]
    fn formatting_toggles_back_off() {
        let mut composer = Composer::new();
        composer.set_text("Hello").unwrap();
        let plain = composer.html();
        composer.apply_format("italic", 0, 5).unwrap();
        composer.apply_format("italic", 0, 5).unwrap();
        assert_eq!(composer.html(), plain);
    }

    #[test]
    fn editing_after_formatting_keeps_the_formatting() {
        let mut composer = Composer::new();
        composer.set_text("abc").unwrap();
        composer.apply_format("bold", 0, 3).unwrap();
        composer.set_text("abc def").unwrap();
        assert!(composer.preview_markdown().contains("**abc**"));
    }

    #[test]
    fn deleting_text_keeps_the_document_valid() {
        let mut composer = Composer::new();
        composer.set_text("hello world").unwrap();
        composer.set_text("hello").unwrap();
        assert_eq!(composer.text(), "hello");
    }

    #[test]
    fn multiline_text_roundtrips() {
        let mut composer = Composer::new();
        composer.set_text("one\ntwo\n\nthree").unwrap();
        assert_eq!(composer.text(), "one\ntwo\n\nthree");
        assert_eq!(composer.position_at(4), Position::new(1, 0));
    }

    #[test]
    fn preview_escapes_markdown_characters() {
        let mut composer = Composer::new();
        composer.set_text("2 * 3 = 6").unwrap();
        assert!(composer.preview_markdown().contains("2 \\* 3 = 6"));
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
