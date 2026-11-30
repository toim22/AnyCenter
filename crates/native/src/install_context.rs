//! Installed-app discovery (ArtCraft `msi_context`): Windows Uninstall keys in HKCU and
//! HKLM (64- and 32-bit views), matched by Inno Setup `AppId` first and `DisplayName` second,
//! plus AnyCenter's own ledger for portable installs. The hive tells the install scope.

use std::path::{Path, PathBuf};

use anycenter_catalog::{AppDef, Manifest, PackageKind, Scope};

#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub version: String,
    pub kind: PackageKind,
    pub scope: Scope,
    pub location: PathBuf,
    pub exe: Option<PathBuf>,
    pub display_name: String,
    pub publisher: String,
    pub uninstall: Option<String>,
    pub quiet_uninstall: Option<String>,
    /// Installed by AnyCenter as a portable ZIP (ledger record).
    pub from_ledger: bool,
    /// Installed both for this account and for everyone.
    pub both_scopes: bool,
}

#[derive(Debug, Clone)]
pub struct UninstallEntry {
    pub key: String,
    pub scope: Scope,
    pub display_name: String,
    pub version: String,
    pub publisher: String,
    pub location: String,
    pub icon: String,
    pub uninstall: String,
    pub quiet_uninstall: String,
}

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

#[cfg(windows)]
pub fn uninstall_entries() -> Vec<UninstallEntry> {
    use winreg::enums::*;
    use winreg::RegKey;

    let mut out = Vec::new();
    let views: [(winreg::HKEY, u32, Scope); 3] = [
        (HKEY_CURRENT_USER, 0, Scope::User),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, Scope::Machine),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, Scope::Machine),
    ];
    for (hive, view, scope) in views {
        let Ok(root) = RegKey::predef(hive).open_subkey_with_flags(UNINSTALL, KEY_READ | view) else {
            continue;
        };
        for name in root.enum_keys().flatten() {
            let Ok(k) = root.open_subkey_with_flags(&name, KEY_READ | view) else { continue };
            let s = |v: &str| k.get_value::<String, _>(v).unwrap_or_default();
            let display_name = s("DisplayName");
            if display_name.is_empty() {
                continue;
            }
            let e = UninstallEntry {
                key: name.clone(),
                scope,
                display_name,
                version: s("DisplayVersion"),
                publisher: s("Publisher"),
                location: s("InstallLocation"),
                icon: s("DisplayIcon"),
                uninstall: s("UninstallString"),
                quiet_uninstall: s("QuietUninstallString"),
            };
            // The two HKLM views can alias the same key on some systems.
            if !out.iter().any(|o: &UninstallEntry| o.key == e.key && o.scope == e.scope) {
                out.push(e);
            }
        }
    }
    out
}

#[cfg(not(windows))]
pub fn uninstall_entries() -> Vec<UninstallEntry> {
    Vec::new()
}

fn name_matches(display: &str, names: &[String]) -> bool {
    let d = display.trim().to_ascii_lowercase();
    names.iter().any(|n| {
        let n = n.to_ascii_lowercase();
        d == n
            || d.strip_prefix(&n).is_some_and(|rest| {
                let rest = rest.trim_start();
                // "AnyVector 0.7.0" / "AnyVector version 0.7.0" / "AnyVector (x64)"
                rest.starts_with(|c: char| c.is_ascii_digit())
                    || rest.starts_with("version")
                    || rest.starts_with('(')
            })
    })
}

/// Executable path from `DisplayIcon` (`"C:\x\app.exe",0`).
pub fn icon_to_exe(icon: &str) -> Option<PathBuf> {
    let s = icon.trim();
    let s = match s.rfind(',') {
        Some(i) if s[i + 1..].trim().parse::<i32>().is_ok() => &s[..i],
        _ => s,
    };
    let s = s.trim().trim_matches('"');
    s.to_ascii_lowercase().ends_with(".exe").then(|| PathBuf::from(s))
}

fn entry_to_installed(app: &AppDef, e: &UninstallEntry) -> Installed {
    let kind = if e.uninstall.to_ascii_lowercase().contains("msiexec") {
        PackageKind::Msi
    } else {
        PackageKind::InnoSetup
    };
    let location = PathBuf::from(e.location.trim().trim_matches('"'));
    let exe = icon_to_exe(&e.icon)
        .filter(|p| p.exists())
        .or_else(|| (!app.exe.is_empty()).then(|| location.join(&app.exe)).filter(|p| p.exists()));
    let mut version = e.version.trim().to_string();
    if version.is_empty() {
        version = exe.as_deref().and_then(crate::process::file_version).unwrap_or_default();
    }
    Installed {
        version,
        kind,
        scope: e.scope,
        location,
        exe,
        display_name: e.display_name.clone(),
        publisher: e.publisher.clone(),
        uninstall: Some(e.uninstall.clone()).filter(|s| !s.is_empty()),
        quiet_uninstall: Some(e.quiet_uninstall.clone()).filter(|s| !s.is_empty()),
        from_ledger: false,
        both_scopes: false,
    }
}

