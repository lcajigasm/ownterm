use super::{FormNotice, OwnTermProviderAction, OwnTermProviderFormView, ProfileAction};
use crate::test_util::terminal::initialize_app_for_terminal_view;
use instant::{Duration, Instant};
use ownterm_provider::profiles;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use warpui::r#async::Timer;
use warpui::platform::WindowStyle;
use warpui::{App, SingletonEntity, TypedActionView};
use warpui_extras::secure_storage;

use super::{
    ModelCatalog, StorageError, catalog_result_is_current, decode_provider_keys,
    model_dropdown_items,
};

#[test]
fn only_missing_credentials_allow_initializing_an_empty_store() {
    assert!(
        decode_provider_keys(Err(StorageError::NotFound))
            .unwrap()
            .is_empty()
    );
    let saved = decode_provider_keys(Ok(r#"{"profile-a":"fixture"}"#.into())).unwrap();
    assert_eq!(saved["profile-a"], "fixture");
    let malformed = decode_provider_keys(Ok("fixture-invalid".into())).unwrap_err();
    assert!(!malformed.contains("fixture"));
    let locked = StorageError::Unknown(anyhow::anyhow!("fixture-locked"));
    let error = decode_provider_keys(Err(locked)).unwrap_err();
    assert!(!error.contains("fixture"));
}

#[test]
fn ownterm_catalog_ignores_stale_or_retargeted_responses() {
    let target = |path: &str, variable| {
        ModelCatalog::new(
            "compatible",
            Some(&format!("http://127.0.0.1:8080/{path}/v1")),
            Some(variable),
        )
        .unwrap()
    };
    let original = target("first", "PROFILE_A");
    let other_path = target("second", "PROFILE_A");
    let other_key = target("first", "PROFILE_B");
    assert!(catalog_result_is_current(&original, 1, Some(&original), 1));
    for current in [None, Some(&other_path), Some(&other_key)] {
        assert!(!catalog_result_is_current(&original, 1, current, 1));
    }
    assert!(!catalog_result_is_current(&original, 1, Some(&original), 3));
}

#[test]
fn ownterm_catalog_preserves_manual_entry_when_a_model_disappears() {
    let ids = vec!["loaded".to_owned()];
    assert_eq!(model_dropdown_items("loaded", &ids).1, 1);
    for catalog in [ids.as_slice(), &[]] {
        let (items, selected) = model_dropdown_items("removed", catalog);
        assert_eq!(selected, items.len() - 1);
        assert_eq!(model_dropdown_items("auto", catalog).1, 0);
    }
}

pub(crate) fn exercise_profile_settings(model: String) {
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let (_, form) = app.add_window(WindowStyle::NotStealFocus, OwnTermProviderFormView::new);
        form.read(&app, |view, ctx| {
            let expected = format!("{}_KEY", model.to_uppercase());
            assert_eq!(
                view.catalog(ctx).unwrap().api_key_env.as_deref(),
                Some(expected.as_str())
            );
            assert_eq!(
                view.resolved_key_for_provider(ctx).unwrap().0,
                format!("env:{expected}")
            );
        });
        for (action, expected) in [
            (OwnTermProviderAction::FetchModels, "Loaded 1 model"),
            (OwnTermProviderAction::TestConnection, "Connection verified"),
        ] {
            form.update(&mut app, |view, ctx| view.handle_action(&action, ctx));
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                let ready = form.read(&app, |view, _| match &view.notice {
                    Some(FormNotice::Saved(message)) if message.starts_with(expected) => {
                        assert_eq!(view.fetched_models.as_slice(), std::slice::from_ref(&model));
                        true
                    }
                    Some(FormNotice::Error(message)) => panic!("Catalog failed: {message}"),
                    _ => false,
                });
                if ready {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "Missing catalog result for {action:?}"
                );
                Timer::after(Duration::from_millis(10)).await;
            }
        }
        form.update(&mut app, |view, ctx| {
            view.handle_action(&OwnTermProviderAction::TestInference, ctx);
            let warning = &view.inference.pending.as_ref().unwrap().warning;
            assert!(warning.contains("Reply with OK."));
            assert!(warning.contains(&model));
            assert!(!warning.contains("synthetic-"));
            view.handle_action(&OwnTermProviderAction::CancelInference, ctx);
            view.handle_action(&OwnTermProviderAction::ConfirmInference, ctx);
            assert!(!view.inference.running);
            view.handle_action(&OwnTermProviderAction::TestInference, ctx);
            view.handle_action(&OwnTermProviderAction::ConfirmInference, ctx);
            view.handle_action(&OwnTermProviderAction::ConfirmInference, ctx);
            assert!(view.inference.running);
        });
        let deadline = Instant::now() + Duration::from_secs(12);
        while form.read(&app, |view, _| view.inference.running) {
            assert!(Instant::now() < deadline, "Missing inference response");
            Timer::after(Duration::from_millis(10)).await;
        }
        form.read(&app, |view, _| {
            assert!(matches!(&view.inference.notice, Some(FormNotice::Saved(message)) if message == "Inference test passed."));
        });
        form.update(&mut app, |view, ctx| {
            view.api_key_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text("synthetic-pending", ctx)
            });
        });
        form.update(&mut app, |view, ctx| {
            view.base_url_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text("http://127.0.0.1:19876/v1", ctx)
            });
        });
        form.update(&mut app, |view, ctx| {
            assert!(view.api_key_editor.as_ref(ctx).buffer_text(ctx).is_empty());
            assert!(view.resolved_key_for_provider(ctx).is_none());
            view.handle_action(&OwnTermProviderAction::SelectProvider("ollama".into()), ctx);
        });
        form.read(&app, |view, ctx| {
            assert_eq!(
                view.catalog(ctx).unwrap().url.as_str(),
                "http://127.0.0.1:11434/v1/models"
            );
            assert!(view.resolved_key_for_provider(ctx).is_none());
        });
    });
}

