//! OSS Settings form that writes `~/.ownterm/provider.env`.
//!
//! `provider.env` never stores an API key. When a key or Claude token is entered here, it is saved
//! in the operating system's secure storage (macOS Keychain) so the desktop app works even when
//! launched from Finder or the Dock without shell environment variables.

use std::collections::HashMap;
use std::path::PathBuf;

use ai::api_keys::ApiKeyManager;
use ownterm_provider::{ApiProtocol, ModelCatalog, ProviderForm, profiles};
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
use warpui_extras::secure_storage::{AppContextExt as _, Error as StorageError};

use crate::ai::llms::LLMPreferences;
use crate::appearance::{Appearance, AppearanceEvent};
use crate::editor::{
    EditOrigin, EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions,
};
use crate::ui_components::blended_colors;
use crate::view_components::action_button::{
    ActionButton, ButtonSize, DangerPrimaryTheme, PrimaryTheme, SecondaryTheme,
};
use crate::view_components::dropdown::DropdownEvent;
use crate::view_components::{Dropdown, DropdownItem};
use crate::workspace::ActiveSession;

const OWNTERM_PROVIDER_KEYS_STORAGE_KEY: &str = "OwnTermProviderApiKeys";
const FIELD_LABEL_FONT_SIZE: f32 = 12.;
const HELPER_TEXT_FONT_SIZE: f32 = 12.;
const DROPDOWN_MAX_WIDTH: f32 = 340.;

const CREDENTIAL_STORE: &str = if cfg!(target_os = "macos") {
    "macOS Keychain"
} else if cfg!(windows) {
    "Windows DPAPI"
} else if cfg!(any(target_os = "linux", target_os = "freebsd")) {
    "Secret Service"
} else {
    "secure storage"
};

pub(crate) fn load_ownterm_provider_keys(app: &AppContext) -> HashMap<String, String> {
    read_provider_keys(app).unwrap_or_default()
}

fn read_provider_keys(app: &AppContext) -> Result<HashMap<String, String>, String> {
    decode_provider_keys(
        app.secure_storage()
            .read_value(OWNTERM_PROVIDER_KEYS_STORAGE_KEY),
    )
}

fn decode_provider_keys(
    raw: Result<String, StorageError>,
) -> Result<HashMap<String, String>, String> {
    match raw {
        Ok(value) => serde_json::from_str(&value).map_err(|_| {
            "Cannot decode stored provider keys. No credentials were changed.".to_owned()
        }),
        Err(StorageError::NotFound) => Ok(HashMap::new()),
        Err(_) => {
            Err("Cannot read secure storage. Unlock it or use an environment variable.".to_owned())
        }
    }
}

#[cfg(feature = "tui")]
pub(crate) fn stored_catalog_key(
    catalog: &ModelCatalog,
    app: &AppContext,
) -> Option<(String, String)> {
    catalog.resolve_key(None, |id| stored_key_by_id(id, app))
}

