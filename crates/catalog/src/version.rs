//! Version normalisation, comparison and asset classification (ArtCraft §5–§7: tags are
//! normalised by stripping a leading `v`, an `<app>-` prefix and platform suffixes; assets
//! without server-side platform data are classified from their file names).

use std::cmp::Ordering;

use crate::models::{Arch, Asset, Candidate, Os, PackageKind, Release};

const PLATFORM_SUFFIXES: &[&str] = &[
    "-windows", "-win64", "-win", "-linux", "-macos", "-mac", "-darwin", "-freebsd",
];

/// `v0.7.0-windows` → `0.7.0`, `anyvector-v1.2` → `1.2`, `0.5.1` → `0.5.1`.
pub fn normalize_tag(tag: &str) -> String {
    let mut t = tag.trim().to_string();
    // Drop an `<name>-` prefix in front of the version.
    if let Some(pos) = t.find(|c: char| c.is_ascii_digit()) {
        let prefix = &t[..pos];
        if prefix.ends_with("-v") || prefix.ends_with("-") || prefix.ends_with("_v") {
            t = t[pos..].to_string();
        }
    }
    let mut t = t.trim_start_matches(['v', 'V']).to_string();
    let lower = t.to_ascii_lowercase();
    for s in PLATFORM_SUFFIXES {
        if lower.ends_with(s) {
            t.truncate(t.len() - s.len());
            break;
        }
    }
    t
}

/// Which OS a tag is dedicated to (`v0.1.1-linux` → Linux). `None` = all platforms.
pub fn tag_os(tag: &str) -> Option<Os> {
    let l = tag.to_ascii_lowercase();
    if l.ends_with("-linux") {
        Some(Os::Linux)
    } else if l.ends_with("-macos") || l.ends_with("-mac") || l.ends_with("-darwin") {
        Some(Os::MacOs)
    } else if l.ends_with("-freebsd") {
        Some(Os::FreeBsd)
    } else if l.ends_with("-windows") || l.ends_with("-win") || l.ends_with("-win64") {
        Some(Os::Windows)
    } else {
        None
    }
}

/// Lenient semver: `0.6` → `0.6.0`, `1` → `1.0.0`, keeps pre-release/build parts.
pub fn parse(v: &str) -> Option<semver::Version> {
    let v = normalize_tag(v);
    if let Ok(s) = semver::Version::parse(&v) {
        return Some(s);
    }
    let (core, rest) = match v.find(['-', '+']) {
        Some(i) => (&v[..i], &v[i..]),
        None => (v.as_str(), ""),
    };
    let mut parts: Vec<&str> = core.split('.').collect();
    if parts.is_empty() || parts.len() > 4 || parts.iter().any(|p| p.parse::<u64>().is_err()) {
        return None;
    }
    parts.truncate(3);
    while parts.len() < 3 {
        parts.push("0");
    }
    semver::Version::parse(&format!("{}{}", parts.join("."), rest)).ok()
}

