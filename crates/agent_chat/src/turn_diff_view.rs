use crate::{
    session::{AgentSession, display_title},
    turn_changes::{FileContents, TurnChanges},
};
use anyhow::Result;
use buffer_diff::BufferDiff;
use collections::HashSet;
use editor::{
    Editor, EditorEvent, EditorSettings, HiddenDiffHunkRenderer, MultiBuffer, SelectionEffects,
    SplittableEditor, multibuffer_context_lines, scroll::Autoscroll,
};
use gpui::{
    AnyElement, App, AppContext as _, AsyncWindowContext, Context, Entity, EventEmitter,
    FocusHandle, Focusable, IntoElement, ParentElement, Render, SharedString, Styled, Task,
    WeakEntity, Window,
};
use i18n::t;
use language::{
    Buffer, Capability, DiskState, File, LanguageRegistry, LineEnding, OffsetRangeExt as _, Point,
    ReplicaId, Rope, TextBuffer,
};
use multi_buffer::PathKey;
use project::{Project, ProjectPath, WorktreeId};
use settings::{DiffViewStyle, Settings as _};
use std::{
    any::{Any, TypeId},
    path::{Path, PathBuf},
    sync::Arc,
};
use ui::prelude::*;
use util::{ResultExt as _, paths::PathStyle, rel_path::RelPath};
use workspace::{
    Item, ItemNavHistory, Workspace,
    item::{ItemEvent, TabContentParams},
    searchable::SearchableItemHandle,
};

struct TurnFile {
    path: Arc<RelPath>,
    full_path: PathBuf,
    worktree_id: WorktreeId,
    is_deleted: bool,
    is_binary: bool,
}

impl File for TurnFile {
    fn as_local(&self) -> Option<&dyn language::LocalFile> {
        None
    }

    fn disk_state(&self) -> DiskState {
        DiskState::Historic {
            was_deleted: self.is_deleted,
        }
    }

    fn path_style(&self, _: &App) -> PathStyle {
        PathStyle::local()
    }

    fn path(&self) -> &Arc<RelPath> {
        &self.path
    }

    fn full_path(&self, _: &App) -> PathBuf {
        self.full_path.clone()
    }

    fn file_name<'a>(&'a self, _: &'a App) -> &'a str {
        self.path.file_name().unwrap_or_default()
    }

    fn worktree_id(&self, _: &App) -> WorktreeId {
        self.worktree_id
    }

    fn to_proto(&self, _: &App) -> language::proto::File {
        unimplemented!()
    }

    fn is_private(&self) -> bool {
        false
    }

    fn can_open(&self) -> bool {
        !self.is_binary && self.worktree_id != outside_project()
    }
}

/// The turn can change files of the repository that are outside the opened folder.
fn outside_project() -> WorktreeId {
    WorktreeId::from_usize(usize::MAX)
}

pub struct TurnDiffView {
    changes_id: String,
    title: SharedString,
    editor: Entity<SplittableEditor>,
    multibuffer: Entity<MultiBuffer>,
    paths: Vec<(String, PathKey)>,
    scroll_to: Option<String>,
    error: Option<SharedString>,
    _load: Task<()>,
}

