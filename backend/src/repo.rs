//! Git operations on a workspace's repository: branches, fetch, worktrees, stash.
//! A branch is "switched to" by opening it in its own worktree, so the user's
//! checkout is never touched.

use crate::git::run;
use crate::models::{Kind, Workspace, now_ms};
use crate::state::AppState;
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Newest branches shown; ahead/behind costs one git call per branch.
const MAX_BRANCHES: usize = 200;

#[derive(Serialize)]
pub struct Branch {
    /// Full ref name: refs/heads/x or refs/remotes/origin/x.
    pub full: String,
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub sha: String,
    /// Last commit, unix seconds.
    pub date: u64,
    pub subject: String,
    pub upstream: Option<String>,
    /// git's own wording: "ahead 1, behind 2", "gone", or empty when in sync.
    pub track: String,
    /// Commits compared with the base branch.
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
}

#[derive(Serialize)]
pub struct Worktree {
    pub path: PathBuf,
    pub head: String,
    pub branch: Option<String>,
    /// The repository's primary checkout; git can't remove it.
    pub main: bool,
    pub prunable: bool,
    /// gitprocess workspace living in this directory.
    pub workspace: Option<String>,
}

#[derive(Serialize)]
pub struct Stash {
    pub name: String,
    pub sha: String,
    pub date: u64,
    pub message: String,
}

#[derive(Serialize)]
pub struct Overview {
    pub base: Option<String>,
    /// Uncommitted files in this workspace's directory.
    pub dirty: usize,
    pub branches: Vec<Branch>,
    pub worktrees: Vec<Worktree>,
    pub stashes: Vec<Stash>,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum StashOp {
    Push,
    Apply,
    Pop,
    Drop,
}

async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    run("git", args, Some(dir)).await
}

/// The git dir shared by a repository and all its worktrees.
pub async fn common_dir(dir: &Path) -> Result<PathBuf> {
    let out = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).await?;
    Ok(PathBuf::from(out.trim()).canonicalize()?)
}

/// Hold the lock of the repository `dir` belongs to while changing its refs,
/// worktrees or stash: two workspaces of one repository may act at once.
pub async fn lock_repo(state: &AppState, dir: &Path) -> Result<tokio::sync::OwnedMutexGuard<()>> {
    Ok(state.repo_lock(&common_dir(dir).await?).lock_owned().await)
}

fn workspace(state: &AppState, id: &str) -> Result<Workspace> {
    let ws = state.get(id).ok_or_else(|| anyhow!("no such workspace"))?;
    if !ws.path.join(".git").exists() {
        bail!("workspace is not ready yet");
    }
    Ok(ws)
}

/// The branch others are compared against: origin's default, else main/master.
pub async fn default_base(dir: &Path) -> Option<String> {
    if let Ok(r) = git(dir, &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"]).await {
        return Some(r.trim().to_string());
    }
    for r in ["refs/remotes/origin/main", "refs/remotes/origin/master", "refs/heads/main", "refs/heads/master"] {
        if git(dir, &["show-ref", "--verify", "--quiet", r]).await.is_ok() {
            return Some(r.to_string());
        }
    }
    None
}

fn short_ref(full: &str) -> &str {
    full.strip_prefix("refs/heads/").or_else(|| full.strip_prefix("refs/remotes/")).unwrap_or(full)
}

pub async fn overview(state: &AppState, id: &str) -> Result<Overview> {
    let ws = workspace(state, id)?;
    let dir = &ws.path;
    let base = default_base(dir).await;
    let dirty = git(dir, &["status", "--porcelain"]).await?.lines().count();
    Ok(Overview {
        branches: branches(dir, base.as_deref()).await?,
        worktrees: worktrees(state, dir).await?,
        stashes: stashes(dir).await?,
        base: base.as_deref().map(|b| short_ref(b).to_string()),
        dirty,
    })
}

