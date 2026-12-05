//! OSS Settings form that writes `~/.ownterm/provider.env`.
//!
//! `provider.env` never stores an API key. When a key is entered here, it is saved in the
//! operating system's secure storage (macOS Keychain) so the desktop app works even when
//! launched from Finder or the Dock without shell environment variables.

use std::collections::HashMap;

use ownterm_provider::{ProviderForm, model_choices};
use warpui::elements::{ChildView, ConstrainedBox, Container, Flex, ParentElement, Text};
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{
    AppContext, Element, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};
use warpui_extras::secure_storage::AppContextExt as _;

use crate::appearance::Appearance;
use crate::editor::{EditorView, SingleLineEditorOptions, TextOptions};
use crate::view_components::action_button::{
    ActionButton, ButtonSize, PrimaryTheme, SecondaryTheme,
};
use crate::view_components::{Dropdown, DropdownItem};

const OWNTERM_PROVIDER_KEYS_STORAGE_KEY: &str = "OwnTermProviderApiKeys";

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
    keys.insert(provider.to_ascii_lowercase(), api_key.trim().to_owned());
    let serialized = serde_json::to_string(&keys).map_err(|err| err.to_string())?;
    ctx.secure_storage()
        .write_value_with_owner_only_fallback(OWNTERM_PROVIDER_KEYS_STORAGE_KEY, &serialized)
        .map_err(|err| format!("Couldn't save API key to Keychain: {err}"))
}

fn remove_ownterm_provider_key(provider: &str, ctx: &AppContext) -> Result<(), String> {
    let mut keys = load_ownterm_provider_keys(ctx);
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
        let choices = model_choices(&form.provider);
        let custom_model = form.model != ownterm_provider::AUTO_MODEL
            && !choices.iter().any(|id| *id == form.model);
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
                dropdown.set_top_bar_max_width(280.);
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

        let model = form.model.clone();
        let model_dropdown = ctx.add_typed_action_view({
            let provider = provider.clone();
            let model = model.clone();
            move |ctx| {
                let mut dropdown = Dropdown::new(ctx);
                dropdown.set_top_bar_max_width(280.);
                let (items, selected) = model_dropdown_items(&provider, &model, &[]);
                dropdown.set_items(items, ctx);
                dropdown.set_selected_by_index(selected, ctx);
                dropdown
            }
        });

        let model_editor = single_line_editor("Model id", &form.model, false, ctx);
        let base_url_editor =
            single_line_editor("https://example.com/v1", &displayed_base_url, false, ctx);
        let stored_keys = load_ownterm_provider_keys(ctx);
        let has_keychain_key = stored_keys
            .get(&provider.to_ascii_lowercase())
            .is_some_and(|key| !key.trim().is_empty());
        let api_key_editor = single_line_editor(
            if has_keychain_key {
                "Saved in Keychain (enter a new key to replace)"
            } else {
                "Optional: paste API key to save in Keychain"
            },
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
        let session_editor = single_line_editor("provider/model", &session_pin, false, ctx);
        let fetch_models_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Fetch models", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::FetchModels);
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
            clear_key_button,
            save_button,
            session_editor,
            provider,
            model,
            fetched_models: Vec::new(),
            fetch_generation: 0,
            custom_model,
            has_keychain_key,
            auto_line,
            notice,
        }
    }

    fn retarget_base_url(&self, next_provider: &str, ctx: &mut ViewContext<Self>) {
        let previous = ownterm_provider::find_preset(&self.provider)
            .and_then(|preset| preset.default_base_url)
            .unwrap_or("");
        let current = self.base_url_editor.as_ref(ctx).buffer_text(ctx);
        if current.trim().is_empty() || current.trim() == previous {
            let next = ownterm_provider::find_preset(next_provider)
                .and_then(|preset| preset.default_base_url)
                .unwrap_or("");
            self.base_url_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text(next, ctx);
            });
        }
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
        let mut column = Flex::column();
        column.add_child(field_label(appearance, "Provider"));
        column.add_child(ChildView::new(&self.provider_dropdown).finish());
        column.add_child(field_label(appearance, "Model"));
        let mut model_row = Flex::row();
        model_row.add_child(ChildView::new(&self.model_dropdown).finish());
        model_row.add_child(
            Container::new(ChildView::new(&self.fetch_models_button).finish())
                .with_margin_left(8.)
                .finish(),
        );
        column.add_child(model_row.finish());
        if self.custom_model {
            column.add_child(field_label(appearance, "Custom model id"));
            column.add_child(text_field(appearance, &self.model_editor));
        }
        column.add_child(notice_line(appearance, &self.auto_line, false));
        column.add_child(field_label(
            appearance,
            "Session model. Empty follows the default. Auto clears the pin.",
        ));
        column.add_child(text_field(appearance, &self.session_editor));
        column.add_child(field_label(appearance, "Base URL"));
        column.add_child(text_field(appearance, &self.base_url_editor));
        column.add_child(field_label(appearance, "API key (stored in Keychain)"));
        column.add_child(field_label(
            appearance,
            if self.has_keychain_key {
                "Keychain key is saved for this provider. Never written to provider.env."
            } else {
                "Optional for desktop launches without shell env. Never written to provider.env."
            },
        ));
        column.add_child(text_field(appearance, &self.api_key_editor));
        column.add_child(field_label(appearance, "API key environment variable"));
        column.add_child(field_label(
            appearance,
            "Overrides Keychain when set in the environment. The file stores only this name.",
        ));
        column.add_child(text_field(appearance, &self.api_key_env_editor));
        let mut actions_row = Flex::row();
        actions_row.add_child(ChildView::new(&self.save_button).finish());
        if self.has_keychain_key {
            actions_row.add_child(
                Container::new(ChildView::new(&self.clear_key_button).finish())
                    .with_margin_left(8.)
                    .finish(),
            );
        }
        column.add_child(
            Container::new(actions_row.finish())
                .with_margin_top(12.)
                .finish(),
        );
        if let Some(notice) = &self.notice {
            let (text, error) = match notice {
                FormNotice::Saved(text) => (text.as_str(), false),
                FormNotice::Error(text) => (text.as_str(), true),
            };
            column.add_child(notice_line(appearance, text, error));
        }
        column.finish()
    }
}

