//! ETUI main-window port of SparkPC Mail.
//!
//! This is the migration landing zone: the Slint application remains the
//! working app until this port reaches parity. This shell renders the real
//! local mail store and supports basic interactive actions (folder/message
//! selection, refresh, read/star/delete). See MIGRATION.md.
//!
//! Run with: cargo run --bin etui_shell

use etui::platform::{Platform, PlatformApp, PlatformCtx, PlatformError, WindowOptions};
use etui::prelude::*;
use etui::widgets::ScrollView;
use etui_backend_winit::WinitPlatform;
use sparkpc_mail::accounts::Account;
use sparkpc_mail::database::{Database, MessageSummary, StoredFolder, StoredMessage};
use sparkpc_mail::mail;
use sparkpc_mail::settings::Settings;
use sparkpc_mail::ui_state::{self, STANDARD_FOLDERS};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

const NAVY: Color = Color::rgb(43, 58, 103);
const PARCHMENT: Color = Color::rgb(232, 225, 209);
const SIDEBAR: Color = Color::rgb(226, 218, 199);
const LIST_BG: Color = Color::rgb(251, 248, 240);
const PANEL: Color = Color::rgb(246, 241, 229);
const INK: Color = Color::rgb(45, 40, 32);
const MUTED: Color = Color::rgb(111, 103, 88);

#[derive(Debug, Clone)]
enum Action {
    SelectFolder(String),
    SelectMessage(i64),
    SelectAccount(usize),
    ToggleUnreadOnly(bool),
    Refresh,
    ApplySearch(String),
    ClearSearch,
    ToggleRead,
    ToggleStar,
    Delete,
    SaveAttachment(usize),
    OpenAttachment(usize),
    OpenCompose,
    OpenReply,
    OpenForward,
    CloseCompose,
    SendCompose,
    SaveDraft,
    PickAttachment,
    RemoveAttachment(usize),
}

fn label(text: &str, size: f32, color: Color) -> WidgetNode {
    WidgetNode::new(Label::new(text).with_style(TextStyle::new(size).with_color(color)))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() { "attachment".to_owned() } else { trimmed.to_owned() }
}

fn dirs_next_download_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Downloads")
}

fn mime_for_path(path: &std::path::Path) -> String {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "png" => "image/png".into(),
        "jpg" | "jpeg" => "image/jpeg".into(),
        "gif" => "image/gif".into(),
        "webp" => "image/webp".into(),
        "pdf" => "application/pdf".into(),
        "txt" => "text/plain".into(),
        "html" | "htm" => "text/html".into(),
        "zip" => "application/zip".into(),
        "json" => "application/json".into(),
        "csv" => "text/csv".into(),
        _ => "application/octet-stream".into(),
    }
}

fn pick_attachment_path() -> Option<PathBuf> {
    // Windows file picker via PowerShell to avoid adding a dialog dependency.
    let script = r#"Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Multiselect = $false; if ($d.ShowDialog() -eq 'OK') { Write-Output $d.FileName }"#;
    let output = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Sta", "-Command", script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() { None } else { Some(PathBuf::from(path)) }
}

fn action_button(label_text: &str, action: Action, actions: &Rc<RefCell<Vec<Action>>>) -> WidgetNode {
    let actions = actions.clone();
    WidgetNode::new(Button::new(label_text).on_click(move || {
        actions.borrow_mut().push(action.clone());
    }))
}

#[derive(Clone, Debug, Default)]
struct ComposeState {
    to: String,
    cc: String,
    subject: String,
    body: String,
    attachments: Vec<PathBuf>,
}

struct MailApp {
    db: Database,
    _settings: Settings,
    accounts: Vec<Account>,
    account_index: usize,
    folders: Vec<StoredFolder>,
    selected_folder: String,
    summaries: Vec<MessageSummary>,
    selected_id: Option<i64>,
    selected_message: Option<StoredMessage>,
    show_unread_only: bool,
    search: String,
    status: String,
    composing: bool,
    compose: ComposeState,
}

impl MailApp {
    fn load() -> Result<Self, anyhow::Error> {
        let settings = Settings::load();
        let db = Database::open_default()?;
        let mut app = Self {
            db,
            _settings: settings,
            accounts: Vec::new(),
            account_index: 0,
            folders: Vec::new(),
            selected_folder: "Inbox".to_owned(),
            summaries: Vec::new(),
            selected_id: None,
            selected_message: None,
            show_unread_only: false,
            search: String::new(),
            status: "Ready".to_owned(),
            composing: false,
            compose: ComposeState::default(),
        };
        app.reload();
        Ok(app)
    }

    fn current_account(&self) -> Option<&Account> {
        self.accounts.get(self.account_index)
    }

