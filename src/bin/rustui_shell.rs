//! RustUI main-window port of SparkPC Mail.
//!
//! This is the migration landing zone: the Slint application stays live
//! until this port reaches parity, then the Slint layer is removed. The
//! layout mirrors the Slint main window (header, toolbar, sidebar, message
//! list, reading pane, status bar) and will be wired to the existing
//! `src/app` state in the next steps. See MIGRATION.md.
//!
//! Run with: cargo run --bin rustui_shell

use rustui::platform::{Platform, PlatformApp, PlatformCtx, PlatformError, WindowOptions};
use rustui::prelude::*;
use rustui_backend_winit::WinitPlatform;

const NAVY: Color = Color::rgb(43, 58, 103);
const PARCHMENT: Color = Color::rgb(232, 225, 209);
const SIDEBAR: Color = Color::rgb(226, 218, 199);
const LIST_BG: Color = Color::rgb(251, 248, 240);
const PANEL: Color = Color::rgb(246, 241, 229);
const INK: Color = Color::rgb(45, 40, 32);
const MUTED: Color = Color::rgb(111, 103, 88);

fn label(text: &str, size: f32, color: Color) -> WidgetNode {
    WidgetNode::new(Label::new(text).with_style(TextStyle::new(size).with_color(color)))
}

fn folder_row(name: &str, count: &str) -> WidgetNode {
    WidgetNode::new(Column::new(2.0))
        .child(label(name, 13.0, INK))
        .child(label(count, 10.0, MUTED))
}

fn message_row(sender: &str, subject: &str, time: &str) -> WidgetNode {
    WidgetNode::new(Panel::new().background(LIST_BG).padding(Edges::all(8.0))).child(
        WidgetNode::new(Column::new(2.0))
            .child(label(sender, 12.0, INK))
            .child(label(subject, 13.0, INK))
            .child(label(time, 10.0, MUTED)),
    )
}

fn build_main_window() -> WidgetNode {
    let header = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(10.0))).child(
        WidgetNode::new(Row::new(12.0))
            .child(label("SparkPC Mail", 18.0, Color::rgb(246, 241, 228)))
            .child(WidgetNode::new(TextInput::new().placeholder("Search mail...")))
            .child(WidgetNode::new(Button::new("Compose"))),
    );

    let sidebar = WidgetNode::new(Panel::new().background(SIDEBAR).padding(Edges::all(10.0)))
        .child(
            WidgetNode::new(Column::new(8.0))
                .child(label("FOLDERS", 10.0, MUTED))
                .child(folder_row("Inbox", "5 messages · 2 unread"))
                .child(folder_row("Drafts", "1 message"))
                .child(folder_row("Sent", ""))
                .child(folder_row("Junk", ""))
                .child(folder_row("Trash", ""))
                .child(label("EXPLORE", 10.0, MUTED))
                .child(folder_row("Contacts", ""))
                .child(folder_row("Community Store", ""))
                .child(folder_row("Settings", "")),
        );

    let message_list = WidgetNode::new(Panel::new().background(LIST_BG).padding(Edges::all(8.0)))
        .child(
            WidgetNode::new(Column::new(4.0))
                .child(label("INBOX", 12.0, MUTED))
                .child(message_row("SparkPC Mail Team", "Welcome to SparkPC Mail", "9:42 AM"))
                .child(message_row("Maggie Holloway", "Dancing snowman stationery", "8:15 AM"))
                .child(message_row("Devon Park", "Weekend photo walk?", "Yesterday")),
        );

    let reading_pane = WidgetNode::new(Panel::new().background(PANEL).padding(Edges::all(12.0)))
        .child(
            WidgetNode::new(Column::new(6.0))
                .child(label("Welcome to SparkPC Mail", 16.0, INK))
                .child(label("SparkPC Mail Team · hello@sparkpc.example", 11.0, MUTED))
                .child(label(
                    "This is the RustUI port of the main window. The layout, theme and \
                     widget tree are being migrated from Slint; the mail engine and \
                     composer follow.",
                    13.0,
                    INK,
                )),
        );

    let body = WidgetNode::new(Row::new(0.0))
        .child(sidebar)
        .child(
            WidgetNode::new(Column::new(0.0))
                .child(message_list)
                .child(reading_pane),
        );

    let status = WidgetNode::new(Panel::new().background(NAVY).padding(Edges::all(5.0))).child(
        label("No account connected · RustUI migration scaffold", 11.0, Color::rgb(233, 226, 208)),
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
}

impl SparkShell {
    fn new() -> Self {
        Self {
            window: None,
            ui: Ui::new(build_main_window()),
            text: SimpleTextSystem::default(),
            viewport: Size::new(1100.0, 720.0),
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
                title: "SparkPC Mail (RustUI port)".to_owned(),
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
    let mut platform = WinitPlatform::new();
    let mut shell = SparkShell::new();
    platform.run(&mut shell)?;
    Ok(())
}
