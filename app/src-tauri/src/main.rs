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
    let name = format!("mypal-agent{}", std::env::consts::EXE_SUFFIX);
    let Some(agent) = exe.parent().map(|d| d.join(name)).filter(|p| p.exists()) else { return };
    let mut cmd = std::process::Command::new(agent);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: the agent is API only on Windows
    }
    if cmd.spawn().is_ok() {
        let start = Instant::now();
        // The agent binds its API only after the bundled ChironDB answers: up to 20 s on first start.
        while !agent_up() && start.elapsed() < Duration::from_secs(25) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Asks the agent to stop (it stops the ChironDB it started). Raw HTTP: no HTTP crate for one request.
#[cfg(windows)]
fn stop_agent() {
    use std::io::{Read, Write};
    let Ok(token) = std::fs::read_to_string(mypal_core::config::home().join("api-token")) else { return };
    let Ok(mut s) = TcpStream::connect_timeout(&"127.0.0.1:7410".parse().unwrap(), Duration::from_secs(1)) else { return };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7410\r\nx-mypal-token: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        token.trim()
    );
    if s.write_all(req.as_bytes()).is_ok() {
        let _ = s.read_to_end(&mut Vec::new()); // wait for the {"ok":true} answer
    }
}

/// Bring the window back from the tray (or from behind other windows).
#[cfg(windows)]
fn show(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// Windows tray: Open myPal / Quit myPal. On macOS the agent owns the menu bar.
#[cfg(windows)]
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "open", "Open myPal", true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", "Quit myPal", true, None::<&str>)?,
        ],
    )?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("myPal")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app),
            "quit" => {
                stop_agent();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Shown instead of a blank window when the agent cannot be reached.
const NO_AGENT: &str = "data:text/html,<body style='font:16px -apple-system;padding:40px'><h2>myPal%20cannot%20reach%20its%20background%20agent</h2><p>Start%20it%20with%20<code>make%20run</code>%20from%20the%20repository,%20or%20rebuild%20the%20app%20with%20<code>make%20bundle</code>.%20This%20window%20loads%20myPal%20as%20soon%20as%20the%20agent%20answers.</p></body>";

fn main() {
    ensure_agent();
    let up = agent_up();
    let builder = tauri::Builder::default();
    // A second launch on Windows shows the running window and exits (macOS does this itself).
    // Registered first, as the plugin asks.
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show(app)));
    // Closing the window keeps myPal in the tray; Quit myPal in the tray menu ends it.
    #[cfg(windows)]
    let builder = builder.on_window_event(|window, event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = window.hide();
        }
    });
    builder
        .setup(move |app| {
            #[cfg(windows)]
            build_tray(app)?;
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