    fn reload(&mut self) {
        self.accounts = self.db.accounts().unwrap_or_default();
        if self.account_index >= self.accounts.len() {
            self.account_index = 0;
        }
        let Some(account) = self.current_account().cloned() else {
            self.folders.clear();
            self.summaries.clear();
            self.selected_id = None;
            self.selected_message = None;
            self.selected_folder = "Inbox".to_owned();
            self.status = "No account connected. Add one in the Slint app.".to_owned();
            return;
        };
        self.folders = self.db.folders(account.id).unwrap_or_default();
        if !self.folders.iter().any(|f| f.name == self.selected_folder) {
            self.selected_folder = self
                .folders
                .iter()
                .find(|f| f.kind == "inbox")
                .or_else(|| self.folders.first())
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "Inbox".to_owned());
        }
        self.load_messages();
        self.status = format!("Connected as {} · local store", account.email);
    }

    fn load_messages(&mut self) {
        let mut summaries = if !self.search.trim().is_empty() {
            let Some(account) = self.current_account() else {
                self.summaries.clear();
                self.selected_id = None;
                self.selected_message = None;
                return;
            };
            self.db.search(account.id, self.search.trim()).unwrap_or_default()
        } else {
            let folder = self.folders.iter().find(|f| f.name == self.selected_folder).cloned();
            folder
                .as_ref()
                .and_then(|f| self.db.messages(f.id).ok())
                .unwrap_or_default()
        };
        if self.show_unread_only {
            summaries.retain(|m| !m.seen);
        }
        self.summaries = summaries;
        if let Some(id) = self.selected_id {
            if !self.summaries.iter().any(|m| m.id == id) {
                self.selected_id = None;
            }
        }
        if self.selected_id.is_none() {
            self.selected_id = self.summaries.first().map(|m| m.id);
        }
        self.load_selected_message();
    }

    fn load_selected_message(&mut self) {
        self.selected_message = self
            .selected_id
            .and_then(|id| self.db.message(id).ok().flatten());
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::SelectFolder(name) => {
                self.selected_folder = name;
                self.selected_id = None;
                self.load_messages();
            }
            Action::SelectMessage(id) => {
                self.selected_id = Some(id);
                self.load_selected_message();
            }
            Action::SelectAccount(index) => {
                self.account_index = index;
                self.selected_folder = "Inbox".to_owned();
                self.selected_id = None;
                self.reload();
            }
            Action::ToggleUnreadOnly(checked) => {
                self.show_unread_only = checked;
                self.load_messages();
            }
            Action::Refresh => self.reload(),
            Action::ApplySearch(text) => {
                self.search = text;
                self.selected_id = None;
                self.load_messages();
                self.status = if self.search.trim().is_empty() {
                    "Showing folder messages.".to_owned()
                } else {
                    format!("Search results for \"{}\".", self.search.trim())
                };
            }
            Action::ClearSearch => {
                self.search.clear();
                self.selected_id = None;
                self.load_messages();
                self.status = "Search cleared.".to_owned();
            }
            Action::ToggleRead => {
                if let Some(msg) = &self.selected_message {
                    let _ = self.db.set_seen(msg.id, !msg.seen);
                    self.reload_keep_selection(msg.id);
                }
            }
            Action::ToggleStar => {
                if let Some(msg) = &self.selected_message {
                    let _ = self.db.set_flagged(msg.id, !msg.flagged);
                    self.reload_keep_selection(msg.id);
                }
            }
            Action::Delete => {
                if let Some(msg) = &self.selected_message {
                    let _ = self.db.delete_message(msg.id);
                    self.selected_id = None;
                    self.reload();
                }
            }
            Action::SaveAttachment(index) => {
                if let Some(msg) = &self.selected_message {
                    if let Some(att) = msg.attachments.get(index) {
                        let dir = dirs_next_download_dir().join("sparkpc-mail");
                        if std::fs::create_dir_all(&dir).is_ok() {
                            let name = sanitize_filename(&att.filename);
                            let path = dir.join(name);
                            if std::fs::write(&path, &att.data).is_ok() {
                                self.status = format!("Saved attachment to {}", path.display());
                            } else {
                                self.status = "Could not save attachment.".to_owned();
                            }
                        }
                    }
                }
            }
            Action::OpenAttachment(index) => {
                if let Some(msg) = &self.selected_message {
                    if let Some(att) = msg.attachments.get(index) {
                        let dir = std::env::temp_dir().join("sparkpc-mail-open");
                        if std::fs::create_dir_all(&dir).is_ok() {
                            let name = sanitize_filename(&att.filename);
                            let path = dir.join(&name);
                            if std::fs::write(&path, &att.data).is_ok() {
                                let _ = std::process::Command::new("cmd")
                                    .args(["/C", "start", "", &path.to_string_lossy()])
                                    .spawn();
                                self.status = format!("Opened {}", name);
                            }
                        }
                    }
                }
            }
            Action::OpenCompose => {
                self.compose = ComposeState::default();
                self.composing = true;
                self.status = "Composing new message.".to_owned();
            }
            Action::OpenReply => {
                if let Some(msg) = &self.selected_message {
                    self.compose = ComposeState {
                        to: msg.sender_address.clone(),
                        cc: String::new(),
                        subject: if msg.subject.to_lowercase().starts_with("re:") { msg.subject.clone() } else { format!("Re: {}", msg.subject) },
                        body: format!("\n\n---\nOn {}, {} wrote:\n{}", msg.date, msg.sender, msg.body_text),
                        attachments: Vec::new(),
                    };
                    self.composing = true;
                    self.status = "Replying.".to_owned();
                } else {
                    self.status = "Select a message to reply to.".to_owned();
                }
            }
            Action::OpenForward => {
                if let Some(msg) = &self.selected_message {
                    self.compose = ComposeState {
                        to: String::new(),
                        cc: String::new(),
                        subject: if msg.subject.to_lowercase().starts_with("fwd:") { msg.subject.clone() } else { format!("Fwd: {}", msg.subject) },
                        body: format!("\n\n--- Forwarded message ---\nFrom: {} <{}>\nDate: {}\nSubject: {}\n\n{}", msg.sender, msg.sender_address, msg.date, msg.subject, msg.body_text),
                        attachments: Vec::new(),
                    };
                    self.composing = true;
                    self.status = "Forwarding.".to_owned();
                } else {
                    self.status = "Select a message to forward.".to_owned();
                }
            }
            Action::CloseCompose => {
                self.composing = false;
                self.status = "Compose closed.".to_owned();
            }
            Action::PickAttachment => {
                if let Some(path) = pick_attachment_path() {
                    self.status = format!("Attached {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into()));
                    self.compose.attachments.push(path);
                }
            }
            Action::RemoveAttachment(index) => {
                if index < self.compose.attachments.len() {
                    self.compose.attachments.remove(index);
                }
            }
            Action::SaveDraft => {
                let Some(account) = self.current_account().cloned() else {
                    self.status = "Add an account before saving drafts.".to_owned();
                    return;
                };
                let Some(drafts) = self.db.folder_by_kind(account.id, "drafts").ok().flatten() else {
                    self.status = "No Drafts folder found yet. Sync the account first.".to_owned();
                    return;
                };
                let attachments = self.compose.attachments.iter().map(|path| {
                    let filename = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "attachment".into());
                    let mime = mime_for_path(path);
                    let data = std::fs::read(path).unwrap_or_default();
                    sparkpc_mail::database::StoredAttachment { filename, mime, data }
                }).collect();
                let message = StoredMessage {
                    subject: if self.compose.subject.trim().is_empty() { "(no subject)".into() } else { self.compose.subject.clone() },
                    sender: "You (draft)".into(),
                    sender_address: account.email.clone(),
                    recipients: self.compose.to.clone(),
                    date: "Just now".into(),
                    body_text: self.compose.body.clone(),
                    attachments,
                    ..Default::default()
                };
                match self.db.insert_message(drafts.id, &message) {
                    Ok(_) => {
                        self.selected_folder = drafts.name;
                        self.selected_id = None;
                        self.reload();
                        self.composing = false;
                        self.status = "Draft saved.".to_owned();
                    }
                    Err(error) => self.status = format!("Could not save draft: {error}"),
                }
            }
            Action::SendCompose => {
                let Some(account) = self.current_account().cloned() else {
                    self.status = "Add an account before sending mail.".to_owned();
                    return;
                };
                let recipients: Vec<String> = self
                    .compose
                    .to
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if recipients.is_empty() {
                    self.status = "Add at least one recipient.".to_owned();
                    return;
                }
                let cc: Vec<String> = self
                    .compose
                    .cc
                    .split([',', ';'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                let attachments = self.compose.attachments.iter().map(|path| {
                    let filename = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "attachment".into());
                    let mime = mime_for_path(path);
                    let data = std::fs::read(path).unwrap_or_default();
                    mail::send::OutgoingAttachment { filename, mime, data }
                }).collect();
                let outgoing = mail::send::OutgoingMessage {
                    to: recipients,
                    cc,
                    subject: self.compose.subject.clone(),
                    text: self.compose.body.clone(),
                    html: None,
                    attachments,
                };
                let db_path = Database::default_path();
                self.status = format!("Sending via {}...", account.smtp.host);
                let result = (|| -> anyhow::Result<()> {
                    let credential = mail::resolve_credential(&account)?;
                    let raw = mail::send::send(&account, &credential.as_credential(), &outgoing)?;
                    let _ = mail::append_to_sent(&db_path, &account, credential.as_credential(), &raw);
                    Ok(())
                })();
                match result {
                    Ok(()) => {
                        self.composing = false;
                        self.compose = ComposeState::default();
                        self.reload();
                        self.status = "Message sent.".to_owned();
                    }
                    Err(error) => {
                        self.status = format!("Send failed: {error:#}");
                    }
                }
            }
        }
    }

    fn reload_keep_selection(&mut self, id: i64) {
        let folder = self.selected_folder.clone();
        self.reload();
        self.selected_folder = folder;
        self.load_messages();
        self.selected_id = Some(id);
        self.load_selected_message();
    }

    fn folder_rows(&self) -> Vec<ui_state::FolderRow> {
        if self.current_account().is_some() {
            self.folders
                .iter()
                .map(|folder| {
                    let (total, unread) = self.db.folder_counts(folder.id).unwrap_or((0, 0));
                    ui_state::FolderRow::from_folder(folder, total as i64, unread as i64)
                })
                .collect()
        } else {
            STANDARD_FOLDERS
                .iter()
                .map(|(name, glyph)| ui_state::FolderRow::standard(name, glyph))
                .collect()
        }
    }
}

