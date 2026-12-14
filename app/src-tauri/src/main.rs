// myPal desktop window. The UI is served by the background agent on 127.0.0.1:7410; this shell
// only opens it, starting the agent first if it is not running (it sits next to this binary).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::TcpStream;
use std::time::{Duration, Instant};

fn agent_up() -> bool {
    TcpStream::connect_timeout(&"127.0.0.1:7410".parse().unwrap(), Duration::from_millis(200)).is_ok()
}

fn ensure_agent() {
    if agent_up() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(agent) = exe.parent().map(|d| d.join("mypal-agent")).filter(|p| p.exists()) else { return };
    if std::process::Command::new(agent).spawn().is_ok() {
        let start = Instant::now();
        while !agent_up() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn main() {
    ensure_agent();
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running myPal");
}
