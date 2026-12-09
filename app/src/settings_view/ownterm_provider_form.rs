//! OSS Settings form that writes `~/.ownterm/provider.env`.
//!
//! `provider.env` never stores an API key. When a key or Claude token is entered here, it is saved
//! in the operating system's secure storage (macOS Keychain) so the desktop app works even when
//! launched from Finder or the Dock without shell environment variables.

use std::collections::HashMap;

use ai::api_keys::ApiKeyManager;
use ownterm_provider::{ApiProtocol, ProviderForm};
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Border, ChildView, Container, CornerRadius, CrossAxisAlignment, Flex, MainAxisSize,
    ParentElement, Radius, Shrinkable, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{
    AppContext, Element, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};
use warpui_extras::secure_storage::AppContextExt as _;

use crate::ai::llms::LLMPreferences;
use crate::appearance::{Appearance, AppearanceEvent};
use crate::editor::{EditorView, SingleLineEditorOptions, TextOptions};
use crate::ui_components::blended_colors;
use crate::view_components::action_button::{
    ActionButton, ButtonSize, PrimaryTheme, SecondaryTheme,
};
use crate::view_components::dropdown::DropdownEvent;
use crate::view_components::{Dropdown, DropdownItem};

const OWNTERM_PROVIDER_KEYS_STORAGE_KEY: &str = "OwnTermProviderApiKeys";
const FIELD_LABEL_FONT_SIZE: f32 = 12.;
const HELPER_TEXT_FONT_SIZE: f32 = 12.;
const DROPDOWN_MAX_WIDTH: f32 = 340.;

pub(crate) fn load_ownterm_provider_keys(app: &AppContext) -> HashMap<String, String> {
    let Ok(raw) = app
        .secure_storage()
        .read_value(OWNTERM_PROVIDER_KEYS_STORAGE_KEY)
    else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, String>>(&raw).unwrap_or_default()
}

fn save_ownterm_provider_key(
    provider: &str,
    api_key: &str,
    ctx: &AppContext,
) -> Result<(), String> {
    let mut keys = load_ownterm_provider_keys(ctx);
    let canonical = ownterm_provider::find_preset(provider)
        .map(|preset| preset.id.to_owned())
        .unwrap_or_else(|| provider.to_ascii_lowercase());
    keys.insert(canonical, api_key.trim().to_owned());
    let serialized = serde_json::to_string(&keys).map_err(|err| err.to_string())?;
    ctx.secure_storage()
        .write_value_with_owner_only_fallback(OWNTERM_PROVIDER_KEYS_STORAGE_KEY, &serialized)
        .map_err(|err| format!("Couldn't save API key to Keychain: {err}"))
}