struct ComposerWidget {
    composer: sparkpc_mail::composer::Composer,
    caret_rect: Rect,
    origin: Point,
    last_width: f32,
}

impl ComposerWidget {
    fn new() -> Self {
        Self {
            composer: sparkpc_mail::composer::Composer::new(),
            caret_rect: Rect::ZERO,
            origin: Point::ZERO,
            last_width: 0.0,
        }
    }

    fn layout_items(&mut self, width: f32) -> Vec<sparkpc_mail::composer::LayoutItem> {
        self.last_width = width.max(1.0);
        self.composer.layout_items(self.last_width)
    }

    fn update_caret_rect(&mut self) {
        if let Some(r) = self.composer.caret_rect() {
            self.caret_rect = Rect::new(self.origin.x + r.x, self.origin.y + r.y, 1.0, r.height.max(14.0));
        } else {
            self.caret_rect = Rect::new(self.origin.x, self.origin.y, 1.0, 16.0);
        }
    }

    fn handle_named_key(&mut self, key: &KeyEvent) -> InputResult {
        let ctrl = key.modifiers.control();
        let shift = key.modifiers.shift();
        let kind = match &key.key {
            Key::Named(NamedKey::Backspace) => "backspace",
            Key::Named(NamedKey::Delete) => "delete",
            Key::Named(NamedKey::Enter) => "enter",
            Key::Named(NamedKey::ArrowLeft) => "left",
            Key::Named(NamedKey::ArrowRight) => "right",
            Key::Named(NamedKey::ArrowUp) => "up",
            Key::Named(NamedKey::ArrowDown) => "down",
            Key::Named(NamedKey::Home) => "home",
            Key::Named(NamedKey::End) => "end",
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => "select-all",
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("z") => "undo",
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("y") => "redo",
            _ => return InputResult::IGNORED,
        };
        match self.composer.handle_key(kind, "", ctrl, shift) {
            Ok(()) => { InputResult::IME_UPDATED }
            Err(_) => InputResult::IGNORED,
        }
    }
}

