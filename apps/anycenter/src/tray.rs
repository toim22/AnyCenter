//! Notification-area icon and menu (tray-icon + muda). Left click shows the window.
//! A tray Quit that the hidden window can't answer is forced after a few seconds
//! ("the window did not answer a quit from the tray: exiting").

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use anycenter_ui_egui::UiRequest;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::win;

pub fn create(tx: Sender<UiRequest>, ctx: egui::Context, quit: Arc<AtomicBool>) -> Option<TrayIcon> {
    let show = MenuItem::new("Show AnyCenter", true, None);
    let check = MenuItem::new("Check for updates", true, None);
    let update_all = MenuItem::new("Update all apps", true, None);
    let github = MenuItem::new("AnyCenter on GitHub", true, None);
    let quit_item = MenuItem::new("Quit AnyCenter", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[
        &show,
        &PredefinedMenuItem::separator(),
        &check,
        &update_all,
        &PredefinedMenuItem::separator(),
        &github,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    let icon = {
        let img = image::load_from_memory(include_bytes!("../../../assets/logo-64.png")).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()?
    };

    let tray = match TrayIconBuilder::new()
        .with_tooltip("AnyCenter")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            log::warn!("no tray icon: {e}");
            return None;
        }
    };

    let ids = (show.id().clone(), check.id().clone(), update_all.id().clone(), github.id().clone(), quit_item.id().clone());
    {
        let tx = tx.clone();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            let id = e.id();
            if id == &ids.0 {
                win::show_main_window();
                let _ = tx.send(UiRequest::Show);
            } else if id == &ids.1 {
                let _ = tx.send(UiRequest::CheckForUpdates);
            } else if id == &ids.2 {
                win::show_main_window();
                let _ = tx.send(UiRequest::UpdateAll);
            } else if id == &ids.3 {
                let _ = webbrowser::open(&format!("https://github.com/{}", anycenter_catalog::LAUNCHER_REPO));
            } else if id == &ids.4 {
                let _ = tx.send(UiRequest::Quit);
                quit.store(true, Ordering::Relaxed);
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(3));
                    log::info!("the window did not answer a quit from the tray: exiting");
                    std::process::exit(0);
                });
            }
            ctx.request_repaint();
        }));
    }
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            win::show_main_window();
            let _ = tx.send(UiRequest::Show);
            ctx.request_repaint();
        }
    }));
    Some(tray)
}
