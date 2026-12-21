use std::{env, process::Command};

use super::*;

#[test]
fn isolates_profiles_and_replaces_removed_models() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cache.json");
    fs::write(&path, r#"{"providers":{"compatible":["legacy"]}}"#)?;
    let first = ModelCatalog::new(
        "compatible",
        Some("https://a.example/private/v1"),
        Some("PROFILE_A"),
    )?;
    assert!(first.snapshot_at(&path).is_none());
    first.store_at(&path, &[" a ".into(), "a".into(), "b".into()])?;
    for (provider, url, env) in [
        ("compatible", "https://a.example/private/v1", "PROFILE_B"),
        ("compatible", "https://a.example/other/v1", "PROFILE_A"),
        ("compatible", "https://b.example/private/v1", "PROFILE_A"),
        (
            "openai-responses",
            "https://a.example/private/v1",
            "PROFILE_A",
        ),
    ] {
        let other = ModelCatalog::new(provider, Some(url), Some(env))?;
        assert!(other.snapshot_at(&path).is_none());
        assert_ne!(other.credential_id(), first.credential_id());
        other.store_at(&path, &["other".into()])?;
    }
    assert_eq!(first.snapshot_at(&path).unwrap().ids, ["a", "b"]);
    first.store_at(&path, &[])?;
    assert!(first.snapshot_at(&path).unwrap().ids.is_empty());
    let data = fs::read_to_string(path)?;
    for marker in ["PROFILE_A", "a.example", "private", "legacy"] {
        assert!(!data.contains(marker));
    }
    Ok(())
}

#[test]
fn changed_host_does_not_inherit_default_credential() -> Result<()> {
    let original = ModelCatalog::new("openai", None, None)?;
    let changed = ModelCatalog::new("openai", Some("https://other.example/v1"), None)?;
    assert_ne!(original.credential_id(), changed.credential_id());
    assert!(changed.env_key().is_none());
    Ok(())
}

#[test]
fn concurrent_catalog_updates_preserve_other_profiles() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cache.json");
    let profiles = ["ollama", "lmstudio", "vllm", "localai"]
        .map(|provider| ModelCatalog::new(provider, None, None).unwrap());
    std::thread::scope(|scope| {
        for profile in &profiles {
            scope.spawn(|| profile.store_at(&path, &[profile.provider.into()]).unwrap());
        }
    });
    for profile in &profiles {
        assert_eq!(profile.snapshot_at(&path).unwrap().ids, [profile.provider]);
    }
    Ok(())
}

#[test]
fn generic_api_key_only_reaches_active_cloud_preset() -> Result<()> {
    const CHILD: &str = "OWNTERM_CATALOG_ENV_TEST";
    if env::var_os(CHILD).is_some() {
        let key = |id| {
            ModelCatalog::configured(id, None)
                .unwrap()
                .env_key()
                .map(|(_, k)| k)
        };
        assert_eq!(key("openai").as_deref(), Some("test"));
        let alternate = Some("https://api.openai.com/v1/messages");
        assert_eq!(
            ModelCatalog::configured("openai", alternate)?.env_key(),
            None
        );
        let saved = Path::new("saved.env");
        let named = ModelCatalog::for_profile("openai", None, None, saved)?;
        assert_eq!(named.env_key(), None);
        assert_ne!(named.credential_id(), "openai");
        assert_eq!(
            named.credential_id(),
            ModelCatalog::new("openai", None, None)?.credential_id()
        );
        let other = ModelCatalog::for_profile("openai", None, None, Path::new("other.env"))?;
        assert_ne!(named.credential_id(), other.credential_id());
        assert_eq!(key("anthropic"), None);
        assert_eq!(key("ollama"), None);
        assert_eq!(
            ModelCatalog::configured("openai", Some("https://redirected.example"))?.env_key(),
            None
        );
        assert_eq!(
            ModelCatalog::new(
                "compatible",
                Some("http://localhost:9999/v1"),
                Some("EXPLICIT_KEY")
            )?
            .env_key()
            .unwrap()
            .1,
            "other"
        );
        assert_eq!(
            ModelCatalog::new("openai", None, Some("MISSING"))?.env_key(),
            None
        );
        fs::write(
            saved,
            "provider=openai\nmodel=fixture\napi_key_env=EXPLICIT_KEY\n",
        )?;
        assert_eq!(key("openai").as_deref(), Some("other"));
        let redirected = ModelCatalog::configured("openai", alternate)?;
        assert_eq!(redirected.api_key_env, None);
        assert_eq!(redirected.env_key(), None);
        return Ok(());
    }
    let home = tempfile::tempdir()?;
    fs::write(
        home.path().join("saved.env"),
        "provider=openai\nmodel=fixture\n",
    )?;
    #[expect(
        clippy::disallowed_types,
        reason = "The test harness already has a console"
    )]
    let output = Command::new(env::current_exe()?)
        .args([
            "--exact",
            "models_cache::tests::generic_api_key_only_reaches_active_cloud_preset",
        ])
        .env_clear()
        .env("HOME", home.path())
        .env(CHILD, "1")
        .env(ENV_PROVIDER, "openai")
        .current_dir(home.path())
        .env(crate::ENV_PROVIDER_FILE, "saved.env")
        .env(ENV_API_KEY, "test")
        .env("EXPLICIT_KEY", "other")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    Ok(())
}

