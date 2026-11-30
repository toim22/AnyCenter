//! Shared models for AnyCenter.
//!
//! * [`apps`]    – the compiled-in catalog (presentation only; versions come from GitHub),
//! * [`models`]  – settings, enums, releases/assets, install ledger, caches,
//! * [`paths`]   – the two-root on-disk layout (portable vs. `%APPDATA%` / `%LOCALAPPDATA%`),
//! * [`version`] – tag normalisation, asset classification and comparison.

pub mod apps;
pub mod models;
pub mod keywords;
pub mod paths;
pub mod search;
pub mod version;

pub use apps::{builtin_catalog, AppDef, Feature};
pub use models::*;
pub use paths::Roots;

/// Launcher identity.
pub const LAUNCHER_NAME: &str = "AnyCenter";
pub const LAUNCHER_SLUG: &str = "anycenter";
pub const LAUNCHER_APP_ID: &str = "io.github.toim22.anycenter";
pub const LAUNCHER_REPO: &str = "toim22/AnyCenter";
/// Inno Setup AppId of AnyCenter's own installer (registry key `{GUID}_is1`).
pub const LAUNCHER_INNO_APP_ID: &str = "{4E2B7C1A-9D3F-4A8B-B6E5-0C7D2F1A8E39}";
/// Remote catalog: new apps and notices are published by editing `catalog.json` in the repo.
pub const REMOTE_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/toim22/AnyCenter/main/catalog.json";
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Launcher version, overridable for testing self-updates.
pub fn launcher_version() -> String {
    std::env::var("ANYCENTER_PRETEND_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| LAUNCHER_VERSION.to_string())
}

/// Unix seconds now.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod catalog_file_tests {
    /// The `catalog.json` published at the repository root must stay readable by this build.
    #[test]
    fn repository_catalog_parses() {
        let c: crate::RemoteCatalog = serde_json::from_str(include_str!("../../../catalog.json")).expect("catalog.json");
        assert_eq!(c.schema, 1);
        for app in crate::builtin_catalog() {
            assert!(c.apps.iter().any(|a| a.slug == app.slug), "{} missing from catalog.json", app.slug);
        }
    }
}
