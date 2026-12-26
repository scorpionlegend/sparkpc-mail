//! Application state and the bridge between the Rust backend and the
//! Slint UI.
//!
//! Phase 2 replaces the in-memory demo mailbox with the SQLite store and
//! real IMAP/SMTP accounts. Network work runs on worker threads; results
//! come back to the UI thread through internal Slint callbacks so no
//! non-Send state ever crosses a thread boundary.

use crate::accounts::{Account, AuthKind, Provider, Security, ServerConfig};
use crate::composer;
use crate::contacts;
use crate::database::{Database, MessageSummary, StoredFolder, StoredMessage};
use crate::mail;
use crate::oauth;
use crate::security;
use crate::settings::Settings;
use crate::ui_state::{self, glyph_for, size_label, STANDARD_FOLDERS};
use anyhow::{anyhow, Result};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

slint::include_modules!();

struct ChangeMsg {
    account_id: i64,
    change: mail::push::ServerChange,
}

pub struct AppState {
    db: Database,
    settings: Settings,
    accounts: Vec<Account>,
    account_index: usize,
    folders: Vec<StoredFolder>,
    folder: Option<StoredFolder>,
    summaries: Vec<MessageSummary>,
    selected_id: Option<i64>,
    search: String,
    attachments: Vec<PathBuf>,
    online: bool,
    change_tx: std::sync::mpsc::Sender<ChangeMsg>,
    /// Account id + stop flag of the running IDLE watcher.
    idle_stop: Option<(i64, Arc<AtomicBool>)>,
    composer: composer::Composer,
}

fn current_account(state: &AppState) -> Option<&Account> {
    state.accounts.get(state.account_index)
}

fn account_labels(accounts: &[Account]) -> Vec<SharedString> {
    if accounts.is_empty() {
        vec![SharedString::from("No account")]
    } else {
        accounts
            .iter()
            .map(|account| SharedString::from(account.label()))
            .collect()
    }
}

fn set_status(ui: &MainWindow, text: impl Into<SharedString>) {
    ui.set_status_text(text.into());
}

fn layout_model(items: Vec<composer::LayoutItem>) -> (ModelRc<LayoutItem>, i32) {
    let mut bottom = 0.0f32;
    let ui_items: Vec<LayoutItem> = items
        .iter()
        .map(|item| {
            bottom = bottom.max(item.y + item.height);
            LayoutItem {
                x: item.x.round() as i32,
                y: item.y.round() as i32,
                width: item.width.ceil() as i32,
                height: item.height.ceil() as i32,
                text: item.text.as_str().into(),
                font_size: item.size_pt.round().max(1.0) as i32,
                bold: item.bold,
                italic: item.italic,
                underline: item.underline,
                color: slint::Color::from_argb_u8(
                    item.color.alpha,
                    item.color.red,
                    item.color.green,
                    item.color.blue,
                ),
            }
        })
        .collect();
    (ModelRc::new(VecModel::from(ui_items)), bottom.ceil() as i32 + 6)
}

/// Push the current document layout, caret and selection to the Slint canvas.
fn publish_editor(ui: &MainWindow, state: &mut AppState) {
    let (items, height) = layout_model(state.composer.layout_items(620.0));
    ui.set_editor_items(items);
    ui.set_editor_height(height);

    if let Some(caret) = state.composer.caret_rect() {
        ui.set_editor_caret_x(caret.x.round() as i32);
        ui.set_editor_caret_y(caret.y.round() as i32);
        ui.set_editor_caret_height(caret.height.round().max(10.0) as i32);
    } else {
        ui.set_editor_caret_x(0);
        ui.set_editor_caret_y(0);
        ui.set_editor_caret_height(0);
    }

    let selection: Vec<EditorRect> = state
        .composer
        .selection_rects()
        .iter()
        .map(|rect| EditorRect {
            x: rect.x.round() as i32,
            y: rect.y.round() as i32,
            width: rect.width.ceil() as i32,
            height: rect.height.ceil() as i32,
        })
        .collect();
    ui.set_editor_selection(ModelRc::new(VecModel::from(selection)));
}

fn contact_entries(contacts: &[crate::database::Contact]) -> Vec<ContactEntry> {
    contacts
        .iter()
        .map(|contact| ContactEntry {
            id: contact.id as i32,
            name: contact.name.as_str().into(),
            address: contact.address.as_str().into(),
        })
        .collect()
}

fn reload_contacts(ui: &MainWindow, state: &AppState) {
    let list = contacts::list(&state.db).unwrap_or_default();
    ui.set_contacts(ModelRc::new(VecModel::from(contact_entries(&list))));
}

// ---------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------

fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("attachment");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "attachment".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Only benign content types are handed to the OS default handler. Anything
/// else (executables, scripts, HTML, SVG) must be saved deliberately first.
fn is_safe_to_open(mime: &str) -> bool {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    matches!(
        mime.as_str(),
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "text/plain"
            | "application/pdf"
            | "audio/mpeg"
            | "audio/wav"
            | "audio/ogg"
            | "video/mp4"
            | "video/webm"
    )
}

fn attachment_entries(
    attachments: &[crate::database::StoredAttachment],
) -> Vec<AttachmentEntry> {
    attachments
        .iter()
        .map(|attachment| AttachmentEntry {
            name: attachment.filename.as_str().into(),
            detail: format!("{} Â· {}", attachment.mime, size_label(attachment.data.len())).into(),
        })
        .collect()
}

fn selected_attachment(
    state: &AppState,
    index: i32,
) -> Option<(i64, crate::database::StoredAttachment)> {
    let id = state.selected_id?;
    let message = state.db.message(id).ok().flatten()?;
    let attachment = message.attachments.get(index.max(0) as usize)?.clone();
    Some((id, attachment))
}

// ---------------------------------------------------------------------------
// Loading data into the UI
// ---------------------------------------------------------------------------

