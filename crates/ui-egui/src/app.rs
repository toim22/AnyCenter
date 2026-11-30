//! The eframe App: navigation, library (grid/table), details, settings, activity, banners,
//! dialogs and toasts. It never does network or installer I/O itself: everything goes
//! through [`Backend`] commands, and the frame renders from a [`Model`] snapshot.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, TextureHandle, Vec2};

use anycenter_catalog::{
    launcher_version, now, CheckEvery, Filter, PackageKind, Roots, Settings, SortKey, ThemeChoice, VersionTrack,
    ViewMode, LAUNCHER_NAME, LAUNCHER_REPO,
};
use anycenter_native::backend::{Activity, LauncherView};
use anycenter_native::{pins, AppView, Backend, Command, Event, JobKind, Model, Phase, Status};
use anycenter_update::{Mode, Progress};

/// Updates the tray icon's tooltip (owned by the app binary).
pub type TooltipSetter = Box<dyn Fn(&str)>;

use crate::i18n::{self, t, tf};
use crate::theme::{self, palette, ACCENT, ACCENT_2, DANGER, SUCCESS, WARNING};

/// Requests from outside the UI (tray menu, second instance).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiRequest {
    Show,
    CheckForUpdates,
    UpdateAll,
    Open(String),
    Quit,
}

pub struct AppInit {
    pub backend: Backend,
    pub settings: Settings,
    pub roots: Roots,
    pub requests: Receiver<UiRequest>,
    /// Set when the app should exit (tray Quit / self-update restart).
    pub quit: Arc<AtomicBool>,
    /// Called with the tray tooltip whenever the update count changes.
    pub set_tray_tooltip: Option<TooltipSetter>,
    pub last_self_update: Option<Result<String, String>>,
    pub start_page: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Page {
    Library,
    Details(String),
    Activity,
    Settings,
}

enum Dialog {
    ConfirmUninstall(String),
    Notes { title: String, body: String, url: String },
    /// Offered once per session when a newer AnyCenter is published.
    LauncherUpdate(anycenter_catalog::Release),
    /// AnyCenter's release notes, newest first.
    WhatsNew,
    /// Every published version of an app, to install one; `stay` keeps it (no update offers).
    ChooseVersion { slug: String, stay: bool },
}

#[derive(Default)]
struct SelfUpdateUi {
    running: bool,
    done: u64,
    total: u64,
    stage: String,
    error: Option<String>,
    restart: bool,
}

struct Toast {
    text: String,
    error: bool,
    at: Instant,
}

pub struct LauncherApp {
    backend: Backend,
    roots: Roots,
    settings: Settings,
    dirty: bool,
    model: Model,
    page: Page,
    search: String,
    focus_search: bool,
    dialog: Option<Dialog>,
    toasts: Vec<Toast>,
    requests: Receiver<UiRequest>,
    quit: Arc<AtomicBool>,
    quitting: bool,
    set_tray_tooltip: Option<TooltipSetter>,
    last_title: String,
    logo: TextureHandle,
    icons: HashMap<String, TextureHandle>,
    /// Grayscale copies for apps that aren't installed.
    icons_gray: HashMap<String, TextureHandle>,
    self_update: Arc<Mutex<SelfUpdateUi>>,
    self_update_control: Arc<AtomicU8>,
    update_mode: Mode,
    /// The "AnyCenter X is available" dialog was offered this session.
    launcher_prompted: bool,
    applied_theme: Option<ThemeChoice>,
    applied_language: String,
}

fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    load_png_with(ctx, name, bytes, false)
}

fn load_png_with(ctx: &egui::Context, name: &str, bytes: &[u8], gray: bool) -> Option<TextureHandle> {
    let mut img = image::load_from_memory(bytes).ok()?.to_rgba8();
    if gray {
        for px in img.pixels_mut() {
            let [r, g, b, a] = px.0;
            let l = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) as u8;
            px.0 = [l, l, l, a];
        }
    }
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

pub static LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo-256.png");
static BUNDLED_ICONS: &[(&str, &[u8])] = &[
    ("anyvector", include_bytes!("../../../assets/apps/anyvector.png")),
    ("anyfont", include_bytes!("../../../assets/apps/anyfont.png")),
    ("anycapture", include_bytes!("../../../assets/apps/anycapture.png")),
];

impl LauncherApp {
    pub fn new(cc: &eframe::CreationContext<'_>, init: AppInit) -> Self {
        let ctx = &cc.egui_ctx;
        i18n::set_language(&init.settings.language);
        theme::apply(ctx, init.settings.theme);
        theme::install_fonts(ctx, i18n::resolve(&init.settings.language));
        let logo = load_png(ctx, "logo", LOGO_PNG).expect("embedded logo");
        let icons = BUNDLED_ICONS
            .iter()
            .filter_map(|(slug, bytes)| load_png(ctx, slug, bytes).map(|t| (slug.to_string(), t)))
            .collect();
        let icons_gray = BUNDLED_ICONS
            .iter()
            .filter_map(|(slug, bytes)| load_png_with(ctx, &format!("{slug}-gray"), bytes, true).map(|t| (slug.to_string(), t)))
            .collect();
        let mut toasts = Vec::new();
        match &init.last_self_update {
            Some(Ok(v)) => toasts.push(Toast {
                text: tf("AnyCenter was updated to {version}", &[("version", v)]),
                error: false,
                at: Instant::now(),
            }),
            Some(Err(e)) => toasts.push(Toast {
                text: tf("The last self-update didn't install: {e}", &[("e", e)]),
                error: true,
                at: Instant::now(),
            }),
            None => {}
        }
        let update_mode = anycenter_update::mode(&init.roots);
        let page = match init.start_page {
            Some(s) => Page::Details(s),
            None => Page::Library,
        };
        let language = init.settings.language.clone();
        let theme_choice = init.settings.theme;
        LauncherApp {
            model: init.backend.model(),
            backend: init.backend,
            roots: init.roots,
            settings: init.settings,
            dirty: false,
            page,
            search: String::new(),
            focus_search: false,
            dialog: None,
            toasts,
            requests: init.requests,
            quit: init.quit,
            quitting: false,
            set_tray_tooltip: init.set_tray_tooltip,
            last_title: String::new(),
            logo,
            icons,
            icons_gray,
            self_update: Arc::new(Mutex::new(SelfUpdateUi::default())),
            self_update_control: Arc::new(AtomicU8::new(0)),
            update_mode,
            launcher_prompted: false,
            applied_theme: Some(theme_choice),
            applied_language: language,
        }
    }

    // -----------------------------------------------------------------------
    // State plumbing
    // -----------------------------------------------------------------------

    fn changed(&mut self) {
        self.dirty = true;
    }

