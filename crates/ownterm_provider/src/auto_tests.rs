use std::{env, net::TcpListener, process::Command};

use super::{
    Access, AttemptFailure, CatalogModel, TaskClass, authorized_providers, catalog_models,
    classify, classify_failure, loopback_port_open, next_candidate, normalize_pin, priced_on, rank,
    reason_line, select, select_for_context, should_fallback, stored_key,
};

fn model(provider: &str, id: &str, input: i64, output: i64) -> CatalogModel {
    CatalogModel {
        provider: provider.to_owned(),
        id: id.to_owned(),
        input_micros: input,
        output_micros: output,
        price_exact: true,
        context_tokens: 32_768,
        tools: true,
        vision: false,
        reasoning: false,
        code: true,
        quality: 3,
        api_key_env: (input > 0).then(|| "OWNTERM_TEST_KEY".to_owned()),
        source: "test".to_owned(),
    }
}

fn access(provider: &str, key_present: bool, reachable: bool) -> Access {
    Access {
        provider: provider.to_owned(),
        key_present,
        reachable,
    }
}

#[test]
fn classifier_is_deterministic() {
    let prompts = [
        "ls -la",
        "git status",
        "how do I list files",
        "hello",
        "refactor the parser and then run the tests",
        "write a migration",
    ];
    for prompt in prompts {
        assert_eq!(classify(prompt), classify(prompt));
    }
}

#[test]
fn classifier_covers_each_task() {
    assert_eq!(classify("ls -la"), TaskClass::Command);
    assert_eq!(classify("git status"), TaskClass::Command);
    assert_eq!(classify("how do I list files"), TaskClass::Command);
    assert_eq!(classify("hello"), TaskClass::Chat);
    assert_eq!(classify("what is a shell"), TaskClass::Chat);
    assert_eq!(
        classify("refactor the parser and then run the tests"),
        TaskClass::Agent
    );
    assert_eq!(classify("write a migration"), TaskClass::Agent);
    let steps = "plan\n1. read\n2. edit";
    assert_eq!(classify(steps), TaskClass::Agent);
    let mut long = String::new();
    for _ in 0..90 {
        long.push_str("line of context\n");
    }
    assert_eq!(classify(&long), TaskClass::LongContext);
    let mut fence = String::from("```\n");
    for _ in 0..45 {
        fence.push_str("code\n");
    }
    fence.push_str("```\n");
    assert_eq!(classify(&fence), TaskClass::LongContext);
}

#[test]
fn command_does_not_swallow_an_implementation_question() {
    assert_eq!(
        classify("how do I implement a database from scratch"),
        TaskClass::Agent
    );
}

#[test]
fn cheapest_local_beats_a_priced_model() {
    let models = vec![
        {
            let mut wide = model("openai", "gpt-4o-mini", 150_000, 600_000);
            wide.context_tokens = 128_000;
            wide
        },
        model("ollama", "llama3.3", 0, 0),
    ];
    let access = vec![access("openai", true, false), access("ollama", false, true)];
    let ranked = rank(TaskClass::Chat, 5, &models, &access, None).unwrap();
    assert_eq!(ranked[0].provider, "ollama");
    assert_eq!(ranked[0].model, "llama3.3");
    assert!(ranked.iter().any(|item| item.provider == "openai"));
}

#[test]
fn agent_skips_a_model_without_tools() {
    let models = vec![
        {
            let mut bare = model("localai", "llama3.3", 0, 0);
            bare.tools = false;
            bare
        },
        model("ollama", "qwen", 0, 0),
        {
            let mut strong = model("openai", "gpt-4o", 2_500_000, 10_000_000);
            strong.quality = 4;
            strong.context_tokens = 128_000;
            strong
        },
    ];
    let access = vec![
        access("localai", false, true),
        access("ollama", false, true),
        access("openai", true, false),
    ];
    let ranked = rank(TaskClass::Agent, 40, &models, &access, None).unwrap();
    assert_eq!(ranked[0].model, "qwen");
    assert!(ranked.iter().all(|item| item.model != "llama3.3"));
}

#[test]
fn small_context_is_excluded_for_a_long_prompt() {
    let models = vec![
        {
            let mut small = model("ollama", "small", 0, 0);
            small.context_tokens = 8_192;
            small
        },
        {
            let mut wide = model("openai", "wide", 150_000, 600_000);
            wide.context_tokens = 128_000;
            wide
        },
    ];
    let access = vec![access("ollama", false, true), access("openai", true, false)];
    let prompt_chars = 40_000;
    let ranked = rank(TaskClass::Chat, prompt_chars, &models, &access, None).unwrap();
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].model, "wide");
}

