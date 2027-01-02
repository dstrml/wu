use super::{ChatView, ui};
use crate::{
    AgentChatSettings,
    agent_panel::{chat_roots, create_session, new_chat_kind, open_chat, open_chat_in, store_for},
    chat_style::{accent, ink, text_faint},
};
use collections::HashSet;
use editor::{
    Anchor, Editor, EditorEvent, LineCommentHandler, MultiBufferOffset, SelectionEffects,
    display_map::{BlockContext, BlockPlacement, BlockProperties, BlockStyle, CustomBlockId},
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, IntoElement, ParentElement, Render, SharedString,
    Styled, Subscription, TextStyleRefinement, WeakEntity, Window, div, px,
};
use i18n::t;
use language::{File, Point};
use multi_buffer::{MultiBufferRow, MultiBufferSnapshot, ToOffset as _, ToPoint as _};
use project::ProjectPath;
use settings::{Settings as _, SettingsStore};
use std::{
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use ui::{IconButton, IconName, Tooltip, prelude::*};
use util::ResultExt as _;
use workspace::{Toast, Workspace, notifications::NotificationId};
use wu_actions::agent_chat::{AddSelectionToChat, CommentForAgent};

const MAX_QUOTED_LINES: usize = 100;
const MAX_QUOTED_BYTES: usize = 20_000;
const MAX_PROMPT_LINES: u32 = 8;
const CARD_COLUMNS: usize = 90;
const LABEL_CHARS: usize = 40;

struct AddedToChatToast;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Version {
    Current,
    Removed,
    Old,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CodeReference {
    path: Option<PathBuf>,
    lines: RangeInclusive<u32>,
    version: Version,
    code: Vec<String>,
}

impl CodeReference {
    fn location(&self, cwd: &Path) -> String {
        let path = match &self.path {
            Some(path) => super::completion::mention_text(path, false, cwd),
            None => t!("untitled").to_string(),
        };
        let (first, last) = (self.lines.start(), self.lines.end());
        let lines = if first == last {
            first.to_string()
        } else {
            format!("{first}-{last}")
        };
        let version = match self.version {
            Version::Current => "",
            Version::Removed => " (removed)",
            Version::Old => " (in the old version)",
        };
        format!("{path}:{lines}{version}")
    }

    fn label(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| t!("untitled").to_string());
        let (first, last) = (self.lines.start(), self.lines.end());
        if first == last {
            format!("{name}:{first}")
        } else {
            format!("{name}:{first}-{last}")
        }
    }

    fn message(&self, cwd: &Path) -> String {
        let mut message = self.location(cwd);
        for line in &self.code {
            message.push_str("\n> ");
            message.push_str(line);
        }
        message
    }
}

pub(super) struct PendingComment {
    range: Range<Anchor>,
    editor: WeakEntity<Editor>,
    card: CustomBlockId,
}

fn selected_rows(editor: &Entity<Editor>, cx: &mut App) -> Vec<Range<u32>> {
    editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        let mut rows: Vec<Range<u32>> = Vec::new();
        for selection in editor.selections.all::<Point>(&snapshot) {
            let (start, end) = (selection.start, selection.end);
            let last = if end.column == 0 && end.row > start.row {
                end.row - 1
            } else {
                end.row
            };
            match rows.last_mut() {
                Some(previous) if start.row <= previous.end => {
                    previous.end = previous.end.max(last + 1)
                }
                _ => rows.push(start.row..last + 1),
            }
        }
        rows
    })
}

fn path_of(editor: &Editor, file: &Arc<dyn File>, cx: &App) -> Option<PathBuf> {
    if let Some(local) = file.as_local() {
        return Some(local.abs_path(cx));
    }
    let location = ProjectPath {
        worktree_id: file.worktree_id(cx),
        path: file.path().clone(),
    };
    editor
        .project()
        .and_then(|project| project.read(cx).absolute_path(&location, cx))
        .or_else(|| Some(file.full_path(cx)))
}

