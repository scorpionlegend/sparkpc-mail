//! Slint-free UI state and actions.
//!
//! This module defines the view data and user actions that the mail app
//! exposes to a UI layer. It exists so the ETUI port can drive the same
//! application state as the Slint UI without depending on Slint types.
//! `src/app/mod.rs` remains the Slint adapter; it converts these types to
//! Slint models/properties.

use crate::accounts::Account;
use crate::database::{MessageSummary, StoredFolder, StoredMessage};

/// Standard mail folders shown before any account exists.
pub const STANDARD_FOLDERS: [(&str, &str); 5] = [
    ("Inbox", "📥"),
    ("Drafts", "📝"),
    ("Sent", "📤"),
    ("Junk", "⚠"),
    ("Trash", "🗑"),
];

/// Returns the glyph used for a folder kind.
pub fn glyph_for(kind: &str) -> &'static str {
    match kind {
        "inbox" => "📥",
        "drafts" => "📝",
        "sent" => "📤",
        "junk" => "⚠",
        "trash" => "🗑",
        "archive" => "🗄",
        _ => "📁",
    }
}

/// A folder row in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub name: String,
    pub glyph: String,
    pub unread: i32,
    pub total: i32,
}

impl FolderRow {
    pub fn from_folder(folder: &StoredFolder, total: i64, unread: i64) -> Self {
        Self {
            name: folder.name.clone(),
            glyph: glyph_for(&folder.kind).to_owned(),
            unread: unread as i32,
            total: total as i32,
        }
    }

    pub fn standard(name: &str, glyph: &str) -> Self {
        Self {
            name: name.to_owned(),
            glyph: glyph.to_owned(),
            unread: 0,
            total: 0,
        }
    }
}

/// A message row in the message list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: i64,
    pub subject: String,
    pub sender: String,
    pub sender_address: String,
    pub preview: String,
    pub date: String,
    pub unread: bool,
    pub starred: bool,
}

impl MessageRow {
    pub fn from_summary(summary: &MessageSummary) -> Self {
        Self {
            id: summary.id,
            subject: summary.subject.clone(),
            sender: summary.sender.clone(),
            sender_address: summary.sender_address.clone(),
            preview: summary.preview.clone(),
            date: summary.date.clone(),
            unread: !summary.seen,
            starred: summary.flagged,
        }
    }
}

/// The full selected message shown in the reading pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageView {
    pub id: i64,
    pub subject: String,
    pub sender: String,
    pub sender_address: String,
    pub body: String,
    pub date: String,
    pub unread: bool,
    pub starred: bool,
    pub attachments: Vec<AttachmentView>,
}

impl MessageView {
    pub fn from_message(message: &StoredMessage) -> Self {
        Self {
            id: message.id,
            subject: message.subject.clone(),
            sender: message.sender.clone(),
            sender_address: message.sender_address.clone(),
            body: message.body_text.clone(),
            date: message.date.clone(),
            unread: !message.seen,
            starred: message.flagged,
            attachments: message
                .attachments
                .iter()
                .enumerate()
                .map(|(index, record)| AttachmentView::from_stored(index, record))
                .collect(),
        }
    }
}

/// An attachment shown in the reading pane or composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentView {
    /// Index within the message's attachment list (used for save/open actions).
    pub index: i32,
    pub name: String,
    pub size: String,
    pub mime: String,
}

impl AttachmentView {
    pub fn from_stored(index: usize, record: &crate::database::StoredAttachment) -> Self {
        Self {
            index: index as i32,
            name: record.filename.clone(),
            size: size_label(record.data.len()),
            mime: record.mime.clone(),
        }
    }

    pub fn draft(index: usize, name: String, size_bytes: usize, mime: String) -> Self {
        Self {
            index: index as i32,
            name,
            size: size_label(size_bytes),
            mime,
        }
    }
}

/// An account choice shown in the account selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChoice {
    pub id: i64,
    pub label: String,
}

impl AccountChoice {
    pub fn from_account(account: &Account) -> Self {
        Self {
            id: account.id,
            label: account.label(),
        }
    }
}

/// Composer fields that are independent of the editor engine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComposerFields {
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub draft_id: Option<i64>,
    pub attachments: Vec<AttachmentView>,
}

/// A read-only snapshot of the main window state, suitable for rendering by
/// any UI layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainViewState {
    pub accounts: Vec<AccountChoice>,
    pub selected_account: usize,
    pub folders: Vec<FolderRow>,
    pub selected_folder: String,
    pub messages: Vec<MessageRow>,
    pub selected_message: Option<i64>,
    pub selected_index: i32,
    pub message: Option<MessageView>,
    pub search: String,
    pub status: String,
    pub list_subtitle: String,
    pub online: bool,
    pub has_selection: bool,
}

impl Default for MainViewState {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            selected_account: 0,
            folders: STANDARD_FOLDERS
                .iter()
                .map(|(name, glyph)| FolderRow::standard(name, glyph))
                .collect(),
            selected_folder: "Inbox".to_owned(),
            messages: Vec::new(),
            selected_message: None,
            selected_index: -1,
            message: None,
            search: String::new(),
            status: "No account connected yet.".to_owned(),
            list_subtitle: "Add an account to get started".to_owned(),
            online: true,
            has_selection: false,
        }
    }
}

/// User actions from the main window. UI layers emit these; the app core
/// handles them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppAction {
    SelectAccount(usize),
    SelectFolder(String),
    SelectMessage(i64),
    Search(String),
    Sync,
    ToggleRead,
    ToggleStar,
    DeleteSelected,
    SaveAttachment(i32),
    OpenAttachment(i32),
    ComposeNew,
    ComposeReply,
    ComposeForward,
    OpenContacts,
    OpenSettings,
}

/// Format a byte size for display.
pub fn size_label(bytes: usize) -> String {
    let bytes = bytes as f64;
    if bytes < 1024.0 {
        format!("{} B", bytes as usize)
    } else if bytes < 1024.0 * 1024.0 {
        format!("{:.1} KB", bytes / 1024.0)
    } else {
        format!("{:.1} MB", bytes / (1024.0 * 1024.0))
    }
}
