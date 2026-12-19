//! SQLite mail store.
//!
//! Holds accounts, folders, cached messages, attachments, contacts and sync
//! state. One connection is used per thread: the UI thread keeps one, and
//! every sync worker opens its own from the same file path (WAL mode).

use crate::accounts::{Account, AuthKind, Provider, Security, ServerConfig};
use crate::settings;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

const SCHEMA_VERSION: i32 = 1;

#[derive(Clone, Debug)]
pub struct StoredFolder {
    pub id: i64,
    pub account_id: i64,
    pub name: String,
    pub remote_name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct MessageSummary {
    pub id: i64,
    pub subject: String,
    pub sender: String,
    pub sender_address: String,
    pub preview: String,
    pub date: String,
    pub seen: bool,
    pub flagged: bool,
    #[allow(dead_code)] // surfaced in the reading pane in Phase 3
    pub has_attachments: bool,
}

#[derive(Clone, Debug, Default)]
pub struct StoredMessage {
    pub id: i64,
    pub folder_id: i64,
    pub uid: Option<u32>,
    pub subject: String,
    pub sender: String,
    pub sender_address: String,
    pub recipients: String,
    pub cc: String,
    pub date: String,
    pub body_text: String,
    pub body_html: String,
    pub seen: bool,
    pub flagged: bool,
    pub size: i64,
    pub attachments: Vec<StoredAttachment>,
}

#[derive(Clone, Debug, Default)]
pub struct StoredAttachment {
    pub filename: String,
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub id: i64,
    pub name: String,
    pub address: String,
    #[allow(dead_code)] // editable in the contacts window in a later phase
    pub notes: String,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn default_path() -> PathBuf {
        settings::data_dir().join("mail.db")
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&Self::default_path())
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let version: i32 =
            self.conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version >= SCHEMA_VERSION {
            return Ok(());
        }
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS accounts (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                email           TEXT NOT NULL UNIQUE,
                display_name    TEXT NOT NULL DEFAULT '',
                provider        TEXT NOT NULL,
                auth_kind       TEXT NOT NULL,
                imap_host       TEXT NOT NULL,
                imap_port       INTEGER NOT NULL,
                imap_security   TEXT NOT NULL,
                smtp_host       TEXT NOT NULL,
                smtp_port       INTEGER NOT NULL,
                smtp_security   TEXT NOT NULL,
                username        TEXT NOT NULL,
                oauth_client_id TEXT,
                created_at      TEXT NOT NULL DEFAULT (datetime('now'))
            );

            CREATE TABLE IF NOT EXISTS folders (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                name        TEXT NOT NULL,
                remote_name TEXT NOT NULL,
                kind        TEXT NOT NULL DEFAULT 'custom',
                UNIQUE(account_id, remote_name)
            );

            CREATE TABLE IF NOT EXISTS messages (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                folder_id       INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                uid             INTEGER,
                subject         TEXT NOT NULL DEFAULT '',
                sender          TEXT NOT NULL DEFAULT '',
                sender_address  TEXT NOT NULL DEFAULT '',
                recipients      TEXT NOT NULL DEFAULT '',
                cc              TEXT NOT NULL DEFAULT '',
                date            TEXT NOT NULL DEFAULT '',
                body_text       TEXT NOT NULL DEFAULT '',
                body_html       TEXT NOT NULL DEFAULT '',
                seen            INTEGER NOT NULL DEFAULT 0,
                flagged         INTEGER NOT NULL DEFAULT 0,
                has_attachments INTEGER NOT NULL DEFAULT 0,
                size            INTEGER NOT NULL DEFAULT 0,
                UNIQUE(folder_id, uid)
            );
            CREATE INDEX IF NOT EXISTS idx_messages_folder ON messages(folder_id, id);
            CREATE INDEX IF NOT EXISTS idx_messages_subject ON messages(subject);

            CREATE TABLE IF NOT EXISTS attachments (
                id         INTEGER PRIMARY KEY AUTOINCREMENT,
                message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                filename   TEXT NOT NULL,
                mime       TEXT NOT NULL,
                data       BLOB NOT NULL
            );

            CREATE TABLE IF NOT EXISTS contacts (
                id      INTEGER PRIMARY KEY AUTOINCREMENT,
                name    TEXT NOT NULL DEFAULT '',
                address TEXT NOT NULL UNIQUE,
                notes   TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS sync_state (
                folder_id   INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
                uidvalidity INTEGER,
                last_uid    INTEGER
            );

            PRAGMA user_version = 1;
            "#,
        )?;
        Ok(())
    }