fn reload_accounts(ui: &MainWindow, state: &mut AppState) {
    state.accounts = state.db.accounts().unwrap_or_default();
    if state.account_index >= state.accounts.len() {
        state.account_index = 0;
    }
    ui.set_accounts(ModelRc::new(VecModel::from(account_labels(&state.accounts))));
    ui.set_account_index(state.account_index as i32);
    if let Some(account) = current_account(state) {
        ui.set_compose_from(account.label().into());
        ui.set_compose_can_send(true);
    } else {
        ui.set_compose_from("No account configured".into());
        ui.set_compose_can_send(false);
    }
}

fn load_folder_list(ui: &MainWindow, state: &mut AppState) {
    let folders: Vec<MailFolder> = match current_account(state) {
        Some(account) => {
            state.folders = state.db.folders(account.id).unwrap_or_default();
            state
                .folders
                .iter()
                .map(|folder| {
                    let (total, unread) = state.db.folder_counts(folder.id).unwrap_or((0, 0));
                    MailFolder {
                        name: folder.name.clone().into(),
                        glyph: glyph_for(&folder.kind).into(),
                        unread: unread as i32,
                        total: total as i32,
                    }
                })
                .collect()
        }
        None => STANDARD_FOLDERS
            .iter()
            .map(|(name, glyph)| MailFolder {
                name: (*name).into(),
                glyph: (*glyph).into(),
                unread: 0,
                total: 0,
            })
            .collect(),
    };
    ui.set_folders(ModelRc::new(VecModel::from(folders)));
    if let Some(folder) = &state.folder {
        ui.set_selected_folder(folder.name.as_str().into());
    }
}

fn load_messages(ui: &MainWindow, state: &mut AppState) {
    let Some(account) = current_account(state).cloned() else {
        state.summaries.clear();
        state.selected_id = None;
        ui.set_messages(ModelRc::new(VecModel::from(Vec::<MailMessage>::new())));
        ui.set_has_selection(false);
        ui.set_selected_message(-1);
        ui.set_current_attachments(ModelRc::new(VecModel::from(Vec::<AttachmentEntry>::new())));
        ui.set_list_subtitle("Add an account to get started".into());
        return;
    };

    if !state.search.trim().is_empty() {
        state.summaries = state.db.search(account.id, state.search.trim()).unwrap_or_default();
    } else if let Some(folder) = &state.folder {
        state.summaries = state.db.messages(folder.id).unwrap_or_default();
    } else {
        state.summaries.clear();
    }

    if let Some(id) = state.selected_id {
        if !state.summaries.iter().any(|m| m.id == id) {
            state.selected_id = None;
        }
    }

    let messages: Vec<MailMessage> = state
        .summaries
        .iter()
        .map(|summary| MailMessage {
            id: summary.id as i32,
            folder: SharedString::new(),
            subject: summary.subject.as_str().into(),
            sender: summary.sender.as_str().into(),
            address: summary.sender_address.as_str().into(),
            preview: summary.preview.as_str().into(),
            body: SharedString::new(),
            date: summary.date.as_str().into(),
            unread: !summary.seen,
            starred: summary.flagged,
        })
        .collect();
    let total = messages.len();
    let unread = messages.iter().filter(|m| m.unread).count();
    ui.set_messages(ModelRc::new(VecModel::from(messages)));
    ui.set_list_subtitle(
        format!(
            "{} message{} Â· {} unread",
            total,
            if total == 1 { "" } else { "s" },
            unread
        )
        .into(),
    );

    let index = state
        .selected_id
        .and_then(|id| state.summaries.iter().position(|m| m.id == id))
        .map(|i| i as i32)
        .unwrap_or(-1);
    ui.set_selected_message(index);

    match state.selected_id.and_then(|id| state.db.message(id).ok().flatten()) {
        Some(message) => {
            ui.set_current_message(full_message_to_ui(&message));
            ui.set_current_attachments(ModelRc::new(VecModel::from(attachment_entries(
                &message.attachments,
            ))));
            ui.set_has_selection(true);
        }
        None => {
            state.selected_id = None;
            ui.set_has_selection(false);
            ui.set_current_attachments(ModelRc::new(VecModel::from(Vec::<AttachmentEntry>::new())));
        }
    }
}

fn full_message_to_ui(message: &StoredMessage) -> MailMessage {
    MailMessage {
        id: message.id as i32,
        folder: SharedString::new(),
        subject: message.subject.as_str().into(),
        sender: message.sender.as_str().into(),
        address: message.sender_address.as_str().into(),
        preview: SharedString::new(),
        body: message.body_text.as_str().into(),
        date: message.date.as_str().into(),
        unread: !message.seen,
        starred: message.flagged,
    }
}

/// Build a Slint-free snapshot of the main window state for the ETUI port.
pub fn snapshot(state: &AppState) -> ui_state::MainViewState {
    let accounts: Vec<ui_state::AccountChoice> = state
        .accounts
        .iter()
        .map(ui_state::AccountChoice::from_account)
        .collect();

    let folders: Vec<ui_state::FolderRow> = if current_account(state).is_some() {
        state
            .folders
            .iter()
            .map(|folder| {
                let (total, unread) = state.db.folder_counts(folder.id).unwrap_or((0, 0));
                ui_state::FolderRow::from_folder(folder, total as i64, unread as i64)
            })
            .collect()
    } else {
        STANDARD_FOLDERS
            .iter()
            .map(|(name, glyph)| ui_state::FolderRow::standard(name, glyph))
            .collect()
    };

    let messages: Vec<ui_state::MessageRow> = state
        .summaries
        .iter()
        .map(ui_state::MessageRow::from_summary)
        .collect();

    let selected_index = state
        .selected_id
        .and_then(|id| state.summaries.iter().position(|m| m.id == id))
        .map(|i| i as i32)
        .unwrap_or(-1);

    let message = state
        .selected_id
        .and_then(|id| state.db.message(id).ok().flatten())
        .map(|m| ui_state::MessageView::from_message(&m));

    let total = messages.len();
    let unread = messages.iter().filter(|m| m.unread).count();
    let list_subtitle = if current_account(state).is_none() {
        "Add an account to get started".to_owned()
    } else {
        format!(
            "{} message{} · {} unread",
            total,
            if total == 1 { "" } else { "s" },
            unread
        )
    };

    let status = if let Some(account) = current_account(state) {
        if state.online {
            format!("Connected as {} · Local store active", account.email)
        } else {
            format!("Offline · working from local store ({})", account.email)
        }
    } else {
        "No account connected yet.".to_owned()
    };

    ui_state::MainViewState {
        accounts,
        selected_account: state.account_index,
        folders,
        selected_folder: state
            .folder
            .as_ref()
            .map(|f| f.name.clone())
            .unwrap_or_else(|| "Inbox".to_owned()),
        messages,
        selected_message: state.selected_id,
        selected_index,
        message,
        search: state.search.clone(),
        status,
        list_subtitle,
        online: state.online,
        has_selection: state.selected_id.is_some(),
    }
}