async fn branches(dir: &Path, base: Option<&str>) -> Result<Vec<Branch>> {
    let format = "--format=%(refname)%00%(symref)%00%(HEAD)%00%(objectname:short)%00%(committerdate:unix)\
%00%(upstream:short)%00%(upstream:track,nobracket)%00%(contents:subject)";
    let count = format!("--count={MAX_BRANCHES}");
    let out = git(dir, &["for-each-ref", "--sort=-committerdate", &count, format, "refs/heads", "refs/remotes"]).await?;
    let mut list = Vec::new();
    for line in out.lines() {
        let f: Vec<&str> = line.split('\0').collect();
        // Symbolic refs (origin/HEAD) only repeat another branch.
        if f.len() < 8 || !f[1].is_empty() {
            continue;
        }
        let (mut ahead, mut behind) = (None, None);
        if let Some(b) = base {
            let range = format!("{b}...{}", f[0]);
            if let Ok(c) = git(dir, &["rev-list", "--left-right", "--count", &range]).await {
                let mut it = c.split_whitespace().map(|n| n.parse().ok());
                behind = it.next().flatten();
                ahead = it.next().flatten();
            }
        }
        list.push(Branch {
            full: f[0].into(),
            name: short_ref(f[0]).into(),
            remote: f[0].starts_with("refs/remotes/"),
            current: f[2] == "*",
            sha: f[3].into(),
            date: f[4].parse().unwrap_or(0),
            upstream: Some(f[5].to_string()).filter(|s| !s.is_empty()),
            track: f[6].into(),
            subject: f[7].into(),
            ahead,
            behind,
        });
    }
    Ok(list)
}

async fn worktrees(state: &AppState, dir: &Path) -> Result<Vec<Worktree>> {
    let out = git(dir, &["worktree", "list", "--porcelain"]).await?;
    let mut list: Vec<Worktree> = Vec::new();
    for line in out.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            let path = PathBuf::from(p);
            list.push(Worktree {
                workspace: state.find_by_path(&path).map(|w| w.id),
                main: list.is_empty(),
                path,
                head: String::new(),
                branch: None,
                prunable: false,
            });
        } else if let Some(w) = list.last_mut() {
            if let Some(h) = line.strip_prefix("HEAD ") {
                w.head = h.chars().take(9).collect();
            } else if let Some(b) = line.strip_prefix("branch ") {
                w.branch = Some(short_ref(b).into());
            } else if line.starts_with("prunable") {
                w.prunable = true;
            }
        }
    }
    Ok(list)
}

async fn stashes(dir: &Path) -> Result<Vec<Stash>> {
    let out = git(dir, &["stash", "list", "--format=%gd%x00%H%x00%ct%x00%gs"]).await?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\0').collect();
            (f.len() == 4).then(|| Stash {
                name: f[0].into(),
                sha: f[1].into(),
                date: f[2].parse().unwrap_or(0),
                message: f[3].into(),
            })
        })
        .collect())
}

pub async fn fetch(state: &AppState, id: &str) -> Result<()> {
    let ws = workspace(state, id)?;
    let _lock = lock_repo(state, &ws.path).await?;
    git(&ws.path, &["fetch", "--all", "--prune"]).await?;
    Ok(())
}

/// `sha` identifies the entry: `stash@{n}` shifts whenever the list changes.
pub async fn stash(state: &AppState, id: &str, op: StashOp, sha: Option<&str>, message: Option<&str>) -> Result<String> {
    let ws = workspace(state, id)?;
    if state.running.lock().unwrap().contains_key(id) {
        bail!("agent is working on this workspace — wait or press Stop");
    }
    // refs/stash is shared by all worktrees of the repository.
    let _lock = lock_repo(state, &ws.path).await?;
    if op == StashOp::Push {
        let mut args = vec!["stash", "push", "--include-untracked"];
        if let Some(m) = message.map(str::trim).filter(|m| !m.is_empty()) {
            args.extend(["--message", m]);
        }
        return Ok(git(&ws.path, &args).await?.trim().to_string());
    }
    let entry = stashes(&ws.path)
        .await?
        .into_iter()
        .find(|s| Some(s.sha.as_str()) == sha)
        .ok_or_else(|| anyhow!("stash entry is gone — refresh the list"))?;
    let verb = match op {
        StashOp::Apply => "apply",
        StashOp::Pop => "pop",
        _ => "drop",
    };
    git(&ws.path, &["stash", verb, &entry.name]).await?;
    Ok(format!("{verb}: {}", entry.message))
}

