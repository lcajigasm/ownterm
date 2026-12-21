//! Model discovery scoped to a configured endpoint and credential reference.

use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::private_file;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    ENV_API_KEY, ENV_BASE_URL, ENV_PROVIDER, ProviderPreset, Url, endpoint_url_for_protocol,
    env_or, find_preset, models_list_url, nonempty, nonempty_owned, read_provider_file,
    resolve_provider_env_key, suggested_models, validate_env_var_name,
};

const MAX_CACHE_BYTES: usize = 16 * 1024 * 1024;

pub fn default_models_cache_path() -> Result<PathBuf> {
    Ok(private_file::managed_dir("")?.join("models-cache.json"))
}

// A catalog URL alone cannot identify the destination of authenticated inference.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Routes {
    catalog: Url,
    inference: Url,
}

impl Routes {
    fn new(preset: &ProviderPreset, base: Option<&str>) -> Result<Self> {
        let base = nonempty(base)
            .or(preset.default_base_url)
            .context("set a base URL for this provider")?;
        Ok(Self {
            catalog: models_list_url(base)?,
            inference: endpoint_url_for_protocol(base, preset.protocol)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelCatalog {
    pub url: Url,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    provider: &'static str,
    scope: String,
    routes: Routes,
    bound_env: Option<String>,
    preset_origin: bool,
    named_profile: bool,
}

pub struct CatalogSnapshot {
    pub ids: Vec<String>,
    pub age_seconds: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl ModelCatalog {
    pub fn configured(provider: &str, base_url: Option<&str>) -> Result<Self> {
        let file = read_provider_file()?;
        let preset = find_preset(provider).context("unknown model provider")?;
        let current = env_or(ENV_PROVIDER, file.as_ref().and_then(|f| f.provider.clone()));
        let file = file.filter(|file| {
            file.provider
                .as_deref()
                .and_then(find_preset)
                .is_some_and(|p| p.id == preset.id)
        });
        let use_env = current
            .as_deref()
            .and_then(find_preset)
            .is_some_and(|p| p.id == preset.id)
            || (current.is_none() && preset.id == "compatible");
        let saved_url = file.as_ref().and_then(|f| f.base_url.as_deref());
        let env_url = use_env.then(|| env_or(ENV_BASE_URL, None)).flatten();
        let base = nonempty(base_url).or(env_url.as_deref()).or(saved_url);
        let target = Routes::new(preset, base)?;
        let same_target = Routes::new(preset, saved_url).is_ok_and(|saved| saved == target);
        let env_name = file
            .as_ref()
            .filter(|_| same_target)
            .and_then(|f| f.api_key_env.as_deref());
        Self::new(provider, base, env_name)
    }

    pub fn new(provider: &str, base_url: Option<&str>, api_key_env: Option<&str>) -> Result<Self> {
        Self::scoped(
            provider,
            base_url,
            api_key_env,
            &crate::default_provider_file_path()?,
            false,
        )
    }

    /// Resolve credentials as if this specific saved profile had been activated.
    pub fn for_profile(
        provider: &str,
        base_url: Option<&str>,
        api_key_env: Option<&str>,
        profile: &Path,
    ) -> Result<Self> {
        Self::scoped(provider, base_url, api_key_env, profile, true)
    }

    fn scoped(
        provider: &str,
        base_url: Option<&str>,
        api_key_env: Option<&str>,
        profile: &Path,
        named_profile: bool,
    ) -> Result<Self> {
        let preset = find_preset(provider).context("unknown model provider")?;
        let routes = Routes::new(preset, base_url)?;
        let api_key_env = nonempty(api_key_env)
            .filter(|name| *name != ENV_API_KEY)
            .map(validate_env_var_name)
            .transpose()?;
        let preset_origin = Routes::new(preset, None).is_ok_and(|base| base == routes);
        #[cfg(not(target_family = "wasm"))]
        let absolute = std::path::absolute(profile)?;
        #[cfg(not(target_family = "wasm"))]
        let profile = absolute.as_path();
        let mut hash = Sha256::new();
        for field in [
            profile.as_os_str().as_encoded_bytes(),
            preset.id.as_bytes(),
            preset.protocol.display_name().as_bytes(),
            routes.catalog.as_str().as_bytes(),
            routes.inference.as_str().as_bytes(),
            api_key_env.as_deref().unwrap_or(ENV_API_KEY).as_bytes(),
        ] {
            hash.update(field);
            hash.update([0]);
        }
        let scope = format!("{:x}", hash.finalize());
        Ok(Self {
            provider: preset.id,
            base_url: nonempty(base_url).map(str::to_owned),
            url: routes.catalog.clone(),
            routes,
            bound_env: api_key_env.clone(),
            api_key_env,
            scope,
            preset_origin,
            named_profile,
        })
    }

    fn check_binding(&self) -> Result<()> {
        let preset = find_preset(self.provider).context("unknown model provider")?;
        ensure!(
            self.api_key_env == self.bound_env
                && self.url == self.routes.catalog
                && Routes::new(preset, self.base_url.as_deref())? == self.routes,
            "Provider endpoint or key reference changed"
        );
        Ok(())
    }

    pub fn credential_id(&self) -> String {
        if self.preset_origin
            && !self.named_profile
            && self.bound_env.is_none()
            && env_or(crate::ENV_PROVIDER_FILE, None).is_none()
        {
            self.provider.to_owned()
        } else {
            format!("profile-{}", self.scope)
        }
    }

    pub fn env_key(&self) -> Option<(String, String)> {
        self.check_binding().ok()?;
        self.bound_env_key()
    }

    fn bound_env_key(&self) -> Option<(String, String)> {
        if let Some(name) = &self.bound_env {
            return nonempty_owned(std::env::var(name).ok()).map(|value| (name.clone(), value));
        }
        if !self.preset_origin {
            return None;
        }
        let (name, value) = resolve_provider_env_key(self.provider, None)?;
        if name == ENV_API_KEY {
            if self.named_profile {
                return None;
            }
            let configured = env_or(
                ENV_PROVIDER,
                read_provider_file()
                    .ok()
                    .flatten()
                    .and_then(|file| file.provider),
            )?;
            let active = find_preset(&configured)?;
            if active.id != self.provider || active.is_local {
                return None;
            }
        }
        Some((name, value))
    }

    /// Secure storage is consulted only when neither the environment nor the editor provides a key.
    pub fn resolve_key(
        &self,
        entered: Option<&str>,
        stored: impl FnOnce(&str) -> Option<(String, String)>,
    ) -> Option<(String, String)> {
        self.check_binding().ok()?;
        self.bound_env_key()
            .map(|(name, value)| (format!("env:{name}"), value))
            .or_else(|| nonempty(entered).map(|key| ("form".to_owned(), key.to_owned())))
            .or_else(|| stored(&self.credential_id()))
    }

    pub(crate) fn inference_key(&self, keys: &HashMap<String, String>) -> Option<String> {
        self.resolve_key(None, |id| {
            crate::auto::stored_key(id, keys).map(|key| ("stored".to_owned(), key))
        })
        .map(|(_, key)| key)
    }

    pub fn resolve_model(
        &self,
        model: &str,
        keys: &HashMap<String, String>,
    ) -> Result<crate::ResolvedEndpoint> {
        self.check_binding()?;
        crate::resolve(&crate::ProviderInputs {
            provider: Some(self.provider.to_owned()),
            base_url: self.base_url.clone(),
            model: Some(model.to_owned()),
            api_key: self.inference_key(keys),
            api_key_env: self.api_key_env.clone(),
        })
    }

    /// One explicitly authorized, context-free inference. Provider text never reaches the UI.
    pub async fn probe_inference(&self, model: &str, key: Option<&str>) -> Result<()> {
        #[cfg(target_family = "wasm")]
        {
            let _ = (model, key);
            anyhow::bail!("Direct inference requires a native client")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            ensure!(
                !model.trim().eq_ignore_ascii_case(crate::AUTO_MODEL)
                    && !model.trim().eq_ignore_ascii_case("cli-agent-auto"),
                "Choose a specific model before testing inference"
            );
            self.check_binding()?;
            let endpoint = crate::resolve(&crate::ProviderInputs {
                provider: Some(self.provider.to_owned()),
                base_url: self.base_url.clone(),
                model: Some(crate::validate_provider_token("model", model)?),
                api_key: nonempty(key).map(str::to_owned),
                api_key_env: self.api_key_env.clone(),
            })?;
            crate::inference_probe::run(endpoint).await
        }
    }

    /// Discover model IDs without retaining error bodies that could echo credentials.
    pub async fn fetch(&self, key: Option<&str>) -> Result<Vec<String>> {
        #[cfg(target_family = "wasm")]
        {
            let _ = key;
            anyhow::bail!("Direct model catalogs require a native client")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.check_binding()?;
            let protocol = find_preset(self.provider)
                .context("unknown model provider")?
                .protocol;
            let client = crate::model_client_builder()?.build()?;
            let mut request = client
                .get(self.url.clone())
                .timeout(std::time::Duration::from_secs(10));
            for (name, value) in crate::request_headers_for(self.provider, protocol, &self.url, key)
            {
                request = request.header(name, value);
            }
            let mut response = request.send().await?;
            ensure!(
                response.status().is_success(),
                "{} returned HTTP {}",
                self.url,
                response.status()
            );
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                ensure!(
                    body.len().saturating_add(chunk.len()) <= 2 * 1024 * 1024,
                    "Model catalog exceeds 2 MiB"
                );
                body.extend_from_slice(&chunk);
            }
            let ids = crate::parse_model_ids(std::str::from_utf8(&body)?)?;
            if let Some(secret) = nonempty(key) {
                ensure!(
                    !ids.iter().any(|id| id.contains(secret)),
                    "Model catalog contained a credential. The response was discarded."
                );
            }
            Ok(ids)
        }
    }

    pub fn snapshot(&self) -> Option<CatalogSnapshot> {
        self.snapshot_at(&default_models_cache_path().ok()?)
    }

    fn snapshot_at(&self, path: &Path) -> Option<CatalogSnapshot> {
        self.check_binding().ok()?;
        let cache: Value =
            serde_json::from_slice(&private_file::read_limited(path, MAX_CACHE_BYTES).ok()??)
                .ok()?;
        let entry = cache.get("profiles")?.get(&self.scope)?;
        let ids = entry
            .get("ids")?
            .as_array()?
            .iter()
            .map(|id| id.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        Some(CatalogSnapshot {
            ids,
            age_seconds: now().saturating_sub(entry.get("fetched")?.as_u64()?),
        })
    }

    pub fn store(&self, ids: &[String]) -> Result<()> {
        self.store_at(&default_models_cache_path()?, ids)
    }

    fn store_at(&self, path: &Path, ids: &[String]) -> Result<()> {
        self.check_binding()?;
        let parent = path.parent().context("invalid cache directory")?;
        let _lock = private_file::lock_directory(parent)?;
        private_file::check_destination(path)?;
        let mut cache: Value = match private_file::read_limited(path, MAX_CACHE_BYTES)? {
            Some(bytes) => serde_json::from_slice(&bytes).context("invalid models cache")?,
            None => json!({}),
        };
        let object = cache.as_object_mut().context("invalid models cache")?;
        object.remove("providers");
        let profiles = object
            .entry("profiles")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .context("invalid catalog profiles")?;
        let mut seen = HashSet::new();
        let ids: Vec<_> = ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty() && seen.insert(*id))
            .collect();
        ensure!(
            ids.iter().all(|id| !id.chars().any(char::is_control)),
            "invalid model identifier"
        );
        profiles.insert(self.scope.clone(), json!({"ids":ids, "fetched":now()}));
        private_file::replace(path, |file| {
            serde_json::to_writer_pretty(&mut *file, &cache)?;
            ensure!(
                file.metadata()?.len() <= MAX_CACHE_BYTES as u64,
                "Model cache exceeds 16 MiB"
            );
            Ok(())
        })
    }
}

pub fn cached_models_for(provider: &str, base_url: Option<&str>) -> Option<Vec<String>> {
    Some(
        ModelCatalog::configured(provider, base_url)
            .ok()?
            .snapshot()?
            .ids,
    )
}

pub fn cached_models(provider: &str) -> Vec<String> {
    cached_models_for(provider, None).unwrap_or_default()
}

pub fn available_models(provider: &str) -> Vec<String> {
    cached_models_for(provider, None).unwrap_or_else(|| {
        suggested_models(provider)
            .iter()
            .map(|id| (*id).to_owned())
            .collect()
    })
}

#[cfg(test)]
#[path = "models_cache_tests.rs"]
mod tests;