#[tokio::test]
async fn discovery_scopes_auth_and_does_not_display_echoed_errors() -> Result<()> {
    let mut server = mockito::Server::new_async().await;
    let catalog = ModelCatalog::new(
        "compatible",
        Some(&format!("{}/team/v1", server.url())),
        None,
    )?;
    let denied = server
        .mock("GET", "/team/v1/models")
        .match_header("authorization", "Bearer synthetic-private")
        .with_status(403)
        .with_body("synthetic-private")
        .create_async()
        .await;
    let error = catalog
        .fetch(Some("synthetic-private"))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("403"));
    assert!(!error.contains("synthetic-private"));
    denied.assert_async().await;
    let echoed = server
        .mock("GET", "/team/v1/models")
        .match_header("authorization", "Bearer echoed-private")
        .with_body(r#"{"data":[{"id":"model-echoed-private"}]}"#)
        .create_async()
        .await;
    let error = catalog
        .fetch(Some("echoed-private"))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("discarded") && !error.contains("echoed-private"));
    echoed.assert_async().await;
    let allowed = server
        .mock("GET", "/team/v1/models")
        .match_header("authorization", mockito::Matcher::Missing)
        .with_body(r#"{"data":[{"id":"local"}]}"#)
        .create_async()
        .await;
    assert_eq!(catalog.fetch(None).await?, ["local"]);
    allowed.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn oversized_catalog_is_rejected_before_parsing() -> Result<()> {
    let mut server = mockito::Server::new_async().await;
    let catalog = ModelCatalog::new("compatible", Some(&server.url()), None)?;
    let oversized = server
        .mock("GET", "/v1/models")
        .with_body(vec![b' '; 2 * 1024 * 1024 + 1])
        .create_async()
        .await;
    assert!(
        catalog
            .fetch(None)
            .await
            .unwrap_err()
            .to_string()
            .contains("2 MiB")
    );
    oversized.assert_async().await;
    Ok(())
}

#[test]
fn catalog_and_inference_use_the_same_account_after_profile_changes() -> Result<()> {
    let profile = |path, key| {
        ModelCatalog::new(
            "compatible",
            Some(&format!("http://127.0.0.1:12001/{path}/v1")),
            Some(key),
        )
    };
    let first = profile("one", "OWNTERM_FIXTURE_UNUSED_PRIMARY")?;
    let second = profile("one", "OWNTERM_FIXTURE_UNUSED_SECONDARY")?;
    let moved = profile("two", "OWNTERM_FIXTURE_UNUSED_PRIMARY")?;
    let keys = HashMap::from([
        (first.credential_id(), "first-key".to_owned()),
        (second.credential_id(), "second-key".to_owned()),
        ("compatible".to_owned(), "unscoped".to_owned()),
    ]);
    for (profile, expected) in [
        (&first, Some("first-key")),
        (&second, Some("second-key")),
        (&moved, None),
    ] {
        let catalog = profile.resolve_key(None, |id| {
            keys.get(id).map(|key| ("stored".into(), key.clone()))
        });
        let endpoint = profile.resolve_model("model", &keys)?;
        assert_eq!(catalog.as_ref().map(|(_, key)| key.as_str()), expected);
        assert_eq!(endpoint.api_key.as_deref(), expected);
        assert_eq!(endpoint.endpoint.origin(), profile.url.origin());
        assert_eq!(
            endpoint.endpoint.path().strip_suffix("/chat/completions"),
            profile.url.path().strip_suffix("/models")
        );
    }
    assert_eq!(
        first.resolve_key(Some(" entered "), |_| panic!("unexpected storage read")),
        Some(("form".to_owned(), "entered".to_owned()))
    );
    Ok(())
}

#[test]
fn relative_profile_names_are_scoped_to_their_directory() -> Result<()> {
    const CHILD: &str = "OWNTERM_RELATIVE_PROFILE_CHILD";
    if env::var_os(CHILD).is_some() {
        let catalog = ModelCatalog::new("openai", None, None)?;
        fs::write("id", catalog.credential_id())?;
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    for subdir in ["first", "second"] {
        let cwd = dir.path().join(subdir);
        fs::create_dir(&cwd)?;
        #[expect(
            clippy::disallowed_types,
            reason = "The test harness already has a console"
        )]
        let output = Command::new(env::current_exe()?)
            .arg("relative_profile_names_are_scoped_to_their_directory")
            .current_dir(&cwd)
            .env_clear()
            .env("HOME", dir.path())
            .env(crate::ENV_PROVIDER_FILE, "profile.env")
            .env(CHILD, "1")
            .output()?;
        assert!(output.status.success(), "{output:?}");
    }
    assert_ne!(
        fs::read(dir.path().join("first/id"))?,
        fs::read(dir.path().join("second/id"))?
    );
    Ok(())
}

