use std::path::{Path, PathBuf};

use strum::IntoEnumIterator;
use uuid::Uuid;
use warpui::elements::{
    ChildView, ClippedScrollStateHandle, ClippedScrollable, CrossAxisAlignment, Fill, Flex,
    MainAxisAlignment, ParentElement, ScrollbarWidth, Shrinkable, Text,
};
use warpui::{
    AppContext, Element, Entity, SingletonEntity, TypedActionView, View, ViewContext, ViewHandle,
};

use super::{MCPServersListPageView, MCPServersListPageViewEvent};
use crate::ToastStack;
use crate::ai::mcp::{
    FileBasedMCPManager, MCPProvider, MCPServerState, TemplatableMCPServerInstallation, home_dir,
    parsing::installation_preview, templatable_manager::TemplatableMCPServerManager,
};
use crate::appearance::Appearance;
use crate::modal::Modal;
use crate::view_components::DismissibleToast;
use crate::view_components::action_button::{ActionButton, NakedTheme, PrimaryTheme};

pub(super) struct PendingReview {
    pub(super) modal: ViewHandle<Modal<ReviewBody>>,
    token: Uuid,
    snapshot: Snapshot,
}

#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    id: Uuid,
    definition: u64,
    root: PathBuf,
    sources: Vec<PathBuf>,
}

impl Snapshot {
    fn capture(manager: &FileBasedMCPManager, id: Uuid) -> Option<Self> {
        let root = manager.spawn_root_for_installation(id)?;
        let mut sources = Vec::new();
        for provider in MCPProvider::iter() {
            for directory in manager.directory_paths_for_installation_and_provider(id, provider) {
                if directory != root {
                    return None;
                }
                sources.push(directory.join(provider.project_config_path()));
            }
        }
        if sources.is_empty() {
            return None;
        }
        Some(Self {
            id,
            definition: manager.get_hash_by_uuid(id)?,
            root,
            sources,
        })
    }

    fn accepts(
        &self,
        decision: Decision,
        current: Option<&Self>,
        state: Option<MCPServerState>,
    ) -> bool {
        matches!(decision, Decision::Start)
            && current == Some(self)
            && matches!(
                state,
                None | Some(MCPServerState::NotRunning | MCPServerState::FailedToStart)
            )
    }
}

fn describe(
    installation: &TemplatableMCPServerInstallation,
    root: &Path,
    sources: &[PathBuf],
) -> Option<Vec<String>> {
    let mut lines = vec![
        "Starting this server can run project code with your account’s permissions or send data to a network service.".into(),
        format!("Server  {:?}", installation.templatable_mcp_server().name),
        format!("Project  {root:?}"),
    ];
    for path in sources {
        lines.push(format!("Configuration  {path:?}"));
    }
    lines.push(installation_preview(installation)?);
    lines.push("Check the full configuration before starting. Arguments and credential values are hidden. The server may reconnect until stopped.".into());
    Some(lines)
}

impl MCPServersListPageView {
    pub(super) fn review_file_server(&mut self, id: Uuid, ctx: &mut ViewContext<Self>) {
        if self.project_review.is_some() || self.update_modal_state.is_open() {
            return;
        }
        let manager = FileBasedMCPManager::as_ref(ctx);
        let Some(installation) = manager.get_installation_by_uuid(id) else {
            self.refresh_file_based_server_cards(ctx);
            Self::review_failed(ctx);
            return;
        };
        if let Some(home) = home_dir()
            && manager.spawn_root_for_installation(id).as_ref() == Some(&home)
        {
            let installation = installation.clone();
            TemplatableMCPServerManager::handle(ctx).update(ctx, |mgr, ctx| {
                mgr.spawn_ephemeral_server(installation, ctx);
            });
            return;
        }
        let Some(snapshot) = Snapshot::capture(manager, id) else {
            self.refresh_file_based_server_cards(ctx);
            Self::review_failed(ctx);
            return;
        };
        let Some(lines) = describe(installation, &snapshot.root, &snapshot.sources) else {
            self.refresh_file_based_server_cards(ctx);
            Self::review_failed(ctx);
            return;
        };

        let token = Uuid::new_v4();
        let body = ctx.add_typed_action_view(move |ctx| ReviewBody::new(lines, ctx));
        ctx.subscribe_to_view(&body, move |me, _, decision, ctx| {
            me.finish_review(token, *decision, ctx);
        });
        let modal = ctx.add_typed_action_view(move |ctx| {
            Modal::new(Some("Start this project’s MCP server?".into()), body, ctx)
                .with_max_height_percentage(0.8)
        });
        ctx.subscribe_to_view(&modal, move |me, _, _, ctx| {
            me.finish_review(token, Decision::Cancel, ctx);
        });
        ctx.focus(&modal);
        self.project_review = Some(PendingReview {
            modal,
            token,
            snapshot,
        });
        ctx.emit(MCPServersListPageViewEvent::ShowModal);
        ctx.notify();
    }

