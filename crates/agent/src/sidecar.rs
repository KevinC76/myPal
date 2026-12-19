//! Bundled ChironDB: when a `chirondb` binary sits next to the agent and `chirondb_url` is local,
//! the agent starts it (data in `home()/chirondb`, log in `home()/chirondb.log`) unless something
//! already answers on that port (Docker, another agent). Without the binary nothing changes.
use mypal_core::config::home;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Arguments for a local `chirondb_url`: HTTP on its port, gRPC on port + 10, wire on port + 11,
/// all on 127.0.0.1. `None` for any other host.
pub fn chirondb_args(url: &str, data_dir: &Path) -> Option<Vec<OsString>> {
    let port = local_port(url)?;
    let at = |p: u16| OsString::from(format!("127.0.0.1:{p}"));
    Some(vec![
        "--listen-http".into(),
        at(port),
        "--listen-grpc".into(),
        at(port.checked_add(10)?),
        "--listen-wire".into(),
        at(port.checked_add(11)?),
        "--data-dir".into(),
        data_dir.into(),
    ])
}

/// Port of a `http://127.0.0.1:P` or `http://localhost:P` URL.
fn local_port(url: &str) -> Option<u16> {
    let authority = url.split("://").nth(1)?.split('/').next()?;
    let (host, port) = authority.rsplit_once(':')?;
    matches!(host, "127.0.0.1" | "localhost").then_some(())?;
    port.parse().ok()
}

fn answers(port: u16, wait: Duration) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), wait).is_ok()
}

/// Whether ChironDB on `port` is ready to serve queries: it listens earlier and answers 503.
fn ready(port: u16) -> bool {
    let wait = Duration::from_millis(300);
    let Ok(mut c) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), wait) else { return false };
    let _ = c.set_read_timeout(Some(wait));
    let mut status = [0; 12]; // "HTTP/1.1 200"
    write!(c, "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").is_ok()
        && c.read_exact(&mut status).is_ok()
        && status.ends_with(b" 200")
}

/// `chirondb[.exe]` next to the running agent, if bundled.
fn binary() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.with_file_name(format!("chirondb{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

/// Set when the agent exits (/api/shutdown, Quit, Ctrl-C) so the health loop starts no ChironDB.
pub static STOPPING: AtomicBool = AtomicBool::new(false);

/// Start the bundled ChironDB for a local `url` unless its port already answers. Returns the
/// child only when this call started it, so only its owner stops it.
pub fn ensure_chirondb(url: &str) -> Option<Child> {
    if STOPPING.load(Ordering::SeqCst) {
        return None;
    }
    let bin = binary()?;
    let args = chirondb_args(url, &home().join("chirondb"))?;
    let port = local_port(url)?;
    if answers(port, Duration::from_millis(300)) {
        return None;
    }
    std::fs::create_dir_all(home()).ok()?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(home().join("chirondb.log")).ok()?;
    let mut cmd = Command::new(bin);
    cmd.args(args).stdin(Stdio::null()).stdout(log.try_clone().ok()?).stderr(log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| eprintln!("myPal agent: cannot start ChironDB: {e}")).ok()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) && !ready(port) {
        if child.try_wait().ok().flatten().is_some() {
            break; // exited early: see chirondb.log; the health loop retries
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Some(child)
}

/// Stop a ChironDB this agent started: SIGTERM (it shuts down cleanly), then kill after 10 s.
pub fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").args(["-TERM", &child.id().to_string()]).status();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::{chirondb_args, ready};
    use std::ffi::OsString;
    use std::io::{Read, Write};
    use std::path::Path;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn args_for_default_url() {
        assert_eq!(
            chirondb_args("http://127.0.0.1:7401", Path::new("/d d")),
            Some(os(&["--listen-http", "127.0.0.1:7401", "--listen-grpc", "127.0.0.1:7411", "--listen-wire", "127.0.0.1:7412", "--data-dir", "/d d"]))
        );
    }

    #[test]
    fn args_follow_port() {
        let a = chirondb_args("http://localhost:7431/", Path::new("/d")).unwrap();
        assert_eq!(&a[..6], &os(&["--listen-http", "127.0.0.1:7431", "--listen-grpc", "127.0.0.1:7441", "--listen-wire", "127.0.0.1:7442"])[..]);
    }

    /// ChironDB listens before its database is open and answers 503 until then.
    #[test]
    fn starting_is_not_ready() {
        for (status, want) in [("503 Service Unavailable", false), ("200 OK", true)] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (mut c, _) = l.accept().unwrap();
                let _ = c.read(&mut [0; 512]);
                let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            });
            assert_eq!(ready(port), want, "{status}");
            server.join().unwrap();
        }
    }

    #[test]
    fn no_args_for_remote() {
        assert_eq!(chirondb_args("http://10.0.0.5:7401", Path::new("/d")), None);
        assert_eq!(chirondb_args("https://db.example.com", Path::new("/d")), None);
    }
}