impl TurnDiffView {
    pub fn open(
        workspace: &mut Workspace,
        session: Entity<AgentSession>,
        changes: TurnChanges,
        path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let existing = workspace
            .items_of_type::<Self>(cx)
            .find(|view| view.read(cx).changes_id == changes.id);
        if let Some(view) = existing {
            workspace.activate_item(&view, true, true, window, cx);
            view.update(cx, |view, cx| {
                view.scroll_to = path;
                view.scroll_to_requested_file(window, cx);
            });
            return;
        }
        let project = workspace.project().clone();
        let workspace_entity = cx.entity();
        let view = cx.new(|cx| {
            Self::new(
                session,
                changes,
                path,
                project,
                workspace_entity,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
    }

    fn new(
        session: Entity<AgentSession>,
        changes: TurnChanges,
        scroll_to: Option<String>,
        project: Entity<Project>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let multibuffer = cx.new(|cx| {
            let mut multibuffer = MultiBuffer::new(Capability::ReadOnly);
            multibuffer.set_all_diff_hunks_expanded(cx);
            multibuffer
        });
        let editor = cx.new(|cx| {
            let editor = SplittableEditor::new(
                EditorSettings::get_global(cx).diff_view_style,
                multibuffer.clone(),
                project.clone(),
                workspace,
                window,
                cx,
            );
            editor.set_diff_hunk_renderer(Some(Arc::new(HiddenDiffHunkRenderer)), cx);
            editor.rhs_editor().update(cx, |editor, cx| {
                editor.set_show_bookmarks(false, cx);
                editor.set_show_breakpoints(false, cx);
            });
            editor
        });
        let title = display_title(&session.read(cx).metadata().title);
        let contents = session.read(cx).changed_file_contents(&changes, cx);
        let root = changes.root;
        let load = cx.spawn_in(window, async move |this, cx| {
            let loaded = Self::load(&this, contents, root, project, cx).await;
            if let Err(error) = loaded {
                log::error!("couldn't show an agent's changes: {error:#}");
                this.update(cx, |this, cx| {
                    this.error = Some(t!("The changes of this turn can't be shown anymore."));
                    cx.notify();
                })
                .ok();
            }
        });
        Self {
            changes_id: changes.id,
            title,
            editor,
            multibuffer,
            paths: Vec::new(),
            scroll_to,
            error: None,
            _load: load,
        }
    }

    async fn load(
        this: &WeakEntity<Self>,
        contents: Task<Result<Vec<FileContents>>>,
        root: PathBuf,
        project: Entity<Project>,
        cx: &mut AsyncWindowContext,
    ) -> Result<()> {
        let languages = project.read_with(cx, |project, _| project.languages().clone());
        let mut binary_buffers = HashSet::default();
        for file in contents.await? {
            let blob = cx.update(|_, cx| turn_file(&file, &root, &project, cx))??;
            let text = if file.is_binary {
                t!("(binary file not shown)").to_string()
            } else {
                file.after.unwrap_or_default()
            };
            let before = file.before.filter(|_| !file.is_binary);
            let buffer = build_buffer(text, Arc::new(blob), &languages, cx).await?;
            let diff = if file.is_binary {
                cx.new(|cx| {
                    let snapshot = buffer.read(cx).snapshot();
                    BufferDiff::new_unchanged(
                        &snapshot,
                        snapshot.language().cloned(),
                        Some(languages.clone()),
                        cx,
                    )
                })
            } else {
                build_diff(before, &buffer, &languages, cx).await
            };
            this.update_in(cx, |this, window, cx| {
                if file.is_binary {
                    binary_buffers.insert(buffer.read(cx).remote_id());
                }
                this.add_file(file.path, buffer, diff, window, cx);
                this.scroll_to_requested_file(window, cx);
            })?;
        }
        if !binary_buffers.is_empty() {
            this.update(cx, |this, cx| {
                let editor = this.editor.read(cx).rhs_editor().clone();
                editor.update(cx, |editor, cx| editor.fold_buffers(binary_buffers, cx));
            })?;
        }
        Ok(())
    }

    fn add_file(
        &mut self,
        path: String,
        buffer: Entity<Buffer>,
        diff: Entity<BufferDiff>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = buffer.read(cx).snapshot();
        let Some(file) = snapshot.file() else {
            return;
        };
        let key = PathKey::with_sort_prefix(self.paths.len() as u64, file.path().clone());
        let mut ranges: Vec<_> = diff
            .read(cx)
            .snapshot(cx)
            .hunks(&snapshot)
            .map(|hunk| hunk.buffer_range.to_point(&snapshot))
            .collect();
        if ranges.is_empty() {
            ranges.push(Point::zero()..snapshot.max_point());
        }
        let is_first = self.paths.is_empty();
        self.editor.update(cx, |editor, cx| {
            editor.update_excerpts_for_path(
                key.clone(),
                buffer,
                ranges,
                multibuffer_context_lines(cx),
                diff,
                cx,
            );
            if is_first && editor.diff_view_style() == DiffViewStyle::Split {
                editor.split(window, cx);
            }
        });
        self.paths.push((path, key));
    }

    fn scroll_to_requested_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.scroll_to.as_ref().and_then(|wanted| {
            self.paths
                .iter()
                .find(|(path, _)| path == wanted)
                .map(|(_, key)| key.clone())
        }) else {
            return;
        };
        self.scroll_to = None;
        let Some(position) = self.multibuffer.read(cx).location_for_path(&key, cx) else {
            return;
        };
        let editor = self.editor.read(cx).rhs_editor().clone();
        editor.update(cx, |editor, cx| {
            editor.change_selections(
                SelectionEffects::scroll(Autoscroll::focused()),
                window,
                cx,
                |selections| selections.select_ranges([position..position]),
            )
        });
    }
}

fn turn_file(
    file: &FileContents,
    root: &Path,
    project: &Entity<Project>,
    cx: &App,
) -> Result<TurnFile> {
    let absolute = root.join(&file.path);
    let location = project
        .read(cx)
        .project_path_for_absolute_path(&absolute, cx);
    let (worktree_id, path, full_path) = match location {
        Some(ProjectPath { worktree_id, path }) => {
            let full_path = path.as_std_path().to_path_buf();
            (worktree_id, path, full_path)
        }
        None => {
            let path = RelPath::new(Path::new(&file.path), PathStyle::Unix)?;
            (outside_project(), path.into_owned().into(), absolute)
        }
    };
    Ok(TurnFile {
        path,
        full_path,
        worktree_id,
        is_deleted: file.after.is_none(),
        is_binary: file.is_binary,
    })
}

async fn build_buffer(
    mut text: String,
    file: Arc<dyn File>,
    languages: &Arc<LanguageRegistry>,
    cx: &mut AsyncWindowContext,
) -> Result<Entity<Buffer>> {
    let line_ending = LineEnding::detect(&text);
    LineEnding::normalize(&mut text);
    let text = Rope::from(text);
    let available = cx.update(|_, cx| languages.language_for_file(&file, Some(&text), cx))?;
    let language = match available {
        Some(language) => languages
            .load_language(language)
            .await
            .ok()
            .and_then(|loaded| loaded.log_err()),
        None => None,
    };
    Ok(cx.new(|cx| {
        let text = TextBuffer::new_normalized(
            ReplicaId::LOCAL,
            cx.entity_id().as_non_zero_u64().into(),
            line_ending,
            text,
        );
        let mut buffer = Buffer::build(text, Some(file), Capability::ReadOnly, cx);
        buffer.set_language_registry(languages.clone());
        buffer.set_language_async(language, cx);
        buffer
    }))
}

async fn build_diff(
    mut before: Option<String>,
    buffer: &Entity<Buffer>,
    languages: &Arc<LanguageRegistry>,
    cx: &mut AsyncWindowContext,
) -> Entity<BufferDiff> {
    if let Some(before) = &mut before {
        LineEnding::normalize(before);
    }
    let snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
    let diff = cx.new(|cx| {
        BufferDiff::new(
            &snapshot.text,
            snapshot.language().cloned(),
            Some(languages.clone()),
            cx,
        )
    });
    diff.update(cx, |diff, cx| {
        diff.set_base_text(
            before.map(|before| Arc::from(before.as_str())),
            snapshot.text.clone(),
            cx,
        )
    })
    .await;
    diff
}

impl EventEmitter<EditorEvent> for TurnDiffView {}

impl Focusable for TurnDiffView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Item for TurnDiffView {
    type Event = EditorEvent;

    fn tab_icon(&self, _: &Window, _: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Diff).color(Color::Muted))
    }