#[test]
fn nothing_available_is_an_error() {
    let models = vec![model("ollama", "llama3.3", 0, 0)];
    let access = vec![access("ollama", false, false)];
    let err = rank(TaskClass::Chat, 5, &models, &access, None).unwrap_err();
    assert!(err.contains("no available model"));
}

#[test]
fn equal_cost_prefers_higher_quality_then_the_configured_provider() {
    let models = vec![
        {
            let mut small = model("ollama", "small", 0, 0);
            small.quality = 2;
            small
        },
        {
            let mut better = model("lmstudio", "better", 0, 0);
            better.quality = 4;
            better
        },
        {
            let mut better = model("vllm", "better", 0, 0);
            better.quality = 4;
            better
        },
    ];
    let access = vec![
        access("ollama", false, true),
        access("lmstudio", false, true),
        access("vllm", false, true),
    ];
    let ranked = rank(TaskClass::Chat, 5, &models, &access, Some("vllm")).unwrap();
    assert_eq!(ranked[0].provider, "vllm");
    assert_eq!(ranked[0].quality, 4);
    assert_eq!(ranked.last().unwrap().model, "small");
}

#[test]
fn fallback_walks_the_list_and_stops() {
    let models = vec![model("ollama", "a", 0, 0), model("openai", "b", 100, 100)];
    let access = vec![access("ollama", false, true), access("openai", true, false)];
    let ranked = rank(TaskClass::Chat, 5, &models, &access, None).unwrap();
    let next = next_candidate(&ranked, &ranked[0]).unwrap();
    assert_eq!(next.model, "b");
    assert!(next_candidate(&ranked, next).is_none());
}

#[test]
fn every_failure_kind_falls_back() {
    for failure in [
        AttemptFailure::Error,
        AttemptFailure::RateLimit,
        AttemptFailure::Timeout,
    ] {
        assert!(should_fallback(failure));
    }
    assert_eq!(classify_failure(Some(429), ""), AttemptFailure::RateLimit);
    assert_eq!(classify_failure(Some(504), ""), AttemptFailure::Timeout);
    assert_eq!(
        classify_failure(None, "request timed out"),
        AttemptFailure::Timeout
    );
    assert_eq!(classify_failure(Some(500), "nope"), AttemptFailure::Error);
}

#[test]
fn reason_names_the_model_and_a_fallback() {
    let candidate = super::Candidate {
        provider: "ollama".into(),
        model: "llama3.3".into(),
        input_micros: 0,
        output_micros: 0,
        price_exact: true,
        quality: 3,
        context_tokens: 131_072,
    };
    let line = reason_line(TaskClass::Chat, &candidate, None);
    assert!(line.contains("ollama/llama3.3"));
    assert!(line.contains("short chat"));
    assert!(line.contains("$0"));
    let fell = reason_line(TaskClass::Chat, &candidate, Some("openai/gpt-4o-mini"));
    assert!(fell.contains("fell back"));
    assert!(fell.contains("openai/gpt-4o-mini"));
}

#[test]
fn cloud_endpoints_are_not_probed() {
    assert!(!loopback_port_open("https://api.openai.com/v1"));
    assert!(!loopback_port_open("not a url"));
}

#[test]
fn shipped_catalog_keeps_local_models_free_and_cites_sources() {
    assert_eq!(priced_on(), "2026-11-01");
    let models = catalog_models();
    assert!(models.len() >= 8);
    for model in models {
        assert!(!model.source.trim().is_empty(), "{}", model.id);
        assert!((1..=5).contains(&model.quality));
        if model.api_key_env.is_none() {
            assert_eq!(model.input_micros, 0);
            assert_eq!(model.output_micros, 0);
            assert!(model.price_exact);
        }
    }
    let mini = models
        .iter()
        .find(|model| model.provider == "openai" && model.id == "gpt-4o-mini")
        .unwrap();
    assert!(mini.price_exact);
    assert_eq!(mini.input_micros, 150_000);
    assert_eq!(mini.output_micros, 600_000);
    assert!(
        models
            .iter()
            .any(|model| model.provider == "groq" && !model.price_exact)
    );
    assert!(
        models
            .iter()
            .any(|model| model.provider == "xai" && !model.price_exact)
    );
}

