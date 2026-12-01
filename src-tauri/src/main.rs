//! gitprocess desktop: the Rust backend runs inside this process on a loopback
//! port; the window shows the UI served by it (release) or by Vite with HMR (dev).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gitprocess::{Config, RestartHook};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// `tauri dev` serves the UI from Vite, which proxies /api and /ws to this port.
const DEV_PORT: u16 = 7878;
/// Exit code that scripts/desktop-dev.sh turns into "rebuild and relaunch".
const RESTART_CODE: i32 = 75;

fn main() {
    gitprocess::env::fix_path(); // Finder-launched apps get a bare PATH; before any threads.
    tracing_subscriber::fmt().with_env_filter("info").init();

    tauri::Builder::default()
        .setup(|app| {
            let app_root = source_root(app)?;
            let home = std::env::var("GITPROCESS_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| dirs::home_dir().expect("no home dir").join(".gitprocess"));

            let handle = app.handle().clone();
            let on_restart: RestartHook = if cfg!(debug_assertions) {
                // Dev: let the wrapper script rebuild (backend code may have been self-modified).
                Arc::new(|| std::process::exit(RESTART_CODE))
            } else {
                Arc::new(move || handle.restart())
            };
            let cfg = Config { app_root, home, desktop: true, on_restart: Some(on_restart) };

            let port = tauri::async_runtime::block_on(async move {
                let router = gitprocess::build(cfg)?;
                let port = if cfg!(debug_assertions) { DEV_PORT } else { 0 };
                let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
                let port = listener.local_addr()?.port();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = gitprocess::serve(listener, router).await {
                        eprintln!("backend stopped: {e:#}");
                    }
                });
                anyhow::Ok(port)
            })?;

            let url = if cfg!(debug_assertions) {
                WebviewUrl::App("index.html".into()) // → build.devUrl (Vite)
            } else {
                WebviewUrl::External(format!("http://127.0.0.1:{port}").parse()?)
            };
            WebviewWindowBuilder::new(app, "main", url)
                .title("gitprocess")
                .inner_size(1500.0, 950.0)
                .min_inner_size(1100.0, 680.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running gitprocess");
}

/// Where prompts/, config/ and the app's own source live.
/// A personal build normally runs on the machine it was built on, so prefer the
/// source checkout (self-modification edits real files); fall back to bundled resources.
fn source_root(app: &tauri::App) -> anyhow::Result<PathBuf> {
    if let Ok(root) = std::env::var("GITPROCESS_ROOT") {
        return Ok(PathBuf::from(root));
    }
    let checkout = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    if checkout.join("prompts").is_dir() && checkout.join("config").is_dir() {
        return Ok(checkout);
    }
    Ok(app.path().resource_dir()?)
}
