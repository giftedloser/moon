//! One Moon at a time. The first Moon listens on a loopback port and writes
//! the port and two random secrets to `instance` in its folder (readable
//! only by you). A second launch (opening a file from Explorer, say)
//! connects, and the two prove they know the secrets by challenge and
//! response: the first Moon sends a fresh nonce, the new launch answers with
//! an HMAC of it under the client secret, the first Moon answers with one
//! under the server secret, and only then are the files sent. No secret
//! ever crosses the socket, so a process that connects (or grabs a stale
//! port) learns nothing it can reuse. The file is removed when Moon quits
//! and when a connection to it is refused.

use crate::{files, render::serve, settings::config_dir};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

/// Most a handoff may send: enough for 256 long paths.
const BUDGET: u64 = 64 * 1024;
const MAX_PATHS: usize = 256;

/// At most this many handoffs at once.
const MAX_LIVE: usize = 4;
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// HMAC-SHA256 of `msg` under `key`, hex.
fn mac(key: &str, role: &str, msg: &str) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key.as_bytes()).expect("any key length");
    m.update(role.as_bytes());
    m.update(msg.as_bytes());
    m.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn instance_file() -> PathBuf {
    config_dir().join("instance")
}

/// Forget the running instance (on quit).
pub fn release() {
    let _ = std::fs::remove_file(instance_file());
}

/// Try to hand `paths` to a running Moon. True when one took them.
pub fn forward(paths: &[PathBuf]) -> bool {
    let Ok(text) = std::fs::read_to_string(instance_file()) else {
        return false;
    };
    let mut lines = text.lines();
    let (Some(port), Some(server), Some(client)) = (lines.next(), lines.next(), lines.next())
    else {
        release();
        return false;
    };
    let Ok(port) = port.trim().parse::<u16>() else {
        release();
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let s = match TcpStream::connect_timeout(&addr, Duration::from_millis(400)) {
        Ok(s) => s,
        Err(e) => {
            // Refused: nobody is there, the file is stale. A timeout may be
            // a busy Moon, so it's left alone.
            if e.kind() == std::io::ErrorKind::ConnectionRefused {
                release();
            }
            return false;
        }
    };
    let _ = s.set_write_timeout(Some(Duration::from_millis(800)));
    let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
    let Ok(read_half) = s.try_clone() else {
        return false;
    };
    let mut reader = BufReader::new(read_half.take(4096));
    let mut w = s;
    // 1. The running Moon's challenge.
    let mut nonce = String::new();
    if reader.read_line(&mut nonce).is_err() {
        return false;
    }
    let nonce = nonce.trim().to_string();
    if nonce.len() != 32 {
        return false;
    }
    // 2. Our answer, under the client secret.
    if w.write_all(format!("{}\n", mac(client.trim(), "client", &nonce)).as_bytes())
        .is_err()
    {
        return false;
    }
    // 3. Its answer, under the server secret: only the real Moon knows it.
    let mut proof = String::new();
    if reader.read_line(&mut proof).is_err()
        || !serve::same_secret(proof.trim(), &mac(server.trim(), "server", &nonce))
    {
        return false;
    }
    // 4. The files.
    let mut msg = String::new();
    for p in paths.iter().take(MAX_PATHS) {
        let abs = std::path::absolute(p).unwrap_or_else(|_| p.clone());
        msg.push_str(&abs.to_string_lossy());
        msg.push('\n');
    }
    msg.push('\n');
    if w.write_all(msg.as_bytes()).is_err() {
        return false;
    }
    let mut ack = String::new();
    reader.read_line(&mut ack).is_ok() && ack.trim() == "ok"
}

/// Only things a person could have double-clicked: existing documents or
/// folders.
fn acceptable(p: &Path) -> bool {
    p.is_dir() || (p.is_file() && files::supported(p))
}

/// Become the running Moon: returns a receiver of paths other launches
/// hand over.
pub fn listen() -> Option<futures::channel::mpsc::UnboundedReceiver<Vec<PathBuf>>> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let server = serve::token();
    let client = serve::token();
    std::fs::create_dir_all(config_dir()).ok()?;
    files::write_private(
        &instance_file(),
        format!("{port}\n{server}\n{client}\n").as_bytes(),
    )
    .ok()?;
    let (tx, rx) = futures::channel::mpsc::unbounded();
    std::thread::Builder::new()
        .name("moon-instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if LIVE.load(Ordering::Acquire) >= MAX_LIVE {
                    // Busy: drop it rather than pile up threads.
                    continue;
                }
                LIVE.fetch_add(1, Ordering::AcqRel);
                let (tx, server, client) = (tx.clone(), server.clone(), client.clone());
                // Each handoff on its own short-lived thread, so a slow or
                // hostile connection can't hold up the next.
                let _ = std::thread::Builder::new()
                    .name("moon-handoff".into())
                    .spawn(move || {
                        handle(stream, &server, &client, &tx);
                        LIVE.fetch_sub(1, Ordering::AcqRel);
                    });
            }
        })
        .ok()?;
    Some(rx)
}

fn handle(
    stream: TcpStream,
    server: &str,
    client: &str,
    tx: &futures::channel::mpsc::UnboundedSender<Vec<PathBuf>>,
) {
    let deadline = Instant::now() + Duration::from_secs(3);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let Ok(mut w) = stream.try_clone() else {
        return;
    };
    // Challenge first; no secret ever goes out.
    let nonce = serve::token();
    if w.write_all(format!("{nonce}\n").as_bytes()).is_err() {
        return;
    }
    let mut reader = BufReader::new(stream.take(BUDGET));
    let mut answer = String::new();
    if reader.read_line(&mut answer).is_err()
        || !serve::same_secret(answer.trim(), &mac(client, "client", &nonce))
    {
        return;
    }
    if w.write_all(format!("{}\n", mac(server, "server", &nonce)).as_bytes())
        .is_err()
    {
        return;
    }
    let mut paths = Vec::new();
    let mut line = String::new();
    while paths.len() < MAX_PATHS && Instant::now() < deadline {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let t = line.trim_end_matches(['\r', '\n']);
                if t.is_empty() {
                    break;
                }
                let p = PathBuf::from(t);
                if acceptable(&p) {
                    paths.push(p);
                }
            }
        }
    }
    let _ = w.write_all(b"ok\n");
    let _ = tx.unbounded_send(paths);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documents_and_folders_are_accepted() {
        let dir = std::env::temp_dir();
        assert!(acceptable(&dir));
        assert!(!acceptable(&dir.join("definitely-not-here.md")));
        let exe = std::env::current_exe().unwrap();
        assert!(!acceptable(&exe));
    }
}