fn stored_key_by_id(canonical: &str, app: &AppContext) -> Option<(String, String)> {
    if let Some(value) = load_ownterm_provider_keys(app)
        .get(canonical)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
    {
        return Some((CREDENTIAL_STORE.to_owned(), value));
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

fn catalog_result_is_current(
    requested: &ModelCatalog,
    generation: u64,
    current: Option<&ModelCatalog>,
    current_generation: u64,
) -> bool {
    generation == current_generation && current == Some(requested)
}

fn catalog_choices(provider: &str, catalog: Option<&ModelCatalog>) -> (Vec<String>, String) {
    if let Some(snapshot) = catalog.and_then(ModelCatalog::snapshot) {
        (
            snapshot.ids,
            format!("Cached catalog · {} min ago", snapshot.age_seconds / 60),
        )
    } else {
        (
            ownterm_provider::suggested_models(provider)
                .iter()
                .map(|id| (*id).to_owned())
                .collect(),
            "Built-in suggestions".to_owned(),
        )
    }
}

fn save_ownterm_provider_key(
    provider: &str,
    api_key: &str,
    ctx: &AppContext,
) -> Result<(), String> {
    let mut keys = read_provider_keys(ctx)?;
    let canonical = ownterm_provider::find_preset(provider)
        .map(|preset| preset.id.to_owned())
        .unwrap_or_else(|| provider.to_ascii_lowercase());
    keys.insert(canonical, api_key.trim().to_owned());
    let serialized = serde_json::to_string(&keys).map_err(|err| err.to_string())?;
    ctx.secure_storage()
        .write_value_with_owner_only_fallback(OWNTERM_PROVIDER_KEYS_STORAGE_KEY, &serialized)
        .map_err(|_| "Cannot save the credential in secure storage.".to_owned())
}

fn remove_ownterm_provider_key(provider: &str, ctx: &AppContext) -> Result<(), String> {
    let mut keys = read_provider_keys(ctx)?;
    let canonical = ownterm_provider::find_preset(provider)
        .map(|preset| preset.id.to_owned())
        .unwrap_or_else(|| provider.to_ascii_lowercase());
    keys.remove(&canonical);
    keys.remove(&provider.to_ascii_lowercase());
    if keys.is_empty() {
        return match ctx
            .secure_storage()
            .remove_value(OWNTERM_PROVIDER_KEYS_STORAGE_KEY)
        {
            Ok(()) | Err(StorageError::NotFound) => Ok(()),
            Err(_) => Err("Cannot remove the credential from secure storage.".to_owned()),
        };
    }
    let serialized = serde_json::to_string(&keys).map_err(|err| err.to_string())?;
    ctx.secure_storage()
        .write_value_with_owner_only_fallback(OWNTERM_PROVIDER_KEYS_STORAGE_KEY, &serialized)
        .map_err(|_| "Cannot update credentials in secure storage.".to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OwnTermProviderAction {
    Profile(ProfileAction),
    SelectProvider(String),
    SelectModel(String),
    SelectCustomModel,
    FetchModels,
    TestConnection,
    TestInference,
    ConfirmInference,
    CancelInference,
    ClearKeychainKey,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileAction {
    Toggle,
    Select(String),
    Load,
    Create,
    Duplicate,
    Import,
    Delete,
    ConfirmDelete,
    CancelDelete,
    Validate,
}

struct ProfilePanel {
    open: bool,
    busy: bool,
    selected: Option<String>,
    delete_target: Option<String>,
    notice: Option<FormNotice>,
    dropdown: ViewHandle<Dropdown<OwnTermProviderAction>>,
    name: ViewHandle<EditorView>,
    path: ViewHandle<EditorView>,
    toggle: ViewHandle<ActionButton>,
    validate: ViewHandle<ActionButton>,
    create: ViewHandle<ActionButton>,
    duplicate: ViewHandle<ActionButton>,
    import: ViewHandle<ActionButton>,
    load: ViewHandle<ActionButton>,
    delete: ViewHandle<ActionButton>,
    confirm: ViewHandle<ActionButton>,
    cancel: ViewHandle<ActionButton>,
}

impl ProfilePanel {
    fn new(ctx: &mut ViewContext<OwnTermProviderFormView>) -> Self {
        let dropdown = ctx.add_typed_action_view(|ctx| {
            let mut dropdown = Dropdown::<OwnTermProviderAction>::new(ctx);
            dropdown.set_top_bar_max_width(DROPDOWN_MAX_WIDTH);
            dropdown.set_render_popup_externally(true, ctx);
            dropdown.set_match_menu_width_to_top_bar(true, ctx);
            dropdown
        });
        ctx.subscribe_to_view(&dropdown, |view, dropdown, event, ctx| {
            if matches!(event, DropdownEvent::Close)
                && let Some(OwnTermProviderAction::Profile(ProfileAction::Select(name))) =
                    dropdown.as_ref(ctx).selected_action()
            {
                view.handle_action(
                    &OwnTermProviderAction::Profile(ProfileAction::Select(name)),
                    ctx,
                );
            }
            ctx.notify();
        });
        let name = single_line_editor("New profile name", "", false, ctx);
        let path = single_line_editor("Absolute path to provider.env", "", false, ctx);
        let mut button = |label: &'static str, action: ProfileAction| {
            ctx.add_typed_action_view(move |_| {
                let button = if action == ProfileAction::ConfirmDelete {
                    ActionButton::new(label, DangerPrimaryTheme)
                } else {
                    ActionButton::new(label, SecondaryTheme)
                };
                button.with_size(ButtonSize::Small).on_click(move |ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::Profile(action.clone()));
                })
            })
        };
        Self {
            open: false,
            busy: false,
            selected: None,
            delete_target: None,
            notice: None,
            dropdown,
            name,
            path,
            toggle: button("Local profiles", ProfileAction::Toggle),
            validate: button("Validate offline", ProfileAction::Validate),
            create: button("Create from draft", ProfileAction::Create),
            duplicate: button("Duplicate selected", ProfileAction::Duplicate),
            import: button("Import file", ProfileAction::Import),
            load: button("Load draft", ProfileAction::Load),
            delete: button("Delete…", ProfileAction::Delete),
            confirm: button("Confirm deletion", ProfileAction::ConfirmDelete),
            cancel: button("Cancel", ProfileAction::CancelDelete),
        }
    }

    fn render(&self, appearance: &Appearance) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_spacing(8.)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let actions = |buttons: &[&ViewHandle<ActionButton>]| {
            let mut row = Flex::row().with_spacing(8.);
            for button in buttons {
                let child = ChildView::new(*button).finish();
                #[cfg(feature = "integration_tests")]
                let child = {
                    let tags = [
                        (&self.toggle, "ownterm-profiles-toggle"),
                        (&self.validate, "ownterm-profiles-validate"),
                        (&self.create, "ownterm-profiles-create"),
                        (&self.duplicate, "ownterm-profiles-duplicate"),
                        (&self.import, "ownterm-profiles-import"),
                        (&self.load, "ownterm-profiles-load"),
                        (&self.delete, "ownterm-profiles-delete"),
                        (&self.confirm, "ownterm-profiles-confirm"),
                        (&self.cancel, "ownterm-profiles-cancel"),
                    ];
                    let (_, tag) = tags
                        .into_iter()
                        .find(|(handle, _)| handle.id() == button.id())
                        .expect("profile action tag");
                    warpui::elements::SavePosition::new(child, tag).finish()
                };
                row.add_child(child);
            }
            row.finish()
        };
        column.add_child(actions(&[&self.toggle, &self.validate]));
        if self.open && !self.busy {
            if let Some(target) = &self.delete_target {
                column.add_child(field_group(
                    appearance,
                    &format!("Delete local profile “{target}”?"),
                    Some("The draft, active configuration and stored credentials stay unchanged."),
                    actions(&[&self.cancel, &self.confirm]),
                ));
            } else {
                if self.selected.is_some() {
                    column.add_child(field_group(
                        appearance, "Saved profile",
                        Some("Loading replaces the draft and clears the key field. Save provider to activate it."),
                        ChildView::new(&self.dropdown).finish(),
                    ));
                    column.add_child(actions(&[&self.load, &self.delete]));
                }
                column.add_child(field_group(
                    appearance, "New profile name",
                    Some("Templates keep the provider, model, URL and variable name. Keys and session overrides stay separate."),
                    {
                        let field = text_field(appearance, &self.name);
                        #[cfg(feature = "integration_tests")]
                        let field = warpui::elements::SavePosition::new(field, "ownterm-profiles-name").finish();
                        field
                    },
                ));
                column.add_child(if self.selected.is_some() {
                    actions(&[&self.create, &self.duplicate])
                } else {
                    actions(&[&self.create])
                });
                column.add_child(field_group(
                    appearance, "Import a local file", Some("Enter a new name above and the full path to a provider file without secrets."),
                    {
                        let field = text_field(appearance, &self.path);
                        #[cfg(feature = "integration_tests")]
                        let field = warpui::elements::SavePosition::new(field, "ownterm-profiles-path").finish();
                        field
                    },
                ));
                column.add_child(actions(&[&self.import]));
            }
        }
        if let Some(notice) = &self.notice {
            let (text, error) = match notice {
                FormNotice::Saved(text) => (text, false),
                FormNotice::Error(text) => (text, true),
            };
            let banner = notice_banner(appearance, text, error);
            #[cfg(feature = "integration_tests")]
            let banner = if !error && !self.busy {
                let tag = if text.starts_with("Offline") {
                    "ownterm-profiles-valid"
                } else if text.starts_with("Loaded") {
                    "ownterm-profiles-loaded"
                } else if text.starts_with("Duplicated") {
                    "ownterm-profiles-duplicated"
                } else if text.starts_with("Imported") {
                    "ownterm-profiles-imported"
                } else {
                    "ownterm-profiles-saved"
                };
                warpui::elements::SavePosition::new(banner, tag).finish()
            } else {
                banner
            };
            column.add_child(banner);
        }
        column.finish()
    }

    fn set_names(
        &mut self,
        names: Vec<String>,
        preferred: Option<String>,
        ctx: &mut ViewContext<OwnTermProviderFormView>,
    ) {
        let index = names
            .iter()
            .position(|name| Some(name) == preferred.as_ref())
            .unwrap_or_default();
        self.selected = names.get(index).cloned();
        if self.selected.is_none() {
            return;
        }
        let items = names
            .into_iter()
            .map(|name| {
                DropdownItem::new(
                    name.clone(),
                    OwnTermProviderAction::Profile(ProfileAction::Select(name)),
                )
            })
            .collect();
        self.dropdown.update(ctx, |dropdown, ctx| {
            dropdown.set_items(items, ctx);
            dropdown.set_selected_by_index(index, ctx);
        });
    }
}

enum ProfileJob {
    List(Option<String>),
    Create(String, ProviderForm),
    Duplicate(String, String),
    Import(String, PathBuf),
    Delete(String),
    Load(String),
}

enum ProfileUpdate {
    Names {
        names: Vec<String>,
        preferred: Option<String>,
        message: Option<String>,
    },
    Draft(ProviderForm),
}

impl ProfileJob {
    fn run(self) -> Result<ProfileUpdate, String> {
        let (preferred, message) = match self {
            Self::List(selected) => (selected, None),
            Self::Load(name) => return profiles::load(&name).map(ProfileUpdate::Draft),
            Self::Create(name, form) => {
                profiles::create(&name, &form)?;
                (
                    Some(name),
                    Some("Created a local template without credentials.".into()),
                )
            }
            Self::Duplicate(source, name) => {
                profiles::duplicate(&source, &name)?;
                (Some(name), Some("Duplicated the saved template.".into()))
            }
            Self::Import(name, path) => {
                if !path.is_absolute() {
                    return Err("Enter the full path to a provider file.".into());
                }
                profiles::import(&name, &path)?;
                (
                    Some(name),
                    Some("Imported a template. Load it to review the draft.".into()),
                )
            }
            Self::Delete(name) => {
                profiles::delete(&name)?;
                (None, Some("Deleted the local template.".into()))
            }
        };
        Ok(ProfileUpdate::Names {
            names: profiles::list()?,
            preferred,
            message,
        })
    }
}

enum FormNotice {
    Saved(String),
    Error(String),
}

struct InferencePreview {
    draft: ProviderForm,
    catalog: ModelCatalog,
    warning: String,
}

impl InferencePreview {
    fn new(draft: ProviderForm) -> Result<Self, &'static str> {
        let model = draft.model.trim();
        if model.is_empty()
            || model.eq_ignore_ascii_case(ownterm_provider::AUTO_MODEL)
            || model.eq_ignore_ascii_case("cli-agent-auto")
        {
            return Err("Choose a specific model before testing inference.");
        }
        let invalid = "Check the endpoint, model, and API key variable before testing inference.";
        ownterm_provider::format_provider_file(&draft.provider, model, Some(&draft.base_url))
            .map_err(|_| invalid)?;
        let catalog = ModelCatalog::new(
            &draft.provider,
            Some(&draft.base_url),
            Some(&draft.api_key_env),
        )
        .map_err(|_| invalid)?;
        let origin = catalog.url.origin().ascii_serialization();
        let warning = format!(
            "This request may incur charges. Send only “Reply with OK.” to {origin} using model “{}”? No terminal or chat context will be sent.",
            model.escape_debug()
        );
        Ok(Self {
            draft,
            catalog,
            warning,
        })
    }
}

