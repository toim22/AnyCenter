//! Embeds the icon and version resource (file version = Cargo version, read by the
//! self-update helper to verify a swap).

fn main() {
    println!("cargo:rerun-if-changed=../../assets/anycenter.ico");
    #[cfg(windows)]
    {
        let version = env!("CARGO_PKG_VERSION");
        let mut parts: Vec<u64> = version
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        parts.resize(4, 0);
        let packed = (parts[0] << 48) | (parts[1] << 32) | (parts[2] << 16) | parts[3];
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/anycenter.ico")
            .set("FileVersion", version)
            .set("ProductVersion", version)
            .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
            .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the Windows resources: {e}");
        }
    }
}
