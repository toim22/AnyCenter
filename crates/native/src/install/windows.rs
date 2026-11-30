//! Windows specifics: Inno Setup and MSI runs (silent, logged, per-user vs. per-machine with
//! UAC elevation), portable ZIP extraction with rollback, and registry-driven uninstalls.

use std::io::Read;
use std::path::{Path, PathBuf};

use anycenter_catalog::Scope;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// Run `exe params` and wait. `elevated` goes through UAC (`ShellExecuteEx` "runas").
pub fn run_and_wait(exe: &Path, params: &str, elevated: bool) -> Result<u32, String> {
    log::info!("running {} {params} (elevated: {elevated})", exe.display());
    #[cfg(windows)]
    {
        if elevated {
            return shell_execute_wait(exe, params);
        }
        let mut child = std::process::Command::new(exe)
            .raw_arg(params)
            .creation_flags(crate::process::CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("couldn't start {} ({e})", file_name(exe)))?;
        let status = child.wait().map_err(|e| e.to_string())?;
        Ok(status.code().unwrap_or(-1) as u32)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, params, elevated);
        Err("installers only run on Windows".into())
    }
}

#[cfg(windows)]
fn shell_execute_wait(exe: &Path, params: &str) -> Result<u32, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let w = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let verb = w(std::ffi::OsStr::new("runas"));
    let file = w(exe.as_os_str());
    let par = w(std::ffi::OsStr::new(params));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = par.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            if err == 1223 {
                return Err("Windows asked for permission and it was declined. Nothing was changed.".into());
            }
            return Err(format!("couldn't start {} (Windows error {err})", file_name(exe)));
        }
        if info.hProcess.is_null() {
            return Ok(0);
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Inno Setup exit codes → sentences.
pub fn inno_exit_message(code: u32, log: &Path) -> String {
    let why = match code {
        1 => "the installer couldn't start",
        2 | 5 => "the installation was cancelled",
        3 => "the installer stopped while preparing",
        4 => "the installer stopped while installing",
        6 => "the installer was closed by another program",
        7 => "the installer couldn't prepare the installation (is the app still open?)",
        8 => "the installation needs a restart to finish",
        _ => "the installer reported an error",
    };
    format!("{why} (code {code}). Its log is at {}", log.display())
}

/// Silent Inno Setup install/update. Inno remembers the previous folder, so `dir` is only
/// passed for first installs into a custom folder.
pub fn run_inno_setup(setup: &Path, scope: Scope, dir: Option<&Path>, log: &Path) -> Result<(), String> {
    let mut params = String::from("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /NOCANCEL");
    params.push_str(match scope {
        Scope::User => " /CURRENTUSER",
        Scope::Machine => " /ALLUSERS",
    });
    params.push_str(&format!(" /LOG=\"{}\"", log.display()));
    if let Some(d) = dir {
        params.push_str(&format!(" /DIR=\"{}\"", d.display()));
    }
    let code = run_and_wait(setup, &params, scope == Scope::Machine)?;
    match code {
        0 => Ok(()),
        8 => {
            log::warn!("installer asks for a restart");
            Ok(())
        }
        c => Err(inno_exit_message(c, log)),
    }
}

pub fn run_msi(msi: &Path, scope: Scope, log: &Path) -> Result<(), String> {
    let msiexec = system32("msiexec.exe");
    let scope_args = match scope {
        Scope::User => "ALLUSERS=2 MSIINSTALLPERUSER=1",
        Scope::Machine => "ALLUSERS=1",
    };
    let params = format!(
        "/i \"{}\" /qn /norestart {scope_args} /l*v \"{}\"",
        msi.display(),
        log.display()
    );
    match run_and_wait(&msiexec, &params, scope == Scope::Machine)? {
        0 | 3010 | 1641 => Ok(()),
        1602 => Err("the installation was cancelled".into()),
        1618 => Err("another installation is already in progress; try again when it finishes".into()),
        c => Err(format!("the Windows Installer failed (code {c}). Its log is at {}", log.display())),
    }
}

pub fn system32(exe: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("windir"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(exe)
}

/// Split an `UninstallString` into executable and parameters.
pub fn split_command(cmd: &str) -> (PathBuf, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (PathBuf::from(&rest[..end]), rest[end + 1..].trim().to_string());
        }
    }
    let lower = cmd.to_ascii_lowercase();
    if let Some(i) = lower.find(".exe") {
        let end = i + 4;
        return (PathBuf::from(&cmd[..end]), cmd[end..].trim().to_string());
    }
    match cmd.split_once(' ') {
        Some((a, b)) => (PathBuf::from(a), b.trim().to_string()),
        None => (PathBuf::from(cmd), String::new()),
    }
}

/// Remove a registry-installed app silently.
pub fn uninstall_registered(
    uninstall: &str,
    quiet: Option<&str>,
    kind: anycenter_catalog::PackageKind,
    scope: Scope,
) -> Result<(), String> {
    let elevated = scope == Scope::Machine;
    if kind == anycenter_catalog::PackageKind::Msi {
        let (_, params) = split_command(uninstall);
        let code = params
            .find('{')
            .and_then(|i| params[i..].find('}').map(|j| params[i..i + j + 1].to_string()))
            .ok_or("this app's uninstall entry has no product code")?;
        let c = run_and_wait(&system32("msiexec.exe"), &format!("/x {code} /qn /norestart"), elevated)?;
        return match c {
            0 | 3010 | 1641 | 1605 => Ok(()),
            c => Err(format!("the Windows Installer couldn't remove it (code {c})")),
        };
    }
    let (exe, mut params) = split_command(quiet.unwrap_or(uninstall));
    for flag in ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"] {
        if !params.to_ascii_uppercase().contains(flag) {
            params.push(' ');
            params.push_str(flag);
        }
    }
    let params = params.replace("/SILENT /VERYSILENT", "/VERYSILENT");
    match run_and_wait(&exe, params.trim(), elevated)? {
        0 => Ok(()),
        c => Err(format!("the uninstaller reported an error (code {c})")),
    }
}