#[derive(Default)]
struct InferenceProbe {
    pending: Option<InferencePreview>,
    generation: u64,
    running: bool,
    notice: Option<FormNotice>,
}

impl InferenceProbe {
    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.notice = None;
        self.pending = None;
    }

    fn prepare(&mut self, draft: ProviderForm) {
        if self.running {
            return;
        }
        self.reset();
        match InferencePreview::new(draft) {
            Ok(preview) => self.pending = Some(preview),
            Err(message) => self.notice = Some(FormNotice::Error(message.to_owned())),
        }
    }

    fn confirm(&mut self, draft: &ProviderForm) -> Option<InferencePreview> {
        let preview = self.pending.take()?;
        if preview.draft != *draft {
            return None;
        }
        self.running = true;
        self.notice = Some(FormNotice::Saved("Testing inference…".to_owned()));
        Some(preview)
    }

    fn finish(&mut self, generation: u64, same_draft: bool, success: bool) {
        self.running = false;
        if generation != self.generation || !same_draft {
            self.notice = None;
            return;
        }
        self.notice = Some(if success {
            FormNotice::Saved("Inference test passed.".to_owned())
        } else {
            FormNotice::Error(
                "Inference test failed. Check the endpoint, model, and credentials.".to_owned(),
            )
        });
    }
}

