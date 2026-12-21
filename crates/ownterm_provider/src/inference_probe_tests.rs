use mockito::{Matcher, Server};

use super::*;
use crate::ModelCatalog;

#[tokio::test]
async fn inference_only_sends_the_fixed_prompt_on_the_selected_protocol() -> Result<()> {
    let mut server = Server::new_async().await;
    for (provider, path, reply) in [
        (
            "compatible",
            "/v1/chat/completions",
            json!({"choices":[{"message":{"content":"OK"}}]}),
        ),
        (
            "anthropic-compatible",
            "/v1/messages",
            json!({"content":[{"type":"text","text":"OK"}]}),
        ),
        (
            "openai-responses",
            "/v1/responses",
            json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"OK"}]}]}),
        ),
    ] {
        let expected = if provider == "openai-responses" {
            json!({"model":"fixture","input":"Reply with OK.","store":false,"max_output_tokens":64})
        } else {
            json!({"model":"fixture","messages":[{"role":"user","content":"Reply with OK."}],"max_tokens":64})
        };
        let request = server
            .mock("POST", path)
            .match_body(Matcher::Json(expected));
        let request = if provider == "anthropic-compatible" {
            request
                .match_header("x-api-key", "synthetic")
                .match_header("authorization", Matcher::Missing)
        } else {
            request.match_header("authorization", "Bearer synthetic")
        };
        let request = request
            .with_body(reply.to_string())
            .expect(1)
            .create_async()
            .await;
        ModelCatalog::new(provider, Some(&format!("{}/v1", server.url())), None)?
            .probe_inference("fixture", Some("synthetic"))
            .await?;
        request.assert_async().await;
    }
    Ok(())
}

#[tokio::test]
async fn rejects_auto_and_missing_credentials_before_any_request() -> Result<()> {
    let mut server = Server::new_async().await;
    let never = server
        .mock("POST", Matcher::Any)
        .expect(0)
        .create_async()
        .await;
    let catalog = ModelCatalog::new("openai", Some(&server.url()), None)?;
    for model in ["", "auto", " Auto ", "cli-agent-auto", "model\nother"] {
        assert!(
            catalog
                .probe_inference(model, Some("synthetic"))
                .await
                .is_err()
        );
    }
    assert!(catalog.probe_inference("fixture", None).await.is_err());
    never.assert_async().await;
    Ok(())
}

#[tokio::test]
async fn never_follows_redirects_retries_or_reveals_responses() -> Result<()> {
    let mut server = Server::new_async().await;
    let redirected = server.mock("GET", "/other").expect(0).create_async().await;
    for (i, (status, reply)) in [
        (302, "private-marker".to_owned()),
        (429, "private-marker".to_owned()),
        (503, "private-marker".to_owned()),
        (200, "private-marker".repeat(MAX_BYTES / 10)),
        (200, "private-marker".to_owned()),
        (200, r#"{"error":{"message":"private-marker"}}"#.to_owned()),
        (
            200,
            r#"{"choices":[{"message":{"content":"","tool_calls":[{}]}}]}"#.to_owned(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let base = format!("/private-marker/{i}");
        let url = format!("{}{base}", server.url());
        let request = server
            .mock("POST", format!("{base}/chat/completions").as_str())
            .with_status(status)
            .with_header("Location", "/other")
            .with_body(reply)
            .expect(1)
            .create_async()
            .await;
        let error = ModelCatalog::new("compatible", Some(&url), None)?
            .probe_inference("fixture", Some("private-marker"))
            .await
            .unwrap_err();
        assert!(!format!("{error:#}").contains("private-marker"));
        request.assert_async().await;
    }
    redirected.assert_async().await;
    Ok(())
}
