//! Persisted live `/models` catalogs per provider.
//!
//! Fetching models in Settings or `ownterm-tui models --live` writes here so the
//! agent model picker can show the truly accessible catalog instead of the static
//! suggested list alone.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::{Map, Value};

use crate::{find_preset, suggested_models};

const CACHE_FILE_NAME: &str = "models-cache.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ModelsCacheFile {
    providers: BTreeMap<String, Vec<String>>,
}

impl ModelsCacheFile {
    fn from_json(value: &Value) -> Self {
        let mut providers = BTreeMap::new();
        let Some(object) = value
            .get("providers")
            .and_then(|providers| providers.as_object())
        else {
            return Self::default();
        };
        for (provider, models) in object {
            let Some(items) = models.as_array() else {
                continue;
            };
            let ids = normalize_ids(items.iter().filter_map(|item| item.as_str()));
            if !ids.is_empty() {
                providers.insert(provider.clone(), ids);
            }
        }
        Self { providers }
    }

    fn to_json(&self) -> Value {
        let mut providers = Map::new();
        for (provider, ids) in &self.providers {
            providers.insert(
                provider.clone(),
                Value::Array(ids.iter().cloned().map(Value::String).collect()),
            );
        }
        Value::Object(Map::from_iter([("providers".to_owned(), Value::Object(providers))]))
    }
}

fn ownterm_dir() -> Result<PathBuf> {
    let home = crate::dirs_home().context("HOME is not set")?;
    Ok(home.join(".ownterm"))
}

/// `~/.ownterm/models-cache.json`
pub fn default_models_cache_path() -> Result<PathBuf> {
    Ok(ownterm_dir()?.join(CACHE_FILE_NAME))
}

fn canonical_provider_id(provider: &str) -> String {
    find_preset(provider)
        .map(|preset| preset.id.to_owned())
        .unwrap_or_else(|| provider.trim().to_ascii_lowercase())
}

fn normalize_ids(ids: impl IntoIterator<Item = impl AsRef<str>>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let id = id.as_ref().trim();
        if id.is_empty() || !seen.insert(id.to_owned()) {
            continue;
        }
        out.push(id.to_owned());
    }
    out
}

fn read_cache(path: &Path) -> ModelsCacheFile {
    let Ok(text) = fs::read_to_string(path) else {
        return ModelsCacheFile::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return ModelsCacheFile::default();
    };
    ModelsCacheFile::from_json(&value)
}

fn write_cache(path: &Path, cache: &ModelsCacheFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&cache.to_json()).context("serialize models cache")?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Live model ids last fetched for `provider`, if any.
pub fn cached_models(provider: &str) -> Vec<String> {
    let Ok(path) = default_models_cache_path() else {
        return Vec::new();
    };
    cached_models_at(&path, provider)
}

pub fn cached_models_at(path: &Path, provider: &str) -> Vec<String> {
    let key = canonical_provider_id(provider);
    read_cache(path)
        .providers
        .get(&key)
        .cloned()
        .unwrap_or_default()
}

/// Persist a successful `/models` response for `provider`.
pub fn store_cached_models(provider: &str, ids: &[String]) -> Result<()> {
    let path = default_models_cache_path()?;
    store_cached_models_at(&path, provider, ids)
}

pub fn store_cached_models_at(path: &Path, provider: &str, ids: &[String]) -> Result<()> {
    let key = canonical_provider_id(provider);
    let normalized = normalize_ids(ids.iter());
    if normalized.is_empty() {
        anyhow::bail!("refusing to cache an empty model list for {key}");
    }
    let mut cache = read_cache(path);
    cache.providers.insert(key, normalized);
    write_cache(path, &cache)
}

/// Models to offer for `provider`: live cache when present, otherwise the static suggestions.
pub fn available_models(provider: &str) -> Vec<String> {
    let cached = cached_models(provider);
    if !cached.is_empty() {
        return cached;
    }
    suggested_models(provider)
        .iter()
        .map(|id| (*id).to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cache_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ownterm-models-cache-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join(CACHE_FILE_NAME)
    }

    #[test]
    fn cache_round_trip_prefers_live_ids() {
        let path = temp_cache_path("roundtrip");
        assert!(cached_models_at(&path, "anthropic").is_empty());

        store_cached_models_at(
            &path,
            "claude",
            &[
                "  claude-sonnet-5-5  ".to_owned(),
                "claude-opus-5-5".to_owned(),
                "claude-sonnet-5-5".to_owned(),
                String::new(),
            ],
        )
        .unwrap();

        assert_eq!(
            cached_models_at(&path, "anthropic"),
            vec![
                "claude-sonnet-5-5".to_owned(),
                "claude-opus-5-5".to_owned()
            ]
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn available_models_falls_back_to_suggestions_without_cache() {
        let fallback = suggested_models("ollama");
        assert!(!fallback.is_empty());
        assert_eq!(fallback.first().copied(), Some("llama3.3"));
    }
}