fn tier(
    provider: &str,
    id: &str,
    quality: u8,
    tools: bool,
    context: u32,
    input: i64,
    output: i64,
) -> CatalogModel {
    let mut model = model(provider, id, input, output);
    model.quality = quality;
    model.tools = tools;
    model.context_tokens = context;
    model.code = true;
    if input == 0 && output == 0 {
        model.api_key_env = None;
    }
    model
}

#[test]
fn a_simple_task_uses_the_cheapest_model() {
    let models = vec![
        tier("ollama", "small", 2, false, 8_192, 0, 0),
        tier("openai", "gpt-4o", 4, true, 128_000, 2_500_000, 10_000_000),
    ];
    let access = vec![access("ollama", false, true), access("openai", true, false)];
    for class in [TaskClass::Command, TaskClass::Chat] {
        let selection = select(class, 8, &models, &access, None).unwrap();
        assert_eq!(selection.chosen.model, "small");
        assert!(selection.skipped.is_empty());
        assert!(!selection.reason.contains("Fell back"));
        assert!(selection.reason.contains("local, $0"));
    }
}

#[test]
fn auto_context_counts_serialized_bytes_and_preserves_task_class() {
    let models = [
        tier("ollama", "small", 2, false, 8192, 0, 0),
        tier("openai", "wide", 3, true, 128_000, 1, 1),
    ];
    let access = [access("ollama", false, true), access("openai", true, false)];
    let route =
        |bytes| select_for_context(classify("ls"), 2, &models, &access, None, bytes).unwrap();
    let small_limit = (8192 - 2048) * 3;
    let wide_limit = (128_000 - 8192) * 3;
    assert_eq!(route(small_limit).chosen.model, "small");
    for bytes in [small_limit + 1, wide_limit] {
        let selection = route(bytes);
        assert_eq!(selection.class, TaskClass::Command);
        assert_eq!(selection.chosen.model, "wide");
        assert_eq!(selection.ranked.len(), 1);
        assert!(selection.skipped.is_empty());
    }
    for bytes in [wide_limit + 1, usize::MAX] {
        assert_eq!(route(bytes), route(0));
    }
}

#[test]
fn auto_context_keeps_trim_fallback_if_only_unavailable_models_fit() {
    let models = [
        tier("ollama", "small", 2, false, 8192, 0, 0),
        tier("openai", "wide", 3, true, 128_000, 1, 1),
    ];
    let access = [
        access("ollama", false, true),
        access("openai", false, false),
    ];
    let selected = select_for_context(TaskClass::Chat, 5, &models, &access, None, 100_000).unwrap();
    assert_eq!(selected.chosen.model, "small");
}

#[test]
fn auto_context_never_treats_an_unknown_price_as_free() {
    let mut unknown = tier("compatible", "unknown", 5, true, 128_000, 0, 0);
    unknown.price_exact = false;
    let mut estimate = tier("openai", "estimate", 4, true, 128_000, 1, 1);
    estimate.price_exact = false;
    let models = [
        unknown,
        tier("openai", "known", 3, true, 128_000, 2, 2),
        estimate,
        tier("ollama", "free", 2, false, 8192, 0, 0),
    ];
    let access = [
        access("compatible", true, true),
        access("openai", true, false),
        access("ollama", false, true),
    ];
    let ranked = rank(TaskClass::Chat, 5, &models, &access, Some("compatible")).unwrap();
    assert_eq!(
        ranked
            .iter()
            .map(|item| item.model.as_str())
            .collect::<Vec<_>>(),
        ["free", "estimate", "known", "unknown"]
    );
}

#[test]
fn tools_or_a_long_context_step_up() {
    let models = vec![
        tier("ollama", "small", 2, false, 8_192, 0, 0),
        tier("openai", "gpt-4o-mini", 3, true, 32_768, 150_000, 600_000),
        tier("openai", "gpt-4o", 4, true, 128_000, 2_500_000, 10_000_000),
    ];
    let access = vec![access("ollama", false, true), access("openai", true, false)];
    let agent = select(TaskClass::Agent, 40, &models, &access, None).unwrap();
    assert_eq!(agent.chosen.model, "gpt-4o-mini");
    assert!(agent.ranked.iter().all(|item| item.model != "small"));

    let long = select(TaskClass::LongContext, 200_000, &models, &access, None).unwrap();
    assert_eq!(long.chosen.model, "gpt-4o");
    assert!(long.ranked.iter().all(|item| item.model != "gpt-4o-mini"));
}

