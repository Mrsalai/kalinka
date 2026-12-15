//! Keeps the screen on and unlocked while the game runs. The core asks for
//! this through SetThreadExecutionState, which Wine does not pass on to the
//! desktop, and playing with a controller does not count as activity there.
use anyhow::{Context, Result};
use std::time::Duration;
use zbus::blocking::{Connection, connection::Builder};

const SERVICE: &str = "org.freedesktop.ScreenSaver";
const PATH: &str = "/org/freedesktop/ScreenSaver";

/// The desktop drops the request when this connection closes, so it ends with
/// the launcher even after a crash.
pub(crate) struct Awake {
    _connection: Connection,
}

pub(crate) fn keep_awake() -> Result<Awake> {
    inhibit(Builder::session()?)
}

fn inhibit(bus: Builder<'_>) -> Result<Awake> {
    // A desktop that does not answer must not hold up the game.
    let connection = bus.method_timeout(Duration::from_secs(2)).build()?;
    connection
        .call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Inhibit",
            &("VODKA", "Game running"),
        )
        .context("Asking the desktop to keep the screen unlocked")?;
    Ok(Awake {
        _connection: connection,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::net::UnixStream, sync::mpsc, thread};

    struct Desktop(mpsc::Sender<(String, String)>);
    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Desktop {
        fn inhibit(&self, application: String, reason: String) -> u32 {
            self.0.send((application, reason)).unwrap();
            7
        }
    }

    #[test]
    fn the_request_lasts_as_long_as_the_guard() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (send, receive) = mpsc::channel();
        let desktop = thread::spawn(move || {
            Builder::async_io_unix_stream(theirs)
                .server(zbus::Guid::generate())
                .unwrap()
                .p2p()
                .serve_at(PATH, Desktop(send))
                .unwrap()
                .build()
                .unwrap()
        });
        let awake = inhibit(Builder::async_io_unix_stream(ours).p2p()).unwrap();
        let desktop = desktop.join().unwrap();
        assert_eq!(
            receive.try_recv().unwrap(),
            ("VODKA".into(), "Game running".into())
        );
        let (closed, wait) = mpsc::channel();
        thread::spawn(move || {
            // Ends when the other side hangs up.
            zbus::blocking::MessageIterator::from(&desktop).for_each(drop);
            let _ = closed.send(());
        });
        assert!(wait.recv_timeout(Duration::from_millis(200)).is_err());
        drop(awake);
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[test]
    #[ignore = "asks the real desktop"]
    fn the_running_desktop_accepts_the_request() {
        let _awake = keep_awake().unwrap();
        thread::sleep(Duration::from_secs(8));
    }
}