    fn send(&self, c: Command) {
        self.backend.send(c);
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toasts.push(Toast { text: text.into(), error, at: Instant::now() });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn drain_events(&mut self) {
        for e in self.backend.poll_events() {
            match e {
                Event::Info(s) => self.toast(s, false),
                Event::Error(s) => self.toast(s, true),
                Event::Notified { slug, version } => {
                    self.settings.notified.insert(slug, version);
                    self.dirty = true;
                }
                Event::LastCheck(t) => {
                    self.settings.last_check = Some(t);
                    self.dirty = true;
                }
                Event::Launched { slug } => {
                    *self.settings.launches.entry(slug.clone()).or_insert(0) += 1;
                    self.settings.last_launched.insert(slug, now());
                    self.dirty = true;
                }
                Event::Renamed { old, new } => rename_slug(&mut self.settings, &old, &new, &mut self.dirty),
            }
        }
    }

    fn handle_requests(&mut self, ctx: &egui::Context) {
        while let Ok(r) = self.requests.try_recv() {
            match r {
                UiRequest::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                UiRequest::CheckForUpdates => self.send(Command::Refresh { force: true }),
                UiRequest::UpdateAll => self.send(Command::UpdateAll),
                UiRequest::Open(slug) => {
                    if self.model.app(&slug).is_some() {
                        self.page = Page::Details(slug);
                    }
                }
                UiRequest::Quit => self.begin_quit(ctx),
            }
        }
        if self.quit.load(Ordering::Relaxed) && !self.quitting {
            self.begin_quit(ctx);
        }
    }

    fn begin_quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        self.quit.store(true, Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn persist(&mut self, frame: &mut eframe::Frame) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(storage) = frame.storage_mut() {
            eframe::set_value(storage, "settings", &self.settings);
            storage.flush();
        }
        self.send(Command::Settings(Box::new(self.settings.clone())));
    }

    fn update_title_and_tray(&mut self, ctx: &egui::Context) {
        let n = self.model.updates().len();
        let title = match n {
            0 => LAUNCHER_NAME.to_string(),
            1 => format!("{LAUNCHER_NAME} · {}", t("1 update available")),
            n => format!("{LAUNCHER_NAME} · {}", tf("{n} updates available", &[("n", &n.to_string())])),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            if let Some(f) = &self.set_tray_tooltip {
                f(&title);
            }
            self.last_title = title;
        }
    }

    // -----------------------------------------------------------------------
    // Frame
    // -----------------------------------------------------------------------

    fn ui(&mut self, ctx: &egui::Context) {
        let dark = theme::is_dark(ctx);
        let p = palette(dark);
        self.keyboard(ctx);

        egui::TopBottomPanel::top("header")
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(16, 10)))
            .show(ctx, |ui| self.header(ui));

        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(210.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 14)))
            .show(ctx, |ui| self.nav(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(Margin::symmetric(20, 16)))
            .show(ctx, |ui| {
                self.banners(ui);
                match self.page.clone() {
                    Page::Library => self.library(ui),
                    Page::Details(slug) => self.details(ui, &slug),
                    Page::Activity => self.activity(ui),
                    Page::Settings => self.settings_page(ui, ctx),
                }
            });

        self.dialogs(ctx);
        self.toasts_ui(ctx);
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        let (find, esc, f5) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::F5),
            )
        });
        if find {
            self.page = Page::Library;
            self.focus_search = true;
        }
        if esc {
            if self.dialog.is_some() {
                self.dialog = None;
            } else if self.page != Page::Library {
                self.page = Page::Library;
            } else {
                self.search.clear();
            }
        }
        if f5 {
            self.send(Command::Refresh { force: true });
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(30.0)).corner_radius(7));
            ui.label(RichText::new(LAUNCHER_NAME).size(19.0).strong());
            ui.add_space(24.0);
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(format!("🔍  {}", t("Search apps  (Ctrl+F)")))
                    .desired_width(300.0)
                    .margin(Margin::symmetric(10, 6)),
            );
            if self.focus_search {
                search.request_focus();
                self.focus_search = false;
            }
            if search.changed() && self.page != Page::Library {
                self.page = Page::Library;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("⚙").on_hover_text(t("Settings")).clicked() {
                    self.page = Page::Settings;
                }
                let (icon, tip) = match self.settings.view {
                    ViewMode::Grid => ("☰", t("Show as a list")),
                    ViewMode::Table => ("▦", t("Show as cards")),
                };
                if ui.button(icon).on_hover_text(tip).clicked() {
                    self.settings.view = match self.settings.view {
                        ViewMode::Grid => ViewMode::Table,
                        ViewMode::Table => ViewMode::Grid,
                    };
                    self.changed();
                }
                self.language_picker(ui, "header-lang");
                if self.model.checking {
                    ui.add(egui::Spinner::new().size(16.0));
                    ui.label(RichText::new(t("Checking…")).weak());
                } else if ui.button(format!("⟳ {}", t("Refresh"))).on_hover_text(t("Check for updates (F5)")).clicked() {
                    self.send(Command::Refresh { force: true });
                }
                let n = self.model.updates().len();
                if n > 0 {
                    let label = if n == 1 { t("Update 1 app") } else { tf("Update {n} apps", &[("n", &n.to_string())]) };
                    if ui.add(primary_button(&label, SUCCESS)).clicked() {
                        self.send(Command::UpdateAll);
                    }
                }
            });
        });
    }

    /// Language list (also in Settings). Shows the language in use, in its own words.
    fn language_picker(&mut self, ui: &mut egui::Ui, id: &str) {
        let shown = if self.settings.language == "auto" {
            format!("🌐 {}", i18n::language_for("auto").label)
        } else {
            format!("🌐 {}", i18n::language_for(&self.settings.language).label)
        };
        let before = self.settings.language.clone();
        egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut self.settings.language, "auto".to_string(), t("Automatic (Windows language)"));
            ui.separator();
            for l in i18n::LANGUAGES {
                let selected = self.settings.language != "auto" && i18n::resolve(&self.settings.language) == l.code;
                if ui.selectable_label(selected, l.label).clicked() {
                    self.settings.language = l.code.to_string();
                }
            }
        })
        .response
        .on_hover_text(t("Language"));
        if self.settings.language != before {
            self.changed();
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        let counts = self.counts();
        ui.label(RichText::new(t("LIBRARY")).small().weak().strong());
        ui.add_space(2.0);
        let entries = [
            (Filter::All, "▦", t("All apps"), counts.0),
            (Filter::Installed, "✔", t("Installed"), counts.1),
            (Filter::Updates, "⬆", t("Updates"), counts.2),
            (Filter::NotInstalled, "⬇", t("Not installed"), counts.3),
        ];
        for (f, icon, label, n) in entries {
            let selected = self.page == Page::Library && self.settings.filter == f;
            if nav_item(ui, icon, &label, Some(n), selected, f == Filter::Updates && n > 0).clicked() {
                self.settings.filter = f;
                self.page = Page::Library;
                self.changed();
            }
        }
        if counts.4 > 0 {
            let selected = self.page == Page::Library && self.settings.filter == Filter::Hidden;
            if nav_item(ui, "👁", &t("Hidden"), Some(counts.4), selected, false).clicked() {
                self.settings.filter = Filter::Hidden;
                self.page = Page::Library;
                self.changed();
            }
        }
        ui.add_space(14.0);
        ui.label(RichText::new(t("ANYCENTER")).small().weak().strong());
        ui.add_space(2.0);
        let busy = self.model.apps.iter().filter(|a| a.job.is_some()).count();
        if nav_item(ui, "⏱", &t("Activity"), (busy > 0).then_some(busy), self.page == Page::Activity, busy > 0).clicked() {
            self.page = Page::Activity;
        }
        if nav_item(ui, "⚙", &t("Settings"), None, self.page == Page::Settings, false).clicked() {
            self.page = Page::Settings;
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.hyperlink_to(RichText::new("GitHub").small(), format!("https://github.com/{LAUNCHER_REPO}"));
                ui.label(RichText::new(format!("v{}", launcher_version())).small().weak());
                if ui.link(RichText::new(t("What's new")).small()).clicked() {
                    self.dialog = Some(Dialog::WhatsNew);
                }
            });
            let status = self.check_status_line();
            ui.label(RichText::new(status).small().weak());
            // A declined AnyCenter update stays one click away here.
            let running = self.self_update.lock().map(|s| s.running).unwrap_or(false);
            if let Some(latest) = self.model.launcher.latest.clone().filter(|_| self.model.launcher.update_available() && !running) {
                ui.add_space(4.0);
                if nav_item(ui, "⬆", &tf("Update AnyCenter to {version}", &[("version", &latest.version)]), None, false, false)
                    .on_hover_text(t("A new version of AnyCenter is available"))
                    .clicked()
                {
                    self.dialog = Some(Dialog::LauncherUpdate(latest));
                }
            }
        });
    }

    fn check_status_line(&self) -> String {
        if self.model.checking {
            return t("Checking…");
        }
        if let Some(until) = self.model.rate_limited_until {
            let mins = until.saturating_sub(now()).div_ceil(60).max(1);
            return tf("GitHub limit hit; back in {min} min", &[("min", &mins.to_string())]);
        }
        if self.model.offline.is_some() {
            return t("Offline");
        }
        match self.model.last_check.or(self.settings.last_check) {
            Some(t0) => tf("Checked {ago}", &[("ago", &ago(t0))]),
            None => t("Not checked yet"),
        }
    }

    /// (all, installed, updates, not installed, hidden)
    fn counts(&self) -> (usize, usize, usize, usize, usize) {
        let visible: Vec<&AppView> = self
            .model
            .apps
            .iter()
            .filter(|a| !self.settings.is_hidden(&a.def.slug))
            .filter(|a| !(self.settings.hide_community_apps && a.def.community))
            .collect();
        (
            visible.len(),
            visible.iter().filter(|a| a.installed.is_some()).count(),
            visible.iter().filter(|a| a.status() == Status::UpdateAvailable).count(),
            visible.iter().filter(|a| a.installed.is_none()).count(),
            self.model.apps.iter().filter(|a| self.settings.is_hidden(&a.def.slug)).count(),
        )
    }

    // -----------------------------------------------------------------------
    // Banners
    // -----------------------------------------------------------------------

    fn banners(&mut self, ui: &mut egui::Ui) {
        // Launcher self-update.
        let launcher: LauncherView = self.model.launcher.clone();
        let su = self.self_update.lock().map(|s| (s.running, s.done, s.total, s.stage.clone(), s.error.clone(), s.restart)).ok();
        if let Some((true, done, total, stage, _, restart)) = &su {
            banner(ui, ACCENT, |ui| {
                ui.add(egui::Spinner::new());
                let text = if *restart {
                    t("AnyCenter is restarting to finish its update")
                } else if *total > 0 {
                    format!("{stage} {} / {}", bytes(*done), bytes(*total))
                } else {
                    stage.clone()
                };
                ui.label(text);
                if *total > 0 {
                    ui.add(egui::ProgressBar::new(*done as f32 / *total as f32).desired_width(180.0));
                }
                if !*restart && ui.button(t("Cancel")).clicked() {
                    self.self_update_control.store(anycenter_native::http::CANCEL, Ordering::Relaxed);
                }
            });
        } else if launcher.update_available() {
            // On opening AnyCenter (once the first check found it), offer the new version once.
            // Declining leaves "Update AnyCenter" in the sidebar and in Settings.
            if !self.launcher_prompted && self.dialog.is_none() {
                self.launcher_prompted = true;
                if let Some(latest) = launcher.latest.clone() {
                    self.dialog = Some(Dialog::LauncherUpdate(latest));
                }
            }
            if let Some((_, _, _, _, Some(err), _)) = &su {
                let err = err.clone();
                banner(ui, DANGER, |ui| {
                    ui.label("⚠");
                    ui.label(tf("AnyCenter couldn't update: {e}", &[("e", &err)]));
                });
            }
        }

        // Notices from the remote catalog.
        let notices: Vec<_> = self
            .model
            .notices
            .iter()
            .filter(|n| !self.settings.dismissed_notices.contains(&n.id))
            .cloned()
            .collect();
        for n in notices {
            let color = if n.alert { WARNING } else { ACCENT };
            banner(ui, color, |ui| {
                ui.label(RichText::new(if n.alert { "⚠" } else { "📣" }).size(16.0));
                ui.vertical(|ui| {
                    ui.label(RichText::new(&n.title).strong());
                    if !n.body.is_empty() {
                        ui.label(RichText::new(&n.body).small());
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(t("Dismiss")).clicked() {
                        self.settings.dismissed_notices.push(n.id.clone());
                        self.dirty = true;
                    }
                    if let Some(link) = &n.link {
                        if ui.button(t("Learn more")).clicked() {
                            let _ = webbrowser::open(link);
                        }
                    }
                });
            });
        }

        // Network state.
        if let Some(until) = self.model.rate_limited_until {
            let mins = until.saturating_sub(now()).div_ceil(60).max(1).to_string();
            banner(ui, WARNING, |ui| {
                ui.label("⏳");
                ui.label(tf(
                    "GitHub's hourly limit was reached; full details return in {min} min. Saved information is shown meanwhile.",
                    &[("min", &mins)],
                ));
            });
        } else if let Some(e) = &self.model.offline {
            let e = e.clone();
            banner(ui, WARNING, |ui| {
                ui.label("📡");
                ui.label(t("Couldn't check for updates. Showing saved information.")).on_hover_text(e);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(t("Try again")).clicked() {
                        self.send(Command::Refresh { force: true });
                    }
                });
            });
        }
    }

    fn start_self_update(&mut self, ctx: &egui::Context, release: anycenter_catalog::Release) {
        let state = self.self_update.clone();
        if let Ok(mut s) = state.lock() {
            *s = SelfUpdateUi { running: true, stage: t("Downloading…"), ..Default::default() };
        }
        self.self_update_control.store(0, Ordering::Relaxed);
        let control = self.self_update_control.clone();
        let http = self.backend.http();
        let roots = self.roots.clone();
        let mode = self.update_mode.clone();
        let quit = self.quit.clone();
        let ctx = ctx.clone();
        let verifying = t("Verifying…");
        std::thread::spawn(move || {
            let mut progress = |p: Progress| {
                if let Ok(mut s) = state.lock() {
                    match p {
                        Progress::Downloading { done, total } => {
                            s.done = done;
                            s.total = total;
                        }
                        Progress::Verifying => {
                            s.stage = verifying.clone();
                            s.total = 0;
                        }
                        Progress::Restarting => s.restart = true,
                    }
                }
                ctx.request_repaint();
            };
            let r = anycenter_update::start(&http, &roots, &release, &mode, &control, &mut progress);
            if let Ok(mut s) = state.lock() {
                match r {
                    Ok(()) => {
                        s.restart = true;
                        quit.store(true, Ordering::Relaxed);
                    }
                    Err(e) => {
                        log::warn!("self-update: {e}");
                        s.running = false;
                        s.error = Some(e);
                    }
                }
            }
            ctx.request_repaint();
        });
    }

    // -----------------------------------------------------------------------
    // Library
    // -----------------------------------------------------------------------

    fn visible_apps(&self) -> Vec<AppView> {
        let q = self.search.trim();
        let mut apps: Vec<AppView> = self
            .model
            .apps
            .iter()
            .filter(|a| {
                let hidden = self.settings.is_hidden(&a.def.slug);
                match self.settings.filter {
                    Filter::Hidden => hidden,
                    _ if hidden => false,
                    Filter::All => true,
                    Filter::Installed => a.installed.is_some(),
                    Filter::Updates => a.has_update(),
                    Filter::NotInstalled => a.installed.is_none(),
                }
            })
            .filter(|a| !(self.settings.hide_community_apps && a.def.community))
            .filter(|a| anycenter_catalog::search::matches(&a.def, q))
            .cloned()
            .collect();
        let launches = |a: &AppView| self.settings.launches.get(&a.def.slug).copied().unwrap_or(0);
        let rank = |a: &AppView| match a.status() {
            Status::Busy => 0,
            Status::UpdateAvailable => 1,
            Status::UpToDate | Status::NewerThanPublished => 2,
            Status::Available => 3,
            _ => 4,
        };
        match self.settings.sort {
            SortKey::Suite => apps.sort_by_key(|a| a.def.order),
            SortKey::Name => apps.sort_by_key(|a| a.def.name.to_lowercase()),
            SortKey::Status => apps.sort_by_key(|a| (rank(a), a.def.order)),
            SortKey::Released => apps.sort_by(|a, b| {
                let d = |x: &AppView| x.target.as_ref().map(|r| r.published_at.clone()).unwrap_or_default();
                d(b).cmp(&d(a))
            }),
            SortKey::Frequent => apps.sort_by_key(|a| std::cmp::Reverse(launches(a))),
        }
        if self.settings.sort_descending {
            apps.reverse();
        }
        apps
    }

    /// The apps in the order the library shows them (installed first), for the details
    /// view's previous/next buttons.
    fn library_order(&self) -> Vec<String> {
        let apps = self.visible_apps();
        let (inst, not): (Vec<_>, Vec<_>) = apps.into_iter().partition(|a| a.installed.is_some());
        inst.into_iter().chain(not).map(|a| a.def.slug).collect()
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let title = match self.settings.filter {
                Filter::All => t("All apps"),
                Filter::Installed => t("Installed"),
                Filter::Updates => t("Updates"),
                Filter::NotInstalled => t("Not installed"),
                Filter::Hidden => t("Hidden"),
            };
            ui.heading(RichText::new(title).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let arrow = if self.settings.sort_descending { "⬇" } else { "⬆" };
                if ui.small_button(arrow).on_hover_text(t("Reverse order")).clicked() {
                    self.settings.sort_descending = !self.settings.sort_descending;
                    self.changed();
                }
                let before = self.settings.sort;
                egui::ComboBox::from_id_salt("sort")
                    .selected_text(sort_label(self.settings.sort))
                    .show_ui(ui, |ui| {
                        for s in [SortKey::Suite, SortKey::Name, SortKey::Status, SortKey::Released, SortKey::Frequent] {
                            ui.selectable_value(&mut self.settings.sort, s, sort_label(s));
                        }
                    });
                ui.label(RichText::new(t("Sort by")).weak());
                if before != self.settings.sort {
                    self.changed();
                }
            });
        });
        ui.add_space(6.0);

        let apps = self.visible_apps();
        if apps.is_empty() {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("📦").size(40.0));
                let msg = if !self.search.is_empty() {
                    t("No apps match your search.")
                } else if self.settings.filter == Filter::Updates {
                    t("Everything is up to date.")
                } else {
                    t("Nothing here yet.")
                };
                ui.label(RichText::new(msg).size(16.0).weak());
            });
            return;
        }

        // Installed apps above, the ones not installed yet below.
        let (installed, not_installed): (Vec<AppView>, Vec<AppView>) =
            apps.into_iter().partition(|a| a.installed.is_some());
        let sections = [(t("INSTALLED"), installed), (t("NOT INSTALLED"), not_installed)];
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let mut first = true;
            for (title, list) in sections {
                if list.is_empty() {
                    continue;
                }
                if !first {
                    ui.add_space(14.0);
                }
                first = false;
                section_label(ui, &title, list.len());
                match self.settings.view {
                    ViewMode::Grid => self.grid(ui, &list),
                    ViewMode::Table => self.table(ui, &list),
                }
            }
        });
    }

    fn grid(&mut self, ui: &mut egui::Ui, apps: &[AppView]) {
        let spacing = 16.0;
        let min_w = 300.0;
        let avail = ui.available_width();
        let cols = ((avail + spacing) / (min_w + spacing)).floor().max(1.0) as usize;
        let w = (avail - spacing * (cols as f32 - 1.0)) / cols as f32;
        for row in apps.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;
                for a in row {
                    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(w);
                        self.card(ui, a);
                    });
                }
            });
            ui.add_space(spacing - 8.0);
        }
    }

    /// App icon; `color` false draws it in grayscale (apps that aren't installed).
    fn app_icon(&self, ui: &mut egui::Ui, a: &AppView, size: f32, color: bool) {
        let tex = if color { self.icons.get(&a.def.slug) } else { self.icons_gray.get(&a.def.slug) };
        match tex {
            Some(tex) => {
                ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::splat(size)).corner_radius((size * 0.22) as u8));
            }
            None => {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
                let accent = app_accent(a, color);
                ui.painter().rect_filled(rect, size * 0.22, accent);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    a.def.name.chars().next().unwrap_or('?').to_string(),
                    egui::FontId::proportional(size * 0.5),
                    Color32::WHITE,
                );
            }
        }
    }

    fn card(&mut self, ui: &mut egui::Ui, a: &AppView) {
        let p = palette(theme::is_dark(ui.ctx()));
        let installed = a.installed.is_some();
        // The card's background takes the click; buttons inside it are on top and keep theirs,
        // so a single click opens the details and the ⋯ menu opens with one click too.
        let resp = ui.scope_builder(egui::UiBuilder::new().id_salt(("card", &a.def.slug)).sense(Sense::click()), |ui| {
            let hovered = ui.response().contains_pointer();
            // Apps that aren't installed are drawn in grays until the pointer is on them.
            let colored = installed || hovered;
            let accent = app_accent(a, colored);
            let frame = egui::Frame::new()
                .fill(if hovered { p.card_hover } else { p.card })
                .stroke(Stroke::new(1.0_f32, if hovered { accent.gamma_multiply(0.8) } else { p.border }))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_min_height(176.0);
                    ui.horizontal(|ui| {
                        self.app_icon(ui, a, 52.0, colored);
                        ui.vertical(|ui| {
                            let name = RichText::new(&a.def.name).size(17.0).strong();
                            ui.label(if colored { name } else { name.color(p.weak) });
                            ui.label(RichText::new(&a.def.tagline).weak());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            self.more_button(ui, a);
                        });
                    });
                    ui.add_space(6.0);
                    self.release_line(ui, a);
                    if installed || a.job.is_some() {
                        self.status_line(ui, a);
                    }
                    ui.add_space(4.0);
                    if a.job.is_some() {
                        self.job_ui(ui, a);
                    } else {
                        if let Some(e) = &a.error {
                            ui.label(RichText::new(format!("⚠ {e}")).color(DANGER).small());
                        }
                        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                            ui.horizontal(|ui| self.primary_action(ui, a, accent));
                        });
                    }
                });
            // Accent strip on the left edge.
            let rect = frame.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 18.0), Vec2::new(3.0, 34.0)),
                2.0,
                accent,
            );
        });
        if resp.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.page = Page::Details(a.def.slug.clone());
        }
    }

    /// "Latest 0.6.1 · Nov 11, 2026": the newest release, installed or not.
    fn release_line(&self, ui: &mut egui::Ui, a: &AppView) {
        let text = match (&a.target, a.status()) {
            (Some(r), _) => tf("Latest {v} · {date}", &[("v", &r.version), ("date", &pretty_date(&r.published_at))]),
            (None, Status::Checking) => t("Checking…"),
            (None, _) => t("No release published yet for this system"),
        };
        ui.label(RichText::new(text).small().weak());
    }

    /// The ⋯ button and its menu.
    fn more_button(&mut self, ui: &mut egui::Ui, a: &AppView) {
        ui.menu_button(RichText::new("⋯").size(18.0), |ui| self.app_menu(ui, a))
            .response
            .on_hover_text(t("More options"));
    }

    fn status_line(&self, ui: &mut egui::Ui, a: &AppView) {
        let latest = a.latest_version().unwrap_or("—");
        let (text, color) = match (a.status(), &a.installed) {
            (Status::Checking, _) => (t("Checking…"), None),
            (Status::NotAvailable, None) => (t("No release published yet for this system"), None),
            (Status::Available, _) => (tf("Not installed · latest {v}", &[("v", latest)]), None),
            (Status::UpdateAvailable, Some(i)) => (
                tf("Update available: {from} → {to}", &[("from", &i.version), ("to", latest)]),
                Some(SUCCESS),
            ),
            (Status::NewerThanPublished, Some(i)) => {
                (tf("Installed {v} · newer than the latest release", &[("v", &i.version)]), None)
            }
            (_, Some(i)) => {
                let mut s = tf("Installed {v} · up to date", &[("v", &i.version)]);
                if a.running {
                    s.push_str(&format!(" · {}", t("running")));
                }
                (s, None)
            }
            (_, None) => (t("Not installed"), None),
        };
        ui.horizontal_wrapped(|ui| {
            let mut rt = RichText::new(text).small();
            rt = match color {
                Some(c) => rt.color(c).strong(),
                None => rt.weak(),
            };
            ui.label(rt);
            if a.stale {
                ui.label(RichText::new("⟲").small().weak()).on_hover_text(t("Saved information; GitHub couldn't be reached"));
            }
        });
    }

    fn primary_action(&mut self, ui: &mut egui::Ui, a: &AppView, accent: Color32) {
        let slug = a.def.slug.clone();
        match a.status() {
            Status::UpdateAvailable => {
                let v = a.latest_version().unwrap_or_default().to_string();
                if ui.add(primary_button(&tf("Update to {v}", &[("v", &v)]), SUCCESS)).clicked() {
                    self.send(Command::Update { slug });
                }
            }
            Status::Available => {
                if ui.add(primary_button(&t("Install"), accent)).clicked() {
                    self.send(Command::Install { slug, version: None, kind: None });
                }
            }
            Status::UpToDate | Status::NewerThanPublished => {
                let can_open = a.installed.as_ref().and_then(|i| i.exe.as_ref()).is_some();
                if ui.add_enabled(can_open, primary_button(&t("Open"), accent)).clicked() {
                    self.send(Command::Launch { slug });
                }
            }
            Status::Checking => {
                ui.add(egui::Spinner::new());
            }
            _ => {
                if ui.button(t("View on GitHub")).clicked() {
                    let _ = webbrowser::open(&a.def.releases_url());
                }
            }
        }
    }

    fn job_ui(&mut self, ui: &mut egui::Ui, a: &AppView) {
        let Some(j) = &a.job else { return };
        let slug = a.def.slug.clone();
        let verb = match j.kind {
            JobKind::Install => t("Installing"),
            JobKind::Update => t("Updating"),
            JobKind::Reinstall => t("Reinstalling"),
            JobKind::Uninstall => t("Removing"),
        };
        let text = match j.phase {
            Phase::Queued => t("Queued…"),
            Phase::Downloading => {
                let mut s = if j.total > 0 {
                    tf("Downloading {done} of {total}", &[("done", &bytes(j.done)), ("total", &bytes(j.total))])
                } else {
                    tf("Downloading {done}", &[("done", &bytes(j.done))])
                };
                if j.bytes_per_sec > 1.0 {
                    s.push_str(&format!(" · {}/s", bytes(j.bytes_per_sec as u64)));
                }
                if let Some(eta) = j.eta_secs() {
                    s.push_str(&format!(" · {}", tf("{t} left", &[("t", &duration(eta))])));
                }
                s
            }
            Phase::Verifying => t("Verifying…"),
            Phase::WaitingForApp => tf("{name} is open. Close it to continue.", &[("name", &a.def.name)]),
            Phase::WaitingForGate => t("Waiting for other installs…"),
            Phase::Installing => format!("{verb} {}…", j.version),
            Phase::Removing => t("Removing…"),
            Phase::Paused => t("Download paused"),
        };
        ui.label(RichText::new(text).small());
        let frac = match j.phase {
            Phase::Downloading | Phase::Paused => j.fraction(),
            Phase::Verifying => Some(1.0),
            _ => None,
        };
        match frac {
            Some(f) => {
                ui.add(egui::ProgressBar::new(f).desired_height(6.0).fill(ACCENT));
            }
            None => {
                ui.add(egui::ProgressBar::new(0.0).desired_height(6.0).animate(true).fill(ACCENT));
            }
        }
        ui.horizontal(|ui| match j.phase {
            Phase::Downloading => {
                if ui.small_button(format!("⏸ {}", t("Pause"))).clicked() {
                    self.send(Command::Pause { slug: slug.clone() });
                }
                if ui.small_button(format!("✖ {}", t("Cancel"))).clicked() {
                    self.send(Command::Cancel { slug: slug.clone() });
                }
            }
            Phase::Paused => {
                if ui.small_button(format!("▶ {}", t("Resume"))).clicked() {
                    self.send(Command::Resume { slug: slug.clone() });
                }
                if ui.small_button(format!("✖ {}", t("Cancel"))).clicked() {
                    self.send(Command::Cancel { slug: slug.clone() });
                }
            }
            Phase::WaitingForApp => {
                if ui.add(primary_button(&tf("Close {name} and continue", &[("name", &a.def.name)]), WARNING)).clicked() {
                    self.send(Command::CloseApp { slug: slug.clone() });
                }
                if ui.small_button(t("Cancel")).clicked() {
                    self.send(Command::Cancel { slug: slug.clone() });
                }
            }
            #[allow(clippy::collapsible_match)]
            Phase::Queued | Phase::WaitingForGate | Phase::Verifying => {
                if ui.small_button(t("Cancel")).clicked() {
                    self.send(Command::Cancel { slug: slug.clone() });
                }
            }
            _ => {}
        });
    }

    /// The release notes of the installed version (or the latest one when the app isn't installed).
    fn notes_release<'a>(&self, a: &'a AppView) -> Option<&'a anycenter_catalog::Release> {
        match &a.installed {
            Some(i) => a
                .releases
                .iter()
                .find(|r| anycenter_catalog::version::same(&r.version, &i.version))
                .or(a.target.as_ref()),
            None => a.target.as_ref(),
        }
    }

    fn show_notes(&mut self, a: &AppView, r: &anycenter_catalog::Release) {
        self.dialog = Some(Dialog::Notes {
            title: format!("{} {}", a.def.name, r.version),
            body: r.notes.clone(),
            url: r.html_url.clone(),
        });
    }

    /// The ⋯ menu of an app (cards, list and details view).
    fn app_menu(&mut self, ui: &mut egui::Ui, a: &AppView) {
        ui.set_min_width(210.0);
        let slug = a.def.slug.clone();
        let idle = a.job.is_none();

        // Choose version: a window of its own, not a submenu. A long list in a submenu has
        // to cover the menu it came from when there's no room beside it.
        if ui.add_enabled(idle && !a.releases.is_empty(), egui::Button::new(t("Choose version…"))).clicked() {
            self.dialog = Some(Dialog::ChooseVersion { slug: slug.clone(), stay: false });
            ui.close_menu();
        }
        if let Some(r) = self.notes_release(a).cloned() {
            if ui.button(t("Release notes")).clicked() {
                self.show_notes(a, &r);
                ui.close_menu();
            }
        }
        if let Some(i) = a.installed.clone() {
            if ui.add_enabled(i.exe.is_some(), egui::Button::new(t("Open"))).clicked() {
                self.send(Command::Launch { slug: slug.clone() });
                ui.close_menu();
            }
            if ui.button(t("Show in Explorer")).clicked() {
                let target = i.exe.clone().unwrap_or_else(|| i.location.clone());
                anycenter_native::process::reveal(&target);
                ui.close_menu();
            }
            if ui.add_enabled(i.exe.is_some(), egui::Button::new(t("Add desktop shortcut"))).clicked() {
                if let Some(exe) = &i.exe {
                    match anycenter_native::process::create_desktop_shortcut(&a.def.name, exe) {
                        Ok(_) => self.toast(tf("Added a {name} shortcut to the desktop", &[("name", &a.def.name)]), false),
                        Err(e) => self.toast(tf("Couldn't add the shortcut: {e}", &[("e", &e)]), true),
                    }
                }
                ui.close_menu();
            }
            if ui.add_enabled(idle, egui::Button::new(t("Reinstall"))).clicked() {
                self.send(Command::Reinstall { slug: slug.clone() });
                ui.close_menu();
            }
            ui.separator();
            if ui.add_enabled(idle, egui::Button::new(RichText::new(t("Uninstall…")).color(DANGER))).clicked() {
                self.dialog = Some(Dialog::ConfirmUninstall(slug.clone()));
                ui.close_menu();
            }
        }
        ui.separator();
        if let Some(home) = a.def.homepage.clone() {
            if ui.button(t("Website")).clicked() {
                let _ = webbrowser::open(&home);
                ui.close_menu();
            }
        }
        if ui.button(t("GitHub repository")).clicked() {
            let _ = webbrowser::open(&a.def.github_url());
            ui.close_menu();
        }
        if ui.button(t("All releases")).clicked() {
            let _ = webbrowser::open(&a.def.releases_url());
            ui.close_menu();
        }
    }

    fn table(&mut self, ui: &mut egui::Ui, apps: &[AppView]) {
        let p = palette(theme::is_dark(ui.ctx()));
        egui::Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0_f32, p.border))
            .corner_radius(12)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                egui::Grid::new("apps-table")
                    .striped(true)
                    .num_columns(6)
                    .min_row_height(40.0)
                    .spacing([18.0, 6.0])
                    .show(ui, |ui| {
                        for h in [t("App"), t("Installed version"), t("Latest"), t("Released"), t("Status"), String::new()] {
                            ui.label(RichText::new(h).small().strong().weak());
                        }
                        ui.end_row();
                        for a in apps {
                            ui.horizontal(|ui| {
                                self.app_icon(ui, a, 26.0, a.installed.is_some());
                                if ui.link(RichText::new(&a.def.name).strong()).clicked() {
                                    self.page = Page::Details(a.def.slug.clone());
                                }
                            });
                            ui.label(a.installed.as_ref().map(|i| i.version.clone()).unwrap_or_else(|| "—".into()));
                            ui.label(a.latest_version().unwrap_or("—"));
                            ui.label(a.target.as_ref().map(|r| date(&r.published_at)).unwrap_or_default());
                            ui.label(RichText::new(status_word(a)).small());
                            ui.horizontal(|ui| {
                                if a.job.is_some() {
                                    let f = a.job.as_ref().and_then(|j| j.fraction()).unwrap_or(0.0);
                                    ui.add(egui::ProgressBar::new(f).desired_width(120.0).show_percentage());
                                } else {
                                    let (r, g, b) = a.def.accent_rgb();
                                    self.primary_action(ui, a, Color32::from_rgb(r, g, b));
                                }
                                ui.menu_button("⋯", |ui| self.app_menu(ui, a));
                            });
                            ui.end_row();
                        }
                    });
            });
    }

    // -----------------------------------------------------------------------
    // Details
    // -----------------------------------------------------------------------

    fn details(&mut self, ui: &mut egui::Ui, slug: &str) {
        let Some(a) = self.model.app(slug).cloned() else {
            self.page = Page::Library;
            return;
        };
        let dark = theme::is_dark(ui.ctx());
        let p = palette(dark);
        let accent = app_accent(&a, true);
        let order = self.library_order();
        let pos = order.iter().position(|s| s == slug);
        let step = |d: isize| -> Option<String> {
            let n = order.len() as isize;
            if n < 2 {
                return None;
            }
            let i = pos.map(|i| i as isize).unwrap_or(0);
            Some(order[((i + d) % n + n) as usize % n as usize].clone())
        };

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // ── Header band ────────────────────────────────────────────────────────
            let band = egui::Frame::new()
                .fill(if dark { Color32::from_rgb(20, 27, 44) } else { p.panel })
                .stroke(Stroke::new(1.0_f32, p.border))
                .inner_margin(Margin { left: 22, right: 22, top: 18, bottom: 20 })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(caps(&t("APP DETAILS"), p.weak));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if square_button(ui, "×").on_hover_text(t("Close (Esc)")).clicked() {
                                self.page = Page::Library;
                            }
                            let next = step(1);
                            if ui.add_enabled_ui(next.is_some(), |ui| square_button(ui, "›")).inner.on_hover_text(t("Next app")).clicked() {
                                if let Some(s) = next {
                                    self.page = Page::Details(s);
                                }
                            }
                            let prev = step(-1);
                            if ui.add_enabled_ui(prev.is_some(), |ui| square_button(ui, "‹")).inner.on_hover_text(t("Previous app")).clicked() {
                                if let Some(s) = prev {
                                    self.page = Page::Details(s);
                                }
                            }
                        });
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        self.app_icon(ui, &a, 112.0, true);
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.add_space(6.0);
                            ui.label(RichText::new(&a.def.name).size(30.0).strong());
                            ui.label(RichText::new(&a.def.tagline).size(15.0));
                            ui.add_space(2.0);
                            let version_line = match (&a.installed, &a.target) {
                                (Some(i), Some(r)) => tf(
                                    "Version {v} · {date}",
                                    &[("v", &i.version), ("date", &pretty_date(&r.published_at))],
                                ),
                                (Some(i), None) => tf("Version {v}", &[("v", &i.version)]),
                                (None, Some(r)) => tf(
                                    "Version {v} · {date}",
                                    &[("v", &r.version), ("date", &pretty_date(&r.published_at))],
                                ),
                                (None, None) => String::new(),
                            };
                            ui.label(RichText::new(version_line).weak());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.add_space(4.0);
                            ui.menu_button(RichText::new("⋯").size(16.0), |ui| self.app_menu(ui, &a))
                                .response
                                .on_hover_text(t("More options"));
                            if a.job.is_none() {
                                self.wide_action(ui, &a, accent);
                            }
                        });
                    });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if let Some(home) = &a.def.homepage {
                            if link_button(ui, &t("WEBSITE")).clicked() {
                                let _ = webbrowser::open(home);
                            }
                        }
                        if link_button(ui, "GITHUB").clicked() {
                            let _ = webbrowser::open(&a.def.github_url());
                        }
                        if link_button(ui, &t("RELEASES")).clicked() {
                            let _ = webbrowser::open(&a.def.releases_url());
                        }
                    });
                    if a.job.is_some() {
                        ui.add_space(10.0);
                        self.job_ui(ui, &a);
                    } else if let Some(e) = &a.error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("⚠ {e}")).color(DANGER).small());
                    }
                });
            // Accent line along the top, like the card strip.
            let r = band.response.rect;
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min, Vec2::new(r.width(), 2.0)), 0.0, accent);
            ui.add_space(18.0);

            // ── Body ──────────────────────────────────────────────────────────────
            ui.spacing_mut().item_spacing.x = 28.0;
            ui.columns(2, |cols| {
                let ui = &mut cols[0];
                ui.label(&a.def.summary);
                ui.add_space(14.0);
                if !a.def.features.is_empty() {
                    ui.label(caps(&format!("01 / {}", t("FEATURES")), p.weak));
                    ui.add_space(4.0);
                    for (i, f) in a.def.features.iter().enumerate() {
                        egui::Frame::new()
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .inner_margin(Margin::symmetric(14, 12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("{:02}", i + 1)).monospace().small().color(accent));
                                    ui.add_space(14.0);
                                    ui.label(RichText::new(&f.title).strong());
                                });
                                ui.label(RichText::new(&f.body).weak());
                            });
                        ui.add_space(6.0);
                    }
                }

                let ui = &mut cols[1];
                self.details_side(ui, &a);
            });
        });
    }

    /// The big action button of the details view: Open, Install or Update.
    fn wide_action(&mut self, ui: &mut egui::Ui, a: &AppView, accent: Color32) {
        let slug = a.def.slug.clone();
        let size = Vec2::new(220.0, 34.0);
        let wide = |text: String, color: Color32| {
            egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
                .fill(color.gamma_multiply(0.9))
                .corner_radius(4)
                .min_size(size)
        };
        let weak = palette(theme::is_dark(ui.ctx())).weak;
        match a.status() {
            Status::UpdateAvailable => {
                let v = a.latest_version().unwrap_or_default().to_string();
                if ui.add(wide(tf("UPDATE TO {v}", &[("v", &v)]), SUCCESS)).clicked() {
                    self.send(Command::Update { slug });
                }
            }
            Status::Available => {
                if ui.add(wide(t("INSTALL"), accent)).clicked() {
                    self.send(Command::Install { slug, version: None, kind: None });
                }
            }
            Status::UpToDate | Status::NewerThanPublished => {
                let can_open = a.installed.as_ref().and_then(|i| i.exe.as_ref()).is_some();
                if ui.add_enabled(can_open, wide(t("OPEN"), accent)).clicked() {
                    self.send(Command::Launch { slug });
                }
            }
            Status::Checking => {
                ui.add(egui::Spinner::new());
            }
            _ => {
                if ui.add(wide(t("VIEW ON GITHUB"), weak)).clicked() {
                    let _ = webbrowser::open(&a.def.releases_url());
                }
            }
        }
    }

    fn details_side(&mut self, ui: &mut egui::Ui, a: &AppView) {
        let p = palette(theme::is_dark(ui.ctx()));
        let slug = a.def.slug.clone();

        // 02 / LATEST RELEASE
        ui.label(caps(&format!("02 / {}", t("LATEST RELEASE")), p.weak));
        ui.add_space(4.0);
        let rel = a.target.clone();
        let size = rel.as_ref().and_then(|r| {
            anycenter_catalog::version::windows_candidates(r, anycenter_catalog::Arch::current(), &self.settings.preferred_kinds)
                .first()
                .map(|c| c.asset.size)
        });
        let cells = [
            (t("VERSION"), rel.as_ref().map(|r| r.version.clone()).unwrap_or_else(|| "—".into())),
            (t("RELEASED"), rel.as_ref().map(|r| pretty_date(&r.published_at)).unwrap_or_else(|| "—".into())),
            (t("DOWNLOAD"), size.map(bytes).unwrap_or_else(|| "—".into())),
            (t("PLATFORMS"), a.def.platforms.clone()),
        ];
        let gap = 12.0;
        let w = (ui.available_width() - gap) / 2.0;
        for pair in cells.chunks(2) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (k, v) in pair {
                    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), Layout::top_down(Align::Min), |ui| {
                        egui::Frame::new()
                            .stroke(Stroke::new(1.0_f32, p.border))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(w - 28.0);
                                ui.label(caps(k, p.weak));
                                ui.label(v);
                            });
                    });
                }
            });
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        match &rel {
            Some(r) if !r.notes.trim().is_empty() => markdown(ui, &r.notes),
            Some(_) => {
                ui.label(RichText::new(t("No notes were published with this release.")).weak());
            }
            None => {
                ui.label(RichText::new(t("No release published yet for this system")).weak());
            }
        }
        ui.add_space(16.0);

        // 03 / UPDATES
        ui.label(caps(&format!("03 / {}", t("UPDATES")), p.weak));
        ui.add_space(4.0);
        let mut track = self.settings.track(&slug);
        let before = track;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut track, VersionTrack::Stable, t("Stable"));
            ui.selectable_value(&mut track, VersionTrack::Preview, t("Preview"))
                .on_hover_text(t("Include pre-releases for this app"));
            ui.selectable_value(&mut track, VersionTrack::Pinned, t("Stay on a version"));
        });
        if track != before {
            if track == VersionTrack::Pinned && !self.settings.pinned_versions.contains_key(&slug) {
                let v = a
                    .installed
                    .as_ref()
                    .map(|i| i.version.clone())
                    .or_else(|| a.latest_version().map(String::from))
                    .unwrap_or_default();
                self.settings.pinned_versions.insert(slug.clone(), v);
            }
            self.settings.versions.insert(slug.clone(), track);
            self.changed();
        }
        if track == VersionTrack::Pinned {
            let current = self.settings.pinned_versions.get(&slug).cloned().unwrap_or_default();
            let mut chosen = current.clone();
            egui::ComboBox::from_id_salt(("pin", &slug)).selected_text(&chosen).show_ui(ui, |ui| {
                for r in &a.releases {
                    ui.selectable_value(&mut chosen, r.version.clone(), &r.version);
                }
            });
            if chosen != current {
                self.settings.pinned_versions.insert(slug.clone(), chosen);
                self.changed();
            }
            ui.label(RichText::new(t("AnyCenter won't offer other versions of this app.")).small().weak());
        }

        // 04 / INSTALLATION
        if let Some(i) = &a.installed {
            ui.add_space(16.0);
            ui.label(caps(&format!("04 / {}", t("INSTALLATION")), p.weak));
            ui.add_space(4.0);
            let scope = match i.scope {
                anycenter_catalog::Scope::User => t("for me"),
                anycenter_catalog::Scope::Machine => t("for everyone"),
            };
            ui.label(tf("Installed {v} · {scope}", &[("v", &i.version), ("scope", &scope)]));
            ui.label(RichText::new(t(i.kind.label())).small().weak());
            if ui.link(RichText::new(i.location.display().to_string()).small().monospace()).on_hover_text(t("Show in Explorer")).clicked() {
                anycenter_native::process::reveal(&i.exe.clone().unwrap_or_else(|| i.location.clone()));
            }
            let launches = self.settings.launches.get(&slug).copied().unwrap_or(0);
            if launches > 0 {
                ui.label(RichText::new(tf("Opened {n} times from AnyCenter", &[("n", &launches.to_string())])).small().weak());
            }
            if i.both_scopes {
                ui.label(
                    RichText::new(t("This app is installed both for your account and for everyone."))
                        .small()
                        .color(WARNING),
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // Activity
    // -----------------------------------------------------------------------

    fn activity(&mut self, ui: &mut egui::Ui) {
        ui.heading(RichText::new(t("Activity")).strong());
        ui.add_space(8.0);
        let busy: Vec<AppView> = self.model.apps.iter().filter(|a| a.job.is_some()).cloned().collect();
        let p = palette(theme::is_dark(ui.ctx()));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if !busy.is_empty() {
                section(ui, &t("In progress"));
                for a in &busy {
                    egui::Frame::new()
                        .fill(p.card)
                        .corner_radius(12)
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                self.app_icon(ui, a, 32.0, true);
                                ui.label(RichText::new(&a.def.name).strong());
                            });
                            self.job_ui(ui, a);
                        });
                    ui.add_space(6.0);
                }
                ui.add_space(8.0);
            }
            section(ui, &t("History"));
            let items: Vec<Activity> = self.model.activity.clone();
            if items.is_empty() {
                ui.label(RichText::new(t("Nothing has happened yet in this session.")).weak());
            }
            for it in items {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(clock(it.at)).small().weak().monospace());
                    let rt = RichText::new(&it.text);
                    ui.label(if it.error { rt.color(DANGER) } else { rt });
                });
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button(t("Open log file")).clicked() {
                    anycenter_native::process::reveal(&self.roots.log_file());
                }
                if ui.button(t("Open downloads folder")).clicked() {
                    anycenter_native::process::reveal(&self.roots.downloads());
                }
            });
        });
    }

    // -----------------------------------------------------------------------
    // Settings
    // -----------------------------------------------------------------------

    fn settings_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading(RichText::new(t("Settings")).strong());
        ui.add_space(8.0);
        let before = self.settings.clone();
        let p = palette(theme::is_dark(ctx));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(760.0);
            let card = |ui: &mut egui::Ui, title: &str, body: &mut dyn FnMut(&mut egui::Ui)| {
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0_f32, p.border))
                    .corner_radius(14)
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(title).size(16.0).strong());
                        ui.add_space(6.0);
                        body(ui);
                    });
                ui.add_space(12.0);
            };

            card(ui, &t("Appearance"), &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("Theme"));
                    ui.selectable_value(&mut self.settings.theme, ThemeChoice::System, t("System"));
                    ui.selectable_value(&mut self.settings.theme, ThemeChoice::Dark, t("Dark"));
                    ui.selectable_value(&mut self.settings.theme, ThemeChoice::Light, t("Light"));
                });
                ui.horizontal(|ui| {
                    ui.label(t("Language"));
                    self.language_picker(ui, "settings-lang");
                });
            });

            card(ui, &t("Updates"), &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("Check for updates"));
                    egui::ComboBox::from_id_salt("every").selected_text(check_label(self.settings.check_every)).show_ui(ui, |ui| {
                        for c in [CheckEvery::Hour, CheckEvery::FourHours, CheckEvery::Day, CheckEvery::Never] {
                            ui.selectable_value(&mut self.settings.check_every, c, check_label(c));
                        }
                    });
                    if ui.button(t("Check now")).clicked() {
                        self.send(Command::Refresh { force: true });
                    }
                });
                ui.checkbox(&mut self.settings.auto_update, t("Install updates automatically"));
                ui.checkbox(&mut self.settings.notify, t("Notify me when an update is available"));
                ui.checkbox(&mut self.settings.prereleases, t("Include pre-releases (betas) for all apps"));
                ui.horizontal(|ui| {
                    ui.label(t("AnyCenter updates"));
                    ui.selectable_value(&mut self.settings.launcher_version, VersionTrack::Stable, t("Stable"));
                    ui.selectable_value(&mut self.settings.launcher_version, VersionTrack::Preview, t("Preview"));
                });
                let mode_text = match &self.update_mode {
                    Mode::Installer(_) => t("AnyCenter updates itself with its installer."),
                    Mode::Portable => t("AnyCenter updates itself in place (portable copy)."),
                    Mode::Unsupported(why) => why.clone(),
                };
                ui.label(RichText::new(mode_text).small().weak());
            });

            card(ui, &t("Installing apps"), &mut |ui| {
                ui.horizontal(|ui| {
                    ui.label(t("Preferred format"));
                    let mut pref = self.settings.preferred_kinds.first().copied();
                    let label = |k: Option<PackageKind>| match k {
                        Some(PackageKind::PortableZip) => t("Portable (.zip)"),
                        _ => t("Installer (recommended)"),
                    };
                    egui::ComboBox::from_id_salt("pref").selected_text(label(pref)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut pref, None, label(None));
                        ui.selectable_value(&mut pref, Some(PackageKind::PortableZip), label(Some(PackageKind::PortableZip)));
                    });
                    let new = pref.map(|k| vec![k]).unwrap_or_default();
                    if new != self.settings.preferred_kinds {
                        self.settings.preferred_kinds = new;
                    }
                });
                ui.label(RichText::new(t("Updates always use the format an app was installed with.")).small().weak());
                ui.checkbox(
                    &mut self.settings.install_for_all_users,
                    t("Install new apps for everyone on this PC (asks for permission)"),
                );
                ui.horizontal(|ui| {
                    ui.label(t("Portable apps folder"));
                    let shown = self
                        .settings
                        .install_locations
                        .root
                        .clone()
                        .unwrap_or_else(|| self.roots.default_apps_root());
                    ui.label(RichText::new(shown.display().to_string()).small().monospace());
                });
                ui.horizontal(|ui| {
                    if ui.button(t("Browse…")).clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title(t("Default install folder")).pick_folder() {
                            self.settings.install_locations.root = Some(dir);
                        }
                    }
                    if self.settings.install_locations.root.is_some() && ui.button(t("Use default")).clicked() {
                        self.settings.install_locations.root = None;
                    }
                });
                ui.checkbox(&mut self.settings.clean_downloads, t("Delete installers after installing"));
                ui.horizontal(|ui| {
                    if ui.button(t("Open downloads folder")).clicked() {
                        anycenter_native::process::reveal(&self.roots.downloads());
                    }
                    if ui.button(t("Clear downloaded files")).clicked() {
                        let n = clear_dir(&self.roots.downloads());
                        self.toast(tf("Removed {size} of downloads", &[("size", &bytes(n))]), false);
                    }
                });
            });

            card(ui, &t("Startup and tray"), &mut |ui| {
                let mut login = self.settings.start_at_login;
                if ui.checkbox(&mut login, t("Start AnyCenter when I log in")).changed() {
                    match pins::set_start_at_login(login) {
                        Ok(()) => self.settings.start_at_login = login,
                        Err(e) => self.toast(tf("Couldn't change the login item: {e}", &[("e", &e)]), true),
                    }
                }
                ui.checkbox(&mut self.settings.close_to_tray, t("Keep running in the notification area when the window is closed"));
            });

            card(ui, &t("Catalog"), &mut |ui| {
                ui.checkbox(&mut self.settings.remote_catalog, t("Get new apps and announcements from the AnyCenter repository"));
                ui.checkbox(&mut self.settings.hide_community_apps, t("Hide community apps"));
                if !self.settings.hidden.is_empty() && ui.button(t("Show all hidden apps")).clicked() {
                    self.settings.hidden.clear();
                }
            });

            card(ui, &t("Advanced"), &mut |ui| {
                if self.roots.portable {
                    ui.label(RichText::new(t("Portable mode: settings and downloads are kept next to AnyCenter.")).color(ACCENT));
                }
                ui.horizontal(|ui| {
                    if ui.button(t("Open data folder")).clicked() {
                        anycenter_native::process::reveal(&self.roots.data);
                    }
                    if ui.button(t("Open log file")).clicked() {
                        anycenter_native::process::reveal(&self.roots.log_file());
                    }
                });
                ui.label(
                    RichText::new(t("Set ANYCENTER_GITHUB_TOKEN to raise GitHub's request limit."))
                        .small()
                        .weak(),
                );
            });

            card(ui, &t("About"), &mut |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(56.0)).corner_radius(12));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("AnyCenter {}", launcher_version())).size(16.0).strong());
                        ui.label(RichText::new(t("Installs, updates and launches the Any Suite.")).weak());
                        ui.horizontal(|ui| {
                            if ui.button(t("What's new")).clicked() {
                                self.dialog = Some(Dialog::WhatsNew);
                            }
                            match self.model.launcher.latest.clone().filter(|_| self.model.launcher.update_available()) {
                                Some(l) => {
                                    let label = tf("Update AnyCenter to {version}", &[("version", &l.version)]);
                                    if ui.add(primary_button(&label, ACCENT_2)).clicked() {
                                        self.dialog = Some(Dialog::LauncherUpdate(l));
                                    }
                                }
                                None if self.model.checking => {
                                    ui.add(egui::Spinner::new());
                                }
                                None => {
                                    if ui.button(t("Check for AnyCenter updates")).clicked() {
                                        self.send(Command::Refresh { force: true });
                                    }
                                }
                            }
                        });
                        if self.model.launcher.latest.is_some() && !self.model.launcher.update_available() {
                            ui.label(RichText::new(t("AnyCenter is up to date.")).small().weak());
                        }
                        ui.horizontal(|ui| {
                            ui.hyperlink_to("GitHub", format!("https://github.com/{LAUNCHER_REPO}"));
                            ui.hyperlink_to(t("Releases"), format!("https://github.com/{LAUNCHER_REPO}/releases"));
                            ui.hyperlink_to(t("Report a problem"), format!("https://github.com/{LAUNCHER_REPO}/issues"));
                        });
                    });
                });
            });
        });
        if self.settings != before {
            self.changed();
        }
    }

    // -----------------------------------------------------------------------
    // Dialogs and toasts
    // -----------------------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else { return };
        let mut keep = true;
        let mut next: Option<Dialog> = None;
        match dialog {
            Dialog::ConfirmUninstall(slug) => {
                let name = self.model.app(&slug).map(|a| a.def.name.clone()).unwrap_or_default();
                modal(ctx, &tf("Uninstall {name}?", &[("name", &name)]), &mut keep, |ui| {
                    ui.label(t("The app will be removed from this PC. Your documents are not touched."));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary_button(&t("Uninstall"), DANGER)).clicked() {
                            self.send(Command::Uninstall { slug: slug.clone() });
                            return false;
                        }
                        !ui.button(t("Cancel")).clicked()
                    })
                    .inner
                });
                if keep {
                    next = Some(Dialog::ConfirmUninstall(slug));
                }
            }
            Dialog::Notes { title, body, url } => {
                modal(ctx, &title, &mut keep, |ui| {
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        ui.set_width(520.0);
                        markdown(ui, &body);
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.hyperlink_to(t("Open on GitHub"), &url);
                        !ui.button(t("Close")).clicked()
                    })
                    .inner
                });
                if keep {
                    next = Some(Dialog::Notes { title, body, url });
                }
            }
            Dialog::LauncherUpdate(latest) => {
                let mut open_notes = false;
                modal(ctx, &t("Update AnyCenter"), &mut keep, |ui| {
                    ui.set_width(460.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Image::new(&self.logo).fit_to_exact_size(Vec2::splat(48.0)).corner_radius(10));
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(tf("AnyCenter {version} is available.", &[("version", &latest.version)]))
                                    .strong()
                                    .size(16.0),
                            );
                            ui.label(RichText::new(tf("You have {version}.", &[("version", &launcher_version())])).weak());
                        });
                    });
                    ui.add_space(6.0);
                    ui.label(RichText::new(t("You can also update later from the sidebar or from Settings.")).small().weak());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        match &self.update_mode {
                            Mode::Unsupported(why) => {
                                if ui.add(primary_button(&t("Download"), ACCENT_2)).on_hover_text(why).clicked() {
                                    let _ = webbrowser::open(&latest.html_url);
                                    return false;
                                }
                            }
                            _ => {
                                if ui.add(primary_button(&t("Update and restart"), ACCENT_2)).clicked() {
                                    self.start_self_update(ui.ctx(), latest.clone());
                                    return false;
                                }
                            }
                        }
                        if ui.button(t("What's new")).clicked() {
                            open_notes = true;
                            return false;
                        }
                        !ui.button(t("Not now")).clicked()
                    })
                    .inner
                });
                if open_notes {
                    next = Some(Dialog::WhatsNew);
                } else if keep {
                    next = Some(Dialog::LauncherUpdate(latest));
                }
            }
            Dialog::ChooseVersion { slug, mut stay } => {
                let Some(a) = self.model.app(&slug).cloned() else {
                    return;
                };
                let installed_v = a.installed.as_ref().map(|i| i.version.clone());
                let mut chosen: Option<String> = None;
                let mut notes: Option<anycenter_catalog::Release> = None;
                let p = palette(theme::is_dark(ctx));
                modal(ctx, &tf("Choose a version of {name}", &[("name", &a.def.name)]), &mut keep, |ui| {
                    ui.set_width(520.0);
                    if a.installed.is_some() {
                        ui.label(RichText::new(t("Installing another version replaces the one installed now.")).small().weak());
                    }
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        egui::Grid::new(("versions", &slug)).striped(true).num_columns(3).spacing([16.0, 8.0]).min_col_width(0.0).show(ui, |ui| {
                            for r in &a.releases {
                                let is_installed =
                                    installed_v.as_deref().is_some_and(|v| anycenter_catalog::version::same(v, &r.version));
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&r.version).monospace().strong());
                                    if r.prerelease {
                                        chip(ui, &t("pre-release"), WARNING);
                                    }
                                    if a.latest_version().is_some_and(|v| anycenter_catalog::version::same(v, &r.version)) {
                                        chip(ui, &t("Latest"), ACCENT);
                                    }
                                });
                                ui.label(RichText::new(pretty_date(&r.published_at)).color(p.weak));
                                ui.horizontal(|ui| {
                                    if ui.small_button(t("Release notes")).clicked() {
                                        notes = Some(r.clone());
                                    }
                                    if is_installed {
                                        ui.label(RichText::new(format!("✔ {}", t("installed"))).color(SUCCESS));
                                    } else if ui.add(primary_button(&t("Install"), ACCENT)).clicked() {
                                        chosen = Some(r.version.clone());
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.checkbox(&mut stay, t("Stay on the version I install (don't offer updates)"));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.hyperlink_to(t("All releases"), a.def.releases_url());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| !ui.button(t("Close")).clicked()).inner
                    })
                    .inner
                        && chosen.is_none()
                        && notes.is_none()
                });
                if let Some(v) = chosen {
                    if stay {
                        self.settings.versions.insert(slug.clone(), VersionTrack::Pinned);
                        self.settings.pinned_versions.insert(slug.clone(), v.clone());
                        self.dirty = true;
                    }
                    self.send(Command::Install { slug, version: Some(v), kind: None });
                } else if let Some(r) = notes {
                    self.show_notes(&a, &r);
                    return;
                } else if keep {
                    next = Some(Dialog::ChooseVersion { slug, stay });
                }
            }
            Dialog::WhatsNew => {
                let releases = self.model.launcher.releases.clone();
                let current = launcher_version();
                let latest = self.model.launcher.latest.clone().filter(|_| self.model.launcher.update_available());
                let mut update: Option<anycenter_catalog::Release> = None;
                modal(ctx, &tf("What's new in {name}", &[("name", LAUNCHER_NAME)]), &mut keep, |ui| {
                    egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
                        ui.set_width(540.0);
                        if releases.is_empty() {
                            ui.label(RichText::new(t("Release notes appear here after AnyCenter checks GitHub.")).weak());
                        }
                        for (i, r) in releases.iter().enumerate() {
                            if i > 0 {
                                ui.separator();
                            }
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&r.version).size(17.0).strong());
                                ui.label(RichText::new(pretty_date(&r.published_at)).weak());
                                if anycenter_catalog::version::same(&r.version, &current) {
                                    chip(ui, &t("installed"), SUCCESS);
                                } else if anycenter_catalog::version::is_newer(&r.version, &current) {
                                    chip(ui, &t("new"), ACCENT_2);
                                }
                                if r.prerelease {
                                    chip(ui, &t("pre-release"), WARNING);
                                }
                            });
                            markdown(ui, &r.notes);
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if let Some(l) = &latest {
                            if ui.add(primary_button(&tf("Update to {v}", &[("v", &l.version)]), ACCENT_2)).clicked() {
                                update = Some(l.clone());
                                return false;
                            }
                        }
                        ui.hyperlink_to(t("All releases"), format!("https://github.com/{LAUNCHER_REPO}/releases"));
                        !ui.button(t("Close")).clicked()
                    })
                    .inner
                });
                if let Some(l) = update {
                    next = Some(Dialog::LauncherUpdate(l));
                } else if keep {
                    next = Some(Dialog::WhatsNew);
                }
            }
        }
        self.dialog = next;
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.at.elapsed() < Duration::from_secs(if t.error { 9 } else { 5 }));
        if self.toasts.is_empty() {
            return;
        }
        let p = palette(theme::is_dark(ctx));
        egui::Area::new(egui::Id::new("toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_max_width(380.0);
                for toast in &self.toasts {
                    let color = if toast.error { DANGER } else { SUCCESS };
                    egui::Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.7)))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(14, 10))
                        .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(60) })
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(if toast.error { "⚠" } else { "✔" }).color(color));
                                ui.label(&toast.text);
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl LauncherApp {
    /// Developer aid for docs and visual checks: `ANYCENTER_SCREENSHOT=out.png`
    /// (optionally `ANYCENTER_SCREENSHOT_PAGE=settings|activity|<slug>`) renders the window
    /// once the first check finished, saves a PNG and exits.
    fn dev_screenshot(&mut self, ctx: &egui::Context) {
        let Ok(path) = std::env::var("ANYCENTER_SCREENSHOT") else { return };
        static REQUESTED: AtomicBool = AtomicBool::new(false);
        static SETTLE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        if let Ok(page) = std::env::var("ANYCENTER_SCREENSHOT_PAGE") {
            self.page = match page.as_str() {
                "settings" => Page::Settings,
                "activity" => Page::Activity,
                "library" => Page::Library,
                s if s.starts_with("versions:") => {
                    let slug = s.trim_start_matches("versions:").to_string();
                    if self.dialog.is_none() && !REQUESTED.load(Ordering::Relaxed) {
                        self.dialog = Some(Dialog::ChooseVersion { slug: slug.clone(), stay: false });
                    }
                    Page::Details(slug)
                }
                slug => Page::Details(slug.to_string()),
            };
        }
        let ready = !self.model.checking && self.model.apps.iter().all(|a| a.loaded);
        if ready {
            let t0 = *SETTLE.get_or_init(Instant::now);
            if t0.elapsed() > Duration::from_millis(1500) && !REQUESTED.swap(true, Ordering::Relaxed) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = shot {
            let [w, h] = img.size;
            let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, raw) {
                let _ = buf.save(&path);
            }
            self.begin_quit(ctx);
        }
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.handle_requests(ctx);
        self.drain_events();
        self.model = self.backend.model();

        if self.applied_theme != Some(self.settings.theme) {
            theme::apply(ctx, self.settings.theme);
            self.applied_theme = Some(self.settings.theme);
        }
        if self.applied_language != self.settings.language {
            i18n::set_language(&self.settings.language);
            theme::install_fonts(ctx, i18n::current());
            self.applied_language = self.settings.language.clone();
            self.last_title.clear();
        }

        // Close button: hide to the tray instead of quitting.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && !self.quit.load(Ordering::Relaxed) {
            if self.settings.close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                if !self.settings.tray_hint_shown {
                    self.settings.tray_hint_shown = true;
                    self.dirty = true;
                    anycenter_native::notify::toast(
                        &t("AnyCenter is still running"),
                        &t("It keeps your apps up to date from the notification area. Right-click its icon to quit."),
                    );
                }
            } else {
                self.quitting = true;
            }
        }

        self.ui(ctx);
        self.dev_screenshot(ctx);
        self.update_title_and_tray(ctx);
        self.persist(frame);

        // Keep progress smooth while jobs run; otherwise the backend wakes us.
        if self.model.checking || self.model.apps.iter().any(|a| a.job.is_some()) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "settings", &self.settings);
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(60)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn rename_slug(s: &mut Settings, old: &str, new: &str, dirty: &mut bool) {
    let mut moved = false;
    for list in [&mut s.hidden, &mut s.pinned] {
        for x in list.iter_mut().filter(|x| *x == old) {
            *x = new.to_string();
            moved = true;
        }
    }
    macro_rules! mv {
        ($m:expr) => {
            if let Some(v) = $m.remove(old) {
                $m.insert(new.to_string(), v);
                moved = true;
            }
        };
    }
    mv!(s.versions);
    mv!(s.pinned_versions);
    mv!(s.notified);
    mv!(s.launches);
    mv!(s.last_launched);
    mv!(s.launch_flags);
    mv!(s.install_locations.per_app);
    if moved {
        log::info!("rename: {old} is now {new}");
        *dirty = true;
    }
}