fn file_path(
    editor: &Editor,
    snapshot: &MultiBufferSnapshot,
    row: u32,
    cx: &App,
) -> Option<PathBuf> {
    let position = Point::new(row, 0);
    let (main_buffer, _) = snapshot.excerpt_containing(position..position)?;
    if let Some(file) = main_buffer.file() {
        return path_of(editor, file, cx);
    }
    let (buffer, _) = snapshot.point_to_buffer_point(position)?;
    let key = snapshot.path_for_buffer(buffer.remote_id())?;
    (!key.path.is_empty() && !snapshot.is_singleton()).then(|| key.path.as_std_path().to_path_buf())
}

fn code_references(editor: &Entity<Editor>, cx: &mut App) -> Vec<CodeReference> {
    let selected = selected_rows(editor, cx);
    let editor = editor.read(cx);
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut references: Vec<CodeReference> = Vec::new();
    for rows in selected {
        let infos = snapshot.row_infos(MultiBufferRow(rows.start));
        for (row, info) in rows.clone().zip(infos) {
            let Some((buffer, position)) = snapshot.point_to_buffer_point(Point::new(row, 0))
            else {
                continue;
            };
            let path = file_path(editor, &snapshot, row, cx);
            let version = if info.diff_status.is_some_and(|status| status.is_deleted()) {
                Version::Removed
            } else if path.is_some() && buffer.file().is_none() {
                Version::Old
            } else {
                Version::Current
            };
            let line = position.row + 1;
            let length = snapshot.line_len(MultiBufferRow(row));
            let text: String = snapshot
                .text_for_range(Point::new(row, 0)..Point::new(row, length))
                .collect();
            match references.last_mut() {
                Some(previous)
                    if previous.path == path
                        && previous.version == version
                        && previous.lines.end() + 1 == line =>
                {
                    previous.lines = *previous.lines.start()..=line;
                    previous.code.push(text);
                }
                _ => references.push(CodeReference {
                    path,
                    lines: line..=line,
                    version,
                    code: vec![text],
                }),
            }
        }
    }
    for reference in &mut references {
        let bytes: usize = reference.code.iter().map(String::len).sum();
        let is_long = reference.code.len() > MAX_QUOTED_LINES || bytes > MAX_QUOTED_BYTES;
        if is_long && reference.path.is_some() && reference.version == Version::Current {
            reference.code.clear();
        }
    }
    references
}

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|editor: &mut Editor, window, cx| {
        if window.is_none() || !editor.mode().is_full() {
            return;
        }
        let this = cx.weak_entity();
        editor
            .register_action({
                let this = this.clone();
                move |_: &AddSelectionToChat, window, cx| {
                    if let Some(editor) = this.upgrade() {
                        add_selection_to_chat(&editor, window, cx);
                    }
                }
            })
            .detach();
        editor
            .register_action(move |_: &CommentForAgent, window, cx| {
                if let Some(editor) = this.upgrade() {
                    comment_on_selection(&editor, window, cx);
                }
            })
            .detach();
    })
    .detach();
    offer_comments(cx);
    cx.observe_global::<SettingsStore>(offer_comments).detach();
}

fn offer_comments(cx: &mut App) {
    let enabled = AgentChatSettings::get_global(cx).enabled;
    if enabled == cx.has_global::<LineCommentHandler>() {
        return;
    }
    if !enabled {
        cx.remove_global::<LineCommentHandler>();
        return;
    }
    cx.set_global(LineCommentHandler(Rc::new(
        |editor, position, window, cx| {
            let snapshot = editor.display_snapshot(cx);
            let buffer = snapshot.buffer_snapshot();
            let row = position.to_point(buffer).row;
            let inside_selection =
                editor
                    .selections
                    .all::<Point>(&snapshot)
                    .iter()
                    .any(|selection| {
                        !selection.is_empty()
                            && (selection.start.row..=selection.end.row).contains(&row)
                    });
            if !inside_selection {
                let start = Point::new(row, 0);
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                    selections.select_ranges([start..start])
                });
            }
            let editor = cx.entity();
            window.defer(cx, move |window, cx| {
                comment_on_selection(&editor, window, cx);
            });
        },
    )));
}

