//! Two-root on-disk layout (ArtCraft `portable_root()` / `settings_path()` / `cache_path()`):
//!
//! ```text
//! ROOT_STATE = portable.txt next to the exe ? <exe_dir>\AnyCenterData : %APPDATA%\io.github.toim22.anycenter
//! ROOT_DATA  = portable ? <exe_dir>\AnyCenterData : %LOCALAPPDATA%\AnyCenter
//!
//! ROOT_STATE\data\app.ron                 settings + egui memory + window geometry
//! ROOT_DATA\.instance-token               single-instance secret (64 hex chars)
//! ROOT_DATA\catalog.json                  remote catalog cache
//! ROOT_DATA\releases.json                 GitHub release cache (ETag)
//! ROOT_DATA\feed-throttle.json            backoff state
//! ROOT_DATA\installed.json                ledger of portable installs
//! ROOT_DATA\self-update.txt / -done / -error
//! ROOT_DATA\downloads\                    installers, .part files, installer logs
//! ROOT_DATA\launcher-update-helper\       staged helper copy
//! ROOT_DATA\logs\anycenter.log (+.1, .2)
//! ```

use std::path::{Path, PathBuf};

use crate::{LAUNCHER_APP_ID, LAUNCHER_NAME};

pub const PORTABLE_MARKER: &str = "portable.txt";
pub const PORTABLE_DIR: &str = "AnyCenterData";

#[derive(Debug, Clone)]
pub struct Roots {
    pub state: PathBuf,
    pub data: PathBuf,
    pub portable: bool,
}

/// `<exe_dir>\AnyCenterData` when `portable.txt` (a regular file) sits beside the executable.
pub fn portable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let meta = std::fs::metadata(dir.join(PORTABLE_MARKER)).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(dir.join(PORTABLE_DIR))
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

impl Roots {
    pub fn resolve() -> Roots {
        if let Some(p) = portable_root() {
            return Roots { state: p.clone(), data: p, portable: true };
        }
        let appdata = env_dir("APPDATA").unwrap_or_else(|| PathBuf::from("."));
        let local = env_dir("LOCALAPPDATA").unwrap_or_else(|| appdata.clone());
        Roots {
            state: appdata.join(LAUNCHER_APP_ID),
            data: local.join(LAUNCHER_NAME),
            portable: false,
        }
    }

    /// For tests.
    pub fn at(dir: &Path) -> Roots {
        Roots { state: dir.join("state"), data: dir.join("data"), portable: true }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [self.settings_dir(), self.logs(), self.downloads(), self.update_helper_dir()] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }

    pub fn settings_dir(&self) -> PathBuf {
        self.state.join("data")
    }
    pub fn settings_file(&self) -> PathBuf {
        self.settings_dir().join("app.ron")
    }
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }
    pub fn log_file(&self) -> PathBuf {
        self.logs().join("anycenter.log")
    }
    pub fn downloads(&self) -> PathBuf {
        self.data.join("downloads")
    }
    pub fn update_helper_dir(&self) -> PathBuf {
        self.data.join("launcher-update-helper")
    }
    pub fn instance_token(&self) -> PathBuf {
        self.data.join(".instance-token")
    }
    pub fn catalog_cache(&self) -> PathBuf {
        self.data.join("catalog.json")
    }
    pub fn releases_cache(&self) -> PathBuf {
        self.data.join("releases.json")
    }
    pub fn throttle(&self) -> PathBuf {
        self.data.join("feed-throttle.json")
    }
    pub fn ledger(&self) -> PathBuf {
        self.data.join("installed.json")
    }
    pub fn self_update_state(&self) -> PathBuf {
        self.data.join("self-update.txt")
    }
    pub fn self_update_done(&self) -> PathBuf {
        self.data.join("self-update-done.txt")
    }
    pub fn self_update_error(&self) -> PathBuf {
        self.data.join("self-update-error.txt")
    }
    /// Default root for portable app installs.
    pub fn default_apps_root(&self) -> PathBuf {
        if self.portable {
            return self.data.join("apps");
        }
        env_dir("LOCALAPPDATA")
            .map(|p| p.join("Programs"))
            .unwrap_or_else(|| self.data.join("apps"))
    }
}

/// Write via a temp file + rename so a crash never leaves a half-written state file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    let mut last = None;
    for _ in 0..10 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

pub fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    write_atomic(path, &bytes)
}