fn primary_button(text: &str, color: Color32) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(color.gamma_multiply(0.9))
        .corner_radius(8)
        .min_size(Vec2::new(0.0, 30.0))
}

fn nav_item(ui: &mut egui::Ui, icon: &str, label: &str, count: Option<usize>, selected: bool, highlight: bool) -> egui::Response {
    let p = palette(theme::is_dark(ui.ctx()));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    let bg = if selected {
        ACCENT.gamma_multiply(0.18)
    } else if resp.hovered() {
        p.card_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 8.0, bg);
    if selected {
        ui.painter().rect_filled(
            egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, 18.0)),
            2.0,
            ACCENT,
        );
    }
    let text_color = if selected { p.text } else { p.weak };
    ui.painter().text(
        rect.left_center() + Vec2::new(14.0, 0.0),
        egui::Align2::LEFT_CENTER,
        icon,
        egui::FontId::proportional(14.0),
        if selected { ACCENT } else { p.weak },
    );
    ui.painter().text(
        rect.left_center() + Vec2::new(38.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        text_color,
    );
    if let Some(n) = count {
        let pos = rect.right_center() - Vec2::new(12.0, 0.0);
        if highlight {
            let r = egui::Rect::from_center_size(pos - Vec2::new(6.0, 0.0), Vec2::new(24.0, 18.0));
            ui.painter().rect_filled(r, 9.0, SUCCESS);
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::proportional(11.0), Color32::BLACK);
        } else {
            ui.painter().text(pos, egui::Align2::RIGHT_CENTER, n.to_string(), egui::FontId::proportional(12.0), p.weak);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn banner(ui: &mut egui::Ui, color: Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.6)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(add);
        });
    ui.add_space(8.0);
}