fn remove_ownterm_provider_key(provider: &str, ctx: &AppContext) -> Result<(), String> {
    let mut keys = load_ownterm_provider_keys(ctx);
    let canonical = ownterm_provider::find_preset(provider)
        .map(|preset| preset.id.to_owned())
        .unwrap_or_else(|| provider.to_ascii_lowercase());
    keys.remove(&canonical);
    keys.remove(&provider.to_ascii_lowercase());
    if keys.is_empty() {
        let _ = ctx
            .secure_storage()
            .remove_value(OWNTERM_PROVIDER_KEYS_STORAGE_KEY);
        return Ok(());
    }
    let serialized = serde_json::to_string(&keys).map_err(|err| err.to_string())?;
    ctx.secure_storage()
        .write_value_with_owner_only_fallback(OWNTERM_PROVIDER_KEYS_STORAGE_KEY, &serialized)
        .map_err(|err| format!("Couldn't update Keychain: {err}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnTermProviderAction {
    SelectProvider(String),
    SelectModel(String),
    SelectCustomModel,
    FetchModels,
    TestConnection,
    ClearKeychainKey,
    Save,
}

enum FormNotice {
    Saved(String),
    Error(String),
}

pub(crate) struct OwnTermProviderFormView {
    provider_dropdown: ViewHandle<Dropdown<OwnTermProviderAction>>,
    model_dropdown: ViewHandle<Dropdown<OwnTermProviderAction>>,
    model_editor: ViewHandle<EditorView>,
    base_url_editor: ViewHandle<EditorView>,
    api_key_editor: ViewHandle<EditorView>,
    api_key_env_editor: ViewHandle<EditorView>,
    fetch_models_button: ViewHandle<ActionButton>,
    test_connection_button: ViewHandle<ActionButton>,
    clear_key_button: ViewHandle<ActionButton>,
    save_button: ViewHandle<ActionButton>,
    session_editor: ViewHandle<EditorView>,
    provider: String,
    model: String,
    fetched_models: Vec<String>,
    fetch_generation: u64,
    custom_model: bool,
    has_keychain_key: bool,
    auto_line: String,
    notice: Option<FormNotice>,
}

impl OwnTermProviderFormView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let (form, notice) = loaded_form();
        let fetched_models = ownterm_provider::cached_models(&form.provider);
        let available = ownterm_provider::available_models(&form.provider);
        let custom_model = form.model != ownterm_provider::AUTO_MODEL
            && !available.iter().any(|id| id == &form.model);
        let displayed_base_url = if form.base_url.is_empty() {
            ownterm_provider::find_preset(&form.provider)
                .and_then(|preset| preset.default_base_url)
                .unwrap_or("")
                .to_owned()
        } else {
            form.base_url.clone()
        };

        let provider = form.provider.clone();
        let provider_dropdown = ctx.add_typed_action_view({
            let provider = provider.clone();
            move |ctx| {
                let mut dropdown = Dropdown::new(ctx);
                dropdown.set_top_bar_max_width(DROPDOWN_MAX_WIDTH);
                dropdown.set_render_popup_externally(true, ctx);
                dropdown.set_match_menu_width_to_top_bar(true, ctx);
                let mut selected = 0;
                let items: Vec<_> = ownterm_provider::presets()
                    .iter()
                    .enumerate()
                    .map(|(index, preset)| {
                        if preset.id == provider {
                            selected = index;
                        }
                        DropdownItem::new(
                            preset.display_name,
                            OwnTermProviderAction::SelectProvider(preset.id.to_owned()),
                        )
                    })
                    .collect();
                dropdown.set_items(items, ctx);
                dropdown.set_selected_by_index(selected, ctx);
                dropdown
            }
        });
        ctx.subscribe_to_view(&provider_dropdown, |me, dropdown, event, ctx| match event {
            DropdownEvent::ToggleExpanded => ctx.notify(),
            DropdownEvent::Close => {
                // External dropdown popups do not bubble item actions through Dropdown, so
                // apply the selected provider directly when the popup closes.
                if let Some(OwnTermProviderAction::SelectProvider(provider)) =
                    dropdown.as_ref(ctx).selected_action()
                    && provider != me.provider
                {
                    me.handle_action(&OwnTermProviderAction::SelectProvider(provider), ctx);
                }
                ctx.notify();
            }
        });

        let model = form.model.clone();
        let model_dropdown = ctx.add_typed_action_view({
            let provider = provider.clone();
            let model = model.clone();
            let fetched_models = fetched_models.clone();
            move |ctx| {
                let mut dropdown = Dropdown::new(ctx);
                dropdown.set_top_bar_max_width(DROPDOWN_MAX_WIDTH);
                dropdown.set_render_popup_externally(true, ctx);
                dropdown.set_match_menu_width_to_top_bar(true, ctx);
                let (items, selected) =
                    model_dropdown_items(&provider, &model, &fetched_models);
                dropdown.set_items(items, ctx);
                dropdown.set_selected_by_index(selected, ctx);
                dropdown
            }
        });
        ctx.subscribe_to_view(&model_dropdown, |me, dropdown, event, ctx| match event {
            DropdownEvent::ToggleExpanded => ctx.notify(),
            DropdownEvent::Close => {
                if let Some(action) = dropdown.as_ref(ctx).selected_action() {
                    let changed = match &action {
                        OwnTermProviderAction::SelectModel(model) => {
                            me.custom_model || model != &me.model
                        }
                        OwnTermProviderAction::SelectCustomModel => !me.custom_model,
                        OwnTermProviderAction::SelectProvider(_)
                        | OwnTermProviderAction::FetchModels
                        | OwnTermProviderAction::TestConnection
                        | OwnTermProviderAction::ClearKeychainKey
                        | OwnTermProviderAction::Save => false,
                    };
                    if changed {
                        me.handle_action(&action, ctx);
                    }
                }
                ctx.notify();
            }
        });

        let model_editor = single_line_editor(
            "e.g. claude-sonnet-4-6, gpt-4o, llama3.3",
            &form.model,
            false,
            ctx,
        );
        let base_url_editor = single_line_editor(
            base_url_placeholder(&provider),
            &displayed_base_url,
            false,
            ctx,
        );
        let stored_keys = load_ownterm_provider_keys(ctx);
        let has_keychain_key = stored_keys
            .get(&provider.to_ascii_lowercase())
            .is_some_and(|key| !key.trim().is_empty());
        let api_key_editor = single_line_editor(
            api_key_placeholder(&provider, has_keychain_key),
            "",
            true,
            ctx,
        );
        let api_key_env_editor =
            single_line_editor(ownterm_provider::ENV_API_KEY, &form.api_key_env, false, ctx);
        let session_pin = ownterm_provider::read_session_pin_text();
        let auto_line = ownterm_provider::settings_line_with_keys(
            &form.provider,
            &form.model,
            &session_pin,
            &stored_keys,
        );
        let session_editor =
            single_line_editor("e.g. anthropic/claude-sonnet-4-6", &session_pin, false, ctx);

        ctx.subscribe_to_model(&Appearance::handle(ctx), |me, _, event, ctx| {
            if let AppearanceEvent::ThemeChanged = event {
                me.update_editor_text_colors(ctx);
            }
        });

        let fetch_models_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Fetch models", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::FetchModels);
                })
        });
        let test_connection_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Test connection", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::TestConnection);
                })
        });
        let clear_key_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Clear Keychain key", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::ClearKeychainKey);
                })
        });
        let save_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Save provider", PrimaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::Save);
                })
        });

        Self {
            provider_dropdown,
            model_dropdown,
            model_editor,
            base_url_editor,
            api_key_editor,
            api_key_env_editor,
            fetch_models_button,
            test_connection_button,
            clear_key_button,
            save_button,
            session_editor,
            provider,
            model,
            fetched_models,
            fetch_generation: 0,
            custom_model,
            has_keychain_key,
            auto_line,
            notice,
        }
    }

    fn update_editor_text_colors(&self, ctx: &mut ViewContext<Self>) {
        let text_colors = super::editor_text_colors(Appearance::as_ref(ctx));
        for editor in [
            &self.model_editor,
            &self.base_url_editor,
            &self.api_key_editor,
            &self.api_key_env_editor,
            &self.session_editor,
        ] {
            let colors = text_colors.clone();
            editor.update(ctx, move |editor, ctx| {
                editor.set_text_colors(colors, ctx);
            });
        }
    }

    fn retarget_base_url(&self, next_provider: &str, ctx: &mut ViewContext<Self>) {
        let previous = ownterm_provider::find_preset(&self.provider)
            .and_then(|preset| preset.default_base_url)
            .unwrap_or("");
        let current = self.base_url_editor.as_ref(ctx).buffer_text(ctx);
        let placeholder = base_url_placeholder(next_provider);
        self.base_url_editor.update(ctx, |editor, ctx| {
            editor.set_placeholder_text(placeholder, ctx);
            if current.trim().is_empty() || current.trim() == previous {
                let next = ownterm_provider::find_preset(next_provider)
                    .and_then(|preset| preset.default_base_url)
                    .unwrap_or("");
                editor.set_buffer_text(next, ctx);
            }
        });
    }

    fn sync_model_dropdown(&mut self, ctx: &mut ViewContext<Self>) {
        let lookup = if self.custom_model {
            ""
        } else {
            self.model.as_str()
        };
        let (items, selected) = model_dropdown_items(&self.provider, lookup, &self.fetched_models);
        self.custom_model = selected + 1 == items.len();
        self.model_dropdown.update(ctx, |dropdown, ctx| {
            dropdown.set_items(items, ctx);
            dropdown.set_selected_by_index(selected, ctx);
        });
    }

    fn resolved_key_for_provider(&self, app: &AppContext) -> Option<(String, String)> {
        let env_name = self.api_key_env_editor.as_ref(app).buffer_text(app);
        let env_name = env_name.trim();
        if let Some((var_name, value)) = ownterm_provider::resolve_provider_env_key(
            &self.provider,
            (!env_name.is_empty()).then_some(env_name),
        ) {
            return Some((format!("env:{var_name}"), value));
        }
        let entered = self.api_key_editor.as_ref(app).buffer_text(app);
        let entered = entered.trim();
        if !entered.is_empty() {
            return Some(("form".to_owned(), entered.to_owned()));
        }
        let canonical = ownterm_provider::find_preset(&self.provider)
            .map(|preset| preset.id)
            .unwrap_or(self.provider.as_str());
        if let Some(value) = load_ownterm_provider_keys(app)
            .get(canonical)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
        {
            return Some(("Keychain".to_owned(), value));
        }
        let manager_keys = ApiKeyManager::as_ref(app).keys();
        let fallback = match canonical {
            "anthropic" => manager_keys.anthropic.as_deref(),
            "openai" => manager_keys.openai.as_deref(),
            "gemini" => manager_keys.google.as_deref(),
            "openrouter" => manager_keys.open_router.as_deref(),
            _ => None,
        };
        fallback
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(|value| ("Custom Inference".to_owned(), value))
    }

    fn render_status_badges(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let preset = ownterm_provider::find_preset(&self.provider);
        let protocol = preset
            .map(|preset| preset.protocol)
            .unwrap_or(ApiProtocol::OpenAiChatCompletions);
        let is_local = preset.is_some_and(|preset| preset.is_local);

        let protocol_badge = status_pill(
            appearance,
            protocol.display_name(),
            internal_colors::fg_overlay_1(theme),
            theme.sub_text_color(theme.surface_1()).into_solid(),
        );

        let (cred_label, cred_ok) = match self.resolved_key_for_provider(app) {
            Some((source, value)) if source.starts_with("env:") => {
                let var = source.trim_start_matches("env:");
                if protocol == ApiProtocol::AnthropicMessages
                    && ownterm_provider::is_claude_oauth_token(&value)
                {
                    (format!("Claude OAuth token ({var})"), true)
                } else {
                    (format!("Detected in {var}"), true)
                }
            }
            Some((source, value)) => {
                if protocol == ApiProtocol::AnthropicMessages
                    && ownterm_provider::is_claude_oauth_token(&value)
                {
                    (format!("Claude OAuth token ({source})"), true)
                } else {
                    (format!("API key ready ({source})"), true)
                }
            }
            None if is_local || !preset.is_some_and(|p| p.requires_api_key) => {
                ("Local / no API key required".to_owned(), true)
            }
            None => ("API key / token required".to_owned(), false),
        };

        let cred_badge = status_pill(
            appearance,
            &cred_label,
            internal_colors::fg_overlay_1(theme),
            if cred_ok {
                theme.accent().into_solid()
            } else {
                theme.ui_warning_color()
            },
        );

        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.)
                .with_child(protocol_badge)
                .with_child(cred_badge)
                .finish(),
        )
        .with_margin_bottom(14.)
        .finish()
    }
}

