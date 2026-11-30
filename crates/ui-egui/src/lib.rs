//! AnyCenter UI (eframe/egui): views, theme and i18n. No blocking I/O happens here.

pub mod app;
pub mod i18n;
pub mod theme;

pub use app::{AppInit, LauncherApp, UiRequest, LOGO_PNG};