// ---------------------------------------------------------------------------
// Portable ZIP
// ---------------------------------------------------------------------------

/// Extract `zip` into `target`, stripping a single top-level folder, with a staged swap and
/// rollback. Returns the files created (relative paths joined to `target`).
pub fn install_zip(zip_path: &Path, target: &Path, exe_name: &str) -> Result<Vec<PathBuf>, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("the ZIP can't be read: {e}"))?;

    // Normalise names (PowerShell's Compress-Archive writes backslashes).
    let names: Vec<String> = (0..archive.len())
        .filter_map(|i| archive.by_index_raw(i).ok().map(|f| f.name().replace('\\', "/")))
        .collect();
    let strip = common_top_folder(&names);

    let staging = sibling(target, "anycenter-new");
    let backup = sibling(target, "anycenter-old");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let mut files = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let raw = entry.name().replace('\\', "/");
        let rel = match &strip {
            Some(p) => raw.strip_prefix(p.as_str()).unwrap_or(&raw).to_string(),
            None => raw.clone(),
        };
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() {
            continue;
        }
        let Some(safe) = safe_relative(rel) else {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!("the ZIP contains an unsafe path: {raw}"));
        };
        let out = staging.join(&safe);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        std::fs::write(&out, &buf).map_err(|e| e.to_string())?;
        files.push(target.join(&safe));
    }

    if !exe_name.is_empty() && !staging.join(exe_name).exists() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("the ZIP doesn't contain {exe_name}"));
    }

    // Swap: target -> backup, staging -> target; roll back on failure.
    let _ = std::fs::remove_dir_all(&backup);
    let had_old = target.exists();
    if had_old {
        std::fs::rename(target, &backup)
            .map_err(|e| format!("{} is busy ({e}). Close the app and try again.", target.display()))?;
    }
    if let Some(p) = target.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if let Err(e) = std::fs::rename(&staging, target) {
        if had_old {
            let _ = std::fs::rename(&backup, target);
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("couldn't move the new files into place ({e}); the previous version was put back"));
    }
    let _ = std::fs::remove_dir_all(&backup);
    Ok(files)
}

fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let name = target.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    target.with_file_name(format!("{name}.{suffix}"))
}

fn common_top_folder(names: &[String]) -> Option<String> {
    let first = names.iter().find(|n| !n.is_empty())?;
    let top = first.split('/').next()?.to_string();
    if top.is_empty() {
        return None;
    }
    let prefix = format!("{top}/");
    names
        .iter()
        .filter(|n| !n.is_empty())
        .all(|n| n.starts_with(&prefix) || *n == top)
        .then_some(prefix)
}

/// Reject absolute paths, drive prefixes and `..` (zip-slip).
fn safe_relative(rel: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return None;
        }
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Remove a portable install: recorded files first, then the folder if it is ours.
pub fn remove_portable(path: &Path, files: &[PathBuf]) -> Result<(), String> {
    for f in files {
        let _ = std::fs::remove_file(f);
    }
    if path.exists() {
        std::fs::remove_dir_all(path).map_err(|e| format!("couldn't remove {} ({e})", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_cmds() {
        let (e, p) = split_command("\"C:\\P F\\unins000.exe\" /SILENT");
        assert_eq!(e, PathBuf::from("C:\\P F\\unins000.exe"));
        assert_eq!(p, "/SILENT");
        let (e, p) = split_command("MsiExec.exe /X{DC65D4B9}");
        assert_eq!(e, PathBuf::from("MsiExec.exe"));
        assert_eq!(p, "/X{DC65D4B9}");
    }

    #[test]
    fn zip_paths() {
        assert_eq!(
            common_top_folder(&["A-1/x.exe".into(), "A-1/legal/n.txt".into()]),
            Some("A-1/".into())
        );
        assert_eq!(common_top_folder(&["x.exe".into(), "y.txt".into()]), None);
        assert!(safe_relative("../evil").is_none());
        assert!(safe_relative("C:/evil").is_none());
        assert_eq!(safe_relative("a/./b"), Some(PathBuf::from("a").join("b")));
    }

    #[test]
    fn zip_roundtrip() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("anycenter-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zp = dir.join("a.zip");
        {
            let f = std::fs::File::create(&zp).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("App-1.0\\app.exe", o).unwrap();
            w.write_all(b"MZ").unwrap();
            w.start_file("App-1.0\\legal\\n.txt", o).unwrap();
            w.write_all(b"n").unwrap();
            w.finish().unwrap();
        }
        let target = dir.join("App");
        let files = install_zip(&zp, &target, "app.exe").unwrap();
        assert_eq!(files.len(), 2);
        assert!(target.join("app.exe").exists());
        assert!(target.join("legal").join("n.txt").exists());
        // Second install over the first (update path) works and leaves no backup behind.
        install_zip(&zp, &target, "app.exe").unwrap();
        assert!(!dir.join("App.anycenter-old").exists());
        assert!(install_zip(&zp, &dir.join("B"), "missing.exe").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
