//! Which repository (tenant) a workspace belongs to. Identity comes from the
//! `origin` remote, so the user's checkout of `owner/repo` and the mirror its
//! pull requests are reviewed in end up in one group.

use crate::models::Repo;
use crate::repo::{hashed, slug};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const APP: &str = "app";

pub fn app() -> Repo {
    Repo { id: APP.into(), title: "gitprocess (this app)".into(), remote: None }
}

/// A GitHub repository given as `owner/repo`.
pub fn github(owner_repo: &str) -> Repo {
    from_remote(owner_repo.to_string())
}

fn from_remote(remote: String) -> Repo {
    let id = remote
        .replace('/', "__")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect();
    Repo { id, title: remote.clone(), remote: Some(remote) }
}

/// The repository `dir` (any of its worktrees) belongs to. Runs git
/// synchronously: call it from blocking code or `spawn_blocking`.
pub fn for_dir(dir: &Path) -> Repo {
    if let Some(remote) = git(dir, &["config", "--get", "remote.origin.url"]).as_deref().and_then(parse_remote) {
        return from_remote(remote);
    }
    // No usable origin: the shared git dir identifies it.
    let common = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .map(PathBuf::from)
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_else(|| dir.to_path_buf());
    let main = if common.file_name().is_some_and(|n| n == ".git") { common.parent().unwrap_or(&common) } else { &common };
    let name = main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    Repo {
        id: format!("{}-{}", slug(&name), hashed(&[common.as_os_str().as_encoded_bytes()])),
        title: name,
        remote: None,
    }
}

pub async fn for_dir_async(dir: PathBuf) -> Repo {
    let fallback = dir.clone();
    tokio::task::spawn_blocking(move || for_dir(&dir)).await.unwrap_or_else(|_| for_dir(&fallback))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).current_dir(dir).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// `owner/repo` for GitHub, `host/path` for other hosts; `None` for local
/// paths and anything unrecognized.
pub fn parse_remote(url: &str) -> Option<String> {
    let url = url.trim();
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        if url.starts_with("file://") {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        (host.split(':').next()?, path)
    } else {
        // scp-like: [user@]host:path. A colon after a slash is a local path.
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || authority.is_empty() {
            return None;
        }
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path).trim_matches('/');
    if host.is_empty() || path.is_empty() || path.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return None;
    }
    let host = host.to_ascii_lowercase();
    Some(if host == "github.com" { path.to_string() } else { format!("{host}/{path}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remote_urls() {
        for url in [
            "git@github.com:a/b.git",
            "https://github.com/a/b",
            "https://github.com/a/b.git/",
            "ssh://git@github.com/a/b.git",
            "https://user:token@GitHub.com/a/b.git",
        ] {
            assert_eq!(parse_remote(url).as_deref(), Some("a/b"), "{url}");
        }
        assert_eq!(parse_remote("git@gitlab.com:g/sub/p.git").as_deref(), Some("gitlab.com/g/sub/p"));
        assert_eq!(parse_remote("ssh://git@host:2222/x/y").as_deref(), Some("host/x/y"));
        for url in ["/srv/repo.git", "../other", "file:///srv/r.git", "C/x:y", "https://h/a/../b", ""] {
            assert_eq!(parse_remote(url), None, "{url}");
        }
    }

    #[test]
    fn ids_are_file_and_url_safe() {
        assert_eq!(github("a/b").id, "a__b");
        assert_eq!(from_remote("gitlab.com/g/p q".into()).id, "gitlab.com__g__p_q");
    }
}
