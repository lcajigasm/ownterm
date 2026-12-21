use ai::agent::action::FileEdit;
use ai::diff_validation::ParsedDiff;
use uuid::Uuid;
use warpui::elements::{Container, CrossAxisAlignment, Flex, ParentElement, Text};
use warpui::{AppContext, Element, SingletonEntity};

use super::Props;
use crate::ai::agent::{AIAgentAction, AIAgentActionType};
use crate::ai::blocklist::TOOL_APPROVAL_TTL;
use crate::ai::blocklist::block::AutonomySettingSpeedbump;
use crate::appearance::Appearance;

fn location(session: Option<(bool, &str, &str)>, directory: Option<&str>) -> String {
    let host = match session {
        Some((local, user, host)) => {
            let kind = if local { "local" } else { "remote" };
            format!("{kind} {user:?}@{host:?}")
        }
        None => "unknown".to_owned(),
    };
    let cwd = directory
        .map(|path| format!("{path:?}"))
        .unwrap_or_else(|| "unknown".into());
    format!("Session  {host}   ·   Directory  {cwd}")
}

fn edit_target(edit: &FileEdit) -> String {
    let path = edit.file().unwrap_or("<unknown>");
    match edit {
        FileEdit::Create {
            allow_overwrite: true,
            ..
        } => format!("Create or overwrite  {path:?}"),
        FileEdit::Create { .. } => format!("Create  {path:?}"),
        FileEdit::Delete { .. } => format!("Delete  {path:?}"),
        FileEdit::Edit(ParsedDiff::V4AEdit {
            move_to: Some(dest),
            ..
        }) => {
            format!("Move  {path:?} → {dest:?}")
        }
        FileEdit::Edit(_) => format!("Edit  {path:?}"),
    }
}

fn details(action: &AIAgentActionType) -> Option<Vec<String>> {
    match action {
        // The editable command and diff viewers below are authoritative after user edits.
        AIAgentActionType::RequestCommandOutput { .. } => Some(Vec::new()),
        AIAgentActionType::RequestFileEdits { file_edits, .. } => {
            Some(file_edits.iter().map(edit_target).collect())
        }
        AIAgentActionType::ReadFiles(request) => Some(
            request
                .locations
                .iter()
                .map(|file| {
                    let ranges = if file.lines.is_empty() {
                        "whole file".to_owned()
                    } else {
                        let lines = file
                            .lines
                            .iter()
                            .map(|range| format!("{}–{}", range.start, range.end))
                            .collect::<Vec<_>>()
                            .join(", ");
                        format!("lines {lines}")
                    };
                    format!("Read  {:?} ({ranges})", file.name)
                })
                .collect(),
        ),
        AIAgentActionType::Grep { queries, path } => {
            Some(vec![format!("Search  {queries:?} in {path:?}")])
        }
        AIAgentActionType::FileGlob { patterns, path }
        | AIAgentActionType::FileGlobV2 {
            patterns,
            search_dir: path,
        } => {
            let root = path.as_deref().unwrap_or(".");
            Some(vec![format!("Match  {patterns:?} in {root:?}")])
        }
        AIAgentActionType::CallMCPTool { name, .. } => Some(vec![format!("MCP tool  {name:?}")]),
        AIAgentActionType::ReadMCPResource { name, uri, .. } => {
            let resource = uri.as_ref().unwrap_or(name);
            Some(vec![format!("MCP resource  {resource:?}")])
        }
        AIAgentActionType::ReadShellCommandOutput { block_id, .. } => {
            Some(vec![format!("Read terminal output  {block_id:?}")])
        }
        AIAgentActionType::WriteToLongRunningShellCommand {
            block_id,
            input,
            mode,
        } => Some(vec![format!(
            "Terminal input for {block_id:?}  {input:?} ({mode:?})"
        )]),
        _ => None,
    }
}

fn mcp_destination(id: Option<Uuid>, app: &AppContext) -> String {
    use crate::ai::mcp::templatable_manager::TemplatableMCPServerManager;

    let Some(id) = id else {
        return "MCP server unspecified".into();
    };
    #[cfg(all(feature = "local_fs", not(target_family = "wasm")))]
    {
        use crate::ai::mcp::{FileBasedMCPManager, parsing::installation_preview};
        let files = FileBasedMCPManager::as_ref(app);
        if let Some(installation) = files
            .get_installation_by_uuid(id)
            .or_else(|| TemplatableMCPServerManager::as_ref(app).get_installed_server(&id))
            && let Some(target) = installation_preview(installation)
        {
            let name = &installation.templatable_mcp_server().name;
            let root = files
                .spawn_root_for_installation(id)
                .map(|path| format!(" · Configuration root {path:?}"))
                .unwrap_or_default();
            return format!("Server  {name:?} ({id}) · {target}{root}");
        }
    }
    let name =
        TemplatableMCPServerManager::get_mcp_name(&id, app).unwrap_or_else(|| "unknown".into());
    format!("Server  {name:?} ({id}) · Destination unknown")
}

pub(super) fn render(
    props: Props,
    action: &AIAgentAction,
    app: &AppContext,
) -> Option<Box<dyn Element>> {
    let mut details = details(&action.action)?;
    if let AIAgentActionType::CallMCPTool { server_id, .. }
    | AIAgentActionType::ReadMCPResource { server_id, .. } = &action.action
    {
        details.push(mcp_destination(*server_id, app));
    }
    let active = props.active_session.as_ref(app);
    let session = active.session(app);
    let target = location(
        session
            .as_deref()
            .map(|s| (s.is_local(), s.user(), s.hostname())),
        active.current_working_directory().map(String::as_str),
    );
    let scope = match props.autonomy_setting_speedbump {
        AutonomySettingSpeedbump::ShouldShowForFileAccess {
            action_id,
            checked: true,
            ..
        } if action_id == &action.id => "Also allow future file reads for coding tasks",
        AutonomySettingSpeedbump::ShouldShowForAutoexecutingReadonlyCommands {
            action_id,
            checked: true,
            ..
        } if action_id == &action.id => "Also change the read-only command preference",
        _ => "Allow once",
    };
    let minutes = TOOL_APPROVAL_TTL.as_secs() / 60;
    let approval = format!("{scope}   ·   Request expires after {minutes} min");
    let appearance = Appearance::as_ref(app);
    let theme = appearance.theme();
    let mut review = Flex::column()
        .with_spacing(4.)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for line in [approval, target].into_iter().chain(details) {
        review.add_child(
            Text::new(line, appearance.ui_font_family(), appearance.ui_font_size())
                .with_color(theme.active_ui_text_color().into())
                .finish(),
        );
    }
    Some(
        Container::new(review.finish())
            .with_uniform_padding(8.)
            .with_background(theme.surface_1())
            .finish(),
    )
}

#[cfg(test)]
#[path = "permission_review_tests.rs"]
mod tests;
