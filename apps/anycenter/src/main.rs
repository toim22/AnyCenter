//! AnyCenter: launcher and updater for the Any Suite.
//!
//! Startup order (ArtCraft §2.1): arguments → roots → log → settings → single instance
//! (before any window, so two instances never race on first paint) → login item → backend →
//! eframe window (wgpu, glow fallback) → tray.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod logging;
mod settings_file;
mod tray;
mod win;

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, OnceLock};

use anycenter_catalog::{builtin_catalog, Roots, LAUNCHER_APP_ID, LAUNCHER_NAME};
use anycenter_native::single_instance::{self, Acquired, Request};
use anycenter_ui_egui::{AppInit, LauncherApp, UiRequest};

struct Args {
    hidden: bool,
    open: Option<String>,
}

fn parse_args(args: &[String]) -> Args {
    let mut a = Args { hidden: false, open: None };
    let mut it = args.iter().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--hidden" => a.hidden = true,
            "--open" => a.open = it.next().cloned(),
            "--installation" => {} // started by the installer; nothing special yet
            _ => {}
        }
    }
    a
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();

    // Self-update helper mode runs before anything else (no window, no single instance).
    if anycenter_update::finish_args_present(&argv) {
        return ExitCode::from(anycenter_update::run_helper(&argv) as u8);
    }

    let args = parse_args(&argv);
    let roots = Roots::resolve();
    if let Err(e) = roots.ensure() {
        eprintln!("couldn't create AnyCenter's folders: {e}");
    }
    logging::init(&roots);

    let mut settings = settings_file::load(&roots);
    settings.validate(&builtin_catalog());

    // Single instance: hand our request to a running AnyCenter and exit.
    let ctx_cell: Arc<OnceLock<egui::Context>> = Arc::new(OnceLock::new());
    let (ui_tx, ui_rx) = channel::<UiRequest>();
    let request = args.open.clone().map(Request::Open).unwrap_or(Request::Show);
    match single_instance::acquire(&roots.instance_token(), request) {
        Acquired::Forwarded => {
            log::info!("AnyCenter is already running; asked it to show itself");
            return ExitCode::SUCCESS;
        }
        Acquired::Primary(server) => {
            let tx = ui_tx.clone();
            let cell = ctx_cell.clone();
            server.spawn(move |req| {
                let r = match req {
                    Request::Show => UiRequest::Show,
                    Request::Quit => UiRequest::Quit,
                    Request::Open(s) => UiRequest::Open(s),
                };
                if matches!(r, UiRequest::Show | UiRequest::Open(_)) {
                    win::show_main_window();
                }
                let _ = tx.send(r);
                if let Some(c) = cell.get() {
                    c.request_repaint();
                }
            });
        }
        Acquired::Unprotected => {}
    }

    anycenter_native::pins::refresh(settings.start_at_login);
    let last_self_update = anycenter_update::last_result(&roots);
    let quit = Arc::new(AtomicBool::new(false));

    let waker_cell = ctx_cell.clone();
    let backend = anycenter_native::spawn(
        roots.clone(),
        settings.clone(),
        Arc::new(move || {
            if let Some(c) = waker_cell.get() {
                c.request_repaint();
            }
        }),
    );

    // Everything the app needs, taken by whichever renderer starts first.
    let init = Rc::new(RefCell::new(Some(AppInit {
        backend,
        settings,
        roots: roots.clone(),
        requests: ui_rx,
        quit: quit.clone(),
        set_tray_tooltip: None,
        last_self_update,
        start_page: args.open.clone(),
    })));

    let mut result = run(eframe::Renderer::Wgpu, &roots, args.hidden, init.clone(), ctx_cell.clone(), ui_tx.clone(), quit.clone());
    if let Err(e) = &result {
        if init.borrow().is_some() {
            log::warn!("the wgpu renderer couldn't start ({e}); trying OpenGL");
            result = run(eframe::Renderer::Glow, &roots, args.hidden, init, ctx_cell, ui_tx, quit);
        }
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("no graphics adapter can draw to the window: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(
    renderer: eframe::Renderer,
    roots: &Roots,
    hidden: bool,
    init: Rc<RefCell<Option<AppInit>>>,
    ctx_cell: Arc<OnceLock<egui::Context>>,
    ui_tx: Sender<UiRequest>,
    quit: Arc<AtomicBool>,
) -> eframe::Result {
    let icon = image::load_from_memory(anycenter_ui_egui::LOGO_PNG).ok().map(|i| {
        let i = i.to_rgba8();
        let (width, height) = i.dimensions();
        egui::IconData { rgba: i.into_raw(), width, height }
    });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(LAUNCHER_NAME)
        .with_app_id(LAUNCHER_APP_ID)
        .with_inner_size([1180.0, 780.0])
        .with_min_inner_size([880.0, 560.0])
        .with_visible(!hidden);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer,
        persistence_path: Some(roots.settings_file()),
        ..Default::default()
    };
    eframe::run_native(
        LAUNCHER_NAME,
        options,
        Box::new(move |cc| {
            let _ = ctx_cell.set(cc.egui_ctx.clone());
            let mut init = init.borrow_mut().take().ok_or("the app was already started")?;
            if let Some(t) = tray::create(ui_tx, cc.egui_ctx.clone(), quit) {
                init.set_tray_tooltip = Some(Box::new(move |tip: &str| {
                    let _ = t.set_tooltip(Some(tip));
                }));
            }
            Ok(Box::new(LauncherApp::new(cc, init)))
        }),
    )
}
