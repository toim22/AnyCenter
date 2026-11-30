//! The job engine. The UI never does I/O: it sends [`Command`]s, reads a [`Model`] snapshot
//! every frame and drains [`Event`]s. Worker threads do the network, installer and registry
//! work; one global gate serialises installers ("Waiting for other installs…").

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anycenter_catalog::version::{is_newer, pick_asset, same, windows_candidates};
use anycenter_catalog::{
    builtin_catalog, launcher_version, merge_catalog, now, AppDef, Arch, Notice, PackageKind, Release,
    Roots, Settings, Throttle, VersionTrack, LAUNCHER_REPO,
};

use crate::http::{Control, Http, HttpError, CANCEL, PAUSE, RUN};
use crate::install_context::{self, Installed, UninstallEntry};
use crate::{feed_throttle, install, notify, process, source};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Command {
    Refresh { force: bool },
    /// Install a specific version (or the latest) in a specific format (or the best one).
    Install { slug: String, version: Option<String>, kind: Option<PackageKind> },
    Update { slug: String },
    UpdateAll,
    Reinstall { slug: String },
    Uninstall { slug: String },
    Pause { slug: String },
    Resume { slug: String },
    Cancel { slug: String },
    /// Close the running app so a waiting job can continue.
    CloseApp { slug: String },
    Launch { slug: String },
    Settings(Box<Settings>),
    Rescan,
}

