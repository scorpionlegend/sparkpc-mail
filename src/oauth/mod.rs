//! OAuth 2.0 for desktop mail clients.
//!
//! Uses the authorization-code flow with PKCE and a loopback redirect,
//! which is the recommended flow for native apps (RFC 8252). No client
//! secret is shipped; providers treat desktop apps as public clients.
//! The user supplies their own OAuth client id per account.

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthEndpoints {
    pub authorize_url: String,
    pub token_url: String,
    pub scope: String,
    /// Loopback host registered with the provider for desktop clients.
    pub loopback_host: String,
}

impl OAuthEndpoints {
    pub fn gmail() -> Self {
        Self {
            authorize_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            scope: "https://mail.google.com/".into(),
            loopback_host: "127.0.0.1".into(),
        }
    }

    pub fn outlook() -> Self {
        Self {
            authorize_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize".into(),
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token".into(),
            scope: "offline_access openid email \
                    https://outlook.office.com/IMAP.AccessAsUser.All \
                    https://outlook.office.com/SMTP.Send"
                .into(),
            loopback_host: "localhost".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TokenSet {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix timestamp (seconds) after which the access token is stale.
    pub expires_at: Option<i64>,
}

pub fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// True when the token is missing or expires within the next two minutes.
pub fn needs_refresh(expires_at: Option<i64>) -> bool {
    match expires_at {
        None => false, // no expiry information: let the server decide
        Some(at) => now_epoch() + 120 >= at,
    }
}

fn random_string(len: usize) -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(len)
        .map(char::from)
        .collect()
}

fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// RFC 7636 PKCE pair: (code_verifier, code_challenge).
pub fn pkce_pair() -> (String, String) {
    let verifier = random_string(64);
    let challenge = challenge_for(&verifier);
    (verifier, challenge)
}

pub fn authorization_url(
    endpoints: &OAuthEndpoints,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    let mut url = url::Url::parse(&endpoints.authorize_url)
        .unwrap_or_else(|_| url::Url::parse("https://invalid.example").unwrap());
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", &endpoints.scope)
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("access_type", "offline") // Google: issue a refresh token
        .append_pair("prompt", "consent");
    url.to_string()
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

fn token_request(mut params: Vec<(&str, &str)>) -> Result<TokenSet> {
    // `token_url` is carried in the first parameter pair by callers.
    let token_url = params.remove(0).1;
    let response = ureq::post(token_url)
        .timeout(Duration::from_secs(60))
        .send_form(&params)
        .context("token endpoint request failed")?;
    let parsed: TokenResponse = response
        .into_json()
        .context("unexpected token endpoint response")?;
    Ok(TokenSet {
        access_token: parsed.access_token,
        refresh_token: parsed.refresh_token,
        expires_at: parsed.expires_in.map(|s| now_epoch() + s - 60),
    })
}

fn exchange_code(
    endpoints: &OAuthEndpoints,
    client_id: &str,
    client_secret: Option<&str>,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<TokenSet> {
    let mut params = vec![
        ("token_url", endpoints.token_url.as_str()),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("code_verifier", verifier),
    ];
    if let Some(secret) = client_secret.filter(|s| !s.is_empty()) {
        params.push(("client_secret", secret));
    }
    token_request(params)
}

pub fn refresh_access_token(
    endpoints: &OAuthEndpoints,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
) -> Result<TokenSet> {
    let mut params = vec![
        ("token_url", endpoints.token_url.as_str()),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client_id),
    ];
    if let Some(secret) = client_secret.filter(|s| !s.is_empty()) {
        params.push(("client_secret", secret));
    }
    token_request(params)
}

/// Run the interactive flow: open the browser, wait for the loopback
/// callback, exchange the code. Must be called from a background thread
/// because it blocks until the user finishes in the browser.
pub fn run_authorization_flow(
    endpoints: &OAuthEndpoints,
    client_id: &str,
    client_secret: Option<&str>,
) -> Result<TokenSet> {
    if client_id.trim().is_empty() {
        bail!("An OAuth client id is required for this provider");
    }

    let (verifier, challenge) = pkce_pair();
    let state = random_string(24);
    let listener = TcpListener::bind((endpoints.loopback_host.as_str(), 0))
        .context("could not start the local OAuth callback listener")?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://{}:{}", endpoints.loopback_host, port);

    let url = authorization_url(endpoints, client_id, &redirect_uri, &state, &challenge);
    open::that(&url).context("could not open the browser for sign-in")?;

    let (mut stream, _) = listener
        .accept()
        .context("waiting for the OAuth callback was interrupted")?;
    stream.set_read_timeout(Some(Duration::from_secs(600)))?;

    let mut buffer = [0u8; 8192];
    let read = stream.read(&mut buffer)?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();

    let (title, detail) = if params.contains_key("code") {
        (
            "SparkPC Mail",
            "Sign-in complete. You can close this tab and return to the app.",
        )
    } else {
        (
            "SparkPC Mail",
            "Sign-in was not completed. You can close this tab and try again.",
        )
    };
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
         <body style=\"font-family:system-ui;background:#ece6d8;color:#2d2820;\
         display:grid;place-items:center;height:100vh;margin:0\">\
         <div style=\"text-align:center\"><h1>{title}</h1><p>{detail}</p></div>"
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();

    if let Some(error) = params.get("error") {
        bail!("Sign-in was cancelled or failed: {error}");
    }
    if params.get("state").map(String::as_str) != Some(state.as_str()) {
        bail!("OAuth state did not match; the sign-in response was rejected");
    }
    let code = params
        .get("code")
        .ok_or_else(|| anyhow!("No authorization code was returned"))?;

    exchange_code(
        endpoints,
        client_id,
        client_secret,
        &redirect_uri,
        code,
        &verifier,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_example() {
        // Appendix B of RFC 7636.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            challenge_for(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn generated_verifier_is_valid() {
        let (verifier, challenge) = pkce_pair();
        assert!((43..=128).contains(&verifier.len()));
        assert!(verifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)));
        assert_eq!(challenge, challenge_for(&verifier));
    }

    #[test]
    fn authorization_url_contains_pkce_parameters() {
        let url = authorization_url(
            &OAuthEndpoints::gmail(),
            "client-123",
            "http://127.0.0.1:4242",
            "state-xyz",
            "challenge-abc",
        );
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("client_id=client-123"));
        assert!(url.contains("code_challenge=challenge-abc"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("state=state-xyz"));
        assert!(url.contains("response_type=code"));
    }

    #[test]
    fn refresh_window_logic() {
        assert!(needs_refresh(Some(now_epoch() + 30)));
        assert!(!needs_refresh(Some(now_epoch() + 3600)));
        assert!(!needs_refresh(None));
    }
}
