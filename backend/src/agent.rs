//! Runs the `claude` CLI (Claude Code) inside a workspace and streams its
//! output into the chat. Sessions are resumed with `--resume`, so each
//! workspace keeps one continuous conversation across messages and restarts.

use crate::models::{ChatEvent, Kind, Workspace};
use crate::state::AppState;
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

/// PR reviews may read anything but write only their own state dir (that rule
/// is added per workspace).
const PR_TOOLS: &str = "Read,Grep,Glob,\
Bash(git diff:*),Bash(git log:*),Bash(git show:*),Bash(git blame:*),Bash(git status:*),\
Bash(git ls-files:*),Bash(gh pr view:*),Bash(gh pr diff:*),Bash(gh pr checks:*),Bash(ls:*),Bash(wc:*)";

/// The app workspace edits its own source code.
const APP_TOOLS: &str = "Read,Grep,Glob,Edit,Write,\
Bash(cargo check:*),Bash(cargo build:*),Bash(cargo test:*),Bash(cargo add:*),\
Bash(npm install:*),Bash(npm run build:*),Bash(npx tsc:*),\
Bash(git diff:*),Bash(git log:*),Bash(git status:*),Bash(ls:*)";

/// git diff/log/show accept `--output <file>` (also `--output=<file>`), which
/// would turn an allowed read into a write anywhere. Deny rules win over allow
/// rules; git rejects abbreviations like `--out=`, so this covers every form.
const DENIED_TOOLS: &str = "Bash(git *--output*)";

pub fn send(state: Arc<AppState>, id: &str, text: String, context: Option<String>) -> Result<()> {
    let ws = state.get(id).ok_or_else(|| anyhow!("no such workspace"))?;
    let (cancel_tx, cancel_rx) = oneshot::channel();
    {
        let mut running = state.running.lock().unwrap();
        if running.contains_key(id) {
            bail!("agent is still working on this workspace — wait or press Stop");
        }
        running.insert(id.to_string(), cancel_tx);
    }
    state.broadcast_workspaces();
    state.chat(id, ChatEvent::new("user", text.clone()));

    let prompt = match context {
        Some(c) if !c.trim().is_empty() => format!("{text}\n\n[UI context: {c}]"),
        _ => text,
    };
    let id = id.to_string();
    tokio::spawn(async move {
        let mut cancel_rx = cancel_rx;
        // At most `max_agents` claude processes at once, across all repositories.
        let permit = match state.agents.clone().try_acquire_owned() {
            Ok(p) => Some(p),
            Err(_) => {
                state.queued.lock().unwrap().insert(id.clone());
                state.broadcast_workspaces();
                state.chat(
                    &id,
                    ChatEvent::new("system", format!("Queued: the limit of {} agents at once is reached; this starts when one finishes.", state.max_agents)),
                );
                let p = tokio::select! {
                    p = state.agents.clone().acquire_owned() => p.ok(),
                    _ = &mut cancel_rx => None,
                };
                state.queued.lock().unwrap().remove(&id);
                state.broadcast_workspaces();
                if p.is_none() {
                    state.chat(&id, ChatEvent::new("system", "Stopped."));
                }
                p
            }
        };
        // The permit is held while the agent runs.
        if let Some(_permit) = permit
            && let Err(e) = run(&state, &ws, prompt, cancel_rx).await
        {
            state.chat(&id, ChatEvent::new("error", format!("{e:#}")));
        }
        state.running.lock().unwrap().remove(&id);
        state.broadcast_workspaces();
    });
    Ok(())
}

pub fn stop(state: &AppState, id: &str) -> bool {
    match state.running.lock().unwrap().remove(id) {
        Some(tx) => tx.send(()).is_ok(),
        None => false,
    }
}

pub(crate) fn system_prompt(state: &AppState, ws: &Workspace) -> Result<String> {
    let read = |name: &str| {
        std::fs::read_to_string(state.app_root.join("prompts").join(name)).unwrap_or_default()
    };
    let specific = match ws.kind {
        Kind::Pr => read("review.md"),
        Kind::Repo | Kind::Branch => read("branch.md"),
        Kind::App => read("app.md"),
    };
    let checklist = crate::config::checklist(state, &ws.repo_id)?;
    let mut text = fill(state, ws, &format!("{}\n\n{}", read("common.md"), specific), &checklist);
    // The user's own text goes in after the placeholders are filled, as is.
    let extra = crate::config::prompt(state, &ws.repo_id);
    if !extra.trim().is_empty() {
        text.push_str("\n\n## Instructions for this repository\n\n");
        text.push_str(extra.trim());
    }
    Ok(text)
}

fn fill(state: &AppState, ws: &Workspace, text: &str, checklist: &str) -> String {
    text
        .replace("{{TITLE}}", &ws.title)
        .replace("{{REPO}}", ws.repo.as_deref().unwrap_or(""))
        .replace("{{PR}}", &ws.pr.map(|n| n.to_string()).unwrap_or_default())
        .replace("{{URL}}", ws.url.as_deref().unwrap_or(""))
        .replace("{{BASE_REF}}", ws.base_ref.as_deref().unwrap_or(""))
        .replace("{{BASE_SHA}}", ws.base_sha.as_deref().unwrap_or(""))
        .replace("{{STATE_DIR}}", &state.state_dir(ws).to_string_lossy())
        .replace("{{APP_ROOT}}", &state.app_root.to_string_lossy())
        .replace("{{CHECKLIST_CONFIG}}", checklist)
}

