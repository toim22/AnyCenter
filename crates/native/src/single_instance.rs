//! Single instance over loopback TCP with token authentication (ArtCraft §2.2).
//!
//! ```text
//! SERVER (first instance)                    CLIENT (second instance)
//!   bind 127.0.0.1:PORT                        read .instance-token
//!   write .instance-token (32 random bytes)    connect (2 s read / 1 s write timeouts)
//!   accept:                                    write "anycenter:hello <pid>"
//!     write "anycenter:challenge <nonce>"      read challenge
//!     read proof                               proof = sha256("anycenter:auth:v1:" + token + nonce)
//!     proof ok → write "anycenter:running"     read "anycenter:running"
//!     read command ("anycenter:show", …)       write command; exit
//! ```
//! A listener that cannot prove it is this account's AnyCenter is ignored and we start anyway.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::http::to_hex;

pub const PORT: u16 = 47_819;
const AUTH: &str = "anycenter:auth:v1:";
const HELLO: &str = "anycenter:hello ";
const CHALLENGE: &str = "anycenter:challenge ";
const RUNNING: &str = "anycenter:running";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Show,
    Quit,
    /// Open an app's details page (`anycenter.exe --open <slug>`).
    Open(String),
}

impl Request {
    fn encode(&self) -> String {
        match self {
            Request::Show => "anycenter:show".into(),
            Request::Quit => "anycenter:quit".into(),
            Request::Open(s) => format!("anycenter:open {s}"),
        }
    }
    fn decode(s: &str) -> Option<Request> {
        let s = s.trim();
        match s {
            "anycenter:show" => Some(Request::Show),
            "anycenter:quit" => Some(Request::Quit),
            _ => s.strip_prefix("anycenter:open ").map(|x| Request::Open(x.trim().to_string())),
        }
    }
}

pub enum Acquired {
    /// We are the first instance; serve requests with the handler.
    Primary(Server),
    /// Another AnyCenter answered and received our request.
    Forwarded,
    /// Something else holds the port; run without single-instance protection.
    Unprotected,
}

pub struct Server {
    listener: TcpListener,
    token: String,
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    if getrandom::fill(&mut buf).is_err() {
        // Extremely unlikely; fall back to time + pid entropy.
        let seed = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
        return to_hex(&Sha256::digest(seed.as_bytes()))[..bytes * 2].to_string();
    }
    to_hex(&buf)
}

pub fn proof(token: &str, nonce: &str) -> String {
    let mut h = Sha256::new();
    h.update(AUTH.as_bytes());
    h.update(token.as_bytes());
    h.update(nonce.as_bytes());
    to_hex(&h.finalize())
}

fn read_line(stream: &TcpStream) -> Option<String> {
    let mut r = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    (!line.is_empty()).then(|| line.trim_end().to_string())
}

/// Become the primary instance or hand `request` to the running one.
pub fn acquire(token_path: &Path, request: Request) -> Acquired {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    match TcpListener::bind(addr) {
        Ok(listener) => {
            let token = random_hex(32);
            if let Err(e) = anycenter_catalog::paths::write_atomic(token_path, token.as_bytes()) {
                log::warn!("couldn't write the instance token: {e}");
            }
            Acquired::Primary(Server { listener, token })
        }
        Err(_) => match forward(token_path, &request) {
            Ok(()) => Acquired::Forwarded,
            Err(e) => {
                log::warn!("something on AnyCenter's port didn't prove it is this account's AnyCenter ({e}); starting anyway");
                Acquired::Unprotected
            }
        },
    }
}

fn forward(token_path: &Path, request: &Request) -> Result<(), String> {
    let token = std::fs::read_to_string(token_path).map_err(|e| e.to_string())?;
    let token = token.trim();
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.set_write_timeout(Some(Duration::from_secs(1))).ok();
    writeln!(s, "{HELLO}{}", std::process::id()).map_err(|e| e.to_string())?;
    let ch = read_line(&s).ok_or("no challenge")?;
    let nonce = ch.strip_prefix(CHALLENGE).ok_or("unexpected greeting")?;
    writeln!(s, "{}", proof(token, nonce)).map_err(|e| e.to_string())?;
    let ok = read_line(&s).ok_or("no answer")?;
    if ok != RUNNING {
        return Err("authentication failed".into());
    }
    writeln!(s, "{}", request.encode()).map_err(|e| e.to_string())?;
    let _ = s.shutdown(std::net::Shutdown::Both);
    Ok(())
}

impl Server {
    /// Serve forever on a background thread.
    pub fn spawn(self, handler: impl Fn(Request) + Send + 'static) {
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for conn in self.listener.incoming() {
                    let Ok(s) = conn else { continue };
                    if let Some(req) = self.handshake(&s) {
                        handler(req);
                    }
                }
            })
            .ok();
    }

    fn handshake(&self, s: &TcpStream) -> Option<Request> {
        s.set_read_timeout(Some(Duration::from_secs(2))).ok();
        s.set_write_timeout(Some(Duration::from_secs(1))).ok();
        let hello = read_line(s)?;
        if !hello.starts_with(HELLO) {
            return None;
        }
        let nonce = random_hex(16);
        let mut w = s.try_clone().ok()?;
        writeln!(w, "{CHALLENGE}{nonce}").ok()?;
        let got = read_line(s)?;
        if got != proof(&self.token, &nonce) {
            log::warn!("single instance: a client failed the challenge");
            return None;
        }
        writeln!(w, "{RUNNING}").ok()?;
        Request::decode(&read_line(s)?)
    }
}

pub fn token_path(data_root: &Path) -> PathBuf {
    data_root.join(".instance-token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_is_domain_separated() {
        assert_ne!(proof("a", "b"), proof("a", "c"));
        assert_eq!(proof("t", "n").len(), 64);
        assert_eq!(random_hex(32).len(), 64);
        assert_eq!(Request::decode("anycenter:open anyfont"), Some(Request::Open("anyfont".into())));
    }
}
