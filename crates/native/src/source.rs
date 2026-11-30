//! Release sources.
//!
//! 1. **Remote catalog** (`catalog.json` in the AnyCenter repo, ETag-cached): which apps exist,
//!    renames and notices. Plays the role of the ArtCraft API feed; the compiled-in catalog is
//!    the fallback.
//! 2. **GitHub API** `GET /repos/{repo}/releases?per_page=30` with ETag cache (`releases.json`).
//! 3. **github.com fallback** when the API is rate-limited and nothing is cached:
//!    `releases.atom` for tags + `releases/expanded_assets/{tag}` for asset links.

use std::path::Path;

use anycenter_catalog::paths::{read_json, write_json};
use anycenter_catalog::version::normalize_tag;
use anycenter_catalog::{now, Asset, Release, ReleaseCache, ReleaseCacheEntry, RemoteCatalog};
use serde::{Deserialize, Serialize};

use crate::http::{Fetched, Http, HttpError};

// ---------------------------------------------------------------------------
// GitHub API
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

pub fn parse_github_releases(json: &str) -> Result<Vec<Release>, String> {
    let raw: Vec<GhRelease> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(raw
        .into_iter()
        .filter(|r| !r.draft)
        .map(|r| Release {
            version: normalize_tag(&r.tag_name),
            name: r.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| r.tag_name.clone()),
            tag: r.tag_name,
            published_at: r.published_at.unwrap_or_default(),
            html_url: r.html_url,
            notes: r.body.unwrap_or_default(),
            prerelease: r.prerelease,
            assets: r
                .assets
                .into_iter()
                .map(|a| Asset {
                    sha256: a
                        .digest
                        .and_then(|d| d.strip_prefix("sha256:").map(|s| s.to_ascii_lowercase())),
                    name: a.name,
                    size: a.size,
                    url: a.browser_download_url,
                })
                .collect(),
        })
        .collect())
}

pub struct RepoReleases {
    pub releases: Vec<Release>,
    /// `true` when the answer came from the cache because the network failed.
    pub stale: bool,
    pub error: Option<HttpError>,
}

/// Fetch all releases of `repo`, using and updating the ETag cache.
pub fn github_releases(http: &Http, cache_path: &Path, repo: &str) -> RepoReleases {
    let mut cache: ReleaseCache = read_json(cache_path);
    let entry = cache.entries.get(repo).cloned().unwrap_or_default();
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=30");
    let have_cache = entry.fetched_at > 0;
    // An empty saved list is never trusted for a 304: GitHub would keep confirming it, so a
    // transient empty answer would hide every release until the repository changed.
    let etag = entry.etag.as_deref().filter(|_| have_cache && !entry.releases.is_empty());
    match http.get_text(&url, etag) {
        Ok(Fetched::NotModified) => {
            let mut e = entry;
            e.fetched_at = now();
            let releases = e.releases.clone();
            cache.entries.insert(repo.to_string(), e);
            save_cache(cache_path, &cache);
            RepoReleases { releases, stale: false, error: None }
        }
        Ok(Fetched::Body { text, etag }) => match parse_github_releases(&text) {
            Ok(releases) => {
                if releases.is_empty() && !entry.releases.is_empty() {
                    log::warn!("{repo}: GitHub listed no releases; keeping the {} saved ones", entry.releases.len());
                    return RepoReleases { releases: entry.releases, stale: true, error: None };
                }
                cache.entries.insert(
                    repo.to_string(),
                    ReleaseCacheEntry { etag, releases: releases.clone(), fetched_at: now() },
                );
                save_cache(cache_path, &cache);
                RepoReleases { releases, stale: false, error: None }
            }
            Err(e) => RepoReleases {
                releases: entry.releases,
                stale: true,
                error: Some(HttpError::Io(format!("GitHub sent an unreadable answer: {e}"))),
            },
        },
        Err(err) => {
            if have_cache {
                return RepoReleases { releases: entry.releases, stale: true, error: Some(err) };
            }
            // No saved answer: try github.com directly.
            match github_web_fallback(http, repo) {
                Ok(releases) if !releases.is_empty() => {
                    log::info!("{repo}: resolved {} releases from github.com", releases.len());
                    // Saved without an ETag or fetch time, so the API answer replaces it later.
                    cache.entries.insert(
                        repo.to_string(),
                        ReleaseCacheEntry { etag: None, releases: releases.clone(), fetched_at: 0 },
                    );
                    save_cache(cache_path, &cache);
                    RepoReleases { releases, stale: true, error: Some(err) }
                }
                _ => RepoReleases { releases: Vec::new(), stale: true, error: Some(err) },
            }
        }
    }
}

fn save_cache(path: &Path, cache: &ReleaseCache) {
    if let Err(e) = write_json(path, cache) {
        log::warn!("couldn't save the release cache: {e}");
    }
}

