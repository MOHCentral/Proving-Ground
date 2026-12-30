// SPDX-License-Identifier: GPL-3.0-only

//! Application settings persistence and MOHAA game asset detection.

use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::error::{PgError, PgResult};

pub const DEFAULT_REPO_OWNER: &str = "MOHCentral";
pub const DEFAULT_REPO_NAME: &str = "openmohaa";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetGame {
    #[default]
    Base = 0,
    Spearhead = 1,
    Breakthrough = 2,
}

impl TargetGame {
    #[must_use]
    pub fn as_cvar_value(self) -> &'static str {
        match self {
            Self::Base => "0",
            Self::Spearhead => "1",
            Self::Breakthrough => "2",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Base => "Allied Assault",
            Self::Spearhead => "Spearhead",
            Self::Breakthrough => "Breakthrough",
        }
    }

    #[must_use]
    pub fn default_map(self) -> &'static str {
        match self {
            Self::Base => "dm/mohdm1",
            Self::Spearhead => "dm/mp_bahnhof_dm",
            Self::Breakthrough => "dm/mp_bologna_dm",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct AppSettings {
    pub remote: crate::remote::RemoteSettings,
    pub repo_owner: String,
    pub repo_name: String,
    pub mohaa_assets_dir: String,
    pub cache_dir: String,
    pub local_repo_override: String,
    pub github_client_id: String,
    pub theme: ThemeMode,
    pub default_target_game: TargetGame,
    pub default_map: String,
    pub default_gametype: u8,
    pub default_no_sound: bool,
    pub default_start_minimized: bool,
    pub default_server_only_build: bool,
    pub extra_server_cvars: String,
    pub extra_client_cvars: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            remote: crate::remote::RemoteSettings::default(),
            repo_owner: DEFAULT_REPO_OWNER.to_string(),
            repo_name: DEFAULT_REPO_NAME.to_string(),
            mohaa_assets_dir: String::new(),
            cache_dir: default_cache_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            local_repo_override: String::new(),
            github_client_id: String::new(),
            theme: ThemeMode::Dark,
            default_target_game: TargetGame::Base,
            default_map: TargetGame::Base.default_map().to_string(),
            default_gametype: 1,
            default_no_sound: false,
            default_start_minimized: false,
            default_server_only_build: false,
            extra_server_cvars: String::new(),
            extra_client_cvars: String::new(),
        }
    }
}

impl AppSettings {
    /// Returns the resolved cache directory path.
    ///
    /// # Errors
    /// Returns `PgError::Config` if neither settings nor platform directories provide a path.
    pub fn resolved_cache_dir(&self) -> PgResult<PathBuf> {
        if !self.cache_dir.trim().is_empty() {
            return Ok(PathBuf::from(self.cache_dir.trim()));
        }
        default_cache_dir()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct AssetsInspection {
    pub path: String,
    pub valid: bool,
    pub has_base: bool,
    pub has_spearhead: bool,
    pub has_breakthrough: bool,
    pub base_pk3_count: usize,
    pub message: String,
}

/// Returns the platform configuration directory for Proving Ground.
///
/// # Errors
/// Returns `PgError::Config` if the operating system does not provide standard directories.
pub fn config_dir() -> PgResult<PathBuf> {
    ProjectDirs::from("org", "MOHCentral", "ProvingGround")
        .map(|dirs| dirs.config_dir().to_path_buf())
        .ok_or_else(|| PgError::Config("Could not determine platform config directory".into()))
}

/// Returns the platform cache directory for downloaded artifacts and local builds.
///
/// # Errors
/// Returns `PgError::Config` if the operating system does not provide standard directories.
pub fn default_cache_dir() -> PgResult<PathBuf> {
    ProjectDirs::from("org", "MOHCentral", "ProvingGround")
        .map(|dirs| dirs.cache_dir().to_path_buf())
        .ok_or_else(|| PgError::Config("Could not determine platform cache directory".into()))
}

/// Loads settings from disk, returning defaults if the file does not exist yet.
///
/// # Errors
/// Returns `PgError::Io`, `PgError::Json`, or `PgError::Config` if reading or parsing fails.
pub fn load_settings() -> PgResult<AppSettings> {
    let dir = config_dir()?;
    load_settings_from(&dir.join("settings.json"))
}

/// Loads settings from an explicit file path.
///
/// # Errors
/// Returns `PgError::Io` or `PgError::Json` if reading or parsing fails.
pub fn load_settings_from(path: &Path) -> PgResult<AppSettings> {
    if !path.exists() {
        let mut defaults = AppSettings::default();
        if let Some(detected) = detect_mohaa_assets() {
            defaults.mohaa_assets_dir = detected.to_string_lossy().into_owned();
        }
        return Ok(defaults);
    }
    let raw = fs::read_to_string(path)?;
    let mut settings: AppSettings = serde_json::from_str(&raw)?;
    if settings.repo_owner.trim().is_empty() {
        settings.repo_owner = DEFAULT_REPO_OWNER.to_string();
    }
    if settings.repo_name.trim().is_empty() {
        settings.repo_name = DEFAULT_REPO_NAME.to_string();
    }
    Ok(settings)
}

/// Saves settings to the platform configuration directory.
///
/// # Errors
/// Returns `PgError::Config`, `PgError::Io`, or `PgError::Json` if saving fails.
pub fn save_settings(settings: &AppSettings) -> PgResult<()> {
    let dir = config_dir()?;
    save_settings_to(&dir.join("settings.json"), settings)
}

/// Saves settings to an explicit file path.
///
/// # Errors
/// Returns `PgError::Io` or `PgError::Json` if saving fails.
pub fn save_settings_to(path: &Path, settings: &AppSettings) -> PgResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    fs::write(path, json)?;
    Ok(())
}

/// Counts `.pk3` files directly inside `dir` (case-insensitive extension).
fn count_pk3_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            entry.path().is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pk3"))
        })
        .count()
}

