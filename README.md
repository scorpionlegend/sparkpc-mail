# SparkPC Mail

A modern, expressive desktop email client inspired by IncrediMail 2, built with
**Rust** and **Slint** for Windows, macOS and Linux.

> **Status: Phase 2 (Email Engine) implemented.** Accounts, IMAP sync,
> SMTP sending, OAuth 2.0 and the SQLite mail store are in place. The rich
> composer/stationery (Phase 3), animations (Phase 4) and the Community Store
> (Phase 5) are still ahead.

## Run it

```sh
cargo run
```

Requires a Rust toolchain (stable or nightly) with the Slint build tools
fetched automatically by Cargo.

## Current capabilities

### Interface
- Resizable main window with an IncrediMail-inspired layout: header chrome,
  chunky toolbar, folder sidebar, message list and reading pane.
- Account selector, folder navigation with unread badges, search, light
  "classic" and dark themes (persisted).
- Account manager dialog, composer panel, status bar.

### Email engine (Phase 2)
- Multiple accounts stored in SQLite, with passwords and OAuth tokens kept in
  the OS credential store (Windows Credential Manager, macOS Keychain,
  Secret Service on Linux) - never in the database.
- IMAP synchronization over TLS: mailbox discovery, UIDVALIDITY handling,
  incremental fetches of new messages, flag (read/starred) refresh, and
  `BODY.PEEK[]` fetching so syncing never marks mail read.
- MIME parsing with attachments stored alongside messages.
- SMTP sending with TLS/STARTTLS, XOAUTH2 or password auth, attachments, and
  an IMAP append of the sent copy.
- OAuth 2.0 authorization-code flow with PKCE and loopback redirect for
  Gmail and Outlook (client id supplied by the user; no secrets shipped).
- Contacts address book with a management window (add/remove), stored in
  SQLite.
- Local drafts, read/unread, stars, move to Junk/Trash, permanent delete.
- Read, star and delete/move changes are pushed back to the IMAP server by a
  background worker (best effort; failures are reported, local state is kept).
- Live new-mail push via IMAP IDLE for the active account, with automatic
  resynchronization when the server reports a change.
- Received attachments listed in the reading pane with Save (native dialog)
  and Open (benign types only, via a sanitized temp copy).
- Mailbox works without any SparkPC account.

### Provider setup
- **Gmail / Outlook via OAuth:** register a desktop OAuth client with the
  provider, then paste its client id in the account dialog and click
  "Sign in with browser".
- **Gmail / Outlook via app password:** enter an app password instead; the
  app will use password authentication over IMAP/SMTP.
- **Other providers:** enter the IMAP/SMTP hosts and credentials manually.

## Not implemented yet (by phase)

| Phase | Scope | Status |
| --- | --- | --- |
| 3 | Rich-text composer, HTML rendering, stationery engine, signatures | Not started |
| 4 | Animation engine, notifiers, emoticons, sounds, themes | Not started |
| 5 | Community Store, `.impack` packages, marketplace API | Not started |
| 6 | E-cards and advanced personalization | Not started |
| 7 | Cross-platform testing, packaging, release | Not started |

Known Phase 2 gaps, deliberately deferred:
- HTML mail is stored but displayed as plain-text fallback until Phase 3.
- The composer is plain text (rich text is Phase 3).

## Project layout

```
sparkpc-mail/
├── Cargo.toml
├── build.rs              # compiles the Slint UI at build time
├── src/
│   ├── main.rs
│   ├── app/              # UI bridge, state, callbacks, worker threads
│   ├── accounts/         # account model, provider presets, server config
│   ├── contacts/         # address book model
│   ├── database/         # SQLite store (accounts, folders, messages, ...)
│   ├── mail/             # IMAP sync, MIME parsing, SMTP sending
│   ├── oauth/            # OAuth 2.0 PKCE loopback flow, token refresh
│   ├── security/         # OS credential-store secret handling
│   └── settings/         # persisted settings and data directory
├── ui/
│   ├── main.slint
│   ├── types.slint
│   ├── themes/theme.slint
│   └── components/       # header, toolbar, sidebar, list, reader, dialogs
└── assets/               # original media assets (empty until Phase 3–4)
```

## Tests

```sh
cargo test
```

Covers the SQLite store (accounts, folders, messages, attachments, contacts,
sync state, search, cascades), MIME parsing, message building, PKCE vectors,
folder mapping, attachment safety and app helpers. IMAP synchronization is
also tested end-to-end against a scripted local IMAP server on loopback
(`src/mail/sync_tests.rs`), including UIDVALIDITY resets and incremental
fetches. Live provider flows (real Gmail/Outlook servers, OAuth consent) still
need credentials and are exercised manually; broader platform testing is
Phase 7.

## License

MIT. SparkPC Mail is an original project and is not affiliated with
IncrediMail or its owners; no IncrediMail assets or code are used.
