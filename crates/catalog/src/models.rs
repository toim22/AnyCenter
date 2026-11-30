//! Data models. Field order and semantics follow the ArtCraft Launcher `Settings`,
//! `Release`/`Asset`, `Manifest`/`Record` and `Throttle` shapes, adapted to the Any Suite.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::apps::AppDef;

// ---------------------------------------------------------------------------
// Enums
// ---------------------------------------------------------------------------

/// Package formats AnyCenter understands. Windows ships `InnoSetup`, `Msi` and `PortableZip`;
/// the rest are recognised so Linux assets are never picked on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PackageKind {
    InnoSetup,
    Msi,
    PortableZip,
    Dmg,
    AppImage,
    Deb,
    Rpm,
    TarGz,
}

impl PackageKind {
    pub fn label(self) -> &'static str {
        match self {
            PackageKind::InnoSetup => "Installer (.exe)",
            PackageKind::Msi => "Installer (.msi)",
            PackageKind::PortableZip => "Portable (.zip)",
            PackageKind::Dmg => "Disk image (.dmg)",
            PackageKind::AppImage => "AppImage",
            PackageKind::Deb => "Debian package (.deb)",
            PackageKind::Rpm => "RPM package (.rpm)",
            PackageKind::TarGz => "Tarball (.tar.gz)",
        }
    }
    pub fn is_windows(self) -> bool {
        matches!(self, PackageKind::InnoSetup | PackageKind::Msi | PackageKind::PortableZip)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Os {
    Windows,
    Linux,
    MacOs,
    FreeBsd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arch {
    X64,
    X86,
    Arm64,
}

impl Arch {
    pub fn current() -> Arch {
        let a = std::env::var("PROCESSOR_ARCHITEW6432")
            .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
            .unwrap_or_default()
            .to_ascii_uppercase();
        match a.as_str() {
            "ARM64" => Arch::Arm64,
            "X86" => Arch::X86,
            _ => Arch::X64,
        }
    }
    pub fn token(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::X86 => "x86",
            Arch::Arm64 => "arm64",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum VersionTrack {
    #[default]
    Stable,
    /// Include pre-releases for this app.
    Preview,
    /// Stay on the version in `pinned_versions`.
    Pinned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Grid,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Filter {
    #[default]
    All,
    Installed,
    Updates,
    NotInstalled,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Suite,
    Name,
    Status,
    Released,
    Frequent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CheckEvery {
    Hour,
    #[default]
    FourHours,
    Day,
    Never,
}

impl CheckEvery {
    pub fn seconds(self) -> Option<u64> {
        match self {
            CheckEvery::Hour => Some(3600),
            CheckEvery::FourHours => Some(4 * 3600),
            CheckEvery::Day => Some(24 * 3600),
            CheckEvery::Never => None,
        }
    }
}

/// Install scope (Inno Setup `/CURRENTUSER` vs `/ALLUSERS`, MSI per-user vs per-machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Scope {
    #[default]
    User,
    Machine,
}

// ---------------------------------------------------------------------------
// Settings (`app.ron` → "settings")
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallLocations {
    /// Root for portable installs; `None` = `%LOCALAPPDATA%\Programs`.
    pub root: Option<PathBuf>,
    pub per_app: BTreeMap<String, PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub install_locations: InstallLocations,
    pub view: ViewMode,
    pub filter: Filter,
    pub sort: SortKey,
    pub sort_descending: bool,
    pub theme: ThemeChoice,
    /// BCP-47 code or `auto`.
    pub language: String,
    pub close_to_tray: bool,
    pub start_at_login: bool,
    pub check_every: CheckEvery,
    pub auto_update: bool,
    pub notify: bool,
    pub prereleases: bool,
    /// Per-app track.
    pub versions: BTreeMap<String, VersionTrack>,
    /// Version an app is pinned to (when its track is `Pinned`).
    pub pinned_versions: BTreeMap<String, String>,
    pub launcher_version: VersionTrack,
    /// Preferred package kinds, best first. Empty = installer, then portable.
    pub preferred_kinds: Vec<PackageKind>,
    /// Install for everyone (UAC) instead of only this account, for new installs.
    pub install_for_all_users: bool,
    pub dismissed_notices: Vec<String>,
    /// Last version a toast was shown for, per app.
    pub notified: BTreeMap<String, String>,
    pub last_check: Option<u64>,
    pub hide_community_apps: bool,
    pub hidden: Vec<String>,
    pub tray_hint_shown: bool,
    pub launches: BTreeMap<String, u32>,
    pub last_launched: BTreeMap<String, u64>,
    pub pinned: Vec<String>,
    pub launch_flags: BTreeMap<String, String>,
    /// Delete downloaded installers after a successful install.
    pub clean_downloads: bool,
    /// Use the remote catalog from the AnyCenter repository.
    pub remote_catalog: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            install_locations: InstallLocations::default(),
            view: ViewMode::Grid,
            filter: Filter::All,
            sort: SortKey::Suite,
            sort_descending: false,
            theme: ThemeChoice::System,
            language: "auto".into(),
            close_to_tray: true,
            start_at_login: false,
            check_every: CheckEvery::FourHours,
            auto_update: false,
            notify: true,
            prereleases: false,
            versions: BTreeMap::new(),
            pinned_versions: BTreeMap::new(),
            launcher_version: VersionTrack::Stable,
            preferred_kinds: Vec::new(),
            install_for_all_users: false,
            dismissed_notices: Vec::new(),
            notified: BTreeMap::new(),
            last_check: None,
            hide_community_apps: false,
            hidden: Vec::new(),
            tray_hint_shown: false,
            launches: BTreeMap::new(),
            last_launched: BTreeMap::new(),
            pinned: Vec::new(),
            launch_flags: BTreeMap::new(),
            clean_downloads: true,
            remote_catalog: true,
        }
    }
}

impl Settings {
    pub fn track(&self, slug: &str) -> VersionTrack {
        self.versions.get(slug).copied().unwrap_or_default()
    }
    pub fn wants_prereleases(&self, slug: &str) -> bool {
        self.prereleases || self.track(slug) == VersionTrack::Preview
    }
    pub fn pinned_version(&self, slug: &str) -> Option<&str> {
        if self.track(slug) == VersionTrack::Pinned {
            self.pinned_versions.get(slug).map(|s| s.as_str())
        } else {
            None
        }
    }
    pub fn is_hidden(&self, slug: &str) -> bool {
        self.hidden.iter().any(|s| s == slug)
    }
    pub fn is_pinned(&self, slug: &str) -> bool {
        self.pinned.iter().any(|s| s == slug)
    }
    /// Drop references to apps that no longer exist.
    pub fn validate(&mut self, catalog: &[AppDef]) {
        let known = |s: &String| catalog.iter().any(|a| &a.slug == s);
        self.hidden.retain(known);
        self.pinned.retain(known);
        if self.language.trim().is_empty() {
            self.language = "auto".into();
        }
    }
}

// ---------------------------------------------------------------------------
// Releases
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub url: String,
    /// Lowercase hex SHA-256 when GitHub's `digest` or `SHA256SUMS.txt` publishes one.
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    /// Normalised semver-ish version (`v0.7.0-windows` → `0.7.0`).
    pub version: String,
    pub name: String,
    pub published_at: String,
    pub html_url: String,
    pub notes: String,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

/// An asset classified for this machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub asset: Asset,
    pub kind: PackageKind,
    pub os: Os,
    pub arch: Option<Arch>,
}

// ---------------------------------------------------------------------------
// Caches and state files
// ---------------------------------------------------------------------------

/// `releases.json`: ETag cache keyed by `owner/repo`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseCache {
    pub entries: BTreeMap<String, ReleaseCacheEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReleaseCacheEntry {
    pub etag: Option<String>,
    pub releases: Vec<Release>,
    pub fetched_at: u64,
}

/// `feed-throttle.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Throttle {
    pub not_before: u64,
    pub failures: u32,
    pub throttles: u32,
}

impl Throttle {
    /// Exponential backoff: 1 min · 2^failures, capped at 1 h.
    pub fn backoff_secs(failures: u32) -> u64 {
        (60u64 << failures.min(6)).min(3600)
    }
}

/// `installed.json`: what AnyCenter itself installed outside an installer (portable ZIPs).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub apps: BTreeMap<String, Record>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub kind: PackageKind,
    pub path: PathBuf,
    pub installed_at: u64,
    pub files: Vec<PathBuf>,
    pub needs_root: bool,
    pub version: String,
}