fn refresh(ui: &MainWindow, state: &mut AppState) {
    reload_accounts(ui, state);
    load_folder_list(ui, state);
    load_messages(ui, state);
    ui.set_online(state.online);
    update_status(ui, state);
}

fn update_status(ui: &MainWindow, state: &AppState) {
    let text = if let Some(account) = current_account(state) {
        match &state.folder {
            Some(folder) => {
                let (total, unread) = state.db.folder_counts(folder.id).unwrap_or((0, 0));
                format!(
                    "{} Â· {} message{} Â· {} unread Â· {}",
                    folder.name,
                    total,
                    if total == 1 { "" } else { "s" },
                    unread,
                    account.email
                )
            }
            None => format!("{} Â· no folder selected", account.email),
        }
    } else {
        "No account configured. Open Settings to add one.".to_string()
    };
    set_status(ui, text);
}

// ---------------------------------------------------------------------------
// Server change queue
// ---------------------------------------------------------------------------

fn queue_change(state: &AppState, account_id: i64, change: mail::push::ServerChange) {
    let _ = state.change_tx.send(ChangeMsg { account_id, change });
}

/// Remote mailbox + UID of a locally stored message, if it came from a server.
fn server_target(state: &AppState, message_id: i64) -> Option<(i64, String, u32)> {
    let message = state.db.message(message_id).ok().flatten()?;
    let uid = message.uid?;
    let folder = state.folders.iter().find(|f| f.id == message.folder_id)?;
    Some((folder.account_id, folder.remote_name.clone(), uid))
}

/// Apply a batch of queued changes. Runs on the worker thread (no UI state).
fn apply_change_batch(batch: &[ChangeMsg]) -> Option<String> {
    use std::collections::BTreeMap;

    let mut grouped: BTreeMap<i64, Vec<&mail::push::ServerChange>> = BTreeMap::new();
    for message in batch {
        grouped
            .entry(message.account_id)
            .or_default()
            .push(&message.change);
    }

    let db = Database::open_default().ok()?;
    let mut applied = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for (account_id, changes) in grouped {
        let Ok(Some(account)) = db.account(account_id) else {
            continue;
        };
        let credential = match mail::resolve_credential(&account) {
            Ok(credential) => credential,
            Err(error) => {
                failures.push(format!("{}: {error:#}", account.email));
                continue;
            }
        };
        match mail::push::apply_all(&account, credential.as_credential(), &changes) {
            Ok(outcome) => {
                applied += outcome.applied;
                failures.extend(
                    outcome
                        .failures
                        .into_iter()
                        .map(|failure| format!("{}: {failure}", account.email)),
                );
            }
            Err(error) => failures.push(format!("{}: {error:#}", account.email)),
        }
    }

    if failures.is_empty() {
        Some(format!(
            "Server updated: {applied} change{}.",
            if applied == 1 { "" } else { "s" }
        ))
    } else {
        Some(format!(
            "Server update failed for {} change(s): {}",
            failures.len(),
            failures.join("; ")
        ))
    }
}

/// Long-lived worker applying queued changes, batching bursts together.
fn start_change_worker(ui: &MainWindow) -> std::sync::mpsc::Sender<ChangeMsg> {
    let (sender, receiver) = std::sync::mpsc::channel::<ChangeMsg>();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        while let Ok(first) = receiver.recv() {
            let mut batch = vec![first];
            while let Ok(next) = receiver.try_recv() {
                batch.push(next);
            }
            if let Some(status) = apply_change_batch(&batch) {
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_changes_finished(status.into());
                    }
                });
            }
        }
    });
    sender
}

// ---------------------------------------------------------------------------
// IMAP IDLE watcher
// ---------------------------------------------------------------------------

fn stop_idle_watcher(state: &mut AppState) {
    if let Some((_, stop)) = state.idle_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
}

/// Watch the current account's Inbox for new mail. Restarting is safe:
/// the previous watcher is asked to stop and exits within one wait slice.
fn start_idle_watcher(ui: &MainWindow, state: &mut AppState) {
    stop_idle_watcher(state);

    let Some(account) = current_account(state).cloned() else {
        return;
    };
    let remote_inbox = state
        .folders
        .iter()
        .find(|folder| folder.kind == "inbox")
        .map(|folder| folder.remote_name.clone())
        .unwrap_or_else(|| "INBOX".to_string());

    let stop = Arc::new(AtomicBool::new(false));
    state.idle_stop = Some((account.id, stop.clone()));

    let weak = ui.as_weak();
    let db_path = Database::default_path();
    std::thread::spawn(move || {
        let mut last_error = String::new();
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }

            let account_for_sync = account.clone();
            let weak_for_sync = weak.clone();
            let db_path_for_sync = db_path.clone();
            let keep_going = || !stop.load(Ordering::Relaxed);

            let result = (|| -> Result<()> {
                let credential = mail::resolve_credential(&account)?;
                mail::idle::watch_inbox(
                    &account,
                    credential.as_credential(),
                    &remote_inbox,
                    keep_going,
                    move || {
                        let outcome = (|| -> Result<mail::SyncReport> {
                            let credential = mail::resolve_credential(&account_for_sync)?;
                            mail::sync_account(
                                &db_path_for_sync,
                                &account_for_sync,
                                credential.as_credential(),
                            )
                        })();
                        let status = match outcome {
                            Ok(report) => format!(
                                "New mail Â· {} new message{}",
                                report.new_messages,
                                if report.new_messages == 1 { "" } else { "s" }
                            ),
                            Err(error) => format!("Sync failed: {error:#}"),
                        };
                        let weak = weak_for_sync.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.invoke_sync_finished(status.into());
                            }
                        });
                    },
                )
            })();

            match result {
                Ok(()) => return, // asked to stop
                Err(error) => {
                    let text = format!("Live mail check unavailable: {error:#}");
                    if text != last_error {
                        last_error = text.clone();
                        let weak = weak.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.invoke_watch_status(text.into());
                            }
                        });
                    }
                    // Back off, staying responsive to the stop flag.
                    for _ in 0..12 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(5));
                    }
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Event wiring
// ---------------------------------------------------------------------------

