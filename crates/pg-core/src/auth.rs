// SPDX-License-Identifier: GPL-3.0-only

//! GitHub authentication: OS keychain storage, OAuth Device Flow, `gh` CLI import, and PAT support.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::config::config_dir;
use crate::env_path;
use crate::error::{PgError, PgResult};

const KEYRING_SERVICE: &str = "org.mohcentral.proving-ground";
const KEYRING_ACCOUNT: &str = "github-token";
const DEFAULT_OAUTH_BASE: &str = "https://github.com";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AuthenticatedUser {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: String,
    pub html_url: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DeviceCodeResponse {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DevicePollResult {
    Pending,
    SlowDown,
    Expired,
    Denied,
    Authorized { access_token: String },
}

#[derive(Clone, Debug)]
pub struct AuthManager {
    fallback_file: Option<PathBuf>,
}

impl Default for AuthManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AuthManager {
    #[must_use]
    pub fn new() -> Self {
        let fallback_file = config_dir().ok().map(|d| d.join(".github_token"));
        Self { fallback_file }
    }

    #[cfg(test)]
    #[must_use]
    pub fn with_fallback_only(path: PathBuf) -> Self {
        Self {
            fallback_file: Some(path),
        }
    }

    /// Saves the GitHub token to the native OS keychain, falling back to a `0600` file if unavailable.
    ///
    /// # Errors
    /// Returns `PgError::Auth` or `PgError::Io` if neither backend can store the token.
    pub fn save_token(&self, token: &str) -> PgResult<()> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(PgError::Auth("Token cannot be empty".into()));
        }

        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            && entry.set_password(trimmed).is_ok()
        {
            self.remove_fallback_file();
            return Ok(());
        }

        self.write_fallback_file(trimmed)
    }

    /// Loads the stored GitHub token from the OS keychain or fallback file.
    #[must_use]
    pub fn load_token(&self) -> Option<String> {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            && let Ok(token) = entry.get_password()
        {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }

        let path = self.fallback_file.as_ref()?;
        let raw = fs::read_to_string(path).ok()?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Deletes the stored GitHub token from both OS keychain and fallback file.
    pub fn delete_token(&self) {
        if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT) {
            let _ = entry.delete_credential();
        }
        self.remove_fallback_file();
    }

    fn write_fallback_file(&self, token: &str) -> PgResult<()> {
        let path = self.fallback_file.as_ref().ok_or_else(|| {
            PgError::Auth("OS keychain unavailable and no fallback config directory found".into())
        })?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, token)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path)?.permissions();
            perms.set_mode(0o600);
            fs::set_permissions(path, perms)?;
        }
        Ok(())
    }

    fn remove_fallback_file(&self) {
        if let Some(path) = &self.fallback_file
            && path.exists()
        {
            let _ = fs::remove_file(path);
        }
    }
}

/// Checks whether the GitHub CLI (`gh`) is available on the augmented `PATH`.
#[must_use]
pub fn is_gh_cli_available() -> bool {
    let Some(gh) = env_path::resolve_tool("gh") else {
        return false;
    };
    Command::new(gh)
        .env("PATH", env_path::augmented_path_env())
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success())
}

/// Attempts to read an existing GitHub token from `gh auth token`.
///
/// # Errors
/// Returns `PgError::Auth` if `gh` is missing, not authenticated, or returns empty output.
pub fn import_gh_cli_token() -> PgResult<String> {
    let gh = env_path::resolve_tool("gh")
        .ok_or_else(|| PgError::Auth("gh CLI not found on PATH".into()))?;
    let output = Command::new(gh)
        .env("PATH", env_path::augmented_path_env())
        .args(["auth", "token"])
        .output()
        .map_err(|err| PgError::Auth(format!("Could not run gh CLI: {err}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PgError::Auth(format!(
            "gh auth token failed ({}): {}",
            output.status,
            stderr.trim()
        )));
    }

    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() {
        return Err(PgError::Auth("gh CLI returned an empty token".into()));
    }
    Ok(token)
}