impl etui::core::text_input::TextInputClient for ComposerWidget {
    fn ime_context(&self) -> ImeContext {
        ImeContext {
            allowed: true,
            cursor_area: self.caret_rect,
            surrounding_text: Some(SurroundingText::new(self.composer.text(), {
                let s = self.composer.selection();
                let start = self.composer.flat_offset(s.start());
                let end = self.composer.flat_offset(s.end());
                start..end
            })),
            kind: TextInputKind::Text,
        }
    }

    fn ime_event(&mut self, event: ImeEvent) -> InputResult {
        let result = match event {
            ImeEvent::Enabled => { InputResult::HANDLED.with_ime_update() }
            ImeEvent::Preedit { text, cursor } => {
                if !self.composer.is_composing() {
                    let _ = self.composer.start_composition();
                }
                let c = cursor.as_ref().map(|r| r.start);
                let _ = self.composer.set_composition_text(&text, c);
                InputResult::IME_UPDATED
            }
            ImeEvent::Commit(text) => {
                if self.composer.is_composing() {
                    let _ = self.composer.set_composition_text(&text, None);
                    let _ = self.composer.commit_composition();
                } else {
                    let _ = self.composer.handle_key("text", &text, false, false);
                }
                InputResult::IME_UPDATED
            }
            ImeEvent::Cancel => {
                if self.composer.is_composing() { let _ = self.composer.cancel_composition(); }
                InputResult::IME_UPDATED
            }
            ImeEvent::Disabled => {
                if self.composer.is_composing() { let _ = self.composer.cancel_composition(); }
                InputResult::HANDLED
            }
            _ => InputResult::IGNORED,
        };
        result
    }

    fn key_event(&mut self, event: &KeyEvent) -> InputResult {
        if !event.is_pressed() { return InputResult::IGNORED; }
        let named = self.handle_named_key(event);
        if named.handled { return named; }
        if event.modifiers.control() || event.modifiers.alt() { return InputResult::IGNORED; }
        if let Some(text) = &event.text {
            if !text.is_empty() {
                let _ = self.composer.handle_key("text", text, false, false);
                return InputResult::IME_UPDATED;
            }
        }
        if let Key::Character(text) = &event.key {
            if !text.is_empty() {
                let _ = self.composer.handle_key("text", text, false, false);
                return InputResult::IME_UPDATED;
            }
        }
        InputResult::IGNORED
    }

