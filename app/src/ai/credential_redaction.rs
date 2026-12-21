use aho_corasick::{AhoCorasick, MatchKind};
use ai::api_keys::ApiKeyManager;
use warpui::{AppContext, SingletonEntity};

use crate::settings_view::ownterm_provider_form::load_ownterm_provider_keys;

pub struct CredentialRedactor {
    matcher: Option<AhoCorasick>,
}

impl Default for CredentialRedactor {
    fn default() -> Self {
        Self::with_credentials([])
    }
}

impl CredentialRedactor {
    pub fn for_app(app: &AppContext) -> Self {
        let stored = if app.has_singleton_model::<warpui_extras::secure_storage::Model>() {
            load_ownterm_provider_keys(app)
        } else {
            Default::default()
        };
        let mut credentials: Vec<_> = stored.values().map(String::as_str).collect();
        if app.has_singleton_model::<ApiKeyManager>() {
            let manager = ApiKeyManager::as_ref(app);
            let keys = manager.keys();
            credentials.extend(
                [
                    &keys.google,
                    &keys.anthropic,
                    &keys.openai,
                    &keys.open_router,
                ]
                .into_iter()
                .filter_map(Option::as_deref),
            );
            credentials.extend(
                keys.custom_endpoints
                    .iter()
                    .chain(manager.custom_endpoints())
                    .map(|provider| provider.api_key.as_str()),
            );
        }
        Self::with_credentials(credentials)
    }

    pub(crate) fn with_credentials<'a>(credentials: impl IntoIterator<Item = &'a str>) -> Self {
        let mut variables = vec![ownterm_provider::ENV_API_KEY.to_owned()];
        for preset in ownterm_provider::presets() {
            variables.push(ownterm_provider::provider_api_key_env(preset.id));
            variables.extend(preset.standard_env_vars.iter().map(|name| name.to_string()));
        }
        if let Ok(Some(profile)) = ownterm_provider::configured_model()
            && let Some(name) = profile.api_key_env
        {
            variables.push(name);
        }
        let env: Vec<_> = variables
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .collect();
        let mut patterns = Vec::new();
        let mut add_key = |key: &str| {
            if let Some(token) = ownterm_provider::normalize_api_token(key) {
                patterns.push(token.to_owned());
                if let Ok(encoded) = serde_json::to_string(token) {
                    patterns.push(encoded[1..encoded.len() - 1].to_owned());
                }
            }
        };
        credentials.into_iter().for_each(&mut add_key);
        env.iter().map(String::as_str).for_each(add_key);
        patterns.sort_unstable();
        patterns.dedup();
        Self {
            matcher: AhoCorasick::builder()
                .match_kind(MatchKind::LeftmostLongest)
                .build(patterns)
                .ok(),
        }
    }

    pub fn sanitize(&self, text: &str) -> String {
        let Some(matcher) = &self.matcher else {
            return "[REDACTED]".to_owned();
        };
        let mut output = String::new();
        matcher.replace_all_with(text, &mut output, |_, _, out| {
            out.push_str("[REDACTED]");
            true
        });
        output
    }
}

pub(crate) fn copy_text(text: &str, app: &mut AppContext) {
    let safe = CredentialRedactor::for_app(app).sanitize(text);
    app.clipboard()
        .write(warpui::clipboard::ClipboardContent::plain_text(safe));
}

#[cfg(test)]
#[path = "credential_redaction_tests.rs"]
mod tests;
