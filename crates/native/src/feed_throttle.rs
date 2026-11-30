//! `feed-throttle.json`: refuses network refreshes until `not_before`, with exponential
//! backoff on failures and a server-provided reset time on rate limits.

use std::path::Path;

use anycenter_catalog::paths::{read_json, write_json};
use anycenter_catalog::{now, Throttle};

pub fn load(path: &Path) -> Throttle {
    read_json(path)
}

pub fn save(path: &Path, t: &Throttle) {
    if let Err(e) = write_json(path, t) {
        log::warn!("(couldn't save the GitHub backoff: {e})");
    }
}

/// `Some(until)` when automatic refreshes must wait.
pub fn blocked(t: &Throttle) -> Option<u64> {
    (t.not_before > now()).then_some(t.not_before)
}

pub fn on_success(t: &mut Throttle) {
    *t = Throttle::default();
}

pub fn on_failure(t: &mut Throttle) {
    t.failures = t.failures.saturating_add(1);
    t.not_before = now() + Throttle::backoff_secs(t.failures);
}

pub fn on_rate_limited(t: &mut Throttle, reset_at: Option<u64>) {
    t.throttles = t.throttles.saturating_add(1);
    t.not_before = reset_at.unwrap_or_else(|| now() + 15 * 60).max(now() + 60);
}
