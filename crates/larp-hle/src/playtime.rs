use std::{
    io::Write,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn active() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    let mut pid = 0;
    // SAFETY: the foreground window may disappear; pid remains zero on failure.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid == std::process::id()
        && crate::vehicle::in_world()
        && crate::mouselook::pad_gameplay()
        && !crate::modules::gameinput::mnk::menu_open()
        && !crate::vehicle::is_cinematic_camera_active()
}

/// Sample only for a launcher that requested telemetry. No input events are saved.
pub fn observe<T>(run: impl FnOnce() -> T) -> T {
    if std::env::var_os("LARP_PLAYTIME_TELEMETRY").as_deref() != Some("1".as_ref()) {
        return run();
    }
    thread::scope(|scope| {
        let (stop, done) = mpsc::channel::<()>();
        scope.spawn(move || {
            let mut last = Instant::now();
            let mut was_active = active();
            let mut elapsed = Duration::ZERO;
            loop {
                let done = !matches!(
                    done.recv_timeout(Duration::from_millis(500)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                );
                if done {
                    break;
                }
                let now = Instant::now();
                let is_active = active();
                let tick = now.duration_since(last);
                if was_active && is_active && tick <= Duration::from_secs(1) {
                    elapsed += tick;
                }
                last = now;
                was_active = is_active;
                if writeln!(
                    std::io::stdout().lock(),
                    "VODKA_PLAYTIME_MS {}",
                    elapsed.as_millis()
                )
                .is_err()
                {
                    break;
                }
            }
        });
        let result = run();
        drop(stop);
        result
    })
}