#[derive(Clone, Default)]
struct MemoryStorage {
    data: Rc<RefCell<HashMap<String, String>>>,
    locked: Rc<Cell<bool>>,
}

impl secure_storage::SecureStorage for MemoryStorage {
    fn write_value(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.data.borrow_mut().insert(key.into(), value.into());
        Ok(())
    }

    fn read_value(&self, key: &str) -> Result<String, StorageError> {
        if self.locked.get() {
            return Err(StorageError::Unknown(anyhow::anyhow!("synthetic-locked")));
        }
        self.data
            .borrow()
            .get(key)
            .cloned()
            .ok_or(StorageError::NotFound)
    }

    fn remove_value(&self, key: &str) -> Result<(), StorageError> {
        self.data.borrow_mut().remove(key);
        Ok(())
    }
}

fn run_isolated_form_test(test: &str) -> bool {
    const CHILD: &str = "OWNTERM_CREDENTIAL_FORM_TEST";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("provider.env");
        ownterm_provider::save_provider_form(
            &file,
            &ownterm_provider::ProviderForm {
                provider: "compatible".into(),
                model: "fixture".into(),
                base_url: "http://127.0.0.1:19876/v1".into(),
                api_key_env: "FIXTURE_KEY".into(),
            },
        )
        .unwrap();
        #[expect(
            clippy::disallowed_types,
            reason = "The test harness already has a console"
        )]
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("settings_view::ownterm_provider_form::tests::{test}"),
            ])
            .env_clear()
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("OWNTERM_PROVIDER_FILE", &file)
            .env("OWNTERM_LOCAL_ONLY", "1")
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return false;
    }
    true
}

