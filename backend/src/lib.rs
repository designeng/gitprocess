//! gitprocess backend as a library: used by the standalone binary (`main.rs`)
//! and embedded in the Tauri desktop app (`src-tauri`).

mod agent;
mod git;
mod models;
mod state;
mod watch;

pub mod env;

use crate::models::Kind;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, PathBuf};
use std::sync::Arc;

type St = State<Arc<AppState>>;

/// Exit code that tells scripts/dev.sh to rebuild and relaunch the backend.
const RESTART_CODE: i32 = 75;

struct ApiError(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": format!("{:#}", self.0) }))).into_response()
    }
}
type ApiResult<T> = Result<Json<T>, ApiError>;

/// What the backend does when the UI asks for a restart.
pub type RestartHook = Arc<dyn Fn() + Send + Sync>;

pub struct Config {
    /// Source root: prompts/, config/, frontend/dist, and the self-modifying workspace.
    pub app_root: PathBuf,
    /// Data dir: mirrors, worktrees, chat logs.
    pub home: PathBuf,
    pub desktop: bool,
    /// Default: exit with code 75 so a wrapper script rebuilds and relaunches.
    pub on_restart: Option<RestartHook>,
}

impl Config {
    /// Defaults from GITPROCESS_ROOT / GITPROCESS_HOME, falling back to cwd and ~/.gitprocess.
    pub fn from_env() -> anyhow::Result<Self> {
        let app_root = std::env::var("GITPROCESS_ROOT")
            .map(PathBuf::from)
            .or_else(|_| std::env::current_dir())?;
        let home = std::env::var("GITPROCESS_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| dirs::home_dir().expect("no home dir").join(".gitprocess"));
        Ok(Self { app_root, home, desktop: false, on_restart: None })
    }
}

#[derive(Clone)]
struct Ctx {
    desktop: bool,
    on_restart: RestartHook,
}

/// Build the state and router. Must be called inside a tokio runtime.
pub fn build(cfg: Config) -> anyhow::Result<Router> {
    let app_root = cfg.app_root.canonicalize()?;
    let state = Arc::new(AppState::new(cfg.home, app_root.clone())?);
    if let Some(app) = state.workspaces.lock().unwrap().iter().find(|w| w.kind == Kind::App).cloned() {
        state.init_state_dir(&app)?;
    }
    watch::start(state.clone())?;
    tracing::info!("gitprocess root {}", app_root.display());

    let ctx = Ctx {
        desktop: cfg.desktop,
        on_restart: cfg.on_restart.unwrap_or_else(|| Arc::new(|| std::process::exit(RESTART_CODE))),
    };
    let api = Router::new()
        .route("/api/info", get(info))
        .route("/api/open", post(open_url))
        .route("/api/restart", post(restart))
        .with_state(ctx);

    let mut app = Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/workspaces", get(list).post(create))
        .route("/api/workspaces/{id}", get(snapshot).delete(remove))
        .route("/api/workspaces/{id}/chat", post(chat))
        .route("/api/workspaces/{id}/stop", post(stop))
        .route("/api/workspaces/{id}/checklist/reset", post(reset_checklist))
        .route("/api/workspaces/{id}/diff", get(diff))
        .route("/api/workspaces/{id}/file", get(file))
        .with_state(state)
        .merge(api);
    let dist = app_root.join("frontend/dist");
    // Re-resolved per request, so `npm run build` by the agent shows up on reload.
    app = app.fallback_service(tower_http::services::ServeDir::new(dist));
    Ok(app)
}

/// Serve on an already-bound listener until the process ends.
pub async fn serve(listener: tokio::net::TcpListener, router: Router) -> anyhow::Result<()> {
    tracing::info!("gitprocess backend on http://{}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): St) -> Response {
    ws.on_upgrade(move |socket| pump(socket, state))
}

async fn pump(mut socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.tx.subscribe();
    let hello = models::ServerMsg::Workspaces {
        list: state.workspaces.lock().unwrap().clone(),
        busy: state.busy_ids(),
    };
    if socket.send(Message::Text(serde_json::to_string(&hello).unwrap().into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(m) => {
                    let text = serde_json::to_string(&m).unwrap();
                    if socket.send(Message::Text(text.into())).await.is_err() { return; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(_)) => {}
                _ => return,
            }
        }
    }
}

async fn list(State(state): St) -> Json<Value> {
    Json(json!({ "list": *state.workspaces.lock().unwrap(), "busy": state.busy_ids() }))
}

#[derive(Deserialize)]
struct CreateReq {
    pr: String,
}
async fn create(State(state): St, Json(req): Json<CreateReq>) -> ApiResult<Value> {
    let id = git::start_review(state, &req.pr)?;
    Ok(Json(json!({ "id": id })))
}

async fn snapshot(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    Ok(Json(state.snapshot(&ws)))
}

async fn remove(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    git::remove(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ChatReq {
    text: String,
    context: Option<String>,
}
async fn chat(State(state): St, Path(id): Path<String>, Json(req): Json<ChatReq>) -> ApiResult<Value> {
    agent::send(state, &id, req.text, req.context)?;
    Ok(Json(json!({ "ok": true })))
}

async fn stop(State(state): St, Path(id): Path<String>) -> Json<Value> {
    Json(json!({ "stopped": agent::stop(&state, &id) }))
}

async fn reset_checklist(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    let fresh = state.default_checklist()?;
    std::fs::write(ws.state_dir().join("checklist.json"), serde_json::to_string_pretty(&fresh)?)?;
    Ok(Json(fresh))
}

#[derive(Deserialize)]
struct PathQ {
    path: Option<String>,
}

/// Resolve a repo-relative path without letting it escape the workspace.
fn safe_rel(p: &str) -> anyhow::Result<PathBuf> {
    let pb = PathBuf::from(p.trim_start_matches("./"));
    if pb.components().any(|c| !matches!(c, Component::Normal(_))) {
        anyhow::bail!("bad path: {p}");
    }
    Ok(pb)
}

async fn diff(State(state): St, Path(id): Path<String>, Query(q): Query<PathQ>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    let base = match ws.kind {
        Kind::Pr => ws.base_sha.clone().ok_or_else(|| anyhow::anyhow!("PR not ready yet"))?,
        Kind::App => "HEAD".into(),
    };
    if !ws.path.join(".git").exists() {
        return Ok(Json(json!({ "diff": "" })));
    }
    let out = match &q.path {
        Some(p) => {
            let rel = safe_rel(p)?.to_string_lossy().to_string();
            git::run("git", &["diff", &base, "--", &rel], Some(&ws.path)).await?
        }
        None => git::run("git", &["diff", "--stat", &base], Some(&ws.path)).await?,
    };
    Ok(Json(json!({ "diff": out })))
}

async fn file(State(state): St, Path(id): Path<String>, Query(q): Query<PathQ>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    let rel = safe_rel(q.path.as_deref().unwrap_or(""))?;
    let content = std::fs::read_to_string(ws.path.join(rel))?;
    Ok(Json(json!({ "content": content })))
}

async fn info(State(ctx): State<Ctx>) -> Json<Value> {
    Json(json!({ "desktop": ctx.desktop, "version": env!("CARGO_PKG_VERSION") }))
}

#[derive(Deserialize)]
struct OpenReq {
    url: String,
}
/// Open a link in the default browser (webviews don't follow target=_blank).
async fn open_url(Json(req): Json<OpenReq>) -> ApiResult<Value> {
    if !(req.url.starts_with("https://") || req.url.starts_with("http://")) {
        return Err(anyhow::anyhow!("only http(s) links").into());
    }
    git::run("open", &[&req.url], None).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn restart(State(ctx): State<Ctx>) -> Json<Value> {
    let hook = ctx.on_restart.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        hook();
    });
    Json(json!({ "restarting": true }))
}