fn wire_events(ui: &MainWindow, state: Rc<RefCell<AppState>>) {
    let weak = ui.as_weak();

    // Folder navigation
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_folder_selected(move |name| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if current_account(&st).is_none() {
                set_status(&ui, "Add an account first (Settings).");
                return;
            }
            st.folder = st.folders.iter().find(|f| f.name == name.as_str()).cloned();
            st.selected_id = None;
            st.search.clear();
            ui.set_search_text(SharedString::new());
            st.settings.last_folder = name.to_string();
            st.settings.save();
            refresh(&ui, &mut st);
        });
    }

    // Search
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_search_changed(move |text| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.search = text.to_string();
            st.selected_id = None;
            refresh(&ui, &mut st);
        });
    }

    // Message selection
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_message_selected(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(summary) = st.summaries.get(index.max(0) as usize).cloned() else {
                return;
            };
            st.selected_id = Some(summary.id);
            if !summary.seen {
                let _ = st.db.set_seen(summary.id, true);
                if let Some((account_id, folder, uid)) = server_target(&st, summary.id) {
                    queue_change(
                        &st,
                        account_id,
                        mail::push::ServerChange::Seen {
                            folder,
                            uid,
                            seen: true,
                        },
                    );
                }
            }
            refresh(&ui, &mut st);
        });
    }

    // Star toggle
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_star_toggled(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(summary) = st.summaries.get(index.max(0) as usize).cloned() else {
                return;
            };
            let flagged = !summary.flagged;
            let _ = st.db.set_flagged(summary.id, flagged);
            if let Some((account_id, folder, uid)) = server_target(&st, summary.id) {
                queue_change(
                    &st,
                    account_id,
                    mail::push::ServerChange::Flagged {
                        folder,
                        uid,
                        flagged,
                    },
                );
            }
            refresh(&ui, &mut st);
        });
    }

    // Theme
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_theme_toggled(move || {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.settings.dark_theme = !st.settings.dark_theme;
            ui.global::<Theme>().set_dark(st.settings.dark_theme);
            st.settings.save();
        });
    }

    // Toolbar
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_toolbar_action(move |action| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            match action.as_str() {
                "settings" => {
                    ui.set_accounts_open(true);
                    return;
                }
                "delete" | "junk" => {
                    act_on_selected(&ui, &mut st, action.as_str());
                    return;
                }
                "reply" | "forward" => {
                    set_status(&ui, "Reply and Forward arrive with the rich composer (Phase 3).");
                }
                "contacts" => {
                    reload_contacts(&ui, &st);
                    ui.set_contacts_status("".into());
                    ui.set_contacts_open(true);
                }
                "store" => {
                    set_status(&ui, "The Community Store arrives in Phase 5.");
                }
                _ => {}
            }
        });
    }

    // Sidebar quick links
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_quick_link(move |name| {
            let ui = weak.unwrap();
            match name.as_str() {
                "settings" => ui.set_accounts_open(true),
                "contacts" => {
                    let st = state.borrow();
                    reload_contacts(&ui, &st);
                    ui.set_contacts_status("".into());
                    ui.set_contacts_open(true);
                }
                "store" => set_status(&ui, "The Community Store arrives in Phase 5."),
                _ => {}
            }
        });
    }

    // Contacts window
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_contact_add(move |name, address| {
            let ui = weak.unwrap();
            let result = {
                let st = state.borrow();
                contacts::add(&st.db, name.as_str(), address.as_str())
            };
            match result {
                Ok(_) => {
                    let st = state.borrow();
                    reload_contacts(&ui, &st);
                    ui.set_contacts_status("Contact added.".into());
                }
                Err(error) => ui.set_contacts_status(format!("{error}").into()),
            }
        });
    }
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_contact_remove(move |id| {
            let ui = weak.unwrap();
            let result = {
                let st = state.borrow();
                contacts::remove(&st.db, id as i64)
            };
            match result {
                Ok(()) => {
                    let st = state.borrow();
                    reload_contacts(&ui, &st);
                    ui.set_contacts_status("Contact removed.".into());
                }
                Err(error) => ui.set_contacts_status(format!("{error}").into()),
            }
        });
    }
    {
        let weak = weak.clone();
        ui.on_contacts_close(move || {
            let ui = weak.unwrap();
            ui.set_contacts_open(false);
        });
    }

    // Composer: start a fresh message
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_compose_new(move || {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.attachments.clear();
            st.composer = composer::Composer::new();
            ui.set_attachment_names(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
            publish_editor(&ui, &mut st);
            ui.set_compose_open(true);
        });
    }

    // Composer: apply formatting to the selection
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_compose_format(move |kind| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Err(error) = st.composer.apply_format(kind.as_str()) {
                set_status(&ui, format!("Formatting failed: {error}"));
                return;
            }
            publish_editor(&ui, &mut st);
        });
    }

    // Composer: keyboard input on the WYSIWYG canvas
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_compose_key(move |kind, text, ctrl, shift| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();

            // System clipboard operations (Slint 1.19 has no clipboard API).
            match kind.as_str() {
                "copy" => {
                    let selected = st.composer.selected_text();
                    if !selected.is_empty() {
                        let _ = arboard::Clipboard::new()
                            .and_then(|mut clipboard| clipboard.set_text(selected));
                    }
                    return;
                }
                "cut" => {
                    let selected = st.composer.selected_text();
                    if !selected.is_empty() {
                        let _ = arboard::Clipboard::new()
                            .and_then(|mut clipboard| clipboard.set_text(selected));
                        let _ = st.composer.handle_key("backspace", "", false, false);
                        publish_editor(&ui, &mut st);
                    }
                    return;
                }
                "paste" => {
                    if let Ok(mut clipboard) = arboard::Clipboard::new() {
                        if let Ok(pasted) = clipboard.get_text() {
                            if let Err(error) = st.composer.paste_text(&pasted) {
                                set_status(&ui, format!("Paste failed: {error}"));
                            }
                            publish_editor(&ui, &mut st);
                        }
                    }
                    return;
                }
                _ => {}
            }

            if let Err(error) = st.composer.handle_key(kind.as_str(), text.as_str(), ctrl, shift) {
                set_status(&ui, format!("Editor: {error}"));
                return;
            }
            publish_editor(&ui, &mut st);
        });
    }

    // Composer: mouse caret placement and drag selection
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_compose_pointer_pressed(move |x, y, shift| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(position) = st.composer.position_at_point(x, y) {
                if shift {
                    st.composer.extend_to(position);
                } else {
                    st.composer.set_caret(position);
                }
                publish_editor(&ui, &mut st);
            }
        });
    }
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_compose_pointer_dragged(move |x, y| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(position) = st.composer.position_at_point(x, y) {
                st.composer.extend_to(position);
                publish_editor(&ui, &mut st);
            }
        });
    }

    // Attachment save (native file dialog)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_attachment_save(move |index| {
            let ui = weak.unwrap();
            let Some((_, attachment)) = ({
                let st = state.borrow();
                selected_attachment(&st, index)
            }) else {
                return;
            };
            let name = safe_file_name(&attachment.filename);
            let Some(path) = rfd::FileDialog::new().set_file_name(&name).save_file() else {
                return;
            };
            match std::fs::write(&path, &attachment.data) {
                Ok(()) => set_status(&ui, format!("Saved attachment to {}.", path.display())),
                Err(error) => set_status(&ui, format!("Could not save attachment: {error}")),
            }
        });
    }

    // Attachment open (temp copy handed to the OS for benign types only)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_attachment_open(move |index| {
            let ui = weak.unwrap();
            let Some((message_id, attachment)) = ({
                let st = state.borrow();
                selected_attachment(&st, index)
            }) else {
                return;
            };
            if !is_safe_to_open(&attachment.mime) {
                set_status(
                    &ui,
                    "This file type is not opened directly. Use Save and open it deliberately.",
                );
                return;
            }
            let directory = std::env::temp_dir()
                .join("sparkpc-mail-attachments")
                .join(message_id.to_string());
            let path = directory.join(safe_file_name(&attachment.filename));
            if let Err(error) =
                std::fs::create_dir_all(&directory).and_then(|_| std::fs::write(&path, &attachment.data))
            {
                set_status(&ui, format!("Could not prepare attachment: {error}"));
                return;
            }
            match open::that(&path) {
                Ok(()) => set_status(&ui, format!("Opened {}.", path.display())),
                Err(error) => set_status(&ui, format!("Could not open attachment: {error}")),
            }
        });
    }

    // Sync (network + database work happens on a worker thread)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_sync_clicked(move || {
            let ui = weak.unwrap();
            let st = state.borrow();
            let Some(account) = current_account(&st).cloned() else {
                set_status(&ui, "Add an account first (Settings).");
                return;
            };
            set_status(&ui, format!("Syncing {}â€¦", account.email));
            let db_path = Database::default_path();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let outcome = (|| -> Result<mail::SyncReport> {
                    let credential = mail::resolve_credential(&account)?;
                    mail::sync_account(&db_path, &account, credential.as_credential())
                })();
                let status = match outcome {
                    Ok(report) => {
                        let mut text = format!(
                            "Synced {} folders Â· {} new message{}",
                            report.folders,
                            report.new_messages,
                            if report.new_messages == 1 { "" } else { "s" }
                        );
                        if !report.failures.is_empty() {
                            text.push_str(&format!(" Â· {} folder(s) failed", report.failures.len()));
                        }
                        text
                    }
                    Err(error) => format!("Sync failed: {error:#}"),
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_sync_finished(status.into());
                    }
                })
                .ok();
            });
        });
    }

    // Sync finished (back on the UI thread)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_sync_finished(move |status| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.online = !status.starts_with("Sync failed");
            refresh(&ui, &mut st);
            set_status(&ui, status);
        });
    }

    // Server-side change results (read/star/delete pushed to IMAP)
    {
        let weak = weak.clone();
        ui.on_changes_finished(move |status| {
            let ui = weak.unwrap();
            set_status(&ui, status);
        });
    }

    // Live (IDLE) watcher status
    {
        let weak = weak.clone();
        ui.on_watch_status(move |status| {
            let ui = weak.unwrap();
            set_status(&ui, status);
        });
    }

    // Account switching
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_account_changed(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if index < 0 || index as usize >= st.accounts.len() {
                return;
            }
            st.account_index = index as usize;
            st.folder = None;
            st.selected_id = None;
            st.search.clear();
            ui.set_search_text(SharedString::new());

            let account_id = current_account(&st).map(|a| a.id);
            st.folders = account_id
                .and_then(|id| st.db.folders(id).ok())
                .unwrap_or_default();
            st.folder = st
                .folders
                .iter()
                .find(|f| f.kind == "inbox")
                .or_else(|| st.folders.first())
                .cloned();
            refresh(&ui, &mut st);
            start_idle_watcher(&ui, &mut st);
        });
    }

    // Remove an account
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_account_remove(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(account) = st.accounts.get(index.max(0) as usize).cloned() else {
                return;
            };
            if let Err(error) = st.db.delete_account(account.id) {
                ui.set_account_status(format!("Could not remove account: {error}").into());
                return;
            }
            security::delete(&account.email);
            st.account_index = 0;
            st.folder = None;
            st.selected_id = None;
            refresh(&ui, &mut st);
            start_idle_watcher(&ui, &mut st);
            ui.set_account_status(format!("Removed {}.", account.email).into());
        });
    }

    // Save an account from the dialog
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_account_save(move |provider_index, email, name, password, client_id, imap_host, imap_port, imap_starttls, smtp_host, smtp_port, smtp_starttls| {
            let ui = weak.unwrap();
            let saved = {
                let mut st = state.borrow_mut();
                match save_account(
                    &mut st,
                    provider_index,
                    email.as_str(),
                    name.as_str(),
                    password.as_str(),
                    client_id.as_str(),
                    imap_host.as_str(),
                    imap_port.as_str(),
                    imap_starttls,
                    smtp_host.as_str(),
                    smtp_port.as_str(),
                    smtp_starttls,
                ) {
                    Ok(message) => {
                        ui.set_account_status(message.into());
                        ui.set_accounts_open(false);
                        refresh(&ui, &mut st);
                        start_idle_watcher(&ui, &mut st);
                        true
                    }
                    Err(error) => {
                        ui.set_account_status(format!("{error}").into());
                        false
                    }
                }
            };
            // Start the first sync outside the state borrow.
            if saved {
                ui.invoke_sync_clicked();
            }
        });
    }

    // OAuth sign-in (browser flow on a worker thread)
    {
        let weak = weak.clone();
        ui.on_oauth_signin(move |provider_index, email, client_id| {
            let ui = weak.unwrap();
            let provider = Provider::ALL
                .get(provider_index.max(0) as usize)
                .copied()
                .unwrap_or(Provider::Imap);
            let Some(endpoints) = provider.preset().oauth else {
                ui.set_account_status("This provider does not support OAuth sign-in.".into());
                return;
            };
            let email = email.to_string();
            let client_id = client_id.to_string();
            if email.trim().is_empty() || client_id.trim().is_empty() {
                ui.set_account_status("Enter the email address and OAuth client id first.".into());
                return;
            }
            ui.set_account_status("Opening the browser for sign-inâ€¦".into());
            let weak = weak.clone();
            std::thread::spawn(move || {
                let outcome = oauth::run_authorization_flow(&endpoints, &client_id, None);
                let status = match outcome {
                    Ok(tokens) => {
                        let mut secret = security::load(&email).unwrap_or_default();
                        secret.access_token = Some(tokens.access_token);
                        if tokens.refresh_token.is_some() {
                            secret.refresh_token = tokens.refresh_token;
                        }
                        secret.expires_at = tokens.expires_at;
                        secret.client_id = Some(client_id);
                        match security::save(&email, &secret) {
                            Ok(()) => format!("Signed in as {email}. Now click Save account."),
                            Err(error) => format!("Signed in, but storing the token failed: {error}"),
                        }
                    }
                    Err(error) => format!("Sign-in failed: {error:#}"),
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_oauth_finished(status.into());
                    }
                })
                .ok();
            });
        });
    }

    // OAuth finished (UI thread)
    {
        let weak = weak.clone();
        ui.on_oauth_finished(move |status| {
            let ui = weak.unwrap();
            ui.set_account_status(status);
        });
    }

    // Accounts dialog close
    {
        let weak = weak.clone();
        ui.on_accounts_close(move || {
            let ui = weak.unwrap();
            ui.set_accounts_open(false);
        });
    }

    // Attach files
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_attach_files(move || {
            let ui = weak.unwrap();
            let files = rfd::FileDialog::new()
                .set_title("Attach files")
                .pick_files()
                .unwrap_or_default();
            if files.is_empty() {
                return;
            }
            let mut st = state.borrow_mut();
            st.attachments.extend(files);
            let names: Vec<SharedString> = st
                .attachments
                .iter()
                .filter_map(|path| path.file_name().map(|n| SharedString::from(n.to_string_lossy().to_string())))
                .collect();
            ui.set_attachment_names(ModelRc::new(VecModel::from(names)));
        });
    }

    // Send mail (SMTP on a worker thread)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_send_mail(move |to, subject| {
            let ui = weak.unwrap();
            let st = state.borrow();
            let Some(account) = current_account(&st).cloned() else {
                set_status(&ui, "Add an account before sending mail.");
                return;
            };
            let recipients: Vec<String> = to
                .split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if recipients.is_empty() {
                set_status(&ui, "Add at least one recipient.");
                return;
            }
            let outgoing = mail::send::OutgoingMessage {
                to: recipients,
                subject: subject.to_string(),
                text: st.composer.text(),
                html: Some(st.composer.html()),
                attachments: st
                    .attachments
                    .iter()
                    .map(|path| {
                        let filename = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "attachment".into());
                        let mime = mime_for_path(path);
                        let data = std::fs::read(path).unwrap_or_default();
                        mail::send::OutgoingAttachment { filename, mime, data }
                    })
                    .collect(),
                ..Default::default()
            };
            let db_path = Database::default_path();
            set_status(&ui, format!("Sending via {}â€¦", account.smtp.host));
            let weak = weak.clone();
            std::thread::spawn(move || {
                let outcome = (|| -> Result<()> {
                    let credential = mail::resolve_credential(&account)?;
                    let raw = mail::send::send(&account, &credential.as_credential(), &outgoing)?;
                    if let Err(error) = mail::append_to_sent(&db_path, &account, credential.as_credential(), &raw) {
                        return Err(anyhow!("Message sent, but saving the Sent copy failed: {error:#}"));
                    }
                    Ok(())
                })();
                let status = match outcome {
                    Ok(()) => "Message sent.".to_string(),
                    Err(error) => format!("{error:#}"),
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_send_finished(status.into());
                    }
                })
                .ok();
            });
        });
    }

    // Send finished (UI thread)
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_send_finished(move |status| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.attachments.clear();
            ui.set_attachment_names(ModelRc::new(VecModel::from(Vec::<SharedString>::new())));
            load_messages(&ui, &mut st);
            set_status(&ui, status);
        });
    }

    // Save draft
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_save_draft(move |to, subject| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            let Some(account) = current_account(&st).cloned() else {
                set_status(&ui, "Add an account before saving drafts.");
                return;
            };
            let Some(drafts) = st.db.folder_by_kind(account.id, "drafts").ok().flatten() else {
                set_status(&ui, "No Drafts folder found yet. Sync the account first.");
                return;
            };
            let message = StoredMessage {
                subject: if subject.trim().is_empty() {
                    "(no subject)".into()
                } else {
                    subject.to_string()
                },
                sender: "You (draft)".into(),
                sender_address: account.email.clone(),
                recipients: to.to_string(),
                date: "Just now".into(),
                body_text: st.composer.text(),
                body_html: st.composer.html(),
                ..Default::default()
            };
            match st.db.insert_message(drafts.id, &message) {
                Ok(_) => {
                    st.folder = Some(drafts);
                    st.selected_id = None;
                    refresh(&ui, &mut st);
                    set_status(&ui, "Draft saved.");
                }
                Err(error) => set_status(&ui, format!("Could not save draft: {error}")),
            }
        });
    }
}