#[test]
fn a_missing_provider_falls_back() {
    let models = vec![
        tier("ollama", "small", 2, false, 8_192, 0, 0),
        tier("localai", "tiny", 1, false, 2_048, 0, 0),
        tier("openai", "gpt-4o-mini", 3, true, 32_768, 150_000, 600_000),
    ];
    let access = vec![
        access("ollama", false, false),
        access("localai", false, false),
        access("openai", true, false),
    ];
    let selection = select(TaskClass::Chat, 12, &models, &access, None).unwrap();
    assert_eq!(selection.chosen.model, "gpt-4o-mini");
    assert_eq!(selection.skipped, vec!["ollama/small".to_owned()]);
    assert!(selection.reason.contains("Fell back"));
    assert!(selection.reason.contains("ollama/small"));
    assert!(!selection.reason.contains("localai/tiny"));
}

#[test]
fn pin_parses_a_unique_id_and_rejects_ambiguity() {
    assert!(normalize_pin("").unwrap().is_none());
    assert!(normalize_pin("auto").unwrap().is_none());
    assert_eq!(
        normalize_pin("gpt-4o").unwrap(),
        Some(("openai".into(), "gpt-4o".into()))
    );
    assert_eq!(
        normalize_pin("openrouter/openai/gpt-4o-mini").unwrap(),
        Some(("openrouter".into(), "openai/gpt-4o-mini".into()))
    );
    assert!(
        normalize_pin("llama3.3")
            .unwrap_err()
            .contains("more than one")
    );
    assert!(normalize_pin("nope").is_err());
}

#[test]
fn stored_key_lookup_is_case_insensitive_and_provider_specific() {
    let mut keys = std::collections::HashMap::new();
    keys.insert("OpenAI".to_owned(), "sk-keychain-test".to_owned());
    assert_eq!(
        stored_key("openai", &keys).as_deref(),
        Some("sk-keychain-test")
    );
    assert_eq!(stored_key("groq", &keys), None);
}

#[test]
fn auto_never_infers_permission_from_credentials() {
    assert_eq!(
        authorized_providers(Some("ollama"), None).unwrap(),
        ["ollama"]
    );
    assert!(authorized_providers(None, None).is_err());
    assert!(authorized_providers(Some("ollama"), Some("")).is_err());
    assert!(authorized_providers(Some("ollama"), Some("ollama,typo")).is_err());
    assert_eq!(
        authorized_providers(Some("openai"), Some("ollama, lmstudio,ollama")).unwrap(),
        ["ollama", "lmstudio"]
    );
}