    fn tab_content(&self, params: TabContentParams, _: &Window, cx: &App) -> AnyElement {
        Label::new(self.tab_content_text(0, cx))
            .color(params.text_color())
            .into_any_element()
    }

    fn tab_content_text(&self, _: usize, _: &App) -> SharedString {
        t!("Changes: {title}", title = self.title)
    }

    fn to_item_events(event: &EditorEvent, emit: &mut dyn FnMut(ItemEvent)) {
        Editor::to_item_events(event, emit)
    }

    fn deactivated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.deactivated(window, cx));
    }

    fn act_as_type<'a>(
        &'a self,
        type_id: TypeId,
        self_handle: &'a Entity<Self>,
        cx: &'a App,
    ) -> Option<gpui::AnyEntity> {
        if type_id == TypeId::of::<Self>() {
            Some(self_handle.clone().into())
        } else if type_id == TypeId::of::<SplittableEditor>() {
            Some(self.editor.clone().into())
        } else if type_id == TypeId::of::<Editor>() {
            Some(self.editor.read(cx).rhs_editor().clone().into())
        } else {
            None
        }
    }

    fn as_searchable(&self, _: &Entity<Self>, _: &App) -> Option<Box<dyn SearchableItemHandle>> {
        Some(Box::new(self.editor.clone()))
    }

    fn for_each_project_item(
        &self,
        cx: &App,
        visit: &mut dyn FnMut(gpui::EntityId, &dyn project::ProjectItem),
    ) {
        self.editor.read(cx).for_each_project_item(cx, visit)
    }

    fn set_nav_history(
        &mut self,
        nav_history: ItemNavHistory,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor.read(cx).rhs_editor().clone();
        editor.update(cx, |editor, _| editor.set_nav_history(Some(nav_history)));
    }

    fn navigate(
        &mut self,
        data: Arc<dyn Any + Send>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.editor
            .update(cx, |editor, cx| editor.navigate(data, window, cx))
    }

    fn added_to_workspace(
        &mut self,
        workspace: &mut Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.added_to_workspace(workspace, window, cx)
        });
    }
}

