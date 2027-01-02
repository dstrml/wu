use super::{ChatView, Entry, ui};
use crate::{
    chat_style::{hairline, icon, ink, selected_row, text_faint},
    turn_changes::{Direction, FileChange, TurnChanges},
    turn_diff_view::TurnDiffView,
};
use collections::HashSet;
use file_icons::FileIcons;
use gpui::{
    AnyElement, App, AppContext as _, Context, FontWeight, PromptButton, PromptLevel, SharedString,
    TaskExt as _, Window, div, px,
};
use i18n::t;
use std::path::PathBuf;
use ui::{DiffStat, IconName, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Toast, notifications::NotificationId};

const COLLAPSED_FILES: usize = 5;
const MAX_LISTED_FILES: usize = 10;
const CARD_RADIUS: f32 = 10.;
const FILE_ROW_HEIGHT: f32 = 26.;
const HEADER_HEIGHT: f32 = 34.;

struct RevertToast;

fn summary(changes: &TurnChanges) -> SharedString {
    match changes.files.len() {
        1 => t!("1 file changed"),
        count => t!("{count} files changed", count = count),
    }
}

fn file_note(file: &FileChange) -> Option<(SharedString, SharedString)> {
    if file.locked {
        Some((
            t!("can't undo"),
            t!("You or another chat may have changed this file too, so Undo leaves it alone."),
        ))
    } else if file.kept {
        Some((
            t!("left alone"),
            t!("The last undo or redo left this file as it is."),
        ))
    } else if file.undone {
        Some((t!("undone"), t!("The agent's change was undone.")))
    } else if file.before.is_none() {
        Some((t!("new"), t!("The agent made this file.")))
    } else if file.after.is_none() {
        Some((t!("deleted"), t!("The agent deleted this file.")))
    } else {
        None
    }
}

impl ChatView {
    fn changes_at(&self, index: usize, cx: &App) -> Option<TurnChanges> {
        match self.entries(cx).get(index)? {
            Entry::Changes(changes) => Some(changes.clone()),
            _ => None,
        }
    }

    fn unsaved_files(&self, cx: &App) -> HashSet<PathBuf> {
        let other_projects = crate::workspace_windows(cx)
            .into_iter()
            .filter_map(|window| window.read(cx).ok())
            .flat_map(|multi| multi.workspaces())
            .map(|workspace| workspace.read(cx).project());
        std::iter::once(&self.project)
            .chain(other_projects)
            .flat_map(|project| project.read(cx).opened_buffers(cx))
            .filter_map(|buffer| {
                let buffer = buffer.read(cx);
                let file = buffer.file()?.as_local()?;
                buffer.is_dirty().then(|| file.abs_path(cx))
            })
            .collect()
    }

    fn unsure_files(&self, id: &str, cx: &App) -> Vec<(String, PathBuf)> {
        self.entries(cx)
            .iter()
            .filter_map(|entry| match entry {
                Entry::Changes(changes) if changes.id == id => Some(changes),
                _ => None,
            })
            .flat_map(|changes| {
                changes
                    .files
                    .iter()
                    .filter(|file| file.unsure && !file.locked && !file.undone)
                    .map(|file| (file.path.clone(), changes.root.join(&file.path)))
            })
            .collect()
    }

