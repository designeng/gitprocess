use crate::models::{ChatEvent, Kind, Repo, ServerMsg, Workspace};
use anyhow::Result;
use notify::RecommendedWatcher;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, oneshot};

pub struct AppState {
    /// ~/.gitprocess — mirrors, worktrees, workspace registry.
    pub home: PathBuf,
    /// Source root of this app (prompts/, config/, backend/, frontend/).
    pub app_root: PathBuf,
    pub workspaces: Mutex<Vec<Workspace>>,
    /// Tenants with at least one workspace; saved to repos.json.
    repos: Mutex<Vec<Repo>>,
    pub tx: broadcast::Sender<ServerMsg>,
    /// Workspaces with a running agent, with the handle that cancels it.
    pub running: Mutex<HashMap<String, oneshot::Sender<()>>>,
    pub watcher: Mutex<Option<RecommendedWatcher>>,
    /// Last content seen per watched file, to drop duplicate fs events.
    pub last_seen: Mutex<HashMap<PathBuf, String>>,
    /// Free agent slots: at most `max_agents` claude processes run at once.
    pub agents: Arc<tokio::sync::Semaphore>,
    pub max_agents: usize,
    /// Workspaces whose agent waits for a free slot.
    pub queued: Mutex<HashSet<String>>,
    /// PR workspaces being cloned/fetched, before their agent starts.
    pub preparing: Mutex<HashSet<String>>,
    /// One lock per git repository (keyed by its common git dir): clone, fetch,
    /// worktree and stash operations on the same repository must not overlap.
    repo_locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// Serializes writes of the registry, so an older snapshot never wins.
    save_lock: Mutex<()>,
}

