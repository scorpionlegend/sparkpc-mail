//! IMAP synchronization.
//!
//! One sync worker runs per account on a background thread with its own
//! SQLite connection. Messages are fetched with `BODY.PEEK[]` so syncing
//! never marks mail as read, then parsed and stored locally. UIDVALIDITY
//! changes reset the affected folder cache.

pub mod idle;
pub mod mime;
pub mod push;
pub mod send;

use crate::accounts::{Account, AuthKind, Security};
use crate::database::Database;
use crate::oauth;
use crate::security;
use anyhow::{anyhow, Context, Result};
use imap::types::{Flag, NameAttribute};
use native_tls::TlsConnector;
use std::net::TcpStream;
use std::path::Path;

pub enum Credential<'a> {
    Password(&'a str),
    OAuth2(&'a str),
}

/// Credential material owned by the caller (used by worker threads).
pub enum OwnedCredential {
    Password(String),
    OAuth2(String),
}

impl OwnedCredential {
    pub fn as_credential(&self) -> Credential<'_> {
        match self {
            OwnedCredential::Password(password) => Credential::Password(password),
            OwnedCredential::OAuth2(token) => Credential::OAuth2(token),
        }
    }
}

/// Load the saved secret for an account and, for OAuth accounts, refresh
/// the access token when it is close to expiry. Never touches the UI.
pub fn resolve_credential(account: &Account) -> Result<OwnedCredential> {
    let mut secret = security::load(&account.email)
        .ok_or_else(|| anyhow!("No saved password or token for {}", account.email))?;

    match account.auth {
        AuthKind::Password => Ok(OwnedCredential::Password(
            secret
                .password
                .clone()
                .ok_or_else(|| anyhow!("No saved password for {}", account.email))?,
        )),
        AuthKind::OAuth2 => {
            let endpoints = account
                .oauth_endpoints()
                .ok_or_else(|| anyhow!("This provider does not support OAuth"))?;
            let client_id = account
                .oauth_client_id
                .clone()
                .or_else(|| secret.client_id.clone())
                .ok_or_else(|| anyhow!("No OAuth client id configured for {}", account.email))?;

            let stale = secret.access_token.is_none() || oauth::needs_refresh(secret.expires_at);
            if stale {
                let refresh_token = secret
                    .refresh_token
                    .clone()
                    .ok_or_else(|| anyhow!("Sign in again: no refresh token for {}", account.email))?;
                let tokens =
                    oauth::refresh_access_token(&endpoints, &client_id, None, &refresh_token)?;
                secret.access_token = Some(tokens.access_token.clone());
                if tokens.refresh_token.is_some() {
                    secret.refresh_token = tokens.refresh_token;
                }
                secret.expires_at = tokens.expires_at;
                let _ = security::save(&account.email, &secret);
            }

            Ok(OwnedCredential::OAuth2(
                secret.access_token.unwrap_or_default(),
            ))
        }
    }
}

pub struct SyncReport {
    pub folders: usize,
    pub new_messages: usize,
    pub failures: Vec<String>,
}

pub(super) type MailSession = imap::Session<native_tls::TlsStream<TcpStream>>;

struct XOAuth2<'a> {
    user: &'a str,
    token: &'a str,
}

impl<'a> imap::Authenticator for XOAuth2<'a> {
    type Response = String;

    fn process(&self, _challenge: &[u8]) -> Self::Response {
        format!(
            "user={}\x01auth=Bearer {}\x01\x01",
            self.user, self.token
        )
    }
}

pub(super) fn connect(account: &Account, credential: &Credential) -> Result<MailSession> {
    let tls = TlsConnector::builder()
        .build()
        .context("could not initialise TLS")?;
    let host = account.imap.host.as_str();
    let client = match account.imap.security {
        Security::Tls => imap::connect((host, account.imap.port), host, &tls),
        Security::StartTls => imap::connect_starttls((host, account.imap.port), host, &tls),
    }
    .with_context(|| format!("could not connect to {}:{}", host, account.imap.port))?;

    let session = match credential {
        Credential::Password(password) => client
            .login(&account.username, *password)
            .map_err(|(error, _)| error)
            .context("IMAP login failed")?,
        Credential::OAuth2(token) => client
            .authenticate(
                "XOAUTH2",
                &XOAuth2 {
                    user: &account.username,
                    token: *token,
                },
            )
            .map_err(|(error, _)| error)
            .context("IMAP OAuth sign-in failed")?,
    };
    Ok(session)
}