fn add_selection_to_chat(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let references = code_references(editor, cx);
    let Some(workspace) = editor.read(cx).workspace() else {
        return;
    };
    if references.is_empty() {
        return;
    }
    window.defer(cx, move |window, cx| {
        workspace.update(cx, |workspace, cx| {
            let view = match chat_to_use(workspace, cx) {
                Some(view) => {
                    let session = view.read(cx).session().clone();
                    open_chat(workspace, session, window, cx);
                    view
                }
                None => {
                    let Some(view) = start_chat(workspace, false, window, cx) else {
                        return;
                    };
                    view
                }
            };
            view.update(cx, |view, cx| {
                for reference in references.chunks(1) {
                    view.add_reference(reference, None, window, cx);
                }
                window.focus(&view.composer.focus_handle(cx), cx);
            });
        });
    });
}

fn is_shown(workspace: &Workspace, view: &Entity<ChatView>, cx: &App) -> bool {
    crate::chat_panel::visible_chat(workspace, cx).as_ref() == Some(view)
        || workspace.panes().iter().any(|pane| {
            pane.read(cx)
                .active_item()
                .is_some_and(|item| item.item_id() == view.entity_id())
        })
}

fn chat_to_use(workspace: &Workspace, cx: &App) -> Option<Entity<ChatView>> {
    let is_chat = |view: &Entity<ChatView>| !view.read(cx).is_subagent();
    crate::chat_panel::visible_chat(workspace, cx)
        .or_else(|| {
            workspace.panes().iter().find_map(|pane| {
                pane.read(cx)
                    .active_item()?
                    .downcast::<ChatView>()
                    .filter(is_chat)
            })
        })
        .or_else(|| {
            workspace
                .panes()
                .iter()
                .flat_map(|pane| {
                    let pane = pane.read(cx);
                    let last_shown = |view: &Entity<ChatView>| {
                        pane.activation_history()
                            .iter()
                            .find(|entry| entry.entity_id == view.entity_id())
                            .map(|entry| entry.timestamp)
                    };
                    pane.items_of_type::<ChatView>()
                        .filter(is_chat)
                        .map(|view| (last_shown(&view), view))
                        .collect::<Vec<_>>()
                })
                .max_by_key(|(shown, _)| *shown)
                .map(|(_, view)| view)
        })
        .or_else(|| {
            workspace
                .panel::<crate::ChatPanel>(cx)?
                .read(cx)
                .active_chat(cx)
        })
}

fn start_chat(
    workspace: &mut Workspace,
    beside: bool,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Option<Entity<ChatView>> {
    let roots = chat_roots(workspace.project(), cx);
    let store = store_for(workspace, cx);
    let kind = new_chat_kind(&store, &roots, cx)?;
    let session = create_session(workspace, kind, cx)?;
    open_chat_in(workspace, session.clone(), beside, window, cx);
    crate::agent_panel::chat_view_for(workspace, &session, cx)
}

fn comment_on_selection(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    if editor.read(cx).workspace().is_none() {
        return;
    }
    let references = code_references(editor, cx);
    if references.is_empty() {
        return;
    }
    let Some(rows) = selected_rows(editor, cx).pop() else {
        return;
    };
    let weak_editor = editor.downgrade();
    editor.update(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let last_row = rows.end.saturating_sub(1);
        let end = Point::new(last_row, snapshot.line_len(MultiBufferRow(last_row)));
        let position = snapshot.anchor_after(end);
        let prompt = cx.new(|cx| CommentPrompt::new(weak_editor, references, position, window, cx));
        let block = BlockProperties {
            placement: BlockPlacement::Below(position),
            height: Some(CommentPrompt::height(1)),
            style: BlockStyle::Sticky,
            render: Arc::new({
                let prompt = prompt.clone();
                move |cx| {
                    let inset = gutter_inset(cx);
                    let right = cx.margins.right;
                    prompt.update(cx.app, |prompt, _| prompt.insets = (inset, right));
                    prompt.clone().into_any_element()
                }
            }),
            priority: 0,
        };
        let block = editor.insert_blocks([block], None, cx).into_iter().next();
        window.focus(&prompt.focus_handle(cx), cx);
        prompt.update(cx, |prompt, _| prompt.block = block);
    });
}

