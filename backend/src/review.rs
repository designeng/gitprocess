//! Review report: markdown built from the diagram and the checklist, and
//! publishing it to the PR on GitHub with `gh pr review`.

use crate::models::{Kind, Workspace};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::fmt;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// GitHub rejects review bodies longer than this.
const MAX_BODY: usize = 65536;
const GH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const CHANGED: [&str; 4] = ["added", "modified", "removed", "proposed"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

impl fmt::Display for ReviewEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Comment => "comment",
            Self::Approve => "approve",
            Self::RequestChanges => "request_changes",
        })
    }
}

/// A state file as JSON; missing or invalid → `Null` (same as `AppState::snapshot`).
pub fn read_json(path: &std::path::Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

fn items(checklist: &Value) -> &[Value] {
    checklist.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn status(v: &Value) -> &str {
    v.get("status").and_then(Value::as_str).unwrap_or("")
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Same rule as the checklist pane: "empty" | "not_ready" | "ready" | "in_progress".
pub fn verdict(checklist: &Value) -> &'static str {
    let items = items(checklist);
    if items.is_empty() {
        "empty"
    } else if items.iter().any(|i| status(i) == "no") {
        "not_ready"
    } else if items.iter().all(|i| status(i) == "yes") {
        "ready"
    } else {
        "in_progress"
    }
}

/// Collapse whitespace runs (newlines included) to single spaces.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Make untrusted text inert in GitHub markdown: no formatting, links, HTML
/// or @mentions. Backslash goes first so the added escapes stay intact.
fn escape_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '!' => {
                out.push('\\');
                out.push(c);
            }
            '@' => out.push_str("@\u{200B}"),
            _ => out.push(c),
        }
    }
    out
}

/// Untrusted text for a single markdown line or table cell.
fn md(s: &str) -> String {
    escape_md(&one_line(s))
}

/// Only plain GitHub URLs become links; anything else is shown as text.
fn url_line(url: &str) -> String {
    let plain = url.starts_with("https://github.com/")
        && !url.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '(' | ')' | '<' | '>' | '[' | ']'));
    if plain { format!("[{}]({url})", escape_md(url)) } else { md(url) }
}

