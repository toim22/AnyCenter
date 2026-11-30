//! Processes: launch with flags, detect running copies, close them, wait for exit, reveal in
//! Explorer, read PE file versions.

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Split launch flags like a shell: spaces separate, double quotes group.
/// `None` on an unclosed quote ("a quote in its launch options isn't closed").
pub fn shell_split(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut has = false;
    for c in s.chars() {
        match c {
            '"' => {
                in_q = !in_q;
                has = true;
            }
            c if c.is_whitespace() && !in_q => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if in_q {
        return None;
    }
    if has {
        out.push(cur);
    }
    Some(out)
}

/// Start an app detached from AnyCenter.
pub fn launch(exe: &Path, args: &[String]) -> std::io::Result<()> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    cmd.spawn().map(|_| ())
}

/// Create (or replace) `<Desktop>\<name>.lnk` pointing at `exe`. Uses the WScript.Shell COM
/// object through PowerShell; the paths travel in environment variables, so no quoting issues.
/// Returns the shortcut's path.
pub fn create_desktop_shortcut(name: &str, exe: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let script = "$ErrorActionPreference='Stop';\
            $d=[Environment]::GetFolderPath('Desktop');\
            $p=Join-Path $d ($env:AC_NAME + '.lnk');\
            $s=(New-Object -ComObject WScript.Shell).CreateShortcut($p);\
            $s.TargetPath=$env:AC_EXE;\
            $s.WorkingDirectory=$env:AC_DIR;\
            $s.IconLocation=$env:AC_EXE + ',0';\
            $s.Save();\
            Write-Output $p";
        let dir = exe.parent().map(|d| d.to_path_buf()).unwrap_or_default();
        let safe: String = name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c)).collect();
        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
            .env("AC_NAME", safe)
            .env("AC_EXE", exe)
            .env("AC_DIR", dir)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() { format!("PowerShell exited with {}", out.status) } else { err });
        }
        Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    }
    #[cfg(not(windows))]
    {
        let _ = (name, exe);
        Err("desktop shortcuts are only supported on Windows".into())
    }
}

/// Show a file or folder in Explorer.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        let r = if path.is_file() {
            Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
        } else {
            Command::new("explorer.exe").arg(path).spawn()
        };
        if let Err(e) = r {
            log::warn!("couldn't open Explorer: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

/// PIDs of processes whose image lives inside `dir` (or equals `exe`).
pub fn running_in(dir: &Path) -> Vec<(u32, PathBuf)> {
    let d = norm(dir);
    let d = d.trim_end_matches('\\').to_string() + "\\";
    list_processes()
        .into_iter()
        .filter(|(_, p)| norm(p).starts_with(&d))
        .collect()
}

pub fn is_running(exe: &Path) -> bool {
    let e = norm(exe);
    list_processes().iter().any(|(_, p)| norm(p) == e)
}

#[cfg(windows)]
pub fn list_processes() -> Vec<(u32, PathBuf)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0 {
                    if let Some(path) = process_path(pid) {
                        out.push((pid, path));
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(windows)]
fn process_path(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])))
    }
}

#[cfg(not(windows))]
pub fn list_processes() -> Vec<(u32, PathBuf)> {
    Vec::new()
}

/// Ask nicely (WM_CLOSE via taskkill), then force after `grace`.
pub fn close_processes(pids: &[u32], grace: std::time::Duration) {
    #[cfg(windows)]
    {
        for pid in pids {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        let start = std::time::Instant::now();
        while start.elapsed() < grace {
            if pids.iter().all(|p| !pid_alive(*p)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        for pid in pids {
            let _ = Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string()])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
    }
    #[cfg(not(windows))]
    let _ = (pids, grace);
}

#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let r = WaitForSingleObject(h, 0);
        CloseHandle(h);
        r == WAIT_TIMEOUT
    }
}

#[cfg(not(windows))]
pub fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

pub fn wait_for_exit(pid: u32, timeout: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < timeout {
        if !pid_alive(pid) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    false
}

/// `major.minor.patch` from the PE version resource (4th component dropped when zero).
#[cfg(windows)]
pub fn file_version(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr() as *mut _) == 0 {
            return None;
        }
        let root: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(buf.as_ptr() as *const _, root.as_ptr(), &mut info, &mut len) == 0 || info.is_null() {
            return None;
        }
        let fixed = &*(info as *const VS_FIXEDFILEINFO);
        let (ms, ls) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
        let parts = [ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff];
        Some(if parts[3] == 0 {
            format!("{}.{}.{}", parts[0], parts[1], parts[2])
        } else {
            format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[3])
        })
    }
}

#[cfg(not(windows))]
pub fn file_version(_path: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::shell_split;

    #[test]
    fn split() {
        assert_eq!(shell_split(r#"--a "b c" d"#).unwrap(), vec!["--a", "b c", "d"]);
        assert_eq!(shell_split(r#""""#).unwrap(), vec![""]);
        assert!(shell_split(r#"--a "b"#).is_none());
        assert!(shell_split("   ").unwrap().is_empty());
    }
}
