//! ETUI main-window port of SparkPC Mail.
//!
//! This is the migration landing zone: the Slint application stays live
//! until this port reaches parity, then the Slint layer is removed. The
//! layout mirrors the Slint main window (header, toolbar, sidebar, message
//! list, reading pane, status bar) and is wired to a read-only snapshot of
//! the real local mail store. See MIGRATION.md.
//!
//! Run with: cargo run --bin etui_shell

use etui::platform::{Platform, PlatformApp, PlatformCtx, PlatformError, WindowOptions};
use etui::prelude::*;
use etui_backend_winit::WinitPlatform;
use sparkpc_mail::ui_state::{self, MainViewState};

const NAVY: Color = Color::rgb(43, 58, 103);
const PARCHMENT: Color = Color::rgb(232, 225, 209);
const SIDEBAR: Color = Color::rgb(226, 218, 199);
const LIST_BG: Color = Color::rgb(251, 248, 240);
const PANEL: Color = Color::rgb(246, 241, 229);
const INK: Color = Color::rgb(45, 40, 32);
const MUTED: Color = Color::rgb(111, 103, 88);
const ACCENT: Color = Color::rgb(143, 86, 42);

fn label(text: &str, size: f32, color: Color) -> WidgetNode {
    WidgetNode::new(Label::new(text).with_style(TextStyle::new(size).with_color(color)))
}

fn folder_row(folder: &ui_state::FolderRow, selected: bool) -> WidgetNode {
    let bg = if selected { Color::rgb(236, 228, 208) } else { SIDEBAR };
    let name = if folder.unread > 0 {
        format!("{} ({})", folder.name, folder.unread)
    } else {
        folder.name.clone()
    };
    let detail = if folder.total > 0 {
        format!("{} messages", folder.total)
    } else {
        String::new()
    };
    WidgetNode::new(Panel::new().background(bg).padding(Edges::all(6.0))).child(
        WidgetNode::new(Column::new(2.0))
            .child(label(&name, 13.0, INK))
            .child(label(&detail, 10.0, MUTED)),
    )
}

fn message_row(message: &ui_state::MessageRow, selected: bool) -> WidgetNode {
    let bg = if selected { Color::rgb(243, 234, 214) } else { LIST_BG };
    let sender = if message.unread {
        format!("● {}", message.sender)
    } else {
        message.sender.clone()
    };
    WidgetNode::new(Panel::new().background(bg).padding(Edges::all(8.0))).child(
        WidgetNode::new(Column::new(2.0))
            .child(label(&sender, 12.0, if message.unread { ACCENT } else { INK }))
            .child(label(&message.subject, 13.0, INK))
            .child(label(&message.preview, 11.0, MUTED))
            .child(label(&message.date, 10.0, MUTED)),
    )
}

fn build_main_window(state: &MainViewState) -> WidgetNode {
    let header = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(10.0))).child(
        WidgetNode::new(Row::new(12.0))
            .child(label("SparkPC Mail", 18.0, Color::rgb(246, 241, 228)))
            .child(label("ETUI port · read-only snapshot", 11.0, Color::rgb(214, 205, 184)))
            .child(WidgetNode::new(TextInput::new().placeholder("Search mail..."))),
    );

    let mut folders = WidgetNode::new(Column::new(4.0)).child(label("FOLDERS", 10.0, MUTED));
    for folder in &state.folders {
        folders = folders.child(folder_row(folder, folder.name == state.selected_folder));
    }
    let sidebar = WidgetNode::new(Panel::new().background(SIDEBAR).padding(Edges::all(10.0)))
        .child(folders);

    let mut list = WidgetNode::new(Column::new(4.0))
        .child(label(&state.selected_folder.to_uppercase(), 12.0, MUTED))
        .child(label(&state.list_subtitle, 10.0, MUTED));
    if state.messages.is_empty() {
        list = list.child(label("No messages in this folder.", 12.0, MUTED));
    } else {
        for message in state.messages.iter().take(25) {
            list = list.child(message_row(message, Some(message.id) == state.selected_message));
        }
    }
    let message_list =
        WidgetNode::new(Panel::new().background(LIST_BG).padding(Edges::all(8.0))).child(list);

    let reading = if let Some(message) = &state.message {
        let mut col = WidgetNode::new(Column::new(6.0))
            .child(label(&message.subject, 16.0, INK))
            .child(label(
                &format!("{} · {}", message.sender, message.sender_address),
                11.0,
                MUTED,
            ))
            .child(label(&message.date, 10.0, MUTED));
        let body = if message.body.trim().is_empty() {
            "(No message body)".to_owned()
        } else {
            // Keep the read-only port simple: show the start of the body.
            message.body.chars().take(4000).collect::<String>()
        };
        col = col.child(label(&body, 13.0, INK));
        if !message.attachments.is_empty() {
            col = col.child(label("ATTACHMENTS", 10.0, MUTED));
            for attachment in &message.attachments {
                col = col.child(label(
                    &format!("{} ({}, {})", attachment.name, attachment.size, attachment.mime),
                    11.0,
                    MUTED,
                ));
            }
        }
        col
    } else {
        WidgetNode::new(Column::new(6.0))
            .child(label("No message selected", 16.0, INK))
            .child(label("Select a message to read it.", 12.0, MUTED))
    };
    let reading_pane =
        WidgetNode::new(Panel::new().background(PANEL).padding(Edges::all(12.0))).child(reading);

    let body = WidgetNode::new(Row::new(0.0)).child(sidebar).child(
        WidgetNode::new(Column::new(0.0))
            .child(message_list)
            .child(reading_pane),
    );

    let account = state
        .accounts
        .get(state.selected_account)
        .map(|a| a.label.as_str())
        .unwrap_or("No account");
    let status_text = format!("{} · {}", account, state.status);
    let status = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(5.0)))
        .child(label(&status_text, 11.0, Color::rgb(233, 226, 208)));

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
}

impl SparkShell {
    fn new(state: MainViewState) -> Self {
        Self {
            window: None,
            ui: Ui::new(build_main_window(&state)),
            text: SimpleTextSystem::default(),
            viewport: Size::new(1280.0, 760.0),
            needs_layout: true,
        }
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

        if outcome.redraw {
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
    let state = sparkpc_mail::app::load_snapshot().unwrap_or_else(|err| {
        let mut fallback = MainViewState::default();
        fallback.status = format!("Could not load local mail store: {err:#}");
        fallback
    });

    let mut platform = WinitPlatform::new();
    let mut shell = SparkShell::new(state);
    platform.run(&mut shell)?;
    Ok(())
}