    fn caret_rect(&self) -> Option<Rect> {
        Some(self.caret_rect)
    }

    fn text_event(&mut self, text: &str) -> InputResult {
        if text.is_empty() { return InputResult::IGNORED; }
        let _ = self.composer.handle_key("text", text, false, false);
        InputResult::IME_UPDATED
    }

    fn focus_changed(&mut self, focused: bool) {
        if !focused && self.composer.is_composing() {
            let _ = self.composer.cancel_composition();
        }
    }
}
fn event_result(input: InputResult) -> EventResult {
    if input.handled {
        EventResult {
            handled: true,
            stop_propagation: false,
            redraw: input.redraw,
            ime_update: input.ime_update,
        }
    } else {
        EventResult::IGNORED
    }
}

impl Widget for ComposerWidget {
    fn measure(&mut self, _ctx: &mut MeasureCtx<'_>, _children: &mut [WidgetNode], constraints: Constraints) -> Size {
        let width = constraints.max.width.max(200.0);
        let items = self.layout_items(width - 16.0);
        let height = items.iter().map(|i| i.y + i.height).fold(120.0_f32, f32::max) + 16.0;
        constraints.constrain(Size::new(width, height.max(140.0)))
    }

    fn layout(&mut self, _ctx: &mut LayoutCtx<'_>, _children: &mut [WidgetNode], rect: Rect) {
        self.origin = Point::new(rect.x + 8.0, rect.y + 8.0);
        let _ = self.layout_items((rect.width - 16.0).max(1.0));
        self.update_caret_rect();
    }

    fn paint(&mut self, ctx: &mut PaintCtx<'_>, _children: &[WidgetNode]) {
        let rect = ctx.rect;
        let shape = Path::rounded_rect(rect, ctx.theme.radius);
        ctx.painter.fill_path(&shape, ctx.theme.surface);
        ctx.painter.stroke_path(&shape, 1.0, ctx.theme.border);
        ctx.painter.push_clip(rect.inset(Edges::all(4.0)));

        self.origin = Point::new(rect.x + 8.0, rect.y + 8.0);
        let items = self.layout_items((rect.width - 16.0).max(1.0));
        for item in &items {
            let mut style = ctx.theme.text_style();
            style.size = item.size_pt;
            if item.bold { style = style.with_weight(700); }
            if item.italic { style = style.with_italic(true); }
            style = style.with_color(Color::rgb(item.color.red, item.color.green, item.color.blue));
            let shaped = ctx.text.shape(&item.text, &style, None);
            for run in shaped.runs() {
                ctx.painter.draw_text(Point::new(self.origin.x + item.x, self.origin.y + item.y), run);
            }
        }
        self.update_caret_rect();
        if self.caret_rect.width > 0.0 {
            ctx.painter.fill_rect(self.caret_rect, ctx.theme.text);
        }
        ctx.painter.pop_clip();
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, _children: &mut [WidgetNode], event: &Event) -> EventResult {
        match event {
            Event::Keyboard(key) if key.is_pressed() => event_result(self.key_event(key)),
            Event::Ime(ev) => event_result(self.ime_event(ev.clone())),
            Event::Text(text) => event_result(self.text_event(text)),
            Event::Pointer(pointer) if pointer.kind == PointerKind::Down && pointer.button == Some(PointerButton::Primary) => {
                let target = ctx.target;
                ctx.request_focus(target);
                let x = pointer.position.x - self.origin.x;
                let y = pointer.position.y - self.origin.y;
                if let Some(pos) = self.composer.position_at_point(x, y) {
                    self.composer.set_caret(pos);
                    self.update_caret_rect();
                }
                ctx.request_redraw();
                EventResult::HANDLED
            }
            _ => EventResult::IGNORED,
        }
    }

