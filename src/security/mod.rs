//! Secure storage for account secrets.
//!
//! Passwords and OAuth tokens are kept in the operating system credential
//! store (Windows Credential Manager, macOS Keychain, Secret Service on
//! Linux) through the `keyring` crate. They are never written to the
//! SQLite database or settings file.

use keyring::Entry;
use serde::{Deserialize, Serialize};

const SERVICE: &str = "sparkpc-mail";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Secret {
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub access_token: Option<String>,
    /// Unix timestamp when the access token expires.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// OAuth client id (kept next to the tokens so a flow can be redone).
    #[serde(default)]
    pub client_id: Option<String>,
}

impl Secret {
    pub fn password(password: &str) -> Self {
        Self {
            password: Some(password.to_string()),
            ..Default::default()
        }
    }

    pub fn has_credential(&self) -> bool {
        self.password.is_some()
            || self.refresh_token.is_some()
            || self.access_token.is_some()
    }
}

fn entry(email: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, email).map_err(|e| format!("credential store unavailable: {e}"))
}

pub fn save(email: &str, secret: &Secret) -> Result<(), String> {
    let payload = serde_json::to_string(secret).map_err(|e| e.to_string())?;
    entry(email)?
        .set_password(&payload)
        .map_err(|e| format!("could not save credentials: {e}"))
}

pub fn load(email: &str) -> Option<Secret> {
    let payload = entry(email).ok()?.get_password().ok()?;
    serde_json::from_str(&payload).ok()
}

pub fn delete(email: &str) {
    if let Ok(entry) = entry(email) {
        let _ = entry.delete_credential();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_roundtrips_through_json() {
        let secret = Secret {
            refresh_token: Some("refresh".into()),
            access_token: Some("access".into()),
            expires_at: Some(42),
            client_id: Some("client".into()),
            ..Default::default()
        };
        let json = serde_json::to_string(&secret).unwrap();
        let back: Secret = serde_json::from_str(&json).unwrap();
        assert_eq!(back.refresh_token.as_deref(), Some("refresh"));
        assert_eq!(back.expires_at, Some(42));
        assert!(back.has_credential());
    }

    #[test]
    fn empty_secret_has_no_credential() {
        assert!(!Secret::default().has_credential());
        assert!(Secret::password("hunter2").has_credential());
    }
}
