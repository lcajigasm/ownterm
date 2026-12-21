use super::*;
use crate::test_util::settings::initialize_settings_for_tests;
use warpui::App;

#[test]
fn ownterm_redaction_handles_overlapping_keys_bearer_and_json_escaping() {
    let filter = CredentialRedactor::with_credentials([
        "fixture-one",
        "fixture-one-long",
        "Bearer fixture-two",
        "🔑fixture-quote\"x",
        " ",
    ]);
    assert_eq!(
        filter.sanitize("hello fixture-one-long fixture-two!"),
        "hello [REDACTED] [REDACTED]!"
    );
    assert_eq!(
        filter.sanitize(r#"{"test":"🔑fixture-quote\"x"}"#),
        r#"{"test":"[REDACTED]"}"#
    );
    assert_eq!(filter.sanitize("ordinary text"), "ordinary text");
    assert_eq!(
        CredentialRedactor { matcher: None }.sanitize("hidden"),
        "[REDACTED]"
    );
}

#[test]
fn ownterm_clipboard_obscures_managed_keys() {
    App::test((), |mut app| async move {
        initialize_settings_for_tests(&mut app);
        app.update(|ctx| {
            let manager = ApiKeyManager::handle(ctx);
            manager.update(ctx, |manager, ctx| {
                manager
                    .persist_provider_key(
                        ai::LLMProvider::OpenAI,
                        Some("clipboard-fixture".into()),
                        ctx,
                    )
                    .unwrap();
            });
            copy_text("Before clipboard-fixture after", ctx);
            assert_eq!(ctx.clipboard().read().plain_text, "Before [REDACTED] after");
        });
    });
}
