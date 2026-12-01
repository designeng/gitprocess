//! Cloning PRs into local worktrees with `git` + `gh`.

use crate::models::{now_ms, ChatEvent, Kind, Workspace};
use crate::state::AppState;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tokio::process::Command;

pub async fn run(prog: &str, args: &[&str], cwd: Option<&Path>) -> Result<String> {
    let mut cmd = Command::new(prog);
    cmd.args(args);
    // Nobody can answer a password prompt here: fail instead of hanging.
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    let out = cmd.output().await.with_context(|| format!("spawning {prog}"))?;
    if !out.status.success() {
        // Some git failures (stash conflicts) only explain themselves on stdout.
        let both = [&out.stderr, &out.stdout].map(|b| String::from_utf8_lossy(b).trim().to_string());
        bail!("{prog} {} failed: {}", args.join(" "), both.join("\n").trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Diff of one file against `base`. `git diff` skips untracked files, so a new
/// one is shown as an addition.
pub async fn file_diff(dir: &Path, base: &str, rel: &str) -> Result<String> {
    let tracked = run("git", &["diff", base, "--", rel], Some(dir)).await?;
    if !tracked.is_empty() {
        return Ok(tracked);
    }
    let args = ["--literal-pathspecs", "ls-files", "-z", "--others", "--exclude-standard", "--", rel];
    // Exact match: a directory would list the files inside it.
    if !run("git", &args, Some(dir)).await?.split('\0').any(|f| f == rel) {
        return Ok(tracked);
    }
    // `--no-index` exits with 1 when the files differ, so `run` can't be used.
    let out = Command::new("git")
        .args(["diff", "--no-index", "--", "/dev/null", rel])
        .current_dir(dir)
        .output()
        .await
        .context("spawning git")?;
    if !matches!(out.status.code(), Some(0 | 1)) {
        bail!("git diff --no-index {rel} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `owner/repo`, nothing that could be read as a flag or a path.
pub fn valid_repo(repo: &str) -> bool {
    let ok = |s: &str| {
        !s.is_empty()
            && !s.chars().all(|c| c == '.')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    !repo.starts_with('-') && matches!(repo.split_once('/'), Some((o, r)) if ok(o) && ok(r))
}

/// Accepts `https://github.com/owner/repo/pull/123[/...]` or `owner/repo#123`.
/// The repository must pass [`valid_repo`], since it ends up in `gh` arguments.
pub fn parse_pr(input: &str) -> Option<(String, u64)> {
    let s = input.trim().trim_end_matches('/');
    let (repo, n) = if let Some(rest) = s.split("github.com/").nth(1) {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() < 4 || parts[2] != "pull" {
            return None;
        }
        (format!("{}/{}", parts[0], parts[1]), parts[3])
    } else {
        let (repo, n) = s.split_once('#')?;
        (repo.to_string(), n)
    };
    if !valid_repo(&repo) {
        return None;
    }
    Some((repo, n.parse().ok()?))
}

pub fn pr_id(repo: &str, n: u64) -> String {
    format!("{}-pr{}", repo.replace('/', "__"), n)
}

/// Register the workspace immediately, then clone/fetch in the background and
/// kick off the review agent when the worktree is ready.
pub fn start_review(state: Arc<AppState>, input: &str) -> Result<String> {
    let (repo, n) = parse_pr(input).ok_or_else(|| anyhow!("invalid PR reference: {input} (expected https://github.com/owner/repo/pull/N or owner/repo#N)"))?;
    let id = pr_id(&repo, n);
    // `running` is only set once the agent starts; `preparing` covers the
    // clone/fetch before it, so a second click can't run them twice.
    if state.running.lock().unwrap().contains_key(&id) || !state.preparing.lock().unwrap().insert(id.clone()) {
        bail!("{id} is busy");
    }
    let path = state.home.join("worktrees").join(&id);
    let existing = state.get(&id);
    let ws = existing.clone().unwrap_or(Workspace {
        id: id.clone(),
        kind: Kind::Pr,
        title: format!("{repo}#{n}"),
        repo_id: state.ensure_repo(crate::tenant::github(&repo)),
        path: path.clone(),
        repo: Some(repo.clone()),
        pr: Some(n),
        url: Some(format!("https://github.com/{repo}/pull/{n}")),
        base_ref: None,
        base_sha: None,
        session_id: None,
        repo_path: None,
        branch: None,
        created_at: now_ms(),
    });
    state.upsert(ws);

    let st = state.clone();
    let id2 = id.clone();
    tokio::spawn(async move {
        st.chat(&id2, ChatEvent::new("system", format!("Fetching {repo}#{n}…")));
        let prepared = prepare(&st, &id2, &repo, n).await;
        st.preparing.lock().unwrap().remove(&id2);
        st.broadcast_workspaces();
        match prepared {
            Ok(fresh) => {
                let msg = if fresh {
                    "Review this pull request following your review workflow.".to_string()
                } else {
                    "The PR branch was re-fetched (it may have new commits). Re-check the diff against the base, update the diagram and the checklist, and summarize what changed since your last review.".to_string()
                };
                if let Err(e) = crate::agent::send(st.clone(), &id2, msg, None) {
                    st.chat(&id2, ChatEvent::new("error", e.to_string()));
                }
            }
            Err(e) => st.chat(&id2, ChatEvent::new("error", format!("{e:#}"))),
        }
    });
    Ok(id)
}

/// Returns true when the worktree was created for the first time.
async fn prepare(state: &AppState, id: &str, repo: &str, n: u64) -> Result<bool> {
    let info: Value = serde_json::from_str(
        &run(
            "gh",
            &[
                "pr", "view", &n.to_string(), "--repo", repo, "--json",
                "title,baseRefName,headRefName,url,author,body,additions,deletions,changedFiles",
            ],
            None,
        )
        .await?,
    )?;
    let base = info["baseRefName"].as_str().unwrap_or("main").to_string();

    let mirror = state.home.join("repos").join(repo.replace('/', "__"));
    // Several PRs of one repository share the mirror. Same key as
    // `repo::lock_repo` gives for its worktrees, which may not exist yet.
    let _lock = state.repo_lock(&mirror.join(".git")).lock_owned().await;
    if !mirror.exists() {
        state.chat(id, ChatEvent::new("system", format!("Cloning {repo} (blobless)…")));
        let m = mirror.to_string_lossy().to_string();
        run("gh", &["repo", "clone", repo, &m, "--", "--filter=blob:none", "--no-checkout"], None)
            .await?;
    }
    let pr_ref = format!("refs/gitprocess/pr-{n}");
    run(
        "git",
        &[
            "fetch", "--force", "origin",
            &format!("+refs/pull/{n}/head:{pr_ref}"),
            &format!("+refs/heads/{base}:refs/remotes/origin/{base}"),
        ],
        Some(&mirror),
    )
    .await?;

    let ws = state.get(id).ok_or_else(|| anyhow!("workspace vanished"))?;
    let fresh = !ws.path.join(".git").exists();
    if fresh {
        let p = ws.path.to_string_lossy().to_string();
        run("git", &["worktree", "add", "--detach", "--force", &p, &pr_ref], Some(&mirror)).await?;
    } else {
        run("git", &["checkout", "--detach", "--force", &pr_ref], Some(&ws.path)).await?;
    }
    let base_sha = run("git", &["merge-base", &format!("origin/{base}"), "HEAD"], Some(&ws.path))
        .await?
        .trim()
        .to_string();
    let canon = ws.path.canonicalize()?;
    let title = format!("{repo}#{n}: {}", info["title"].as_str().unwrap_or(""));
    state.update(id, |w| {
        w.path = canon;
        w.title = title;
        w.base_ref = Some(base.clone());
        w.base_sha = Some(base_sha.clone());
        w.url = info["url"].as_str().map(String::from).or(w.url.take());
    });
    let ws = state.get(id).unwrap();
    state.init_state_dir(&ws)?;
    std::fs::write(state.state_dir(&ws).join("pr.json"), serde_json::to_string_pretty(&info)?)?;
    state.broadcast_workspaces();

    let stat = run("git", &["diff", "--stat", &base_sha], Some(&ws.path)).await.unwrap_or_default();
    state.chat(
        id,
        ChatEvent::new(
            "system",
            format!("Worktree ready at {} (base {base} @ {})\n{stat}", ws.path.display(), &base_sha[..base_sha.len().min(10)]),
        ),
    );
    Ok(fresh)
}

/// Forget a workspace. Only worktrees that gitprocess created are deleted;
/// a local repository's files are never touched.
pub async fn remove(state: &AppState, id: &str) -> Result<()> {
    let ws = state.get(id).ok_or_else(|| anyhow!("no such workspace"))?;
    let owner_repo = match ws.kind {
        Kind::App => bail!("the app workspace can't be removed"),
        Kind::Repo => None,
        Kind::Pr => ws.repo.as_ref().map(|r| state.home.join("repos").join(r.replace('/', "__"))),
        Kind::Branch => ws.repo_path.clone(),
    };
    if state.preparing.lock().unwrap().contains(id) {
        bail!("this pull request is still being fetched — try again in a moment");
    }
    // Git may refuse to remove a branch worktree, so don't cancel its agent first.
    if ws.kind == Kind::Branch && state.running.lock().unwrap().contains_key(id) {
        bail!("agent is working on this workspace — wait or press Stop");
    }
    if let Some(tx) = state.running.lock().unwrap().remove(id) {
        let _ = tx.send(());
    }
    let _lock = match &owner_repo {
        Some(dir) if dir.exists() => Some(crate::repo::lock_repo(state, dir).await?),
        _ => None,
    };
    let p = ws.path.to_string_lossy().to_string();
    match ws.kind {
        Kind::Pr => {
            if let Some(dir) = &owner_repo {
                let _ = run("git", &["worktree", "remove", "--force", &p], Some(dir)).await;
            }
            let _ = std::fs::remove_dir_all(&ws.path);
        }
        // No --force: a worktree with local edits must not vanish on one click.
        Kind::Branch if ws.path.exists() => {
            if let Some(dir) = &owner_repo {
                run("git", &["worktree", "remove", &p], Some(dir)).await?;
            }
        }
        _ => {}
    }
    state.forget(id);
    Ok(())
}

/// Remove every workspace of a repository: worktrees first, the user's own
/// checkout (only forgotten, never deleted) last. Whatever can't go (local
/// edits in a branch worktree, a busy agent) stays and is reported; the
/// repository stays listed with it.
pub async fn remove_repo(state: &AppState, repo_id: &str) -> Result<()> {
    if repo_id == crate::tenant::APP {
        bail!("the app repository can't be removed");
    }
    state.get_repo(repo_id).ok_or_else(|| anyhow!("no such repository"))?;
    let mut list = state.workspaces_of(repo_id);
    list.sort_by_key(|w| w.kind == Kind::Repo);
    let mut failed = Vec::new();
    for ws in list {
        if let Err(e) = remove(state, &ws.id).await {
            failed.push(format!("{}: {e:#}", ws.title));
        }
    }
    if !failed.is_empty() {
        bail!("some workspaces were kept:\n{}", failed.join("\n"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_pr_refs() {
        assert_eq!(parse_pr("https://github.com/a/b/pull/12"), Some(("a/b".into(), 12)));
        assert_eq!(parse_pr("https://github.com/a/b/pull/12/files"), Some(("a/b".into(), 12)));
        assert_eq!(parse_pr("a/b#7"), Some(("a/b".into(), 7)));
        assert_eq!(parse_pr("my-org/my.repo_1#3"), Some(("my-org/my.repo_1".into(), 3)));
        assert_eq!(parse_pr("nonsense"), None);
    }

    #[test]
    fn rejects_unsafe_repos() {
        for bad in ["-x/y#1", "a/b/c#1", "a b/c#1", "../y#1", "a/..#1", "https://github.com/-x/y/pull/1"] {
            assert_eq!(parse_pr(bad), None, "{bad}");
        }
    }

    #[test]
    fn repo_validation() {
        assert!(valid_repo("owner/repo"));
        assert!(valid_repo("my-org/my.repo_1"));
        for bad in ["-x/y", "a/b/c", "a b/c", "a/", "/b", "a", "", "./b", "a/.."] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }
}
