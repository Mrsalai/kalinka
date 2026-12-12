//! Discord's local RPC: the Discord app listens on the named pipes
//! `\\.\pipe\discord-ipc-0` to `-9`. Each message is a frame of an opcode
//! (u32, little-endian), the payload's length (u32) and the JSON payload.
//! Opcodes: 0 handshake, 1 frame (a command or its reply), 2 close, 3 ping,
//! 4 pong. The client sends the handshake, Discord answers with the
//! `READY` event, then each command gets a reply with the same nonce.
//! Reads poll the pipe (`PeekNamedPipe`), so a Discord that does not
//! answer never blocks the layer's thread for long.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use super::payload;

pub const OP_HANDSHAKE: u32 = 0;
pub const OP_FRAME: u32 = 1;
pub const OP_CLOSE: u32 = 2;
pub const OP_PING: u32 = 3;
pub const OP_PONG: u32 = 4;

/// The largest payload taken from Discord; a frame header saying more is
/// a broken stream.
const MOST: u32 = 64 * 1024;

/// A frame's bytes.
pub fn encode(op: u32, payload: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload.as_bytes());
    out
}

/// A frame header's opcode and payload length.
pub fn header(bytes: [u8; 8]) -> (u32, u32) {
    (
        u32::from_le_bytes(bytes[..4].try_into().unwrap()),
        u32::from_le_bytes(bytes[4..].try_into().unwrap()),
    )
}

fn broken(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, what.into())
}

/// A connection to the Discord app.
pub struct Conn {
    pipe: File,
    /// Which of the ten pipes.
    pub index: u32,
    nonce: u64,
}

impl Conn {
    /// Connects to the first Discord pipe that answers the handshake for
    /// `client_id`.
    pub fn connect(client_id: &str) -> io::Result<Conn> {
        let mut last = io::Error::new(io::ErrorKind::NotFound, "Discord is not running (no discord-ipc pipe)");
        for index in 0..10 {
            let path = format!(r"\\.\pipe\discord-ipc-{index}");
            let pipe = match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(p) => p,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let mut conn = Conn { pipe, index, nonce: 0 };
            match conn.handshake(client_id) {
                Ok(()) => return Ok(conn),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn handshake(&mut self, client_id: &str) -> io::Result<()> {
        self.send(OP_HANDSHAKE, &payload::handshake(client_id))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (op, text) = self.recv_until(deadline)?;
            if op != OP_FRAME {
                continue;
            }
            match payload::string_field(&text, "evt") {
                Some("READY") => return Ok(()),

                Some("ERROR") => {
                    return Err(broken(format!(
                        "Discord refused the handshake: {}",
                        payload::string_field(&text, "message").unwrap_or(&text)
                    )));
                }
                _ => {}
            }
        }
    }

    fn send(&mut self, op: u32, json: &str) -> io::Result<()> {
        self.pipe.write_all(&encode(op, json))?;
        self.pipe.flush()
    }

    /// Bytes waiting in the pipe; an error once Discord has closed it.
    fn waiting(&self) -> io::Result<u32> {
        let mut avail = 0u32;
        // SAFETY: the pipe's own handle; only the count is asked for.
        let ok = unsafe {
            windows_sys::Win32::System::Pipes::PeekNamedPipe(
                self.pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(avail) }
    }

    /// The next whole frame, answering pings; waits until `deadline`.
    fn recv_until(&mut self, deadline: Instant) -> io::Result<(u32, String)> {
        loop {
            if self.waiting()? >= 8 {
                let mut h = [0u8; 8];
                self.pipe.read_exact(&mut h)?;
                let (op, len) = header(h);
                if len > MOST {
                    return Err(broken(format!("a frame of {len} bytes from Discord")));
                }
                // The rest of a frame follows its header at once.
                let mut body = vec![0u8; len as usize];
                self.pipe.read_exact(&mut body)?;
                let text = String::from_utf8_lossy(&body).into_owned();
                match op {
                    OP_PING => self.send(OP_PONG, &text)?,
                    OP_CLOSE => {
                        return Err(broken(format!(
                            "Discord closed the connection: {}",
                            payload::string_field(&text, "message").unwrap_or(&text)
                        )));
                    }
                    _ => return Ok((op, text)),
                }
                continue;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Discord did not answer"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Reads what Discord sent meanwhile (pings, events); an error once the
    /// pipe is closed. Never waits.
    pub fn poll(&mut self) -> io::Result<()> {
        while self.waiting()? >= 8 {
            self.recv_until(Instant::now())?;
        }
        Ok(())
    }

    /// Sets the presence to `activity` (an activity object's JSON), or
    /// clears it, and waits for Discord's reply.
    pub fn set_activity(&mut self, activity: Option<&str>) -> io::Result<()> {
        self.nonce += 1;
        let nonce = self.nonce;
        self.send(OP_FRAME, &payload::set_activity(std::process::id(), activity, nonce))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let want = nonce.to_string();
        loop {
            let (_, text) = self.recv_until(deadline)?;
            if payload::string_field(&text, "nonce") != Some(want.as_str()) {
                continue;
            }
            if payload::string_field(&text, "evt") == Some("ERROR") {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Discord refused the presence: {}",
                        payload::string_field(&text, "message").unwrap_or(&text)
                    ),
                ));
            }
            return Ok(());
        }
    }

    /// Says goodbye; Discord clears the presence of a closed connection.
    pub fn close(mut self) {
        let _ = self.send(OP_CLOSE, "{}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_opcode_length_payload_little_endian() {
        let f = encode(OP_FRAME, "{}");
        assert_eq!(f, [1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
        assert_eq!(header(f[..8].try_into().unwrap()), (OP_FRAME, 2));
        let h = encode(OP_HANDSHAKE, &"x".repeat(300));
        assert_eq!(header(h[..8].try_into().unwrap()), (OP_HANDSHAKE, 300));
    }

    /// Against the Discord app running on this machine: `cargo test -p
    /// larp-hle discord_live -- --ignored --nocapture`. Shows a presence for
    /// 20 seconds, then clears it.
    #[test]
    #[ignore]
    fn discord_live() {
        let mut conn = Conn::connect(super::super::CLIENT_ID).expect("Discord's pipe");
        println!("connected to pipe {}", conn.index);
        let config = payload::Config::default();
        let info = payload::Info {
            district: Some("Test district".into()),
            character: Some("Test character".into()),
            ..payload::Info::default()
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let a = payload::activity(&config, &info, now).unwrap();
        conn.set_activity(Some(&a)).expect("the presence set");
        println!("presence set: {a}");
        for _ in 0..20 {
            std::thread::sleep(Duration::from_secs(1));
            conn.poll().expect("still connected");
        }
        conn.set_activity(None).expect("the presence cleared");
        conn.close();
    }
}
