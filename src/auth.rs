//! Login via Twitch's OAuth device-code flow (the "TV login" used by the
//! Python miner) and persistence of the resulting token.

use crate::constants::{CLIENT_ID, OAUTH_SCOPES, USER_AGENT_TV};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    #[serde(rename = "auth-token")]
    pub token: String,
    /// Twitch user id.
    #[serde(rename = "persistent", default)]
    pub user_id: String,
    #[serde(default)]
    pub login: String,
}

pub fn cookies_path(data_dir: &Path, username: &str) -> PathBuf {
    data_dir.join("cookies").join(format!("{username}.json"))
}

fn oauth_request(http: &reqwest::Client, url: &str, device_id: &str) -> reqwest::RequestBuilder {
    http.post(url)
        .header("Accept", "application/json")
        .header("Accept-Language", "en-US")
        .header("Cache-Control", "no-cache")
        .header("Client-Id", CLIENT_ID)
        .header("Origin", "https://android.tv.twitch.tv")
        .header("Pragma", "no-cache")
        .header("Referer", "https://android.tv.twitch.tv/")
        .header("User-Agent", USER_AGENT_TV)
        .header("X-Device-Id", device_id)
}

/// Returns (login, user_id) if the token is still valid.
pub async fn validate(http: &reqwest::Client, token: &str) -> Result<Option<(String, String)>> {
    let resp = http
        .get("https://id.twitch.tv/oauth2/validate")
        .header("Authorization", format!("OAuth {token}"))
        .send()
        .await
        .context("validating token")?;
    if resp.status().as_u16() == 401 {
        return Ok(None);
    }
    // A Twitch outage (5xx, 429) says nothing about the token.
    if !resp.status().is_success() {
        bail!("Twitch answered HTTP {}", resp.status());
    }
    let v: Value = resp.json().await?;
    match (v["login"].as_str(), v["user_id"].as_str()) {
        (Some(l), Some(u)) => Ok(Some((l.to_string(), u.to_string()))),
        _ => Ok(None),
    }
}

async fn device_flow(http: &reqwest::Client, device_id: &str) -> Result<String> {
    tracing::info!("You'll have to login to Twitch!");
    let resp = oauth_request(http, "https://id.twitch.tv/oauth2/device", device_id)
        .form(&[("client_id", CLIENT_ID), ("scopes", OAUTH_SCOPES)])
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("TV login request failed with HTTP {}", resp.status());
    }
    let v: Value = resp.json().await?;
    let user_code = v["user_code"].as_str().ok_or_else(|| anyhow!("unexpected device response: {v}"))?;
    let device_code = v["device_code"].as_str().unwrap_or_default().to_string();
    let interval = v["interval"].as_u64().unwrap_or(5).max(1);
    let expires_in = v["expires_in"].as_u64().unwrap_or(1800);

    let url = v["verification_uri"].as_str().unwrap_or("https://www.twitch.tv/activate").to_string();
    tracing::info!("Open {url}");
    tracing::info!("and enter this code: {user_code}");

    tracing::info!("Hurry up! It will expire in {} minutes!", expires_in / 60);

    let deadline = Instant::now() + Duration::from_secs(expires_in);
    loop {
        tokio::time::sleep(Duration::from_secs(interval)).await;
        if Instant::now() >= deadline {
            bail!("device code expired, run again");
        }
        let resp = oauth_request(http, "https://id.twitch.tv/oauth2/token", device_id)
            .form(&[
                ("client_id", CLIENT_ID),
                ("device_code", device_code.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .await;
        let Ok(resp) = resp else { continue };
        // 400 means the user has not entered the code yet.
        if !resp.status().is_success() {
            continue;
        }
        let v: Value = resp.json().await?;
        if let Some(t) = v["access_token"].as_str() {
            return Ok(t.to_string());
        }
        bail!("unknown Twitch OAuth response: {v}");
    }
}

/// Write a file that only this user can read, private before the token goes into it.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(path)?;
    // `mode` only applies to a new file.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    std::io::Write::write_all(&mut file, text.as_bytes())
}

/// Load a saved session or run the device-code login, then persist it.
pub async fn login(http: &reqwest::Client, data_dir: &Path, username: &str, device_id: &str) -> Result<Session> {
    let path = cookies_path(data_dir, username);
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(s) = serde_json::from_str::<Session>(&text) {
            match validate(http, &s.token).await {
                Ok(Some((login, user_id))) => {
                    return Ok(Session { token: s.token, user_id, login });
                }
                Ok(None) => tracing::warn!("Saved token in {} is no longer valid, logging in again", path.display()),
                // Network trouble: trust the saved session rather than forcing a new login.
                Err(e) => {
                    tracing::warn!("Could not validate saved token ({e:#}), using it anyway");
                    return Ok(s);
                }
            }
        }
    }

    let token = device_flow(http, device_id).await?;
    let (login, user_id) = validate(http, &token).await?.ok_or_else(|| anyhow!("new token failed validation"))?;
    if !login.eq_ignore_ascii_case(username) {
        tracing::warn!("You logged in as '{login}' but the config says '{username}'");
    }
    let s = Session { token, user_id, login };
    std::fs::create_dir_all(path.parent().unwrap())?;
    write_private(&path, &serde_json::to_string_pretty(&s)?)?;
    tracing::info!("Saved session to {}", path.display());
    Ok(s)
}
