//! Account model, provider presets and server configuration.
//!
//! Secrets (passwords, OAuth refresh tokens) never live in this struct:
//! they are stored in the OS credential store via [`crate::security`].

use crate::oauth::OAuthEndpoints;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Gmail,
    Outlook,
    Imap,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Gmail, Provider::Outlook, Provider::Imap];

    pub fn label(self) -> &'static str {
        match self {
            Provider::Gmail => "Gmail",
            Provider::Outlook => "Outlook / Hotmail",
            Provider::Imap => "Other IMAP / SMTP",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Gmail => "gmail",
            Provider::Outlook => "outlook",
            Provider::Imap => "imap",
        }
    }

    pub fn from_str(value: &str) -> Provider {
        match value {
            "gmail" => Provider::Gmail,
            "outlook" => Provider::Outlook,
            _ => Provider::Imap,
        }
    }

    pub fn preset(self) -> ProviderPreset {
        match self {
            Provider::Gmail => ProviderPreset {
                imap: ServerConfig::tls("imap.gmail.com", 993),
                smtp: ServerConfig::tls("smtp.gmail.com", 465),
                oauth: Some(OAuthEndpoints::gmail()),
            },
            Provider::Outlook => ProviderPreset {
                imap: ServerConfig::tls("outlook.office365.com", 993),
                smtp: ServerConfig::starttls("smtp.office365.com", 587),
                oauth: Some(OAuthEndpoints::outlook()),
            },
            Provider::Imap => ProviderPreset {
                imap: ServerConfig::tls("", 993),
                smtp: ServerConfig::starttls("", 587),
                oauth: None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    Tls,
    StartTls,
}

impl Security {
    pub fn as_str(self) -> &'static str {
        match self {
            Security::Tls => "tls",
            Security::StartTls => "starttls",
        }
    }

    pub fn from_str(value: &str) -> Security {
        match value {
            "starttls" => Security::StartTls,
            _ => Security::Tls,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

impl ServerConfig {
    pub fn tls(host: &str, port: u16) -> Self {
        Self {
            host: host.to_string(),
            port,
            security: Security::Tls,
        }
    }

    pub fn starttls(host: &str, port: u16) -> Self {
        Self {
            host: host.to_string(),
            port,
            security: Security::StartTls,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    Password,
    OAuth2,
}

impl AuthKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthKind::Password => "password",
            AuthKind::OAuth2 => "oauth2",
        }
    }

    pub fn from_str(value: &str) -> AuthKind {
        match value {
            "oauth2" => AuthKind::OAuth2,
            _ => AuthKind::Password,
        }
    }
}

pub struct ProviderPreset {
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
    pub oauth: Option<OAuthEndpoints>,
}

/// A configured email account. `id` is the SQLite row id (0 before saving).
#[derive(Clone, Debug)]
pub struct Account {
    pub id: i64,
    pub email: String,
    pub display_name: String,
    pub provider: Provider,
    pub auth: AuthKind,
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
    pub username: String,
    /// OAuth client id supplied by the user for OAuth accounts (desktop
    /// public clients do not ship a client secret).
    pub oauth_client_id: Option<String>,
}

impl Account {
    pub fn new(email: &str, display_name: &str, provider: Provider) -> Self {
        let preset = provider.preset();
        Self {
            id: 0,
            email: email.to_string(),
            display_name: display_name.to_string(),
            provider,
            auth: if preset.oauth.is_some() {
                AuthKind::OAuth2
            } else {
                AuthKind::Password
            },
            imap: preset.imap,
            smtp: preset.smtp,
            username: email.to_string(),
            oauth_client_id: None,
        }
    }

    pub fn oauth_endpoints(&self) -> Option<OAuthEndpoints> {
        self.provider.preset().oauth
    }

    pub fn label(&self) -> String {
        if self.display_name.trim().is_empty() {
            self.email.clone()
        } else {
            format!("{} <{}>", self.display_name, self.email)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_roundtrip() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_str(provider.as_str()), provider);
        }
    }

    #[test]
    fn provider_presets_are_sane() {
        let gmail = Provider::Gmail.preset();
        assert_eq!(gmail.imap.host, "imap.gmail.com");
        assert_eq!(gmail.imap.port, 993);
        assert!(gmail.oauth.is_some());

        let outlook = Provider::Outlook.preset();
        assert_eq!(outlook.imap.host, "outlook.office365.com");
        assert_eq!(outlook.smtp.security, Security::StartTls);

        let generic = Provider::Imap.preset();
        assert!(generic.oauth.is_none());
    }

    #[test]
    fn new_account_defaults_to_oauth_for_oauth_providers() {
        let account = Account::new("me@gmail.com", "Me", Provider::Gmail);
        assert_eq!(account.auth, AuthKind::OAuth2);
        assert_eq!(account.username, "me@gmail.com");

        let local = Account::new("me@example.com", "Me", Provider::Imap);
        assert_eq!(local.auth, AuthKind::Password);
    }

    #[test]
    fn security_roundtrip() {
        for security in [Security::Tls, Security::StartTls] {
            assert_eq!(Security::from_str(security.as_str()), security);
        }
    }
}