    #[allow(dead_code)] // used by tooling/tests that reopen the store path
    pub fn path(&self) -> Option<PathBuf> {
        self.conn.path().map(PathBuf::from)
    }

    /// Consistent online backup using SQLite's `VACUUM INTO`.
    pub fn backup_to(&self, destination: &Path) -> Result<()> {
        if destination.exists() {
            std::fs::remove_file(destination)?;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        self.conn
            .execute("VACUUM INTO ?1", params![destination.to_string_lossy()])?;
        Ok(())
    }

    // ---- Accounts ----------------------------------------------------

    pub fn save_account(&self, account: &Account) -> Result<i64> {
        if account.id == 0 {
            self.conn.execute(
                "INSERT INTO accounts (email, display_name, provider, auth_kind,
                    imap_host, imap_port, imap_security, smtp_host, smtp_port,
                    smtp_security, username, oauth_client_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    account.email,
                    account.display_name,
                    account.provider.as_str(),
                    account.auth.as_str(),
                    account.imap.host,
                    account.imap.port,
                    account.imap.security.as_str(),
                    account.smtp.host,
                    account.smtp.port,
                    account.smtp.security.as_str(),
                    account.username,
                    account.oauth_client_id,
                ],
            )?;
            Ok(self.conn.last_insert_rowid())
        } else {
            self.conn.execute(
                "UPDATE accounts SET email = ?1, display_name = ?2, provider = ?3,
                    auth_kind = ?4, imap_host = ?5, imap_port = ?6, imap_security = ?7,
                    smtp_host = ?8, smtp_port = ?9, smtp_security = ?10,
                    username = ?11, oauth_client_id = ?12
                 WHERE id = ?13",
                params![
                    account.email,
                    account.display_name,
                    account.provider.as_str(),
                    account.auth.as_str(),
                    account.imap.host,
                    account.imap.port,
                    account.imap.security.as_str(),
                    account.smtp.host,
                    account.smtp.port,
                    account.smtp.security.as_str(),
                    account.username,
                    account.oauth_client_id,
                    account.id,
                ],
            )?;
            Ok(account.id)
        }
    }

