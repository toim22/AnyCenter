//! Desktop notifications (toasts). Failures are logged, never fatal.

pub fn toast(summary: &str, body: &str) {
    let summary = summary.to_string();
    let body = body.to_string();
    // Toast delivery can block on COM; keep it off the caller's thread.
    std::thread::spawn(move || {
        let r = notify_rust::Notification::new()
            .appname("AnyCenter")
            .summary(&summary)
            .body(&body)
            .show();
        if let Err(e) = r {
            log::warn!("couldn't show a notification: {e}");
        }
    });
}