pub fn render_report(ws: &Workspace, diagram: &Value, checklist: &Value) -> String {
    let mut out = format!("## Review: {}\n\n", md(&ws.title));
    if let Some(url) = &ws.url {
        out.push_str(&format!("{}\n\n", url_line(url)));
    }

    let items = items(checklist);
    let label = match verdict(checklist) {
        "not_ready" => Some("Not ready"),
        "ready" => Some("Ready to approve"),
        "in_progress" => Some("In progress"),
        _ => None,
    };
    if let Some(label) = label {
        let yes = items.iter().filter(|i| status(i) == "yes").count();
        out.push_str(&format!("**{label}** · {yes}/{} criteria met\n\n", items.len()));
        out.push_str("### Checklist\n\n| | Criterion | Note |\n|---|---|---|\n");
        for item in items {
            let mark = match status(item) {
                "yes" => "✅",
                "no" => "❌",
                _ => "❔",
            };
            out.push_str(&format!("| {mark} | {} | {} |\n", md(text(item, "label")), md(text(item, "note"))));
        }
        out.push('\n');
    }

    let mut changes = Vec::new();
    for node in diagram.get("nodes").and_then(Value::as_array).into_iter().flatten() {
        render_node(node, 0, &mut changes);
    }
    if !changes.is_empty() {
        out.push_str("### Changes\n\n");
        for line in changes {
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push_str("\n---\n_Generated with gitprocess_\n");
    out
}

/// Appends lines for `node` and its subtree; returns whether anything was added.
/// Unchanged nodes with changed descendants are kept as context, without status.
fn render_node(node: &Value, depth: usize, out: &mut Vec<String>) -> bool {
    let mut sub = Vec::new();
    for child in node.get("children").and_then(Value::as_array).into_iter().flatten() {
        render_node(child, depth + 1, &mut sub);
    }
    let st = status(node);
    let changed = CHANGED.contains(&st);
    if !changed && sub.is_empty() {
        return false;
    }
    let pad = "  ".repeat(depth);
    let label = md(text(node, "label"));
    let label = if label.is_empty() { md(text(node, "id")) } else { label };
    let mut line = format!("{pad}- **{label}**");
    if changed {
        line.push_str(&format!(" _({st})_"));
        let desc = md(text(node, "description"));
        if !desc.is_empty() {
            line.push_str(&format!(" — {desc}"));
        }
    }
    out.push(line);
    if changed {
        for file in node.get("files").and_then(Value::as_array).into_iter().flatten() {
            let path = one_line(text(file, "path"));
            if path.is_empty() {
                continue;
            }
            let mut l = format!("{pad}  - `{}`", path.replace('`', "'"));
            let note = md(text(file, "note"));
            if !note.is_empty() {
                l.push_str(&format!(" — {note}"));
            }
            out.push(l);
        }
    }
    out.extend(sub);
    true
}

/// `owner/repo`, nothing that could be read as a flag or a path.
fn valid_repo(repo: &str) -> bool {
    let ok = |s: &str| {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    !repo.starts_with('-') && matches!(repo.split_once('/'), Some((o, r)) if ok(o) && ok(r))
}

fn gh_args(repo: &str, pr: u64, event: &ReviewEvent) -> Vec<String> {
    let flag = match event {
        ReviewEvent::Comment => "--comment",
        ReviewEvent::Approve => "--approve",
        ReviewEvent::RequestChanges => "--request-changes",
    };
    ["pr", "review", &pr.to_string(), "--repo", repo, flag, "--body-file", "-"]
        .map(String::from)
        .to_vec()
}

/// Post `body` as a review on the workspace's PR. The body goes through stdin.
pub async fn publish(ws: &Workspace, body: &str, event: ReviewEvent) -> Result<()> {
    let (Kind::Pr, Some(repo), Some(pr)) = (&ws.kind, &ws.repo, ws.pr) else {
        bail!("only pull request workspaces can be published to GitHub");
    };
    if !valid_repo(repo) {
        bail!("invalid repository name: {repo}");
    }
    if body.trim().is_empty() {
        bail!("review body is empty");
    }
    let len = body.chars().count();
    if len > MAX_BODY {
        bail!("review body is too long ({len} characters, GitHub allows {MAX_BODY})");
    }
    // kill_on_drop: a timeout drops the future and with it the child.
    match tokio::time::timeout(GH_TIMEOUT, run_gh(gh_args(repo, pr, &event), body)).await {
        Ok(res) => res,
        Err(_) => bail!(
            "gh pr review timed out after {}s (the review may or may not have been posted — check the PR)",
            GH_TIMEOUT.as_secs()
        ),
    }
}

async fn run_gh(args: Vec<String>, body: &str) -> Result<()> {
    let mut child = Command::new("gh")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("spawning gh")?;
    let mut stdin = child.stdin.take().context("gh stdin")?;
    // If gh exits early the write fails; its stderr then explains why, so wait first.
    let written = stdin.write_all(body.as_bytes()).await;
    drop(stdin);
    let out = child.wait_with_output().await.context("waiting for gh")?;
    if !out.status.success() {
        bail!("gh pr review failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    written.context("writing review body to gh")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn ws() -> Workspace {
        Workspace {
            id: "o__r-pr1".into(),
            kind: Kind::Pr,
            title: "Add thing".into(),
            path: PathBuf::from("/tmp/x"),
            repo: Some("o/r".into()),
            pr: Some(1),
            url: Some("https://github.com/o/r/pull/1".into()),
            base_ref: None,
            base_sha: None,
            session_id: None,
            repo_path: None,
            branch: None,
            created_at: 0,
        }
    }

    #[test]
    fn report_mixed_checklist() {
        let checklist = json!({ "items": [
            { "label": "Security", "status": "yes", "note": "no | pipes\nhere" },
            { "label": "Tests", "status": "no", "note": "missing" },
            { "label": "Docs", "status": "unknown", "note": "" },
        ]});
        let md = render_report(&ws(), &Value::Null, &checklist);
        assert!(md.starts_with("## Review: Add thing\n"));
        assert!(md.contains("https://github.com/o/r/pull/1"));
        assert!(md.contains("**Not ready** · 1/3 criteria met"));
        assert!(md.contains("### Checklist\n\n| | Criterion | Note |"));
        assert!(md.contains("| ✅ | Security | no \\| pipes here |"));
        assert!(md.contains("| ❌ | Tests | missing |"));
        assert!(md.contains("| ❔ | Docs |  |"));
        assert!(!md.contains("### Changes"));
    }

    #[test]
    fn report_nested_diagram() {
        let diagram = json!({ "nodes": [
            { "id": "be", "label": "Backend", "status": "unchanged", "children": [
                { "id": "api", "label": "API", "status": "modified", "description": "New\nroute",
                  "files": [ { "path": "src/lib.rs", "note": "route" }, { "path": "src/x.rs" } ] },
                { "id": "db", "label": "DB", "status": "unchanged" },
            ]},
            { "id": "ui", "label": "UI", "status": "unchanged" },
            { "id": "new", "label": "Report", "status": "added" },
        ]});
        let md = render_report(&ws(), &diagram, &Value::Null);
        assert!(md.contains("### Changes\n\n- **Backend**\n  - **API** _(modified)_ — New route\n    - `src/lib.rs` — route\n    - `src/x.rs`\n- **Report** _(added)_\n"));
        assert!(!md.contains("DB"));
        assert!(!md.contains("**UI**"));
        assert!(!md.contains("criteria met"));
    }

    #[test]
    fn report_null_inputs() {
        let md = render_report(&ws(), &Value::Null, &Value::Null);
        assert!(md.starts_with("## Review: Add thing"));
        assert!(md.ends_with("\n---\n_Generated with gitprocess_\n"));
        let md = render_report(&ws(), &json!({ "nodes": 5 }), &json!({ "items": [1, null] }));
        assert!(md.contains("In progress"));
    }

    #[test]
    fn escape_md_makes_text_inert() {
        assert_eq!(escape_md("a\\|b"), "a\\\\\\|b");
        assert_eq!(escape_md("hi @org/team"), "hi @\u{200B}org/team");
        assert_eq!(escape_md("<!-- x -->"), "\\<\\!-- x --\\>");
        assert_eq!(escape_md("[x](javascript:alert(1))"), "\\[x\\](javascript:alert(1))");
        assert_eq!(escape_md("**b** _i_ `c` # ~s~"), "\\*\\*b\\*\\* \\_i\\_ \\`c\\` \\# \\~s\\~");
    }

    #[test]
    fn report_escapes_untrusted_text() {
        let mut w = ws();
        w.title = "x <img src=x> @admin".into();
        w.url = Some("javascript:alert(1)".into());
        let checklist = json!({ "items": [
            { "label": "[click](https://evil)", "status": "yes", "note": "a\\|b <!-- hide -->\n@org/team" },
        ]});
        let diagram = json!({ "nodes": [
            { "id": "n", "label": "**bold**", "status": "added", "description": "# heading",
              "files": [ { "path": "a`b.rs", "note": "![img](x)" } ] },
        ]});
        let md = render_report(&w, &diagram, &checklist);
        assert!(md.starts_with("## Review: x \\<img src=x\\> @\u{200B}admin\n"));
        assert!(md.contains("\njavascript:alert(1)\n"));
        assert!(!md.contains("](javascript"));
        assert!(md.contains("| ✅ | \\[click\\](https://evil) | a\\\\\\|b \\<\\!-- hide --\\> @\u{200B}org/team |"));
        assert!(md.contains("- **\\*\\*bold\\*\\*** _(added)_ — \\# heading"));
        assert!(md.contains("  - `a'b.rs` — \\!\\[img\\](x)"));
        // A good GitHub URL is still a link.
        assert!(render_report(&ws(), &Value::Null, &Value::Null)
            .contains("[https://github.com/o/r/pull/1](https://github.com/o/r/pull/1)"));
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict(&Value::Null), "empty");
        assert_eq!(verdict(&json!({ "items": [] })), "empty");
        assert_eq!(verdict(&json!({ "items": [{ "status": "yes" }, { "status": "no" }] })), "not_ready");
        assert_eq!(verdict(&json!({ "items": [{ "status": "yes" }, { "status": "yes" }] })), "ready");
        assert_eq!(verdict(&json!({ "items": [{ "status": "yes" }, { "status": "unknown" }] })), "in_progress");
    }

    #[test]
    fn gh_args_per_event() {
        let base = ["pr", "review", "7", "--repo", "o/r"];
        for (event, flag) in [
            (ReviewEvent::Comment, "--comment"),
            (ReviewEvent::Approve, "--approve"),
            (ReviewEvent::RequestChanges, "--request-changes"),
        ] {
            let mut want: Vec<&str> = base.to_vec();
            want.extend([flag, "--body-file", "-"]);
            assert_eq!(gh_args("o/r", 7, &event), want);
        }
    }

    #[test]
    fn repo_validation() {
        assert!(valid_repo("owner/repo"));
        assert!(valid_repo("my-org/my.repo_1"));
        for bad in ["-x/y", "a/b/c", "a b/c", "a/", "/b", "a", ""] {
            assert!(!valid_repo(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn publish_rejects_bad_input() {
        let mut w = ws();
        assert!(publish(&w, "  \n", ReviewEvent::Comment).await.is_err());
        assert!(publish(&w, &"x".repeat(MAX_BODY + 1), ReviewEvent::Comment).await.is_err());
        w.repo = Some("-x/y".into());
        assert!(publish(&w, "ok", ReviewEvent::Comment).await.is_err());
        w.kind = Kind::Repo;
        assert!(publish(&w, "ok", ReviewEvent::Comment).await.is_err());
    }

    #[test]
    fn event_deserializes() {
        let e: ReviewEvent = serde_json::from_value(json!("request_changes")).unwrap();
        assert_eq!(e, ReviewEvent::RequestChanges);
        assert_eq!(e.to_string(), "request_changes");
    }
}
