use super::{ChatView, ui};
use crate::{
    chat_style::{icon, ink},
    worktree_chat::{Finish, finish_worktree},
};
use editor::{MultiBufferOffset, SelectionEffects};
use gpui::{AnyElement, Context, Focusable as _, SharedString, Window, div, px};
use i18n::t;
use ui::{IconName, Tooltip, prelude::*};

const BAR_HEIGHT: f32 = 30.;

impl ChatView {
    pub(super) fn render_worktree_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let session = self.session.read(cx);
        let worktree = session.metadata().worktree.as_ref()?;
        let colors = cx.theme().colors();
        let busy = session.is_finishing_worktree()
            || self.store.read(cx).is_working_in(&worktree.path, cx);
        let button = |key: &'static str, label: SharedString, tooltip: SharedString, finish| {
            let hover = ink(0.07, cx);
            div()
                .id(key)
                .flex_none()
                .h(px(22.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .tooltip(Tooltip::text(tooltip))
                .child(label)
                .map(|this| {
                    if busy {
                        this.opacity(0.4)
                    } else {
                        this.cursor_pointer()
                            .hover(move |style| style.bg(hover).text_color(colors.text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.finish_worktree(finish, window, cx)
                            }))
                    }
                })
        };
        Some(
            h_flex()
                .h(px(BAR_HEIGHT))
                .pl(px(14.))
                .pr(px(8.))
                .gap(px(6.))
                .text_size(ui(12.))
                .text_color(colors.text_muted)
                .child(icon(IconName::AgentGitBranch, px(14.), colors.text_muted))
                .child(
                    div()
                        .id("agent-worktree-name")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tooltip(Tooltip::text(worktree.path.display().to_string()))
                        .child(t!(
                            "Worktree {branch}, from {base}",
                            branch = worktree.branch,
                            base = worktree.base_branch
                        )),
                )
                .child(button(
                    "agent-worktree-merge",
                    t!("Merge"),
                    t!(
                        "Merge into {base} and delete the worktree",
                        base = worktree.base_branch
                    ),
                    Finish::Merge,
                ))
                .child(button(
                    "agent-worktree-delete",
                    t!("Delete"),
                    t!("Delete the worktree and throw its changes away"),
                    Finish::Delete,
                ))
                .into_any_element(),
        )
    }

    fn finish_worktree(&mut self, finish: Finish, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(view), Some(workspace)) = (self.this.upgrade(), self.workspace.upgrade()) else {
            return;
        };
        window.defer(cx, move |window, cx| {
            finish_worktree(finish, &view, &workspace, window, cx)
        });
    }

    pub(crate) fn suggest_message(
        &mut self,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            let draft = composer.text(cx);
            let separator = if draft.trim().is_empty() { "" } else { "\n\n" };
            let end = MultiBufferOffset(draft.len());
            composer.edit([(end..end, format!("{separator}{message}"))], cx);
            let end = MultiBufferOffset(draft.len() + separator.len() + message.len());
            composer.change_selections(SelectionEffects::default(), window, cx, |selections| {
                selections.select_ranges([end..end])
            });
        });
        window.focus(&self.composer.focus_handle(cx), cx);
    }
}