#[derive(Debug, Clone)]
pub enum Event {
    Info(String),
    Error(String),
    /// Settings changes the backend made (the UI owns persistence).
    Notified { slug: String, version: String },
    LastCheck(u64),
    Launched { slug: String },
    Renamed { old: String, new: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Install,
    Update,
    Reinstall,
    Uninstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Downloading,
    Verifying,
    WaitingForApp,
    WaitingForGate,
    Installing,
    Removing,
    Paused,
}

#[derive(Debug, Clone)]
pub struct JobView {
    pub kind: JobKind,
    pub phase: Phase,
    pub version: String,
    pub package: Option<PackageKind>,
    pub done: u64,
    pub total: u64,
    pub bytes_per_sec: f64,
}

impl JobView {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
    pub fn eta_secs(&self) -> Option<u64> {
        (self.bytes_per_sec > 1.0 && self.total > self.done)
            .then(|| ((self.total - self.done) as f64 / self.bytes_per_sec) as u64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Checking,
    NotAvailable,
    Available,
    UpToDate,
    UpdateAvailable,
    NewerThanPublished,
    Busy,
}

#[derive(Debug, Clone)]
pub struct AppView {
    pub def: AppDef,
    pub installed: Option<Installed>,
    /// Windows-installable releases, newest first.
    pub releases: Vec<Release>,
    /// The release AnyCenter would install (track, pre-releases and pins applied).
    pub target: Option<Release>,
    pub job: Option<JobView>,
    pub error: Option<String>,
    pub running: bool,
    /// Releases came from the cache because GitHub couldn't be reached.
    pub stale: bool,
    pub loaded: bool,
}

impl AppView {
    pub fn status(&self) -> Status {
        if self.job.is_some() {
            return Status::Busy;
        }
        match (&self.installed, &self.target) {
            (_, None) if !self.loaded => Status::Checking,
            (None, None) => Status::NotAvailable,
            (None, Some(_)) => Status::Available,
            (Some(_), None) => Status::UpToDate,
            (Some(i), Some(t)) => {
                if is_newer(&t.version, &i.version) {
                    Status::UpdateAvailable
                } else if is_newer(&i.version, &t.version) {
                    Status::NewerThanPublished
                } else {
                    Status::UpToDate
                }
            }
        }
    }
    pub fn has_update(&self) -> bool {
        matches!(self.status(), Status::UpdateAvailable)
            || (self.job.is_some()
                && matches!(self.job.as_ref().map(|j| j.kind), Some(JobKind::Update)))
    }
    pub fn latest_version(&self) -> Option<&str> {
        self.target.as_ref().map(|r| r.version.as_str())
    }
}

#[derive(Debug, Clone, Default)]
pub struct LauncherView {
    pub current: String,
    pub latest: Option<Release>,
    /// AnyCenter's releases on its track, newest first (for "What's new").
    pub releases: Vec<Release>,
}

impl LauncherView {
    pub fn update_available(&self) -> bool {
        self.latest.as_ref().is_some_and(|r| is_newer(&r.version, &self.current))
    }
}

#[derive(Debug, Clone)]
pub struct Activity {
    pub at: u64,
    pub text: String,
    pub error: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub apps: Vec<AppView>,
    pub checking: bool,
    pub last_check: Option<u64>,
    /// Network problem of the last check, if any.
    pub offline: Option<String>,
    pub rate_limited_until: Option<u64>,
    pub notices: Vec<Notice>,
    pub launcher: LauncherView,
    pub activity: Vec<Activity>,
    pub uninstall_entries: usize,
}

impl Model {
    pub fn app(&self, slug: &str) -> Option<&AppView> {
        self.apps.iter().find(|a| a.def.slug == slug)
    }
    pub fn updates(&self) -> Vec<&AppView> {
        self.apps.iter().filter(|a| a.status() == Status::UpdateAvailable).collect()
    }
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub struct Backend {
    tx: Sender<Command>,
    events: Receiver<Event>,
    inner: Arc<Inner>,
}

impl Backend {
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }
    pub fn sender(&self) -> Sender<Command> {
        self.tx.clone()
    }
    pub fn model(&self) -> Model {
        self.inner.model.read().map(|m| m.clone()).unwrap_or_default()
    }
    pub fn poll_events(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }
    pub fn http(&self) -> Http {
        self.inner.http.clone()
    }
    pub fn roots(&self) -> &Roots {
        &self.inner.roots
    }
    pub fn uninstall_entries(&self) -> Vec<UninstallEntry> {
        install_context::uninstall_entries()
    }
}

/// Start the backend thread.
pub fn spawn(roots: Roots, settings: Settings, waker: Waker) -> Backend {
    let (tx, rx) = channel();
    let (etx, erx) = channel();
    let http = Http::new(&launcher_version());
    let catalog = merge_catalog(
        builtin_catalog(),
        settings.remote_catalog.then(|| source::load_cached_catalog(&roots.catalog_cache())).flatten().as_ref(),
    );
    let model = Model {
        apps: catalog
            .iter()
            .map(|d| AppView {
                def: d.clone(),
                installed: None,
                releases: Vec::new(),
                target: None,
                job: None,
                error: None,
                running: false,
                stale: false,
                loaded: false,
            })
            .collect(),
        last_check: settings.last_check,
        launcher: LauncherView { current: launcher_version(), ..Default::default() },
        ..Model::default()
    };
    let inner = Arc::new(Inner {
        roots,
        http,
        model: RwLock::new(model),
        settings: RwLock::new(settings),
        controls: Mutex::new(HashMap::new()),
        close_requests: Mutex::new(Vec::new()),
        gate: Mutex::new(()),
        events: etx,
        waker,
        checking: AtomicBool::new(false),
        cached: Mutex::new(HashMap::new()),
    });
    let i2 = inner.clone();
    let tx2 = tx.clone();
    std::thread::Builder::new()
        .name("backend".into())
        .spawn(move || run(i2, rx, tx2))
        .expect("backend thread");
    Backend { tx, events: erx, inner }
}

// ---------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------

struct Inner {
    roots: Roots,
    http: Http,
    model: RwLock<Model>,
    settings: RwLock<Settings>,
    controls: Mutex<HashMap<String, Control>>,
    close_requests: Mutex<Vec<String>>,
    gate: Mutex<()>,
    events: Sender<Event>,
    waker: Waker,
    checking: AtomicBool,
    /// All releases per repo (including ones not installable here), for the launcher row.
    cached: Mutex<HashMap<String, Vec<Release>>>,
}

impl Inner {
    fn wake(&self) {
        (self.waker)();
    }
    fn settings(&self) -> Settings {
        self.settings.read().map(|s| s.clone()).unwrap_or_default()
    }
    fn with_model<R>(&self, f: impl FnOnce(&mut Model) -> R) -> R {
        let r = {
            let mut m = self.model.write().unwrap_or_else(|e| e.into_inner());
            f(&mut m)
        };
        self.wake();
        r
    }
    fn with_app(&self, slug: &str, f: impl FnOnce(&mut AppView)) {
        self.with_model(|m| {
            if let Some(a) = m.apps.iter_mut().find(|a| a.def.slug == slug) {
                f(a)
            }
        });
    }
    fn app(&self, slug: &str) -> Option<AppView> {
        self.model.read().ok()?.app(slug).cloned()
    }
    fn activity(&self, text: impl Into<String>, error: bool) {
        let text = text.into();
        if error {
            log::warn!("{text}");
        } else {
            log::info!("{text}");
        }
        self.with_model(|m| {
            m.activity.insert(0, Activity { at: now(), text: text.clone(), error });
            m.activity.truncate(200);
        });
        let _ = self.events.send(if error { Event::Error(text) } else { Event::Info(text) });
    }
}

fn run(inner: Arc<Inner>, rx: Receiver<Command>, tx: Sender<Command>) {
    // First pass: detect installs immediately (cheap), then check the network.
    rescan(&inner);
    spawn_refresh(&inner, &tx, false);
    let mut last_scan = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_secs(3)) {
            Ok(cmd) => handle(&inner, &tx, cmd),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if last_scan.elapsed() >= Duration::from_secs(3) {
            last_scan = Instant::now();
            refresh_running(&inner);
            let s = inner.settings();
            if let (Some(every), false) = (s.check_every.seconds(), inner.checking.load(Ordering::Relaxed)) {
                let last = inner.model.read().ok().and_then(|m| m.last_check).unwrap_or(0);
                if now().saturating_sub(last) >= every {
                    spawn_refresh(&inner, &tx, false);
                }
            }
        }
    }
}

fn handle(inner: &Arc<Inner>, tx: &Sender<Command>, cmd: Command) {
    match cmd {
        Command::Refresh { force } => spawn_refresh(inner, tx, force),
        Command::Rescan => rescan(inner),
        Command::Settings(s) => {
            let old = inner.settings();
            let recompute = old.prereleases != s.prereleases
                || old.versions != s.versions
                || old.pinned_versions != s.pinned_versions
                || old.launcher_version != s.launcher_version
                || old.remote_catalog != s.remote_catalog;
            if let Ok(mut w) = inner.settings.write() {
                *w = *s;
            }
            if recompute {
                recompute_targets(inner);
            }
        }
        Command::Install { slug, version, kind } => {
            let installed = inner.app(&slug).and_then(|a| a.installed).is_some();
            let job = if installed { JobKind::Reinstall } else { JobKind::Install };
            spawn_job(inner, &slug, job, version, kind);
        }
        Command::Update { slug } => spawn_job(inner, &slug, JobKind::Update, None, None),
        Command::Reinstall { slug } => {
            let v = inner.app(&slug).and_then(|a| a.installed.map(|i| i.version));
            spawn_job(inner, &slug, JobKind::Reinstall, v, None)
        }
        Command::UpdateAll => {
            let slugs: Vec<String> = inner
                .model
                .read()
                .map(|m| m.updates().iter().map(|a| a.def.slug.clone()).collect())
                .unwrap_or_default();
            for s in slugs {
                spawn_job(inner, &s, JobKind::Update, None, None);
            }
        }
        Command::Uninstall { slug } => spawn_job(inner, &slug, JobKind::Uninstall, None, None),
        Command::Pause { slug } => set_control(inner, &slug, PAUSE),
        Command::Cancel { slug } => {
            set_control(inner, &slug, CANCEL);
            // A paused job has no thread; clear it here.
            let paused = inner.app(&slug).and_then(|a| a.job).is_some_and(|j| j.phase == Phase::Paused);
            if paused {
                if let Ok(mut c) = inner.controls.lock() {
                    c.remove(&slug);
                }
                inner.with_app(&slug, |a| a.job = None);
            }
        }
        Command::Resume { slug } => {
            let job = inner.app(&slug).and_then(|a| a.job);
            if let Some(j) = job.filter(|j| j.phase == Phase::Paused) {
                if let Ok(mut c) = inner.controls.lock() {
                    c.remove(&slug);
                }
                inner.with_app(&slug, |a| a.job = None);
                spawn_job(inner, &slug, j.kind, Some(j.version), j.package);
            }
        }
        Command::CloseApp { slug } => {
            if let Ok(mut c) = inner.close_requests.lock() {
                c.push(slug);
            }
        }
        Command::Launch { slug } => launch(inner, &slug),
    }
}

fn set_control(inner: &Inner, slug: &str, v: u8) {
    if let Some(c) = inner.controls.lock().ok().and_then(|c| c.get(slug).cloned()) {
        c.store(v, Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// Detection
// ---------------------------------------------------------------------------

fn rescan(inner: &Inner) {
    let entries = install_context::uninstall_entries();
    let ledger = install::load_ledger(&inner.roots);
    let procs = process::list_processes();
    inner.with_model(|m| {
        m.uninstall_entries = entries.len();
        for a in m.apps.iter_mut() {
            a.installed = install_context::detect(&a.def, &entries, &ledger);
            a.running = is_app_running(a, &procs);
        }
    });
}

fn is_app_running(a: &AppView, procs: &[(u32, PathBuf)]) -> bool {
    let Some(i) = &a.installed else { return false };
    if i.location.as_os_str().is_empty() {
        return false;
    }
    let dir = i.location.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    let dir = dir.trim_end_matches('\\').to_string() + "\\";
    procs.iter().any(|(_, p)| p.to_string_lossy().to_ascii_lowercase().starts_with(&dir))
}

fn refresh_running(inner: &Inner) {
    let procs = process::list_processes();
    let changed = {
        let m = match inner.model.read() {
            Ok(m) => m,
            Err(_) => return,
        };
        m.apps.iter().any(|a| a.running != is_app_running(a, &procs))
    };
    if changed {
        inner.with_model(|m| {
            for a in m.apps.iter_mut() {
                a.running = is_app_running(a, &procs);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Refresh
// ---------------------------------------------------------------------------

fn spawn_refresh(inner: &Arc<Inner>, tx: &Sender<Command>, force: bool) {
    if inner.checking.swap(true, Ordering::SeqCst) {
        return;
    }
    let inner = inner.clone();
    let tx = tx.clone();
    std::thread::Builder::new()
        .name("refresh".into())
        .spawn(move || {
            inner.with_model(|m| m.checking = true);
            refresh(&inner, &tx, force);
            inner.with_model(|m| m.checking = false);
            inner.checking.store(false, Ordering::SeqCst);
        })
        .ok();
}

fn refresh(inner: &Arc<Inner>, tx: &Sender<Command>, force: bool) {
    let settings = inner.settings();
    let throttle_path = inner.roots.throttle();
    let mut throttle = feed_throttle::load(&throttle_path);
    rescan(inner);

    if !force {
        if let Some(until) = feed_throttle::blocked(&throttle) {
            log::info!("refresh skipped: backing off until {until}");
            inner.with_model(|m| m.rate_limited_until = (throttle.throttles > 0).then_some(until));
            recompute_targets(inner);
            return;
        }
    }

    // 1) Remote catalog (apps, renames, notices).
    let mut catalog_remote = None;
    if settings.remote_catalog {
        match source::refresh_catalog(&inner.http, &inner.roots.catalog_cache()) {
            Ok(c) => catalog_remote = c,
            Err(e) => {
                log::info!("remote catalog unavailable ({e}); using the saved copy");
                catalog_remote = source::load_cached_catalog(&inner.roots.catalog_cache());
            }
        }
    }
    if let Some(rc) = &catalog_remote {
        for r in &rc.app_renames {
            let _ = inner.events.send(Event::Renamed { old: r.old_slug.clone(), new: r.new_slug.clone() });
        }
    }
    let catalog = merge_catalog(builtin_catalog(), catalog_remote.as_ref());
    let current = launcher_version();
    let notices: Vec<Notice> = catalog_remote
        .as_ref()
        .map(|c| {
            c.notices
                .iter()
                .filter(|n| n.below_version.as_deref().is_none_or(|b| is_newer(b, &current)))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    inner.with_model(|m| {
        // Keep runtime state of known apps, add new ones, drop removed ones.
        let mut next = Vec::new();
        for def in &catalog {
            let existing = m.apps.iter().find(|a| a.def.slug == def.slug).cloned();
            next.push(match existing {
                Some(mut a) => {
                    a.def = def.clone();
                    a
                }
                None => AppView {
                    def: def.clone(),
                    installed: None,
                    releases: Vec::new(),
                    target: None,
                    job: None,
                    error: None,
                    running: false,
                    stale: false,
                    loaded: false,
                },
            });
        }
        m.apps = next;
        m.notices = notices;
    });
    rescan(inner);

    // 2) GitHub releases per app + the launcher itself.
    let mut repos: Vec<String> = catalog.iter().map(|a| a.repo.clone()).collect();
    repos.push(LAUNCHER_REPO.to_string());
    let mut first_error: Option<String> = None;
    let mut rate_limited: Option<Option<u64>> = None;
    for repo in &repos {
        let r = source::github_releases(&inner.http, &inner.roots.releases_cache(), repo);
        let mut app_error = None;
        if let Some(err) = &r.error {
            match err {
                HttpError::RateLimited { reset_at } => rate_limited = Some(*reset_at),
                // A missing repository is that app's problem, not a network outage.
                HttpError::Status(404, _) => {
                    if repo != LAUNCHER_REPO {
                        app_error = Some(format!("the repository {repo} wasn't found on GitHub"));
                    }
                }
                e => {
                    if first_error.is_none() {
                        first_error = Some(e.to_string());
                    }
                }
            }
        }
        if let Ok(mut c) = inner.cached.lock() {
            c.insert(repo.clone(), r.releases.clone());
        }
        let stale = r.stale;
        inner.with_model(|m| {
            for a in m.apps.iter_mut().filter(|a| &a.def.repo == repo) {
                a.stale = stale;
                a.loaded = true;
                if a.job.is_none() {
                    a.error = app_error.clone();
                }
            }
        });
    }
    recompute_targets(inner);

    // 3) Throttle bookkeeping and status.
    match (&rate_limited, &first_error) {
        (Some(reset), _) => {
            feed_throttle::on_rate_limited(&mut throttle, *reset);
            let until = throttle.not_before;
            inner.with_model(|m| {
                m.rate_limited_until = Some(until);
                m.offline = None;
            });
        }
        (None, Some(e)) => {
            feed_throttle::on_failure(&mut throttle);
            let e = e.clone();
            inner.with_model(|m| {
                m.offline = Some(e);
                m.rate_limited_until = None;
            });
        }
        (None, None) => {
            feed_throttle::on_success(&mut throttle);
            let t = now();
            inner.with_model(|m| {
                m.offline = None;
                m.rate_limited_until = None;
                m.last_check = Some(t);
            });
            let _ = inner.events.send(Event::LastCheck(t));
        }
    }
    feed_throttle::save(&throttle_path, &throttle);
    if throttle == Throttle::default() {
        log::info!("checked {} repositories", repos.len());
    }

    // 4) Notifications and automatic updates.
    let updates: Vec<(String, String, String, bool)> = inner
        .model
        .read()
        .map(|m| {
            m.updates()
                .iter()
                .map(|a| {
                    (
                        a.def.slug.clone(),
                        a.def.name.clone(),
                        a.latest_version().unwrap_or_default().to_string(),
                        settings.track(&a.def.slug) == VersionTrack::Pinned,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let fresh: Vec<&(String, String, String, bool)> = updates
        .iter()
        .filter(|(slug, _, v, _)| settings.notified.get(slug) != Some(v))
        .collect();
    if settings.notify && !fresh.is_empty() && !settings.auto_update {
        if fresh.len() == 1 {
            let (_, name, v, _) = fresh[0];
            notify::toast(&format!("{name} {v} is available"), "Open AnyCenter to update.");
        } else {
            let names: Vec<&str> = fresh.iter().map(|f| f.1.as_str()).collect();
            notify::toast(&format!("{} updates are available", fresh.len()), &names.join(", "));
        }
    }
    for (slug, _, v, _) in &fresh {
        if let Ok(mut s) = inner.settings.write() {
            s.notified.insert(slug.clone(), v.clone());
        }
        let _ = inner.events.send(Event::Notified { slug: slug.clone(), version: v.clone() });
    }
    if settings.auto_update {
        for (slug, _, _, pinned) in &updates {
            if !pinned {
                let _ = tx.send(Command::Update { slug: slug.clone() });
            }
        }
    }
}

/// Apply tracks, pins and pre-release settings to the cached releases.
fn recompute_targets(inner: &Inner) {
    let settings = inner.settings();
    let cached = inner.cached.lock().map(|c| c.clone()).unwrap_or_default();
    let cache_file: anycenter_catalog::ReleaseCache =
        anycenter_catalog::paths::read_json(&inner.roots.releases_cache());
    let releases_for = |repo: &str| -> Vec<Release> {
        cached
            .get(repo)
            .cloned()
            .or_else(|| cache_file.entries.get(repo).map(|e| e.releases.clone()))
            .unwrap_or_default()
    };
    let host = Arch::current();
    inner.with_model(|m| {
        for a in m.apps.iter_mut() {
            let mut rel: Vec<Release> = releases_for(&a.def.repo)
                .into_iter()
                .filter(|r| !windows_candidates(r, host, &[]).is_empty())
                .collect();
            rel.sort_by(|x, y| anycenter_catalog::version::compare(&y.version, &x.version));
            if !rel.is_empty() {
                a.loaded = true;
            }
            let pre = settings.wants_prereleases(&a.def.slug);
            a.target = match settings.pinned_version(&a.def.slug) {
                Some(v) => rel.iter().find(|r| same(&r.version, v)).cloned(),
                None => rel.iter().find(|r| pre || !r.prerelease).cloned(),
            };
            a.releases = rel;
        }
        let pre = settings.launcher_version == VersionTrack::Preview;
        let mut lr: Vec<Release> = releases_for(LAUNCHER_REPO)
            .into_iter()
            .filter(|r| pre || !r.prerelease)
            .filter(|r| !windows_candidates(r, host, &[]).is_empty())
            .collect();
        lr.sort_by(|x, y| anycenter_catalog::version::compare(&y.version, &x.version));
        m.launcher.latest = lr.first().cloned();
        m.launcher.releases = lr;
        m.launcher.current = launcher_version();
    });
}

// ---------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------

fn spawn_job(inner: &Arc<Inner>, slug: &str, kind: JobKind, version: Option<String>, package: Option<PackageKind>) {
    let Some(app) = inner.app(slug) else { return };
    if app.job.is_some() {
        return;
    }
    let control: Control = Arc::new(AtomicU8::new(RUN));
    if let Ok(mut c) = inner.controls.lock() {
        c.insert(slug.to_string(), control.clone());
    }
    inner.with_app(slug, |a| {
        a.error = None;
        a.job = Some(JobView {
            kind,
            phase: Phase::Queued,
            version: version.clone().unwrap_or_default(),
            package,
            done: 0,
            total: 0,
            bytes_per_sec: 0.0,
        })
    });
    let inner = inner.clone();
    let slug = slug.to_string();
    std::thread::Builder::new()
        .name(format!("job-{slug}"))
        .spawn(move || {
            log::info!("{slug}: starting {kind:?} job");
            let result = match kind {
                JobKind::Uninstall => run_uninstall(&inner, &slug, &control),
                _ => run_install(&inner, &slug, kind, version, package, &control),
            };
            let paused = control.load(Ordering::Relaxed) == PAUSE;
            match result {
                Err(JobError::Paused) if paused => {
                    inner.with_app(&slug, |a| {
                        if let Some(j) = a.job.as_mut() {
                            j.phase = Phase::Paused;
                            j.bytes_per_sec = 0.0;
                        }
                    });
                    return; // keep the control for Resume/Cancel
                }
                Err(JobError::Cancelled) | Err(JobError::Paused) => {
                    inner.with_app(&slug, |a| a.job = None);
                    inner.activity(format!("{}: cancelled", name_of(&inner, &slug)), false);
                }
                Err(JobError::Failed(msg)) => {
                    let m2 = msg.clone();
                    inner.with_app(&slug, |a| {
                        a.job = None;
                        a.error = Some(m2);
                    });
                    inner.activity(format!("{}: {msg}", name_of(&inner, &slug)), true);
                }
                Ok(text) => {
                    inner.with_app(&slug, |a| a.job = None);
                    inner.activity(text, false);
                }
            }
            if let Ok(mut c) = inner.controls.lock() {
                c.remove(&slug);
            }
            rescan(&inner);
        })
        .ok();
}

enum JobError {
    Cancelled,
    Paused,
    Failed(String),
}

impl From<String> for JobError {
    fn from(s: String) -> Self {
        JobError::Failed(s)
    }
}

fn name_of(inner: &Inner, slug: &str) -> String {
    inner.app(slug).map(|a| a.def.name).unwrap_or_else(|| slug.to_string())
}

fn set_phase(inner: &Inner, slug: &str, phase: Phase) {
    inner.with_app(slug, |a| {
        if let Some(j) = a.job.as_mut() {
            j.phase = phase;
        }
    });
}

fn check(control: &Control) -> Result<(), JobError> {
    match control.load(Ordering::Relaxed) {
        CANCEL => Err(JobError::Cancelled),
        PAUSE => Err(JobError::Paused),
        _ => Ok(()),
    }
}

/// Wait until the app is closed (or the user asks us to close it). Returns whether we closed it.
fn wait_for_app_closed(inner: &Inner, app: &AppView, control: &Control) -> Result<bool, JobError> {
    let Some(i) = &app.installed else { return Ok(false) };
    if i.location.as_os_str().is_empty() {
        return Ok(false);
    }
    let mut closed_by_us = false;
    loop {
        let running = process::running_in(&i.location);
        if running.is_empty() {
            return Ok(closed_by_us);
        }
        set_phase(inner, &app.def.slug, Phase::WaitingForApp);
        let asked = inner
            .close_requests
            .lock()
            .map(|mut c| {
                let hit = c.iter().any(|s| s == &app.def.slug);
                c.retain(|s| s != &app.def.slug);
                hit
            })
            .unwrap_or(false);
        if asked {
            let pids: Vec<u32> = running.iter().map(|(p, _)| *p).collect();
            process::close_processes(&pids, Duration::from_secs(8));
            closed_by_us = true;
            continue;
        }
        match control.load(Ordering::Relaxed) {
            CANCEL | PAUSE => return Err(JobError::Cancelled),
            _ => std::thread::sleep(Duration::from_millis(400)),
        }
    }
}

fn run_install(
    inner: &Arc<Inner>,
    slug: &str,
    kind: JobKind,
    version: Option<String>,
    package: Option<PackageKind>,
    control: &Control,
) -> Result<String, JobError> {
    let settings = inner.settings();
    let app = inner.app(slug).ok_or_else(|| "this app is no longer in the catalog".to_string())?;
    let name = app.def.name.clone();

    let release = match version.as_deref().filter(|v| !v.is_empty()) {
        Some(v) => app.releases.iter().find(|r| same(&r.version, v)).cloned(),
        None => app.target.clone(),
    }
    .ok_or_else(|| "No release published yet for this system".to_string())?;

    // Format stickiness: updates keep the format the app was installed with.
    let sticky = package.or(match (&app.installed, kind) {
        (Some(i), JobKind::Update | JobKind::Reinstall) => Some(i.kind),
        _ => None,
    });
    let cand = pick_asset(&release, Arch::current(), sticky, &settings.preferred_kinds)
        .or_else(|| {
            // Installed with a format this release doesn't publish: fall back to the best one.
            (package.is_none()).then(|| pick_asset(&release, Arch::current(), None, &settings.preferred_kinds)).flatten()
        })
        .ok_or_else(|| "No downloads for this system".to_string())?;
    let mut asset = cand.asset.clone();
    if asset.sha256.is_none() {
        let sums = source::sha256sums(&inner.http, &release);
        asset.sha256 = sums.into_iter().find(|(_, n)| n == &asset.name).map(|(h, _)| h);
    }
    inner.with_app(slug, |a| {
        if let Some(j) = a.job.as_mut() {
            j.version = release.version.clone();
            j.package = Some(cand.kind);
            j.phase = Phase::Downloading;
            j.total = asset.size;
        }
    });
    log::info!("{name}: starting update to {} ({})", release.version, cand.kind.label());

    // Download.
    let dest = inner.roots.downloads().join(install::download_name(&app.def, &release.version, &asset.name));
    let mut last = (Instant::now(), 0u64);
    let mut speed = 0.0f64;
    let slug_s = slug.to_string();
    let inner_p = inner.clone();
    let mut progress = |done: u64, total: u64| {
        let dt = last.0.elapsed().as_secs_f64();
        if dt >= 0.25 {
            let inst = (done.saturating_sub(last.1)) as f64 / dt;
            speed = if speed == 0.0 { inst } else { speed * 0.7 + inst * 0.3 };
            last = (Instant::now(), done);
        }
        let verifying = total > 0 && done >= total;
        inner_p.with_app(&slug_s, |a| {
            if let Some(j) = a.job.as_mut() {
                j.done = done;
                j.total = total;
                j.bytes_per_sec = speed;
                if verifying {
                    j.phase = Phase::Verifying;
                }
            }
        });
    };
    let size = (asset.size > 0).then_some(asset.size);
    let file = match inner.http.download(&asset.url, &dest, size, asset.sha256.as_deref(), control, &mut progress) {
        Ok(f) => f,
        Err(HttpError::Cancelled) => {
            let _ = std::fs::remove_file(crate::http::part_path(&dest));
            return Err(JobError::Cancelled);
        }
        Err(HttpError::Paused) => return Err(JobError::Paused),
        Err(e) => return Err(JobError::Failed(e.to_string())),
    };
    check(control)?;

    // The app must be closed before its files are replaced.
    let closed_by_us = wait_for_app_closed(inner, &app, control)?;

    // One installer at a time.
    set_phase(inner, slug, Phase::WaitingForGate);
    let _gate = inner.gate.lock().unwrap_or_else(|e| e.into_inner());
    check(control)?;
    set_phase(inner, slug, Phase::Installing);
    log::info!("{name}: download ready ({}), running installer...", file.display());

    let log_path = dest.with_extension("log");
    let req = install::InstallRequest {
        app: &app.def,
        kind: cand.kind,
        version: &release.version,
        file: &file,
        log: &log_path,
        current: app.installed.as_ref(),
        settings: &settings,
        roots: &inner.roots,
    };
    install::install(&req)?;
    drop(_gate);

    // Verify what Windows now reports.
    rescan(inner);
    let after = inner.app(slug).and_then(|a| a.installed);
    if let Some(i) = &after {
        if !same(&i.version, &release.version) {
            log::warn!("{name}: installed version reads {} after installing {}", i.version, release.version);
        }
    }
    if settings.clean_downloads {
        let _ = std::fs::remove_file(&file);
    }
    if closed_by_us {
        if let Some(exe) = after.and_then(|i| i.exe) {
            let _ = process::launch(&exe, &[]);
        }
    }
    let checked = if asset.sha256.is_some() {
        ""
    } else {
        " (this release publishes no checksum, so only its size was checked)"
    };
    Ok(match kind {
        JobKind::Update => format!("{name} updated to {}{checked}", release.version),
        _ => format!("{name} installed: {}{checked}", release.version),
    })
}

fn run_uninstall(inner: &Arc<Inner>, slug: &str, control: &Control) -> Result<String, JobError> {
    let app = inner.app(slug).ok_or_else(|| "unknown app".to_string())?;
    let installed = app.installed.clone().ok_or_else(|| format!("{} isn't installed", app.def.name))?;
    wait_for_app_closed(inner, &app, control)?;
    set_phase(inner, slug, Phase::WaitingForGate);
    let _gate = inner.gate.lock().unwrap_or_else(|e| e.into_inner());
    set_phase(inner, slug, Phase::Removing);
    install::uninstall(&app.def, &installed, &inner.roots)?;
    drop(_gate);
    rescan(inner);
    if inner.app(slug).and_then(|a| a.installed).is_some() {
        // Uninstallers sometimes finish removing a moment later.
        std::thread::sleep(Duration::from_secs(2));
        rescan(inner);
    }
    Ok(format!("{} was removed", app.def.name))
}

fn launch(inner: &Inner, slug: &str) {
    let Some(app) = inner.app(slug) else { return };
    let Some(exe) = app.installed.as_ref().and_then(|i| i.exe.clone()) else {
        inner.activity(format!("Couldn't open {}: its program file wasn't found", app.def.name), true);
        return;
    };
    let flags = inner.settings().launch_flags.get(slug).cloned().unwrap_or_default();
    let args = match process::shell_split(&flags) {
        Some(a) => a,
        None => {
            inner.activity(
                format!("{} wasn't opened: a quote in its launch options isn't closed.", app.def.name),
                true,
            );
            return;
        }
    };
    match process::launch(&exe, &args) {
        Ok(()) => {
            let _ = inner.events.send(Event::Launched { slug: slug.to_string() });
            inner.with_app(slug, |a| a.running = true);
        }
        Err(e) => inner.activity(format!("Couldn't open {}: {e}", app.def.name), true),
    }
}