fn chip(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .corner_radius(20)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().color(color));
        });
}

/// An app's accent colour, or a gray of the same lightness when `color` is false.
fn app_accent(a: &AppView, color: bool) -> Color32 {
    let (r, g, b) = a.def.accent_rgb();
    if color {
        Color32::from_rgb(r, g, b)
    } else {
        let l = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) as u8;
        Color32::from_rgb(l, l, l).gamma_multiply(0.8)
    }
}

/// Small spaced capitals: "APP DETAILS", "01 / FEATURES".
fn caps(text: &str, color: Color32) -> RichText {
    let spaced: String = text.chars().flat_map(|c| [c, '\u{2009}']).collect();
    RichText::new(spaced.trim_end()).size(11.0).strong().color(color)
}

fn square_button(ui: &mut egui::Ui, icon: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(icon).size(15.0)).corner_radius(2).min_size(Vec2::splat(32.0)))
}

fn link_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let color = palette(theme::is_dark(ui.ctx())).text;
    ui.add(egui::Button::new(caps(&format!("{text} ↗"), color)).corner_radius(2).min_size(Vec2::new(0.0, 32.0)))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "INSTALLED  2" above a group of apps.
fn section_label(ui: &mut egui::Ui, title: &str, n: usize) {
    let p = palette(theme::is_dark(ui.ctx()));
    ui.horizontal(|ui| {
        ui.label(caps(title, p.weak));
        ui.label(RichText::new(n.to_string()).size(11.0).color(p.weak));
    });
    ui.add_space(2.0);
}

