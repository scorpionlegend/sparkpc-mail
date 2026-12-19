# Architecture notes

These are the decisions made while building Phase 1. Later phases extend them
rather than replace them.

## Stack

- **Rust** for all application logic.
- **Slint** for the UI, compiled from `.slint` files by `build.rs`
  (`slint-build`) and included in Rust with `slint::include_modules!()`.
- **serde / serde_json** for the settings file. SQLite joins in Phase 2.

No other languages or frameworks are introduced.

## Layering

```
ui/          Slint presentation: no business logic
   ↑ properties / callbacks
src/app/     Rust state + bridge (single place where state flows into UI)
src/settings/ platform data dirs and persisted settings
```

The UI never talks to the network or filesystem directly. It exposes
properties (`messages`, `folders`, `current-message`, …) and callbacks
(`message-selected`, `folder-selected`, `save-draft`, …); `src/app` owns the
state and re-renders models through one `refresh()` function.

## State flow

- The mailbox is an in-memory `Vec<MailItem>` in Phase 1.
- `refresh()` rebuilds the Slint models (`VecModel` wrapped in `ModelRc`) from
  the current folder + search filter.
- Selection is tracked by message id, not list index, so filtering and
  re-sorting cannot select the wrong message.
- The reading pane receives the selected message as a property; no indexing
  into Slint arrays from Slint itself.

## Theming

`ui/themes/theme.slint` exports a `Theme` global with every colour, brush and
geometry token. Components only reference tokens, never raw colours, so a
future `.impack` theme can replace the palette without touching component
code. Light is the default "classic" palette; dark is a live toggle persisted
in settings.

## Persistence

Phase 1 stores `settings.json` under the platform data directory
(`%APPDATA%\SparkPC\Mail` on Windows, Application Support on macOS,
`$XDG_CONFIG_HOME/sparkpc-mail` on Linux). Account secrets will go to the OS
credential store in Phase 2; mail content will go to SQLite.

## Phase 1 scope boundaries

- The demo mailbox is deliberately in-memory and clearly labelled as such in
  the status bar.
- The composer is a shell that creates local drafts only; sending is Phase 2
  and rich text/stationery is Phase 3.
- Toolbar actions that are not implemented report an honest phase hint
  instead of pretending to work.
- The marketplace is not part of this process; the desktop app will only
  speak to a configurable HTTPS API in Phase 5.