fn gutter_inset(cx: &BlockContext) -> Pixels {
    cx.margins.gutter.full_width()
}

struct CommentPrompt {
    input: Entity<Editor>,
    editor: WeakEntity<Editor>,
    references: Vec<CodeReference>,
    position: Anchor,
    block: Option<CustomBlockId>,
    lines: u32,
    insets: (Pixels, Pixels),
    _subscription: Subscription,
}

impl CommentPrompt {
    fn new(
        editor: WeakEntity<Editor>,
        references: Vec<CodeReference>,
        position: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = Editor::auto_height(1, MAX_PROMPT_LINES as usize, window, cx);
            input.set_placeholder_text(&t!("Tell the agent what to change here…"), window, cx);
            input.set_text_style_refinement(TextStyleRefinement {
                font_size: Some(ui(13.).into()),
                line_height: Some(ui(20.).into()),
                ..Default::default()
            });
            input
        });
        let subscription = cx.subscribe(&input, |this, input, event: &EditorEvent, cx| {
            if !matches!(event, EditorEvent::BufferEdited) {
                return;
            }
            let lines = input
                .update(cx, |input, cx| input.max_point(cx).row().0 + 1)
                .min(MAX_PROMPT_LINES);
            if lines == this.lines {
                return;
            }
            this.lines = lines;
            if let Some(block) = this.block {
                this.editor
                    .update(cx, |editor, cx| {
                        editor.resize_blocks(
                            [(block, Self::height(lines))].into_iter().collect(),
                            None,
                            cx,
                        )
                    })
                    .ok();
            }
        });
        Self {
            input,
            editor,
            references,
            position,
            block: None,
            lines: 1,
            insets: Default::default(),
            _subscription: subscription,
        }
    }

    fn height(lines: u32) -> u32 {
        lines + 2
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| {
                editor.remove_blocks(self.block.take().into_iter().collect(), None, cx);
                window.focus(&editor.focus_handle(cx), cx);
            })
            .ok();
    }

    fn cancel(&mut self, _: &menu::Cancel, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn confirm(&mut self, _: &menu::Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let comment = self.input.read(cx).text(cx).trim().to_string();
        self.close(window, cx);
        if comment.is_empty() {
            return;
        }
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let Some(workspace) = editor.read(cx).workspace() else {
            return;
        };
        let references = std::mem::take(&mut self.references);
        let position = self.position;
        window.defer(cx, move |window, cx| {
            workspace.update(cx, |workspace, cx| {
                add_comment(workspace, editor, position, references, comment, window, cx)
            });
        });
    }
}

fn add_comment(
    workspace: &mut Workspace,
    editor: Entity<Editor>,
    position: Anchor,
    references: Vec<CodeReference>,
    comment: String,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let view = match chat_to_use(workspace, cx) {
        Some(view) => view,
        None => {
            let Some(view) = start_chat(workspace, true, window, cx) else {
                return;
            };
            let editor = editor.clone();
            window.defer(cx, move |window, cx| {
                window.focus(&editor.focus_handle(cx), cx)
            });
            view
        }
    };
    if !is_shown(workspace, &view, cx) {
        workspace.show_toast(
            Toast::new(
                NotificationId::unique::<AddedToChatToast>(),
                t!(
                    "Comment added to \"{chat}\"",
                    chat = view.read(cx).title(cx)
                )
                .to_string(),
            )
            .autohide(),
            cx,
        );
    }
    view.update(cx, |view, cx| {
        let range = view.add_reference(&references, Some(&comment), window, cx);
        view.show_comment_card(range, &editor, position, comment.into(), cx);
    });
}