#[derive(Deserialize)]
struct RawDeviceCodeResponse {
    device_code: Option<String>,
    user_code: Option<String>,
    verification_uri: Option<String>,
    expires_in: Option<u64>,
    interval: Option<u64>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct RawDevicePollResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Starts GitHub OAuth Device Flow for the given OAuth App / GitHub App client ID.
///
/// # Errors
/// Returns `PgError::Auth` or `PgError::Http` if GitHub rejects or fails the request.
pub async fn start_device_flow(
    client: &Client,
    client_id: &str,
    oauth_base_url: Option<&str>,
) -> PgResult<DeviceCodeResponse> {
    let cid = client_id.trim();
    if cid.is_empty() {
        return Err(PgError::Auth(
            "No GitHub OAuth Client ID configured. Set it in Settings or use gh CLI / PAT sign-in."
                .into(),
        ));
    }

    let base = oauth_base_url
        .unwrap_or(DEFAULT_OAUTH_BASE)
        .trim_end_matches('/');
    let resp = client
        .post(format!("{base}/login/device/code"))
        .header("Accept", "application/json")
        .form(&[("client_id", cid), ("scope", "public_repo read:user")])
        .send()
        .await?;

    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(PgError::Auth(format!(
            "GitHub device flow request failed ({status}): {body}"
        )));
    }

    let parsed: RawDeviceCodeResponse = serde_json::from_str(&body)?;
    if let (Some(device_code), Some(user_code), Some(verification_uri)) = (
        parsed.device_code,
        parsed.user_code,
        parsed.verification_uri,
    ) {
        return Ok(DeviceCodeResponse {
            device_code,
            user_code,
            verification_uri,
            expires_in: parsed.expires_in.unwrap_or(900),
            interval: parsed.interval.unwrap_or(5),
        });
    }

    Err(PgError::Auth(parsed.error_description.unwrap_or_else(
        || {
            "GitHub did not return a device code. Verify Device Flow is enabled on your OAuth App."
                .into()
        },
    )))
}

/// Polls GitHub OAuth Device Flow once for authorization completion.
///
/// # Errors
/// Returns `PgError::Auth` or `PgError::Http` on unexpected failures.
pub async fn poll_device_flow(
    client: &Client,
    client_id: &str,
    device_code: &str,
    oauth_base_url: Option<&str>,
) -> PgResult<DevicePollResult> {
    let base = oauth_base_url
        .unwrap_or(DEFAULT_OAUTH_BASE)
        .trim_end_matches('/');
    let resp = client
        .post(format!("{base}/login/oauth/access_token"))
        .header("Accept", "application/json")
        .form(&[
            ("client_id", client_id.trim()),
            ("device_code", device_code.trim()),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .await?;

    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(PgError::Auth(format!(
            "GitHub token poll failed ({status}): {body}"
        )));
    }

    let parsed: RawDevicePollResponse = serde_json::from_str(&body)?;
    if let Some(access_token) = parsed.access_token {
        return Ok(DevicePollResult::Authorized { access_token });
    }

    match parsed.error.as_deref() {
        Some("authorization_pending") => Ok(DevicePollResult::Pending),
        Some("slow_down") => Ok(DevicePollResult::SlowDown),
        Some("expired_token") => Ok(DevicePollResult::Expired),
        Some("access_denied") => Ok(DevicePollResult::Denied),
        Some(other) => Err(PgError::Auth(format!(
            "{other}: {}",
            parsed.error_description.unwrap_or_default()
        ))),
        None => Err(PgError::Auth("Unexpected empty OAuth response".into())),
    }
}

/// Resolves the configured OAuth client ID from settings or build/runtime environment.
#[must_use]
pub fn resolve_oauth_client_id(settings_client_id: &str) -> String {
    let trimmed = settings_client_id.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if let Ok(env_id) = std::env::var("PROVING_GROUND_GITHUB_CLIENT_ID") {
        let trimmed = env_id.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    option_env!("PROVING_GROUND_GITHUB_CLIENT_ID")
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn fallback_token_file_round_trip() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join(".github_token");
        let mgr = AuthManager::with_fallback_only(path.clone());
        mgr.write_fallback_file("ghp_test_token").expect("write");
        let raw = fs::read_to_string(&path).expect("read");
        assert_eq!(raw, "ghp_test_token");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        mgr.remove_fallback_file();
        assert!(!path.exists());
    }
}
