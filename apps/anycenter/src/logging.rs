//! Log file with rotation (`anycenter.log`, `.1.log`, `.2.log`) through env_logger.
//! Default filter: `warn,anycenter=info,anycenter_native=info,anycenter_update=info,anycenter_ui_egui=info`.

use std::io::Write;
use std::path::Path;

use anycenter_catalog::Roots;

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const DEFAULT_FILTER: &str =
    "warn,wgpu_hal=error,wgpu_core=error,anycenter=info,anycenter_native=info,anycenter_update=info,anycenter_ui_egui=info";

fn rotate(path: &Path) {
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) < MAX_BYTES {
        return;
    }
    let with = |n: u32| path.with_file_name(format!("anycenter.{n}.log"));
    let _ = std::fs::remove_file(with(2));
    let _ = std::fs::rename(with(1), with(2));
    let _ = std::fs::rename(path, with(1));
}

pub fn init(roots: &Roots) {
    let path = roots.log_file();
    rotate(&path);
    let mut builder = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_FILTER));
    builder.format(|buf, record| {
        writeln!(
            buf,
            "[{} {} {}] {}",
            jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ"),
            record.level(),
            record.target(),
            record.args()
        )
    });
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => {
            builder.target(env_logger::Target::Pipe(Box::new(file)));
            let _ = builder.try_init();
            log::info!("# AnyCenter {}, log file {}", anycenter_catalog::launcher_version(), path.display());
        }
        Err(e) => {
            let _ = builder.try_init();
            log::warn!("no log file: {e}");
        }
    }
}