/// Recompute the merge-base: a local branch or checkout moves over time.
pub async fn refresh_base(state: &AppState, ws: &Workspace) -> Result<String> {
    let base = default_base(&ws.path).await;
    let sha = match &base {
        Some(b) => git(&ws.path, &["merge-base", b, "HEAD"]).await.ok(),
        None => None,
    };
    let sha = sha.map(|s| s.trim().to_string()).unwrap_or_else(|| "HEAD".into());
    state.update(&ws.id, |w| {
        w.base_ref = base.as_deref().map(|b| short_ref(b).to_string());
        w.base_sha = Some(sha.clone());
    });
    Ok(sha)
}

fn dir_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into())
}

pub(crate) fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(60).collect()
}

/// Short id suffix. FNV-1a, not `DefaultHasher`: ids are persisted, and std
/// doesn't promise its hash stays the same across Rust releases.
pub(crate) fn hashed(parts: &[&[u8]]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in part.iter().chain(&[0u8]) {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    format!("{:08x}", h as u32)
}

fn path_bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_encoded_bytes()
}

fn blank(id: String, kind: Kind, title: String, path: PathBuf, repo_id: String) -> Workspace {
    Workspace {
        id,
        kind,
        title,
        repo_id,
        path,
        repo: None,
        pr: None,
        url: None,
        base_ref: None,
        base_sha: None,
        session_id: None,
        repo_path: None,
        branch: None,
        created_at: now_ms(),
    }
}

async fn register(state: &AppState, ws: Workspace) -> Result<String> {
    let id = ws.id.clone();
    state.init_state_dir(&ws)?;
    state.upsert(ws.clone());
    refresh_base(state, &ws).await?;
    state.broadcast_workspaces();
    Ok(id)
}

/// Add a local repository, working in the user's own checkout.
pub async fn open_repo(state: &AppState, input: &str) -> Result<String> {
    let input = input.trim();
    let path = match input.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().ok_or_else(|| anyhow!("no home dir"))?.join(rest),
        None => PathBuf::from(input),
    };
    let top = git(&path, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| anyhow!("not a git repository: {}", path.display()))?;
    let top = PathBuf::from(top.trim()).canonicalize()?;
    if let Some(ws) = state.find_by_path(&top) {
        return Ok(ws.id);
    }
    let name = dir_name(&top);
    let id = format!("{}-repo-{}", slug(&name), hashed(&[path_bytes(&top)]));
    let repo_id = state.ensure_repo(crate::tenant::for_dir_async(top.clone()).await);
    register(state, blank(id, Kind::Repo, name, top, repo_id)).await
}

/// Switch to a branch: create (or move) its dedicated worktree. Detached, so it
/// works even when the branch is checked out elsewhere.
pub async fn open_branch(state: &AppState, id: &str, full: &str) -> Result<String> {
    let ws = workspace(state, id)?;
    if !(full.starts_with("refs/heads/") || full.starts_with("refs/remotes/")) {
        bail!("not a branch: {full}");
    }
    git(&ws.path, &["show-ref", "--verify", "--quiet", full]).await.map_err(|_| anyhow!("no such branch: {full}"))?;

    let _lock = lock_repo(state, &ws.path).await?;
    let main = worktrees(state, &ws.path).await?.remove(0).path;
    let name = match &ws.repo {
        Some(r) => r.clone(),
        None => dir_name(&main),
    };
    let branch = short_ref(full);
    let title = format!("{name} · {branch}");
    // Found by what it is, not by id; workspaces saved before `branch`
    // existed are recognized by their title.
    let known = state.workspaces.lock().unwrap().iter().find(|w| {
        w.kind == Kind::Branch
            && w.repo_path.as_deref() == Some(main.as_path())
            && match &w.branch {
                Some(b) => b == full,
                None => w.title == title,
            }
    }).cloned();
    let new_id = match &known {
        Some(w) => w.id.clone(),
        None => format!("{}-br-{}-{}", slug(&name), slug(branch), hashed(&[path_bytes(&main), full.as_bytes()])),
    };
    if state.running.lock().unwrap().contains_key(&new_id) {
        return Ok(new_id);
    }
    let existing = known.or_else(|| state.get(&new_id)).filter(|w| w.path.join(".git").exists());
    let target = match &existing {
        Some(w) => {
            git(&w.path, &["checkout", "--detach", full]).await?;
            w.path.clone()
        }
        None => {
            let dir = state.home.join("worktrees").join(&new_id);
            let p = dir.to_string_lossy().into_owned();
            git(&main, &["worktree", "add", "--detach", &p, full]).await?;
            dir.canonicalize()?
        }
    };
    // A branch belongs to the repository it was opened from.
    let mut new = existing.unwrap_or_else(|| blank(new_id, Kind::Branch, title, target, ws.repo_id.clone()));
    new.repo_path = Some(main);
    new.branch = Some(full.to_string());
    register(state, new).await
}