impl Focusable for CommentPrompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for CommentPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (left, right) = self.insets;
        comment_frame(left, right, cx).child(
            h_flex()
                .key_context("Editor")
                .size_full()
                .px(px(10.))
                .gap(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(accent(cx).opacity(0.5))
                .bg(cx.theme().colors().editor_background)
                .on_action(cx.listener(Self::confirm))
                .on_action(cx.listener(Self::cancel))
                .on_action(
                    cx.listener(|this, _: &editor::actions::Cancel, window, cx| {
                        this.close(window, cx)
                    }),
                )
                .child(div().flex_1().min_w_0().child(self.input.clone()))
                .child(
                    IconButton::new("cancel-agent-comment", IconName::Close)
                        .icon_size(IconSize::Small)
                        .icon_color(Color::Muted)
                        .tooltip(|_, cx| Tooltip::for_action(t!("Cancel"), &menu::Cancel, cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel(&menu::Cancel, window, cx)
                        })),
                )
                .child(
                    IconButton::new("add-agent-comment", IconName::Return)
                        .icon_size(IconSize::Small)
                        .icon_color(Color::Muted)
                        .tooltip(|_, cx| Tooltip::for_action(t!("Add to Chat"), &menu::Confirm, cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.confirm(&menu::Confirm, window, cx)
                        })),
                ),
        )
    }
}

fn comment_frame(left: Pixels, right: Pixels, cx: &App) -> gpui::Div {
    div()
        .size_full()
        .pl(left)
        .pr(right + px(12.))
        .py(px(4.))
        .bg(cx.theme().colors().editor_background)
}

fn comment_card(
    comment: SharedString,
    card: CustomBlockId,
    chat: WeakEntity<ChatView>,
    cx: &mut BlockContext,
) -> gpui::AnyElement {
    let left = gutter_inset(cx);
    let right = cx.margins.right;
    comment_frame(left, right, cx)
        .block_mouse_except_scroll()
        .child(
            h_flex()
                .size_full()
                .items_start()
                .overflow_hidden()
                .px(px(10.))
                .py(px(5.))
                .gap(px(8.))
                .rounded(px(8.))
                .bg(ink(0.05, cx))
                .text_size(ui(13.))
                .text_color(cx.theme().colors().text)
                .child(div().flex_1().min_w_0().child(comment))
                .child(
                    div()
                        .flex_none()
                        .text_size(ui(11.))
                        .text_color(text_faint(cx))
                        .child(t!("waiting in chat")),
                )
                .child(
                    IconButton::new(("remove-agent-comment", gpui::hash(&card)), IconName::Close)
                        .icon_size(IconSize::XSmall)
                        .icon_color(Color::Muted)
                        .tooltip(Tooltip::text(t!("Remove comment")))
                        .on_click(move |_, _, cx| {
                            chat.update(cx, |chat, cx| chat.remove_comment(card, cx))
                                .log_err();
                        }),
                ),
        )
        .into_any_element()
}