    fn focusable(&self) -> bool { true }
    fn text_input(&mut self) -> Option<&mut dyn etui::core::text_input::TextInputClient> { Some(self) }
    fn focus_changed(&mut self, focused: bool) { etui::core::text_input::TextInputClient::focus_changed(self, focused); }
}
fn build_ui(app: &MailApp, actions: &Rc<RefCell<Vec<Action>>>, search_input_id: WidgetId, compose_to_id: WidgetId, compose_cc_id: WidgetId, compose_subject_id: WidgetId, compose_body_id: WidgetId) -> WidgetNode {
    let account_options: Vec<String> = if app.accounts.is_empty() {
        vec!["No account".to_owned()]
    } else {
        app.accounts.iter().map(|a| a.label()).collect()
    };
    let account_actions = actions.clone();
    let account_combo = WidgetNode::new(
        ComboBox::new(account_options)
            .selected(app.account_index)
            .on_change(move |index, _| {
                account_actions.borrow_mut().push(Action::SelectAccount(index));
            }),
    );

    let unread_actions = actions.clone();
    let unread_only = WidgetNode::new(
        Checkbox::new("Unread only")
            .checked(app.show_unread_only)
            .on_change(move |checked| {
                unread_actions.borrow_mut().push(Action::ToggleUnreadOnly(checked));
            }),
    );

    let search_input = WidgetNode::with_id(
        search_input_id,
        TextInput::with_text(app.search.clone()).placeholder("Search mail..."),
    );

    let header = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(10.0))).child(
        WidgetNode::new(Row::new(12.0))
            .child(label("SparkPC Mail", 18.0, Color::rgb(246, 241, 228)))
            .child(label("ETUI port · interactive", 11.0, Color::rgb(214, 205, 184)))
            .child(account_combo)
            .child(unread_only)
            .child(search_input)
            .child(action_button("Search", Action::ApplySearch(String::new()), actions))
            .child(action_button("Clear", Action::ClearSearch, actions))
            .child(action_button("Refresh", Action::Refresh, actions))
            .child(action_button("Compose", Action::OpenCompose, actions)),
    );

    let mut folders = WidgetNode::new(Column::new(4.0)).child(label("FOLDERS", 10.0, MUTED));
    for folder in app.folder_rows() {
        let selected = folder.name == app.selected_folder;
        let bg = if selected { Color::rgb(236, 228, 208) } else { SIDEBAR };
        let name = if folder.unread > 0 {
            format!("{} {} ({})", folder.glyph, folder.name, folder.unread)
        } else {
            format!("{} {}", folder.glyph, folder.name)
        };
        let actions = actions.clone();
        let folder_name = folder.name.clone();
        folders = folders.child(
            WidgetNode::new(Panel::new().background(bg).padding(Edges::all(2.0))).child(
                WidgetNode::new(Button::new(name).on_click(move || {
                    actions.borrow_mut().push(Action::SelectFolder(folder_name.clone()));
                })),
            ),
        );
    }
    let sidebar = WidgetNode::new(Panel::new().background(SIDEBAR).padding(Edges::all(10.0)))
        .child(folders);

    let mut list = WidgetNode::new(Column::new(4.0))
        .child(label(&app.selected_folder.to_uppercase(), 12.0, MUTED))
        .child(label(&format!("{} messages", app.summaries.len()), 10.0, MUTED));
    if app.summaries.is_empty() {
        list = list.child(label("No messages in this folder.", 12.0, MUTED));
    } else {
        for msg in app.summaries.iter().take(30) {
            let selected = Some(msg.id) == app.selected_id;
            let bg = if selected { Color::rgb(243, 234, 214) } else { LIST_BG };
            let sender = if !msg.seen { format!("● {}", msg.sender) } else { msg.sender.clone() };
            let text = format!("{}\n{}\n{}", sender, msg.subject, msg.date);
            let actions = actions.clone();
            let id = msg.id;
            list = list.child(
                WidgetNode::new(Panel::new().background(bg).padding(Edges::all(2.0))).child(
                    WidgetNode::new(Button::new(text).on_click(move || {
                        actions.borrow_mut().push(Action::SelectMessage(id));
                    })),
                ),
            );
        }
    }
    let message_list =
        WidgetNode::new(Panel::new().background(LIST_BG).padding(Edges::all(8.0)))
            .child(WidgetNode::new(ScrollView::new()).child(list));

    let toolbar = WidgetNode::new(Row::new(6.0))
        .child(action_button("Reply", Action::OpenReply, actions))
        .child(action_button("Forward", Action::OpenForward, actions))
        .child(action_button("Mark read/unread", Action::ToggleRead, actions))
        .child(action_button("Star", Action::ToggleStar, actions))
        .child(action_button("Delete", Action::Delete, actions));

    let reading = if app.composing {
        let to = WidgetNode::with_id(compose_to_id, TextInput::with_text(app.compose.to.clone()).placeholder("To"));
        let cc = WidgetNode::with_id(compose_cc_id, TextInput::with_text(app.compose.cc.clone()).placeholder("Cc"));
        let subject = WidgetNode::with_id(compose_subject_id, TextInput::with_text(app.compose.subject.clone()).placeholder("Subject"));
        let mut body_widget = ComposerWidget::new();
        let _ = body_widget.composer.set_text(&app.compose.body);
        let body = WidgetNode::with_id(compose_body_id, body_widget);
        let mut col = WidgetNode::new(Column::new(8.0))
            .child(label("COMPOSE", 12.0, MUTED))
            .child(WidgetNode::new(Row::new(6.0)).child(label("To:", 12.0, MUTED)).child(to))
            .child(WidgetNode::new(Row::new(6.0)).child(label("Cc:", 12.0, MUTED)).child(cc))
            .child(WidgetNode::new(Row::new(6.0)).child(label("Subject:", 12.0, MUTED)).child(subject))
            .child(label("Message (rich editor, IME-enabled)", 12.0, MUTED))
            .child(body)
            .child(
                WidgetNode::new(Row::new(8.0))
                    .child(action_button("Attach file...", Action::PickAttachment, actions))
                    .child(label(&format!("{} attachment(s)", app.compose.attachments.len()), 11.0, MUTED)),
            );
        for (index, path) in app.compose.attachments.iter().enumerate() {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "attachment".into());
            col = col.child(
                WidgetNode::new(Row::new(6.0))
                    .child(label(&name, 11.0, INK))
                    .child(action_button("Remove", Action::RemoveAttachment(index), actions)),
            );
        }
        col = col
            .child(
                WidgetNode::new(Row::new(8.0))
                    .child(action_button("Send", Action::SendCompose, actions))
                    .child(action_button("Save draft", Action::SaveDraft, actions))
                    .child(action_button("Discard", Action::CloseCompose, actions)),
            )
            .child(label("(Plain-text compose; rich ETUI/OpenWrite composer with IME is the next milestone.)", 10.0, MUTED));
        col
    } else if let Some(message) = &app.selected_message {
        let mut col = WidgetNode::new(Column::new(6.0))
            .child(toolbar)
            .child(label(&message.subject, 16.0, INK))
            .child(label(
                &format!("{} · {}", message.sender, message.sender_address),
                11.0,
                MUTED,
            ))
            .child(label(&message.date, 10.0, MUTED));
        let body = if message.body_text.trim().is_empty() {
            "(No message body)".to_owned()
        } else {
            message.body_text.chars().take(4000).collect::<String>()
        };
        col = col.child(label(&body, 13.0, INK));
        if !message.attachments.is_empty() {
            col = col.child(label("ATTACHMENTS", 10.0, MUTED));
            for (index, attachment) in message.attachments.iter().enumerate() {
                let details = format!(
                    "{} ({}, {})",
                    attachment.filename,
                    ui_state::size_label(attachment.data.len()),
                    attachment.mime
                );
                col = col.child(
                    WidgetNode::new(Row::new(6.0))
                        .child(label(&details, 11.0, MUTED))
                        .child(action_button("Save", Action::SaveAttachment(index), actions))
                        .child(action_button("Open", Action::OpenAttachment(index), actions)),
                );
            }
        }
        col
    } else {
        WidgetNode::new(Column::new(6.0))
            .child(toolbar)
            .child(label("No message selected", 16.0, INK))
            .child(label("Select a message to read it.", 12.0, MUTED))
    };
    let reading_pane =
        WidgetNode::new(Panel::new().background(PANEL).padding(Edges::all(12.0)))
            .child(WidgetNode::new(ScrollView::new()).child(reading));

    let body = WidgetNode::new(Row::new(0.0)).child(sidebar).child(
        WidgetNode::new(Column::new(0.0))
            .child(message_list)
            .child(reading_pane),
    );

    let account = app
        .current_account()
        .map(|a| a.label())
        .unwrap_or_else(|| "No account".to_owned());
    let status = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(5.0))).child(
        label(
            &format!("{} · {}", account, app.status),
            11.0,
            Color::rgb(233, 226, 208),
        ),
    );

    WidgetNode::new(Panel::new().background(PARCHMENT).padding(Edges::all(0.0))).child(
        WidgetNode::new(Column::new(0.0))
            .child(header)
            .child(body)
            .child(status),
    )
}