/// Map a remote mailbox name to a local folder kind.
pub fn folder_kind(remote_name: &str) -> &'static str {
    let lower = remote_name.to_lowercase();
    if lower == "inbox" {
        "inbox"
    } else if lower.contains("sent") {
        "sent"
    } else if lower.contains("draft") {
        "drafts"
    } else if lower.contains("junk") || lower.contains("spam") {
        "junk"
    } else if lower.contains("trash") || lower.contains("deleted") || lower.contains("bin") {
        "trash"
    } else if lower.contains("archive") {
        "archive"
    } else {
        "custom"
    }
}

/// Human-friendly folder name: the last hierarchy segment.
pub fn folder_display_name(remote_name: &str) -> String {
    let last = remote_name
        .rsplit(['/', '.'])
        .find(|part| !part.is_empty())
        .unwrap_or(remote_name);
    match last.to_lowercase().as_str() {
        "inbox" => "Inbox".to_string(),
        "sent" | "sent mail" | "sent items" => "Sent".to_string(),
        "drafts" | "draft" => "Drafts".to_string(),
        "junk" | "junk e-mail" | "spam" => "Junk".to_string(),
        "trash" | "deleted items" | "deleted messages" => "Trash".to_string(),
        "archive" | "all mail" => "Archive".to_string(),
        _ => last.to_string(),
    }
}

fn has_flag(fetch: &imap::types::Fetch, flag: Flag<'_>) -> bool {
    fetch.flags().iter().any(|f| *f == flag)
}