/// "Nov 11, 2026" from an RFC 3339 date, in the UI language's order and month names.
fn pretty_date(rfc3339: &str) -> String {
    let parts: Vec<u32> = rfc3339.get(..10).unwrap_or("").split('-').filter_map(|x| x.parse().ok()).collect();
    let [y, m, d] = parts[..] else { return date(rfc3339) };
    let month = match m {
        1 => t("Jan"),
        2 => t("Feb"),
        3 => t("Mar"),
        4 => t("Apr"),
        5 => t("May"),
        6 => t("Jun"),
        7 => t("Jul"),
        8 => t("Aug"),
        9 => t("Sep"),
        10 => t("Oct"),
        11 => t("Nov"),
        12 => t("Dec"),
        _ => return date(rfc3339),
    };
    tf("{month} {day}, {year}", &[("month", &month), ("day", &d.to_string()), ("year", &y.to_string())])
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(16.0).strong());
    ui.add_space(2.0);
}

/// Modal window; `body` returns whether to keep it open.
fn modal(ctx: &egui::Context, title: &str, keep: &mut bool, body: impl FnOnce(&mut egui::Ui) -> bool) {
    let mut open = true;
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("modal-shade"))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (_, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(140));
            let _ = resp;
        });
    let mut stay = true;
    egui::Window::new(title)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            stay = body(ui);
        });
    *keep = open && stay;
}

