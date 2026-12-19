//! Push local changes (read, star, delete) back to the IMAP server.
//!
//! Changes are best-effort and offline-first: the local database is the
//! source of truth for the UI, and a failed server update is reported, not
//! rolled back. A later sync reconciles flags from the server.

use super::{connect, Credential, MailSession};
use crate::accounts::Account;
use anyhow::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerChange {
    Seen {
        folder: String,
        uid: u32,
        seen: bool,
    },
    Flagged {
        folder: String,
        uid: u32,
        flagged: bool,
    },
    /// Move a message to another mailbox (Junk, Trash).
    Move {
        folder: String,
        uid: u32,
        target: String,
    },
    /// Permanent delete.
    Delete {
        folder: String,
        uid: u32,
    },
}

#[derive(Default)]
pub struct PushOutcome {
    pub applied: usize,
    pub failures: Vec<String>,
}

/// Build the IMAP STORE flag command, e.g. `+FLAGS (\Seen)`.
pub fn flag_command(flag: &str, value: bool) -> String {
    format!("{}FLAGS (\\{})", if value { "+" } else { "-" }, flag)
}

fn apply(session: &mut MailSession, change: &ServerChange) -> Result<()> {
    match change {
        ServerChange::Seen { folder, uid, seen } => {
            session.select(folder)?;
            session.uid_store(uid.to_string(), flag_command("Seen", *seen))?;
        }
        ServerChange::Flagged {
            folder,
            uid,
            flagged,
        } => {
            session.select(folder)?;
            session.uid_store(uid.to_string(), flag_command("Flagged", *flagged))?;
        }
        ServerChange::Move {
            folder,
            uid,
            target,
        } => {
            session.select(folder)?;
            let uid = uid.to_string();
            let capabilities = session.capabilities()?;
            if capabilities.has_str("MOVE") {
                session.uid_mv(&uid, target)?;
            } else {
                session.uid_copy(&uid, target)?;
                session.uid_store(&uid, "+FLAGS (\\Deleted)")?;
                if capabilities.has_str("UIDPLUS") {
                    session.uid_expunge(&uid)?;
                } else {
                    session.expunge()?;
                }
            }
        }
        ServerChange::Delete { folder, uid } => {
            session.select(folder)?;
            let uid = uid.to_string();
            session.uid_store(&uid, "+FLAGS (\\Deleted)")?;
            let capabilities = session.capabilities()?;
            if capabilities.has_str("UIDPLUS") {
                session.uid_expunge(&uid)?;
            } else {
                session.expunge()?;
            }
        }
    }
    Ok(())
}

/// Apply a batch of changes over one IMAP connection.
pub fn apply_all(
    account: &Account,
    credential: Credential,
    changes: &[&ServerChange],
) -> Result<PushOutcome> {
    let mut outcome = PushOutcome::default();
    let mut session = connect(account, &credential)?;
    for change in changes {
        match apply(&mut session, change) {
            Ok(()) => outcome.applied += 1,
            Err(error) => outcome.failures.push(format!("{error}")),
        }
    }
    let _ = session.logout();
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_commands_add_and_remove() {
        assert_eq!(flag_command("Seen", true), "+FLAGS (\\Seen)");
        assert_eq!(flag_command("Seen", false), "-FLAGS (\\Seen)");
        assert_eq!(flag_command("Flagged", true), "+FLAGS (\\Flagged)");
    }

    #[test]
    fn change_descriptions_roundtrip_as_data() {
        let change = ServerChange::Move {
            folder: "INBOX".into(),
            uid: 12,
            target: "Trash".into(),
        };
        assert_eq!(change.clone(), change);
    }
}
