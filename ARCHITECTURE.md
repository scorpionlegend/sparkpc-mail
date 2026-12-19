# Architecture notes

Decisions made while building Phases 1-2. Later phases extend them rather
than replace them.

## Stack

- **Rust** for all application logic.
- **Slint** for the UI, compiled from `.slint` files by `build.rs`
  (`slint-build`) and included in Rust with `slint::include_modules!()`.
- **SQLite** (`rusqlite`, bundled) for the local mail store.
- **serde / serde_json** for settings and credential payloads.
- Protocol crates: `imap` (TLS), `lettre` (SMTP), `mail-parser` (MIME).
- `keyring` for OS credential storage, `ureq` + `sha2` + `base64` for OAuth,
  `rfd` for native file dialogs.

No other languages or frameworks are introduced.

## Layering

```
ui/          Slint presentation: no business logic, no I/O
   ↑ properties / callbacks
src/app/     Rust state + bridge (single place where state flows into UI)
src/mail/    IMAP sync, MIME parse, SMTP send
src/accounts/src/oauth/src/security/src/database/src/contacts/src/settings
             focused subsystems, no UI knowledge
```

The UI never talks to the network or filesystem directly. `src/app` owns the
state and re-renders models through `refresh()`.

## Threading model

- The UI thread owns a `Database` connection inside `Rc<RefCell<AppState>>`.
- Sync/send/OAuth work runs on `std::thread` workers with plain, owned data
  (account clones, paths) and their **own** SQLite connections (WAL mode).
- Workers report back through `slint::invoke_from_event_loop`, which invokes
  internal Slint callbacks (`sync-finished`, `send-finished`,
  `oauth-finished`). The UI-thread handlers then reload the store.
- No `Rc`/`RefCell`/Slint model ever crosses a thread boundary.

## Local store

SQLite schema (versioned with `PRAGMA user_version`):
`accounts`, `folders`, `messages`, `attachments`, `contacts`, `sync_state`.

- Messages are cached per folder with a `UNIQUE(folder_id, uid)` key, so
  re-syncing is idempotent.
- `sync_state` stores UIDVALIDITY and the last seen UID per folder; a
  UIDVALIDITY change wipes and re-syncs that folder.
- Deleting an account cascades to its folders, messages and attachments.
- `VACUUM INTO` produces a consistent backup (taken once into
  `<data dir>/backups/` at startup).

## Secrets

Passwords, OAuth access/refresh tokens and expiry are stored as a JSON payload
in the OS credential store under service `sparkpc-mail` and the account email
as the key. The database only holds non-secret account configuration. OAuth
access tokens are refreshed automatically before use when they are close to
expiry.

## OAuth 2.0

Authorization code flow + PKCE (RFC 7636) with a loopback redirect
(RFC 8252), which is the recommended flow for desktop apps:

1. Generate a verifier/challenge pair and a random state.
2. Open the provider's consent page in the default browser.
3. Receive the code on a one-shot local HTTP listener.
4. Validate state, exchange code + verifier for tokens.

Desktop clients are public clients, so no client secret is shipped. Users
supply their own OAuth client id per account. Endpoints and scopes for Gmail
and Outlook are documented provider values in `src/accounts` /
`src/oauth`.

## Sync strategy

Per folder: SELECT, compare UIDVALIDITY, search UIDs, fetch only UIDs newer
than the stored one (capped to the newest 200 on first sync), parse and insert,
then refresh flags for stored UIDs in batches. `BODY.PEEK[]` is used so the
server's read state is untouched. A sync failure in one folder does not abort
the rest; failures are reported in the status bar.

## Theming and UI

`ui/themes/theme.slint` exports a `Theme` global with every colour and geometry
token. Components reference tokens only, so a future `.impack` theme can swap
the palette. Light is the default "classic" palette; dark is a persisted
toggle.

## Scope boundaries

- Phase 2 does not push local flag changes back to the server, has no IMAP
  IDLE push, and the contact window is still pending.
- Rich text, stationery and HTML rendering are Phase 3; animations Phase 4;
  marketplace Phase 5. Unimplemented toolbar actions report an honest phase
  hint instead of pretending to work.
- The marketplace backend is never part of the desktop app; Phase 5 will add
  a configurable HTTPS API client only.