/// Small Markdown renderer for release notes: headings, bullets, emphasis and links reduced
/// to readable text.
fn markdown(ui: &mut egui::Ui, text: &str) {
    if text.trim().is_empty() {
        ui.label(RichText::new(t("This release has no notes.")).weak());
        return;
    }
    let mut in_code = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            ui.label(RichText::new(line).monospace().small());
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            ui.add_space(4.0);
        } else if let Some(h) = trimmed.strip_prefix("### ") {
            ui.label(RichText::new(clean_md(h)).strong());
        } else if let Some(h) = trimmed.strip_prefix("## ") {
            ui.label(RichText::new(clean_md(h)).size(16.0).strong());
        } else if let Some(h) = trimmed.strip_prefix("# ") {
            ui.label(RichText::new(clean_md(h)).size(18.0).strong());
        } else if let Some(b) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let indent = (line.len() - trimmed.len()) as f32 * 4.0;
            ui.horizontal_wrapped(|ui| {
                ui.add_space(indent);
                ui.label("•");
                ui.label(clean_md(b));
            });
        } else if trimmed.starts_with('|') {
            // Tables: skip the |---|---| separator, show cells separated by a dot.
            let cells: Vec<String> = trimmed
                .trim_matches('|')
                .split('|')
                .map(|c| clean_md(c.trim()))
                .collect();
            if cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))) {
                continue;
            }
            ui.label(cells.join("  ·  "));
        } else if trimmed.starts_with("---") {
            ui.separator();
        } else {
            ui.label(clean_md(trimmed));
        }
    }
}