#[test]
fn ownterm_form_saves_rotates_and_revokes_scoped_credentials() {
    if !run_isolated_form_test("ownterm_form_saves_rotates_and_revokes_scoped_credentials") {
        return;
    }
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let store = MemoryStorage::default();
        app.update(|ctx| {
            secure_storage::Model::handle(ctx).update(ctx, |model, _| {
                *model = Box::new(store.clone());
            });
        });
        let file = ownterm_provider::default_provider_file_path().unwrap();
        let (_, form) = app.add_window(WindowStyle::NotStealFocus, OwnTermProviderFormView::new);
        for key in ["synthetic-first", "synthetic-rotated"] {
            form.update(&mut app, |view, ctx| {
                view.api_key_editor
                    .update(ctx, |editor, ctx| editor.set_buffer_text(key, ctx));
            });
            form.update(&mut app, |view, ctx| {
                assert_eq!(view.api_key_editor.as_ref(ctx).buffer_text(ctx), key);
                view.handle_action(&OwnTermProviderAction::Save, ctx);
            });
            form.read(&app, |view, ctx| {
                match &view.notice {
                    Some(FormNotice::Saved(msg)) => assert!(!msg.contains("synthetic")),
                    Some(FormNotice::Error(msg)) => panic!("Failed to save fixture key: {msg}"),
                    None => panic!("Missing save notice"),
                }
                assert!(view.api_key_editor.as_ref(ctx).buffer_text(ctx).is_empty());
                assert!(view.has_keychain_key);
                assert_eq!(view.resolved_key_for_provider(ctx).unwrap().1, key);
                let keys = super::read_provider_keys(ctx).unwrap();
                assert_eq!(keys.len(), 1);
                assert_eq!(keys[&view.catalog(ctx).unwrap().credential_id()], key);
            });
            assert!(
                !std::fs::read_to_string(&file)
                    .unwrap()
                    .contains("synthetic")
            );
        }

        let (_, reopened) =
            app.add_window(WindowStyle::NotStealFocus, OwnTermProviderFormView::new);
        reopened.read(&app, |view, ctx| {
            assert!(view.has_keychain_key);
            assert_eq!(
                view.resolved_key_for_provider(ctx).unwrap().1,
                "synthetic-rotated"
            );
        });

        let before = store.data.borrow().clone();
        store.locked.set(true);
        reopened.update(&mut app, |view, ctx| {
            view.api_key_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text("synthetic-rejected", ctx)
            });
        });
        reopened.update(&mut app, |view, ctx| {
            for action in [OwnTermProviderAction::Save, OwnTermProviderAction::ClearKeychainKey] {
                view.handle_action(&action, ctx);
                assert!(matches!(&view.notice, Some(FormNotice::Error(msg)) if !msg.contains("synthetic")));
                assert_eq!(*store.data.borrow(), before);
            }
        });
        store.locked.set(false);
        reopened.update(&mut app, |view, ctx| {
            view.handle_action(&OwnTermProviderAction::ClearKeychainKey, ctx);
        });
        reopened.read(&app, |view, ctx| {
            assert!(matches!(&view.notice, Some(FormNotice::Saved(_))));
            assert!(!view.has_keychain_key);
            assert!(view.api_key_editor.as_ref(ctx).buffer_text(ctx).is_empty());
            assert!(view.resolved_key_for_provider(ctx).is_none());
        });
        assert!(
            !store
                .data
                .borrow()
                .contains_key(super::OWNTERM_PROVIDER_KEYS_STORAGE_KEY)
        );
        assert!(!std::fs::read_to_string(file).unwrap().contains("synthetic"));
    });
}

#[test]
fn ownterm_profiles_only_activate_on_save() {
    if !run_isolated_form_test("ownterm_profiles_only_activate_on_save") {
        return;
    }
    App::test((), |mut app| async move {
        initialize_app_for_terminal_view(&mut app);
        let store = MemoryStorage::default();
        app.update(|ctx| {
            secure_storage::Model::handle(ctx).update(ctx, |model, _| {
                *model = Box::new(store.clone());
            });
        });
        let file = ownterm_provider::default_provider_file_path().unwrap();
        let original = std::fs::read(&file).unwrap();
        let source = file.with_file_name("import.env");
        let imported = ownterm_provider::ProviderForm {
            provider: "compatible".into(),
            model: "fixture-import".into(),
            base_url: "http://127.0.0.1:19876/hidden/v1".into(),
            api_key_env: "FIXTURE_IMPORT".into(),
        };
        ownterm_provider::save_provider_form(&source, &imported).unwrap();
        let (_, form) = app.add_window(WindowStyle::NotStealFocus, OwnTermProviderFormView::new);
        macro_rules! step {
            ($action:expr) => {{
                let action = OwnTermProviderAction::Profile($action);
                form.update(&mut app, |view, ctx| view.handle_action(&action, ctx));
                let deadline = Instant::now() + Duration::from_secs(8);
                while form.read(&app, |view, _| view.profiles.busy) {
                    assert!(Instant::now() < deadline, "Timed out on {action:?}");
                    Timer::after(Duration::from_millis(10)).await;
                }
                form.read(&app, |view, _| {
                    if let Some(FormNotice::Error(message)) = &view.profiles.notice {
                        panic!("{action:?} failed: {message}");
                    }
                });
            }};
        }
        step!(ProfileAction::Toggle);
        form.update(&mut app, |view, ctx| {
            view.api_key_editor.update(ctx, |editor, ctx| {
                editor.set_buffer_text("synthetic-pending", ctx)
            });
            view.profiles.name.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text("first", ctx)
            });
        });
        step!(ProfileAction::Create);
        let saved = std::fs::read_to_string(profiles::path("first").unwrap()).unwrap();
        assert!(!saved.contains("synthetic-pending"));
        form.update(&mut app, |view, ctx| {
            view.profiles.name.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text("second", ctx)
            });
            view.profiles.path.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text(source.to_str().unwrap(), ctx)
            });
        });
        step!(ProfileAction::Import);
        form.update(&mut app, |view, ctx| {
            assert_eq!(view.draft_form(ctx).model, "fixture");
            view.profiles.name.update(ctx, |editor, ctx| {
                editor.system_reset_buffer_text("copy", ctx)
            });
        });
        step!(ProfileAction::Duplicate);
        assert_eq!(profiles::load("copy").unwrap(), imported);
        let generation = form.read(&app, |view, ctx| {
            assert_eq!(
                view.api_key_editor.as_ref(ctx).buffer_text(ctx),
                "synthetic-pending"
            );
            view.fetch_generation
        });
        step!(ProfileAction::Load);
        step!(ProfileAction::Validate);
        form.read(&app, |view, ctx| {
            assert!(view.api_key_editor.as_ref(ctx).buffer_text(ctx).is_empty());
            assert_ne!(generation, view.fetch_generation);
            assert_eq!(view.draft_form(ctx), imported);
            assert!(matches!(&view.profiles.notice, Some(FormNotice::Saved(text)) if text.contains("127.0.0.1") && !text.contains("hidden")));
        });
        step!(ProfileAction::Delete);
        step!(ProfileAction::CancelDelete);
        step!(ProfileAction::ConfirmDelete);
        assert_eq!(profiles::load("copy").unwrap(), imported);
        step!(ProfileAction::Delete);
        step!(ProfileAction::ConfirmDelete);
        assert!(!profiles::path("copy").unwrap().exists());
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert!(store.data.borrow().is_empty());
        form.update(&mut app, |view, ctx| {
            view.handle_action(&OwnTermProviderAction::Save, ctx)
        });
        assert_eq!(
            ownterm_provider::load_provider_form(&file).unwrap(),
            Some(imported)
        );
    });
}

