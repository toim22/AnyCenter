//! Blocking HTTP client (ureq + rustls with the OS trust store), ETag requests and the
//! download engine: `.part` files, `Range` resume, size guards, retries, SHA-256 check.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};

/// Cancel/pause flag shared between the UI and a job.
pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;
pub const CANCEL: u8 = 2;
pub type Control = Arc<AtomicU8>;

/// Hard cap for any artifact (2 GiB).
pub const MAX_ARTIFACT: u64 = 2 << 30;

#[derive(Debug)]
pub enum HttpError {
    Offline(String),
    Status(u16, String),
    RateLimited { reset_at: Option<u64> },
    Cancelled,
    Paused,
    Integrity(String),
    Io(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Offline(e) => write!(f, "couldn't reach the server ({e})"),
            HttpError::Status(code, what) => write!(f, "{what} answered HTTP {code}"),
            HttpError::RateLimited { .. } => write!(f, "GitHub's request limit was reached"),
            HttpError::Cancelled => write!(f, "Download cancelled"),
            HttpError::Paused => write!(f, "Download paused"),
            HttpError::Integrity(e) => write!(f, "{e}"),
            HttpError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for HttpError {}

pub enum Fetched {
    NotModified,
    Body { text: String, etag: Option<String> },
}

#[derive(Clone)]
pub struct Http {
    agent: ureq::Agent,
    github_token: Option<String>,
    user_agent: String,
}

impl Http {
    pub fn new(version: &str) -> Http {
        let proxy = crate::proxy::resolve();
        let user_agent = format!("AnyCenter/{version}");
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(30)))
            .max_redirects(10)
            .user_agent(user_agent.as_str())
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .proxy(proxy)
            .build();
        let github_token = std::env::var("ANYCENTER_GITHUB_TOKEN")
            .or_else(|_| std::env::var("GITHUB_TOKEN"))
            .ok()
            .filter(|t| !t.trim().is_empty());
        Http { agent: config.into(), github_token, user_agent }
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    fn is_github_api(url: &str) -> bool {
        url.starts_with("https://api.github.com/")
    }

    /// GET a text document with optional `If-None-Match`.
    pub fn get_text(&self, url: &str, etag: Option<&str>) -> Result<Fetched, HttpError> {
        let mut req = self.agent.get(url);
        if Self::is_github_api(url) {
            req = req
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            if let Some(t) = &self.github_token {
                req = req.header("Authorization", &format!("Bearer {t}"));
            }
        }
        if let Some(e) = etag {
            req = req.header("If-None-Match", e);
        }
        let mut resp = req.call().map_err(|e| HttpError::Offline(e.to_string()))?;
        let status = resp.status().as_u16();
        let header = |name: &str| {
            resp.headers().get(name).and_then(|v| v.to_str().ok()).map(|s| s.to_string())
        };
        if status == 304 {
            return Ok(Fetched::NotModified);
        }
        if status == 403 || status == 429 {
            let remaining = header("x-ratelimit-remaining");
            if status == 429 || remaining.as_deref() == Some("0") {
                let reset_at = header("x-ratelimit-reset")
                    .and_then(|v| v.parse::<u64>().ok())
                    .or_else(|| {
                        header("retry-after")
                            .and_then(|v| v.parse::<u64>().ok())
                            .map(|s| anycenter_catalog::now() + s)
                    });
                return Err(HttpError::RateLimited { reset_at });
            }
        }
        if !(200..300).contains(&status) {
            return Err(HttpError::Status(status, host_of(url)));
        }
        let etag = header("etag");
        let text = resp
            .body_mut()
            .with_config()
            .limit(32 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| HttpError::Offline(e.to_string()))?;
        Ok(Fetched::Body { text, etag })
    }

    /// Download `url` into `dest`, resuming `dest.part` when possible.
    ///
    /// `progress(done, total)` is called as bytes arrive. Returns the final path.
    pub fn download(
        &self,
        url: &str,
        dest: &Path,
        expected_size: Option<u64>,
        sha256: Option<&str>,
        control: &Control,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, HttpError> {
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| HttpError::Io(e.to_string()))?;
        }
        // Already downloaded and valid? (e.g. a retry after a failed installer run)
        if dest.exists() {
            let size_ok = expected_size.is_none_or(|s| file_len(dest) == s);
            let sum_ok = sha256.is_none_or(|s| sha256_file(dest).ok().as_deref() == Some(s));
            if size_ok && sum_ok {
                let total = file_len(dest);
                progress(total, total);
                return Ok(dest.to_path_buf());
            }
            let _ = std::fs::remove_file(dest);
        }
        let part = part_path(dest);
        let mut restarted = false;
        loop {
            self.fetch_into_part(url, &part, expected_size, control, progress)?;
            if let Some(s) = expected_size {
                let got = file_len(&part);
                if got != s {
                    let _ = std::fs::remove_file(&part);
                    return Err(HttpError::Integrity(format!(
                        "the server offered {got} bytes, but the release lists {s}"
                    )));
                }
            }
            if let Some(want) = sha256 {
                let have = sha256_file(&part).map_err(|e| HttpError::Io(e.to_string()))?;
                if !have.eq_ignore_ascii_case(want) {
                    let _ = std::fs::remove_file(&part);
                    if !restarted {
                        log::warn!("checksum mismatch for {}; downloading again from the start", part.display());
                        restarted = true;
                        continue;
                    }
                    return Err(HttpError::Integrity(
                        "the download doesn't match its published checksum, so it wasn't installed".into(),
                    ));
                }
            }
            rename_retry(&part, dest).map_err(|e| HttpError::Io(e.to_string()))?;
            return Ok(dest.to_path_buf());
        }
    }

