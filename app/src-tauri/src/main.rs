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

/// Shown instead of a blank window when the agent cannot be reached.
const NO_AGENT: &str = "data:text/html,<body style='font:16px -apple-system;padding:40px'><h2>myPal%20cannot%20reach%20its%20background%20agent</h2><p>Start%20it%20with%20<code>make%20run</code>%20from%20the%20repository,%20or%20rebuild%20the%20app%20with%20<code>make%20bundle</code>.%20This%20window%20loads%20myPal%20as%20soon%20as%20the%20agent%20answers.</p></body>";

fn main() {
    ensure_agent();
    let up = agent_up();
    tauri::Builder::default()
        .setup(move |app| {
            if !up {
                // The window points at the agent; show why it is empty, then load it once it answers.
                use tauri::Manager;
                let w = app.get_webview_window("main").expect("main window");
                let _ = w.navigate(NO_AGENT.parse().expect("valid data URL"));
                std::thread::spawn(move || {
                    while !agent_up() {
                        std::thread::sleep(Duration::from_millis(500));
                    }
                    let _ = w.navigate("http://127.0.0.1:7410".parse().expect("valid URL"));
                });
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running myPal");
}
