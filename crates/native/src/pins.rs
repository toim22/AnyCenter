//! Start at login: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `AnyCenter`
//! = `"<exe>" --hidden`.

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "AnyCenter";

#[cfg(windows)]
pub fn set_start_at_login(enabled: bool) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    use winreg::RegKey;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("couldn't change the startup list ({e})"))?;
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        key.set_value(VALUE, &format!("\"{}\" --hidden", exe.display()))
            .map_err(|e| format!("couldn't change the startup list ({e})"))
    } else {
        match key.delete_value(VALUE) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("couldn't change the startup list ({e})")),
        }
    }
}

#[cfg(windows)]
pub fn is_start_at_login() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(VALUE))
        .is_ok()
}

#[cfg(not(windows))]
pub fn set_start_at_login(_enabled: bool) -> Result<(), String> {
    Err("start at login is only supported on Windows".into())
}

#[cfg(not(windows))]
pub fn is_start_at_login() -> bool {
    false
}

/// Keep the Run value pointing at the current exe (it moves after a portable update).
pub fn refresh(enabled: bool) {
    if enabled {
        if let Err(e) = set_start_at_login(true) {
            log::warn!("{e}");
        }
    }
}
