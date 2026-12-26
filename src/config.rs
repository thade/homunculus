//! `~/.homunculus/config.toml`. Missing file means defaults. See docs/data_model.md.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::provider;
use crate::redact;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confirm {
    /// Show the menu and act on one keypress.
    Menu,
    /// Hand the command to the shell prompt instead of a menu.
    Prompt,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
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

/// Load config.toml if it exists, else defaults. A malformed file or an
/// unknown key is an error, not a silent fallback. `HM_CONFIG` names another
/// file, for trying providers, and that one must exist: the defaults would
/// send a request meant for a local model to a remote one.
pub fn load() -> anyhow::Result<Config> {
    let cfg = match std::env::var_os("HM_CONFIG") {
        Some(p) => read(Path::new(&p))?
            .ok_or_else(|| anyhow::anyhow!("HM_CONFIG names a missing file: {}", p.display()))?,
        None => read(&dir()?.join("config.toml"))?.unwrap_or_default(),
    };
    if let Some(var) = cfg.provider.key_var() {
        redact::keep_secret(var);
    }
    Ok(cfg)
}

/// `None` if there is no such file.
fn read(path: &Path) -> anyhow::Result<Option<Config>> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some).map_err(|e| {
            // Not the error's own text, which quotes the line: that may
            // be an API key, put here by mistake.
            let Some(span) = e.span() else {
                return anyhow::anyhow!("{}: {}", path.display(), e.message());
            };
            let at = span.start.min(text.len());
            let line = 1 + text.as_bytes()[..at]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            anyhow::anyhow!("{} line {line}: {}", path.display(), e.message())
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

fn parse(text: &str) -> Result<Config, toml::de::Error> {
    use serde::de::Error;
    let cfg: Config = toml::from_str(text)?;
    let file: toml::Table = toml::from_str(text)?;
    let named = file
        .get("provider")
        .is_some_and(|p| p.get("model").is_some());
    // The default is Anthropic's, and no other server has it.
    if cfg.provider.kind == provider::Kind::OpenAi && !named {
        return Err(Error::custom("kind = \"openai\" needs a model"));
    }
    Ok(cfg)
}

/// The settings in use as a config.toml, and in comments where they are from
/// and whether there is an API key. Never the key, or anything that looks
/// like a secret in the settings themselves.
pub fn show(cfg: &Config) -> anyhow::Result<String> {
    let from = match std::env::var_os("HM_CONFIG") {
        Some(p) => format!("from {}, which HM_CONFIG names", p.display()),
        None => {
            let path = dir()?.join("config.toml");
            match path.exists() {
                true => format!("from {}", path.display()),
                false => format!("the defaults: there is no {}", path.display()),
            }
        }
    };
    let key = match cfg.provider.key_var() {
        None => "none is sent; api_key_env can name a variable that has one".into(),
        Some(var) => {
            let key = match std::env::var_os(var) {
                Some(k) if k.is_empty() => "is empty",
                Some(_) => "is set (not shown)",
                None if cfg.provider.kind == provider::Kind::OpenAi => {
                    "is not set, which only a local server accepts"
                }
                None => "is not set",
            };
            let shown = cfg.provider.key_var_shown();
            let shown = shown.unwrap_or("the variable that api_key_env names");
            format!("{shown} {key}")
        }
    };
    Ok(format!(
        "# Settings: {from}\n# API key: {key}\n\n{}",
        to_toml(cfg)?
    ))
}

const HIDDEN: &str = "(hidden)";

/// Field by field, so that a new setting does not compile until someone has
/// decided whether it may be shown.
fn to_toml(cfg: &Config) -> Result<String, toml::ser::Error> {
    #[derive(Serialize)]
    struct Shown<'a> {
        confirm: Confirm,
        session_steps: usize,
        lookup_timeout_s: u64,
        provider: ShownProvider<'a>,
    }
    #[derive(Serialize)]
    struct ShownProvider<'a> {
        kind: provider::Kind,
        model: &'a str,
        base_url: Option<String>,
        api_key_env: Option<&'a str>,
        effort: Option<provider::Effort>,
        json_fallback: Option<bool>,
        max_lookups: usize,
        timeout_s: u64,
        max_retries: u32,
        #[serde(skip_serializing_if = "Map::is_empty")]
        extra: Map<String, Value>,
    }
    let Config {
        confirm,
        session_steps,
        lookup_timeout_s,
        provider: p,
    } = cfg;
    let provider::Config {
        kind,
        model,
        base_url,
        api_key_env,
        effort,
        json_fallback,
        max_lookups,
        timeout_s,
        max_retries,
        extra,
    } = p;
    // Settings that this kind of provider does not look at are left out.
    let openai = *kind == provider::Kind::OpenAi;
    let mut extra = extra.clone();
    extra.iter_mut().for_each(|(k, v)| hide_secrets(k, v));
    toml::to_string(&Shown {
        confirm: *confirm,
        session_steps: *session_steps,
        lookup_timeout_s: *lookup_timeout_s,
        provider: ShownProvider {
            kind: *kind,
            model,
            base_url: openai.then(|| hide_in_url(base_url)),
            api_key_env: api_key_env
                .as_ref()
                .map(|_| p.key_var_shown().unwrap_or(HIDDEN)),
            effort: effort.or((!openai).then_some(provider::Effort::Low)),
            json_fallback: openai.then_some(*json_fallback),
            max_lookups: *max_lookups,
            timeout_s: *timeout_s,
            max_retries: *max_retries,
            extra,
        },
    })
}

