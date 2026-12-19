//! Application state and the bridge between the Rust backend and the
//! Slint UI.
//!
//! Phase 1 keeps the mailbox in memory and demonstrates the real
//! interaction loop: folder navigation, search, selection, read state,
//! stars, junk/trash moves and local drafts. IMAP/SMTP and SQLite replace
//! the in-memory store in Phase 2 without changing the UI contract.

use crate::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

/// The folders shown in the sidebar. Custom folders will join this list
/// once the SQLite store lands in Phase 2.
const FOLDERS: [(&str, &str); 6] = [
    ("Inbox", "✉"),
    ("Drafts", "✎"),
    ("Sent", "→"),
    ("Junk", "⚠"),
    ("Trash", "✕"),
    ("Archive", "▣"),
];

#[derive(Clone)]
struct MailItem {
    id: usize,
    folder: String,
    subject: String,
    sender: String,
    address: String,
    preview: String,
    body: String,
    date: String,
    unread: bool,
    starred: bool,
}

struct AppState {
    items: Vec<MailItem>,
    folder: String,
    search: String,
    settings: Settings,
    /// Ids of the items matching folder + search, in display order.
    filtered: Vec<usize>,
    /// Id of the selected message, if any.
    selected: Option<usize>,
}

fn mail(
    id: usize,
    folder: &str,
    sender: &str,
    address: &str,
    subject: &str,
    preview: &str,
    body: &str,
    date: &str,
    unread: bool,
    starred: bool,
) -> MailItem {
    MailItem {
        id,
        folder: folder.to_string(),
        subject: subject.to_string(),
        sender: sender.to_string(),
        address: address.to_string(),
        preview: preview.to_string(),
        body: body.to_string(),
        date: date.to_string(),
        unread,
        starred,
    }
}