    pub fn delete_account(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, email, display_name, provider, auth_kind, imap_host,
                    imap_port, imap_security, smtp_host, smtp_port, smtp_security,
                    username, oauth_client_id
             FROM accounts ORDER BY id",
        )?;
        let rows = stmt.query_map([], account_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn account(&self, id: i64) -> Result<Option<Account>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, email, display_name, provider, auth_kind, imap_host,
                    imap_port, imap_security, smtp_host, smtp_port, smtp_security,
                    username, oauth_client_id
             FROM accounts WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![id], account_from_row).optional()?)
    }

    // ---- Folders -----------------------------------------------------

    pub fn upsert_folder(
        &self,
        account_id: i64,
        remote_name: &str,
        name: &str,
        kind: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO folders (account_id, name, remote_name, kind)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(account_id, remote_name) DO UPDATE SET
                 name = excluded.name, kind = excluded.kind",
            params![account_id, name, remote_name, kind],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM folders WHERE account_id = ?1 AND remote_name = ?2",
            params![account_id, remote_name],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn folders(&self, account_id: i64) -> Result<Vec<StoredFolder>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, account_id, name, remote_name, kind FROM folders
             WHERE account_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![account_id], |row| {
            Ok(StoredFolder {
                id: row.get(0)?,
                account_id: row.get(1)?,
                name: row.get(2)?,
                remote_name: row.get(3)?,
                kind: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn folder_by_kind(&self, account_id: i64, kind: &str) -> Result<Option<StoredFolder>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, account_id, name, remote_name, kind FROM folders
             WHERE account_id = ?1 AND kind = ?2 LIMIT 1",
        )?;
        Ok(stmt
            .query_row(params![account_id, kind], folder_from_row)
            .optional()?)
    }

    pub fn folder_counts(&self, folder_id: i64) -> Result<(u32, u32)> {
        let (total, unread): (u32, u32) = self.conn.query_row(
            "SELECT count(*), coalesce(sum(CASE WHEN seen = 0 THEN 1 ELSE 0 END), 0)
             FROM messages WHERE folder_id = ?1",
            params![folder_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((total, unread))
    }

    // ---- Messages ----------------------------------------------------

    pub fn insert_message(&self, folder_id: i64, message: &StoredMessage) -> Result<bool> {
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO messages (folder_id, uid, subject, sender,
                sender_address, recipients, cc, date, body_text, body_html,
                seen, flagged, has_attachments, size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                folder_id,
                message.uid,
                message.subject,
                message.sender,
                message.sender_address,
                message.recipients,
                message.cc,
                message.date,
                message.body_text,
                message.body_html,
                message.seen as i32,
                message.flagged as i32,
                !message.attachments.is_empty() as i32,
                message.size,
            ],
        )?;
        if inserted == 0 {
            return Ok(false);
        }
        let id = self.conn.last_insert_rowid();
        for attachment in &message.attachments {
            self.conn.execute(
                "INSERT INTO attachments (message_id, filename, mime, data)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, attachment.filename, attachment.mime, attachment.data],
            )?;
        }
        Ok(true)
    }

    pub fn messages(&self, folder_id: i64) -> Result<Vec<MessageSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, subject, sender, sender_address, body_text, date,
                    seen, flagged, has_attachments
             FROM messages WHERE folder_id = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt.query_map(params![folder_id], |row| {
            let body: String = row.get(4)?;
            Ok(MessageSummary {
                id: row.get(0)?,
                subject: row.get(1)?,
                sender: row.get(2)?,
                sender_address: row.get(3)?,
                preview: body
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(120)
                    .collect(),
                date: row.get(5)?,
                seen: row.get::<_, i64>(6)? != 0,
                flagged: row.get::<_, i64>(7)? != 0,
                has_attachments: row.get::<_, i64>(8)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn search(&self, account_id: i64, query: &str) -> Result<Vec<MessageSummary>> {
        let like = format!("%{}%", query.replace('%', "").replace('_', ""));
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.subject, m.sender, m.sender_address, m.body_text, m.date,
                    m.seen, m.flagged, m.has_attachments
             FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE f.account_id = ?1
               AND (m.subject LIKE ?2 OR m.sender LIKE ?2 OR m.body_text LIKE ?2)
             ORDER BY m.id DESC LIMIT 300",
        )?;
        let rows = stmt.query_map(params![account_id, like], |row| {
            let body: String = row.get(4)?;
            Ok(MessageSummary {
                id: row.get(0)?,
                subject: row.get(1)?,
                sender: row.get(2)?,
                sender_address: row.get(3)?,
                preview: body.chars().take(120).collect(),
                date: row.get(5)?,
                seen: row.get::<_, i64>(6)? != 0,
                flagged: row.get::<_, i64>(7)? != 0,
                has_attachments: row.get::<_, i64>(8)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn message(&self, id: i64) -> Result<Option<StoredMessage>> {
        let message = self
            .conn
            .query_row(
                "SELECT id, folder_id, uid, subject, sender, sender_address,
                        recipients, cc, date, body_text, body_html, seen,
                        flagged, size
                 FROM messages WHERE id = ?1",
                params![id],
                |row| {
                    Ok(StoredMessage {
                        id: row.get(0)?,
                        folder_id: row.get(1)?,
                        uid: row.get(2)?,
                        subject: row.get(3)?,
                        sender: row.get(4)?,
                        sender_address: row.get(5)?,
                        recipients: row.get(6)?,
                        cc: row.get(7)?,
                        date: row.get(8)?,
                        body_text: row.get(9)?,
                        body_html: row.get(10)?,
                        seen: row.get::<_, i64>(11)? != 0,
                        flagged: row.get::<_, i64>(12)? != 0,
                        size: row.get(13)?,
                        attachments: Vec::new(),
                    })
                },
            )
            .optional()?;

        let Some(mut message) = message else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare(
            "SELECT filename, mime, data FROM attachments WHERE message_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![id], |row| {
            Ok(StoredAttachment {
                filename: row.get(0)?,
                mime: row.get(1)?,
                data: row.get(2)?,
            })
        })?;
        message.attachments = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(message))
    }

    pub fn set_seen(&self, id: i64, seen: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET seen = ?1 WHERE id = ?2",
            params![seen as i32, id],
        )?;
        Ok(())
    }

    pub fn set_flagged(&self, id: i64, flagged: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET flagged = ?1 WHERE id = ?2",
            params![flagged as i32, id],
        )?;
        Ok(())
    }

    pub fn delete_message(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM messages WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn move_message(&self, id: i64, folder_id: i64) -> Result<()> {
        let uid: Option<u32> = self.conn.query_row(
            "SELECT uid FROM messages WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        // A UID is only unique per folder: if the target folder already has
        // that UID, keep the message as a local copy without one.
        let conflict = match uid {
            Some(uid) => {
                self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM messages WHERE folder_id = ?1 AND uid = ?2)",
                    params![folder_id, uid],
                    |row| row.get::<_, i64>(0),
                )? != 0
            }
            None => false,
        };
        if conflict {
            self.conn.execute(
                "UPDATE messages SET folder_id = ?1, uid = NULL WHERE id = ?2",
                params![folder_id, id],
            )?;
        } else {
            self.conn.execute(
                "UPDATE messages SET folder_id = ?1 WHERE id = ?2",
                params![folder_id, id],
            )?;
        }
        Ok(())
    }

    // ---- Sync state --------------------------------------------------

    pub fn sync_state(&self, folder_id: i64) -> Result<Option<(Option<u32>, Option<u32>)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT uidvalidity, last_uid FROM sync_state WHERE folder_id = ?1",
                params![folder_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub fn set_sync_state(
        &self,
        folder_id: i64,
        uid_validity: Option<u32>,
        last_uid: Option<u32>,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_state (folder_id, uidvalidity, last_uid)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(folder_id) DO UPDATE SET
                 uidvalidity = excluded.uidvalidity, last_uid = excluded.last_uid",
            params![folder_id, uid_validity, last_uid],
        )?;
        Ok(())
    }

    pub fn reset_folder_messages(&self, folder_id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM messages WHERE folder_id = ?1",
            params![folder_id],
        )?;
        self.conn.execute(
            "DELETE FROM sync_state WHERE folder_id = ?1",
            params![folder_id],
        )?;
        Ok(())
    }

    pub fn update_flags(&self, folder_id: i64, uid: u32, seen: bool, flagged: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE messages SET seen = ?1, flagged = ?2
             WHERE folder_id = ?3 AND uid = ?4",
            params![seen as i32, flagged as i32, folder_id, uid],
        )?;
        Ok(())
    }

    // ---- Contacts ----------------------------------------------------

    pub fn contacts(&self) -> Result<Vec<Contact>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, address, notes FROM contacts ORDER BY name, address")?;
        let rows = stmt.query_map([], |row| {
            Ok(Contact {
                id: row.get(0)?,
                name: row.get(1)?,
                address: row.get(2)?,
                notes: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn add_contact(&self, name: &str, address: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO contacts (name, address) VALUES (?1, ?2)
             ON CONFLICT(address) DO UPDATE SET name = excluded.name",
            params![name, address],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM contacts WHERE address = ?1",
            params![address],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn delete_contact(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM contacts WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn folder_from_row(row: &rusqlite::Row) -> rusqlite::Result<StoredFolder> {
    Ok(StoredFolder {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: row.get(2)?,
        remote_name: row.get(3)?,
        kind: row.get(4)?,
    })
}

fn account_from_row(row: &rusqlite::Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        provider: Provider::from_str(&row.get::<_, String>(3)?),
        auth: AuthKind::from_str(&row.get::<_, String>(4)?),
        imap: ServerConfig {
            host: row.get(5)?,
            port: row.get(6)?,
            security: Security::from_str(&row.get::<_, String>(7)?),
        },
        smtp: ServerConfig {
            host: row.get(8)?,
            port: row.get(9)?,
            security: Security::from_str(&row.get::<_, String>(10)?),
        },
        username: row.get(11)?,
        oauth_client_id: row.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_account() -> Account {
        Account::new("me@example.com", "Me", Provider::Imap)
    }

    fn sample_message(uid: u32, subject: &str) -> StoredMessage {
        StoredMessage {
            uid: Some(uid),
            subject: subject.into(),
            sender: "Sender".into(),
            sender_address: "sender@example.com".into(),
            recipients: "me@example.com".into(),
            date: "2026-12-18 10:00".into(),
            body_text: "Hello there, this is the body of the message.".into(),
            body_html: String::new(),
            seen: false,
            flagged: false,
            size: 1234,
            ..Default::default()
        }
    }

    #[test]
    fn accounts_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let mut account = sample_account();
        account.oauth_client_id = Some("client-id".into());
        let id = db.save_account(&account).unwrap();
        assert!(id > 0);

        let loaded = db.account(id).unwrap().unwrap();
        assert_eq!(loaded.email, "me@example.com");
        assert_eq!(loaded.provider, Provider::Imap);
        assert_eq!(loaded.oauth_client_id.as_deref(), Some("client-id"));
        assert_eq!(db.accounts().unwrap().len(), 1);

        db.delete_account(id).unwrap();
        assert!(db.accounts().unwrap().is_empty());
    }

    #[test]
    fn folders_and_messages() {
        let db = Database::open_in_memory().unwrap();
        let account_id = db.save_account(&sample_account()).unwrap();
        let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();
        let sent = db.upsert_folder(account_id, "Sent", "Sent", "sent").unwrap();
        assert_eq!(db.folders(account_id).unwrap().len(), 2);

        assert!(db.insert_message(inbox, &sample_message(1, "First")).unwrap());
        // Duplicate (same folder + uid) is ignored.
        assert!(!db.insert_message(inbox, &sample_message(1, "First again")).unwrap());
        assert!(db.insert_message(inbox, &sample_message(2, "Second")).unwrap());
        assert!(db.insert_message(sent, &sample_message(1, "Sent copy")).unwrap());

        let messages = db.messages(inbox).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(db.folder_counts(inbox).unwrap(), (2, 2));
        assert!(messages[0].preview.contains("Hello there"));

        let summary = &messages[1];
        db.set_seen(summary.id, true).unwrap();
        assert_eq!(db.folder_counts(inbox).unwrap(), (2, 1));

        let full = db.message(summary.id).unwrap().unwrap();
        assert_eq!(full.subject, "First");
        assert!(!full.seen || full.id == summary.id); // sanity: fetched same row

        db.move_message(summary.id, sent).unwrap();
        assert_eq!(db.messages(inbox).unwrap().len(), 1);
        assert_eq!(db.messages(sent).unwrap().len(), 2);

        db.delete_message(summary.id).unwrap();
        assert_eq!(db.messages(sent).unwrap().len(), 1);
    }

    #[test]
    fn sync_state_and_reset() {
        let db = Database::open_in_memory().unwrap();
        let account_id = db.save_account(&sample_account()).unwrap();
        let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();

        assert!(db.sync_state(inbox).unwrap().is_none());
        db.set_sync_state(inbox, Some(777), Some(42)).unwrap();
        assert_eq!(db.sync_state(inbox).unwrap(), Some((Some(777), Some(42))));

        db.insert_message(inbox, &sample_message(42, "Stored")).unwrap();
        db.reset_folder_messages(inbox).unwrap();
        assert!(db.messages(inbox).unwrap().is_empty());
        assert!(db.sync_state(inbox).unwrap().is_none());
    }

    #[test]
    fn attachments_are_stored_with_messages() {
        let db = Database::open_in_memory().unwrap();
        let account_id = db.save_account(&sample_account()).unwrap();
        let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();

        let mut message = sample_message(7, "With attachment");
        message.attachments.push(StoredAttachment {
            filename: "notes.txt".into(),
            mime: "text/plain".into(),
            data: b"attachment body".to_vec(),
        });
        assert!(db.insert_message(inbox, &message).unwrap());

        let id = db.messages(inbox).unwrap()[0].id;
        let loaded = db.message(id).unwrap().unwrap();
        assert_eq!(loaded.attachments.len(), 1);
        assert_eq!(loaded.attachments[0].filename, "notes.txt");
        assert_eq!(loaded.attachments[0].data, b"attachment body");
    }

    #[test]
    fn contacts_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        let id = db.add_contact("Alice", "alice@example.com").unwrap();
        // Upsert on the same address does not duplicate.
        db.add_contact("Alice B", "alice@example.com").unwrap();
        let contacts = db.contacts().unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].name, "Alice B");
        db.delete_contact(id).unwrap();
        assert!(db.contacts().unwrap().is_empty());
    }

    #[test]
    fn search_matches_subject_sender_and_body() {
        let db = Database::open_in_memory().unwrap();
        let account_id = db.save_account(&sample_account()).unwrap();
        let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();
        db.insert_message(inbox, &sample_message(1, "Dancing snowman")).unwrap();

        assert_eq!(db.search(account_id, "snowman").unwrap().len(), 1);
        assert_eq!(db.search(account_id, "Sender").unwrap().len(), 1);
        assert_eq!(db.search(account_id, "body of the message").unwrap().len(), 1);
        assert_eq!(db.search(account_id, "nothing-matches").unwrap().len(), 0);
    }

    #[test]
    fn deleting_an_account_cascades() {
        let db = Database::open_in_memory().unwrap();
        let account_id = db.save_account(&sample_account()).unwrap();
        let inbox = db.upsert_folder(account_id, "INBOX", "Inbox", "inbox").unwrap();
        db.insert_message(inbox, &sample_message(1, "Message")).unwrap();

        db.delete_account(account_id).unwrap();
        assert!(db.folders(account_id).unwrap().is_empty());
        assert!(db.messages(inbox).unwrap().is_empty());
    }
}