impl Entity for OwnTermProviderFormView {
    type Event = ();
}

impl View for OwnTermProviderFormView {
    fn ui_name() -> &'static str {
        "OwnTermProviderFormView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let preset = ownterm_provider::find_preset(&self.provider);
        let is_anthropic = matches!(
            preset.map(|p| p.protocol),
            Some(ApiProtocol::AnthropicMessages)
        );
        let is_local = preset.is_some_and(|p| p.is_local);

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(14.);

        column.add_child(self.render_status_badges(appearance, app));

        // Provider
        column.add_child(field_group(
            appearance,
            "Provider",
            Some(
                "Choose an external cloud provider (Anthropic Claude, OpenAI, Google Gemini, OpenRouter, xAI, Groq, DeepSeek, Mistral, Azure) or a local server (Ollama, LM Studio, llama.cpp, vLLM, MLX).",
            ),
            ChildView::new(&self.provider_dropdown).finish(),
        ));

        // Model + Fetch models
        let model_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.)
            .with_child(ChildView::new(&self.model_dropdown).finish())
            .with_child(ChildView::new(&self.fetch_models_button).finish())
            .finish();
        column.add_child(field_group(
            appearance,
            "Model",
            Some(&self.auto_line),
            model_row,
        ));

        if self.custom_model {
            column.add_child(field_group(
                appearance,
                "Custom model ID",
                Some("Exact model slug expected by the provider (e.g. claude-sonnet-4-6, gpt-4.1, qwen3:8b)."),
                text_field(appearance, &self.model_editor),
            ));
        }

        // Base URL
        let base_url_hint = if self.provider == "azure" {
            "Full Azure deployment URL including ?api-version=... (or https://<resource>.openai.azure.com/openai/v1)."
        } else if is_local {
            "Localhost or private LAN HTTP URL (e.g. http://127.0.0.1:11434/v1 or http://192.168.1.50:11434/v1)."
        } else {
            "Leave at the default or point to any compatible HTTPS proxy / gateway."
        };
        column.add_child(field_group(
            appearance,
            "Base URL",
            Some(base_url_hint),
            text_field(appearance, &self.base_url_editor),
        ));

        // API key / Claude token
        let api_key_label = if is_anthropic {
            "API key or Claude token (stored in Keychain)"
        } else if is_local {
            "API key (optional for local servers)"
        } else {
            "API key (stored in Keychain)"
        };
        let api_key_hint = if is_anthropic {
            if self.has_keychain_key {
                "Keychain token saved for this provider. Supports Anthropic API keys (sk-ant-api...) and Claude OAuth / setup tokens (sk-ant-oat...). Never written to provider.env."
            } else {
                "Paste an Anthropic API key (sk-ant-api...) or a Claude OAuth / setup token (sk-ant-oat...). Stored in Keychain, never written to provider.env."
            }
        } else if is_local {
            "Optional. Only needed if your local or LAN server requires a Bearer token."
        } else if self.has_keychain_key {
            "Keychain key is saved for this provider. Enter a new value to replace it. Never written to provider.env."
        } else {
            "Saved in OS Keychain so OwnTerm works from Finder/Dock without shell environment variables. Never written to provider.env."
        };
        column.add_child(field_group(
            appearance,
            api_key_label,
            Some(api_key_hint),
            text_field(appearance, &self.api_key_editor),
        ));

        // API key environment variable
        let env_hint = preset
            .filter(|p| !p.standard_env_vars.is_empty())
            .map(|p| {
                format!(
                    "Overrides Keychain when set. Standard variables also detected automatically: {}.",
                    p.standard_env_vars.join(", ")
                )
            })
            .unwrap_or_else(|| {
                "Overrides Keychain when set in the environment. provider.env stores only this variable name."
                    .to_owned()
            });
        column.add_child(field_group(
            appearance,
            "API key environment variable",
            Some(&env_hint),
            text_field(appearance, &self.api_key_env_editor),
        ));

        // Session pin
        column.add_child(field_group(
            appearance,
            "Session model override (optional)",
            Some("Pin a specific provider/model for this session (e.g. anthropic/claude-sonnet-4-6). Leave empty to follow the default above."),
            text_field(appearance, &self.session_editor),
        ));

        // Actions row
        let mut actions_row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.);
        actions_row.add_child(ChildView::new(&self.save_button).finish());
        actions_row.add_child(ChildView::new(&self.test_connection_button).finish());
        if self.has_keychain_key {
            actions_row.add_child(ChildView::new(&self.clear_key_button).finish());
        }
        column.add_child(
            Container::new(actions_row.finish())
                .with_margin_top(4.)
                .finish(),
        );

        if let Some(notice) = &self.notice {
            let (text, error) = match notice {
                FormNotice::Saved(text) => (text.as_str(), false),
                FormNotice::Error(text) => (text.as_str(), true),
            };
            column.add_child(notice_banner(appearance, text, error));
        }

        let card = Container::new(column.finish())
            .with_uniform_padding(20.)
            .with_background(theme.surface_1())
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
            .with_margin_bottom(16.)
            .finish();

        // Render dropdown popups at the outermost Stack level so they paint above sibling fields.
        let mut outer_stack = Stack::new().with_child(card);
        if let Some((popup, positioning)) =
            self.provider_dropdown.as_ref(app).render_menu_as_overlay()
        {
            outer_stack.add_positioned_overlay_child(popup, positioning);
        }
        if let Some((popup, positioning)) = self.model_dropdown.as_ref(app).render_menu_as_overlay()
        {
            outer_stack.add_positioned_overlay_child(popup, positioning);
        }
        outer_stack.finish()
    }
}