/// Find how (and whether) `app` is installed.
pub fn detect(app: &AppDef, entries: &[UninstallEntry], ledger: &Manifest) -> Option<Installed> {
    let by_id: Vec<&UninstallEntry> = match &app.inno_app_id {
        Some(id) => {
            let key = format!("{id}_is1");
            entries.iter().filter(|e| e.key.eq_ignore_ascii_case(&key)).collect()
        }
        None => Vec::new(),
    };
    let matches: Vec<&UninstallEntry> = if by_id.is_empty() {
        let names = app.all_names();
        entries.iter().filter(|e| name_matches(&e.display_name, &names)).collect()
    } else {
        by_id
    };

    let mut best: Option<Installed> = None;
    let mut scopes = Vec::new();
    for e in &matches {
        scopes.push(e.scope);
        let cand = entry_to_installed(app, e);
        best = Some(match best {
            Some(b) if !anycenter_catalog::version::is_newer(&cand.version, &b.version) => b,
            _ => cand,
        });
    }
    if let Some(b) = best.as_mut() {
        b.both_scopes = scopes.contains(&Scope::User) && scopes.contains(&Scope::Machine);
    }

    if let Some(rec) = ledger.apps.get(&app.slug) {
        if rec.path.exists() {
            let exe = Some(rec.path.join(&app.exe)).filter(|p| p.exists());
            let portable = Installed {
                version: rec.version.clone(),
                kind: rec.kind,
                scope: if rec.needs_root { Scope::Machine } else { Scope::User },
                location: rec.path.clone(),
                exe,
                display_name: app.name.clone(),
                publisher: String::new(),
                uninstall: None,
                quiet_uninstall: None,
                from_ledger: true,
                both_scopes: false,
            };
            best = match best {
                Some(b) if !anycenter_catalog::version::is_newer(&portable.version, &b.version) => Some(b),
                _ => Some(portable),
            };
        }
    }
    best
}

/// Is AnyCenter itself running from its Inno Setup installation? Returns the scope.
pub fn launcher_install_scope(entries: &[UninstallEntry], exe_dir: &Path) -> Option<Scope> {
    let key = format!("{}_is1", anycenter_catalog::LAUNCHER_INNO_APP_ID);
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
    entries
        .iter()
        .find(|e| e.key.eq_ignore_ascii_case(&key) && norm(Path::new(e.location.trim_matches('"'))) == norm(exe_dir))
        .map(|e| e.scope)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let n = vec!["AnyCapture".to_string(), "Snapnab".to_string()];
        assert!(name_matches("AnyCapture", &n));
        assert!(name_matches("Snapnab 0.4.1", &n));
        assert!(!name_matches("AnyCapture Helper", &n));
        assert!(!name_matches("AnyFont", &n));
    }

    #[test]
    fn icons() {
        assert_eq!(icon_to_exe("\"C:\\a b\\x.exe\",0"), Some(PathBuf::from("C:\\a b\\x.exe")));
        assert_eq!(icon_to_exe("C:\\x.exe"), Some(PathBuf::from("C:\\x.exe")));
        assert_eq!(icon_to_exe("C:\\x.ico"), None);
    }

    #[test]
    fn detects_by_app_id_then_scope() {
        let app = anycenter_catalog::builtin_catalog().into_iter().find(|a| a.slug == "anyvector").unwrap();
        let e = UninstallEntry {
            key: "{6B1E3E52-7C4D-4E0B-9A3F-2B8E5D7C1A90}_is1".into(),
            scope: Scope::User,
            display_name: "AnyVector".into(),
            version: "0.7.0".into(),
            publisher: "AnyVector Team".into(),
            location: "C:\\nowhere\\".into(),
            icon: String::new(),
            uninstall: "\"C:\\nowhere\\unins000.exe\"".into(),
            quiet_uninstall: String::new(),
        };
        let i = detect(&app, &[e], &Manifest::default()).unwrap();
        assert_eq!(i.version, "0.7.0");
        assert_eq!(i.kind, PackageKind::InnoSetup);
        assert_eq!(i.scope, Scope::User);
    }
}
