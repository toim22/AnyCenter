//! Authenticode check with `WinVerifyTrust`. Policy: if the running AnyCenter is signed, the
//! update must carry a valid signature too; an unsigned AnyCenter relies on SHA-256 digests
//! and the file-version check.

use std::path::Path;

#[cfg(windows)]
pub fn is_signed(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Security::WinTrust::{
        WinVerifyTrust, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE,
        WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // WINTRUST_ACTION_GENERIC_VERIFY_V2
    let mut action = GUID::from_u128(0x00aac56b_cd44_11d0_8cc2_00c04fc295ee);
    unsafe {
        let mut file: WINTRUST_FILE_INFO = std::mem::zeroed();
        file.cbStruct = std::mem::size_of::<WINTRUST_FILE_INFO>() as u32;
        file.pcwszFilePath = wide.as_ptr();
        let mut data: WINTRUST_DATA = std::mem::zeroed();
        data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
        data.dwUIChoice = WTD_UI_NONE;
        data.fdwRevocationChecks = WTD_REVOKE_NONE;
        data.dwUnionChoice = WTD_CHOICE_FILE;
        data.Anonymous.pFile = &mut file;
        data.dwStateAction = WTD_STATEACTION_VERIFY;
        let status = WinVerifyTrust(std::ptr::null_mut(), &mut action, &mut data as *mut _ as *mut _);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut action, &mut data as *mut _ as *mut _);
        status == 0
    }
}

#[cfg(not(windows))]
pub fn is_signed(_path: &Path) -> bool {
    false
}

/// Fail closed when we are signed and the candidate isn't.
pub fn check_publisher(current: &Path, candidate: &Path) -> Result<(), String> {
    if is_signed(current) && !is_signed(candidate) {
        return Err(format!(
            "{} isn't signed by AnyCenter's publisher, so it wasn't installed",
            candidate.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        ));
    }
    Ok(())
}
