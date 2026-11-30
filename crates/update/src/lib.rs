//! AnyCenter self-update (ArtCraft `craft_update::self_update`).
//!
//! Two modes, chosen from how AnyCenter is installed:
//!
//! * **Installer** – AnyCenter was installed by its Inno Setup installer. The new
//!   `*-setup.exe` is downloaded and verified, a copy of the current exe is staged in
//!   `launcher-update-helper\` and started with `--finish-self-update`; it waits for us to
//!   exit, runs the installer silently in the same scope and relaunches AnyCenter.
//! * **Portable** – the new `anycenter.exe` is taken from the release ZIP, verified (SHA-256,
//!   file version, Authenticode publisher when we are signed) and staged as the helper; the
//!   helper waits for us to exit, swaps itself over the old exe (keeping `.old` for rollback)
//!   and relaunches.
//!
//! State files in the data root: `self-update.txt` (`v<version>\n<unix time>`),
//! `self-update-done.txt`, `self-update-error.txt`.

pub mod self_update;
pub mod signature;

pub use self_update::{finish_args_present, last_result, mode, run_helper, start, Mode, Progress};