impl TypedActionView for OwnTermProviderFormView {
    type Action = OwnTermProviderAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            OwnTermProviderAction::SelectProvider(provider) => {
                self.retarget_base_url(provider, ctx);
                self.provider = provider.clone();
                self.fetched_models = ownterm_provider::cached_models(&self.provider);
                let choices = if self.fetched_models.is_empty() {
                    ownterm_provider::available_models(&self.provider)
                } else {
                    self.fetched_models.clone()
                };
                if self.model != ownterm_provider::AUTO_MODEL
                    && (!self.custom_model || self.model.trim().is_empty())
                    && !choices.iter().any(|id| id == &self.model)
                {
                    match choices.first() {
                        Some(first) => {
                            self.model = first.clone();
                            self.custom_model = false;
                        }
                        None => {
                            self.model.clear();
                            self.custom_model = true;
                        }
                    }
                }
                self.sync_model_dropdown(ctx);
                self.refresh_keychain_state(ctx);
                self.refresh_auto_line(ctx);
                self.notice = None;
            }
            OwnTermProviderAction::SelectModel(model) => {
                self.model = model.clone();
                self.custom_model = false;
                self.refresh_auto_line(ctx);
                self.notice = None;
            }
            OwnTermProviderAction::SelectCustomModel => {
                self.custom_model = true;
                let custom = self.model_editor.as_ref(ctx).buffer_text(ctx);
                let trimmed = custom.trim();
                self.model = if trimmed.eq_ignore_ascii_case(ownterm_provider::AUTO_MODEL) {
                    String::new()
                } else {
                    trimmed.to_owned()
                };
                self.refresh_auto_line(ctx);
                self.notice = None;
            }
            OwnTermProviderAction::FetchModels => {
                self.fetch_models(false, ctx);
            }
            OwnTermProviderAction::TestConnection => {
                self.fetch_models(true, ctx);
            }
            OwnTermProviderAction::ClearKeychainKey => {
                match remove_ownterm_provider_key(&self.provider, ctx) {
                    Ok(()) => {
                        self.refresh_keychain_state(ctx);
                        LLMPreferences::handle(ctx).update(ctx, |prefs, ctx| {
                            prefs.refresh_ownterm_models(ctx);
                        });
                        self.notice = Some(FormNotice::Saved(format!(
                            "Removed Keychain credential for {}.",
                            self.provider
                        )));
                    }
                    Err(message) => self.notice = Some(FormNotice::Error(message)),
                }
            }
            OwnTermProviderAction::Save => self.save(ctx),
        }
        self.refresh_auto_line(ctx);
        ctx.notify();
    }
}