    fn fetch_into_part(
        &self,
        url: &str,
        part: &Path,
        expected_size: Option<u64>,
        control: &Control,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), HttpError> {
        let mut stalls = 0u32;
        loop {
            match control.load(Ordering::Relaxed) {
                CANCEL => return Err(HttpError::Cancelled),
                PAUSE => return Err(HttpError::Paused),
                _ => {}
            }
            let mut have = file_len(part);
            if let Some(s) = expected_size {
                if have == s {
                    return Ok(());
                }
                if have > s {
                    let _ = std::fs::remove_file(part);
                    have = 0;
                }
            }
            let mut req = self.agent.get(url).header("Accept-Encoding", "identity");
            if have > 0 {
                req = req.header("Range", &format!("bytes={have}-"));
            }
            let before = have;
            let result = req.call();
            let mut resp = match result {
                Ok(r) => r,
                Err(e) => {
                    stalls += 1;
                    if stalls >= 6 {
                        return Err(HttpError::Offline(e.to_string()));
                    }
                    log::warn!("{}: {e}; retrying", host_of(url));
                    sleep_with_control(control, backoff(stalls))?;
                    continue;
                }
            };
            let status = resp.status().as_u16();
            let append = match status {
                200 => false,
                206 => {
                    // Validate Content-Range: "bytes <start>-<end>/<total>"
                    let ok = resp
                        .headers()
                        .get("content-range")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.strip_prefix("bytes "))
                        .and_then(|v| v.split('-').next())
                        .and_then(|v| v.parse::<u64>().ok())
                        == Some(have);
                    if !ok {
                        let _ = std::fs::remove_file(part);
                        continue;
                    }
                    true
                }
                416 => {
                    let _ = std::fs::remove_file(part);
                    continue;
                }
                404 | 410 => {
                    return Err(HttpError::Status(status, "the file is no longer on the release page".into()))
                }
                429 | 500..=599 => {
                    stalls += 1;
                    if stalls >= 6 {
                        return Err(HttpError::Status(status, host_of(url)));
                    }
                    log::warn!("{} answered HTTP {status}; retrying", host_of(url));
                    sleep_with_control(control, backoff(stalls))?;
                    continue;
                }
                _ => return Err(HttpError::Status(status, host_of(url))),
            };
            if let Some(enc) = resp.headers().get("content-encoding").and_then(|v| v.to_str().ok()) {
                if enc != "identity" {
                    return Err(HttpError::Integrity(format!(
                        "unexpected Content-Encoding '{enc}' on binary artifact download"
                    )));
                }
            }
            let start = if append { have } else { 0 };
            let total = expected_size.unwrap_or_else(|| {
                resp.headers()
                    .get("content-length")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|l| l + start)
                    .unwrap_or(0)
            });
            if total > MAX_ARTIFACT {
                return Err(HttpError::Integrity(format!(
                    "the download exceeds the permitted size of {MAX_ARTIFACT} bytes"
                )));
            }
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(part)
                .map_err(|e| HttpError::Io(e.to_string()))?;
            let mut reader = resp.body_mut().with_config().limit(MAX_ARTIFACT).reader();
            let mut buf = vec![0u8; 128 * 1024];
            let mut done = start;
            let mut last_tick = Instant::now();
            let read_result: Result<(), HttpError> = loop {
                match control.load(Ordering::Relaxed) {
                    CANCEL => break Err(HttpError::Cancelled),
                    PAUSE => break Err(HttpError::Paused),
                    _ => {}
                }
                match reader.read(&mut buf) {
                    Ok(0) => break Ok(()),
                    Ok(n) => {
                        if let Err(e) = file.write_all(&buf[..n]) {
                            break Err(HttpError::Io(e.to_string()));
                        }
                        done += n as u64;
                        if total > 0 && done > total {
                            break Err(HttpError::Integrity(format!(
                                "the server sent more than the permitted size of {total} bytes"
                            )));
                        }
                        if last_tick.elapsed() >= Duration::from_millis(100) {
                            progress(done, total);
                            last_tick = Instant::now();
                        }
                    }
                    Err(e) => break Err(HttpError::Offline(e.to_string())),
                }
            };
            let _ = file.flush();
            drop(file);
            progress(done, total);
            match read_result {
                Ok(()) => {
                    if total > 0 && done < total {
                        // "the connection closed early ({got} of {want} bytes)"
                        log::warn!("the connection closed early ({done} of {total} bytes)");
                        if done > before {
                            stalls = 0;
                        } else {
                            stalls += 1;
                        }
                        if stalls >= 6 {
                            return Err(HttpError::Offline(
                                "The download paused because the connection keeps dropping".into(),
                            ));
                        }
                        sleep_with_control(control, backoff(stalls))?;
                        continue;
                    }
                    return Ok(());
                }
                Err(HttpError::Offline(e)) => {
                    if done > before {
                        stalls = 0;
                    } else {
                        stalls += 1;
                    }
                    if stalls >= 6 {
                        return Err(HttpError::Offline(e));
                    }
                    log::warn!("{}: {e}; resuming", host_of(url));
                    sleep_with_control(control, backoff(stalls.max(1)))?;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis((500u64 << attempt.min(5)).min(15_000))
}

fn sleep_with_control(control: &Control, d: Duration) -> Result<(), HttpError> {
    let end = Instant::now() + d;
    while Instant::now() < end {
        match control.load(Ordering::Relaxed) {
            CANCEL => return Err(HttpError::Cancelled),
            PAUSE => return Err(HttpError::Paused),
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Ok(())
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

pub fn file_len(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

pub fn host_of(url: &str) -> String {
    url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url).to_string()
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(to_hex(&h.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Rename with retries: antivirus scanners briefly lock fresh downloads
/// ("{path} is busy ({e}); retrying the rename").
pub fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..20 {
        let _ = std::fs::remove_file(to);
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                log::info!("{} is busy ({e}); retrying the rename", from.display());
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_hash() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(host_of("https://api.github.com/repos/a/b"), "api.github.com");
        assert_eq!(part_path(Path::new("C:/x/a.exe")), PathBuf::from("C:/x/a.exe.part"));
    }
}