async fn run(
    state: &Arc<AppState>,
    ws: &Workspace,
    prompt: String,
    mut cancel: oneshot::Receiver<()>,
) -> Result<()> {
    let bin = std::env::var("GITPROCESS_CLAUDE").unwrap_or_else(|_| "claude".into());
    let ws = &match ws.kind {
        Kind::Repo | Kind::Branch => {
            crate::repo::refresh_base(state, ws).await?;
            state.get(&ws.id).ok_or_else(|| anyhow!("no such workspace"))?
        }
        _ => ws.clone(),
    };
    // The state dir is outside the working directory: grant access to it. In
    // permission rules `//` starts an absolute path, and Edit covers Write.
    let state_dir = state.state_dir(ws);
    let state_rule = format!("Edit(/{}/**)", state_dir.display());
    let repo_cfg = crate::config::settings(state, &ws.repo_id);
    let extra: String = repo_cfg.allowed_tools.iter().map(|t| format!(",{t}")).collect();
    let pr_tools = format!("{PR_TOOLS},{state_rule}{extra}");
    let app_tools = format!("{APP_TOOLS},{state_rule}{extra}");
    let system = system_prompt(state, ws)?;
    let mut cmd = Command::new(bin);
    cmd.current_dir(&ws.path)
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .args(["--append-system-prompt", &system]);
    match ws.kind {
        // Untrusted code: ignore user/project settings (a PR could ship its own
        // .claude/settings.json or .mcp.json) and deny everything not allow-listed.
        // Branches may hold other people's code, so they get the same limits.
        Kind::Pr | Kind::Repo | Kind::Branch => cmd.args([
            "--setting-sources", "",
            "--strict-mcp-config",
            "--permission-mode", "dontAsk",
            "--allowedTools", &pr_tools,
        ]),
        Kind::App => cmd.args(["--permission-mode", "acceptEdits", "--allowedTools", &app_tools]),
    };
    cmd.args(["--disallowedTools", DENIED_TOOLS]);
    cmd.arg("--add-dir").arg(&state_dir);
    if let Some(sid) = &ws.session_id {
        cmd.args(["--resume", sid]);
    }
    let chosen = crate::settings::load(&state_dir).unwrap_or_else(|e| {
        tracing::warn!("ignoring workspace settings: {e:#}");
        Default::default()
    });
    // The workspace's choice, then its repository's, then GITPROCESS_MODEL.
    let fallback = repo_cfg.model.or_else(|| std::env::var("GITPROCESS_MODEL").ok());
    if let Some(m) = crate::settings::resolve_model(&chosen, fallback) {
        cmd.args(["--model", &m]);
    }
    cmd.env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| anyhow!("can't start claude CLI: {e}"))?;
    // The prompt goes through stdin: variadic flags like --allowedTools would swallow a positional arg.
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(prompt.as_bytes()).await?;
    drop(stdin);

    let mut stderr = child.stderr.take().unwrap();
    let stderr_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s).await;
        s
    });
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    loop {
        tokio::select! {
            _ = &mut cancel => {
                let _ = child.kill().await;
                state.chat(&ws.id, ChatEvent::new("system", "Stopped."));
                return Ok(());
            }
            line = lines.next_line() => match line? {
                Some(l) => handle_line(state, &ws.id, &l),
                None => break,
            }
        }
    }
    let status = child.wait().await?;
    let err = stderr_task.await.unwrap_or_default();
    if !status.success() {
        if err.contains("No conversation found") {
            state.update(&ws.id, |w| w.session_id = None);
            bail!("previous session not found; it was reset — send the message again");
        }
        bail!("claude exited with {status}: {}", err.trim());
    }
    Ok(())
}

fn handle_line(state: &AppState, id: &str, line: &str) {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    if let Some(sid) = v["session_id"].as_str() {
        let sid = sid.to_string();
        state.update(id, |w| {
            if w.session_id.as_deref() != Some(&sid) {
                w.session_id = Some(sid)
            }
        });
    }
    match v["type"].as_str() {
        Some("assistant") => {
            for block in v["message"]["content"].as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") => {
                        let t = block["text"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            state.chat(id, ChatEvent::new("assistant", t));
                        }
                    }
                    Some("tool_use") => {
                        let name = block["name"].as_str().unwrap_or("tool").to_string();
                        let mut ev = ChatEvent::new("tool", summarize_tool(&block["input"]));
                        ev.tool = Some(name);
                        state.chat(id, ev);
                    }
                    _ => {}
                }
            }
        }
        Some("result") => {
            if v["is_error"].as_bool() == Some(true) {
                let msg = v["result"].as_str().unwrap_or("agent error").to_string();
                state.chat(id, ChatEvent::new("error", msg));
            } else {
                let cost = v["total_cost_usd"].as_f64().unwrap_or(0.0);
                let secs = v["duration_ms"].as_f64().unwrap_or(0.0) / 1000.0;
                state.chat(id, ChatEvent::new("system", format!("Done · {secs:.0}s · ${cost:.3}")));
            }
        }
        _ => {}
    }
}

fn summarize_tool(input: &Value) -> String {
    for key in ["file_path", "command", "pattern", "path", "url", "description"] {
        if let Some(s) = input[key].as_str() {
            let s: String = s.chars().take(160).collect();
            return s;
        }
    }
    let s = input.to_string();
    s.chars().take(160).collect()
}
