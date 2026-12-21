# Migrating SparkPC Mail from Slint to RustUI

Status: **in progress**. The Slint application remains the working app until
the RustUI port reaches parity. The first RustUI shell lives in
`src/bin/rustui_shell.rs` (`cargo run --bin rustui_shell`).

## Why

- RustUI is an in-house framework with first-class IME support (composition
  events, caret rectangles, focus management).
- The composer is a WYSIWYG canvas; RustUI lets the app own text input and
  rendering end-to-end instead of working around Slint's text input limits.
- One Rust stack for the whole product.

## Dependency

RustUI is currently consumed from its git repository, pinned to a tested
revision:

```toml
rustui = { git = "https://github.com/scorpionlegend/rustui.git", rev = "523bb9a0f5bde1af85071b6958513d910b6b28d9" }
rustui-backend-winit = { git = "https://github.com/scorpionlegend/rustui.git", rev = "523bb9a0f5bde1af85071b6958513d910b6b28d9" }
```

Advance the pin deliberately when a RustUI milestone is tagged, then re-run
the port's build and tests. When RustUI is published on crates.io, switch to
versioned requirements (`rustui = "0.1"`, ...) and remove the git source.

## What stays and what moves

| Layer | Action |
| --- | --- |
| `src/accounts`, `database`, `mail`, `oauth`, `security`, `settings`, `contacts` | Keep as-is |
| `src/composer` (OpenWrite document/editor) | Keep, then add RustUI `TextInputClient` adapter |
| `src/app` (state + UI bridge) | Adapt to RustUI's widget/event model |
| `ui/*.slint`, `build.rs`, Slint dependencies | Replace, then remove |

The app keeps its engine architecture: RustUI only replaces the view layer and
the event plumbing.

## RustUI concepts used

- `WidgetNode` tree, `Ui` (layout + paint + dispatch), `Widget` trait with
  `measure`, `layout`, `paint`, `event`, `focusable`, `text_input`,
  `focus_changed`.
- Containers: `Column`, `Row`, `Stack`, `Panel`; widgets: `Label`,
  `Button`, `TextInput`.
- Platform: `WinitPlatform` + `PlatformApp` (`resumed`, `event`, `redraw`,
  `ime_context`).
- IME contract: `TextInputClient::{ime_context, ime_event, caret_rect,
  key_event, text_event, focus_changed}`; `ImeEvent::{Enabled, Preedit { text,
  cursor }, Commit, Cancel, Disabled}` with byte-offset cursors; `caret_rect`
  in window logical pixels.

## Port order

1. **Shell** - RustUI window with header/body placeholders (done:
   `rustui_shell`).
2. **Main window** - header, toolbar, sidebar, message list, reading pane,
   status bar, wired to the existing `src/app` state.
3. **Dialogs** - compose, accounts, contacts using `Stack` overlays.
4. **Composer canvas** - OpenWrite layout painted through `PaintCtx`, with
   mouse/keyboard input and IME composition.
5. **Cleanup** - delete Slint files and dependencies, update docs and CI.

## Composer IME mapping

| RustUI event | OpenWrite (Editor) call |
| --- | --- |
| `Enabled` | `start_composition(selection)` |
| `Preedit { text, cursor }` | `set_composition_text(text, cursor)` |
| `Commit(text)` | `commit_composition()` |
| `Cancel` / `Disabled` / focus lost | `cancel_composition()` |

The composer must first be refactored to own OpenWrite's `Editor` type, which
bundles document, selection and history and exposes composition.

## Parity checklist

- [ ] Main window layout and theme
- [ ] Folder navigation + unread badges
- [ ] Message list + reading pane
- [ ] Search
- [ ] Accounts dialog, sync, IDLE status
- [ ] Compose: send, drafts, attachments
- [ ] Contacts window
- [ ] Composer: typing, selection, formatting, undo/redo, clipboard
- [ ] Composer: IME preedit/commit/cancel
- [ ] Attachments save/open
- [ ] Slint removed; `cargo test` green

## Acceptance gates

- [ ] Composer IME adapter covered by synthetic `Event::Ime` tests
      (preedit → commit, preedit → cancel, commit without preedit)
- [ ] Candidate window follows the caret (`caret_rect` in window logical pixels)
- [ ] Hit testing stays correct across window resizes and scale-factor changes
      *(covered by RustUI's own tree tests as of the pinned rev; still to be
      verified in the ported app)*
- [ ] Clipboard copy/cut/paste round-trips reliably in the real window
      *(RustUI's winit harness now does strict per-round clipboard checks)*
- [ ] Real CJK IME validation (release gate; needs a machine with a CJK IME)

## Risks and notes

- RustUI is young: some widgets (combo box, checkbox, images, scroll view) may
  need to be built as part of the port.
- `caret_rect()` needs window coordinates: the composer must know its own
  position plus the scroll offset.
- IME testing is possible without a real IME by injecting `Event::Ime(...)`
  through `tree.dispatch(...)`.
- Keep the Slint app runnable until the RustUI port passes the checklist.