/// Move the selected message to Junk/Trash, or delete permanently from Trash.
fn act_on_selected(ui: &MainWindow, state: &mut AppState, action: &str) {
    let Some(id) = state.selected_id else {
        set_status(ui, "Select a message first.");
        return;
    };
    let Some(account) = current_account(state).cloned() else {
        return;
    };
    let server = server_target(state, id);
    let current_folder_kind = state
        .folders
        .iter()
        .find(|f| Some(f.id) == state.folder.as_ref().map(|f| f.id))
        .map(|f| f.kind.clone())
        .unwrap_or_default();

    if action == "delete" && current_folder_kind == "trash" {
        if let Err(error) = state.db.delete_message(id) {
            set_status(ui, format!("Could not delete: {error}"));
            return;
        }
        if let Some((account_id, folder, uid)) = server {
            queue_change(
                state,
                account_id,
                mail::push::ServerChange::Delete { folder, uid },
            );
        }
        state.selected_id = None;
        refresh(ui, state);
        set_status(ui, "Message deleted permanently.");
        return;
    }

    let target_kind = if action == "junk" { "junk" } else { "trash" };
    let Some(target) = state
        .folders
        .iter()
        .find(|f| f.kind == target_kind)
        .cloned()
    else {
        set_status(ui, format!("No {} folder for {}.", target_kind, account.email));
        return;
    };
    if let Err(error) = state.db.move_message(id, target.id) {
        set_status(ui, format!("Could not move message: {error}"));
        return;
    }
    if let Some((account_id, folder, uid)) = server {
        queue_change(
            state,
            account_id,
            mail::push::ServerChange::Move {
                folder,
                uid,
                target: target.remote_name.clone(),
            },
        );
    }
    state.selected_id = None;
    refresh(ui, state);
    set_status(ui, format!("Moved to {}.", target.name));
}

