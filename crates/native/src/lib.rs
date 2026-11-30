//! AnyCenter native backend: everything that blocks (network, registry, installers,
//! processes, sockets). Never touches egui.

pub mod backend;
pub mod feed_throttle;
pub mod http;
pub mod install;
pub mod install_context;
pub mod notify;
pub mod pins;
pub mod process;
pub mod proxy;
pub mod single_instance;
pub mod source;

pub use backend::{spawn, AppView, Backend, Command, Event, JobKind, JobView, Model, Phase, Status};
pub use install_context::Installed;