impl OwnTermProviderFormView {
    fn save(&mut self, ctx: &mut ViewContext<Self>) {
        let model = if self.custom_model {
            self.model_editor.as_ref(ctx).buffer_text(ctx)
        } else {
            self.model.clone()
        };
        let session_pin = self.session_editor.as_ref(ctx).buffer_text(ctx);
        let form = ProviderForm {
            provider: self.provider.clone(),
            model,
            base_url: self.base_url_editor.as_ref(ctx).buffer_text(ctx),
            api_key_env: self.api_key_env_editor.as_ref(ctx).buffer_text(ctx),
        };
        if let Err(message) = ownterm_provider::normalize_pin(session_pin.trim()) {
            self.notice = Some(FormNotice::Error(message));
            return;
        }
        let path = match ownterm_provider::default_provider_file_path() {
            Ok(path) => path,
            Err(err) => {
                self.notice = Some(FormNotice::Error(err.to_string()));
                return;
            }
        };
        match ownterm_provider::save_provider_form(&path, &form) {
            Ok(()) => {
                if let Err(message) = ownterm_provider::write_session_pin(session_pin.trim()) {
                    self.notice = Some(FormNotice::Error(message));
                    return;
                }
                let entered_key = self.api_key_editor.as_ref(ctx).buffer_text(ctx);
                let entered_key = entered_key.trim().to_owned();
                if !entered_key.is_empty() {
                    if let Err(message) =
                        save_ownterm_provider_key(&self.provider, &entered_key, ctx)
                    {
                        self.notice = Some(FormNotice::Error(message));
                        return;
                    }
                    self.refresh_keychain_state(ctx);
                }
                self.model = form.model.trim().to_owned();
                LLMPreferences::handle(ctx).update(ctx, |prefs, ctx| {
                    prefs.refresh_ownterm_models(ctx);
                });
                let env_name = form.api_key_env.trim();
                let key_note = if !entered_key.is_empty() {
                    if ownterm_provider::is_claude_oauth_token(&entered_key) {
                        "Claude OAuth token saved in Keychain (never written to provider.env)."
                    } else {
                        "API key saved in Keychain (never written to provider.env)."
                    }
                } else if self.has_keychain_key {
                    "Using Keychain credential (or environment override)."
                } else {
                    "Credentials stay in environment variables or Keychain."
                };
                self.notice = Some(FormNotice::Saved(format!(
                    "Saved {}. {key_note} ({env_name})",
                    path.display()
                )));
            }
            Err(message) => self.notice = Some(FormNotice::Error(message)),
        }
    }

