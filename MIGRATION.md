# Migrating SparkPC Mail from Slint to ETUI

Status: **in progress**. The Slint application remains the working app until
the ETUI port reaches parity. The first ETUI shell lives in
`src/bin/etui_shell.rs` (`cargo run --bin etui_shell`).

## Why

- ETUI is an in-house framework with first-class IME support (composition
  events, caret rectangles, focus management).
- The composer is a WYSIWYG canvas; ETUI lets the app own text input and
  rendering end-to-end instead of working around Slint's text input limits.
- One Rust stack for the whole product.

## Dependency

ETUI is published on crates.io (`https://crates.io/crates/etui`, repo
`https://github.com/scorpionlegend/etui`).

```toml
etui = "0.1.1"
etui-backend-winit = "0.1.1"
```

Advance the version deliberately as ETUI milestones land, then re-run the
port's build and tests.

## What stays and what moves

| Layer | Action |
| --- | --- |
| `src/accounts`, `database`, `mail`, `oauth`, `security`, `settings`, `contacts` | Keep as-is |
| `src/composer` (OpenWrite document/editor) | Keep, then add ETUI `TextInputClient` adapter |
| `src/app` (state + UI bridge) | Adapt to ETUI's widget/event model |
| `ui/*.slint`, `build.rs`, Slint dependencies | Replace, then remove |

The app keeps its engine architecture: ETUI only replaces the view layer and
the event plumbing.

## ETUI concepts used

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

1. **Shell** - ETUI window with header/body placeholders (done:
   `ETUI_shell`).
2. **Main window** - header, toolbar, sidebar, message list, reading pane,
   status bar, wired to the existing `src/app` state.
3. **Dialogs** - compose, accounts, contacts using `Stack` overlays.
4. **Composer canvas** - OpenWrite layout painted through `PaintCtx`, with
   mouse/keyboard input and IME composition.
5. **Cleanup** - delete Slint files and dependencies, update docs and CI.

## Composer IME mapping

| ETUI event | OpenWrite (Editor) call |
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
      (preedit â†’ commit, preedit â†’ cancel, commit without preedit)
- [ ] Candidate window follows the caret (`caret_rect` in window logical pixels)
- [ ] Hit testing stays correct across window resizes and scale-factor changes
      *(covered by ETUI's own tree tests as of the pinned rev; still to be
      verified in the ported app)*
- [ ] Clipboard copy/cut/paste round-trips reliably in the real window
      *(ETUI's winit harness now does strict per-round clipboard checks)*
- [ ] Real CJK IME validation (release gate; needs a machine with a CJK IME)

## Risks and notes

- ETUI is young: some widgets (combo box, checkbox, images, scroll view) may
  need to be built as part of the port.
- `caret_rect()` needs window coordinates: the composer must know its own
  position plus the scroll offset.
- IME testing is possible without a real IME by injecting `Event::Ime(...)`
  through `tree.dispatch(...)`.
- Keep the Slint app runnable until the ETUI port passes the checklist.



