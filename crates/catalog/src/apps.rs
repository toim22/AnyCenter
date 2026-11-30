//! Compiled-in catalog of the Any Suite. The remote `catalog.json` (same schema) can add or
//! override entries without shipping a new launcher.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Feature {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppDef {
    /// Stable id used in settings, ledger and file names: `anyvector`.
    pub slug: String,
    pub name: String,
    pub tagline: String,
    /// GitHub `owner/repo`.
    pub repo: String,
    pub summary: String,
    pub features: Vec<Feature>,
    pub platforms: String,
    /// Inno Setup `AppId` (with braces). Registry key is `{AppId}_is1`.
    pub inno_app_id: Option<String>,
    /// Main executable inside the install folder.
    pub exe: String,
    /// Other names the product shipped under (detection + asset matching).
    pub former_names: Vec<String>,
    /// Accent colour for cards (`#rrggbb`).
    pub accent: String,
    pub category: String,
    pub community: bool,
    pub homepage: Option<String>,
    /// Lower sorts first in "Suite" order.
    pub order: u32,
    /// Search words that are never shown: similar products people already know and generic
    /// terms in several languages ("Corel" finds AnyVector). See [`crate::search`].
    pub keywords: Vec<String>,
}

impl Default for AppDef {
    fn default() -> Self {
        AppDef {
            slug: String::new(),
            name: String::new(),
            tagline: String::new(),
            repo: String::new(),
            summary: String::new(),
            features: Vec::new(),
            platforms: "Windows".into(),
            inno_app_id: None,
            exe: String::new(),
            former_names: Vec::new(),
            accent: "#5b8cff".into(),
            category: String::new(),
            community: false,
            homepage: None,
            order: 100,
            keywords: Vec::new(),
        }
    }
}

impl AppDef {
    pub fn github_url(&self) -> String {
        format!("https://github.com/{}", self.repo)
    }
    pub fn releases_url(&self) -> String {
        format!("https://github.com/{}/releases", self.repo)
    }
    pub fn issues_url(&self) -> String {
        format!("https://github.com/{}/issues", self.repo)
    }
    pub fn website(&self) -> String {
        self.homepage.clone().unwrap_or_else(|| self.github_url())
    }
    /// All names this app may appear under (registry DisplayName, asset prefixes).
    pub fn all_names(&self) -> Vec<String> {
        let mut v = vec![self.name.clone()];
        v.extend(self.former_names.iter().cloned());
        v
    }
    /// `#rrggbb` → (r, g, b).
    pub fn accent_rgb(&self) -> (u8, u8, u8) {
        let h = self.accent.trim_start_matches('#');
        let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("80"), 16).unwrap_or(128);
        (p(0), p(2), p(4))
    }
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn f(title: &str, body: &str) -> Feature {
    Feature { title: title.into(), body: body.into() }
}

pub fn builtin_catalog() -> Vec<AppDef> {
    vec![
        AppDef {
            slug: "anyvector".into(),
            name: "AnyVector".into(),
            tagline: "Professional vector graphics".into(),
            repo: "toim22/AnyVector".into(),
            summary: "A fast, native vector illustration and layout editor. Draw with pens and \
                      shapes, edit paths node by node, set type, and export print-ready PDF, SVG \
                      and PNG, with import of CorelDRAW and other common formats."
                .into(),
            features: vec![
                f("Precise drawing", "Pen, Bezier and shape tools with snapping, guides and node editing."),
                f("Typography", "Rich text, live font preview and text on a path."),
                f("Import and export", "PDF, SVG, PNG and CorelDRAW import for existing artwork."),
                f("Native speed", "Written in Rust and rendered on the GPU."),
            ],
            platforms: "Windows, Linux".into(),
            inno_app_id: Some("{6B1E3E52-7C4D-4E0B-9A3F-2B8E5D7C1A90}".into()),
            exe: "anyvector.exe".into(),
            accent: "#2ed596".into(),
            category: "Design".into(),
            order: 10,
            keywords: words(crate::keywords::ANYVECTOR),
            ..AppDef::default()
        },
        AppDef {
            slug: "anyfont".into(),
            name: "AnyFont".into(),
            tagline: "Fast, friendly font manager".into(),
            repo: "toim22/AnyFont".into(),
            summary: "Browse, preview, compare, install and organise every font on your PC. \
                      Collections, activation without installing, and instant search across \
                      thousands of families."
                .into(),
            features: vec![
                f("Instant preview", "Type your own sample text and compare families side by side."),
                f("Collections", "Group fonts by project and activate them only when needed."),
                f("Clean installs", "Install or remove fonts for your account or for everyone."),
            ],
            platforms: "Windows".into(),
            inno_app_id: Some("{80A727BB-0AF4-4B46-A41E-269BD512170B}".into()),
            exe: "anyfont.exe".into(),
            accent: "#f5b942".into(),
            category: "Design".into(),
            order: 20,
            keywords: words(crate::keywords::ANYFONT),
            ..AppDef::default()
        },
        AppDef {
            slug: "anycapture".into(),
            name: "AnyCapture".into(),
            tagline: "Screen capture, recording and image editor".into(),
            repo: "toim22/AnyCapture".into(),
            summary: "Capture regions, windows or the full screen, record video, and annotate \
                      the result in a built-in editor. Free and open source."
                .into(),
            features: vec![
                f("Every kind of capture", "Region, window, full screen and delayed captures."),
                f("Screen recording", "Record video of your screen."),
                f("Editor", "Arrows, text, blur, highlights and crop in the AnyCapture Editor."),
            ],
            platforms: "Windows".into(),
            inno_app_id: Some("{C59F0FFC-FF4A-4107-8483-9934772DA4EB}".into()),
            exe: "AnyCapture.exe".into(),
            former_names: vec!["Snapnab".into()],
            accent: "#ff5c8a".into(),
            category: "Productivity".into(),
            order: 30,
            keywords: words(crate::keywords::ANYCAPTURE),
            ..AppDef::default()
        },
    ]
}