struct SparkShell {
    window: Option<WindowId>,
    ui: Ui,
    text: SimpleTextSystem,
    viewport: Size,
    needs_layout: bool,
    app: MailApp,
    actions: Rc<RefCell<Vec<Action>>>,
    search_input_id: WidgetId,
    compose_to_id: WidgetId,
    compose_cc_id: WidgetId,
    compose_subject_id: WidgetId,
    compose_body_id: WidgetId,
}

impl SparkShell {
    fn new(app: MailApp) -> Self {
        let actions = Rc::new(RefCell::new(Vec::new()));
        let search_input_id = WidgetId::next();
        let compose_to_id = WidgetId::next();
        let compose_cc_id = WidgetId::next();
        let compose_subject_id = WidgetId::next();
        let compose_body_id = WidgetId::next();
        let ui = Ui::new(build_ui(&app, &actions, search_input_id, compose_to_id, compose_cc_id, compose_subject_id, compose_body_id));
        Self {
            window: None,
            ui,
            text: SimpleTextSystem::default(),
            viewport: Size::new(1280.0, 760.0),
            needs_layout: true,
            app,
            actions,
            search_input_id,
            compose_to_id,
            compose_cc_id,
            compose_subject_id,
            compose_body_id,
        }
    }

    fn read_input_text(&mut self, id: WidgetId) -> String {
        fn find_ime(node: &mut WidgetNode, id: WidgetId) -> Option<String> {
            if node.id() == id {
                return node.ime_context().and_then(|ctx| ctx.surrounding_text.map(|s| s.text));
            }
            for child in node.children_mut() {
                if let Some(text) = find_ime(child, id) {
                    return Some(text);
                }
            }
            None
        }
        if let Some(text) = find_ime(self.ui.tree_mut().root_mut(), id) {
            return text;
        }
        fn find_access(node: &etui::core::accessibility::AccessNode, id: WidgetId) -> Option<String> {
            if node.id == id {
                return node.value.clone();
            }
            for child in &node.children {
                if let Some(text) = find_access(child, id) {
                    return Some(text);
                }
            }
            None
        }
        find_access(&self.ui.tree().accessibility_tree(), id).unwrap_or_default()
    }

