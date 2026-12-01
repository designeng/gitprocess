//! Per-repository settings, in `~/.gitprocess/config/<repo id>/`. Anything
//! missing falls back to the app-wide default. They live in the app's data
//! dir, never in the repository: a pull request must not be able to change
//! how it is reviewed.
//!
//! - `checklist.json`: review criteria, same format as `config/checklist.json`;
//! - `prompt.md`: extra instructions appended to the agent's system prompt;
//! - `settings.json`: `{ "model": "...", "allowed_tools": ["Bash(cargo test:*)"] }`.

use crate::state::AppState;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct Settings {
    /// One of `settings::MODELS`. A workspace's own choice wins over it; it
    /// wins over GITPROCESS_MODEL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Permission rules added to the workspace's allow-list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
}

/// What the settings dialog edits. `checklist` is the raw JSON text, `None`
/// meaning "use the app default" (sent back in `default_checklist`).
#[derive(Serialize, Deserialize, Default, Debug)]
pub struct RepoConfig {
    #[serde(default)]
    pub checklist: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default, skip_deserializing)]
    pub default_checklist: String,
}

pub fn dir(state: &AppState, repo_id: &str) -> PathBuf {
    state.home.join("config").join(repo_id)
}

fn app_checklist(state: &AppState) -> Result<String> {
    let path = state.app_root.join("config/checklist.json");
    std::fs::read_to_string(&path).with_context(|| format!("reading {path:?}"))
}

/// Regular files only: a symlink could point anywhere.
fn read_file(path: &Path) -> Option<String> {
    std::fs::symlink_metadata(path).ok().filter(|m| m.is_file())?;
    std::fs::read_to_string(path).ok()
}

/// The checklist config (raw JSON with `criteria`) for a repository.
pub fn checklist(state: &AppState, repo_id: &str) -> Result<String> {
    match read_file(&dir(state, repo_id).join("checklist.json")) {
        // A broken override must not silently drop the review criteria.
        Some(raw) => validate_checklist(&raw).map(|_| raw).with_context(|| format!("config/{repo_id}/checklist.json")),
        None => app_checklist(state),
    }
}

pub fn prompt(state: &AppState, repo_id: &str) -> String {
    read_file(&dir(state, repo_id).join("prompt.md")).unwrap_or_default()
}

/// A hand-edited file may hold anything: what fails validation is ignored.
pub fn settings(state: &AppState, repo_id: &str) -> Settings {
    let s: Settings = read_file(&dir(state, repo_id).join("settings.json"))
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    match validate_settings(&s) {
        Ok(()) => s,
        Err(e) => {
            tracing::warn!("ignoring settings of {repo_id}: {e:#}");
            Settings::default()
        }
    }
}

pub fn load(state: &AppState, repo_id: &str) -> Result<RepoConfig> {
    Ok(RepoConfig {
        checklist: read_file(&dir(state, repo_id).join("checklist.json")),
        prompt: prompt(state, repo_id),
        settings: settings(state, repo_id),
        default_checklist: app_checklist(state)?,
    })
}

fn validate_checklist(raw: &str) -> Result<()> {
    let v: Value = serde_json::from_str(raw).context("checklist is not valid JSON")?;
    let criteria = v["criteria"].as_array().ok_or_else(|| anyhow!("checklist needs a \"criteria\" array"))?;
    for c in criteria {
        if !c["id"].is_string() || !c["label"].is_string() {
            bail!("every criterion needs a string \"id\" and \"label\"");
        }
    }
    Ok(())
}

fn validate_settings(s: &Settings) -> Result<()> {
    // Same aliases as the per-workspace choice (`settings::MODELS`).
    crate::settings::Settings { model: s.model.clone() }.validate()?;
    for t in &s.allowed_tools {
        // Rules are joined with commas into one --allowedTools argument.
        if t.trim().is_empty() || t.contains([',', '\n', '\r']) || t.starts_with('-') {
            bail!("bad tool rule: {t:?}");
        }
    }
    Ok(())
}

fn write(path: &Path, content: Option<&str>) -> Result<()> {
    match content {
        Some(c) => {
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, c)?;
            std::fs::rename(tmp, path)?;
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        },
    }
    Ok(())
}

/// Save a repository's settings. Empty values remove the override.
pub fn save(state: &AppState, repo_id: &str, mut cfg: RepoConfig) -> Result<()> {
    // Only known repositories: the id becomes a directory name.
    state.get_repo(repo_id).ok_or_else(|| anyhow!("no such repository"))?;
    let checklist = cfg.checklist.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if let Some(c) = checklist {
        validate_checklist(c)?;
    }
    cfg.settings.model = cfg.settings.model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    cfg.settings.allowed_tools = cfg.settings.allowed_tools.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    validate_settings(&cfg.settings)?;

    let d = dir(state, repo_id);
    std::fs::create_dir_all(&d)?;
    write(&d.join("checklist.json"), checklist)?;
    let prompt = cfg.prompt.trim();
    write(&d.join("prompt.md"), (!prompt.is_empty()).then_some(prompt))?;
    let settings = (cfg.settings != Settings::default()).then(|| serde_json::to_string_pretty(&cfg.settings)).transpose()?;
    write(&d.join("settings.json"), settings.as_deref())?;
    Ok(())
}