fn seed_mailbox() -> Vec<MailItem> {
    vec![
        mail(
            1,
            "Inbox",
            "SparkPC Mail Team",
            "hello@sparkpc.example",
            "Welcome to SparkPC Mail",
            "Your new mailbox is installed. Here is what works today…",
            "Hi there,\n\nWelcome to SparkPC Mail! This is the Phase 1 foundation build: the window, folders, message list, reading pane, search and theme switching are live.\n\nEmail sync (IMAP/SMTP), accounts and OAuth arrive in Phase 2. The composer, stationery and animations follow in Phases 3 and 4, and the Community Store in Phase 5.\n\nYour mailbox is fully usable without a SparkPC account.\n\n— The SparkPC Mail Team",
            "9:42 AM",
            true,
            true,
        ),
        mail(
            2,
            "Inbox",
            "Maggie Holloway",
            "maggie@postcardpals.example",
            "Your dancing snowman stationery is ready",
            "I finished the winter set - three backgrounds and a matching notifier…",
            "Hey!\n\nI finished the winter stationery set: three backgrounds, a frosty border and a dancing snowman notifier with jingle-bell sound.\n\nCan't wait to see it in the composer once stationery support lands. I'll bring the .impack file to the next coffee chat.\n\nMaggie",
            "8:15 AM",
            true,
            false,
        ),
        mail(
            3,
            "Inbox",
            "Devon Park",
            "devon@example.com",
            "Weekend photo walk?",
            "The old rail bridge is supposed to be gorgeous at sunrise…",
            "The old rail bridge is supposed to be gorgeous at sunrise. Want to meet at the north gate around 6:30 on Saturday?\n\nBring the good lens and I'll bring coffee.\n\nDevon",
            "Yesterday",
            false,
            false,
        ),
        mail(
            4,
            "Inbox",
            "Community Store Updates",
            "store@sparkpc.example",
            "Creator spotlight: animated emoticons",
            "This week's featured packs, plus how to prepare your own uploads…",
            "This week in the SparkPC Mail Community Store:\n\n• Three new animated emoticon packs\n• A classic desktop theme for nostalgic afternoons\n• Creator interview: how to design a notifier that says hello\n\nBrowsing and installing creations will never require an account. Uploading your own work is handled on the SparkPC Mail website.\n\nSee you in the store!",
            "Yesterday",
            false,
            true,
        ),
        mail(
            5,
            "Inbox",
            "Nina Alvarez",
            "nina@example.com",
            "Recipe: cinnamon rolls for the office",
            "I finally wrote down grandma's recipe. Bring an appetite…",
            "I finally wrote down grandma's recipe:\n\nDough: 4 cups flour, 1 cup warm milk, 1 packet yeast, 2 eggs, 4 tbsp butter, 3 tbsp sugar, a pinch of salt.\n\nFilling: brown sugar, cinnamon, softened butter. Roll, slice, rest 40 minutes, bake at 350°F for 22 minutes.\n\nFrosting while warm. Bring an appetite on Monday!\n\nNina",
            "Mon",
            false,
            false,
        ),
        mail(
            6,
            "Drafts",
            "You (draft)",
            "devon@example.com",
            "Re: Weekend photo walk?",
            "Sounds great - see you at the north gate…",
            "Sounds great - see you at the north gate at 6:30.\n\nI'll bring the tripod.",
            "Just now",
            false,
            false,
        ),
        mail(
            7,
            "Sent",
            "You",
            "grandpa@example.com",
            "Birthday e-card for Grandpa",
            "Happy birthday! I picked the animated card with the fireworks…",
            "Happy birthday, Grandpa!\n\nI picked the animated card with the fireworks and the little dog that barks the tune. Hope it made you smile.\n\nSee you Sunday for cake.\n\nLove, Sam",
            "Sun",
            false,
            false,
        ),
        mail(
            8,
            "Junk",
            "Totally Legit Deals",
            "win@not-a-scam.example",
            "You have won a lifetime supply of pixels",
            "Congratulations! Claim your 4096 free pixels today…",
            "Congratulations, lucky winner!\n\nYou have won a lifetime supply of pixels. Reply with your bank details, your shoe size and the name of your first pet to claim.\n\nThis message was definitely not sent to everyone.",
            "Sat",
            true,
            false,
        ),
        mail(
            9,
            "Trash",
            "Desktop Digest",
            "news@desktopdigest.example",
            "Old newsletter - wallpapers of the month",
            "Ten beige wallpapers and a screensaver from 2004…",
            "Ten beige wallpapers, a bouncing screensaver and a CD-ROM offer you can't refuse.\n\n(Old newsletter kept for nostalgia.)",
            "Last week",
            false,
            false,
        ),
        mail(
            10,
            "Archive",
            "Maggie Holloway",
            "maggie@postcardpals.example",
            "Animated notifier pack ideas",
            "A sleepy cat, a popping envelope, and a robot that waves…",
            "Three notifier ideas for when the animation engine is ready:\n\n1. A sleepy cat that stretches when mail arrives.\n2. An envelope that pops open with confetti.\n3. A little robot that waves and beeps.\n\nEach one would ship as an .impack with a declarative animation definition - no scripts, just frames and timing.\n\nMaggie",
            "Last week",
            false,
            true,
        ),
    ]
}

fn to_ui(item: &MailItem) -> MailMessage {
    MailMessage {
        id: item.id as i32,
        folder: item.folder.as_str().into(),
        subject: item.subject.as_str().into(),
        sender: item.sender.as_str().into(),
        address: item.address.as_str().into(),
        preview: item.preview.as_str().into(),
        body: item.body.as_str().into(),
        date: item.date.as_str().into(),
        unread: item.unread,
        starred: item.starred,
    }
}

