use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anycenter_catalog::version::{pick_asset, same};
use anycenter_catalog::{now, Arch, PackageKind, Release, Roots, Scope};
use anycenter_native::http::{Control, Http, HttpError};
use anycenter_native::install::windows::run_inno_setup;
use anycenter_native::install_context::{launcher_install_scope, uninstall_entries};
use anycenter_native::process;

use crate::signature::check_publisher;

pub const FINISH_FLAG: &str = "--finish-self-update";
const HELPER_EXE: &str = "anycenter.exe";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Installer(Scope),
    Portable,
    /// "this copy of AnyCenter can't update itself; download the new version instead"
    Unsupported(String),
}

pub enum Progress {
    Downloading { done: u64, total: u64 },
    Verifying,
    Restarting,
}

/// How this copy of AnyCenter can update itself.
pub fn mode(roots: &Roots) -> Mode {
    let Ok(exe) = std::env::current_exe() else {
        return Mode::Unsupported("the update helper couldn't find itself".into());
    };
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    if let Some(scope) = launcher_install_scope(&uninstall_entries(), &dir) {
        return Mode::Installer(scope);
    }
    if is_writable(&dir) {
        Mode::Portable
    } else {
        let _ = roots;
        Mode::Unsupported(format!(
            "AnyCenter can't update itself while it keeps its files in {}; download the new version instead",
            dir.display()
        ))
    }
}

fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(".anycenter-write-test");
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Download, verify and stage `release`, then start the helper. On `Ok` the caller must exit.
pub fn start(
    http: &Http,
    roots: &Roots,
    release: &Release,
    mode: &Mode,
    control: &Control,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (kind, scope) = match mode {
        Mode::Installer(s) => (PackageKind::InnoSetup, Some(*s)),
        Mode::Portable => (PackageKind::PortableZip, None),
        Mode::Unsupported(why) => return Err(why.clone()),
    };
    let cand = pick_asset(release, Arch::current(), Some(kind), &[])
        .ok_or_else(|| format!("{} is out, but AnyCenter can't install it over this copy.", release.version))?;
    let mut asset = cand.asset;
    if asset.sha256.is_none() {
        let sums = anycenter_native::source::sha256sums(http, release);
        asset.sha256 = sums.into_iter().find(|(_, n)| n == &asset.name).map(|(h, _)| h);
    }
    let dest = roots.downloads().join(format!("anycenter-{}-{}", release.version, asset.name));
    let size = (asset.size > 0).then_some(asset.size);
    let mut cb = |done: u64, total: u64| progress(Progress::Downloading { done, total });
    let file = http
        .download(&asset.url, &dest, size, asset.sha256.as_deref(), control, &mut cb)
        .map_err(|e| match e {
            HttpError::Cancelled => "Download cancelled".to_string(),
            e => e.to_string(),
        })?;
    progress(Progress::Verifying);

    let helper_dir = roots.update_helper_dir();
    std::fs::create_dir_all(&helper_dir).map_err(|e| e.to_string())?;
    let helper = helper_dir.join(HELPER_EXE);
    let _ = std::fs::remove_file(&helper);

    let mut args: Vec<String> = vec![
        FINISH_FLAG.into(),
        std::process::id().to_string(),
        exe.display().to_string(),
        release.version.clone(),
    ];
    match scope {
        Some(scope) => {
            check_publisher(&exe, &file)?;
            // The helper is a copy of this exe; it runs the installer after we exit.
            std::fs::copy(&exe, &helper).map_err(|e| format!("couldn't stage the update helper ({e})"))?;
            args.push("setup".into());
            args.push(roots.data.display().to_string());
            args.push(file.display().to_string());
            args.push(if scope == Scope::Machine { "machine".into() } else { "user".into() });
        }
        None => {
            // The helper *is* the new exe, extracted from the ZIP.
            extract_exe(&file, &helper)?;
            check_publisher(&exe, &helper)?;
            let found = process::file_version(&helper).unwrap_or_default();
            if !found.is_empty() && !same(&found, &release.version) {
                let _ = std::fs::remove_file(&helper);
                return Err("The portable executable does not match the selected version. Nothing was changed.".into());
            }
            args.push("swap".into());
            args.push(roots.data.display().to_string());
        }
    }

    std::fs::write(roots.self_update_state(), format!("v{}\n{}", release.version, now()))
        .map_err(|e| format!("couldn't record the self-update: {e}"))?;
    let _ = std::fs::remove_file(roots.self_update_error());
    let _ = std::fs::remove_file(roots.self_update_done());

    progress(Progress::Restarting);
    std::process::Command::new(&helper)
        .args(&args)
        .spawn()
        .map_err(|e| format!("couldn't start the update helper ({e})"))?;
    Ok(())
}