/// Persist an account submitted by the dialog. Returns a status message.
#[allow(clippy::too_many_arguments)]
fn save_account(
    state: &mut AppState,
    provider_index: i32,
    email: &str,
    name: &str,
    password: &str,
    client_id: &str,
    imap_host: &str,
    imap_port: &str,
    imap_starttls: bool,
    smtp_host: &str,
    smtp_port: &str,
    smtp_starttls: bool,
) -> Result<String> {
    let email = email.trim();
    if !email.contains('@') {
        return Err(anyhow!("Enter a valid email address."));
    }
    let provider = Provider::ALL
        .get(provider_index.max(0) as usize)
        .copied()
        .unwrap_or(Provider::Imap);
    let preset = provider.preset();

    let (imap, smtp) = if provider == Provider::Imap {
        let host = imap_host.trim();
        let smtp_host = smtp_host.trim();
        if host.is_empty() || smtp_host.is_empty() {
            return Err(anyhow!("Enter the IMAP and SMTP server hosts."));
        }
        (
            ServerConfig {
                host: host.to_string(),
                port: imap_port.trim().parse().unwrap_or(993),
                security: if imap_starttls { Security::StartTls } else { Security::Tls },
            },
            ServerConfig {
                host: smtp_host.to_string(),
                port: smtp_port.trim().parse().unwrap_or(465),
                security: if smtp_starttls { Security::StartTls } else { Security::Tls },
            },
        )
    } else {
        (preset.imap, preset.smtp)
    };

    let auth = if !password.trim().is_empty() {
        AuthKind::Password
    } else if preset.oauth.is_some() {
        AuthKind::OAuth2
    } else {
        return Err(anyhow!("Enter the account password."));
    };

    let existing = state.accounts.iter().find(|a| a.email == email).cloned();
    let account = Account {
        id: existing.as_ref().map(|a| a.id).unwrap_or(0),
        email: email.to_string(),
        display_name: name.trim().to_string(),
        provider,
        auth,
        imap,
        smtp,
        username: email.to_string(),
        oauth_client_id: if client_id.trim().is_empty() {
            None
        } else {
            Some(client_id.trim().to_string())
        },
    };
    state.db.save_account(&account)?;

    if !password.trim().is_empty() {
        let mut secret = security::load(email).unwrap_or_default();
        secret.password = Some(password.to_string());
        security::save(email, &secret).map_err(|e| anyhow!(e))?;
    } else if !client_id.trim().is_empty() {
        let mut secret = security::load(email).unwrap_or_default();
        secret.client_id = Some(client_id.trim().to_string());
        let _ = security::save(email, &secret);
    }

    state.account_index = state
        .accounts
        .iter()
        .position(|a| a.email == email)
        .unwrap_or(0);
    state.folder = None;
    state.selected_id = None;
    Ok(format!("Saved {email}."))
}

