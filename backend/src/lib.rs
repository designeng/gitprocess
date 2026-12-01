//! gitprocess backend as a library: used by the standalone binary (`main.rs`)
//! and embedded in the Tauri desktop app (`src-tauri`).

mod agent;
mod config;
mod git;
mod models;
mod repo;
mod review;
mod settings;
mod state;
mod tenant;
mod watch;

pub mod env;

use crate::models::Kind;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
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
    let known = state.workspaces.lock().unwrap().clone();
    for ws in &known {
        state.init_state_dir(ws)?;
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
        .route("/api/pick-directory", post(pick_directory))
        .route("/api/restart", post(restart))
        .with_state(ctx);

    let mut app = Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/workspaces", get(list).post(create))
        .route("/api/workspaces/{id}", get(snapshot).delete(remove))
        .route("/api/repos/{id}", axum::routing::delete(remove_repo))
        .route("/api/repos/{id}/config", get(repo_config).put(save_repo_config))
        .route("/api/workspaces/{id}/chat", post(chat))
        .route("/api/workspaces/{id}/stop", post(stop))
        .route("/api/workspaces/{id}/settings", get(get_settings).put(put_settings))
        .route("/api/workspaces/{id}/checklist/reset", post(reset_checklist))
        .route("/api/workspaces/{id}/report", get(report))
        .route("/api/workspaces/{id}/review/publish", post(publish_review))
        .route("/api/workspaces/{id}/diff", get(diff))
        .route("/api/workspaces/{id}/file", get(file))
        .route("/api/workspaces/{id}/git", get(git_overview))
        .route("/api/workspaces/{id}/git/fetch", post(git_fetch))
        .route("/api/workspaces/{id}/git/stash", post(git_stash))
        .route("/api/workspaces/{id}/git/branch", post(git_branch))
        .route("/api/workspaces/{id}/git/worktree/remove", post(git_worktree_remove))
        .route("/api/workspaces/{id}/git/worktree/prune", post(git_prune))
        .with_state(state)
        .merge(api);
    let dist = app_root.join("frontend/dist");
    // Re-resolved per request, so `npm run build` by the agent shows up on reload.
    app = app.fallback_service(tower_http::services::ServeDir::new(dist));
    Ok(app.layer(middleware::from_fn(csp)).layer(middleware::from_fn(local_only)))
}

/// Defence in depth for the markdown sanitiser: no inline script, no foreign
/// origins. WebSockets are allowed to loopback on any port (Tauri picks one).
const CSP: &str = "default-src 'self'; connect-src 'self' ws://127.0.0.1:* ws://localhost:*; \
img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

async fn csp(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static(CSP));
    res
}

