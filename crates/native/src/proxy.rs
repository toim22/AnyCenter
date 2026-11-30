//! Proxy resolution: `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY` first, then the WinINET per-user
//! configuration (`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`).

pub fn resolve() -> Option<ureq::Proxy> {
    if let Some(p) = ureq::Proxy::try_from_env() {
        log::info!("HTTP proxy: from environment variables");
        return Some(p);
    }
    let url = wininet_proxy()?;
    match ureq::Proxy::new(&url) {
        Ok(p) => {
            log::info!("HTTP proxy: {url}");
            Some(p)
        }
        Err(e) => {
            log::warn!("ignoring the system proxy {url}: {e}");
            None
        }
    }
}

#[cfg(windows)]
fn wininet_proxy() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .ok()?;
    let enabled: u32 = key.get_value("ProxyEnable").ok()?;
    if enabled == 0 {
        return None;
    }
    let server: String = key.get_value("ProxyServer").ok()?;
    parse_proxy_server(&server)
}

#[cfg(not(windows))]
fn wininet_proxy() -> Option<String> {
    None
}

/// `ProxyServer` is either `host:port` or `http=host:port;https=host:port;…`.
pub fn parse_proxy_server(server: &str) -> Option<String> {
    let server = server.trim();
    if server.is_empty() {
        return None;
    }
    let pick = if server.contains('=') {
        let map: Vec<(&str, &str)> = server
            .split(';')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.trim(), v.trim()))
            .collect();
        ["https", "http", "socks"]
            .iter()
            .find_map(|want| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(want)).map(|(k, v)| (*k, *v)))
            .map(|(k, v)| if k.eq_ignore_ascii_case("socks") { format!("socks5://{v}") } else { v.to_string() })?
    } else {
        server.to_string()
    };
    Some(if pick.contains("://") { pick } else { format!("http://{pick}") })
}

#[cfg(test)]
mod tests {
    use super::parse_proxy_server;

    #[test]
    fn parses() {
        assert_eq!(parse_proxy_server("proxy:8080").unwrap(), "http://proxy:8080");
        assert_eq!(
            parse_proxy_server("http=a:1;https=b:2").unwrap(),
            "http://b:2"
        );
        assert!(parse_proxy_server("").is_none());
    }
}
