//! Install/update/uninstall orchestration: dispatch on package kind, keep the ledger of
//! portable installs, verify the result.

pub mod windows;

use std::path::{Path, PathBuf};

use anycenter_catalog::paths::{read_json, write_json};
use anycenter_catalog::{now, AppDef, Manifest, PackageKind, Record, Roots, Scope, Settings};

use crate::install_context::Installed;

pub fn load_ledger(roots: &Roots) -> Manifest {
    read_json(&roots.ledger())
}

pub fn save_ledger(roots: &Roots, m: &Manifest) {
    if let Err(e) = write_json(&roots.ledger(), m) {
        log::error!("couldn't save the install record: {e}");
    }
}

/// Where a portable copy of `app` goes.
pub fn portable_target(app: &AppDef, settings: &Settings, roots: &Roots, current: Option<&Installed>) -> PathBuf {
    if let Some(c) = current.filter(|c| c.from_ledger) {
        return c.location.clone();
    }
    if let Some(p) = settings.install_locations.per_app.get(&app.slug) {
        return p.clone();
    }
    settings
        .install_locations
        .root
        .clone()
        .unwrap_or_else(|| roots.default_apps_root())
        .join(&app.name)
}

pub struct InstallRequest<'a> {
    pub app: &'a AppDef,
    pub kind: PackageKind,
    pub version: &'a str,
    pub file: &'a Path,
    pub log: &'a Path,
    pub current: Option<&'a Installed>,
    pub settings: &'a Settings,
    pub roots: &'a Roots,
}

/// Run the installer for a downloaded package.
pub fn install(req: &InstallRequest<'_>) -> Result<PathBuf, String> {
    let scope = match req.current {
        Some(c) if !c.from_ledger => c.scope,
        _ if req.settings.install_for_all_users => Scope::Machine,
        _ => Scope::User,
    };
    match req.kind {
        PackageKind::InnoSetup => {
            // Inno keeps the previous folder on updates; a custom folder only matters at first install.
            let dir = match req.current {
                Some(c) if !c.from_ledger => None,
                _ => req.settings.install_locations.per_app.get(&req.app.slug).cloned(),
            };
            windows::run_inno_setup(req.file, scope, dir.as_deref(), req.log)?;
            Ok(req.current.map(|c| c.location.clone()).unwrap_or_default())
        }
        PackageKind::Msi => {
            windows::run_msi(req.file, scope, req.log)?;
            Ok(req.current.map(|c| c.location.clone()).unwrap_or_default())
        }
        PackageKind::PortableZip => {
            let target = portable_target(req.app, req.settings, req.roots, req.current);
            let files = windows::install_zip(req.file, &target, &req.app.exe)?;
            let mut ledger = load_ledger(req.roots);
            ledger.apps.insert(
                req.app.slug.clone(),
                Record {
                    kind: PackageKind::PortableZip,
                    path: target.clone(),
                    installed_at: now(),
                    files,
                    needs_root: false,
                    version: req.version.to_string(),
                },
            );
            save_ledger(req.roots, &ledger);
            Ok(target)
        }
        other => Err(format!("{} packages can't be installed on Windows", other.label())),
    }
}

pub fn uninstall(app: &AppDef, current: &Installed, roots: &Roots) -> Result<(), String> {
    if current.from_ledger {
        let mut ledger = load_ledger(roots);
        let files = ledger.apps.get(&app.slug).map(|r| r.files.clone()).unwrap_or_default();
        windows::remove_portable(&current.location, &files)?;
        ledger.apps.remove(&app.slug);
        save_ledger(roots, &ledger);
        return Ok(());
    }
    let uninstall = current
        .uninstall
        .as_deref()
        .ok_or_else(|| format!("{} has no uninstaller registered with Windows", app.name))?;
    windows::uninstall_registered(uninstall, current.quiet_uninstall.as_deref(), current.kind, current.scope)
}

/// Download file name: `{slug}-{version}-windows-{arch}-{original asset name}`.
pub fn download_name(app: &AppDef, version: &str, asset_name: &str) -> String {
    let clean: String = asset_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' })
        .collect();
    format!("{}-{}-{}", app.slug, version, clean)
}
