# SparkPC Mail

A modern, expressive desktop email client inspired by IncrediMail 2, built with
**Rust** and **Slint** for Windows, macOS and Linux.

> **Status: Phase 1 (Foundation) complete.** The application shell is real and
> interactive, but it is not yet an email client: there is no IMAP/SMTP,
> account login or OAuth. See the phase status below.

## Run it

```sh
cargo run
```

Requires a Rust toolchain (stable or nightly) with the Slint build tools
fetched automatically by Cargo.

## Current capabilities (Phase 1)

- Resizable main window with an IncrediMail-inspired layout: header chrome,
  chunky toolbar, folder sidebar, message list and reading pane.
- Folder navigation (Inbox, Drafts, Sent, Junk, Trash, Archive) with unread
  badges.
- Message list with unread/starred styling, selection and alternated rows.
- Reading pane with message header and body.
- Search across the current folder (case-insensitive).
- Read/unread tracking, star toggles, move to Junk/Trash, permanent delete
  from Trash.
- Local drafts: the composer shell saves drafts into the Drafts folder.
- Light "classic" theme and a dark theme, toggled live and persisted.
- Settings stored as JSON in the platform data directory
  (`%APPDATA%\SparkPC\Mail` on Windows).
- High-DPI aware by virtue of Slint's windowing backend.

The mailbox shown at startup is **demo data held in memory**. It is not
connected to any account.

## Not implemented yet (by phase)

| Phase | Scope | Status |
| --- | --- | --- |
| 2 | Accounts, IMAP, SMTP, OAuth 2.0, SQLite store, contacts | Not started |
| 3 | Rich-text composer, HTML rendering, stationery engine | Not started |
| 4 | Animation engine, notifiers, emoticons, sounds, themes | Not started |
| 5 | Community Store, `.impack` packages, marketplace API | Not started |
| 6 | E-cards and advanced personalization | Not started |
| 7 | Cross-platform testing, packaging, release | Not started |

## Project layout

```
sparkpc-mail/
├── Cargo.toml
├── build.rs              # compiles the Slint UI at build time
├── src/
│   ├── main.rs
│   ├── app/              # UI bridge + in-memory mailbox state
│   └── settings/         # persisted settings and data directory
├── ui/
│   ├── main.slint
│   ├── types.slint
│   ├── themes/theme.slint
│   └── components/       # header, toolbar, sidebar, list, reader, composer
└── assets/               # original media assets (empty in Phase 1)
```

## Tests

```sh
cargo test
```

Covers folder filtering, search scoping, seeded data integrity and id
uniqueness. UI behaviour was verified by launching the app; automated UI
tests are part of Phase 7.

## License

MIT. SparkPC Mail is an original project and is not affiliated with
IncrediMail or its owners; no IncrediMail assets or code are used.