impl Render for TurnDiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(cx.theme().colors().editor_background)
            .map(|this| match self.error.clone() {
                Some(error) => this
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Label::new(error).color(Color::Muted)),
                None => this.child(self.editor.clone()),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentKind,
        git_cli::Git,
        session::tests::{new_store, run_until},
        turn_changes::Snapshots,
    };
    use gpui::TestAppContext;
    use project::FakeFs;
    use workspace::MultiWorkspace;

    #[gpui::test]
    async fn a_turn_shows_each_file_as_it_was_before_and_after(cx: &mut TestAppContext) {
        cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary directory");
        let root = std::fs::canonicalize(directory.path())
            .expect("canonical path")
            .join("project");
        std::fs::create_dir_all(&root).expect("create project");
        let write = |name: &str, contents: &[u8]| {
            std::fs::write(root.join(name), contents).expect("write file")
        };
        smol::block_on(Git::new("git".into(), root.clone()).run(&["init", "-q"]))
            .expect("git init");
        write("deleted.txt", b"gone\n");
        write("edited.txt", b"before\n");
        write("image.bin", b"\0\x01");
        std::fs::create_dir_all(root.join("apps")).expect("create folder");

        let store = new_store(directory.path(), cx);
        let session = store.update(cx, |store, cx| {
            store.watch_files();
            store.create_session(AgentKind::Claude, root.clone(), cx)
        });
        let id = session.read_with(cx, |session, _| session.metadata().id.clone());
        let snapshots =
            cx.update(|cx| Snapshots::for_chat(directory.path(), &id, root.clone(), cx));
        let before = smol::block_on(snapshots.take()).unwrap().unwrap();
        std::fs::remove_file(root.join("deleted.txt")).expect("delete file");
        write("edited.txt", b"after\n");
        write("image.bin", b"\0\x02");
        write("new.txt", b"hello\n");
        write("apps/new.txt", b"same name\n");
        let after = smol::block_on(snapshots.take()).unwrap().unwrap();
        let changes = TurnChanges {
            id: "turn".into(),
            files: smol::block_on(snapshots.compare(&before, &after)).unwrap(),
            root,
        };
        assert_eq!(changes.files.len(), 5);

        let fs = FakeFs::new(cx.executor());
        let opened = changes.root.join("apps");
        fs.insert_tree(&opened, serde_json::json!({})).await;
        let project = Project::test(fs, [opened.as_path()], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
        let open = |changes: TurnChanges, cx: &mut gpui::VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                TurnDiffView::open(
                    workspace,
                    session.clone(),
                    changes,
                    Some("new.txt".into()),
                    window,
                    cx,
                );
                workspace
                    .active_item(cx)
                    .and_then(|item| item.downcast::<TurnDiffView>())
                    .expect("the view is open")
            })
        };
        let view = open(changes.clone(), cx);
        run_until(cx, |cx| view.read_with(cx, |view, _| view.paths.len() == 5));
        cx.run_until_parked();
        let text = view.read_with(cx, |view, cx| {
            assert!(view.error.is_none());
            assert!(view.scroll_to.is_none());
            let editor = view.editor.read(cx);
            let old_side = editor.lhs_editor().map(|old| old.read(cx).text(cx));
            old_side.unwrap_or_default() + &editor.rhs_editor().read(cx).text(cx)
        });
        for expected in [
            "gone",
            "before",
            "after",
            "hello",
            "same name",
            "(binary file not shown)",
        ] {
            assert!(text.contains(expected), "{expected} in {text:?}");
        }
        assert_eq!(open(changes.clone(), cx), view, "the same turn opens once");

        let lost = open(
            TurnChanges {
                id: "lost".into(),
                root: directory.path().join("missing"),
                ..changes
            },
            cx,
        );
        run_until(cx, |cx| lost.read_with(cx, |view, _| view.error.is_some()));
    }
}