#[test]
fn cloud_credentials_do_not_override_local_routing() {
    const CHILD: &str = "OWNTERM_AUTO_TEST_CHILD";
    if let Ok(case) = env::var(CHILD) {
        let keys = std::collections::HashMap::from([("openai".to_owned(), "test-key".to_owned())]);
        if case == "context" {
            let mut keys = keys;
            keys.insert("anthropic".to_owned(), "test-key".to_owned());
            let route = |bytes| {
                let Some(super::ModelChoice::Routed(attempts)) =
                    crate::choose_model_for_context("hello", &keys, None, bytes).unwrap()
                else {
                    panic!("expected Auto");
                };
                attempts
            };
            let short = route(5);
            assert!(short.iter().any(|attempt| attempt.provider == "openai"));
            let large = route(150_000 * 3);
            assert!(!large.is_empty());
            assert!(large.iter().all(|attempt| attempt.provider == "anthropic"));
            assert!(large[0].reason.contains(TaskClass::Chat.label()));
            return;
        }
        let result = super::choose_model_with_keys("hello", &keys);
        if case == "allowed" {
            let Some(super::ModelChoice::Routed(attempts)) = result.unwrap() else {
                panic!("expected explicitly allowed cloud fallback");
            };
            assert!(!attempts.is_empty());
            assert!(attempts.iter().all(|attempt| attempt.provider == "openai"));
        } else {
            assert!(result.is_err());
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    // A released ephemeral port can be reclaimed by another test's mock server.
    let closed = "127.0.0.1:0";
    for case in ["default", "allowed", "local", "context"] {
        #[expect(
            clippy::disallowed_types,
            reason = "The test harness already has a console"
        )]
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .args([
                "--exact",
                &format!(
                    "{}::cloud_credentials_do_not_override_local_routing",
                    module_path!().split_once("::").unwrap().1
                ),
            ])
            .env_clear()
            .env("HOME", tmp.path())
            .env("USERPROFILE", tmp.path())
            .env(CHILD, case)
            .env("OWNTERM_MODEL", "auto")
            .env("OWNTERM_PROVIDER", "ollama")
            .env("OWNTERM_BASE_URL", format!("http://{closed}/v1"));
        if case == "context" {
            command.env("OWNTERM_AUTO_PROVIDERS", "openai,anthropic");
        } else if case != "default" {
            command.env("OWNTERM_AUTO_PROVIDERS", "ollama,openai");
        }
        if case == "local" {
            command.env("OWNTERM_LOCAL_ONLY", "1");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
    }
}

#[test]
fn session_pins_are_independent_and_legacy_cloud_pin_is_inert() {
    const CHILD: &str = "OWNTERM_PINS_TEST_CHILD";
    if env::var_os(CHILD).is_some() {
        let keys = std::collections::HashMap::from([("openai".to_owned(), "test-key".to_owned())]);
        assert!(
            super::choose_model_for_session("hello", &keys, None)
                .unwrap()
                .is_none()
        );
        assert!(super::write_session_pin(0, "ollama/local").is_err());
        for (id, model) in [
            (1, "ollama/first"),
            (2, "lmstudio/second"),
            (3, "ollama/third"),
        ] {
            super::write_session_pin(id, model).unwrap();
        }
        super::write_session_pin(2, "auto").unwrap();
        assert!(
            super::choose_model_for_session("hello", &keys, Some(2))
                .unwrap()
                .is_none()
        );
        assert_eq!(super::read_session_pin_text(3), "ollama/third");
        let Some(super::ModelChoice::Routed(attempts)) =
            crate::choose_model_for_context("hello", &keys, Some(1), usize::MAX).unwrap()
        else {
            panic!("first session lost its pin");
        };
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].model, "first");
        assert!(
            super::choose_model_for_session("hello", &keys, Some(4))
                .unwrap()
                .is_none()
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(".ownterm");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("session-model"), "openai/gpt-4o-mini").unwrap();
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "auto::tests::session_pins_are_independent_and_legacy_cloud_pin_is_inert",
        ])
        .env_clear()
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
}

#[test]
fn changing_providers_cannot_carry_over_another_profiles_model_or_host() {
    const CHILD: &str = "OWNTERM_PROFILE_TEST_CHILD";
    if env::var_os(CHILD).is_some() {
        let config = super::configured_model().unwrap().unwrap();
        assert_eq!(config.provider, "openai");
        assert!(config.model.is_empty());
        assert_eq!(config.base_url, None);
        assert_eq!(config.api_key_env, None);
        assert!(crate::resolve_from_process_env().is_err());
        assert!(super::choose_model("prompt").is_err());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("provider.env");
    std::fs::write(&config, "provider=ollama\nmodel=local\nbase_url=http://127.0.0.1:2345/v1\napi_key_env=PRIVATE_LOCAL\n").unwrap();
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "auto::tests::changing_providers_cannot_carry_over_another_profiles_model_or_host",
        ])
        .env_clear()
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env(crate::ENV_PROVIDER_FILE, config)
        .env(crate::ENV_PROVIDER, "openai")
        .env(crate::ENV_API_KEY, "synthetic")
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
}

#[test]
fn active_url_override_is_not_a_default_for_other_catalogs() {
    const CHILD: &str = "OWNTERM_CATALOG_SCOPE_CHILD";
    if env::var_os(CHILD).is_some() {
        let local = crate::ModelCatalog::configured("ollama", None).unwrap();
        assert_eq!(local.url.as_str(), "http://127.0.0.1:2346/v1/models");
        assert!(local.env_key().is_none());
        assert!(crate::ModelCatalog::configured("compatible", None).is_err());
        let explicit =
            crate::ModelCatalog::configured("compatible", Some("http://127.0.0.1:9876/v1"))
                .unwrap();
        assert_eq!(explicit.url.as_str(), "http://127.0.0.1:9876/v1/models");
        assert!(explicit.env_key().is_none());
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("provider.env");
    std::fs::write(&config, "provider=ollama\nmodel=local\nbase_url=http://127.0.0.1:2345/v1\napi_key_env=PRIVATE_LOCAL\n").unwrap();
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let output = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "auto::tests::active_url_override_is_not_a_default_for_other_catalogs",
        ])
        .env_clear()
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env(crate::ENV_PROVIDER_FILE, config)
        .env(crate::ENV_BASE_URL, "http://127.0.0.1:2346/v1")
        .env("PRIVATE_LOCAL", "synthetic")
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{output:?}"
    );
}