fn folder_model(state: &AppState) -> ModelRc<MailFolder> {
    let folders: Vec<MailFolder> = FOLDERS
        .iter()
        .map(|(name, glyph)| {
            let items = state.items.iter().filter(|m| m.folder == *name);
            let mut unread = 0;
            let mut total = 0;
            for item in items {
                total += 1;
                if item.unread {
                    unread += 1;
                }
            }
            MailFolder {
                name: (*name).into(),
                glyph: (*glyph).into(),
                unread,
                total,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(folders))
}

fn visible_ids(state: &AppState) -> Vec<usize> {
    let query = state.search.trim().to_lowercase();
    state
        .items
        .iter()
        .filter(|m| m.folder == state.folder)
        .filter(|m| {
            query.is_empty()
                || m.subject.to_lowercase().contains(&query)
                || m.sender.to_lowercase().contains(&query)
                || m.preview.to_lowercase().contains(&query)
        })
        .map(|m| m.id)
        .collect()
}

fn item_by_id(state: &AppState, id: usize) -> Option<&MailItem> {
    state.items.iter().find(|m| m.id == id)
}

/// Rebuild every UI model from the current state. This is the single place
/// where Rust state flows into Slint, which keeps the UI declarative.
fn refresh(ui: &MainWindow, state: &mut AppState) {
    state.filtered = visible_ids(state);

    let messages: Vec<MailMessage> = state
        .filtered
        .iter()
        .filter_map(|id| item_by_id(state, *id))
        .map(to_ui)
        .collect();
    let total = messages.len();
    let unread = messages.iter().filter(|m| m.unread).count();

    ui.set_messages(ModelRc::new(VecModel::from(messages)));
    ui.set_folders(folder_model(state));
    ui.set_selected_folder(state.folder.as_str().into());
    ui.set_list_subtitle(
        format!(
            "{} message{} · {} unread",
            total,
            if total == 1 { "" } else { "s" },
            unread
        )
        .into(),
    );

    let index = state
        .selected
        .and_then(|id| state.filtered.iter().position(|x| *x == id));

    match index {
        Some(index) => {
            ui.set_selected_message(index as i32);
            if let Some(item) = state.selected.and_then(|id| item_by_id(state, id)) {
                ui.set_current_message(to_ui(item));
                ui.set_has_selection(true);
            }
        }
        None => {
            state.selected = None;
            ui.set_selected_message(-1);
            ui.set_has_selection(false);
        }
    }

    ui.set_status_text(
        format!(
            "{} · {} message{} · {} unread · demo mailbox, no account connected",
            state.folder,
            total,
            if total == 1 { "" } else { "s" },
            unread
        )
        .into(),
    );
}

fn hint_for(action: &str) -> &'static str {
    match action {
        "reply" | "forward" => "Reply and Forward arrive with the composer (Phase 3).",
        "contacts" => "Contact management arrives with the account layer (Phase 2).",
        "store" => "The Community Store arrives in Phase 5.",
        "settings" => "A settings window is planned for a later phase.",
        _ => "Not available yet.",
    }
}

fn wire_events(ui: &MainWindow, state: Rc<RefCell<AppState>>) {
    let weak = ui.as_weak();

    // Folder navigation
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_folder_selected(move |folder| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            st.folder = folder.to_string();
            st.selected = None;
            st.search.clear();
            st.settings.last_folder = st.folder.clone();
            st.settings.save();
            ui.set_search_text(SharedString::new());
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
            st.selected = None;
            refresh(&ui, &mut st);
        });
    }

    // Selecting a message marks it read (like opening it in the reader).
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_message_selected(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(id) = st.filtered.get(index.max(0) as usize).copied() {
                st.selected = Some(id);
                if let Some(item) = st.items.iter_mut().find(|m| m.id == id) {
                    item.unread = false;
                }
                refresh(&ui, &mut st);
            }
        });
    }

    // Star / favourite toggle
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_star_toggled(move |index| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            if let Some(id) = st.filtered.get(index.max(0) as usize).copied() {
                if let Some(item) = st.items.iter_mut().find(|m| m.id == id) {
                    item.starred = !item.starred;
                }
                refresh(&ui, &mut st);
            }
        });
    }

    // Theme switching (persisted)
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

    // Toolbar actions
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_toolbar_action(move |action| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();
            let target = match action.as_str() {
                "delete" => Some("Trash"),
                "junk" => Some("Junk"),
                _ => None,
            };

            if let Some(target) = target {
                let Some(id) = st.selected else {
                    ui.set_status_text("Select a message first.".into());
                    return;
                };

                let in_trash = st
                    .items
                    .iter()
                    .find(|m| m.id == id)
                    .map(|m| m.folder == "Trash")
                    .unwrap_or(false);

                if action == "delete" && in_trash {
                    st.items.retain(|m| m.id != id);
                    st.selected = None;
                    refresh(&ui, &mut st);
                    ui.set_status_text("Message deleted permanently.".into());
                } else {
                    if let Some(item) = st.items.iter_mut().find(|m| m.id == id) {
                        item.folder = target.to_string();
                        item.unread = false;
                    }
                    st.selected = None;
                    refresh(&ui, &mut st);
                    ui.set_status_text(format!("Moved to {}.", target).into());
                }
                return;
            }

            ui.set_status_text(hint_for(action.as_str()).into());
        });
    }

    // Sidebar quick links share the toolbar's phase hints for now.
    {
        let weak = weak.clone();
        ui.on_quick_link(move |name| {
            let ui = weak.unwrap();
            ui.set_status_text(hint_for(name.as_str()).into());
        });
    }

    // Saving a draft from the Phase 1 composer shell.
    {
        let weak = weak.clone();
        let state = state.clone();
        ui.on_save_draft(move |to, subject, body| {
            let ui = weak.unwrap();
            let mut st = state.borrow_mut();

            let id = st.items.iter().map(|m| m.id).max().unwrap_or(0) + 1;
            let subject = if subject.trim().is_empty() {
                "(no subject)".to_string()
            } else {
                subject.to_string()
            };
            let preview: String = body
                .chars()
                .take(70)
                .collect::<String>()
                .replace(['\n', '\r'], " ");

            st.items.push(MailItem {
                id,
                folder: "Drafts".to_string(),
                subject,
                sender: "You (draft)".to_string(),
                address: to.to_string(),
                preview,
                body: body.to_string(),
                date: "Just now".to_string(),
                unread: false,
                starred: false,
            });

            st.folder = "Drafts".to_string();
            st.selected = Some(id);
            st.settings.last_folder = st.folder.clone();
            st.settings.save();
            refresh(&ui, &mut st);
        });
    }
}

