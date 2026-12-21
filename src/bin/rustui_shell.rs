//! First RustUI shell for SparkPC Mail.
//!
//! This is the landing zone for the Slint -> RustUI migration: it boots the
//! RustUI winit platform with a minimal mail-client layout so the port can
//! grow widget by widget while the Slint app keeps working. See MIGRATION.md.
//!
//! Run with: cargo run --bin rustui_shell

use rustui::platform::{Platform, PlatformApp, PlatformCtx, PlatformError, WindowOptions};
use rustui::prelude::*;
use rustui_backend_winit::WinitPlatform;

struct SparkShell {
    window: Option<WindowId>,
    ui: Ui,
    text: SimpleTextSystem,
    viewport: Size,
    needs_layout: bool,
}

impl SparkShell {
    fn new() -> Self {
        let root = WidgetNode::new(
            Panel::new()
                .background(Color::rgb(232, 225, 209))
                .padding(Edges::all(0.0)),
        )
        .child(
            WidgetNode::new(Column::new(0.0))
                // Header chrome
                .child(WidgetNode::new(
                    Panel::new()
                        .background(Color::rgb(43, 58, 103))
                        .padding(Edges::all(12.0)),
                ))
                // Body
                .child(
                    WidgetNode::new(
                        Panel::new()
                            .background(Color::rgb(246, 241, 229))
                            .padding(Edges::all(16.0)),
                    )
                    .child(
                        WidgetNode::new(Column::new(10.0))
                            .child(WidgetNode::new(
                                Label::new("SparkPC Mail - RustUI port")
                                    .with_style(TextStyle::new(20.0).with_weight(700)),
                            ))
                            .child(WidgetNode::new(
                                Label::new(
                                    "The Slint app keeps running until this port reaches parity.",
                                )
                                .with_style(TextStyle::new(13.0)),
                            ))
                            .child(WidgetNode::new(
                                TextInput::new().placeholder("Composer (IME-ready text input)"),
                            )),
                    ),
                ),
        );

        Self {
            window: None,
            ui: Ui::new(root),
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
                title: "SparkPC Mail (RustUI)".to_owned(),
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