#[test]
fn shared_catalog_does_not_grant_access_to_another_inference_route() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (i, (base, other)) in [
        ("https://a.example", "https://a.example/v1"),
        ("https://a.example/team", "https://a.example/team/messages"),
        ("https://a.example/team", "https://a.example/team/responses"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.path().join(format!("{i}.json"));
        let mut original = ModelCatalog::new("compatible", Some(base), None)?;
        let alternate = ModelCatalog::new("compatible", Some(other), None)?;
        assert_eq!(original.url, alternate.url);
        let keys = HashMap::from([(original.credential_id(), "fixture".into())]);
        assert_eq!(original.inference_key(&keys).as_deref(), Some("fixture"));
        assert_eq!(alternate.inference_key(&keys), None);
        original.store_at(&path, &["first".into()])?;
        assert!(alternate.snapshot_at(&path).is_none());
        original.base_url = Some(other.to_owned());
        assert!(original.resolve_model("model", &keys).is_err());
        assert!(original.snapshot_at(&path).is_none());
        assert!(original.store_at(&path, &[]).is_err());
        assert!(
            original
                .resolve_key(None, |_| panic!("unexpected lookup"))
                .is_none()
        );
    }
    Ok(())
}

#[test]
fn equivalent_protocol_routes_preserve_scope() -> Result<()> {
    for (provider, suffix) in [
        ("compatible", "chat/completions"),
        ("openai-responses", "responses"),
        ("anthropic", "messages"),
    ] {
        let base = ModelCatalog::new(provider, Some("https://a.example/v1/"), None)?;
        let endpoint = format!("https://a.example:443/v1/{suffix}");
        let explicit = ModelCatalog::new(provider, Some(&endpoint), None)?;
        assert_eq!(base.credential_id(), explicit.credential_id());
    }
    Ok(())
}

#[test]
fn mutated_catalog_or_key_reference_is_rejected() -> Result<()> {
    let mut catalog = ModelCatalog::new("openai", None, None)?;
    catalog.url.set_path("/other/models");
    assert!(catalog.check_binding().is_err());
    let mut catalog = ModelCatalog::new("openai", None, None)?;
    catalog.api_key_env = Some("UNRELATED_KEY".into());
    assert!(catalog.check_binding().is_err());
    Ok(())
}

#[test]
fn legacy_catalog_only_hash_cannot_authorize_inference() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("profile.env");
    let profile =
        ModelCatalog::for_profile("compatible", Some("https://a.example/team"), None, &file)?;
    let mut legacy = Sha256::new();
    for field in [
        file.as_os_str().as_encoded_bytes(),
        b"compatible",
        crate::ApiProtocol::OpenAiChatCompletions
            .display_name()
            .as_bytes(),
        b"https://a.example/team/models",
        ENV_API_KEY.as_bytes(),
    ] {
        legacy.update(field);
        legacy.update([0]);
    }
    let old = format!("{:x}", legacy.finalize());
    let keys = HashMap::from([(format!("profile-{old}"), "fixture".into())]);
    assert!(profile.inference_key(&keys).is_none());
    let cache = dir.path().join("cache.json");
    fs::write(
        &cache,
        json!({"profiles": { (old): {"ids":["legacy"]} }}).to_string(),
    )?;
    assert!(profile.snapshot_at(&cache).is_none());
    Ok(())
}