fn extract_exe(zip_path: &Path, out: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().replace('\\', "/");
        if name.rsplit('/').next().is_some_and(|n| n.eq_ignore_ascii_case(HELPER_EXE)) {
            let mut buf = Vec::new();
            e.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            std::fs::write(out, buf).map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    Err(format!("the update package doesn't contain {HELPER_EXE}"))
}

pub fn finish_args_present(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == FINISH_FLAG)
}

/// Helper entry point: `anycenter.exe --finish-self-update <pid> <target> <version> <setup|swap> <data> [<setup.exe> <user|machine>]`.
pub fn run_helper(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().skip(2).map(|s| s.as_str()).collect();
    if a.len() < 5 {
        eprintln!("the update helper's arguments are incomplete");
        return 2;
    }
    let pid: u32 = a[0].parse().unwrap_or(0);
    let target = PathBuf::from(a[1]);
    let version = a[2];
    let how = a[3];
    let data = PathBuf::from(a[4]);
    let record_error = |msg: &str| {
        let _ = std::fs::write(data.join("self-update-error.txt"), msg);
        let _ = std::fs::remove_file(data.join("self-update.txt"));
    };

    if !process::wait_for_exit(pid, Duration::from_secs(60)) {
        record_error("AnyCenter was still running after a minute, so the update wasn't installed");
        return 3;
    }

    let result: Result<(), String> = match how {
        "setup" if a.len() >= 7 => {
            let setup = PathBuf::from(a[5]);
            let scope = if a[6] == "machine" { Scope::Machine } else { Scope::User };
            let log = setup.with_extension("log");
            run_inno_setup(&setup, scope, None, &log)
        }
        "swap" => swap_in(&target, version),
        _ => Err("the update helper's arguments are incomplete".into()),
    };

    match result {
        Ok(()) => {
            let _ = std::fs::write(data.join("self-update-done.txt"), version);
            let _ = std::fs::remove_file(data.join("self-update.txt"));
            let _ = std::process::Command::new(&target).spawn();
            0
        }
        Err(e) => {
            record_error(&e);
            // Bring the (old) launcher back either way.
            let _ = std::process::Command::new(&target).spawn();
            4
        }
    }
}

fn swap_in(target: &Path, version: &str) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|_| "the update helper couldn't find itself".to_string())?;
    let old = target.with_extension("old.exe");
    let _ = std::fs::remove_file(&old);
    let mut moved = false;
    for _ in 0..40 {
        match std::fs::rename(target, &old) {
            Ok(()) => {
                moved = true;
                break;
            }
            Err(e) => {
                log::info!("{} is busy ({e}); retrying the rename", target.display());
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    if !moved {
        return Err(format!("{} is busy, so the update wasn't installed", target.display()));
    }
    if let Err(e) = std::fs::copy(&me, target) {
        let _ = std::fs::rename(&old, target);
        return Err(format!("couldn't replace {}: {e}", target.display()));
    }
    if let Some(v) = process::file_version(target) {
        if !same(&v, version) {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::rename(&old, target);
            return Err("The portable executable does not match the selected version. The installation was rolled back.".into());
        }
    }
    Ok(())
}

/// Result of the last self-update (consumes the marker files).
pub fn last_result(roots: &Roots) -> Option<Result<String, String>> {
    // Clean up the old exe left by a swap.
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(exe.with_extension("old.exe"));
    }
    if let Ok(v) = std::fs::read_to_string(roots.self_update_done()) {
        let _ = std::fs::remove_file(roots.self_update_done());
        return Some(Ok(v.trim().to_string()));
    }
    if let Ok(e) = std::fs::read_to_string(roots.self_update_error()) {
        let _ = std::fs::remove_file(roots.self_update_error());
        return Some(Err(e.trim().to_string()));
    }
    None
}