#[test]
fn spanish_task_classification_handles_case_punctuation_and_multiple_steps() {
    for prompt in [
        "¿CÓMO puedo listar los archivos ocultos?",
        "como busco texto en un directorio",
        "Dame el comando para abrir el puerto local",
        "Comando para instalar Rust",
    ] {
        assert_eq!(classify(prompt), TaskClass::Command, "{prompt}");
    }
    for prompt in [
        "¡ANALÍZALO completamente!",
        "Corrige el error y ejecuta las pruebas",
        "¿Podrías añadir pruebas para la caché?",
        "Por favor, edita src/main.rs",
        "Quiero que actualices las dependencias",
        "Revisa este proyecto",
        "Explica el cambio y después crea un archivo",
        "1. Lee el fichero\n  2. Guarda el resultado",
    ] {
        assert_eq!(classify(prompt), TaskClass::Agent, "{prompt}");
    }
    for prompt in [
        "¿Cómo funciona Git?",
        "¿Crees que este código funciona?",
        "¿Qué significa editar un fichero?",
        "¿Qué es una terminal?",
        "¿Cómo se acredita un pago?",
    ] {
        assert_eq!(classify(prompt), TaskClass::Chat, "{prompt}");
    }
    assert_eq!(
        classify(&"¿Cómo listar archivos?\n".repeat(90)),
        TaskClass::LongContext
    );
}

#[test]
fn auto_prices_distinguish_catalog_exact_estimated_and_missing() {
    let line = super::pin_reason("openai", "gpt-4o-mini");
    assert!(line.contains(priced_on()));
    assert!(line.contains("$0.15 in / $0.6 out per 1M tokens"));
    assert!(line.contains("exact in catalog"));
    let estimated = catalog_models()
        .iter()
        .find(|row| !row.price_exact)
        .unwrap();
    let line = reason_line(
        TaskClass::Agent,
        &super::to_candidate(estimated),
        Some("failed"),
    );
    assert!(line.contains(priced_on()));
    assert!(line.contains("approximate"));
    let unknown = super::settings_line("ollama", "auto", "compatible/private/model");
    assert!(unknown.contains("price unknown"));
    assert!(!unknown.contains("$0"));
    let mut free = model("openai", "zero", 0, 0);
    let known = super::price_phrase(&super::to_candidate(&free));
    assert!(!known.contains("local"));
    free.price_exact = false;
    assert_eq!(
        super::price_phrase(&super::to_candidate(&free)),
        "price unknown"
    );
}

#[test]
fn preview_probes_only_loopback_without_sending_inference_or_credentials() {
    use std::io::Read;
    const CHILD: &str = "OWNTERM_AUTO_PREVIEW_FIXTURE";
    if env::var_os(CHILD).is_some() {
        let lines = super::preview("¿Cómo listar carpetas?").unwrap();
        assert!(lines[0].contains("a command"));
        assert!(lines[0].contains(priced_on()));
        assert!(lines.iter().all(|line| !line.contains("synthetic-secret")));
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = server.local_addr().unwrap();
    let test_module = module_path!().split_once("::").unwrap().1;
    #[expect(clippy::disallowed_types, reason = "The test harness already has a console")]
    let result = Command::new(env::current_exe().unwrap())
        .args(["--exact", &format!("{test_module}::preview_probes_only_loopback_without_sending_inference_or_credentials")])
        .env_clear()
        .env("HOME", tmp.path())
        .env("USERPROFILE", tmp.path())
        .env(CHILD, "1")
        .env("OWNTERM_PROVIDER", "ollama")
        .env("OWNTERM_MODEL", "auto")
        .env("OWNTERM_BASE_URL", format!("http://{address}/v1"))
        .env("OWNTERM_LOCAL_ONLY", "1")
        .env("OPENAI_API_KEY", "synthetic-secret")
        .output().unwrap();
    assert!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
        "{result:?}"
    );
    server.set_nonblocking(true).unwrap();
    let (mut probe, _) = server.accept().unwrap();
    let mut body = Vec::new();
    probe.read_to_end(&mut body).unwrap();
    assert!(body.is_empty());
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}
