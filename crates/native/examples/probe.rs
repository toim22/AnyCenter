//! Live probe: detection + GitHub resolution without the UI. `cargo run -p anycenter_native --example probe`
use std::sync::Arc;
fn main() {
    let dir = std::env::temp_dir().join("anycenter-probe");
    let roots = anycenter_catalog::Roots::at(&dir);
    roots.ensure().unwrap();
    let b = anycenter_native::spawn(roots, Default::default(), Arc::new(|| {}));
    std::thread::sleep(std::time::Duration::from_secs(1));
    let start = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let m = b.model();
        if (!m.checking && m.apps.iter().all(|a| a.loaded)) || start.elapsed().as_secs() > 60 { break; }
    }
    let m = b.model();
    println!("offline={:?} rate={:?} launcher={:?}", m.offline, m.rate_limited_until, m.launcher.latest.as_ref().map(|r| &r.version));
    for a in &m.apps {
        println!("{:12} installed={:?} scope={:?} kind={:?} exe={:?} running={} target={:?} releases={} status={:?}",
            a.def.name, a.installed.as_ref().map(|i| &i.version), a.installed.as_ref().map(|i| i.scope),
            a.installed.as_ref().map(|i| i.kind), a.installed.as_ref().and_then(|i| i.exe.clone()), a.running,
            a.target.as_ref().map(|r| &r.tag), a.releases.len(), a.status());
    }
    for e in b.poll_events() { println!("event {e:?}"); }
}
