use std::path::{Path, PathBuf};

use ownterm_provider::{RulePreview, preview_rule, revoke_rule, trust_rule};
use warp_core::channel::{Channel, ChannelState};
use warpui::elements::{ChildView, CrossAxisAlignment, Flex, ParentElement, Text};
use warpui::platform::FilePickerConfiguration;
use warpui::{
    AppContext, Element, Entity, ModelContext, SingletonEntity, TypedActionView, View, ViewContext,
    ViewHandle, WindowId,
};

use crate::appearance::Appearance;
use crate::view_components::DismissibleToast;
use crate::view_components::action_button::{ActionButton, ButtonSize, SecondaryTheme};
use crate::workspace::{ActiveSession, ToastStack};

const HOOKS: &str = ".cursor/hooks.json";
const FILES: &[&str] = &[
    ".ownterm/rules.md",
    "AGENTS.md",
    "CLAUDE.md",
    "WARP.md",
    ".cursorrules",
    HOOKS,
];

fn candidates(root: &Path) -> Vec<&'static str> {
    if !root.is_absolute() || dirs::home_dir().as_deref() == Some(root) {
        return Vec::new();
    }
    FILES
        .iter()
        .copied()
        .filter(|file| {
            let path = root.join(file);
            path.parent().is_some_and(|parent| {
                (parent == root || parent.symlink_metadata().is_ok_and(|m| m.is_dir()))
                    && path.symlink_metadata().is_ok()
            })
        })
        .collect()
}

pub(crate) fn notify_if_present(
    root: &Path,
    window: WindowId,
    ctx: &mut ModelContext<ActiveSession>,
) {
    if !ctx.has_singleton_model::<ToastStack>() || ChannelState::channel() != Channel::Oss {
        return;
    }
    let root = root.to_owned();
    let _ = ctx.spawn(
        async move { (candidates(&root), root) },
        move |active, (files, root), ctx| {
            if files.is_empty() || active.path_if_local(window) != Some(root.as_path()) {
                return;
            }
            let message = format!(
                "Found {}. Review in Settings → Agent → Project trust.",
                files.join(", ")
            );
            ToastStack::handle(ctx).update(ctx, |stack, ctx| {
                stack.add_ephemeral_toast(DismissibleToast::default(message), window, ctx);
            });
        },
    );
}

fn pages(content: &str) -> Vec<String> {
    let mut pages = vec![String::new()];
    let mut lines = 1;
    let mut width = 0;
    for c in content.chars() {
        let escaped = if c == '\n' {
            "\n".to_owned()
        } else {
            c.escape_debug().to_string()
        };
        if c == '\n' || width + escaped.len() > 60 {
            width = 0;
            if lines == 12 {
                pages.push(String::new());
                lines = 1;
            } else {
                lines += 1;
                pages.last_mut().unwrap().push('\n');
            }
        }
        if c != '\n' {
            width += escaped.len();
            pages.last_mut().unwrap().push_str(&escaped);
        }
    }
    pages
}

struct Review {
    file: &'static str,
    preview: RulePreview,
    pages: Vec<String>,
    page: usize,
}

impl Review {
    fn new(file: &'static str, preview: RulePreview) -> Self {
        Self {
            file,
            pages: pages(&preview.content),
            preview,
            page: 0,
        }
    }