pub fn run() -> Result<(), slint::PlatformError> {
    let settings = Settings::load();

    let ui = MainWindow::new()?;
    ui.global::<Theme>().set_dark(settings.dark_theme);

    ui.set_accounts(ModelRc::new(VecModel::from(vec![SharedString::from(
        "demo@sparkpc.local",
    )])));

    let folder = if FOLDERS
        .iter()
        .any(|(name, _)| *name == settings.last_folder.as_str())
    {
        settings.last_folder.clone()
    } else {
        "Inbox".to_string()
    };

    let mut state = AppState {
        items: seed_mailbox(),
        folder,
        search: String::new(),
        settings,
        filtered: Vec::new(),
        selected: None,
    };

    // Start with the first message of the folder shown in the reading pane.
    state.filtered = visible_ids(&state);
    state.selected = state.filtered.first().copied();

    let state = Rc::new(RefCell::new(state));
    refresh(&ui, &mut state.borrow_mut());
    wire_events(&ui, state);

    ui.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(folder: &str, search: &str) -> AppState {
        AppState {
            items: seed_mailbox(),
            folder: folder.to_string(),
            search: search.to_string(),
            settings: Settings::default(),
            filtered: Vec::new(),
            selected: None,
        }
    }

    #[test]
    fn folder_filtering_only_returns_messages_in_that_folder() {
        let state = test_state("Inbox", "");
        let ids = visible_ids(&state);
        assert!(!ids.is_empty());
        for id in ids {
            assert_eq!(item_by_id(&state, id).unwrap().folder, "Inbox");
        }
    }

    #[test]
    fn search_is_case_insensitive_and_scoped_to_the_folder() {
        let state = test_state("Inbox", "SNOWMAN");
        let ids = visible_ids(&state);
        assert_eq!(ids.len(), 1);
        assert!(item_by_id(&state, ids[0])
            .unwrap()
            .subject
            .to_lowercase()
            .contains("snowman"));

        // The same text matches nothing in Sent.
        let state = test_state("Sent", "snowman");
        assert!(visible_ids(&state).is_empty());
    }

    #[test]
    fn every_seeded_message_belongs_to_a_known_folder() {
        for item in seed_mailbox() {
            assert!(
                FOLDERS.iter().any(|(name, _)| *name == item.folder),
                "unknown folder {}",
                item.folder
            );
        }
    }

    #[test]
    fn seeded_ids_are_unique() {
        let items = seed_mailbox();
        let mut ids: Vec<usize> = items.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), items.len());
    }
}