fn mime_for_path(path: &std::path::Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "txt" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .to_string()
}

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

/// Load a read-only main-window snapshot from the local store.
///
/// Used by the ETUI port to render real data without the Slint UI. This
/// performs no network access and does not start workers.
pub fn load_snapshot() -> anyhow::Result<ui_state::MainViewState> {
    let settings = Settings::load();
    let db = Database::open_default()?;

    let accounts = db.accounts().unwrap_or_default();
    let account_index = 0usize;
    let (folders, folder, summaries, selected_id) = if let Some(account) = accounts.get(account_index) {
        let folders = db.folders(account.id).unwrap_or_default();
        let folder = folders
            .iter()
            .find(|f| f.kind == "inbox")
            .or_else(|| folders.first())
            .cloned();
        let summaries = folder
            .as_ref()
            .and_then(|f| db.messages(f.id).ok())
            .unwrap_or_default();
        let selected_id = summaries.first().map(|m| m.id);
        (folders, folder, summaries, selected_id)
    } else {
        (Vec::new(), None, Vec::new(), None)
    };

    let state = AppState {
        db,
        settings,
        accounts,
        account_index,
        folders,
        folder,
        summaries,
        selected_id,
        search: String::new(),
        attachments: Vec::new(),
        online: false,
        change_tx: std::sync::mpsc::channel().0,
        idle_stop: None,
        composer: composer::Composer::new(),
    };
    Ok(snapshot(&state))
}

