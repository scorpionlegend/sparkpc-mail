//! Rich composer backed by the OpenWrite engine.
//!
//! Slint has no inline rich-text input, so the composer is an OpenWrite
//! canvas: the document is laid out by OpenWrite, rendered as positioned
//! text runs in Slint, and driven by OpenWrite's keyboard command layer
//! (typing, deletion, navigation, selection, undo/redo).

use openwrite::{
    CharacterFormat, CharacterFormatChange, Color, Document, DocumentLayout, History,
    KeyboardCommand, LayoutOptions, Movement, Position, Rect, Selection, TextShaper,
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
    selection: Selection,
    history: History,
    /// Format applied to newly typed text (toggled with a collapsed caret).
    typing: CharacterFormat,
    shaper: TextShaper,
    layout: Option<DocumentLayout>,
    layout_width_pt: f32,
}

/// One positioned text run from the OpenWrite layout, ready for the Slint
/// canvas. Coordinates are in typographic points.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutItem {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub text: String,
    pub size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub color: Color,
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
            selection: Selection::caret(Position::START),
            history: History::new(),
            typing: CharacterFormat::default(),
            shaper: TextShaper::with_system_fonts(),
            layout: None,
            layout_width_pt: 0.0,
        }
    }

    pub fn text(&self) -> String {
        self.document.plain_text()
    }

    pub fn html(&self) -> String {
        openwrite::to_html_fragment(&self.document).unwrap_or_default()
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Replace the document text (used for imports and tests), keeping the
    /// change minimal so formatting survives.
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
        self.selection = self.selection.clamp_to(&self.document);
        self.layout = None;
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

    /// Apply a keyboard command. `kind` is one of `text`, `backspace`,
    /// `delete`, `enter`, `left`, `right`, `up`, `down`, `home`, `end`,
    /// `select-all`, `undo`, `redo`.
    pub fn handle_key(
        &mut self,
        kind: &str,
        text: &str,
        ctrl: bool,
        shift: bool,
    ) -> openwrite::Result<()> {
        match kind {
            "undo" => return self.undo(),
            "redo" => return self.redo(),
            _ => {}
        }

        let movement = match (kind, ctrl) {
            ("left", false) => Some(Movement::CharLeft),
            ("right", false) => Some(Movement::CharRight),
            ("left", true) => Some(Movement::WordLeft),
            ("right", true) => Some(Movement::WordRight),
            ("up", _) => Some(Movement::ParagraphUp),
            ("down", _) => Some(Movement::ParagraphDown),
            ("home", _) => Some(Movement::ParagraphStart),
            ("end", _) => Some(Movement::ParagraphEnd),
            _ => None,
        };

        let command = if let Some(movement) = movement {
            if shift {
                KeyboardCommand::Extend(movement)
            } else {
                KeyboardCommand::Move(movement)
            }
        } else {
            match kind {
                "text" if !text.is_empty() => KeyboardCommand::InsertText {
                    text: text.to_string(),
                    format: self.typing.clone(),
                },
                "backspace" => KeyboardCommand::Backspace,
                "delete" => KeyboardCommand::Delete,
                "enter" => KeyboardCommand::InsertParagraphBreak,
                "select-all" => KeyboardCommand::SelectAll,
                _ => return Ok(()),
            }
        };

        let result = self
            .history
            .apply_keyboard(&mut self.document, self.selection, command)?;
        self.selection = result.selection();
        self.layout = None;
        Ok(())
    }

    fn undo(&mut self) -> openwrite::Result<()> {
        if let Some(selection) = self.history.undo(&mut self.document)? {
            self.selection = selection;
        }
        self.layout = None;
        Ok(())
    }

    fn redo(&mut self) -> openwrite::Result<()> {
        if let Some(selection) = self.history.redo(&mut self.document)? {
            self.selection = selection;
        }
        self.layout = None;
        Ok(())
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

    /// Toggle bold/italic/underline over the current selection (or set the
    /// typing format when the selection is collapsed).
    pub fn apply_format(&mut self, kind: &str) -> openwrite::Result<()> {
        let Some(format) = Format::from_str(kind) else {
            return Ok(());
        };

        if self.selection.is_collapsed() {
            match format {
                Format::Bold => self.typing.bold = !self.typing.bold,
                Format::Italic => self.typing.italic = !self.typing.italic,
                Format::Underline => self.typing.underline = !self.typing.underline,
            }
            return Ok(());
        }

        let change = match format {
            Format::Bold => CharacterFormatChange::Bold(!self.all_formatted(self.selection, |f| f.bold)),
            Format::Italic => {
                CharacterFormatChange::Italic(!self.all_formatted(self.selection, |f| f.italic))
            }
            Format::Underline => {
                CharacterFormatChange::Underline(!self.all_formatted(self.selection, |f| f.underline))
            }
        };
        let result = self.document.apply_character_format(self.selection, change);
        self.layout = None;
        result
    }

    /// Lay the document out at `width_pt` and return positioned text runs.
    pub fn layout_items(&mut self, width_pt: f32) -> Vec<LayoutItem> {
        let width = width_pt.max(1.0);
        if self.layout.is_none() || (self.layout_width_pt - width).abs() > 0.5 {
            let options = LayoutOptions::new(width);
            match self.document.layout(&self.shaper, &options) {
                Ok(layout) => {
                    self.layout = Some(layout);
                    self.layout_width_pt = width;
                }
                Err(_) => return Vec::new(),
            }
        }

        let Some(layout) = &self.layout else {
            return Vec::new();
        };

        let mut items = Vec::new();
        for block in layout.blocks() {
            let Ok(paragraph) = self.document.paragraph(block.block_index) else {
                continue;
            };
            let paragraph_text = paragraph.text();
            for line in &block.lines {
                for run in &line.runs {
                    let (Some(first), Some(last)) = (run.glyphs.first(), run.glyphs.last()) else {
                        continue;
                    };
                    let start = run.text_range.start.min(paragraph_text.len());
                    let end = run.text_range.end.min(paragraph_text.len());
                    if start >= end
                        || !paragraph_text.is_char_boundary(start)
                        || !paragraph_text.is_char_boundary(end)
                    {
                        continue;
                    }
                    let text = &paragraph_text[start..end];
                    if text.trim().is_empty() {
                        continue;
                    }
                    items.push(LayoutItem {
                        x: first.x,
                        y: line.rect.y,
                        width: (last.x + last.advance - first.x).max(1.0),
                        height: line.rect.height,
                        text: text.to_string(),
                        size_pt: run.size_pt,
                        bold: run.format.bold,
                        italic: run.format.italic,
                        underline: run.format.underline,
                        color: run.format.color.unwrap_or(Color::BLACK),
                    });
                }
            }
        }
        items
    }

    /// Caret rectangle from the latest layout, if any.
    pub fn caret_rect(&self) -> Option<Rect> {
        self.layout.as_ref()?.caret_rect(self.selection.focus())
    }

    /// Selection highlight rectangles from the latest layout.
    pub fn selection_rects(&self) -> Vec<Rect> {
        self.layout
            .as_ref()
            .map(|layout| layout.selection_rects(self.selection))
            .unwrap_or_default()
    }

    /// Map a point in the laid-out document (points) to a document position.
    /// Uses the nearest glyph on the line under the point.
    pub fn position_at_point(&self, x: f32, y: f32) -> Position {
        let Some(layout) = &self.layout else {
            return Position::START;
        };
        for block in layout.blocks() {
            for line in &block.lines {
                if y < line.rect.y || y > line.rect.y + line.rect.height {
                    continue;
                }
                let mut best_offset = 0usize;
                let mut best_distance = f32::MAX;
                for run in &line.runs {
                    for glyph in &run.glyphs {
                        let distance = (glyph.x - x).abs();
                        if distance < best_distance {
                            best_distance = distance;
                            best_offset = glyph.cluster;
                        }
                    }
                }
                return Position::new(block.block_index, best_offset);
            }
        }
        Position::end_of(&self.document)
    }

    pub fn set_caret(&mut self, position: Position) {
        self.selection = Selection::caret(position);
    }

    pub fn extend_to(&mut self, position: Position) {
        self.selection = Selection::new(self.selection.anchor(), position);
    }

    /// Flat byte offset of a document position in the plain text.
    pub fn flat_offset(&self, position: Position) -> usize {
        let mut offset = 0usize;
        for index in 0..self.document.block_count() {
            let len = self
                .document
                .paragraph(index)
                .map(|paragraph| paragraph.text_len_bytes())
                .unwrap_or(0);
            if index == position.block() {
                return offset + position.offset().min(len);
            }
            offset += len + 1;
        }
        offset
    }

    /// Plain text covered by the current selection.
    pub fn selected_text(&self) -> String {
        if self.selection.is_collapsed() {
            return String::new();
        }
        let text = self.document.plain_text();
        let mut start = self.flat_offset(self.selection.start()).min(text.len());
        let mut end = self.flat_offset(self.selection.end()).min(text.len());
        while start > 0 && !text.is_char_boundary(start) {
            start -= 1;
        }
        while end < text.len() && !text.is_char_boundary(end) {
            end += 1;
        }
        if start >= end {
            return String::new();
        }
        text[start..end].to_string()
    }

    /// Paste plain text (from the system clipboard) over the selection.
    pub fn paste_text(&mut self, text: &str) -> openwrite::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let content = openwrite::ClipboardContent::from_plain_text(text)?;
        let result = self.history.apply_keyboard(
            &mut self.document,
            self.selection,
            KeyboardCommand::Paste(content),
        )?;
        self.selection = result.selection();
        self.layout = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_text(composer: &mut Composer, text: &str) {
        for ch in text.chars() {
            composer
                .handle_key("text", &ch.to_string(), false, false)
                .unwrap();
        }
    }

    #[test]
    fn typing_builds_the_document() {
        let mut composer = Composer::new();
        type_text(&mut composer, "Hello world");
        assert_eq!(composer.text(), "Hello world");
    }

    #[test]
    fn backspace_and_delete_edit_the_text() {
        let mut composer = Composer::new();
        type_text(&mut composer, "abc");
        composer.handle_key("backspace", "", false, false).unwrap();
        assert_eq!(composer.text(), "ab");
        composer.handle_key("home", "", false, false).unwrap();
        composer.handle_key("delete", "", false, false).unwrap();
        assert_eq!(composer.text(), "b");
    }

    #[test]
    fn enter_creates_a_paragraph() {
        let mut composer = Composer::new();
        type_text(&mut composer, "one");
        composer.handle_key("enter", "", false, false).unwrap();
        type_text(&mut composer, "two");
        assert_eq!(composer.text(), "one\ntwo");
    }

    #[test]
    fn shift_movement_extends_then_typing_replaces() {
        let mut composer = Composer::new();
        type_text(&mut composer, "abc");
        composer.handle_key("left", "", false, true).unwrap();
        composer.handle_key("left", "", false, true).unwrap();
        assert!(!composer.selection().is_collapsed());
        type_text(&mut composer, "X");
        assert_eq!(composer.text(), "aX");
    }

    #[test]
    fn formatting_applies_to_the_selection() {
        let mut composer = Composer::new();
        type_text(&mut composer, "hello");
        composer.handle_key("select-all", "", false, false).unwrap();
        let plain = composer.html();
        composer.apply_format("bold").unwrap();
        assert!(composer.text() == "hello");
        assert_ne!(plain, composer.html());
    }

    #[test]
    fn undo_restores_text() {
        let mut composer = Composer::new();
        type_text(&mut composer, "hello");
        composer.handle_key("undo", "", true, false).unwrap();
        assert!(composer.text().len() < 5);
    }

    #[test]
    fn layout_produces_positioned_runs_and_a_caret() {
        let mut composer = Composer::new();
        type_text(&mut composer, "Hello layout world");
        let items = composer.layout_items(400.0);
        assert!(!items.is_empty(), "layout should produce text runs");
        let joined: String = items.iter().map(|item| item.text.clone()).collect();
        assert!(joined.contains("Hello"));
        for item in &items {
            assert!(item.x >= 0.0 && item.y >= 0.0);
            assert!(item.width > 0.0 && item.height > 0.0);
        }
        assert!(composer.caret_rect().is_some());
    }

    #[test]
    fn selection_geometry_after_extending() {
        let mut composer = Composer::new();
        type_text(&mut composer, "hello");
        composer.handle_key("left", "", false, true).unwrap();
        composer.handle_key("left", "", false, true).unwrap();
        composer.layout_items(400.0);
        assert!(!composer.selection_rects().is_empty());
    }

    #[test]
    fn point_maps_to_document_positions() {        let mut composer = Composer::new();
        type_text(&mut composer, "hello world");
        let items = composer.layout_items(400.0);
        let first = items.first().unwrap();
        let start = composer.position_at_point(first.x + 1.0, first.y + first.height / 2.0);
        assert_eq!(start, Position::new(0, 0));

        let last = items.last().unwrap();
        let end = composer.position_at_point(last.x + last.width + 40.0, last.y + last.height / 2.0);
        assert_eq!(end.block(), 0);
        assert!(end.offset() >= "hello world".len() - 1);
    }

    #[test]
    fn clicking_then_dragging_extends_the_selection() {
        let mut composer = Composer::new();
        type_text(&mut composer, "hello world");
        let items = composer.layout_items(400.0);
        let first = items.first().unwrap();
        let last = items.last().unwrap();

        let caret = composer.position_at_point(first.x + 1.0, first.y + first.height / 2.0);
        composer.set_caret(caret);
        assert!(composer.selection().is_collapsed());

        let far = composer.position_at_point(last.x + last.width, last.y + last.height / 2.0);
        composer.extend_to(far);
        assert!(!composer.selection().is_collapsed());
    }

    #[test]
    fn set_text_replaces_without_losing_the_document() {
        let mut composer = Composer::new();
        composer.set_text("one\ntwo\n\nthree").unwrap();
        assert_eq!(composer.text(), "one\ntwo\n\nthree");
        assert_eq!(composer.position_at(4), Position::new(1, 0));
        composer.set_text("one").unwrap();
        assert_eq!(composer.text(), "one");
    }

    #[test]
    fn flat_offsets_roundtrip() {
        let mut composer = Composer::new();
        composer.set_text("one\ntwo").unwrap();
        assert_eq!(composer.flat_offset(Position::new(1, 0)), 4);
        assert_eq!(composer.flat_offset(Position::new(1, 3)), 7);
        assert_eq!(composer.position_at(4), Position::new(1, 0));
    }

    #[test]
    fn selected_text_matches_the_selection() {
        let mut composer = Composer::new();
        type_text(&mut composer, "hello");
        composer.handle_key("left", "", false, true).unwrap();
        composer.handle_key("left", "", false, true).unwrap();
        assert_eq!(composer.selected_text(), "lo");
    }

    #[test]
    fn paste_inserts_plain_text() {
        let mut composer = Composer::new();
        type_text(&mut composer, "ab");
        composer.paste_text("XY").unwrap();
        assert_eq!(composer.text(), "abXY");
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
