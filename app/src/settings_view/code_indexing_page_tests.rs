use remote_server::codebase_index_proto::{RemoteCodebaseIndexState, RemoteCodebaseIndexStatus};

use warp_core::channel::Channel;
use warp_util::host_id::HostId;
use warp_util::standardized_path::StandardizedPath;

use super::{
    CodeIndexingPageAction, INDEXING_DISABLED_ADMIN_TEXT, LSPServerType, RemotePath,
    codebase_indexing_disabled_admin_text, page_search_terms, page_title,
    remote_codebase_index_limit_reached,
};

fn remote_status_with_failure(failure_message: Option<&str>) -> RemoteCodebaseIndexStatus {
    RemoteCodebaseIndexStatus {
        repo_path: "/workspaces/repo".to_string(),
        state: RemoteCodebaseIndexState::Unavailable,
        last_updated_epoch_millis: Some(1),
        progress_completed: None,
        progress_total: None,
        failure_message: failure_message.map(ToOwned::to_owned),
        root_hash: None,
    }
}

#[test]
fn remote_index_limit_failure_is_detected_from_status_message() {
    let status = remote_status_with_failure(Some(
        "Cannot index remote codebase because the maximum number of codebase indexes has been reached.",
    ));

    assert!(remote_codebase_index_limit_reached(&status));
}

#[test]
fn other_unavailable_failures_are_not_index_limit_failures() {
    let status = remote_status_with_failure(Some(
        "Cannot index remote codebase because indexing did not start.",
    ));

    assert!(!remote_codebase_index_limit_reached(&status));
}

#[test]
fn current_team_disabling_indexing_uses_generic_tooltip_text() {
    assert_eq!(
        codebase_indexing_disabled_admin_text(Some("Team A"), true),
        INDEXING_DISABLED_ADMIN_TEXT
    );
}

#[test]
fn other_team_disabling_indexing_names_that_team() {
    assert_eq!(
        codebase_indexing_disabled_admin_text(Some("Team A"), false),
        "Codebase indexing is unavailable because Team A has disabled it."
    );
}

#[test]
fn ownterm_projects_page_rejects_hosted_index_actions_even_for_local_paths() {
    let remote = RemotePath::new(
        HostId::new("test-host".to_string()),
        StandardizedPath::try_new("/workspaces/project").unwrap(),
    );
    for action in [
        CodeIndexingPageAction::ToggleCodebaseContext,
        CodeIndexingPageAction::ToggleAutoIndexing,
        CodeIndexingPageAction::ManualAddDirectory,
        CodeIndexingPageAction::ManualResync("project".into()),
        CodeIndexingPageAction::DeleteIndex("project".into()),
        CodeIndexingPageAction::RequestRemoteIndex(remote.clone()),
        CodeIndexingPageAction::ManualResyncRemote(remote.clone()),
        CodeIndexingPageAction::DeleteRemoteIndex(remote),
        CodeIndexingPageAction::SignupAnonymousUser,
    ] {
        assert!(!action.available_on(Channel::Oss), "{action:?}");
        assert!(action.available_on(Channel::Stable), "{action:?}");
    }
}

#[test]
fn ownterm_projects_page_keeps_language_servers_and_project_rules() {
    for action in [
        CodeIndexingPageAction::OpenProjectRules {
            rule_paths: vec!["AGENTS.md".into()],
        },
        CodeIndexingPageAction::OpenLspLogs {
            log_path: "server.log".into(),
        },
        CodeIndexingPageAction::ToggleLspServer {
            workspace_path: "project".into(),
            server_type: LSPServerType::RustAnalyzer,
            currently_enabled: false,
        },
        CodeIndexingPageAction::EnableSuggestedLspServer {
            workspace_path: "project".into(),
            server_type: LSPServerType::RustAnalyzer,
        },
        CodeIndexingPageAction::InstallAndEnableLspServer {
            workspace_path: "project".into(),
            server_type: LSPServerType::RustAnalyzer,
        },
    ] {
        assert!(action.available_on(Channel::Oss), "{action:?}");
    }
    assert_eq!(page_title(Channel::Oss), "Projects and language servers");
    let terms = page_search_terms(Channel::Oss);
    assert!(!terms.contains("index"));
    assert!(!terms.contains("embedding"));
    assert!(terms.contains("lsp") && terms.contains("rules"));
    assert!(page_search_terms(Channel::Stable).contains("indexing"));
}
