//! Google credentials for Drive (Python: `ultron/workings/core/gauth.py`).
//!
//! The owner's own account when `GOOGLE_OAUTH_CLIENT_ID` / `_SECRET` / `_REFRESH_TOKEN` are set (it can create
//! files; a service account has no storage of its own in a personal Drive), else the service account: the whole key
//! JSON in `GOOGLE_SERVICE_ACCOUNT_JSON` (GitHub), or the key file at `GOOGLE_SERVICE_ACCOUNT_FILE` (default
//! `service_account.json`, relative paths taken from the project folder).
//!
//! [`TokenSource::token`] hands out an access token and gets a new one a minute before the old one runs out.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::config::{env, project_root};

pub const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

pub fn oauth_configured() -> bool {
    [
        "GOOGLE_OAUTH_CLIENT_ID",
        "GOOGLE_OAUTH_CLIENT_SECRET",
        "GOOGLE_OAUTH_REFRESH_TOKEN",
    ]
    .iter()
    .all(|k| !env(k, "").is_empty())
}

#[derive(Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    #[serde(default)]
    token_uri: Option<String>,
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: u64,
    exp: u64,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    #[serde(default = "an_hour")]
    expires_in: u64,
}

fn an_hour() -> u64 {
    3600
}

enum Kind {
    Owner {
        client_id: String,
        client_secret: String,
        refresh_token: String,
    },
    Service(ServiceAccount),
}

/// Where access tokens come from, with the current one cached.
pub struct TokenSource {
    kind: Kind,
    scope: String,
    http: reqwest::blocking::Client,
    current: Mutex<Option<(String, Instant)>>,
}

impl TokenSource {
    /// The Drive credentials, as Python's `drive_credentials`.
    pub fn drive() -> Result<Self> {
        let kind = if oauth_configured() {
            Kind::Owner {
                client_id: env("GOOGLE_OAUTH_CLIENT_ID", ""),
                client_secret: env("GOOGLE_OAUTH_CLIENT_SECRET", ""),
                refresh_token: env("GOOGLE_OAUTH_REFRESH_TOKEN", ""),
            }
        } else {
            Kind::Service(service_account()?)
        };
        Ok(Self {
            kind,
            scope: DRIVE_SCOPE.to_string(),
            http: crate::http::client(Duration::from_secs(60))?,
            current: Mutex::new(None),
        })
    }

    /// The service account's credentials for another scope (Python's `credentials([scope])`), e.g. Sheets.
    pub fn service(scope: &str) -> Result<Self> {
        Ok(Self {
            kind: Kind::Service(service_account()?),
            scope: scope.to_string(),
            http: crate::http::client(Duration::from_secs(60))?,
            current: Mutex::new(None),
        })
    }

    pub fn is_owner(&self) -> bool {
        matches!(self.kind, Kind::Owner { .. })
    }

    /// A valid access token, fetched again a minute before the cached one runs out.
    pub fn token(&self) -> Result<String> {
        let mut current = self.current.lock().map_err(|_| anyhow!("token lock poisoned"))?;
        if let Some((token, until)) = current.as_ref()
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let answer = self.fetch()?;
        let until = Instant::now() + Duration::from_secs(answer.expires_in.saturating_sub(60));
        *current = Some((answer.access_token.clone(), until));
        Ok(answer.access_token)
    }

    fn fetch(&self) -> Result<TokenAnswer> {
        // a token request changes nothing that matters twice: tried again like a GET (Python: TransportError retried)
        let send = |form: &[(&str, &str)], uri: &str| -> Result<TokenAnswer> {
            let policy = crate::retry::Policy::fixed(3, &[10.0, 30.0, 0.0]);
            let r = crate::http::Request {
                client: &self.http,
                method: reqwest::Method::POST,
                url: uri,
                safe: Some(true),
                policy,
                build: |b| b.form(form),
            }
            .send()?;
            if !r.status().is_success() {
                bail!("Google token request failed: HTTP {}", r.status().as_u16());
            }
            Ok(r.json()?)
        };
        match &self.kind {
            Kind::Owner {
                client_id,
                client_secret,
                refresh_token,
            } => send(
                &[
                    ("grant_type", "refresh_token"),
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("refresh_token", refresh_token),
                ],
                TOKEN_URI,
            ),
            Kind::Service(sa) => {
                let uri = sa.token_uri.as_deref().unwrap_or(TOKEN_URI);
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
                let claims = Claims {
                    iss: &sa.client_email,
                    scope: &self.scope,
                    aud: uri,
                    iat: now,
                    exp: now + 3600,
                };
                let key = jsonwebtoken::EncodingKey::from_rsa_pem(sa.private_key.as_bytes())
                    .context("service account private_key is not an RSA key")?;
                let jwt = jsonwebtoken::encode(
                    &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256),
                    &claims,
                    &key,
                )?;
                send(
                    &[
                        ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                        ("assertion", &jwt),
                    ],
                    uri,
                )
            }
        }
    }
}

fn service_account() -> Result<ServiceAccount> {
    let raw = env("GOOGLE_SERVICE_ACCOUNT_JSON", "");
    if !raw.is_empty() {
        return serde_json::from_str(&raw).context("GOOGLE_SERVICE_ACCOUNT_JSON is not a key JSON");
    }
    let mut path = PathBuf::from(env("GOOGLE_SERVICE_ACCOUNT_FILE", "service_account.json"));
    if !path.is_absolute() {
        path = project_root().join(path);
    }
    if !path.exists() {
        bail!(
            "Google credentials missing: set GOOGLE_SERVICE_ACCOUNT_JSON or put the key file at {}",
            path.display()
        );
    }
    let text = std::fs::read_to_string(&path)?;
    serde_json::from_str(&text).with_context(|| format!("{} is not a key JSON", path.display()))
}