impl ChatView {
    fn add_reference(
        &mut self,
        references: &[CodeReference],
        comment: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Range<Anchor> {
        let cwd = self.session.read(cx).metadata().cwd.clone();
        let mut text = references
            .iter()
            .map(|reference| reference.message(&cwd))
            .collect::<Vec<_>>()
            .join("\n\n");
        let last = references.last();
        let mut label = last.map(CodeReference::label).unwrap_or_default();
        if let Some(comment) = comment {
            text.push_str("\n\n");
            text.push_str(comment);
            let comment = agent_harness::view::single_line(comment);
            let mut shown: String = comment.chars().take(LABEL_CHARS).collect();
            if shown.len() < comment.len() {
                shown.push('…');
            }
            label = format!("{label} · {shown}");
        }
        let (range, anchors) = self.composer.update(cx, |composer, cx| {
            let draft = composer.text(cx);
            let separator = if draft.is_empty() || draft.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            let start = draft.len() + separator.len();
            let end = MultiBufferOffset(draft.len());
            composer.edit([(end..end, format!("{separator}{text}\n"))], cx);
            let range = start..start + text.len();
            let cursor = MultiBufferOffset(range.end + 1);
            composer.change_selections(SelectionEffects::default(), window, cx, |selections| {
                selections.select_ranges([cursor..cursor])
            });
            let snapshot = composer.buffer().read(cx).snapshot(cx);
            let anchors = snapshot.anchor_after(MultiBufferOffset(range.start))
                ..snapshot.anchor_before(MultiBufferOffset(range.end));
            (range, anchors)
        });
        self.show_code_badge(
            range,
            last.and_then(|reference| reference.path.clone())
                .unwrap_or_default(),
            label,
            window,
            cx,
        );
        cx.notify();
        anchors
    }

    fn show_comment_card(
        &mut self,
        range: Range<Anchor>,
        editor: &Entity<Editor>,
        position: Anchor,
        comment: SharedString,
        cx: &mut Context<Self>,
    ) {
        let lines: usize = comment
            .lines()
            .map(|line| line.chars().count().div_ceil(CARD_COLUMNS).max(1))
            .sum();
        let height = lines.min(MAX_PROMPT_LINES as usize) as u32 + 1;
        let chat = cx.weak_entity();
        let card = editor.update(cx, |editor, cx| {
            editor
                .insert_blocks(
                    [BlockProperties {
                        placement: BlockPlacement::Below(position),
                        height: Some(height),
                        style: BlockStyle::Sticky,
                        render: Arc::new(move |cx| {
                            let editor::display_map::BlockId::Custom(card) = cx.block_id else {
                                return gpui::Empty.into_any_element();
                            };
                            comment_card(comment.clone(), card, chat.clone(), cx)
                        }),
                        priority: 0,
                    }],
                    None,
                    cx,
                )
                .into_iter()
                .next()
        });
        if let Some(card) = card {
            self.pending_comments.push(PendingComment {
                range,
                editor: editor.downgrade(),
                card,
            });
        }
    }

    fn remove_comment(&mut self, card: CustomBlockId, cx: &mut Context<Self>) {
        let Some(comment) = self
            .pending_comments
            .iter()
            .find(|comment| comment.card == card)
        else {
            return;
        };
        let range = comment.range.clone();
        self.composer.update(cx, |composer, cx| {
            let snapshot = composer.buffer().read(cx).snapshot(cx);
            let start = range.start.to_offset(&snapshot);
            let mut end = range.end.to_offset(&snapshot);
            if snapshot.chars_at(end).next() == Some('\n') {
                end.0 += 1;
            }
            composer.edit([(start..end, "")], cx);
        });
        self.drop_sent_comments(cx);
    }

    pub(super) fn drop_sent_comments(&mut self, cx: &mut App) {
        if self.pending_comments.is_empty() {
            return;
        }
        let snapshot = self.composer.read(cx).buffer().read(cx).snapshot(cx);
        let (waiting, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending_comments)
            .into_iter()
            .partition(|comment| {
                comment.range.start.to_offset(&snapshot) < comment.range.end.to_offset(&snapshot)
            });
        self.pending_comments = waiting;
        remove_cards(gone, cx);
    }

    pub(super) fn drop_all_comments(&mut self, cx: &mut App) {
        remove_cards(std::mem::take(&mut self.pending_comments), cx);
    }
}

fn remove_cards(comments: Vec<PendingComment>, cx: &mut App) {
    for comment in comments {
        comment
            .editor
            .update(cx, |editor, cx| {
                editor.remove_blocks(HashSet::from_iter([comment.card]), None, cx)
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentKind, chat_view::Entry, session::tests::new_store};
    use buffer_diff::BufferDiff;
    use editor::{MultiBuffer, RowExt as _};
    use gpui::{TestAppContext, VisualTestContext};
    use project::{FakeFs, Project};
    use workspace::{MultiWorkspace, SplitDirection};

    struct Setup {
        workspace: Entity<Workspace>,
        editor: Entity<Editor>,
        chat: Entity<ChatView>,
        _directory: tempfile::TempDir,
    }

    async fn setup(cx: &mut TestAppContext) -> (Setup, &mut VisualTestContext) {
        cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary directory");
        let store = new_store(directory.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        cx.update(|cx| {
            crate::session::set_global_store(store.clone(), cx);
            init(cx);
        });
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/proj",
            serde_json::json!({ "src": { "main.rs": "one\n  two\nthree\nfour\n" } }),
        )
        .await;
        let project = Project::test(fs, [Path::new("/proj")], cx).await;
        let session = store.update(cx, |store, cx| {
            store.create_session(AgentKind::Claude, PathBuf::from("/proj"), cx)
        });
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
        let editor = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(
                    PathBuf::from("/proj/src/main.rs"),
                    Default::default(),
                    window,
                    cx,
                )
            })
            .await
            .expect("file opens")
            .downcast::<Editor>()
            .expect("an editor");
        let chat = workspace.update_in(cx, |workspace, window, cx| {
            let weak = cx.entity().downgrade();
            let chat = cx.new(|cx| ChatView::new(session, store, project, weak, window, cx));
            workspace.split_item(SplitDirection::Right, Box::new(chat.clone()), window, cx);
            window.focus(&editor.focus_handle(cx), cx);
            chat
        });
        cx.run_until_parked();
        let setup = Setup {
            workspace,
            editor,
            chat,
            _directory: directory,
        };
        (setup, cx)
    }

    fn select(editor: &Entity<Editor>, range: Range<Point>, cx: &mut VisualTestContext) {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges([range])
            })
        });
    }

    fn composer_text(chat: &Entity<ChatView>, cx: &mut VisualTestContext) -> String {
        chat.read_with(cx, |chat, cx| chat.composer.read(cx).text(cx))
    }

    fn cards(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> usize {
        editor.update(cx, |editor, cx| {
            let snapshot = editor.display_snapshot(cx);
            let end = snapshot.max_point().row();
            snapshot
                .blocks_in_range(Default::default()..end.next_row())
                .count()
        })
    }

    fn comment(text: &str, cx: &mut VisualTestContext) {
        cx.dispatch_action(CommentForAgent);
        cx.run_until_parked();
        cx.simulate_input(text);
        cx.dispatch_action(menu::Confirm);
        cx.run_until_parked();
    }

    #[gpui::test]
    async fn selected_code_goes_to_the_chat_with_its_lines(cx: &mut TestAppContext) {
        let (setup, cx) = setup(cx).await;
        setup.chat.update_in(cx, |chat, window, cx| {
            chat.composer
                .update(cx, |composer, cx| composer.set_text("explain", window, cx))
        });
        select(&setup.editor, Point::new(1, 3)..Point::new(3, 0), cx);
        cx.dispatch_action(AddSelectionToChat);
        cx.run_until_parked();
        assert_eq!(
            composer_text(&setup.chat, cx),
            "explain\n@src/main.rs:2-3\n>   two\n> three\n"
        );
        let shown = setup.chat.update(cx, |chat, cx| {
            chat.composer
                .update(cx, |composer, cx| composer.display_text(cx))
        });
        assert!(
            !shown.contains("three"),
            "the code is folded into a badge: {shown:?}"
        );
        setup.chat.update_in(cx, |chat, window, cx| {
            assert!(chat.composer.focus_handle(cx).is_focused(window))
        });
    }

    #[gpui::test]
    async fn comments_wait_in_the_chat_box_until_sent(cx: &mut TestAppContext) {
        let (setup, cx) = setup(cx).await;
        select(&setup.editor, Point::new(0, 0)..Point::new(0, 0), cx);
        comment("rename this", cx);
        setup.editor.update_in(cx, |editor, window, cx| {
            assert!(editor.focus_handle(cx).is_focused(window))
        });
        select(&setup.editor, Point::new(2, 0)..Point::new(2, 0), cx);
        comment("drop this", cx);
        comment("", cx);
        let first = "@src/main.rs:1\n> one\n\nrename this\n";
        let second = "@src/main.rs:3\n> three\n\ndrop this\n";
        assert_eq!(composer_text(&setup.chat, cx), format!("{first}{second}"));
        assert_eq!(cards(&setup.editor, cx), 2);

        let card = setup
            .chat
            .read_with(cx, |chat, _| chat.pending_comments[0].card);
        setup
            .chat
            .update(cx, |chat, cx| chat.remove_comment(card, cx));
        cx.run_until_parked();
        assert_eq!(composer_text(&setup.chat, cx), second);
        assert_eq!(cards(&setup.editor, cx), 1);

        setup
            .chat
            .update_in(cx, |chat, window, cx| chat.send(&crate::Send, window, cx));
        cx.run_until_parked();
        assert_eq!(cards(&setup.editor, cx), 0);
        setup.chat.read_with(cx, |chat, cx| {
            assert!(matches!(
                chat.entries(cx).first(),
                Some(Entry::User { text, .. }) if text.as_ref() == second.trim()
            ))
        });
        drop(setup.workspace);
    }

    #[gpui::test]
    async fn removed_lines_of_a_diff_are_named_as_such(cx: &mut TestAppContext) {
        let (setup, cx) = setup(cx).await;
        let project = setup
            .workspace
            .read_with(cx, |workspace, _| workspace.project().clone());
        let buffer = setup
            .editor
            .read_with(cx, |editor, cx| editor.buffer().read(cx).as_singleton())
            .expect("one file");
        let editor = setup.workspace.update_in(cx, |_, window, cx| {
            let snapshot = buffer.read(cx).text_snapshot();
            let diff = cx
                .new(|cx| BufferDiff::new_with_base_text("one\nold\nthree\nfour\n", &snapshot, cx));
            let multibuffer = cx.new(|cx| {
                let mut multibuffer = MultiBuffer::singleton(buffer, cx);
                multibuffer.set_all_diff_hunks_expanded(cx);
                multibuffer.add_diff(diff, cx);
                multibuffer
            });
            cx.new(|cx| Editor::for_multibuffer(multibuffer, Some(project), window, cx))
        });
        cx.run_until_parked();
        select(&editor, Point::new(1, 0)..Point::new(2, 1), cx);
        let references = cx.update(|_, cx| code_references(&editor, cx));
        let messages: Vec<String> = references
            .iter()
            .map(|reference| reference.message(Path::new("/proj")))
            .collect();
        assert_eq!(
            messages,
            ["@src/main.rs:2 (removed)\n> old", "@src/main.rs:2\n>   two"]
        );

        select(&setup.editor, Point::new(0, 0)..Point::new(0, 1), cx);
        setup.editor.update_in(cx, |editor, window, cx| {
            editor.set_text("x".repeat(MAX_QUOTED_BYTES + 1), window, cx)
        });
        select(&setup.editor, Point::new(0, 0)..Point::new(0, 1), cx);
        let long = cx.update(|_, cx| code_references(&setup.editor, cx));
        assert!(long[0].code.is_empty(), "long code is only pointed at");
    }
}