/// Compare two versions; unparsable versions sort lowest and fall back to string order.
pub fn compare(a: &str, b: &str) -> Ordering {
    match (parse(a), parse(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

pub fn is_newer(candidate: &str, installed: &str) -> bool {
    compare(candidate, installed) == Ordering::Greater
}

/// Equal ignoring a 4th `.0` component (`0.5.1.0` from a file version == `0.5.1`).
pub fn same(a: &str, b: &str) -> bool {
    compare(a, b) == Ordering::Equal
}

fn tokens(name: &str) -> Vec<String> {
    name.to_ascii_lowercase()
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// Classify a release asset by its file name.
pub fn classify(asset: &Asset) -> Option<Candidate> {
    let lower = asset.name.to_ascii_lowercase();
    let toks = tokens(&asset.name);
    let has = |t: &str| toks.iter().any(|x| x == t);

    let kind = if lower.ends_with(".msi") {
        PackageKind::Msi
    } else if lower.ends_with(".exe") {
        if has("setup") || has("installer") || has("install") {
            PackageKind::InnoSetup
        } else {
            return None; // bare executables are not install packages
        }
    } else if lower.ends_with(".zip") {
        PackageKind::PortableZip
    } else if lower.ends_with(".appimage") {
        PackageKind::AppImage
    } else if lower.ends_with(".deb") {
        PackageKind::Deb
    } else if lower.ends_with(".rpm") {
        PackageKind::Rpm
    } else if lower.ends_with(".dmg") {
        PackageKind::Dmg
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        PackageKind::TarGz
    } else {
        return None;
    };

    let os = if has("linux") {
        Os::Linux
    } else if has("macos") || has("darwin") || has("mac") || has("osx") {
        Os::MacOs
    } else if has("freebsd") {
        Os::FreeBsd
    } else if has("windows") || has("win") || has("win64") || has("win32") || has("msvc") {
        Os::Windows
    } else {
        match kind {
            PackageKind::InnoSetup | PackageKind::Msi | PackageKind::PortableZip => Os::Windows,
            PackageKind::Dmg => Os::MacOs,
            _ => Os::Linux,
        }
    };

    let arch = if has("arm64") || has("aarch64") {
        Some(Arch::Arm64)
    } else if has("x64") || has("amd64") || has("x86_64") || has("win64") {
        Some(Arch::X64)
    } else if has("x86") || has("i686") || has("i386") || has("win32") {
        Some(Arch::X86)
    } else {
        None
    };

    Some(Candidate { asset: asset.clone(), kind, os, arch })
}

/// How well an asset's arch fits this machine; `None` = cannot run.
fn arch_rank(asset: Option<Arch>, host: Arch) -> Option<u8> {
    match (asset, host) {
        (Some(a), h) if a == h => Some(0),
        (None, _) => Some(1),
        (Some(Arch::X64), Arch::Arm64) => Some(2), // emulated
        (Some(Arch::X86), _) => Some(3),
        _ => None,
    }
}

/// Every Windows-installable candidate in a release, best first.
pub fn windows_candidates(
    release: &Release,
    host: Arch,
    preferred: &[PackageKind],
) -> Vec<Candidate> {
    if matches!(tag_os(&release.tag), Some(os) if os != Os::Windows) {
        return Vec::new();
    }
    let default_order = [PackageKind::InnoSetup, PackageKind::Msi, PackageKind::PortableZip];
    let kind_rank = |k: PackageKind| -> usize {
        preferred
            .iter()
            .position(|p| *p == k)
            .unwrap_or_else(|| preferred.len() + default_order.iter().position(|p| *p == k).unwrap_or(9))
    };
    let mut c: Vec<(usize, u8, Candidate)> = release
        .assets
        .iter()
        .filter_map(classify)
        .filter(|c| c.os == Os::Windows && c.kind.is_windows())
        .filter_map(|c| arch_rank(c.arch, host).map(|r| (kind_rank(c.kind), r, c)))
        .collect();
    c.sort_by_key(|(k, a, _)| (*k, *a));
    c.into_iter().map(|(_, _, c)| c).collect()
}

/// Pick the asset to install. `sticky` keeps the format an app was installed with
/// ("Updates always use the format an app was installed with").
pub fn pick_asset(
    release: &Release,
    host: Arch,
    sticky: Option<PackageKind>,
    preferred: &[PackageKind],
) -> Option<Candidate> {
    let all = windows_candidates(release, host, preferred);
    match sticky {
        Some(kind) => all.into_iter().find(|c| c.kind == kind),
        None => all.into_iter().next(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> Asset {
        Asset { name: name.into(), size: 1, url: String::new(), sha256: None }
    }

    #[test]
    fn tags() {
        assert_eq!(normalize_tag("v0.7.0-windows"), "0.7.0");
        assert_eq!(normalize_tag("v0.1.1-linux"), "0.1.1");
        assert_eq!(normalize_tag("anyvector-v1.2.3"), "1.2.3");
        assert_eq!(normalize_tag("0.5.1"), "0.5.1");
        assert_eq!(normalize_tag("v1.0.0-beta.2"), "1.0.0-beta.2");
        assert_eq!(tag_os("v0.1.1-linux"), Some(Os::Linux));
        assert_eq!(tag_os("v0.6.2"), None);
    }

    #[test]
    fn ordering() {
        assert!(is_newer("0.7.0", "0.6.2"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(same("0.5.1.0", "0.5.1"));
        assert!(is_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!is_newer("0.6", "0.6.0"));
    }

    #[test]
    fn classification() {
        let c = classify(&asset("AnyVector-0.7.0-windows-x64-setup.exe")).unwrap();
        assert_eq!((c.kind, c.os, c.arch), (PackageKind::InnoSetup, Os::Windows, Some(Arch::X64)));
        let c = classify(&asset("AnyFont-0.1.0-win-x64.zip")).unwrap();
        assert_eq!((c.kind, c.os), (PackageKind::PortableZip, Os::Windows));
        let c = classify(&asset("AnyVector-0.1.1-linux-x86_64.AppImage")).unwrap();
        assert_eq!(c.os, Os::Linux);
        let c = classify(&asset("AnyVector-0.6.2-setup.exe")).unwrap();
        assert_eq!((c.kind, c.os, c.arch), (PackageKind::InnoSetup, Os::Windows, None));
        assert!(classify(&asset("SHA256SUMS.txt")).is_none());
        assert!(classify(&asset("anyfont.exe")).is_none());
    }

    #[test]
    fn picking() {
        let r = Release {
            tag: "v0.5.1".into(),
            version: "0.5.1".into(),
            name: String::new(),
            published_at: String::new(),
            html_url: String::new(),
            notes: String::new(),
            prerelease: false,
            assets: vec![asset("AnyCapture-0.5.1-win-x64.zip"), asset("AnyCapture-0.5.1-setup.exe")],
        };
        assert_eq!(pick_asset(&r, Arch::X64, None, &[]).unwrap().kind, PackageKind::InnoSetup);
        assert_eq!(
            pick_asset(&r, Arch::X64, Some(PackageKind::PortableZip), &[]).unwrap().kind,
            PackageKind::PortableZip
        );
        assert_eq!(
            pick_asset(&r, Arch::X64, None, &[PackageKind::PortableZip]).unwrap().kind,
            PackageKind::PortableZip
        );
        let linux = Release { tag: "v0.1.1-linux".into(), ..r.clone() };
        assert!(pick_asset(&linux, Arch::X64, None, &[]).is_none());
    }
}