/// Remove a worktree of this workspace's repository. Without `force` git
/// refuses when it has uncommitted changes.
pub async fn remove_worktree(state: &AppState, id: &str, path: &Path, force: bool) -> Result<()> {
    let ws = workspace(state, id)?;
    let wt = worktrees(state, &ws.path)
        .await?
        .into_iter()
        .find(|w| w.path == path)
        .ok_or_else(|| anyhow!("not a worktree of this repository"))?;
    let owner = wt.workspace.as_deref().and_then(|i| state.get(i));
    if wt.main || path == state.app_root || owner.as_ref().is_some_and(|w| matches!(w.kind, Kind::App | Kind::Repo)) {
        bail!("this checkout can't be removed from gitprocess");
    }
    if owner.as_ref().is_some_and(|w| state.running.lock().unwrap().contains_key(&w.id)) {
        bail!("agent is working in this worktree — wait or press Stop");
    }
    let _lock = lock_repo(state, &ws.path).await?;
    // Run from the primary checkout: `path` may be the current workspace itself.
    let main = worktrees(state, &ws.path).await?.remove(0).path;
    let p = path.to_string_lossy().into_owned();
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&p);
    git(&main, &args).await?;
    if let Some(w) = owner {
        state.forget(&w.id);
    }
    Ok(())
}