    fn refresh_keychain_state(&mut self, ctx: &mut ViewContext<Self>) {
        let canonical = ownterm_provider::find_preset(&self.provider)
            .map(|preset| preset.id)
            .unwrap_or(self.provider.as_str());
        self.has_keychain_key = load_ownterm_provider_keys(ctx)
            .get(canonical)
            .is_some_and(|key| !key.trim().is_empty());
        let placeholder = api_key_placeholder(&self.provider, self.has_keychain_key);
        self.api_key_editor.update(ctx, |editor, ctx| {
            editor.set_buffer_text("", ctx);
            editor.set_placeholder_text(placeholder, ctx);
        });
    }

    fn fetch_models(&mut self, test_only: bool, ctx: &mut ViewContext<Self>) {
        let base_url = self.base_url_editor.as_ref(ctx).buffer_text(ctx);
        let base_url_opt = (!base_url.trim().is_empty()).then_some(base_url.trim());
        let url = match ownterm_provider::models_list_url_for_provider(&self.provider, base_url_opt)
        {
            Ok(url) => url,
            Err(err) => {
                self.notice = Some(FormNotice::Error(err.to_string()));
                return;
            }
        };
        let preset = ownterm_provider::find_preset(&self.provider);
        let protocol = preset
            .map(|preset| preset.protocol)
            .unwrap_or(ApiProtocol::OpenAiChatCompletions);
        let api_key = self.resolved_key_for_provider(ctx).map(|(_, value)| value);
        let headers = ownterm_provider::request_headers_for(
            &self.provider,
            protocol,
            &url,
            api_key.as_deref(),
        );
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        let expected_provider = self.provider.clone();
        self.notice = Some(FormNotice::Saved(if test_only {
            format!("Testing connection to {url}...")
        } else {
            format!("Fetching models from {url}...")
        }));
        let url_for_notice = url.clone();
        let _ = ctx.spawn(
            async move {
                let client = http_client::Client::new_external();
                let mut req = client.get(url.clone());
                for (name, value) in headers {
                    req = req.header(name, value);
                }
                let response = req
                    .timeout(std::time::Duration::from_secs(10))
                    .send()
                    .await
                    .map_err(|err| format!("Couldn't reach {url}: {err}"))?;
                let status = response.status();
                if !status.is_success() {
                    let body = response.text().await.unwrap_or_default();
                    let detail = body.trim();
                    return if detail.is_empty() {
                        Err(format!("{url} returned HTTP {status}"))
                    } else {
                        let snippet: String = detail.chars().take(180).collect();
                        Err(format!("{url} returned HTTP {status}: {snippet}"))
                    };
                }
                let body = response
                    .text()
                    .await
                    .map_err(|err| format!("Couldn't read {url}: {err}"))?;
                ownterm_provider::parse_model_ids(&body).map_err(|err| err.to_string())
            },
            move |view, result, ctx| {
                if view.provider != expected_provider || view.fetch_generation != generation {
                    return;
                }
                match result {
                    Ok(ids) if ids.is_empty() => {
                        view.notice = Some(FormNotice::Error(format!(
                            "Connected to {url_for_notice}, but it returned no models."
                        )));
                    }
                    Ok(ids) => {
                        let count = ids.len();
                        if let Err(err) =
                            ownterm_provider::store_cached_models(&expected_provider, &ids)
                        {
                            view.notice = Some(FormNotice::Error(format!(
                                "Fetched {count} model(s) but couldn't cache them: {err}"
                            )));
                            return;
                        }
                        view.fetched_models = ids;
                        if !test_only
                            && view.model != ownterm_provider::AUTO_MODEL
                            && !view.fetched_models.iter().any(|id| id == &view.model)
                            && let Some(first) = view.fetched_models.first()
                        {
                            view.model = first.clone();
                            view.custom_model = false;
                        }
                        view.sync_model_dropdown(ctx);
                        LLMPreferences::handle(ctx).update(ctx, |prefs, ctx| {
                            prefs.refresh_ownterm_models(ctx);
                        });
                        view.notice = Some(FormNotice::Saved(if test_only {
                            format!(
                                "Connection verified ({url_for_notice}): {count} model(s) available."
                            )
                        } else {
                            format!(
                                "Loaded {count} model(s) from {url_for_notice}. Agent picker updated."
                            )
                        }));
                    }
                    Err(message) => {
                        view.notice = Some(FormNotice::Error(message));
                    }
                }
                ctx.notify();
            },
        );
    }