/// Binding to 127.0.0.1 doesn't stop a web page in the user's browser from
/// calling us: cross-site requests carry a foreign Origin, and DNS rebinding
/// carries a foreign Host. Accept only loopback names in both.
async fn local_only(req: Request, next: Next) -> Response {
    if !local_request(req.headers()) {
        tracing::warn!("rejected non-local request to {}", req.uri().path());
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    next.run(req).await
}

fn local_request(h: &HeaderMap) -> bool {
    let host_ok = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(loopback_authority);
    // Same-origin GETs may omit Origin; anything present must be local.
    let origin_ok = match h.get(header::ORIGIN).map(|v| v.to_str()) {
        None => true,
        Some(Ok(o)) => o
            .strip_prefix("http://")
            .or_else(|| o.strip_prefix("https://"))
            .or_else(|| o.strip_prefix("tauri://"))
            .is_some_and(loopback_authority),
        Some(Err(_)) => false,
    };
    host_ok && origin_ok
}

/// `host[:port]` where host is a loopback name.
fn loopback_authority(a: &str) -> bool {
    let (host, rest) = match a.strip_prefix('[') {
        Some(v6) => match v6.split_once(']') {
            Some(parts) => parts,
            None => return false,
        },
        None => a.find(':').map_or((a, ""), |i| a.split_at(i)),
    };
    let port_ok = rest.is_empty()
        || rest.strip_prefix(':').is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    port_ok && matches!(host.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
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
    let hello = state.workspaces_msg();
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

async fn list(State(state): St) -> Json<models::ServerMsg> {
    Json(state.workspaces_msg())
}

#[derive(Deserialize)]
struct CreateReq {
    pr: String,
}
async fn create(State(state): St, Json(req): Json<CreateReq>) -> ApiResult<Value> {
    let input = req.pr.trim();
    // A path opens a local repository; anything else is a PR reference.
    let id = if input.starts_with('/') || input.starts_with("~/") {
        repo::open_repo(&state, input).await?
    } else {
        git::start_review(state, input)?
    };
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

async fn repo_config(State(state): St, Path(id): Path<String>) -> ApiResult<config::RepoConfig> {
    state.get_repo(&id).ok_or_else(|| anyhow::anyhow!("no such repository"))?;
    Ok(Json(config::load(&state, &id)?))
}

async fn save_repo_config(State(state): St, Path(id): Path<String>, Json(cfg): Json<config::RepoConfig>) -> ApiResult<Value> {
    config::save(&state, &id, cfg)?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_repo(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    git::remove_repo(&state, &id).await?;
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

async fn get_settings(State(state): St, Path(id): Path<String>) -> ApiResult<settings::Settings> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    Ok(Json(settings::load(&state.state_dir(&ws))?))
}

async fn put_settings(
    State(state): St,
    Path(id): Path<String>,
    Json(req): Json<settings::Settings>,
) -> ApiResult<settings::Settings> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    settings::save(&state.state_dir(&ws), &req)?;
    Ok(Json(req))
}

async fn reset_checklist(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    let fresh = state.default_checklist(&ws)?;
    std::fs::write(state.state_dir(&ws).join("checklist.json"), serde_json::to_string_pretty(&fresh)?)?;
    Ok(Json(fresh))
}

async fn report(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    let dir = state.state_dir(&ws);
    let diagram = review::read_json(&dir.join("diagram.json"));
    let checklist = review::read_json(&dir.join("checklist.json"));
    Ok(Json(json!({
        "markdown": review::render_report(&ws, &diagram, &checklist),
        "verdict": review::verdict(&checklist),
        "can_publish": ws.kind == Kind::Pr && ws.repo.is_some() && ws.pr.is_some(),
    })))
}

#[derive(Deserialize)]
struct PublishReq {
    body: String,
    event: review::ReviewEvent,
}
async fn publish_review(State(state): St, Path(id): Path<String>, Json(req): Json<PublishReq>) -> ApiResult<Value> {
    let ws = state.get(&id).ok_or_else(|| anyhow::anyhow!("no such workspace"))?;
    review::publish(&ws, &req.body, req.event).await?;
    state.chat(&ws.id, models::ChatEvent::new("system", format!("Published review to GitHub ({})", req.event)));
    Ok(Json(json!({ "ok": true })))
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
        Kind::Repo | Kind::Branch => repo::refresh_base(&state, &ws).await?,
        Kind::App => "HEAD".into(),
    };
    if !ws.path.join(".git").exists() {
        return Ok(Json(json!({ "diff": "" })));
    }
    let out = match &q.path {
        Some(p) => {
            let rel = safe_rel(p)?.to_string_lossy().to_string();
            git::file_diff(&ws.path, &base, &rel).await?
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

async fn git_overview(State(state): St, Path(id): Path<String>) -> ApiResult<repo::Overview> {
    Ok(Json(repo::overview(&state, &id).await?))
}

async fn git_fetch(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    repo::fetch(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct StashReq {
    op: repo::StashOp,
    sha: Option<String>,
    message: Option<String>,
}
async fn git_stash(State(state): St, Path(id): Path<String>, Json(req): Json<StashReq>) -> ApiResult<Value> {
    let out = repo::stash(&state, &id, req.op, req.sha.as_deref(), req.message.as_deref()).await?;
    Ok(Json(json!({ "message": out })))
}

#[derive(Deserialize)]
struct BranchReq {
    branch: String,
}
async fn git_branch(State(state): St, Path(id): Path<String>, Json(req): Json<BranchReq>) -> ApiResult<Value> {
    let new_id = repo::open_branch(&state, &id, &req.branch).await?;
    Ok(Json(json!({ "id": new_id })))
}

#[derive(Deserialize)]
struct RemoveWorktreeReq {
    path: PathBuf,
    #[serde(default)]
    force: bool,
}
async fn git_worktree_remove(State(state): St, Path(id): Path<String>, Json(req): Json<RemoveWorktreeReq>) -> ApiResult<Value> {
    repo::remove_worktree(&state, &id, &req.path, req.force).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn git_prune(State(state): St, Path(id): Path<String>) -> ApiResult<Value> {
    repo::prune(&state, &id).await?;
    Ok(Json(json!({ "ok": true })))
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

/// Ask for a folder with the native macOS dialog. A web page can't learn a full
/// path, and the backend runs on the user's machine. `path` is null on cancel.
async fn pick_directory() -> ApiResult<Value> {
    // `activate` brings the dialog in front of the app or browser window.
    let args = ["-e", "activate", "-e", r#"POSIX path of (choose folder with prompt "Choose a git repository")"#];
    Ok(Json(json!({ "path": picked(git::run("osascript", &args, None).await)? })))
}

/// AppleScript reports a pressed Cancel as error -128.
fn picked(out: anyhow::Result<String>) -> anyhow::Result<Option<String>> {
    match out {
        Ok(path) => Ok(Some(path.trim_end_matches('\n').to_string())),
        Err(e) if e.to_string().contains("(-128)") => Ok(None),
        Err(e) => Err(e),
    }
}

async fn restart(State(ctx): State<Ctx>) -> Json<Value> {
    let hook = ctx.on_restart.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        hook();
    });
    Json(json!({ "restarting": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(host: Option<&str>, origin: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(v) = host {
            h.insert(header::HOST, HeaderValue::from_str(v).unwrap());
        }
        if let Some(v) = origin {
            h.insert(header::ORIGIN, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[tokio::test]
    async fn serves_csp_header() {
        use tower::ServiceExt;
        let app = Router::new().route("/", get(|| async { "ui" })).layer(middleware::from_fn(csp));
        let req = Request::builder().uri("/").header(header::HOST, "127.0.0.1").body(axum::body::Body::empty()).unwrap();
        let res = app.oneshot(req).await.unwrap();
        let v = res.headers().get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
        assert_eq!(v, CSP);
        assert!(v.contains("frame-ancestors 'none'") && v.contains("object-src 'none'"));
    }

    #[test]
    fn picked_directory_or_cancel() {
        assert_eq!(picked(Ok("/Users/a/my repo /\n".into())).unwrap().as_deref(), Some("/Users/a/my repo /"));
        let cancel = anyhow::anyhow!("osascript failed: execution error: User canceled. (-128)");
        assert_eq!(picked(Err(cancel)).unwrap(), None);
        assert!(picked(Err(anyhow::anyhow!("spawning osascript"))).is_err());
    }

    #[test]
    fn accepts_loopback() {
        for host in ["127.0.0.1:7878", "localhost:5317", "localhost", "[::1]:7878", "LOCALHOST:1"] {
            assert!(local_request(&headers(Some(host), None)), "{host}");
        }
        assert!(local_request(&headers(Some("127.0.0.1:7878"), Some("http://127.0.0.1:7878"))));
        assert!(local_request(&headers(Some("localhost:5317"), Some("http://localhost:5317"))));
    }

    #[test]
    fn rejects_foreign_host_or_origin() {
        // DNS rebinding: the browser sends the attacker's name as Host.
        assert!(!local_request(&headers(Some("evil.example:7878"), None)));
        assert!(!local_request(&headers(Some("localhost.evil.example"), None)));
        assert!(!local_request(&headers(Some("127.0.0.1:7878@evil"), None)));
        assert!(!local_request(&headers(Some("[::1]x"), None)));
        assert!(!local_request(&headers(None, None)));
        // Cross-site page: correct Host, foreign Origin.
        assert!(!local_request(&headers(Some("127.0.0.1:7878"), Some("https://evil.example"))));
        assert!(!local_request(&headers(Some("127.0.0.1:7878"), Some("null"))));
        assert!(!local_request(&headers(Some("127.0.0.1:7878"), Some("http://127.0.0.1.evil.example"))));
    }
}