fn uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(|uid| uid.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// Synchronize every selectable folder of the account into the local store.
pub fn sync_account(db_path: &Path, account: &Account, credential: Credential) -> Result<SyncReport> {
    let db = Database::open(db_path)?;
    let mut session = connect(account, &credential)?;
    let mut report = SyncReport {
        folders: 0,
        new_messages: 0,
        failures: Vec::new(),
    };

    let names = session.list(Some(""), Some("*")).context("listing mailboxes")?;
    for name in names.iter() {
        if name
            .attributes()
            .iter()
            .any(|attribute| matches!(attribute, NameAttribute::NoSelect))
        {
            continue;
        }
        let remote = name.name().to_string();
        let kind = folder_kind(&remote);
        let display = folder_display_name(&remote);
        let folder_id = db.upsert_folder(account.id, &remote, &display, kind)?;

        match sync_folder(&db, &mut session, folder_id, &remote) {
            Ok(new_messages) => {
                report.folders += 1;
                report.new_messages += new_messages;
            }
            Err(error) => report.failures.push(format!("{remote}: {error:#}")),
        }
    }

    let _ = session.logout();
    Ok(report)
}

fn sync_folder<T: std::io::Read + std::io::Write>(
    db: &Database,
    session: &mut imap::Session<T>,
    folder_id: i64,
    remote_name: &str,
) -> Result<usize> {
    let mailbox = session
        .select(remote_name)
        .with_context(|| format!("selecting {remote_name}"))?;
    let uid_validity = mailbox.uid_validity;

    let previous = db.sync_state(folder_id)?;
    if let Some((Some(old_validity), _)) = previous {
        if Some(old_validity) != uid_validity {
            // The server invalidated its UIDs: drop the cached messages.
            db.reset_folder_messages(folder_id)?;
        }
    }
    let previous = db.sync_state(folder_id)?;
    let last_uid = previous.and_then(|(_, last)| last).unwrap_or(0);

    let uids = session.uid_search("ALL")?;
    let mut sorted: Vec<u32> = uids.into_iter().collect();
    sorted.sort_unstable();

    let mut new_uids: Vec<u32> = sorted
        .iter()
        .copied()
        .filter(|uid| *uid > last_uid)
        .collect();
    // First sync of a large mailbox: only pull the newest messages.
    if last_uid == 0 && new_uids.len() > 200 {
        new_uids = new_uids[new_uids.len() - 200..].to_vec();
    }

    let mut inserted = 0usize;
    for chunk in new_uids.chunks(25) {
        let set = uid_set(chunk);
        let fetches = session.uid_fetch(&set, "(UID FLAGS RFC822.SIZE BODY.PEEK[])")?;
        for fetch in fetches.iter() {
            let Some(uid) = fetch.uid else { continue };
            let Some(body) = fetch.body() else { continue };
            let parsed = mime::parse(body);
            let message = crate::database::StoredMessage {
                uid: Some(uid),
                subject: parsed.subject,
                sender: parsed.sender,
                sender_address: parsed.sender_address,
                recipients: parsed.recipients,
                cc: parsed.cc,
                date: parsed.date,
                body_text: parsed.body_text,
                body_html: parsed.body_html,
                seen: has_flag(&fetch, Flag::Seen),
                flagged: has_flag(&fetch, Flag::Flagged),
                size: fetch.size.unwrap_or(0) as i64,
                attachments: parsed.attachments,
                ..Default::default()
            };
            if db.insert_message(folder_id, &message)? {
                inserted += 1;
            }
        }
    }

    // Refresh flags for everything stored in this folder (read/starred state).
    if !sorted.is_empty() {
        for chunk in sorted.chunks(500) {
            let set = uid_set(chunk);
            let fetches = session.uid_fetch(&set, "(UID FLAGS)")?;
            for fetch in fetches.iter() {
                if let Some(uid) = fetch.uid {
                    db.update_flags(
                        folder_id,
                        uid,
                        has_flag(&fetch, Flag::Seen),
                        has_flag(&fetch, Flag::Flagged),
                    )?;
                }
            }
        }
    }

    let max_uid = sorted.last().copied().unwrap_or(last_uid);
    db.set_sync_state(folder_id, uid_validity, Some(max_uid))?;
    Ok(inserted)
}

/// Append an already-sent message to the server's Sent folder, if any.
pub fn append_to_sent(
    db_path: &Path,
    account: &Account,
    credential: Credential,
    raw: &[u8],
) -> Result<()> {
    let db = Database::open(db_path)?;
    let Some(sent) = db.folder_by_kind(account.id, "sent")? else {
        return Ok(());
    };
    let mut session = connect(account, &credential)?;
    let result = session.append_with_flags(&sent.remote_name, raw, &[imap::types::Flag::Seen]);
    let _ = session.logout();
    result.context("could not append the sent message")?;
    Ok(())
}

#[cfg(test)]
mod sync_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_kinds() {
        assert_eq!(folder_kind("INBOX"), "inbox");
        assert_eq!(folder_kind("[Gmail]/Sent Mail"), "sent");
        assert_eq!(folder_kind("Drafts"), "drafts");
        assert_eq!(folder_kind("Junk E-mail"), "junk");
        assert_eq!(folder_kind("Deleted Items"), "trash");
        assert_eq!(folder_kind("Archive"), "archive");
        assert_eq!(folder_kind("Projects"), "custom");
    }

    #[test]
    fn display_names() {
        assert_eq!(folder_display_name("INBOX"), "Inbox");
        assert_eq!(folder_display_name("[Gmail]/Sent Mail"), "Sent");
        assert_eq!(folder_display_name("Deleted Items"), "Trash");
        assert_eq!(folder_display_name("Projects/SparkPC"), "SparkPC");
    }

    #[test]
    fn uid_sets_are_comma_separated() {
        assert_eq!(uid_set(&[1, 2, 5]), "1,2,5");
        assert_eq!(uid_set(&[42]), "42");
    }
}