    fn refresh_auto_line(&mut self, ctx: &mut ViewContext<Self>) {
        let session_pin = self.session_editor.as_ref(ctx).buffer_text(ctx);
        let stored_keys = load_ownterm_provider_keys(ctx);
        self.auto_line = ownterm_provider::settings_line_with_keys(
            &self.provider,
            &self.model,
            session_pin.trim(),
            &stored_keys,
        );
    }
}

fn loaded_form() -> (ProviderForm, Option<FormNotice>) {
    let Ok(path) = ownterm_provider::default_provider_file_path() else {
        return (ProviderForm::default(), None);
    };
    match ownterm_provider::load_provider_form(&path) {
        Ok(Some(form)) => (form, None),
        Ok(None) => (ProviderForm::default(), None),
        Err(message) => (ProviderForm::default(), Some(FormNotice::Error(message))),
    }
}

fn base_url_placeholder(provider: &str) -> &'static str {
    match ownterm_provider::find_preset(provider).map(|preset| preset.id) {
        Some("anthropic") | Some("anthropic-compatible") => "https://api.anthropic.com/v1",
        Some("azure") => {
            "https://<resource>.openai.azure.com/openai/deployments/<name>/chat/completions?api-version=2024-10-21"
        }
        Some("ollama") => "http://127.0.0.1:11434/v1",
        Some("lmstudio") => "http://127.0.0.1:1234/v1",
        _ => "https://api.example.com/v1 or http://127.0.0.1:11434/v1",
    }
}

fn api_key_placeholder(provider: &str, has_keychain_key: bool) -> &'static str {
    let is_anthropic = matches!(
        ownterm_provider::find_preset(provider).map(|preset| preset.protocol),
        Some(ApiProtocol::AnthropicMessages)
    );
    if has_keychain_key {
        if is_anthropic {
            "Saved in Keychain (paste a new sk-ant-api... or sk-ant-oat... token to replace)"
        } else {
            "Saved in Keychain (enter a new key to replace)"
        }
    } else if is_anthropic {
        "Paste sk-ant-api... key or sk-ant-oat... Claude OAuth token"
    } else if ownterm_provider::find_preset(provider).is_some_and(|preset| preset.is_local) {
        "Optional for local servers"
    } else {
        "Paste API key to save in Keychain"
    }
}

