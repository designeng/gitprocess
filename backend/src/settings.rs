//! Per-workspace settings, stored next to the other workspace state as
//! `state/<id>/settings.json`. Kept out of the workspace registry on purpose.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Model aliases the UI may select. Only these ever reach the CLI's argv.
pub const MODELS: [&str; 3] = ["opus", "sonnet", "haiku"];

const FILE: &str = "settings.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub model: Option<String>,
}

impl Settings {
    /// Reject anything outside the alias whitelist.
    pub fn validate(&self) -> Result<()> {
        match self.model.as_deref() {
            Some(m) if !MODELS.contains(&m) => {
                bail!("unknown model {m:?}; expected one of {}", MODELS.join(", "))
            }
            _ => Ok(()),
        }
    }
}

/// Missing file means defaults.
pub fn load(dir: &Path) -> Result<Settings> {
    let path = dir.join(FILE);
    if !path.exists() {
        return Ok(Settings::default());
    }
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let s: Settings = serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    s.validate()?;
    Ok(s)
}

pub fn save(dir: &Path, s: &Settings) -> Result<()> {
    s.validate()?;
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(FILE), serde_json::to_string_pretty(s)?)?;
    Ok(())
}

/// Model for the next agent run: the workspace choice, then `GITPROCESS_MODEL`,
/// then `None` (the CLI default).
pub fn resolve_model(workspace: &Settings, env: Option<String>) -> Option<String> {
    workspace.model.clone().or(env.filter(|m| !m.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(model: Option<&str>) -> Settings {
        Settings { model: model.map(String::from) }
    }

    #[test]
    fn validates_whitelist() {
        for m in MODELS {
            assert!(with(Some(m)).validate().is_ok());
        }
        assert!(with(None).validate().is_ok());
        for bad in ["gpt-4", "Opus", "", "opus --dangerously-skip-permissions", "--model"] {
            assert!(with(Some(bad)).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn workspace_beats_env_beats_default() {
        assert_eq!(resolve_model(&with(Some("haiku")), Some("opus".into())), Some("haiku".into()));
        assert_eq!(resolve_model(&with(None), Some("opus".into())), Some("opus".into()));
        assert_eq!(resolve_model(&with(None), Some(String::new())), None);
        assert_eq!(resolve_model(&with(None), None), None);
    }

    #[test]
    fn round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("gitprocess-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), Settings::default());
        save(&dir, &with(Some("sonnet"))).unwrap();
        assert_eq!(load(&dir).unwrap(), with(Some("sonnet")));
        save(&dir, &with(None)).unwrap();
        assert_eq!(load(&dir).unwrap().model, None);
        assert!(save(&dir, &with(Some("nope"))).is_err());
        std::fs::write(dir.join(FILE), r#"{"model":"nope"}"#).unwrap();
        assert!(load(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
