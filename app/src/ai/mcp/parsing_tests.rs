use super::ParsedTemplatableMCPServerResult;

#[test]
fn config_file_json_ignores_unrelated_settings() {
    // ~/.claude.json contains Claude Code app settings, not MCP servers.
    let claude_code_settings = r#"{
        "numStartups": 37,
        "tipsHistory": { "new-user-warmup": 9 },
        "projects": {},
        "officialMarketplaceAutoInstallAttempted": true,
        "sonnet45MigrationComplete": true
    }"#;

    let servers = ParsedTemplatableMCPServerResult::from_config_file_json(claude_code_settings)
        .expect("valid JSON should not error");
    assert!(
        servers.is_empty(),
        "Claude Code settings should not be parsed as MCP servers"
    );
}

#[test]
fn config_file_json_parses_mcp_servers_key() {
    let json = r#"{
        "mcpServers": {
            "github": {
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-github"]
            }
        }
    }"#;

    let servers = ParsedTemplatableMCPServerResult::from_config_file_json(json)
        .expect("valid JSON should not error");
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].templatable_mcp_server.name, "github");
}

#[test]
fn config_file_json_parses_mcp_dot_servers_key() {
    let json = r#"{
        "mcp": {
            "servers": {
                "my-server": { "command": "uvx", "args": ["mcp-server"] }
            }
        }
    }"#;

    let servers = ParsedTemplatableMCPServerResult::from_config_file_json(json)
        .expect("valid JSON should not error");
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].templatable_mcp_server.name, "my-server");
}

#[test]
fn config_file_json_parses_mcp_underscore_servers_key() {
    let json = r#"{
        "mcp_servers": {
            "s": { "url": "https://example.com/mcp" }
        }
    }"#;

    let servers = ParsedTemplatableMCPServerResult::from_config_file_json(json)
        .expect("valid JSON should not error");
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].templatable_mcp_server.name, "s");
}

#[test]
fn config_file_json_returns_error_for_invalid_json() {
    let result = ParsedTemplatableMCPServerResult::from_config_file_json("not json");
    assert!(result.is_err());
}

#[test]
fn from_user_json_still_accepts_bare_server_map() {
    // The permissive from_user_json should continue to accept bare maps
    // (for UI paste scenarios).
    let json = r#"{
        "github": {
            "command": "npx",
            "args": ["-y", "@modelcontextprotocol/server-github"]
        }
    }"#;

    let servers =
        ParsedTemplatableMCPServerResult::from_user_json(json).expect("should parse bare map");
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].templatable_mcp_server.name, "github");
}

#[test]
fn duplicate_mcp_definitions_are_rejected_before_normalization() {
    for config in [
        r#"{"mcpServers":{"one":{"command":"a"},"\u006fne":{"command":"b"}}}"#,
        r#"{"mcpServers":{"one":{"command":"a","command":"b"}}}"#,
        r#"{"mcpServers":{"one":{"command":"a","env":{"TOKEN":"private","TOKEN":"new"}}}}"#,
        r#"{"mcpServers":{},"mcpServers":{"one":{"command":"a"}}}"#,
    ] {
        for error in [
            super::normalize_mcp_json(config).err(),
            ParsedTemplatableMCPServerResult::from_user_json(config).err(),
            ParsedTemplatableMCPServerResult::from_config_file_json(config).err(),
        ] {
            let message = error
                .expect("ambiguous config must be rejected")
                .to_string();
            assert!(message.contains("duplicate MCP"));
            assert!(!message.contains("private"));
        }
    }
}

#[test]
fn unique_mcp_fields_preserve_nested_json_types() {
    let json = r#"{"a":[true,null,-1,42,1.5,{"name":"server"}],"b":{"name":"other"}}"#;
    let super::UniqueFields(value) = serde_json::from_str(json).unwrap();
    assert_eq!(
        value,
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    );
}

#[cfg(feature = "local_fs")]
#[test]
fn transport_preview_omits_arguments_environment_credentials_and_url_paths() {
    use super::transport_preview;

    let cli = r#"{"example":{"command":"/opt/bin/acme","args":["secret"],"working_directory":"/secret","env":{"SECRET":"secret"}}}"#;
    assert_eq!(
        transport_preview(cli).as_deref(),
        Some("Run \"/opt/bin/acme\" (1 args, 1 env vars, custom working directory)")
    );
    let http = r#"{"example":{"url":"https://user:secret@example.com:8443/secret?key=secret#secret","headers":{"Authorization":"secret"}}}"#;
    assert_eq!(
        transport_preview(http).as_deref(),
        Some("Connect to https://example.com:8443 (1 headers)")
    );
    for rejected in [
        r#"{"example":{"url":"file:///tmp/file"}}"#,
        r#"{"a":{"command":"node"},"b":{"command":"python"}}"#,
        r#"{"example":{"command":""}}"#,
        "{}",
    ] {
        assert_eq!(transport_preview(rejected), None);
    }
    let control = r#"{"example":{"command":"hello\n\u001b[0m\u202e"}}"#;
    let preview = transport_preview(control).unwrap();
    assert!(!preview.contains(['\n', '\x1b', '\u{202e}']));
}