    fn accepts(&self, decision: &Decision) -> bool {
        self.file != HOOKS
            && match decision {
                Decision::Approve => !self.preview.trusted && self.page + 1 == self.pages.len(),
                Decision::Revoke => true,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Approve,
    Revoke,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewAction {
    Choose,
    Open(PathBuf),
    Current,
    Show(&'static str),
    Page(usize),
    Decide(Decision, PathBuf, String),
}

#[derive(Default)]
pub(crate) struct ProjectReviewView {
    root: Option<PathBuf>,
    files: Vec<&'static str>,
    review: Option<Review>,
    buttons: Vec<ViewHandle<ActionButton>>,
    busy: bool,
    notice: &'static str,
}

impl ProjectReviewView {
    pub(crate) fn new(ctx: &mut ViewContext<Self>) -> Self {
        let mut view = Self::default();
        view.buttons(ctx);
        view
    }

    fn buttons(&mut self, ctx: &mut ViewContext<Self>) {
        self.buttons.clear();
        let mut add = |label: &'static str, action: ReviewAction| {
            self.buttons.push(ctx.add_typed_action_view(move |_| {
                ActionButton::new(label, SecondaryTheme)
                    .with_size(ButtonSize::Small)
                    .on_click(move |ctx| {
                        ctx.dispatch_typed_action(action.clone());
                    })
            }));
        };
        add("Review current folder", ReviewAction::Current);
        add("Choose local folder", ReviewAction::Choose);
        for &file in &self.files {
            add(file, ReviewAction::Show(file));
        }
        if let Some(review) = &self.review {
            if review.page > 0 {
                add("Previous page", ReviewAction::Page(review.page - 1));
            }
            if review.page + 1 < review.pages.len() {
                add("Next page", ReviewAction::Page(review.page + 1));
            }
            for (label, decision) in [
                ("Trust this version", Decision::Approve),
                ("Revoke trust for this path", Decision::Revoke),
            ] {
                if review.accepts(&decision) {
                    add(
                        label,
                        ReviewAction::Decide(
                            decision,
                            review.preview.path.clone(),
                            review.preview.sha256.clone(),
                        ),
                    );
                }
            }
        }
    }

    fn scan(&mut self, root: PathBuf, ctx: &mut ViewContext<Self>) {
        self.review = None;
        self.files.clear();
        self.busy = true;
        let _ = ctx.spawn(
            async move { (candidates(&root), root) },
            |view, (files, root), ctx| {
                view.busy = false;
                view.root = Some(root);
                view.notice = if files.is_empty() {
                    "No supported files here. Choose a local project folder."
                } else {
                    "Select a file to preview it."
                };
                view.files = files;
                view.buttons(ctx);
                ctx.notify();
            },
        );
    }

    fn load(
        &mut self,
        file: &'static str,
        decision: Option<(Decision, String)>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if !self.files.contains(&file) {
            return;
        }
        self.busy = true;
        self.review = None;
        let _ = ctx.spawn(
            async move {
                let path = Path::new(file);
                let notice = match decision {
                    Some((Decision::Approve, hash)) if file != HOOKS => {
                        match trust_rule(&root, path, &hash) {
                            Ok(()) => "Approved this version for use in model prompts.",
                            Err(_) => "Approval failed. Check the current version and permissions.",
                        }
                    }
                    Some((Decision::Revoke, _)) if file != HOOKS => {
                        match revoke_rule(&root, path) {
                            Ok(()) => "Revoked trust for this path.",
                            Err(_) => "Revocation failed. Check permissions.",
                        }
                    }
                    _ => "",
                };
                (
                    preview_rule(&root, path)
                        .ok()
                        .map(|preview| Review::new(file, preview)),
                    notice,
                )
            },
            |view, (review, notice), ctx| {
                view.busy = false;
                view.notice = if review.is_none() && notice.is_empty() {
                    "Cannot preview. Use UTF-8 without links, up to 256 KiB."
                } else {
                    notice
                };
                view.review = review;
                view.buttons(ctx);
                ctx.notify();
            },
        );
    }
}

impl TypedActionView for ProjectReviewView {
    type Action = ReviewAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        if self.busy {
            return;
        }
        match action {
            ReviewAction::Choose => ctx.open_file_picker(
                |result, ctx| {
                    if let Ok(paths) = result
                        && let Some(path) = paths.first()
                    {
                        ctx.dispatch_typed_action_deferred(ReviewAction::Open(PathBuf::from(path)));
                    }
                },
                FilePickerConfiguration::new().folders_only(),
            ),
            ReviewAction::Open(root) => self.scan(root.clone(), ctx),
            ReviewAction::Current => {
                let active = ActiveSession::as_ref(ctx);
                let window = ctx.window_id();
                if active
                    .session(window)
                    .is_some_and(|s| s.is_local() && !s.is_wsl())
                    && let Some(root) = active.path_if_local(window)
                {
                    self.scan(root.to_owned(), ctx);
                } else {
                    self.root = None;
                    self.files.clear();
                    self.review = None;
                    self.notice =
                        "No local terminal in this window. Choose a local project folder.";
                    self.buttons(ctx);
                }
            }
            ReviewAction::Show(file) => self.load(file, None, ctx),
            ReviewAction::Page(page) => {
                if let Some(review) = &mut self.review
                    && *page < review.pages.len()
                    && page.abs_diff(review.page) == 1
                {
                    review.page = *page;
                    self.buttons(ctx);
                }
            }
            ReviewAction::Decide(decision, path, hash) => {
                if let Some(review) = &self.review
                    && review.accepts(decision)
                    && review.preview.path == *path
                    && review.preview.sha256 == *hash
                {
                    self.load(review.file, Some((decision.clone(), hash.clone())), ctx);
                }
            }
        }
        ctx.notify();
    }
}

impl Entity for ProjectReviewView {
    type Event = ();
}

impl View for ProjectReviewView {
    fn ui_name() -> &'static str {
        "ProjectReviewView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.);
        let text = |value: String| {
            Text::new(value, appearance.ui_font_family(), 12.)
                .with_color(appearance.theme().active_ui_text_color().into())
                .finish()
        };
        column.add_child(text(
            "Approved rules may be sent to your model. Edits require a new review. \
             Project hooks stay inactive. Servers require separate permission."
                .into(),
        ));
        if self.busy {
            column.add_child(text("Checking project files…".into()));
            return column.finish();
        }
        if let Some(root) = &self.root {
            column.add_child(text(format!(
                "Folder  {}",
                root.display().to_string().escape_debug()
            )));
        }
        if !self.notice.is_empty() {
            column.add_child(text(self.notice.to_owned()));
        }
        let (select, actions) = self.buttons.split_at(2 + self.files.len());
        for button in select {
            column.add_child(ChildView::new(button).finish());
        }
        if let Some(review) = &self.review {
            let status = if review.file == HOOKS {
                "Inactive · preview only"
            } else if review.preview.trusted {
                "Trusted version"
            } else {
                "Untrusted version"
            };
            column.add_child(text(format!(
                "{} · {status} · Page {} of {}",
                review.file,
                review.page + 1,
                review.pages.len()
            )));
            column.add_child(text(format!("SHA-256  {}", review.preview.sha256)));
            column.add_child(text("File contents (escaped)".into()));
            column.add_child(text(review.pages[review.page].clone()));
            column.add_child(text("End of preview page".into()));
        }
        for button in actions {
            column.add_child(ChildView::new(button).finish());
        }
        column.finish()
    }
}

#[cfg(test)]
#[path = "project_review_tests.rs"]
mod tests;