    fn finish_review(&mut self, token: Uuid, decision: Decision, ctx: &mut ViewContext<Self>) {
        if self.project_review.as_ref().map(|pending| pending.token) != Some(token) {
            return;
        }
        let Some(PendingReview { snapshot, .. }) = self.project_review.take() else {
            return;
        };
        ctx.emit(MCPServersListPageViewEvent::HideModal);
        self.refresh_file_based_server_cards(ctx);
        ctx.notify();
        let manager = FileBasedMCPManager::as_ref(ctx);
        let current = Snapshot::capture(manager, snapshot.id);
        let state = TemplatableMCPServerManager::as_ref(ctx).get_server_state(snapshot.id);
        if !snapshot.accepts(decision, current.as_ref(), state) {
            if matches!(decision, Decision::Start) {
                Self::review_failed(ctx);
            }
            return;
        }
        if let Some(installation) = manager.get_installation_by_uuid(snapshot.id).cloned() {
            TemplatableMCPServerManager::handle(ctx).update(ctx, |mgr, ctx| {
                mgr.spawn_ephemeral_server(installation, ctx);
            });
        }
    }

    fn review_failed(ctx: &mut ViewContext<Self>) {
        let window = ctx.window_id();
        ToastStack::handle(ctx).update(ctx, |stack, ctx| {
            let toast = DismissibleToast::error(
                "MCP server unavailable or changed. Check its configuration and review it again."
                    .to_string(),
            );
            stack.add_ephemeral_toast(toast, window, ctx);
        });
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Decision {
    Cancel,
    Start,
}

pub(super) struct ReviewBody {
    lines: Vec<String>,
    scroll: ClippedScrollStateHandle,
    cancel: ViewHandle<ActionButton>,
    start: ViewHandle<ActionButton>,
}

impl ReviewBody {
    fn new(lines: Vec<String>, ctx: &mut ViewContext<Self>) -> Self {
        let cancel = ctx.add_typed_action_view(|_| {
            ActionButton::new("Cancel", NakedTheme)
                .on_click(|ctx| ctx.dispatch_typed_action(Decision::Cancel))
        });
        let start = ctx.add_typed_action_view(|_| {
            ActionButton::new("Start server", PrimaryTheme)
                .on_click(|ctx| ctx.dispatch_typed_action(Decision::Start))
        });
        Self {
            lines,
            scroll: Default::default(),
            cancel,
            start,
        }
    }
}

impl Entity for ReviewBody {
    type Event = Decision;
}

impl TypedActionView for ReviewBody {
    type Action = Decision;

    fn handle_action(&mut self, action: &Decision, ctx: &mut ViewContext<Self>) {
        ctx.emit(*action);
    }
}

impl View for ReviewBody {
    fn ui_name() -> &'static str {
        "MCPProjectReview"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let mut details = Flex::column()
            .with_spacing(8.)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for line in &self.lines {
            details.add_child(
                Text::new(
                    line.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(theme.active_ui_text_color().into())
                .finish(),
            );
        }
        let scroll = ClippedScrollable::vertical(
            self.scroll.clone(),
            details.finish(),
            ScrollbarWidth::Auto,
            theme.nonactive_ui_text_color().into(),
            theme.active_ui_text_color().into(),
            Fill::None,
        )
        .finish();
        let buttons = Flex::row()
            .with_spacing(12.)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_child(ChildView::new(&self.cancel).finish())
            .with_child(ChildView::new(&self.start).finish())
            .finish();
        Flex::column()
            .with_spacing(16.)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Shrinkable::new(1., scroll).finish())
            .with_child(buttons)
            .finish()
    }
}

#[cfg(test)]
#[path = "project_review_tests.rs"]
mod tests;