fn model_dropdown_items(
    provider: &str,
    model: &str,
    fetched: &[String],
) -> (Vec<DropdownItem<OwnTermProviderAction>>, usize) {
    let models: Vec<String> = if !fetched.is_empty() {
        fetched.to_vec()
    } else {
        ownterm_provider::available_models(provider)
    };
    let mut items = vec![DropdownItem::new(
        "Auto (local cost router)",
        OwnTermProviderAction::SelectModel(ownterm_provider::AUTO_MODEL.to_owned()),
    )];
    items.extend(
        models.iter().map(|id| {
            DropdownItem::new(id.as_str(), OwnTermProviderAction::SelectModel(id.clone()))
        }),
    );
    items.push(DropdownItem::new(
        "Custom model ID…",
        OwnTermProviderAction::SelectCustomModel,
    ));
    let selected = if model == ownterm_provider::AUTO_MODEL {
        0
    } else {
        models
            .iter()
            .position(|id| id == model)
            .map(|index| index + 1)
            .unwrap_or(items.len() - 1)
    };
    (items, selected)
}

fn single_line_editor(
    placeholder: &str,
    text: &str,
    is_password: bool,
    ctx: &mut ViewContext<OwnTermProviderFormView>,
) -> ViewHandle<EditorView> {
    let placeholder = placeholder.to_owned();
    let text = text.to_owned();
    let appearance = Appearance::as_ref(ctx);
    let font_family = appearance.ui_font_family();
    let text_colors = super::editor_text_colors(appearance);
    ctx.add_typed_action_view(move |ctx| {
        let options = SingleLineEditorOptions {
            text: TextOptions {
                font_family_override: Some(font_family),
                text_colors_override: Some(text_colors.clone()),
                ..TextOptions::ui_font_size(Appearance::as_ref(ctx))
            },
            is_password,
            ..Default::default()
        };
        let mut editor = EditorView::single_line(options, ctx);
        editor.set_placeholder_text(&placeholder, ctx);
        if !text.is_empty() {
            editor.set_buffer_text(&text, ctx);
        }
        editor
    })
}

fn field_group(
    appearance: &Appearance,
    label: &str,
    helper: Option<&str>,
    control: Box<dyn Element>,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let mut group = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.)
        .with_child(
            Text::new_inline(
                label.to_owned(),
                appearance.ui_font_family(),
                FIELD_LABEL_FONT_SIZE,
            )
            .with_style(Properties::default().weight(Weight::Medium))
            .with_color(theme.active_ui_text_color().into())
            .finish(),
        );
    if let Some(helper) = helper
        && !helper.trim().is_empty()
    {
        group.add_child(
            Text::new(
                helper.to_owned(),
                appearance.ui_font_family(),
                HELPER_TEXT_FONT_SIZE,
            )
            .with_color(blended_colors::text_sub(theme, theme.surface_1()))
            .finish(),
        );
    }
    group.add_child(control);
    group.finish()
}

fn text_field(appearance: &Appearance, editor: &ViewHandle<EditorView>) -> Box<dyn Element> {
    let theme = appearance.theme();
    appearance
        .ui_builder()
        .text_input(editor.clone())
        .with_style(UiComponentStyles {
            padding: Some(Coords {
                top: 10.,
                bottom: 10.,
                left: 12.,
                right: 12.,
            }),
            background: Some(theme.surface_2().into()),
            ..Default::default()
        })
        .build()
        .finish()
}

fn status_pill(
    appearance: &Appearance,
    label: &str,
    background: warp_core::ui::theme::Fill,
    text_color: pathfinder_color::ColorU,
) -> Box<dyn Element> {
    Container::new(
        Text::new_inline(label.to_owned(), appearance.ui_font_family(), 11.)
            .with_style(Properties::default().weight(Weight::Medium))
            .with_color(text_color)
            .finish(),
    )
    .with_horizontal_padding(10.)
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(appearance.theme().outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.)))
    .finish()
}

fn notice_banner(appearance: &Appearance, text: &str, error: bool) -> Box<dyn Element> {
    let theme = appearance.theme();
    let text_color = if error {
        theme.ui_warning_color()
    } else {
        theme.active_ui_text_color().into()
    };
    let border_fill = if error {
        theme.ui_warning_color().into()
    } else {
        theme.outline()
    };
    Container::new(
        Shrinkable::new(
            1.,
            Text::new(text.to_owned(), appearance.ui_font_family(), 12.)
                .with_color(text_color)
                .finish(),
        )
        .finish(),
    )
    .with_horizontal_padding(12.)
    .with_vertical_padding(10.)
    .with_background(internal_colors::fg_overlay_1(theme))
    .with_border(Border::all(1.).with_border_fill(border_fill))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .with_margin_top(4.)
    .finish()
}