/// `releases.atom` + `expanded_assets` scrape. Sizes and digests are unknown here, so only
/// the release's `SHA256SUMS.txt` (if any) can verify these downloads.
fn github_web_fallback(http: &Http, repo: &str) -> Result<Vec<Release>, HttpError> {
    let atom = match http.get_text(&format!("https://github.com/{repo}/releases.atom"), None)? {
        Fetched::Body { text, .. } => text,
        Fetched::NotModified => return Ok(Vec::new()),
    };
    let mut out = Vec::new();
    for entry in atom.split("<entry>").skip(1).take(8) {
        let link = between(entry, "href=\"", "\"").unwrap_or_default();
        let Some(tag) = link.rsplit("/releases/tag/").next().filter(|t| !t.contains('/')) else {
            continue;
        };
        let tag = percent_decode(tag);
        let title = between(entry, "<title>", "</title>").unwrap_or(&tag).to_string();
        let updated = between(entry, "<updated>", "</updated>").unwrap_or_default().to_string();
        let assets_url = format!("https://github.com/{repo}/releases/expanded_assets/{tag}");
        let html = match http.get_text(&assets_url, None) {
            Ok(Fetched::Body { text, .. }) => text,
            _ => continue,
        };
        let prefix = format!("/{repo}/releases/download/");
        let mut assets = Vec::new();
        for piece in html.split("href=\"").skip(1) {
            let href = piece.split('"').next().unwrap_or_default();
            if let Some(rest) = href.strip_prefix(&prefix) {
                let name = percent_decode(rest.rsplit('/').next().unwrap_or_default());
                if !name.is_empty() && !assets.iter().any(|a: &Asset| a.name == name) {
                    assets.push(Asset {
                        name,
                        size: 0,
                        url: format!("https://github.com{href}"),
                        sha256: None,
                    });
                }
            }
        }
        out.push(Release {
            version: normalize_tag(&tag),
            name: html_unescape(&title),
            html_url: link.to_string(),
            tag,
            published_at: updated,
            notes: String::new(),
            prerelease: false,
            assets,
        });
    }
    Ok(out)
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)? + i;
    Some(&s[i..j])
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

/// Fetch and parse a release's `SHA256SUMS.txt` (`<hex>  <filename>` per line).
pub fn sha256sums(http: &Http, release: &Release) -> Vec<(String, String)> {
    let Some(asset) = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt") || a.name.eq_ignore_ascii_case("SHA256SUMS"))
    else {
        return Vec::new();
    };
    match http.get_text(&asset.url, None) {
        Ok(Fetched::Body { text, .. }) => parse_sha256sums(&text),
        _ => Vec::new(),
    }
}

pub fn parse_sha256sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (hash, name) = l.split_once(char::is_whitespace)?;
            let name = name.trim().trim_start_matches('*');
            (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
                .then(|| (hash.to_ascii_lowercase(), name.to_string()))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Remote catalog
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogCache {
    pub etag: Option<String>,
    pub fetched_at: u64,
    pub catalog: Option<RemoteCatalog>,
}

pub fn catalog_url() -> String {
    std::env::var("ANYCENTER_CATALOG_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| anycenter_catalog::REMOTE_CATALOG_URL.to_string())
}

pub fn load_cached_catalog(path: &Path) -> Option<RemoteCatalog> {
    read_json::<CatalogCache>(path).catalog
}

/// Refresh the remote catalog. A missing file (404) is normal: the built-in list is used.
pub fn refresh_catalog(http: &Http, path: &Path) -> Result<Option<RemoteCatalog>, HttpError> {
    let mut cache: CatalogCache = read_json(path);
    match http.get_text(&catalog_url(), cache.etag.as_deref().filter(|_| cache.catalog.is_some())) {
        Ok(Fetched::NotModified) => Ok(cache.catalog),
        Ok(Fetched::Body { text, etag }) => {
            let parsed: RemoteCatalog = serde_json::from_str(&text)
                .map_err(|e| HttpError::Io(format!("the catalog couldn't be read: {e}")))?;
            cache = CatalogCache { etag, fetched_at: now(), catalog: Some(parsed) };
            let _ = write_json(path, &cache);
            Ok(cache.catalog)
        }
        Err(HttpError::Status(404, _)) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_json() {
        let json = r#"[{"tag_name":"v0.7.0-windows","name":"AnyVector 0.7.0","published_at":"2026-11-24T23:13:22Z",
          "html_url":"https://github.com/toim22/AnyVector/releases/tag/v0.7.0-windows","body":"notes","prerelease":false,"draft":false,
          "assets":[{"name":"AnyVector-0.7.0-windows-x64-setup.exe","size":22223922,
          "browser_download_url":"https://example/a.exe","digest":"sha256:71F2"}]},
          {"tag_name":"v9","draft":true,"html_url":"","assets":[]}]"#;
        let r = parse_github_releases(json).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].version, "0.7.0");
        assert_eq!(r[0].assets[0].sha256.as_deref(), Some("71f2"));
    }

    #[test]
    fn sums() {
        let t = "be5fd5698c46549d6ce027624efd98d0a6965d5798e566a774998244de4d8811  AnyFont-0.1.0-setup.exe\r\n\
                 d003bbf0ad0f877c7bf5ecdd930f74cc65dc72a6be5363f20412bf8d9f4c9cfd *AnyFont-0.1.0-win-x64.zip\n";
        let s = parse_sha256sums(t);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].1, "AnyFont-0.1.0-win-x64.zip");
        assert_eq!(percent_decode("v1.0%2B1"), "v1.0+1");
    }
}