// ---------------------------------------------------------------------------
// Remote catalog (`catalog.json` in the AnyCenter repository)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteCatalog {
    pub schema: u32,
    pub apps: Vec<AppDef>,
    pub app_renames: Vec<Rename>,
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Rename {
    pub old_slug: String,
    pub new_slug: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Notice {
    pub id: String,
    /// `true` = alert (warning colour), `false` = announcement.
    pub alert: bool,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
    /// Only show to launchers older than this version (e.g. "please update").
    pub below_version: Option<String>,
}

/// Merge the remote catalog into the built-in one (remote wins per slug).
pub fn merge_catalog(builtin: Vec<AppDef>, remote: Option<&RemoteCatalog>) -> Vec<AppDef> {
    let mut out = builtin;
    if let Some(r) = remote {
        for app in &r.apps {
            if app.slug.is_empty() || app.repo.is_empty() || app.name.is_empty() {
                continue;
            }
            match out.iter_mut().find(|a| a.slug == app.slug) {
                Some(existing) => {
                    // A catalog.json without keywords keeps the built-in ones.
                    let keywords = std::mem::take(&mut existing.keywords);
                    *existing = app.clone();
                    if existing.keywords.is_empty() {
                        existing.keywords = keywords;
                    }
                }
                None => out.push(app.clone()),
            }
        }
    }
    out.sort_by_key(|a| (a.order, a.name.to_lowercase()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_tolerate_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"close_to_tray":false}"#).unwrap();
        assert!(!s.close_to_tray);
        assert_eq!(s.language, "auto");
    }

    #[test]
    fn backoff_caps() {
        assert_eq!(Throttle::backoff_secs(0), 60);
        assert_eq!(Throttle::backoff_secs(20), 3600);
    }

    #[test]
    fn remote_catalog_overrides_and_adds() {
        let remote = RemoteCatalog {
            apps: vec![
                AppDef { slug: "anyfont".into(), name: "AnyFont 2".into(), repo: "x/y".into(), ..Default::default() },
                AppDef { slug: "new".into(), name: "New".into(), repo: "x/new".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let merged = merge_catalog(crate::builtin_catalog(), Some(&remote));
        assert!(merged.iter().any(|a| a.name == "AnyFont 2"));
        assert!(merged.iter().any(|a| a.slug == "new"));
    }
}