/// `extra` goes into the request as it is, so a server's own way of taking a
/// key could be in there.
fn hide_secrets(name: &str, value: &mut Value) {
    let name = name.to_lowercase();
    let secret = ["key", "token", "secret", "password", "auth", "credential"]
        .iter()
        .any(|s| name.contains(s));
    match value {
        Value::Object(o) => o.iter_mut().for_each(|(k, v)| hide_secrets(k, v)),
        Value::Array(a) => a.iter_mut().for_each(|v| hide_secrets(&name, v)),
        // `max_tokens = 500` is not one.
        Value::String(s) if secret => *s = HIDDEN.into(),
        _ => {}
    }
}

/// `https://user:password@host/v1?key=…` without the parts that are secret.
fn hide_in_url(url: &str) -> String {
    let (url, query) = match url.split_once('?') {
        Some((u, _)) => (u, format!("?{HIDDEN}")),
        None => (url, String::new()),
    };
    let (scheme, rest) = url.split_once("://").map_or(("", url), |(s, r)| (s, r));
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = match host.rsplit_once('@') {
        Some((_, h)) => format!("{HIDDEN}@{h}"),
        None => host.to_owned(),
    };
    let sep = if scheme.is_empty() { "" } else { "://" };
    format!("{scheme}{sep}{host}{path}{query}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_settings_read_back_the_same() {
        let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
        let mut texts = vec![String::new()];
        for entry in std::fs::read_dir(examples).unwrap().flatten() {
            if entry.path().extension().is_some_and(|e| e == "toml") {
                texts.push(std::fs::read_to_string(entry.path()).unwrap());
            }
        }
        for text in texts {
            let cfg: Config = toml::from_str(&text).unwrap();
            let shown = to_toml(&cfg).unwrap();
            let mut again: Config = toml::from_str(&shown).expect(&shown);
            // Anthropic's default is said outright.
            if cfg.provider.effort.is_none() {
                again.provider.effort = None;
            }
            assert_eq!(format!("{cfg:?}"), format!("{again:?}"), "{shown}");
        }
    }

    #[test]
    fn no_secret_is_shown() {
        let cfg: Config = toml::from_str(
            r#"
            [provider]
            kind = "openai"
            base_url = "https://me:SECRET1@example.com:8080/v1?key=SECRET2"
            api_key_env = "sk-SECRET3"
            [provider.extra]
            max_tokens = 500
            api_key = "SECRET4"
            nested = { "Auth-Token" = ["SECRET5"], think = "yes" }
            "#,
        )
        .unwrap();
        let shown = show(&cfg).unwrap();
        assert!(!shown.contains("SECRET"), "{shown}");
        for kept in [
            "@example.com:8080/v1",
            "max_tokens = 500",
            "think = \"yes\"",
        ] {
            assert!(shown.contains(kept), "{kept}: {shown}");
        }
        // Nor by the error for the key that is missing.
        let cfg: Config = toml::from_str("[provider]\napi_key_env = \"sk-SECRET\"").unwrap();
        let err = provider::from_config(&cfg.provider)
            .err()
            .unwrap()
            .to_string();
        assert!(
            !err.contains("SECRET") && err.contains("api_key_env"),
            "{err}"
        );
    }

    #[test]
    fn a_server_that_gets_no_key_is_shown_as_such() {
        let text = "[provider]\nkind = \"openai\"\nbase_url = \"https://example.com/v1\"";
        let shown = show(&toml::from_str(text).unwrap()).unwrap();
        assert!(shown.contains("# API key: none is sent"), "{shown}");
        assert!(!shown.contains("OPENAI_API_KEY"), "{shown}");
        toml::from_str::<Config>(&shown).unwrap();
    }

    #[test]
    fn an_error_in_the_file_does_not_quote_it() {
        let path = std::env::temp_dir().join(format!("hm-config-test-{}", std::process::id()));
        std::fs::write(
            &path,
            "confirm = \"menu\"\n[provider]\napi_key = \"sk-SECRET\"\n",
        )
        .unwrap();
        let err = read(&path).unwrap_err().to_string();
        std::fs::remove_file(&path).unwrap();
        assert!(!err.contains("SECRET"), "{err}");
        assert!(err.contains("line 3") && err.contains("`api_key`"), "{err}");
    }

    #[test]
    fn empty_file_is_defaults() {
        let c: Config = toml::from_str("").unwrap();
        assert_eq!(c.session_steps, 10);
        assert_eq!(c.provider.max_lookups, 5);
    }

    #[test]
    fn provider_table_overrides() {
        let c = parse(
            r#"
            confirm = "prompt"
            [provider]
            kind = "openai"
            base_url = "http://localhost:11434/v1"
            model = "qwen3"
            effort = "high"
            "#,
        )
        .unwrap();
        assert_eq!(c.confirm, Confirm::Prompt);
        assert_eq!(c.provider.kind, provider::Kind::OpenAi);
        assert_eq!(c.provider.effort, Some(provider::Effort::High));
        assert_eq!(c.provider.model, "qwen3");
    }

    #[test]
    fn another_server_is_not_asked_for_the_default_model() {
        let err = parse("[provider]\nkind = \"openai\"").unwrap_err();
        assert_eq!(err.message(), "kind = \"openai\" needs a model");
        assert!(parse("[provider]\nkind = \"openai\"\nmodel = \"claude-haiku-5-5\"").is_ok());
        let default = parse("[provider]\neffort = \"low\"").unwrap();
        assert_eq!(default.provider.model, "claude-haiku-5-5");
    }

    #[test]
    fn every_example_config_parses() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "toml") {
                let text = std::fs::read_to_string(&path).unwrap();
                parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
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

    #[test]
    fn unknown_key_is_an_error() {
        assert!(toml::from_str::<Config>("confrim = \"menu\"").is_err());
        let err = toml::from_str::<Config>("[provider]\nbase_ulr = \"x\"").unwrap_err();
        assert!(err.to_string().contains("base_ulr"), "{err}");
    }
}
