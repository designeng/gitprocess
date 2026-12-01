use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// What a workspace is about: a pull request under review, or this very app
/// (the self-modifying workspace).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    App,
    /// A local repository, in the user's own checkout.
    Repo,
    /// One branch of a repository, in a worktree owned by gitprocess.
    Branch,
}

/// A tenant: one repository, with every workspace opened on it (its checkout,
/// branch worktrees, pull requests). Workspaces of one GitHub repository share
/// it even when they live in different clones (the user's checkout, the PR mirror).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Repo {
    /// Safe as a file name and in URLs.
    pub id: String,
    pub title: String,
    /// `owner/repo` on GitHub, `host/path` elsewhere; none for a repository
    /// without an `origin` (it is then identified by its git dir).
    #[serde(default)]
    pub remote: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Workspace {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// The `Repo` this workspace belongs to. Empty only in registries saved by
    /// older versions, until they are migrated at startup.
    #[serde(default)]
    pub repo_id: String,
    /// Directory the agent works in (a git worktree for PRs, the app root for `app`).
    pub path: PathBuf,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub pr: Option<u64>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub base_sha: Option<String>,
    /// Claude Code session id, used with `--resume` so the conversation continues.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Primary checkout of a `Branch` workspace's repository.
    #[serde(default)]
    pub repo_path: Option<PathBuf>,
    /// Full ref a `Branch` workspace follows (refs/heads/x, refs/remotes/origin/x).
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub created_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatEvent {
    /// user | assistant | tool | system | error
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    pub ts: u64,
}

impl ChatEvent {
    pub fn new(role: &str, text: impl Into<String>) -> Self {
        Self { role: role.into(), text: text.into(), tool: None, ts: now_ms() }
    }
}

/// Messages pushed to every connected browser over the websocket.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    /// `queued`: a subset of `busy` whose agent waits for a free slot.
    Workspaces { list: Vec<Workspace>, repos: Vec<Repo>, busy: Vec<String>, queued: Vec<String> },
    Diagram { workspace: String, data: Value },
    Checklist { workspace: String, data: Value },
    Chat { workspace: String, event: ChatEvent },
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