fn clean_md(s: &str) -> String {
    // [text](url) -> text
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match (after.find("]("), after.find(')')) {
            (Some(j), Some(k)) if j < k => {
                out.push_str(&after[..j]);
                rest = &after[k + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

pub fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", n / 1024.0 / 1024.0 / 1024.0)
    } else if n >= 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.0} KB", n / 1024.0)
    } else {
        format!("{n:.0} B")
    }
}

fn duration(secs: u64) -> String {
    if secs >= 3600 {
        format!("{} h {} min", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{secs} s")
    }
}

fn ago(t0: u64) -> String {
    let d = now().saturating_sub(t0);
    if d < 60 {
        t("just now")
    } else if d < 3600 {
        tf("{n} min ago", &[("n", &(d / 60).to_string())])
    } else if d < 86400 {
        tf("{n} h ago", &[("n", &(d / 3600).to_string())])
    } else {
        tf("{n} d ago", &[("n", &(d / 86400).to_string())])
    }
}

fn date(rfc3339: &str) -> String {
    rfc3339.get(..10).unwrap_or(rfc3339).to_string()
}

fn clock(unix: u64) -> String {
    // Local time via jiff isn't a UI-crate dependency; show UTC-relative age instead.
    ago(unix)
}

fn sort_label(s: SortKey) -> String {
    match s {
        SortKey::Suite => t("Suite order"),
        SortKey::Name => t("Name"),
        SortKey::Status => t("Status"),
        SortKey::Released => t("Recently released"),
        SortKey::Frequent => t("Most used"),
    }
}

fn check_label(c: CheckEvery) -> String {
    match c {
        CheckEvery::Hour => t("Every hour"),
        CheckEvery::FourHours => t("Every 4 hours"),
        CheckEvery::Day => t("Once a day"),
        CheckEvery::Never => t("Only when I ask"),
    }
}

fn status_word(a: &AppView) -> String {
    match a.status() {
        Status::Checking => t("Checking…"),
        Status::NotAvailable => t("Not available here"),
        Status::Available => t("Available"),
        Status::UpToDate => t("Up to date"),
        Status::UpdateAvailable => t("Update available"),
        Status::NewerThanPublished => t("Up to date"),
        Status::Busy => t("Working…"),
    }
}

fn clear_dir(dir: &std::path::Path) -> u64 {
    let mut freed = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() {
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                if std::fs::remove_file(&p).is_ok() {
                    freed += len;
                }
            }
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md_links() {
        assert_eq!(clean_md("see [the docs](http://x) **now**"), "see the docs now");
        assert_eq!(clean_md("a [b c"), "a [b c");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(22_223_922), "21.2 MB");
        assert_eq!(duration(75), "1 min 15 s");
    }

    #[test]
    fn dates() {
        // Other tests switch the global UI language, so check only the parts every language keeps.
        let d = pretty_date("2026-11-03T10:00:00Z");
        assert!(d.contains('3') && d.contains("2026"), "{d}");
        assert_eq!(pretty_date("garbage"), "garbage");
    }
}
