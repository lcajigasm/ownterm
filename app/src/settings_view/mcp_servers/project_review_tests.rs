use std::path::PathBuf;

use uuid::Uuid;

use super::{Decision, Snapshot, describe};
use crate::ai::mcp::{MCPServerState, ParsedTemplatableMCPServerResult};

fn snapshot() -> Snapshot {
    Snapshot {
        id: Uuid::new_v4(),
        definition: 11,
        root: PathBuf::from("/workspace/one"),
        sources: vec![PathBuf::from("/workspace/one/.mcp.json")],
    }
}

#[test]
fn project_approval_rejects_replaced_moved_or_missing_server() {
    let review = snapshot();
    assert!(review.accepts(Decision::Start, Some(&review), None));
    assert!(!review.accepts(Decision::Cancel, Some(&review), None));
    assert!(review.accepts(
        Decision::Start,
        Some(&review),
        Some(MCPServerState::NotRunning)
    ));
    assert!(review.accepts(
        Decision::Start,
        Some(&review),
        Some(MCPServerState::FailedToStart)
    ));
    assert!(!review.accepts(Decision::Start, None, None));
    for current in [
        Snapshot {
            id: Uuid::new_v4(),
            ..review.clone()
        },
        Snapshot {
            definition: 12,
            ..review.clone()
        },
        Snapshot {
            root: PathBuf::from("/workspace/two"),
            ..review.clone()
        },
        Snapshot {
            sources: vec![PathBuf::from("/workspace/one/.agents/.mcp.json")],
            ..review.clone()
        },
    ] {
        assert!(!review.accepts(Decision::Start, Some(&current), None));
    }
}

#[test]
fn project_approval_cannot_start_a_second_process() {
    let review = snapshot();
    for state in [
        MCPServerState::Starting,
        MCPServerState::Authenticating,
        MCPServerState::Running,
        MCPServerState::ShuttingDown,
    ] {
        assert!(!review.accepts(Decision::Start, Some(&review), Some(state)));
    }
}

#[test]
fn project_review_shows_origin_and_keeps_secret_values_out_of_the_modal() {
    let review = snapshot();
    for (definition, visible) in [
        (
            r#"{"demo":{"command":"node","args":["private-argument"],"env":{"TOKEN":"private-env"}}}"#,
            "node",
        ),
        (
            r#"{"demo":{"url":"https://example.test:7443/private-path?token=private-query","headers":{"Authorization":"private-header"}}}"#,
            "https://example.test:7443",
        ),
    ] {
        let install = ParsedTemplatableMCPServerResult::from_user_json(definition)
            .unwrap()
            .pop()
            .unwrap()
            .templatable_mcp_server_installation
            .unwrap();
        let text = describe(&install, &review.root, &review.sources)
            .unwrap()
            .join("\n");
        assert!(text.contains("demo"));
        assert!(text.contains("/workspace/one/.mcp.json"));
        assert!(text.contains(visible));
        assert!(!text.contains("private-"));
    }
}