pub(crate) struct OwnTermProviderFormView {
    inference: InferenceProbe,
    test_inference_button: ViewHandle<ActionButton>,
    confirm_inference_button: ViewHandle<ActionButton>,
    cancel_inference_button: ViewHandle<ActionButton>,
    profiles: ProfilePanel,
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
    session_id: Option<u64>,
    provider: String,
    model: String,
    fetched_models: Vec<String>,
    catalog_source: String,
    fetch_generation: u64,
    custom_model: bool,
    has_keychain_key: bool,
    auto_line: String,
    notice: Option<FormNotice>,
}

impl OwnTermProviderFormView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let (form, notice) = loaded_form();
        let catalog = ModelCatalog::new(
            &form.provider,
            Some(&form.base_url),
            Some(&form.api_key_env),
        )
        .ok();
        let (fetched_models, catalog_source) = catalog_choices(&form.provider, catalog.as_ref());
        let custom_model = form.model != ownterm_provider::AUTO_MODEL
            && !fetched_models.iter().any(|id| id == &form.model);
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
            let model = model.clone();
            let fetched_models = fetched_models.clone();
            move |ctx| {
                let mut dropdown = Dropdown::new(ctx);
                dropdown.set_top_bar_max_width(DROPDOWN_MAX_WIDTH);
                dropdown.set_render_popup_externally(true, ctx);
                dropdown.set_match_menu_width_to_top_bar(true, ctx);
                let (items, selected) = model_dropdown_items(&model, &fetched_models);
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
                        OwnTermProviderAction::Profile(_)
                        | OwnTermProviderAction::SelectProvider(_)
                        | OwnTermProviderAction::FetchModels
                        | OwnTermProviderAction::TestConnection
                        | OwnTermProviderAction::TestInference
                        | OwnTermProviderAction::ConfirmInference
                        | OwnTermProviderAction::CancelInference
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
            .get(
                &catalog
                    .as_ref()
                    .map(ModelCatalog::credential_id)
                    .unwrap_or_default(),
            )
            .is_some_and(|key| !key.trim().is_empty());
        let api_key_editor = single_line_editor(
            api_key_placeholder(&provider, has_keychain_key),
            "",
            true,
            ctx,
        );
        let api_key_env_editor =
            single_line_editor(ownterm_provider::ENV_API_KEY, &form.api_key_env, false, ctx);
        for editor in [&model_editor, &base_url_editor, &api_key_env_editor] {
            ctx.subscribe_to_view(editor, |view, _, event, ctx| {
                if matches!(
                    event,
                    EditorEvent::Edited(EditOrigin::UserTyped | EditOrigin::UserInitiated)
                ) {
                    view.inference.reset();
                    view.profiles.notice = None;
                    view.profiles.delete_target = None;
                    ctx.notify();
                }
            });
        }
        ctx.subscribe_to_view(&base_url_editor, |me, _, event, ctx| {
            if matches!(
                event,
                EditorEvent::Edited(EditOrigin::UserTyped | EditOrigin::UserInitiated)
            ) {
                me.api_key_env_editor.update(ctx, |editor, ctx| {
                    editor.system_reset_buffer_text(ownterm_provider::ENV_API_KEY, ctx);
                });
                me.reload_catalog(ctx);
            }
        });
        ctx.subscribe_to_view(&api_key_env_editor, |me, _, event, ctx| {
            if matches!(
                event,
                EditorEvent::Edited(EditOrigin::UserTyped | EditOrigin::UserInitiated)
            ) {
                me.reload_catalog(ctx);
            }
        });
        ctx.subscribe_to_view(&api_key_editor, |me, _, event, ctx| {
            if matches!(
                event,
                EditorEvent::Edited(EditOrigin::UserTyped | EditOrigin::UserInitiated)
            ) {
                me.inference.reset();
                me.fetch_generation = me.fetch_generation.wrapping_add(1);
                me.notice = None;
                ctx.notify();
            }
        });
        let session_id = ActiveSession::as_ref(ctx)
            .session(ctx.window_id())
            .map(|session| session.id().as_u64());
        let session_pin = session_id
            .map(ownterm_provider::read_session_pin_text)
            .unwrap_or_default();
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
        let mut probe_button = |label: &'static str, action: OwnTermProviderAction| {
            ctx.add_typed_action_view(move |_| {
                let button = if action == OwnTermProviderAction::ConfirmInference {
                    ActionButton::new(label, DangerPrimaryTheme)
                } else {
                    ActionButton::new(label, SecondaryTheme)
                };
                button.with_size(ButtonSize::Small).on_click(move |ctx| {
                    ctx.dispatch_typed_action(action.clone());
                })
            })
        };
        let test_inference_button =
            probe_button("Test inference", OwnTermProviderAction::TestInference);
        let confirm_inference_button =
            probe_button("Send test", OwnTermProviderAction::ConfirmInference);
        let cancel_inference_button =
            probe_button("Cancel", OwnTermProviderAction::CancelInference);
        let test_connection_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Test connection", SecondaryTheme)
                .with_size(ButtonSize::Small)
                .on_click(|ctx| {
                    ctx.dispatch_typed_action(OwnTermProviderAction::TestConnection);
                })
        });
        let clear_key_button = ctx.add_typed_action_view(|_| {
            ActionButton::new("Remove saved key", SecondaryTheme)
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
            profiles: ProfilePanel::new(ctx),
            provider_dropdown,
            model_dropdown,
            model_editor,
            base_url_editor,
            api_key_editor,
            api_key_env_editor,
            fetch_models_button,
            inference: InferenceProbe::default(),
            test_inference_button,
            confirm_inference_button,
            cancel_inference_button,
            test_connection_button,
            clear_key_button,
            save_button,
            session_editor,
            session_id,
            provider,
            model,
            fetched_models,
            catalog_source,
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
            &self.profiles.path,
            &self.profiles.name,
        ] {
            let colors = text_colors.clone();
            editor.update(ctx, move |editor, ctx| {
                editor.set_text_colors(colors, ctx);
            });
        }
    }

    fn retarget_base_url(&self, next_provider: &str, ctx: &mut ViewContext<Self>) {
        let next = ownterm_provider::find_preset(next_provider)
            .and_then(|preset| preset.default_base_url)
            .unwrap_or("");
        self.base_url_editor.update(ctx, |editor, ctx| {
            editor.set_placeholder_text(base_url_placeholder(next_provider), ctx);
            editor.system_reset_buffer_text(next, ctx);
        });
        self.api_key_env_editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(ownterm_provider::ENV_API_KEY, ctx);
        });
    }

    fn sync_model_dropdown(&mut self, ctx: &mut ViewContext<Self>) {
        let lookup = if self.custom_model {
            ""
        } else {
            self.model.as_str()
        };
        let (items, selected) = model_dropdown_items(lookup, &self.fetched_models);
        self.custom_model = selected + 1 == items.len();
        self.model_dropdown.update(ctx, |dropdown, ctx| {
            dropdown.set_items(items, ctx);
            dropdown.set_selected_by_index(selected, ctx);
        });
    }

    fn resolved_key_for_provider(&self, app: &AppContext) -> Option<(String, String)> {
        let catalog = self.catalog(app).ok()?;
        let entered = self.api_key_editor.as_ref(app).buffer_text(app);
        catalog.resolve_key(Some(&entered), |id| stored_key_by_id(id, app))
    }

    fn catalog(&self, app: &AppContext) -> anyhow::Result<ModelCatalog> {
        ModelCatalog::new(
            &self.provider,
            Some(&self.base_url_editor.as_ref(app).buffer_text(app)),
            Some(&self.api_key_env_editor.as_ref(app).buffer_text(app)),
        )
    }

    fn reload_catalog(&mut self, ctx: &mut ViewContext<Self>) {
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let catalog = self.catalog(ctx).ok();
        (self.fetched_models, self.catalog_source) =
            catalog_choices(&self.provider, catalog.as_ref());
        self.refresh_keychain_state(ctx);
        self.sync_model_dropdown(ctx);
        self.notice = None;
        ctx.notify();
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
        column.add_child(self.profiles.render(appearance));

        // Provider
        column.add_child(field_group(
            appearance,
            "Provider",
            Some(
                "Fetch models and Test connection contact the catalog. Neither sends a prompt. Validate offline checks the draft locally.",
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
            Some(&format!("{} · {}", self.catalog_source, self.auto_line)),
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
            "Use HTTPS for LAN servers. Loopback also accepts HTTP (e.g. http://127.0.0.1:11434/v1)."
        } else {
            "Leave at the default or point to any compatible HTTPS proxy / gateway."
        };
        column.add_child(field_group(
            appearance,
            "Base URL",
            Some(&format!("{base_url_hint} Changing the server clears the entered key. Choose credentials for the new address before connecting.")),
            text_field(appearance, &self.base_url_editor),
        ));

        let api_key_label = if is_anthropic {
            "API key or Claude token"
        } else if is_local {
            "API key (optional for local servers)"
        } else {
            "API key"
        };
        let key_action = if self.has_keychain_key {
            "Enter a new value to replace the saved credential."
        } else if is_anthropic {
            "Accepts Anthropic API keys and Claude OAuth or setup tokens."
        } else if is_local {
            "Leave empty unless the server requires authentication."
        } else {
            "Alternatively, use an environment variable below."
        };
        let api_key_hint = format!("OwnTerm uses {CREDENTIAL_STORE} for saved keys. {key_action}");
        column.add_child(field_group(
            appearance,
            api_key_label,
            Some(&api_key_hint),
            text_field(appearance, &self.api_key_editor),
        ));

        // API key environment variable
        let env_hint = preset
            .filter(|p| !p.standard_env_vars.is_empty())
            .map(|p| {
                format!(
                    "Overrides the saved key. Default endpoints can also use {}.",
                    p.standard_env_vars.join(", ")
                )
            })
            .unwrap_or_else(|| {
                "Overrides the saved key when set in the environment. provider.env stores only this variable name."
                    .to_owned()
            });
        column.add_child(field_group(
            appearance,
            "API key environment variable",
            Some(&env_hint),
            text_field(appearance, &self.api_key_env_editor),
        ));

        if let Some(session_id) = self.session_id {
            column.add_child(field_group(
                appearance,
                "Session model override (optional)",
                Some(&format!(
                    "Pin provider/model for terminal {session_id}. Clear to follow the default."
                )),
                text_field(appearance, &self.session_editor),
            ));
        }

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

        if let Some(preview) = &self.inference.pending {
            column.add_child(notice_banner(appearance, &preview.warning, true));
            let mut confirmation = Flex::row().with_spacing(10.);
            let button = ChildView::new(&self.cancel_inference_button).finish();
            #[cfg(feature = "integration_tests")]
            let button =
                warpui::elements::SavePosition::new(button, "ownterm-inference-cancel").finish();
            confirmation.add_child(button);
            confirmation.add_child(ChildView::new(&self.confirm_inference_button).finish());
            column.add_child(confirmation.finish());
        } else if !self.inference.running {
            let mut probe = Flex::row();
            let button = ChildView::new(&self.test_inference_button).finish();
            #[cfg(feature = "integration_tests")]
            let button =
                warpui::elements::SavePosition::new(button, "ownterm-inference-test").finish();
            probe.add_child(button);
            column.add_child(probe.finish());
        }

        for notice in [&self.notice, &self.inference.notice].into_iter().flatten() {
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
        if self.profiles.open
            && !self.profiles.busy
            && self.profiles.delete_target.is_none()
            && let Some((popup, positioning)) =
                self.profiles.dropdown.as_ref(app).render_menu_as_overlay()
        {
            outer_stack.add_positioned_overlay_child(popup, positioning);
        }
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
        if !matches!(
            action,
            OwnTermProviderAction::TestInference | OwnTermProviderAction::ConfirmInference
        ) {
            self.inference.reset();
        }
        if let OwnTermProviderAction::Profile(action) = action {
            self.handle_profile(action, ctx);
            ctx.notify();
            return;
        }
        self.profiles.delete_target = None;
        self.profiles.notice = None;
        match action {
            OwnTermProviderAction::Profile(_) => unreachable!(),
            OwnTermProviderAction::SelectProvider(provider) => {
                if *provider == self.provider {
                    return;
                }
                self.fetch_generation = self.fetch_generation.wrapping_add(1);
                self.retarget_base_url(provider, ctx);
                self.provider = provider.clone();
                let catalog = self.catalog(ctx).ok();
                (self.fetched_models, self.catalog_source) =
                    catalog_choices(&self.provider, catalog.as_ref());
                let choices = &self.fetched_models;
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
            OwnTermProviderAction::TestInference => {
                self.inference.prepare(self.draft_form(ctx));
                ctx.notify();
                return;
            }
            OwnTermProviderAction::ConfirmInference => {
                self.confirm_inference(ctx);
                ctx.notify();
                return;
            }
            OwnTermProviderAction::CancelInference => {
                ctx.notify();
                return;
            }
            OwnTermProviderAction::ClearKeychainKey => {
                match self
                    .catalog(ctx)
                    .map_err(|err| err.to_string())
                    .and_then(|catalog| remove_ownterm_provider_key(&catalog.credential_id(), ctx))
                {
                    Ok(()) => {
                        self.refresh_keychain_state(ctx);
                        LLMPreferences::handle(ctx).update(ctx, |prefs, ctx| {
                            prefs.refresh_ownterm_models(ctx);
                        });
                        self.notice = Some(FormNotice::Saved(format!(
                            "Removed the saved credential for {}.",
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
    fn handle_profile(&mut self, action: &ProfileAction, ctx: &mut ViewContext<Self>) {
        if self.profiles.busy {
            return;
        }
        let pending = self.profiles.delete_target.take();
        self.profiles.notice = None;
        let selected = self.profiles.selected.clone();
        let name = self
            .profiles
            .name
            .as_ref(ctx)
            .buffer_text(ctx)
            .trim()
            .to_owned();
        let draft = self.draft_form(ctx);
        let generation = self.fetch_generation;
        let job = match action {
            ProfileAction::Toggle => {
                let open = !self.profiles.open;
                self.profiles.open = open;
                self.profiles.toggle.update(ctx, |button, ctx| {
                    button.set_label(
                        if open {
                            "Hide profiles"
                        } else {
                            "Local profiles"
                        },
                        ctx,
                    );
                });
                if !open {
                    return;
                }
                ProfileJob::List(selected)
            }
            ProfileAction::Validate => {
                self.profiles.notice = Some(match profiles::describe(&draft) {
                    Ok(description) => FormNotice::Saved(description),
                    Err(message) => FormNotice::Error(message),
                });
                return;
            }
            _ if !self.profiles.open => return,
            ProfileAction::Select(name) => {
                self.profiles.selected = Some(name.clone());
                return;
            }
            ProfileAction::Delete => {
                self.profiles.delete_target = selected;
                return;
            }
            ProfileAction::CancelDelete => return,
            ProfileAction::ConfirmDelete => {
                let Some(target) = pending.filter(|name| selected.as_ref() == Some(name)) else {
                    return;
                };
                ProfileJob::Delete(target)
            }
            ProfileAction::Load => {
                let Some(source) = selected else {
                    return;
                };
                ProfileJob::Load(source)
            }
            ProfileAction::Create => ProfileJob::Create(name, draft.clone()),
            ProfileAction::Duplicate => {
                let Some(source) = selected else {
                    return;
                };
                ProfileJob::Duplicate(source, name)
            }
            ProfileAction::Import => ProfileJob::Import(
                name,
                PathBuf::from(self.profiles.path.as_ref(ctx).buffer_text(ctx).trim()),
            ),
        };
        self.profiles.busy = true;
        self.profiles.notice = Some(FormNotice::Saved("Reading local profiles…".into()));
        let _ = ctx.spawn(async move { job.run() }, move |view, result, ctx| {
            view.profiles.busy = false;
            view.profiles.notice = match result {
                Ok(ProfileUpdate::Names {
                    names,
                    preferred,
                    message,
                }) => {
                    view.profiles.set_names(names, preferred, ctx);
                    message.map(FormNotice::Saved)
                }
                Ok(ProfileUpdate::Draft(form)) => {
                    if generation != view.fetch_generation || draft != view.draft_form(ctx) {
                        Some(FormNotice::Error(
                            "Draft changed while loading. Review your edits and try again.".into(),
                        ))
                    } else {
                        view.load_profile_draft(form, ctx);
                        Some(FormNotice::Saved(
                            "Loaded the draft and cleared the key field. Review it before saving."
                                .into(),
                        ))
                    }
                }
                Err(message) => Some(FormNotice::Error(message)),
            };
            ctx.notify();
        });
    }

    fn load_profile_draft(&mut self, form: ProviderForm, ctx: &mut ViewContext<Self>) {
        self.inference.reset();
        self.provider = form.provider;
        self.model = form.model;
        self.custom_model = false;
        self.provider_dropdown.update(ctx, |dropdown, ctx| {
            dropdown.set_selected_by_action(
                OwnTermProviderAction::SelectProvider(self.provider.clone()),
                ctx,
            );
        });
        self.model_editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&self.model, ctx)
        });
        let base = if form.base_url.is_empty() {
            ownterm_provider::find_preset(&self.provider)
                .and_then(|p| p.default_base_url)
                .unwrap_or("")
        } else {
            &form.base_url
        };
        self.base_url_editor.update(ctx, |editor, ctx| {
            editor.set_placeholder_text(base_url_placeholder(&self.provider), ctx);
            editor.system_reset_buffer_text(base, ctx);
        });
        self.api_key_env_editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&form.api_key_env, ctx)
        });
        self.reload_catalog(ctx);
        self.auto_line = "Draft only. Save provider to activate.".into();
    }

    fn draft_form(&self, ctx: &AppContext) -> ProviderForm {
        let model = if self.custom_model {
            self.model_editor.as_ref(ctx).buffer_text(ctx)
        } else {
            self.model.clone()
        };
        ProviderForm {
            provider: self.provider.clone(),
            model,
            base_url: self.base_url_editor.as_ref(ctx).buffer_text(ctx),
            api_key_env: self.api_key_env_editor.as_ref(ctx).buffer_text(ctx),
        }
    }

    fn save(&mut self, ctx: &mut ViewContext<Self>) {
        let form = self.draft_form(ctx);
        let session_pin = self.session_editor.as_ref(ctx).buffer_text(ctx);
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
        let entered_key = self.api_key_editor.as_ref(ctx).buffer_text(ctx);
        let entered_key = entered_key.trim();
        if !entered_key.is_empty()
            && let Err(message) = read_provider_keys(ctx)
        {
            self.notice = Some(FormNotice::Error(message));
            return;
        }
        match ownterm_provider::save_provider_form(&path, &form) {
            Ok(()) => {
                if let Some(session_id) = self.session_id
                    && let Err(message) =
                        ownterm_provider::write_session_pin(session_id, session_pin.trim())
                {
                    self.notice = Some(FormNotice::Error(message));
                    return;
                }
                if !entered_key.is_empty() {
                    if let Err(message) =
                        self.catalog(ctx)
                            .map_err(|err| err.to_string())
                            .and_then(|catalog| {
                                save_ownterm_provider_key(
                                    &catalog.credential_id(),
                                    entered_key,
                                    ctx,
                                )
                            })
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
                    if ownterm_provider::is_claude_oauth_token(entered_key) {
                        "Claude OAuth token saved securely outside provider.env."
                    } else {
                        "API key saved securely outside provider.env."
                    }
                } else if self.has_keychain_key {
                    "Using the saved credential unless overridden by the environment."
                } else {
                    "Credentials stay in the environment or secure storage."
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
        self.has_keychain_key = self.catalog(ctx).is_ok_and(|catalog| {
            load_ownterm_provider_keys(ctx)
                .get(&catalog.credential_id())
                .is_some_and(|key| !key.trim().is_empty())
        });
        let placeholder = api_key_placeholder(&self.provider, self.has_keychain_key);
        self.api_key_editor.update(ctx, |editor, ctx| {
            editor.system_clear_buffer(true, ctx);
            editor.set_placeholder_text(placeholder, ctx);
        });
    }

    fn confirm_inference(&mut self, ctx: &mut ViewContext<Self>) {
        let draft = self.draft_form(ctx);
        let Some(preview) = self.inference.confirm(&draft) else {
            return;
        };
        let generation = self.inference.generation;
        let key = self.resolved_key_for_provider(ctx).map(|(_, value)| value);
        let _ = ctx.spawn(
            async move {
                preview
                    .catalog
                    .probe_inference(preview.draft.model.trim(), key.as_deref())
                    .await
                    .is_ok()
            },
            move |view, success, ctx| {
                let same_draft = draft == view.draft_form(ctx);
                view.inference.finish(generation, same_draft, success);
                ctx.notify();
            },
        );
    }

    fn fetch_models(&mut self, test_only: bool, ctx: &mut ViewContext<Self>) {
        let catalog = match self.catalog(ctx) {
            Ok(catalog) => catalog,
            Err(_) => {
                self.notice = Some(FormNotice::Error(
                    "Check the provider URL and key variable.".into(),
                ));
                return;
            }
        };
        let url = catalog.url.origin().ascii_serialization();
        let api_key = self.resolved_key_for_provider(ctx).map(|(_, value)| value);
        let target = catalog.clone();
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;

        self.notice = Some(FormNotice::Saved(if test_only {
            format!("Testing connection to {url}...")
        } else {
            format!("Fetching models from {url}...")
        }));
        let url_for_notice = url;
        let _ = ctx.spawn(
            async move { target.fetch(api_key.as_deref()).await.map_err(|_| "Catalog request failed. Check the endpoint, credentials and connection.".to_owned()) },
            move |view, result, ctx| {
                if !catalog_result_is_current(&catalog, generation, view.catalog(ctx).as_ref().ok(), view.fetch_generation) {
                    return;
                }
                match result {
                    Ok(ids) => {
                        let count = ids.len();
                        if catalog.store(&ids).is_err() {
                            view.notice = Some(FormNotice::Error("Couldn't cache catalog. Check local storage.".into()));
                            ctx.notify();
                            return;
                        }
                        view.fetched_models = ids;
                        view.catalog_source = "Live catalog".to_owned();
                        if !view.custom_model && view.model != ownterm_provider::AUTO_MODEL
                            && !view.fetched_models.contains(&view.model) {
                            view.model_editor.update(ctx, |editor, ctx| editor.set_buffer_text(&view.model, ctx));
                        }
                        view.sync_model_dropdown(ctx);
                        LLMPreferences::handle(ctx).update(ctx, |prefs, ctx| {
                            prefs.refresh_ownterm_models(ctx);
                        });
                        view.notice = Some(FormNotice::Saved(if count == 0 {
                            "No models returned. Enter a model ID manually.".to_owned()
                        } else if test_only {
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
            "Saved securely (paste a new sk-ant-api... or sk-ant-oat... token to replace)"
        } else {
            "Saved securely (enter a new key to replace)"
        }
    } else if is_anthropic {
        "Paste sk-ant-api... key or sk-ant-oat... Claude OAuth token"
    } else if ownterm_provider::find_preset(provider).is_some_and(|preset| preset.is_local) {
        "Optional for local servers"
    } else {
        "Paste API key to save securely"
    }
}

fn model_dropdown_items(
    model: &str,
    models: &[String],
) -> (Vec<DropdownItem<OwnTermProviderAction>>, usize) {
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
            // View subscriptions can receive initialization edits after construction.
            editor.system_reset_buffer_text(&text, ctx);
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

#[cfg(test)]
#[path = "ownterm_provider_form_tests.rs"]
pub(crate) mod tests;