impl AppState {
    pub fn new(home: PathBuf, app_root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(home.join("repos"))?;
        std::fs::create_dir_all(home.join("worktrees"))?;
        let home = home.canonicalize()?;
        let (tx, _) = broadcast::channel(1024);
        let mut list: Vec<Workspace> = std::fs::read_to_string(home.join("workspaces.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        list.retain(|w| w.kind == Kind::App || w.path.exists());
        let mut repos: Vec<Repo> = std::fs::read_to_string(home.join("repos.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        match list.iter_mut().find(|w| w.kind == Kind::App) {
            Some(app) => app.path = app_root.clone(),
            None => list.insert(
                0,
                Workspace {
                    id: "app".into(),
                    kind: Kind::App,
                    title: "gitprocess (this app)".into(),
                    repo_id: String::new(),
                    path: app_root.clone(),
                    repo: None,
                    pr: None,
                    url: None,
                    base_ref: None,
                    base_sha: None,
                    session_id: None,
                    repo_path: None,
                    branch: None,
                    created_at: crate::models::now_ms(),
                },
            ),
        }
        // Registries from before tenants: assign every workspace its repository.
        for w in list.iter_mut().filter(|w| w.repo_id.is_empty()) {
            let repo = match w.kind {
                Kind::App => crate::tenant::app(),
                Kind::Pr => match &w.repo {
                    Some(r) => crate::tenant::github(r),
                    None => crate::tenant::for_dir(&w.path),
                },
                Kind::Repo => crate::tenant::for_dir(&w.path),
                Kind::Branch => crate::tenant::for_dir(w.repo_path.as_deref().unwrap_or(&w.path)),
            };
            w.repo_id = repo.id.clone();
            if !repos.iter().any(|r| r.id == repo.id) {
                repos.push(repo);
            }
        }
        let max_agents = std::env::var("GITPROCESS_MAX_AGENTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|&n: &usize| n > 0)
            .unwrap_or(3);
        let state = Self {
            home,
            app_root,
            workspaces: Mutex::new(list),
            repos: Mutex::new(repos),
            tx,
            running: Mutex::new(HashMap::new()),
            watcher: Mutex::new(None),
            last_seen: Mutex::new(HashMap::new()),
            agents: Arc::new(tokio::sync::Semaphore::new(max_agents)),
            max_agents,
            queued: Mutex::new(HashSet::new()),
            preparing: Mutex::new(HashSet::new()),
            repo_locks: Mutex::new(HashMap::new()),
            save_lock: Mutex::new(()),
        };
        state.save()?;
        state.migrate_legacy_state()?;
        Ok(state)
    }

    /// Write through a temp file and rename, so a crash never leaves half a registry.
    pub fn save(&self) -> Result<()> {
        let _guard = self.save_lock.lock().unwrap();
        // Snapshot under the save lock: the last writer always has the newest list.
        let list = self.workspaces.lock().unwrap().clone();
        let repos = Self::in_use(&self.repos.lock().unwrap(), &list);
        for (name, json) in [
            ("workspaces.json", serde_json::to_string_pretty(&list)?),
            ("repos.json", serde_json::to_string_pretty(&repos)?),
        ] {
            let tmp = self.home.join(format!("{name}.tmp"));
            std::fs::write(&tmp, json)?;
            std::fs::rename(tmp, self.home.join(name))?;
        }
        Ok(())
    }

    /// A repository is listed and saved only while a workspace refers to it.
    /// Unused entries stay in memory: one may be registered for a workspace
    /// that isn't upserted yet.
    fn in_use(repos: &[Repo], list: &[Workspace]) -> Vec<Repo> {
        repos.iter().filter(|r| list.iter().any(|w| w.repo_id == r.id)).cloned().collect()
    }

    /// Register (or refresh) a repository; returns its id for `Workspace::repo_id`.
    pub fn ensure_repo(&self, repo: Repo) -> String {
        let id = repo.id.clone();
        let mut repos = self.repos.lock().unwrap();
        match repos.iter_mut().find(|r| r.id == repo.id) {
            Some(r) => *r = repo,
            None => repos.push(repo),
        }
        id
    }

    pub fn repos(&self) -> Vec<Repo> {
        let list = self.workspaces.lock().unwrap().clone();
        Self::in_use(&self.repos.lock().unwrap(), &list)
    }

    pub fn get_repo(&self, id: &str) -> Option<Repo> {
        self.repos.lock().unwrap().iter().find(|r| r.id == id).cloned()
    }

    /// Workspaces of one repository.
    pub fn workspaces_of(&self, repo_id: &str) -> Vec<Workspace> {
        self.workspaces.lock().unwrap().iter().filter(|w| w.repo_id == repo_id).cloned().collect()
    }

    /// The lock for the repository whose common git dir is `key`
    /// (see `repo::lock_repo`).
    pub fn repo_lock(&self, key: &Path) -> Arc<tokio::sync::Mutex<()>> {
        self.repo_locks.lock().unwrap().entry(key.to_path_buf()).or_default().clone()
    }

    pub fn get(&self, id: &str) -> Option<Workspace> {
        self.workspaces.lock().unwrap().iter().find(|w| w.id == id).cloned()
    }

    pub fn find_by_path(&self, path: &Path) -> Option<Workspace> {
        self.workspaces.lock().unwrap().iter().find(|w| w.path == path).cloned()
    }

    pub fn upsert(&self, ws: Workspace) {
        {
            let mut list = self.workspaces.lock().unwrap();
            match list.iter_mut().find(|w| w.id == ws.id) {
                Some(existing) => *existing = ws,
                None => list.push(ws),
            }
        }
        let _ = self.save();
        self.broadcast_workspaces();
    }

    /// Saves only when `f` actually changed something: the agent calls this
    /// for every line it streams.
    pub fn update(&self, id: &str, f: impl FnOnce(&mut Workspace)) {
        let changed = {
            let mut list = self.workspaces.lock().unwrap();
            match list.iter_mut().find(|w| w.id == id) {
                Some(w) => {
                    let before = w.clone();
                    f(w);
                    *w != before
                }
                None => false,
            }
        };
        if changed {
            let _ = self.save();
        }
    }

    pub fn remove(&self, id: &str) {
        self.workspaces.lock().unwrap().retain(|w| w.id != id);
        let _ = self.save();
        self.broadcast_workspaces();
    }

    /// Stop the agent, drop the chat log and unregister. Files on disk stay.
    pub fn forget(&self, id: &str) {
        if let Some(tx) = self.running.lock().unwrap().remove(id) {
            let _ = tx.send(());
        }
        let _ = std::fs::remove_file(self.home.join("chats").join(format!("{id}.jsonl")));
        self.remove(id);
    }

    /// Workspaces with a running agent or a PR still being fetched.
    pub fn busy_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.running.lock().unwrap().keys().cloned().collect();
        ids.extend(self.preparing.lock().unwrap().iter().cloned());
        ids
    }

    pub fn workspaces_msg(&self) -> ServerMsg {
        let list = self.workspaces.lock().unwrap().clone();
        let queued = self.queued.lock().unwrap().iter().cloned().collect();
        ServerMsg::Workspaces { repos: self.repos(), list, busy: self.busy_ids(), queued }
    }

    pub fn broadcast_workspaces(&self) {
        let _ = self.tx.send(self.workspaces_msg());
    }

    /// Append a chat event to the workspace's persistent log and push it to browsers.
    pub fn chat(&self, id: &str, event: ChatEvent) {
        // Logs live outside the worktree: a PR's worktree dir must be empty until `git worktree add`.
        let dir = self.home.join("chats");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) =
            std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{id}.jsonl")))
        {
            let _ = writeln!(f, "{}", serde_json::to_string(&event).unwrap_or_default());
        }
        let _ = self.tx.send(ServerMsg::Chat { workspace: id.into(), event });
    }

    pub fn chat_history(&self, ws: &Workspace) -> Vec<ChatEvent> {
        std::fs::read_to_string(self.home.join("chats").join(format!("{}.jsonl", ws.id)))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub fn snapshot(&self, ws: &Workspace) -> Value {
        let read = |name: &str| -> Value {
            std::fs::read_to_string(self.state_dir(ws).join(name))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(Value::Null)
        };
        json!({
            "workspace": ws,
            "diagram": read("diagram.json"),
            "checklist": read("checklist.json"),
            "chat": self.chat_history(ws),
            "busy": self.running.lock().unwrap().contains_key(&ws.id),
        })
    }

    /// Where a workspace's diagram, checklist and PR metadata live: in the app's
    /// data dir, so nothing is written into the repository being looked at.
    pub fn state_dir(&self, ws: &Workspace) -> PathBuf {
        self.home.join("state").join(&ws.id)
    }

    /// Earlier versions kept this state in `<workspace>/.prviz/`. Copy it once,
    /// for already registered workspaces only; the old files are left alone.
    fn migrate_legacy_state(&self) -> Result<()> {
        for ws in self.workspaces.lock().unwrap().iter() {
            let (old, new) = (ws.path.join(".prviz"), self.state_dir(ws));
            if new.exists() || !old.is_dir() {
                continue;
            }
            std::fs::create_dir_all(&new)?;
            for name in ["diagram.json", "checklist.json", "pr.json"] {
                // Regular files only: a symlink could point anywhere.
                if std::fs::symlink_metadata(old.join(name)).is_ok_and(|m| m.is_file()) {
                    std::fs::copy(old.join(name), new.join(name))?;
                }
            }
        }
        Ok(())
    }

    /// Make sure the state dir has a diagram and a checklist, and is being watched.
    pub fn init_state_dir(&self, ws: &Workspace) -> Result<()> {
        let dir = self.state_dir(ws);
        std::fs::create_dir_all(&dir)?;
        let diagram = dir.join("diagram.json");
        if !diagram.exists() {
            std::fs::write(&diagram, "{\n  \"nodes\": [],\n  \"edges\": []\n}\n")?;
        }
        let checklist = dir.join("checklist.json");
        if !checklist.exists() {
            std::fs::write(&checklist, serde_json::to_string_pretty(&self.default_checklist(ws)?)?)?;
        }
        crate::watch::watch_dir(self, &dir)
    }

    /// A fresh checklist for a workspace: its repository's criteria
    /// (see `config`), else config/checklist.json.
    pub fn default_checklist(&self, ws: &Workspace) -> Result<Value> {
        let raw = crate::config::checklist(self, &ws.repo_id)?;
        let cfg: Value = serde_json::from_str(&raw)?;
        let items: Vec<Value> = cfg["criteria"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|c| {
                json!({
                    "id": c["id"],
                    "label": c["label"],
                    "hint": c["hint"],
                    "status": "unknown",
                    "note": ""
                })
            })
            .collect();
        Ok(json!({ "items": items }))
    }
}