    fn revert_changes(
        &mut self,
        id: String,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unsure: Vec<(String, PathBuf)> = match direction {
            Direction::Undo => self.unsure_files(&id, cx),
            Direction::Redo => Vec::new(),
        };
        let answer = (!unsure.is_empty()).then(|| {
            let mut names: Vec<&str> = unsure.iter().map(|(name, _)| name.as_str()).collect();
            let more = names.len().saturating_sub(MAX_LISTED_FILES);
            names.truncate(MAX_LISTED_FILES);
            let mut list = names.join("\n");
            if more > 0 {
                list.push('\n');
                list.push_str(&t!("and {count} more", count = more));
            }
            window.prompt(
                PromptLevel::Warning,
                &t!("Undo files that may be yours?"),
                Some(&t!(
                    "These changed during the turn, but not through the agent's edit tools. A command it ran may have changed them, or you did:\n\n{files}",
                    files = list
                )),
                &[
                    PromptButton::new(t!("Undo All")),
                    PromptButton::new(t!("Undo Only the Agent's Edits")),
                    PromptButton::cancel(t!("Cancel")),
                ],
                cx,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let skip_unsure = match answer {
                None => false,
                Some(answer) => match answer.await {
                    Ok(0) => false,
                    Ok(1) => true,
                    _ => return anyhow::Ok(()),
                },
            };
            let reverted = this.update(cx, |this, cx| {
                let mut keep = this.unsaved_files(cx);
                let mut skipped = HashSet::default();
                if skip_unsure {
                    skipped.extend(unsure.into_iter().map(|(_, path)| path));
                }
                let asked_to_keep = skipped.len();
                keep.extend(skipped);
                let reverting = this.session.update(cx, |session, cx| {
                    session.revert_changes(&id, direction, keep, cx)
                });
                cx.background_spawn(async move {
                    anyhow::Ok(reverting.await?.saturating_sub(asked_to_keep))
                })
            })?;
            let message = match reverted.await {
                Ok(0) => return anyhow::Ok(()),
                Ok(1) => t!("1 file was left alone because it changed since.").to_string(),
                Ok(count) => t!(
                    "{count} files were left alone because they changed since.",
                    count = count
                )
                .to_string(),
                Err(error) => t!(
                    "Couldn't change the files back: {error}",
                    error = format!("{error:#}")
                )
                .to_string(),
            };
            this.update(cx, |this, cx| {
                this.workspace
                    .update(cx, |workspace, cx| {
                        workspace.show_toast(
                            Toast::new(NotificationId::unique::<RevertToast>(), message).autohide(),
                            cx,
                        )
                    })
                    .log_err();
            })?;
            Ok(())
        })
        .detach_and_log_err(cx);
    }

    fn review_changes(
        &mut self,
        index: usize,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(changes) = self.changes_at(index, cx) else {
            return;
        };
        let session = self.session.clone();
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            workspace
                .update(cx, |workspace, cx| {
                    TurnDiffView::open(workspace, session, changes, path, window, cx)
                })
                .log_err();
        });
    }

    pub(super) fn render_changes(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let Some(Entry::Changes(changes)) = self.entries(cx).get(index) else {
            return div().into_any_element();
        };
        let colors = cx.theme().colors();
        let border = hairline(0.1, cx);
        let (added, removed) = changes.line_counts();
        let expanded = self.expanded_changes.contains(&changes.id);
        let shown = if expanded {
            changes.files.len()
        } else {
            COLLAPSED_FILES
        };
        let hidden = changes.files.len().saturating_sub(shown);
        let session = self.session.read(cx);
        let busy = session.is_working() || session.is_reverting();
        let button = |key: &'static str, label: SharedString, tooltip: Option<SharedString>| {
            let hover = ink(0.07, cx);
            div()
                .id((key, index))
                .flex_none()
                .px(px(8.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_size(ui(12.))
                .text_color(colors.text_muted)
                .cursor_pointer()
                .hover(move |style| style.bg(hover).text_color(colors.text))
                .when_some(tooltip, |this, tooltip| {
                    this.tooltip(Tooltip::text(tooltip))
                })
                .child(label)
        };
        let revert = |direction: Direction| {
            let (key, label, tooltip) = match direction {
                Direction::Redo => (
                    "agent-changes-redo",
                    t!("Redo"),
                    t!("Bring back the agent's changes"),
                ),
                Direction::Undo => (
                    "agent-changes-undo",
                    t!("Undo"),
                    t!("Undo what the agent changed in this turn and keep your own edits"),
                ),
            };
            let id = changes.id.clone();
            button(key, label, Some(tooltip)).map(|this| {
                if busy {
                    this.opacity(0.4).cursor_default()
                } else {
                    this.on_click(cx.listener(move |this, _, window, cx| {
                        this.revert_changes(id.clone(), direction, window, cx)
                    }))
                }
            })
        };
        let header = h_flex()
            .h(px(HEADER_HEIGHT))
            .pl(px(12.))
            .pr(px(6.))
            .gap(px(8.))
            .child(icon(IconName::AgentPen, px(14.), colors.text_muted))
            .child(
                div()
                    .text_size(ui(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text)
                    .child(summary(changes)),
            )
            .child(DiffStat::new(
                ("agent-changes-stat", index),
                added as usize,
                removed as usize,
            ))
            .child(div().flex_1())
            .child(button("agent-changes-review", t!("Review"), None).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.review_changes(index, None, window, cx)
                }),
            ))
            .children(changes.can_undo().then(|| revert(Direction::Undo)))
            .children(changes.is_undone().then(|| revert(Direction::Redo)));
        let row_hover = selected_row(cx);
        let files = changes
            .files
            .iter()
            .take(shown)
            .enumerate()
            .map(|(position, file)| {
                let path = file.path.clone();
                let (folder, name) = match file.path.rsplit_once('/') {
                    Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
                    None => (None, file.path.clone()),
                };
                let file_icon = FileIcons::get_icon(std::path::Path::new(&file.path), cx)
                    .map(Icon::from_path)
                    .unwrap_or_else(|| Icon::new(IconName::AgentDocument))
                    .color(Color::Muted)
                    .size(IconSize::Small);
                let note_key = SharedString::from(format!("agent-changes-{index}-{position}-note"));
                h_flex()
                    .id(SharedString::from(format!(
                        "agent-changes-{index}-{position}"
                    )))
                    .h(px(FILE_ROW_HEIGHT))
                    .px(px(12.))
                    .gap(px(8.))
                    .text_size(ui(12.5))
                    .cursor_pointer()
                    .hover(move |style| style.bg(row_hover))
                    .when(file.undone, |this| this.opacity(0.6))
                    .child(file_icon)
                    .child(
                        div()
                            .flex_none()
                            .max_w_3_4()
                            .truncate()
                            .text_color(colors.text)
                            .when(file.undone || file.after.is_none(), |this| {
                                this.line_through()
                            })
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(text_faint(cx))
                            .children(folder),
                    )
                    .children(file_note(file).map(|(label, tooltip)| {
                        div()
                            .id(note_key)
                            .flex_none()
                            .text_size(ui(11.))
                            .text_color(text_faint(cx))
                            .tooltip(Tooltip::text(tooltip))
                            .child(label)
                    }))
                    .when_some(file.added.zip(file.removed), |this, (added, removed)| {
                        this.child(DiffStat::new(
                            SharedString::from(format!("agent-changes-{index}-{position}-stat")),
                            added as usize,
                            removed as usize,
                        ))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.review_changes(index, Some(path.clone()), window, cx)
                    }))
            })
            .collect::<Vec<_>>();
        let toggle =
            (hidden > 0 || (expanded && changes.files.len() > COLLAPSED_FILES)).then(|| {
                let id = changes.id.clone();
                div()
                    .id(("agent-changes-toggle", index))
                    .debug_selector(|| "agent-changes-toggle".into())
                    .h(px(FILE_ROW_HEIGHT))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .text_size(ui(12.))
                    .text_color(colors.text_muted)
                    .cursor_pointer()
                    .hover(move |style| style.bg(row_hover))
                    .child(if expanded {
                        t!("Show less")
                    } else {
                        t!("Show {count} more", count = hidden)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_changes.remove(&id) {
                            this.expanded_changes.insert(id.clone());
                        }
                        if let Some(row) = this.transcript.row_for_entry(index) {
                            this.list.remeasure_items(row..row + 1);
                        }
                        cx.notify();
                    }))
            });
        v_flex()
            .w_full()
            .overflow_hidden()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(border)
            .debug_selector(|| "agent-changes-card".into())
            .child(header)
            .child(
                v_flex()
                    .py(px(4.))
                    .border_t_1()
                    .border_color(border)
                    .children(files)
                    .children(toggle),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentKind,
        session::tests::{new_store, push_changes},
        turn_changes::Blob,
    };
    use gpui::{Modifiers, TestAppContext, WeakEntity};
    use project::FakeFs;

    #[gpui::test]
    async fn long_lists_of_changed_files_expand(cx: &mut TestAppContext) {
        cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary directory");
        let store = new_store(directory.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
        let session = store.update(cx, |store, cx| {
            store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
        });
        let blob = || {
            Some(Blob {
                oid: "1".into(),
                mode: "100644".into(),
            })
        };
        let files = (0..8)
            .map(|index| FileChange {
                path: format!("src/file{index}.rs"),
                added: Some(1),
                removed: (index > 0).then_some(1),
                before: blob().filter(|_| index > 0),
                after: blob().filter(|_| index != 1),
                locked: index == 2,
                unsure: index == 5,
                undone: index == 3,
                kept: index == 4,
            })
            .collect();
        push_changes(
            &session,
            TurnChanges {
                id: "turn".into(),
                root: directory.path().to_path_buf(),
                files,
            },
            cx,
        );
        let (view, cx) = cx.add_window_view(|window, cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project,
                WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let card_height = |cx: &mut gpui::VisualTestContext| {
            cx.debug_bounds("agent-changes-card")
                .expect("card")
                .size
                .height
        };
        let collapsed = card_height(cx);
        let toggle = cx.debug_bounds("agent-changes-toggle").expect("toggle");
        cx.simulate_click(toggle.center(), Modifiers::default());
        cx.run_until_parked();
        let rows = (card_height(cx) - collapsed) / px(FILE_ROW_HEIGHT);
        assert!((rows - 3.).abs() < 0.1, "three more rows: {rows}");
        view.read_with(cx, |view, _| {
            assert!(view.expanded_changes.contains("turn"))
        });
    }
}