pub fn run() -> Result<(), slint::PlatformError> {
    let settings = Settings::load();

    let ui = MainWindow::new()?;
    ui.global::<Theme>().set_dark(settings.dark_theme);

    let db = match Database::open_default() {
        Ok(db) => db,
        Err(error) => {
            eprintln!("could not open the mail database: {error:#}");
            return ui.run();
        }
    };
    // Daily-ish safety backup before touching the store.
    let backup = crate::settings::data_dir().join("backups").join("mail-backup.db");
    if !backup.exists() {
        let _ = db.backup_to(&backup);
    }

    let change_tx = start_change_worker(&ui);

    let accounts = db.accounts().unwrap_or_default();
    let mut state = AppState {
        db,
        settings,
        accounts,
        account_index: 0,
        folders: Vec::new(),
        folder: None,
        summaries: Vec::new(),
        selected_id: None,
        search: String::new(),
        attachments: Vec::new(),
        online: false,
        change_tx,
        idle_stop: None,
        composer: composer::Composer::new(),
    };

    // Pick the Inbox of the first account, if one exists.
    if current_account(&state).is_some() {
        let account_id = current_account(&state).map(|a| a.id);
        state.folders = account_id
            .and_then(|id| state.db.folders(id).ok())
            .unwrap_or_default();
        state.folder = state
            .folders
            .iter()
            .find(|f| f.kind == "inbox")
            .or_else(|| state.folders.first())
            .cloned();
    }

    let state = Rc::new(RefCell::new(state));
    refresh(&ui, &mut state.borrow_mut());
    wire_events(&ui, state.clone());
    {
        let mut st = state.borrow_mut();
        start_idle_watcher(&ui, &mut st);
    }

    ui.run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Provider;

    #[test]
    fn glyphs_cover_every_folder_kind() {
        for kind in ["inbox", "drafts", "sent", "junk", "trash", "archive", "custom"] {
            assert!(!glyph_for(kind).is_empty());
        }
    }

    #[test]
    fn account_labels_handle_empty_and_named_accounts() {
        assert_eq!(account_labels(&[]), vec![SharedString::from("No account")]);
        let account = Account::new("me@example.com", "Me", Provider::Imap);
        assert_eq!(
            account_labels(&[account]),
            vec![SharedString::from("Me <me@example.com>")]
        );
    }

    #[test]
    fn contact_entries_map_ids_and_fields() {
        let list = vec![crate::database::Contact {
            id: 7,
            name: "Alice".into(),
            address: "alice@example.com".into(),
            notes: String::new(),
        }];
        let entries = contact_entries(&list);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, 7);
        assert_eq!(entries[0].name.as_str(), "Alice");
        assert_eq!(entries[0].address.as_str(), "alice@example.com");
    }

    #[test]
    fn mime_guessing_by_extension() {
        assert_eq!(mime_for_path(std::path::Path::new("a/b/photo.PNG")), "image/png");
        assert_eq!(mime_for_path(std::path::Path::new("notes.txt")), "text/plain");
        assert_eq!(mime_for_path(std::path::Path::new("blob.xyz")), "application/octet-stream");
    }

    #[test]
    fn attachment_sizes_are_human_readable() {
        assert_eq!(size_label(512), "512 B");
        assert_eq!(size_label(2048), "2.0 KB");
        assert_eq!(size_label(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn attachment_file_names_are_sanitized() {
        assert_eq!(safe_file_name("../../evil.exe"), "evil.exe");
        assert_eq!(safe_file_name("a\\b\\c.txt"), "c.txt");
        assert_eq!(safe_file_name("bad:name?.txt"), "bad_name_.txt");
        assert_eq!(safe_file_name(".."), "attachment");
        assert_eq!(safe_file_name(""), "attachment");
    }

    #[test]
    fn only_benign_types_open_directly() {
        assert!(is_safe_to_open("image/png"));
        assert!(is_safe_to_open("text/plain; charset=utf-8"));
        assert!(is_safe_to_open("application/pdf"));
        assert!(!is_safe_to_open("application/x-msdownload"));
        assert!(!is_safe_to_open("image/svg+xml"));
        assert!(!is_safe_to_open("text/html"));
    }
}