pub async fn prune(state: &AppState, id: &str) -> Result<()> {
    let ws = workspace(state, id)?;
    let _lock = lock_repo(state, &ws.path).await?;
    git(&ws.path, &["worktree", "prune"]).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    async fn sh(dir: &Path, args: &[&str]) {
        let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
        all.extend(args);
        git(dir, &all).await.unwrap();
    }

    /// A repository with one commit on `main`, and a state that doesn't know it yet.
    async fn fixture(name: &str) -> (PathBuf, PathBuf, Arc<AppState>) {
        let tmp = std::env::temp_dir().join(format!("gitprocess-{name}-{}", now_ms()));
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(tmp.join("app/config")).unwrap();
        std::fs::write(tmp.join("app/config/checklist.json"), r#"{"criteria":[]}"#).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]).await;
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "."]).await;
        sh(&repo, &["commit", "-qm", "first"]).await;
        let home = tmp.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let state = Arc::new(AppState::new(home, tmp.join("app").canonicalize().unwrap()).unwrap());
        (tmp, repo, state)
    }

    #[tokio::test]
    async fn failed_or_refused_removal_keeps_agent_running() {
        let (tmp, repo, state) = fixture("remove").await;
        sh(&repo, &["branch", "feature"]).await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        let wt = state.get(&br).unwrap().path;
        std::fs::write(wt.join("new.txt"), "new\n").unwrap();

        // Stand in for a running agent: `cancel` fires if it gets stopped.
        let (tx, mut cancel) = tokio::sync::oneshot::channel();
        state.running.lock().unwrap().insert(br.clone(), tx);
        assert!(crate::git::remove(&state, &br).await.is_err());
        assert!(state.running.lock().unwrap().contains_key(&br));
        assert!(matches!(cancel.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)));

        // Without an agent git still refuses the dirty worktree; a clean one goes.
        state.running.lock().unwrap().remove(&br);
        assert!(crate::git::remove(&state, &br).await.is_err());
        assert!(state.get(&br).is_some() && wt.join("new.txt").exists());
        std::fs::remove_file(wt.join("new.txt")).unwrap();
        crate::git::remove(&state, &br).await.unwrap();
        assert!(state.get(&br).is_none() && !wt.exists());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn ids_are_stable_across_builds() {
        // A changed value here re-keys every saved branch workspace.
        assert_eq!(hashed(&[b"/r", b"refs/heads/x"]), "adcc2f0b");
    }

    #[tokio::test]
    async fn worktrees_share_the_repository_lock() {
        let (tmp, repo, state) = fixture("lock").await;
        sh(&repo, &["branch", "feature"]).await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        let wt = state.get(&br).unwrap().path;
        assert_eq!(common_dir(&repo).await.unwrap(), common_dir(&wt).await.unwrap());

        // While the repository is locked, no git operation on any of its worktrees runs.
        let guard = lock_repo(&state, &wt).await.unwrap();
        let st = state.clone();
        let pending = tokio::spawn(async move { prune(&st, &id).await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!pending.is_finished());
        drop(guard);
        pending.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn reopening_a_branch_finds_its_workspace_by_ref() {
        let (tmp, repo, state) = fixture("reopen").await;
        sh(&repo, &["branch", "feature"]).await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        assert_eq!(state.get(&br).unwrap().branch.as_deref(), Some("refs/heads/feature"));

        // A workspace saved by an older build: other id scheme, no `branch`.
        let mut legacy = state.get(&br).unwrap();
        state.forget(&br);
        legacy.id = "legacy-id".into();
        legacy.branch = None;
        state.upsert(legacy.clone());
        assert_eq!(open_branch(&state, &id, "refs/heads/feature").await.unwrap(), "legacy-id");
        let w = state.get("legacy-id").unwrap();
        assert_eq!((w.path, w.branch.as_deref()), (legacy.path, Some("refs/heads/feature")));
        assert_eq!(state.workspaces.lock().unwrap().iter().filter(|w| w.kind == Kind::Branch).count(), 1);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn update_saves_only_changes() {
        let (tmp, _, state) = fixture("save").await;
        let file = state.home.join("workspaces.json");
        std::fs::remove_file(&file).unwrap();
        state.update("app", |w| w.title = w.title.clone());
        assert!(!file.exists());
        state.update("app", |w| w.session_id = Some("s".into()));
        assert!(file.exists() && !state.home.join("workspaces.json.tmp").exists());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn workspaces_group_by_origin_and_old_registries_migrate() {
        let (tmp, repo, state) = fixture("tenant").await;
        sh(&repo, &["branch", "feature"]).await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        let tenant = state.get(&id).unwrap().repo_id;
        assert_eq!(state.get(&br).unwrap().repo_id, tenant);
        assert!(state.repos().iter().any(|r| r.id == tenant && r.title == "repo" && r.remote.is_none()));

        // Saved by an older version: no repo_id, no repos.json.
        let file = state.home.join("workspaces.json");
        let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        for w in raw.as_array_mut().unwrap() {
            w.as_object_mut().unwrap().remove("repo_id");
        }
        std::fs::write(&file, raw.to_string()).unwrap();
        std::fs::remove_file(state.home.join("repos.json")).unwrap();
        let again = AppState::new(state.home.clone(), state.app_root.clone()).unwrap();
        assert_eq!(again.get(&id).unwrap().repo_id, tenant);
        assert_eq!(again.get(&br).unwrap().repo_id, tenant);
        assert_eq!(again.get("app").unwrap().repo_id, crate::tenant::APP);
        assert!(state.home.join("repos.json").exists());

        // With a GitHub origin, the checkout joins the tenant its PRs use.
        sh(&repo, &["remote", "add", "origin", "git@github.com:acme/widgets.git"]).await;
        crate::git::remove_repo(&state, &tenant).await.unwrap();
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        assert_eq!(state.get(&id).unwrap().repo_id, crate::tenant::github("acme/widgets").id);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn removing_a_repository_keeps_what_has_local_edits() {
        let (tmp, repo, state) = fixture("rmrepo").await;
        sh(&repo, &["branch", "feature"]).await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        let tenant = state.get(&id).unwrap().repo_id;
        let wt = state.get(&br).unwrap().path;
        std::fs::write(wt.join("new.txt"), "new\n").unwrap();

        assert!(crate::git::remove_repo(&state, &tenant).await.is_err());
        assert!(state.get(&br).is_some() && wt.join("new.txt").exists());
        assert!(state.repos().iter().any(|r| r.id == tenant), "listed while a workspace is left");

        std::fs::remove_file(wt.join("new.txt")).unwrap();
        crate::git::remove_repo(&state, &tenant).await.unwrap();
        assert!(state.workspaces_of(&tenant).is_empty() && !wt.exists());
        assert!(state.repos().iter().all(|r| r.id != tenant));
        assert!(repo.join("a.txt").exists(), "the user's checkout stays on disk");
        assert!(crate::git::remove_repo(&state, crate::tenant::APP).await.is_err());
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn repository_settings_override_the_defaults() {
        use crate::config::{self, RepoConfig, Settings};
        let (tmp, repo, state) = fixture("config").await;
        std::fs::write(state.app_root.join("config/checklist.json"), r#"{"criteria":[{"id":"g","label":"Global"}]}"#).unwrap();
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let ws = state.get(&id).unwrap();
        let ids = |v: serde_json::Value| v["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(state.default_checklist(&ws).unwrap()), ["g"]);

        let cfg = |checklist: &str, tools: &[&str]| RepoConfig {
            checklist: Some(checklist.into()),
            prompt: "  Run the linters mentally.  ".into(),
            settings: Settings { model: Some(" sonnet ".into()), allowed_tools: tools.iter().map(|t| t.to_string()).collect() },
            ..Default::default()
        };
        // Broken input is refused and nothing is written.
        assert!(config::save(&state, &ws.repo_id, cfg("{", &[])).is_err());
        assert!(config::save(&state, &ws.repo_id, cfg(r#"{"criteria":[{"id":1}]}"#, &[])).is_err());
        assert!(config::save(&state, &ws.repo_id, cfg(r#"{"criteria":[]}"#, &["Read,Write"])).is_err());
        assert!(config::save(&state, "../../etc", cfg(r#"{"criteria":[]}"#, &[])).is_err());
        let mut bad_model = cfg(r#"{"criteria":[]}"#, &[]);
        bad_model.settings.model = Some("--dangerously-skip-permissions".into());
        assert!(config::save(&state, &ws.repo_id, bad_model).is_err());
        assert!(!config::dir(&state, &ws.repo_id).join("checklist.json").exists());

        config::save(&state, &ws.repo_id, cfg(r#"{"criteria":[{"id":"r","label":"Repo"}]}"#, &["Bash(cargo test:*)", " "])).unwrap();
        assert_eq!(ids(state.default_checklist(&ws).unwrap()), ["r"]);
        let s = config::settings(&state, &ws.repo_id);
        assert_eq!((s.model.as_deref(), s.allowed_tools), (Some("sonnet"), vec!["Bash(cargo test:*)".to_string()]));
        let prompt = crate::agent::system_prompt(&state, &ws).unwrap();
        assert!(prompt.ends_with("## Instructions for this repository\n\nRun the linters mentally."), "{prompt}");
        let loaded = config::load(&state, &ws.repo_id).unwrap();
        assert!(loaded.checklist.unwrap().contains("Repo") && loaded.default_checklist.contains("Global"));

        // A hand-edited file with a model outside the whitelist is ignored.
        let file = config::dir(&state, &ws.repo_id).join("settings.json");
        let saved = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, r#"{"model":"opus --x","allowed_tools":["Read"]}"#).unwrap();
        assert_eq!(config::settings(&state, &ws.repo_id), Settings::default());
        std::fs::write(&file, saved).unwrap();

        // Empty values fall back to the defaults again.
        config::save(&state, &ws.repo_id, RepoConfig::default()).unwrap();
        assert_eq!(ids(state.default_checklist(&ws).unwrap()), ["g"]);
        assert_eq!(std::fs::read_dir(config::dir(&state, &ws.repo_id)).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn agents_wait_for_a_free_slot_and_can_be_stopped_meanwhile() {
        let (tmp, repo, state) = fixture("queue").await;
        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let all = state.agents.clone().acquire_many_owned(state.max_agents as u32).await.unwrap();
        crate::agent::send(state.clone(), &id, "hi".into(), None).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(state.queued.lock().unwrap().contains(&id) && state.busy_ids().contains(&id));
        assert!(crate::agent::send(state.clone(), &id, "again".into(), None).is_err(), "one agent per workspace");

        assert!(crate::agent::stop(&state, &id));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(state.queued.lock().unwrap().is_empty() && !state.busy_ids().contains(&id));
        assert_eq!(state.chat_history(&state.get(&id).unwrap()).last().unwrap().text, "Stopped.");
        drop(all);
        assert_eq!(state.agents.available_permits(), state.max_agents);
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn untracked_files_diff_as_additions() {
        use crate::git::file_diff;
        let (tmp, repo, _) = fixture("diff").await;
        std::fs::create_dir_all(repo.join("dir")).unwrap();
        std::fs::write(repo.join("dir/new file.txt"), "fresh\n").unwrap();
        std::fs::write(repo.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(repo.join("ignored.txt"), "secret\n").unwrap();

        let d = file_diff(&repo, "HEAD", "dir/new file.txt").await.unwrap();
        assert!(d.contains("new file mode") && d.contains("+fresh"), "{d}");
        // Unchanged, ignored, missing and directory paths stay empty.
        for p in ["a.txt", "ignored.txt", "nope.txt", "dir"] {
            assert_eq!(file_diff(&repo, "HEAD", p).await.unwrap(), "", "{p}");
        }
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        assert!(file_diff(&repo, "HEAD", "a.txt").await.unwrap().contains("+two"));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[tokio::test]
    async fn branches_worktrees_and_stash() {
        let tmp = std::env::temp_dir().join(format!("gitprocess-test-{}", now_ms()));
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(tmp.join("app/config")).unwrap();
        std::fs::write(tmp.join("app/config/checklist.json"), r#"{"criteria":[]}"#).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]).await;
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "."]).await;
        sh(&repo, &["commit", "-qm", "first"]).await;
        sh(&repo, &["switch", "-qc", "feature"]).await;
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        sh(&repo, &["commit", "-qam", "second"]).await;
        sh(&repo, &["switch", "-q", "main"]).await;
        let home = tmp.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let state = Arc::new(AppState::new(home.canonicalize().unwrap(), tmp.join("app").canonicalize().unwrap()).unwrap());

        let id = open_repo(&state, repo.to_str().unwrap()).await.unwrap();
        let o = overview(&state, &id).await.unwrap();
        assert_eq!(o.dirty, 0);
        let f = o.branches.iter().find(|b| b.name == "feature").unwrap();
        assert_eq!((f.ahead, f.behind), (Some(1), Some(0)));

        let br = open_branch(&state, &id, "refs/heads/feature").await.unwrap();
        let wt = state.get(&br).unwrap().path;
        assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap(), "two\n");
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "one\n");
        assert_eq!(open_branch(&state, &id, "refs/heads/feature").await.unwrap(), br);
        assert!(open_branch(&state, &id, "--force").await.is_err());

        std::fs::write(repo.join("a.txt"), "dirty\n").unwrap();
        sh(&repo, &["config", "user.name", "t"]).await;
        sh(&repo, &["config", "user.email", "t@t"]).await;
        stash(&state, &id, StashOp::Push, None, Some("wip")).await.unwrap();
        let s = overview(&state, &id).await.unwrap().stashes;
        assert_eq!(s.len(), 1);
        stash(&state, &id, StashOp::Pop, Some(&s[0].sha), None).await.unwrap();
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "dirty\n");

        // The user's checkout is protected; a dirty worktree needs force.
        let main = repo.canonicalize().unwrap();
        assert!(remove_worktree(&state, &id, &main, true).await.is_err());
        std::fs::write(wt.join("a.txt"), "edited\n").unwrap();
        assert!(remove_worktree(&state, &id, &wt, false).await.is_err());
        remove_worktree(&state, &id, &wt, true).await.unwrap();
        assert!(state.get(&br).is_none() && !wt.exists());

        crate::git::remove(&state, &id).await.unwrap();
        assert!(repo.join("a.txt").exists(), "forgetting a repo must keep its files");
        assert!(!repo.join(".prviz").exists(), "state belongs to the app, not the repository");
        let _ = std::fs::remove_dir_all(tmp);
    }
}
