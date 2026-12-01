//! Watches each workspace's `.prviz/` directory. The agent edits
//! `diagram.json` / `checklist.json` with its normal file tools; every change
//! is pushed to the browser right away.

use crate::models::ServerMsg;
use crate::state::AppState;
use anyhow::Result;
use notify::{Event, RecursiveMode, Watcher};
use std::path::Path;
use std::sync::Arc;

pub fn start(state: Arc<AppState>) -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<std::path::PathBuf>();
    let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(ev) = res {
            for p in ev.paths {
                let _ = tx.send(p);
            }
        }
    })?;
    *state.watcher.lock().unwrap() = Some(watcher);

    let dirs: Vec<_> = state.workspaces.lock().unwrap().iter().map(|w| w.state_dir()).collect();
    for d in dirs {
        if d.exists() {
            watch_dir(&state, &d)?;
        }
    }

    tokio::spawn(async move {
        while let Some(path) = rx.recv().await {
            // Let the writer finish before reading.
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
            handle(&state, &path);
        }
    });
    Ok(())
}

pub fn watch_dir(state: &AppState, dir: &Path) -> Result<()> {
    if let Some(w) = state.watcher.lock().unwrap().as_mut() {
        w.watch(dir, RecursiveMode::NonRecursive)?;
    }
    Ok(())
}

fn handle(state: &AppState, path: &Path) {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return };
    if name != "diagram.json" && name != "checklist.json" {
        return;
    }
    let Some(ws_path) = path.parent().and_then(|p| p.parent()) else { return };
    let ws_path = ws_path.canonicalize().unwrap_or_else(|_| ws_path.to_path_buf());
    let Some(ws) = state.find_by_path(&ws_path) else { return };
    let Ok(raw) = std::fs::read_to_string(path) else { return };
    {
        let mut seen = state.last_seen.lock().unwrap();
        if seen.get(path) == Some(&raw) {
            return;
        }
        seen.insert(path.to_path_buf(), raw.clone());
    }
    // Half-written or invalid JSON: ignore, the next event carries the good version.
    let Ok(data) = serde_json::from_str(&raw) else { return };
    let msg = if name == "diagram.json" {
        ServerMsg::Diagram { workspace: ws.id, data }
    } else {
        ServerMsg::Checklist { workspace: ws.id, data }
    };
    let _ = state.tx.send(msg);
}
