//! `~/.homunculus/config.toml`. Missing file means defaults. See docs/data_model.md.

use std::path::PathBuf;

use serde::Deserialize;

use crate::provider;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confirm {
    /// Show the menu and act on one keypress.
    Menu,
    /// Hand the command to the shell prompt instead of a menu.
    Prompt,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub confirm: Confirm,
    /// Steps kept per session.
    pub session_steps: usize,
    /// Wall clock for all lookups in one request.
    pub lookup_timeout_s: u64,
    pub provider: provider::Config,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            confirm: Confirm::Menu,
            session_steps: 10,
            lookup_timeout_s: 5,
            provider: provider::Config::default(),
        }
    }
}

/// `~/.homunculus`, from `$HOME`.
pub fn dir() -> anyhow::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
    Ok(PathBuf::from(home).join(".homunculus"))
}

/// Load config.toml if it exists, else defaults. A malformed file is an error,
/// not a silent fallback. `HM_CONFIG` names another file, for trying providers.
pub fn load() -> anyhow::Result<Config> {
    let path = match std::env::var_os("HM_CONFIG") {
        Some(p) => PathBuf::from(p),
        None => dir()?.join("config.toml"),
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_defaults() {
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.session_steps, 10);
        assert_eq!(c.provider.max_lookups, 5);
    }

    #[test]
    fn provider_table_overrides() {
        let c: Config = toml::from_str(
            r#"
            confirm = "prompt"
            [provider]
            kind = "openai"
            base_url = "http://localhost:11434/v1"
            effort = "high"
            "#,
        )
        .unwrap();
        assert_eq!(c.confirm, Confirm::Prompt);
        assert_eq!(c.provider.kind, provider::Kind::OpenAi);
        assert_eq!(c.provider.effort, Some(provider::Effort::High));
        assert_eq!(c.provider.model, "claude-haiku-5-5");
    }

    #[test]
    fn every_example_config_parses() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml") {
                let text = std::fs::read_to_string(&path).unwrap();
                toml::from_str::<Config>(&text)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                n += 1;
            }
        }
        assert!(n >= 5, "only {n} example configs found");
    }

    #[test]
    fn extra_table_round_trips_to_json() {
        let c: Config =
            toml::from_str("[provider.extra]\nthinking = { type = \"disabled\" }\nthink = false")
                .unwrap();
        assert_eq!(c.provider.extra["thinking"]["type"], "disabled");
        assert_eq!(c.provider.extra["think"], false);
    }

    #[test]
    fn bad_value_is_an_error() {
        assert!(toml::from_str::<Config>("[provider]\neffort = \"lots\"").is_err());
        assert!(toml::from_str::<Config>("confirm = \"promt\"").is_err());
    }
}
