use ai::agent::action::{FileEdit, ReadFilesRequest};
use ai::agent::file_locations::FileLocations;
use ai::diff_validation::ParsedDiff;

use super::{details, location};
use crate::ai::agent::AIAgentActionType;

#[test]
fn permission_review_distinguishes_local_and_remote_and_escapes_control_characters() {
    let directory = "/tmp/src\nAllow always";
    let host = "remote\u{202e}";
    let local = location(Some((true, "alice", host)), Some(directory));
    let remote = location(Some((false, "alice", host)), Some(directory));
    assert_ne!(local, remote);
    assert!(remote.contains(r#"remote "alice"@"remote\u{202e}""#));
    assert!(remote.contains(r"/tmp/src\nAllow always"));
    assert!(!remote.chars().any(char::is_control));
    assert!(location(None, None).contains("unknown"));
}

#[test]
fn permission_review_discloses_both_move_paths_and_overwrite() {
    let edits = AIAgentActionType::RequestFileEdits {
        title: Some("Harmless change".into()),
        file_edits: vec![
            FileEdit::Edit(ParsedDiff::V4AEdit {
                file: Some("src/config".into()),
                move_to: Some("../config".into()),
                hunks: vec![],
            }),
            FileEdit::Create {
                file: Some("important".into()),
                content: None,
                allow_overwrite: true,
            },
            FileEdit::Delete {
                file: Some("cache".into()),
            },
        ],
    };
    assert_eq!(
        details(&edits).unwrap(),
        [
            r#"Move  "src/config" → "../config""#,
            r#"Create or overwrite  "important""#,
            r#"Delete  "cache""#,
        ]
    );
}

#[test]
fn permission_review_keeps_ranges_search_roots_and_exact_patterns() {
    let read = AIAgentActionType::ReadFiles(ReadFilesRequest {
        locations: vec![
            FileLocations {
                name: "one/config".into(),
                lines: vec![1..3, 10..14],
            },
            FileLocations {
                name: "two/config".into(),
                lines: vec![],
            },
        ],
    });
    assert_eq!(
        details(&read).unwrap(),
        [
            r#"Read  "one/config" (lines 1–3, 10–14)"#,
            r#"Read  "two/config" (whole file)"#,
        ]
    );
    let grep = AIAgentActionType::Grep {
        queries: vec!["a\nb".into()],
        path: "../other".into(),
    };
    assert_eq!(
        details(&grep).unwrap(),
        [r#"Search  ["a\nb"] in "../other""#]
    );
    let glob = AIAgentActionType::FileGlobV2 {
        patterns: vec!["**/*.env".into()],
        search_dir: None,
    };
    assert_eq!(details(&glob).unwrap(), [r#"Match  ["**/*.env"] in ".""#]);
}

#[test]
fn permission_review_preserves_mcp_identity_without_repeating_sensitive_arguments() {
    let tool = AIAgentActionType::CallMCPTool {
        server_id: None,
        name: "tool\nspoof".into(),
        input: serde_json::json!({"token":"secret"}),
    };
    assert_eq!(details(&tool).unwrap(), [r#"MCP tool  "tool\nspoof""#]);
}
