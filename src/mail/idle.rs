//! IMAP IDLE push notifications (RFC 2177).
//!
//! Keeps a selected mailbox open in IDLE and calls back whenever the server
//! reports a change. Waits use a short read timeout so the loop can be
//! stopped promptly; the connection is re-issued rather than left idle for
//! the full 29-minute server limit.

use super::{connect, Credential};
use crate::accounts::Account;
use anyhow::{bail, Result};
use imap::extensions::idle::WaitOutcome;
use std::time::Duration;

/// How long one IDLE wait lasts before re-issuing it (also the stop-check
/// granularity).
const WAIT_SLICE: Duration = Duration::from_secs(45);

/// Watch a mailbox for changes until `keep_going()` returns false.
///
/// `on_change` runs on the calling thread whenever the server signals new
/// activity; it should not block for long, since the connection is not in
/// IDLE while it runs.
pub fn watch_inbox(
    account: &Account,
    credential: Credential,
    remote_inbox: &str,
    keep_going: impl Fn() -> bool,
    mut on_change: impl FnMut(),
) -> Result<()> {
    let mut session = connect(account, &credential)?;
    session.select(remote_inbox)?;

    let capabilities = session.capabilities()?;
    if !capabilities.has_str("IDLE") {
        bail!("the server does not support IMAP IDLE");
    }

    while keep_going() {
        let outcome = {
            let idle = session.idle()?;
            idle.wait_with_timeout(WAIT_SLICE)?
        };
        if outcome == WaitOutcome::MailboxChanged {
            on_change();
        }
    }

    let _ = session.logout();
    Ok(())
}
