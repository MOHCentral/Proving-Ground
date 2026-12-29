// SPDX-License-Identifier: GPL-3.0-only

//! Error types shared across `pg-core` and the Tauri shell.

use thiserror::Error;

pub type PgResult<T> = Result<T, PgError>;

#[derive(Debug, Error)]
pub enum PgError {
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Authentication required: {0}")]
    Auth(String),

    #[error("GitHub API error ({status}): {message}")]
    GitHubApi { status: u16, message: String },

    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Artifact error: {0}")]
    Artifact(String),

    #[error("Build error: {0}")]
    Build(String),

    #[error("Build cancelled")]
    Cancelled,

    #[error("Game assets invalid: {0}")]
    Assets(String),

    #[error("Process launch error: {0}")]
    Launch(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Zip archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
}