/// Inspects a candidate MOHAA assets folder for `main/`, `mainta/`, and `maintt/`.
#[must_use]
pub fn inspect_assets_dir(raw_path: &str) -> AssetsInspection {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return AssetsInspection {
            path: String::new(),
            valid: false,
            has_base: false,
            has_spearhead: false,
            has_breakthrough: false,
            base_pk3_count: 0,
            message: "No game assets folder selected yet. Choose the folder containing main/."
                .to_string(),
        };
    }

    let path = Path::new(trimmed);
    if !path.is_dir() {
        return AssetsInspection {
            path: trimmed.to_string(),
            valid: false,
            has_base: false,
            has_spearhead: false,
            has_breakthrough: false,
            base_pk3_count: 0,
            message: "Folder does not exist on disk.".to_string(),
        };
    }

    let base_pk3_count = count_pk3_files(&path.join("main"));
    let spearhead_count = count_pk3_files(&path.join("mainta"));
    let breakthrough_count = count_pk3_files(&path.join("maintt"));
    let has_base = base_pk3_count > 0;
    let has_spearhead = spearhead_count > 0;
    let has_breakthrough = breakthrough_count > 0;

    let message = if has_base {
        let mut games = vec![format!("Allied Assault ({base_pk3_count} pk3)")];
        if has_spearhead {
            games.push(format!("Spearhead ({spearhead_count} pk3)"));
        }
        if has_breakthrough {
            games.push(format!("Breakthrough ({breakthrough_count} pk3)"));
        }
        format!("Ready: {}", games.join(", "))
    } else {
        "No .pk3 archives found inside main/. Select the parent game folder that contains main/."
            .to_string()
    };

    AssetsInspection {
        path: trimmed.to_string(),
        valid: has_base,
        has_base,
        has_spearhead,
        has_breakthrough,
        base_pk3_count,
        message,
    }
}

/// Scans common OS-specific installation paths for existing MOHAA/OpenMoHAA assets.
#[must_use]
pub fn detect_mohaa_assets() -> Option<PathBuf> {
    let mut candidates = Vec::new();

    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(home);
        candidates.push(home_path.join("Library/Application Support/openmohaa"));
        candidates.push(home_path.join("Games/MOHAA"));
        candidates.push(home_path.join("Applications/MOHAA"));
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(home) = std::env::var("HOME") {
            let home_path = PathBuf::from(home);
            candidates.push(home_path.join(".local/share/openmohaa"));
            candidates.push(home_path.join("Games/MOHAA"));
            candidates.push(home_path.join("games/mohaa"));
        }
        candidates.push(PathBuf::from("/usr/share/games/openmohaa"));
        candidates.push(PathBuf::from("/opt/openmohaa"));
    }

    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\EA GAMES\MOHAA"));
        candidates.push(PathBuf::from(r"C:\Program Files\EA GAMES\MOHAA"));
        candidates.push(PathBuf::from(
            r"C:\GOG Games\Medal of Honor - Allied Assault",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Medal of Honor Allied Assault",
        ));
        candidates.push(PathBuf::from(r"C:\Games\MOHAA"));
        if let Ok(appdata) = std::env::var("APPDATA") {
            candidates.push(PathBuf::from(appdata).join("openmohaa"));
        }
    }

    candidates
        .into_iter()
        .find(|p| count_pk3_files(&p.join("main")) > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn settings_round_trip() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        let settings = AppSettings {
            repo_owner: "MOHCentral".into(),
            repo_name: "openmohaa".into(),
            mohaa_assets_dir: "/games/mohaa".into(),
            cache_dir: "/tmp/pg-cache".into(),
            theme: ThemeMode::Light,
            default_no_sound: true,
            default_start_minimized: true,
            ..AppSettings::default()
        };
        save_settings_to(&path, &settings).expect("save");
        let loaded = load_settings_from(&path).expect("load");
        assert_eq!(loaded, settings);
    }

    #[test]
    fn inspect_assets_detects_expansions() {
        let dir = tempdir().expect("tempdir");
        let main = dir.path().join("main");
        let mainta = dir.path().join("mainta");
        fs::create_dir_all(&main).expect("mkdir main");
        fs::create_dir_all(&mainta).expect("mkdir mainta");
        fs::write(main.join("Pak0.pk3"), b"fake").expect("write pk3");
        fs::write(main.join("pak1.PK3"), b"fake").expect("write PK3");
        fs::write(mainta.join("Pak0.pk3"), b"fake").expect("write ta pk3");

        let info = inspect_assets_dir(&dir.path().to_string_lossy());
        assert!(info.valid);
        assert!(info.has_base);
        assert!(info.has_spearhead);
        assert!(!info.has_breakthrough);
        assert_eq!(info.base_pk3_count, 2);
    }

    #[test]
    fn inspect_assets_rejects_empty_folder() {
        let dir = tempdir().expect("tempdir");
        let info = inspect_assets_dir(&dir.path().to_string_lossy());
        assert!(!info.valid);
        assert!(!info.has_base);
    }
}