fn inference_draft() -> ownterm_provider::ProviderForm {
    ownterm_provider::ProviderForm {
        provider: "compatible".to_owned(),
        model: "test-model:latest".to_owned(),
        base_url: "http://127.0.0.1:8080/private-route/v1".to_owned(),
        api_key_env: "PRIVATE_CREDENTIAL".to_owned(),
    }
}

#[test]
fn ownterm_inference_preview_discloses_cost_prompt_and_origin_only() {
    let preview = super::InferencePreview::new(inference_draft()).unwrap();
    for visible in [
        "may incur charges",
        "Reply with OK.",
        "http://127.0.0.1:8080",
        "test-model:latest",
    ] {
        assert!(preview.warning.contains(visible));
    }
    for hidden in ["private-route", "PRIVATE_CREDENTIAL"] {
        assert!(!preview.warning.contains(hidden));
    }
    for invalid in [
        "",
        "Auto",
        "cli-agent-auto",
        "model\nother",
        "sk-fake-credential",
    ] {
        let mut draft = inference_draft();
        draft.model = invalid.to_owned();
        assert!(super::InferencePreview::new(draft).is_err());
    }
}

#[test]
fn ownterm_inference_requires_single_use_confirmation_for_unchanged_draft() {
    let mut probe = super::InferenceProbe::default();
    let draft = inference_draft();
    assert!(probe.confirm(&draft).is_none());
    probe.prepare(draft.clone());
    probe.reset();
    assert!(probe.confirm(&draft).is_none());

    for field in ["model", "origin", "env"] {
        let mut changed = draft.clone();
        match field {
            "model" => changed.model.push_str("-other"),
            "origin" => changed.base_url = "http://127.0.0.1:9999/v1".to_owned(),
            "env" => changed.api_key_env.push_str("_OTHER"),
            _ => unreachable!(),
        }
        probe.prepare(draft.clone());
        assert!(probe.confirm(&changed).is_none());
        assert!(probe.confirm(&draft).is_none());
    }
    probe.prepare(draft.clone());
    assert!(probe.confirm(&draft).is_some());
    probe.prepare(draft.clone());
    assert!(probe.confirm(&draft).is_none());
    assert!(probe.running);
}

#[test]
fn ownterm_inference_rejects_late_results_after_edit_and_undo() {
    let mut probe = super::InferenceProbe::default();
    let draft = inference_draft();
    for success in [true, false] {
        probe.prepare(draft.clone());
        assert!(probe.confirm(&draft).is_some());
        let generation = probe.generation;
        probe.reset();
        probe.finish(generation, true, success);
        assert!(probe.notice.is_none());
        assert!(!probe.running);

        probe.prepare(draft.clone());
        assert!(probe.confirm(&draft).is_some());
        probe.finish(probe.generation, false, success);
        assert!(probe.notice.is_none());

        probe.prepare(draft.clone());
        assert!(probe.confirm(&draft).is_some());
        probe.finish(probe.generation, true, success);
        assert_eq!(matches!(probe.notice, Some(FormNotice::Saved(_))), success);
        assert_eq!(matches!(probe.notice, Some(FormNotice::Error(_))), !success);
    }
}