    fn sync_compose_from_ui(&mut self) {
        self.app.compose.to = self.read_input_text(self.compose_to_id);
        self.app.compose.cc = self.read_input_text(self.compose_cc_id);
        self.app.compose.subject = self.read_input_text(self.compose_subject_id);
        self.app.compose.body = self.read_input_text(self.compose_body_id);
    }

    fn drain_actions(&mut self) {
        let pending: Vec<Action> = self.actions.borrow_mut().drain(..).collect();
        if pending.is_empty() {
            return;
        }
        let focused = self.ui.tree().focused();
        if self.app.composing {
            self.sync_compose_from_ui();
        }
        for action in pending {
            match action {
                Action::ApplySearch(_) => {
                    let text = self.read_input_text(self.search_input_id);
                    self.app.apply(Action::ApplySearch(text));
                }
                other => self.app.apply(other),
            }
        }
        self.ui = Ui::new(build_ui(&self.app, &self.actions, self.search_input_id, self.compose_to_id, self.compose_cc_id, self.compose_subject_id, self.compose_body_id));
        if let Some(id) = focused {
            self.ui.tree_mut().set_focus(Some(id));
        }
        self.needs_layout = true;
    }
}

impl PlatformApp for SparkShell {
    fn resumed(&mut self, ctx: &mut PlatformCtx<'_>) {
        if self.window.is_some() {
            return;
        }
        let window = ctx
            .create_window(WindowOptions {
                title: "SparkPC Mail (ETUI port)".to_owned(),
                size: self.viewport,
                ..WindowOptions::default()
            })
            .expect("create the SparkPC Mail window");
        self.window = Some(window);
        if let Some(native) = ctx.window_mut(window) {
            native.request_redraw();
        }
    }

    fn event(&mut self, ctx: &mut PlatformCtx<'_>, window: WindowId, event: &Event) {
        if let Event::Resized(size) = event {
            self.viewport = *size;
            self.needs_layout = true;
        }
        if let Event::ScaleFactorChanged(_) = event {
            self.needs_layout = true;
        }

        let outcome = {
            let mut services = EventServices::with_clipboard(ctx.clipboard());
            self.ui.dispatch(event, &mut services)
        };

        if let Event::Keyboard(key) = event {
            if key.is_pressed() && matches!(key.key, Key::Named(NamedKey::Enter)) {
                if self.ui.tree().focused() == Some(self.search_input_id) {
                    self.actions.borrow_mut().push(Action::ApplySearch(String::new()));
                }
            }
        }

        self.drain_actions();

        if outcome.redraw || self.needs_layout {
            if let Some(native) = ctx.window_mut(window) {
                native.request_redraw();
            }
        }
    }

    fn redraw(
        &mut self,
        ctx: &mut PlatformCtx<'_>,
        window: WindowId,
    ) -> Result<Scene, PlatformError> {
        if self.needs_layout {
            self.ui.layout(&mut self.text, self.viewport);
            self.needs_layout = false;
        }

        let mut scene = Scene::default();
        self.ui.paint(&mut scene, &mut self.text);

        let accessible = self.ui.tree().accessibility_tree();
        if let Some(accessibility) = ctx.accessibility(window) {
            accessibility.update_tree(&accessible);
        }

        Ok(scene)
    }

    fn ime_context(&mut self, _window: WindowId) -> Option<ImeContext> {
        self.ui.tree_mut().ime_context()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = match MailApp::load() {
        Ok(app) => app,
        Err(err) => {
            eprintln!("Could not load local mail store: {err:#}");
            // Fall back to an empty shell only if the DB can be opened; otherwise
            // show the error and exit cleanly.
            match Database::open_default() {
                Ok(db) => MailApp {
                    db,
                    _settings: Settings::load(),
                    accounts: Vec::new(),
                    account_index: 0,
                    folders: Vec::new(),
                    selected_folder: "Inbox".to_owned(),
                    summaries: Vec::new(),
                    selected_id: None,
                    selected_message: None,
                    show_unread_only: false,
                    search: String::new(),
                    status: format!("Could not load local mail store: {err:#}"),
                    composing: false,
                    compose: ComposeState::default(),
                },
                Err(open_err) => {
                    eprintln!("Could not open database: {open_err:#}");
                    return Ok(());
                }
            }
        }
    };

    let mut platform = WinitPlatform::new();
    let mut shell = SparkShell::new(app);
    platform.run(&mut shell)?;
    Ok(())
}