impl TypedActionView for OwnTermProviderFormView {
    type Action = OwnTermProviderAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            OwnTermProviderAction::SelectProvider(provider) => {
                self.retarget_base_url(provider, ctx);
                self.provider = provider.clone();
                self.fetched_models.clear();
                let choices = model_choices(&self.provider);
                if self.model != ownterm_provider::AUTO_MODEL
                    && !self.custom_model
                    && !choices.iter().any(|id| *id == self.model)
                {
                    match choices.first() {
                        Some(first) => self.model = (*first).to_owned(),
                        None => {
                            self.model.clear();
                            self.custom_model = true;
                        }
                    }
                }
                self.sync_model_dropdown(ctx);
                self.refresh_keychain_state(ctx);
                self.notice = None;
            }
            OwnTermProviderAction::SelectModel(model) => {
                self.model = model.clone();
                self.custom_model = false;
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
                self.notice = None;
            }
            OwnTermProviderAction::FetchModels => {
                self.fetch_models(ctx);
            }
            OwnTermProviderAction::ClearKeychainKey => {
                match remove_ownterm_provider_key(&self.provider, ctx) {
                    Ok(()) => {
                        self.refresh_keychain_state(ctx);
                        self.notice = Some(FormNotice::Saved(format!(
                            "Removed Keychain API key for {}.",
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
                let env_name = form.api_key_env.trim();
                let key_note = if !entered_key.is_empty() {
                    "API key saved in Keychain (never written to provider.env)."
                } else if self.has_keychain_key {
                    "Using Keychain API key (or env override)."
                } else {
                    "The API key stays in the environment variable."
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
        self.has_keychain_key = load_ownterm_provider_keys(ctx)
            .get(&self.provider.to_ascii_lowercase())
            .is_some_and(|key| !key.trim().is_empty());
        let placeholder = if self.has_keychain_key {
            "Saved in Keychain (enter a new key to replace)"
        } else {
            "Optional: paste API key to save in Keychain"
        };
        self.api_key_editor.update(ctx, |editor, ctx| {
            editor.set_buffer_text("", ctx);
            editor.set_placeholder_text(placeholder, ctx);
        });
    }

    fn fetch_models(&mut self, ctx: &mut ViewContext<Self>) {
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
        let env_name = self.api_key_env_editor.as_ref(ctx).buffer_text(ctx);
        let env_name = env_name.trim();
        let env_key = if env_name.is_empty() {
            std::env::var(ownterm_provider::ENV_API_KEY).ok()
        } else {
            std::env::var(env_name).ok()
        }
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            std::env::var(ownterm_provider::provider_api_key_env(&self.provider))
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        });
        let entered_key = self.api_key_editor.as_ref(ctx).buffer_text(ctx);
        let api_key = env_key
            .or_else(|| (!entered_key.trim().is_empty()).then(|| entered_key.trim().to_owned()))
            .or_else(|| {
                load_ownterm_provider_keys(ctx)
                    .get(&self.provider.to_ascii_lowercase())
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
            });
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        let expected_provider = self.provider.clone();
        self.notice = Some(FormNotice::Saved(format!("Fetching {url}...")));
        let url_for_notice = url.clone();
        let _ = ctx.spawn(
            async move {
                let client = http_client::Client::new_external();
                let mut req = client.get(url.clone());
                if let Some(key) = api_key {
                    req = req.bearer_auth(key);
                }
                let response = req
                    .timeout(std::time::Duration::from_secs(10))
                    .send()
                    .await
                    .map_err(|err| format!("Couldn't reach {url}: {err}"))?;
                if !response.status().is_success() {
                    return Err(format!("{url} returned HTTP {}", response.status()));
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
                            "{url_for_notice} returned no models."
                        )));
                    }
                    Ok(ids) => {
                        let count = ids.len();
                        view.fetched_models = ids;
                        if view.model != ownterm_provider::AUTO_MODEL
                            && !view.fetched_models.iter().any(|id| id == &view.model)
                            && let Some(first) = view.fetched_models.first()
                        {
                            view.model = first.clone();
                            view.custom_model = false;
                        }
                        view.sync_model_dropdown(ctx);
                        view.notice = Some(FormNotice::Saved(format!(
                            "Loaded {count} model(s) from {url_for_notice}."
                        )));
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

fn model_dropdown_items(
    provider: &str,
    model: &str,
    fetched: &[String],
) -> (Vec<DropdownItem<OwnTermProviderAction>>, usize) {
    let models: Vec<String> = if fetched.is_empty() {
        model_choices(provider)
            .iter()
            .map(|id| (*id).to_owned())
            .collect()
    } else {
        fetched.to_vec()
    };
    let mut items = vec![DropdownItem::new(
        "Auto",
        OwnTermProviderAction::SelectModel(ownterm_provider::AUTO_MODEL.to_owned()),
    )];
    items.extend(
        models.iter().map(|id| {
            DropdownItem::new(id.as_str(), OwnTermProviderAction::SelectModel(id.clone()))
        }),
    );
    items.push(DropdownItem::new(
        "Custom",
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
    ctx.add_typed_action_view(move |ctx| {
        let appearance = Appearance::handle(ctx);
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_font_size(appearance.as_ref(ctx)),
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

fn field_label(appearance: &Appearance, label: &'static str) -> Box<dyn Element> {
    Container::new(
        Text::new_inline(label, appearance.ui_font_family(), 13.)
            .with_color(
                appearance
                    .theme()
                    .sub_text_color(appearance.theme().surface_2())
                    .into_solid(),
            )
            .finish(),
    )
    .with_margin_top(8.)
    .with_margin_bottom(4.)
    .finish()
}

fn text_field(appearance: &Appearance, editor: &ViewHandle<EditorView>) -> Box<dyn Element> {
    let theme = appearance.theme();
    appearance
        .ui_builder()
        .text_input(editor.clone())
        .with_style(UiComponentStyles {
            height: Some(30.),
            padding: Some(Coords::uniform(7.)),
            margin: Some(Coords::default().bottom(4.)),
            font_size: Some(appearance.ui_font_size()),
            background: Some(theme.surface_2().into()),
            ..Default::default()
        })
        .build()
        .finish()
}

fn notice_line(appearance: &Appearance, text: &str, error: bool) -> Box<dyn Element> {
    let color = if error {
        appearance.theme().ui_warning_color()
    } else {
        appearance
            .theme()
            .sub_text_color(appearance.theme().surface_2())
            .into_solid()
    };
    ConstrainedBox::new(
        Container::new(
            Text::new_inline(text.to_owned(), appearance.ui_font_family(), 13.)
                .with_color(color)
                .finish(),
        )
        .with_margin_top(8.)
        .finish(),
    )
    .with_max_width(420.)
    .finish()
}
