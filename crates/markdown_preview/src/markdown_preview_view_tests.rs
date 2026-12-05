use crate::CloseAndReturnToEditor;
use crate::markdown_preview_view::ImageSource;
use crate::markdown_preview_view::Resource;
use crate::markdown_preview_view::resolve_preview_image;
use crate::markdown_preview_view::resolve_project_path_for_preview_image;
use buffer_diff::BufferDiff;
use editor::Editor;
use editor::items::open_resolved_target;
use fs::FakeFs;
use gpui::UpdateGlobal as _;
use gpui::{
    App, AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent,
    MouseUpEvent, TestAppContext, VisualTestContext, WindowHandle, px,
};
use language::{Buffer, DiskState, Point};
use project::{Project, ProjectPath};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use util::path;
use util::paths::{PathStyle, PathWithPosition};
use util::rel_path::{RelPath, rel_path};
use util::test::TempTree;
use workspace::item::{Item, ItemHandle, SerializableItem};
use workspace::path_link::{OpenTarget, OpenTargetFoundBy};
use workspace::{
    AppState, ItemId, MultiWorkspace, OpenOptions, OpenVisible, Pane, SaveIntent, Workspace,
    WorkspaceId, open_paths,
};

use super::{
    MarkdownPreviewView, filter_non_rendered_matches, open_preview_url, reset_persisted_font_size,
};

#[test]
fn filters_matches_in_non_rendered_link_source() {
    let matches = vec![1..9, 30..37, 58..65];
    let non_rendered_ranges = vec![0..1, 9..38];

    assert_eq!(
        filter_non_rendered_matches(matches, &non_rendered_ranges),
        vec![1..9, 58..65]
    );
}

#[test]
fn filters_matches_regardless_of_match_order() {
    let non_rendered_ranges = vec![0..1, 9..38];

    assert_eq!(
        filter_non_rendered_matches(vec![58..65, 1..9, 30..37], &non_rendered_ranges),
        vec![58..65, 1..9]
    );
}

#[gpui::test]
async fn preview_tab_tooltip_matches_source_file_path(cx: &mut TestAppContext) {
    let (project, _, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "docs": {
                "guide.md": "# Guide"
            }
        }),
        false,
    )
    .await;
    let source_item =
        open_project_file(cx, &project, &multi_workspace, "docs/guide.md", None, true).await;
    let source_editor = cx.update(|cx| source_item.act_as::<Editor>(cx).unwrap());
    let preview = open_preview_for_active_editor(cx, &multi_workspace);

    let source_tooltip = source_editor.read_with(cx, |editor, cx| editor.tab_tooltip_text(cx));
    assert!(source_tooltip.is_some());
    assert_eq!(
        preview.read_with(cx, |preview, cx| preview.tab_tooltip_text(cx)),
        source_tooltip
    );
}

#[gpui::test]
async fn preview_tabs_for_files_with_the_same_name_show_their_directory(cx: &mut TestAppContext) {
    let (project, _, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "docs": { "README.md": "# Docs\n" },
            "guide": { "README.md": "# Guide\n" },
        }),
        false,
    )
    .await;
    open_project_file(cx, &project, &multi_workspace, "docs/README.md", None, true).await;
    let docs_preview = open_preview_for_active_editor(cx, &multi_workspace);
    open_project_file(
        cx,
        &project,
        &multi_workspace,
        "guide/README.md",
        None,
        true,
    )
    .await;
    open_preview_for_active_editor(cx, &multi_workspace);
    cx.run_until_parked();

    assert_eq!(
        docs_preview.read_with(cx, |preview, cx| preview.tab_content_text(0, cx)),
        "Preview README.md"
    );

    let mut preview_titles = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let items = multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items()
                .map(|item| item.boxed_clone())
                .collect::<Vec<_>>();
            let details = workspace::tab_details(&items, window, cx);
            items
                .iter()
                .zip(details)
                .filter(|(item, _)| item.downcast::<MarkdownPreviewView>().is_some())
                .map(|(item, detail)| item.tab_content_text(detail, cx).to_string())
                .collect::<Vec<_>>()
        })
        .unwrap();
    preview_titles.sort();

    assert_eq!(
        preview_titles,
        [
            format!("Preview {}", path!("docs/README.md")),
            format!("Preview {}", path!("guide/README.md")),
        ]
    );
}

#[gpui::test]
async fn preview_suggests_source_file_name_for_file_outside_the_project(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(cx, json!({}), false).await;
    let fs = project.read_with(cx, |project, _| project.fs().as_fake());
    fs.insert_tree(path!("/outside"), json!({ "README.md": "# Readme\n" }))
        .await;
    multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_abs_path(
                    PathBuf::from(path!("/outside/README.md")),
                    OpenOptions {
                        visible: Some(OpenVisible::None),
                        ..Default::default()
                    },
                    window,
                    cx,
                )
            })
        })
        .unwrap()
        .await
        .unwrap();
    let preview = open_preview_for_active_editor(cx, &multi_workspace);

    assert_eq!(
        preview.read_with(cx, |preview, cx| preview.suggested_filename(cx)),
        "README.md"
    );
}

#[gpui::test]
fn resetting_persisted_font_size_preserves_unrelated_settings(cx: &mut App) {
    let settings_store = settings::SettingsStore::test(cx);
    cx.set_global(settings_store);
    let without_markdown_preview = "{\n  \"buffer_font_size\": 14\n}\n".to_string();
    assert_eq!(
        cx.global::<settings::SettingsStore>()
            .new_text_for_update(without_markdown_preview.clone(), reset_persisted_font_size)
            .unwrap(),
        without_markdown_preview
    );

    let updated = cx
        .global::<settings::SettingsStore>()
        .new_text_for_update(
            r#"{"markdown_preview":{"font_size":18,"open_markdown_files_in_preview":true}}"#.into(),
            reset_persisted_font_size,
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&updated).unwrap(),
        json!({"markdown_preview": {"open_markdown_files_in_preview": true}})
    );

    let updated = cx
        .global::<settings::SettingsStore>()
        .new_text_for_update(
            r#"{"markdown_preview_font_size":18,"buffer_font_size":14}"#.into(),
            reset_persisted_font_size,
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&updated).unwrap(),
        json!({"buffer_font_size": 14})
    );
}

#[gpui::test]
fn resolves_workspace_absolute_preview_image_path_and_rejects_missing(cx: &mut App) {
    let tree = TempTree::new(json!({
        "docs": {},
        "test_image.png": "mock data"
    }));
    let workspace_directory = tree.path();
    let base_directory = markdown_fixture_directory(&tree);
    let image_file = workspace_directory.join("test_image.png");

    for workspace_root_relative_path in ["/test_image.png", "\\test_image.png"] {
        let resolved = resolve_preview_image(
            workspace_root_relative_path,
            Some(&base_directory),
            Some(workspace_directory),
            None,
            None,
            PathStyle::local(),
            cx,
        );
        assert_resolved_preview_image_path(resolved, image_file.as_path());
    }

    let missing = resolve_preview_image(
        "/missing_image.png",
        Some(&base_directory),
        Some(workspace_directory),
        None,
        None,
        PathStyle::local(),
        cx,
    );
    assert!(missing.is_none());
}

#[gpui::test]
async fn resolves_remote_preview_image_through_project(cx: &mut TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let worktree = project.update(cx, |project, cx| {
        project.add_test_remote_worktree("/remote/project", cx)
    });
    let source_project_path = ProjectPath {
        worktree_id: worktree.read_with(cx, |worktree, _cx| worktree.id()),
        path: rel_path("docs/readme.md").into(),
    };

    let resolved = cx.update(|cx| {
        resolve_preview_image(
            "images/example.png",
            Some(Path::new("/remote/project/docs")),
            Some(Path::new("/remote/project")),
            Some(&project),
            Some(&source_project_path),
            PathStyle::local(),
            cx,
        )
    });
    assert!(matches!(resolved, Some(ImageSource::Custom(_))));

    let outside_worktree = cx.update(|cx| {
        resolve_preview_image(
            "../../outside/example.png",
            Some(Path::new("/remote/project/docs")),
            Some(Path::new("/remote/project")),
            Some(&project),
            Some(&source_project_path),
            PathStyle::local(),
            cx,
        )
    });
    assert!(outside_worktree.is_none());
}

#[gpui::test]
async fn resolves_remote_preview_image_with_different_client_path_style(cx: &mut TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let worktree = project.update(cx, |project, cx| {
        project.add_test_remote_worktree("/remote/project", cx)
    });
    let source_project_path = ProjectPath {
        worktree_id: worktree.read_with(cx, |worktree, _cx| worktree.id()),
        path: rel_path("docs/readme.md").into(),
    };

    let resolved = cx.update(|cx| {
        resolve_preview_image(
            "images/example.png",
            Some(Path::new("/remote/project/docs")),
            Some(Path::new("/remote/project")),
            Some(&project),
            Some(&source_project_path),
            PathStyle::Windows,
            cx,
        )
    });

    assert!(matches!(resolved, Some(ImageSource::Custom(_))));
    let project_path = cx.update(|cx| {
        resolve_project_path_for_preview_image(
            "images/example.png",
            None,
            &source_project_path,
            &project,
            cx,
        )
    });
    assert_eq!(
        project_path
            .expect("image should resolve within the remote worktree")
            .path,
        rel_path("docs/images/example.png").into()
    );
}

#[gpui::test]
async fn resolves_workspace_relative_remote_image_in_source_worktree(cx: &mut TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let source_worktree = project.update(cx, |project, cx| {
        project.add_test_remote_worktree("/remote/other", cx);
        project.add_test_remote_worktree("/remote/project", cx)
    });
    let source_project_path = ProjectPath {
        worktree_id: source_worktree.read_with(cx, |worktree, _cx| worktree.id()),
        path: rel_path("docs/readme.md").into(),
    };

    let resolved = cx.update(|cx| {
        resolve_preview_image(
            "/images/root.png",
            Some(Path::new("/remote/project/docs")),
            Some(Path::new("/remote/other")),
            Some(&project),
            Some(&source_project_path),
            PathStyle::Windows,
            cx,
        )
    });
    assert!(matches!(resolved, Some(ImageSource::Custom(_))));

    let project_path = cx.update(|cx| {
        resolve_project_path_for_preview_image(
            "/images/root.png",
            Some("images/root.png"),
            &source_project_path,
            &project,
            cx,
        )
    });
    assert_eq!(
        project_path,
        Some(ProjectPath {
            worktree_id: source_project_path.worktree_id,
            path: rel_path("images/root.png").into(),
        })
    );
}

#[gpui::test]
async fn opens_preview_file_links_at_positions(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "docs": {"guide.txt": "alpha\nbeta\ngamma\n"},
            "src": {"main.rs": "first\nsecond\nthird\n"}
        }),
    )
    .await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    register_markdown_language(&project, cx);
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
    let workspace_weak = workspace.downgrade();

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "../src/main.rs:2:4".into(),
            None,
            Some(PathBuf::from(path!("/project/docs"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    let editor = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<Editor>())
            .expect("file should be open in an editor")
    });
    editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(1, 3)
        );
    });

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "../src/main.rs".into(),
            Some("L3".into()),
            Some(PathBuf::from(path!("/project/docs"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(2, 0)
        );
    });

    // `guide.txt:2` must open the sibling file at line 2 despite `guide.txt:` being a valid URI scheme prefix.
    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "guide.txt:2".into(),
            None,
            Some(PathBuf::from(path!("/project/docs"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    let guide_editor = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<Editor>())
            .expect("guide.txt should be open in an editor")
    });
    guide_editor.update_in(cx, |editor, window, cx| {
        let file_path = editor
            .buffer()
            .read(cx)
            .as_singleton()
            .and_then(|buffer| buffer.read(cx).file().map(|file| file.path().clone()))
            .expect("opened editor should have a file");
        assert_eq!(file_path.as_ref(), rel_path("docs/guide.txt"));
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(1, 0)
        );
    });

    // An unresolved link must not open an unrelated file that merely shares its trailing path components.
    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "main.rs:2".into(),
            None,
            Some(PathBuf::from(path!("/project/docs"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    assert_eq!(cx.opened_url().as_deref(), Some("main.rs:2"));
    editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(2, 0),
            "broken link must not move the cursor in a suffix-matching file"
        );
    });

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "tel:123".into(),
            None,
            Some(PathBuf::from(path!("/project/docs"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some("tel:123"));
}

#[gpui::test]
async fn opens_markdown_links_in_preview(cx: &mut TestAppContext) {
    init_test(cx);

    let mut notes = String::from("# Notes\n\nintro\n\n");
    for _ in 0..100 {
        notes.push_str("filler line\n\n");
    }
    notes.push_str("## Target Section\n\nfound it\n");

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "notes.md": notes,
            "other.md": "# Other\n\nshort\n",
        }),
    )
    .await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    register_markdown_language(&project, cx);
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
    let workspace_weak = workspace.downgrade();

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md".into(),
            Some("target-section".into()),
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    let preview = workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<Editor>(cx).count(),
            0,
            "markdown links must not open raw editors"
        );
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .expect("notes.md should open in a Markdown preview")
    });
    assert_eq!(
        preview_source_path(cx, &preview).as_ref(),
        rel_path("notes.md")
    );
    let heading_scroll_offset = preview.read_with(cx, |preview, _| preview.scroll_handle.offset());
    assert!(
        heading_scroll_offset.y < px(0.),
        "preview should scroll down to the linked heading, got {heading_scroll_offset:?}"
    );

    let preview_editor = preview.read_with(cx, |preview, _| {
        preview.active_editor.as_ref().unwrap().editor.clone()
    });
    preview_editor.update_in(cx, |editor, _, cx| {
        let end = editor.buffer().read(cx).snapshot(cx).len();
        editor.edit([(end..end, "\nappended\n")], cx);
    });
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(
        preview.read_with(cx, |preview, _| preview.scroll_handle.offset()),
        heading_scroll_offset,
        "reparsing after an edit must not replay the consumed heading scroll"
    );

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md".into(),
            None,
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<MarkdownPreviewView>(cx).count(),
            1
        );
        assert_eq!(
            workspace.active_item(cx).map(|item| item.item_id()),
            Some(preview.entity_id())
        );
    });

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md:105:1".into(),
            None,
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<Editor>(cx).count(),
            0,
            "a position on a markdown link must not open a raw editor"
        );
        assert_eq!(
            workspace.active_item(cx).map(|item| item.item_id()),
            Some(preview.entity_id())
        );
    });
    preview_editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(104, 0)
        );
    });

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md".into(),
            Some("L3".into()),
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<Editor>(cx).count(),
            0,
            "an `#L<row>` fragment on a markdown link must not open a raw editor"
        );
        assert_eq!(
            workspace.active_item(cx).map(|item| item.item_id()),
            Some(preview.entity_id())
        );
    });
    preview_editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(2, 0)
        );
    });

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "other.md".into(),
            Some("missing-heading".into()),
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    let other_preview = workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<MarkdownPreviewView>(cx).count(),
            2
        );
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .expect("other.md should open in a Markdown preview")
    });
    assert_eq!(
        preview_source_path(cx, &other_preview).as_ref(),
        rel_path("other.md")
    );
    assert_eq!(
        other_preview
            .read_with(cx, |preview, _| preview.scroll_handle.offset())
            .y,
        px(0.),
        "a dead anchor must open the document at the top"
    );

    cx.simulate_modifiers_change(Modifiers::alt());
    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md:5:3".into(),
            None,
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    cx.simulate_modifiers_change(Modifiers::default());

    let raw_editor = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<Editor>())
            .expect("alt-click should open the raw editor")
    });
    raw_editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(4, 2)
        );
    });

    preview.read_with(cx, |preview, _| {
        assert_eq!(
            preview
                .active_editor
                .as_ref()
                .map(|state| state.editor.clone()),
            Some(raw_editor.clone())
        );
    });
}

#[gpui::test]
async fn scrolls_position_link_in_newly_created_preview(cx: &mut TestAppContext) {
    init_test(cx);

    let mut notes = String::from("# Notes\n\nintro\n\n");
    for _ in 0..100 {
        notes.push_str("filler line\n\n");
    }
    notes.push_str("## Target Section\n\nfound it\n");

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/project"), json!({ "notes.md": notes }))
        .await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    register_markdown_language(&project, cx);
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
    let workspace_weak = workspace.downgrade();

    multi_workspace.update_in(cx, |_, window, cx| {
        open_preview_url(
            "notes.md:180:1".into(),
            None,
            Some(PathBuf::from(path!("/project"))),
            None,
            &workspace_weak,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    let preview = workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.items_of_type::<Editor>(cx).count(),
            0,
            "a position on a markdown link must not open a raw editor"
        );
        workspace
            .active_item(cx)
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .expect("notes.md should open in a Markdown preview")
    });
    assert_eq!(
        preview_source_path(cx, &preview).as_ref(),
        rel_path("notes.md")
    );
    let preview_editor = preview.read_with(cx, |preview, _| {
        preview.active_editor.as_ref().unwrap().editor.clone()
    });
    preview_editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        assert_eq!(
            editor.selections.newest::<Point>(&snapshot).head(),
            Point::new(179, 0)
        );
    });
    let scroll_offset = preview.read_with(cx, |preview, _| preview.scroll_handle.offset());
    assert!(
        scroll_offset.y < px(0.),
        "a new preview should scroll down to the linked position, got {scroll_offset:?}"
    );
}

#[gpui::test]
async fn toggles_task_checkbox_and_saves_when_preview_is_active(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "todo.md": "- [ ] Finish work\n"
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir/todo.md"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let preview = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let editor: Entity<Editor> = workspace
                .read(cx)
                .active_item(cx)
                .and_then(|item| item.act_as::<Editor>(cx))
                .unwrap();

            workspace.update(cx, |workspace, cx| {
                let preview = MarkdownPreviewView::create_markdown_view(
                    workspace,
                    editor.clone(),
                    window,
                    cx,
                );
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                preview
            })
        })
        .unwrap();
    cx.run_until_parked();

    let save_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace: Entity<Workspace> = multi_workspace.workspace().clone();
            let view_handle = preview.downgrade();
            assert!(preview.read(cx).focus_handle.contains_focused(window, cx));
            preview.update(cx, |preview, cx| {
                let editor = preview.active_editor.as_ref().unwrap().editor.clone();
                MarkdownPreviewView::apply_checkbox_toggle_to_editor(&editor, 2..5, true, cx);
            });
            MarkdownPreviewView::refresh_preview(view_handle, window, cx);

            workspace.update(cx, |workspace: &mut Workspace, cx| {
                workspace.save_active_item(SaveIntent::Save, window, cx)
            })
        })
        .unwrap();

    save_task.await.unwrap();
    cx.run_until_parked();

    assert_eq!(
        app_state
            .fs
            .load(path!("/dir/todo.md").as_ref())
            .await
            .unwrap(),
        "- [x] Finish work\n"
    );
}

#[gpui::test]
async fn preview_uses_buffer_contents_instead_of_diff_contents(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "note.md": "new\n"
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir/note.md"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let preview = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                let editor: Entity<Editor> = workspace
                    .active_item(cx)
                    .and_then(|item| item.act_as::<Editor>(cx))
                    .unwrap();
                let buffer = editor.read(cx).buffer().read(cx).as_singleton().unwrap();
                let diff = cx.new(|cx| {
                    BufferDiff::new_with_base_text("old\n", &buffer.read(cx).text_snapshot(), cx)
                });
                let multibuffer = editor.read(cx).buffer().clone();
                multibuffer.update(cx, |multibuffer, cx| {
                    multibuffer.add_diff(diff, cx);
                    multibuffer.set_all_diff_hunks_expanded(cx);
                });

                let diff_text = multibuffer.read(cx).snapshot(cx).text();
                assert!(diff_text.contains("old"));
                assert!(diff_text.contains("new"));

                let preview =
                    MarkdownPreviewView::create_markdown_view(workspace, editor, window, cx);
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                preview
            })
        })
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        preview.read_with(cx, |preview, cx| preview
            .markdown
            .read(cx)
            .source()
            .to_string()),
        "new\n"
    );
}

#[gpui::test]
async fn force_closing_preview_preserves_source_editor_changes(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "todo.md": "- [ ] Finish work\n"
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir/todo.md"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let (preview, editor) = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let editor: Entity<Editor> = workspace
                .read(cx)
                .active_item(cx)
                .and_then(|item| item.act_as::<Editor>(cx))
                .unwrap();

            let preview = workspace.update(cx, |workspace, cx| {
                let preview = MarkdownPreviewView::create_markdown_view(
                    workspace,
                    editor.clone(),
                    window,
                    cx,
                );
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                preview
            });

            (preview, editor)
        })
        .unwrap();
    cx.run_until_parked();

    multi_workspace
        .update(cx, |_, window, cx| {
            let view_handle = preview.downgrade();
            assert!(preview.read(cx).focus_handle.contains_focused(window, cx));
            MarkdownPreviewView::apply_checkbox_toggle_to_editor(&editor, 2..5, true, cx);
            MarkdownPreviewView::refresh_preview(view_handle, window, cx);
        })
        .unwrap();

    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.buffer().read(cx).read(cx).text()),
        "- [x] Finish work\n"
    );

    let close_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.close_item_by_id(preview.entity_id(), SaveIntent::Skip, window, cx)
                })
            })
        })
        .unwrap();

    close_task.await.unwrap();
    cx.run_until_parked();

    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.buffer().read(cx).read(cx).text()),
        "- [x] Finish work\n"
    );
}

#[gpui::test]
async fn double_click_editor_and_preview_tabs(cx: &mut TestAppContext) {
    let (multi_workspace, _) = open_markdown_file(cx, "note.md", "# Note\n").await;
    let cx = &mut VisualTestContext::from_window(multi_workspace.into(), cx);
    click_tab_menu_target(cx, "TAB-0", MouseButton::Left, 2);

    let preview = open_preview_for_active_editor(cx, &multi_workspace);
    click_tab_menu_target(cx, "TAB-1", MouseButton::Left, 2);
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            let pane = multi_workspace.workspace().read(cx).active_pane().read(cx);
            assert_eq!(pane.active_item().unwrap().item_id(), preview.entity_id());
            assert_eq!(pane.preview_item_id(), None);
        })
        .unwrap();
}

#[gpui::test]
async fn tab_context_menu_targets_inactive_items(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({ "plain.txt": "Plain", "note.md": "# Note", "other.md": "# Other" }),
        false,
    )
    .await;
    open_project_file(cx, &project, &multi_workspace, "plain.txt", None, true).await;
    let editor = open_project_file(cx, &project, &multi_workspace, "note.md", None, true)
        .await
        .downcast::<Editor>()
        .unwrap();
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let other_pane = multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.split_pane(pane.clone(), workspace::SplitDirection::Right, window, cx)
            })
        })
        .unwrap();
    let other_editor = open_project_file(
        cx,
        &project,
        &multi_workspace,
        "other.md",
        Some(&other_pane),
        true,
    )
    .await
    .downcast::<Editor>()
    .unwrap();
    let cx = &mut VisualTestContext::from_window(multi_workspace.into(), cx);
    pane.update_in(cx, |pane, window, cx| {
        assert_eq!(pane.index_for_item(&editor), Some(1));
        pane.activate_item(0, false, false, window, cx);
    });
    click_tab_menu_target(cx, "TAB-1", MouseButton::Right, 1);
    click_tab_menu_target(cx, "MENU_ITEM-Open Markdown Preview", MouseButton::Left, 1);
    cx.run_until_parked();
    let preview = cx.update(|_, cx| {
        assert_eq!(workspace.read(cx).active_pane(), &pane);
        let preview = pane
            .read(cx)
            .active_item()
            .unwrap()
            .downcast::<MarkdownPreviewView>()
            .unwrap();
        assert_eq!(
            preview.read(cx).active_editor.as_ref().unwrap().editor,
            editor
        );
        preview
    });
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.remove_item(editor.entity_id(), false, false, window, cx);
            assert_eq!(pane.index_for_item(&preview), Some(1));
            pane.activate_item(0, false, false, window, cx);
        });
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.activate_item(&other_editor, true, true, window, cx));
        });
    });
    click_tab_menu_target(cx, "TAB-1", MouseButton::Right, 1);
    click_tab_menu_target(cx, "MENU_ITEM-Show Source", MouseButton::Left, 1);
    cx.run_until_parked();
    assert_editor_is_active_and_focused(cx, &multi_workspace, &editor);
    assert_no_markdown_preview_items(cx, &multi_workspace);
    cx.update(|_, cx| {
        assert_eq!(
            workspace.read(cx).pane_for_item_id(editor.entity_id()),
            Some(pane)
        );
        assert_eq!(
            other_pane.read(cx).active_item().unwrap().item_id(),
            other_editor.entity_id()
        );
    });
}

#[gpui::test]
async fn splitting_preview_clones_into_new_pane(cx: &mut TestAppContext) {
    let (multi_workspace, _) = open_markdown_file(cx, "note.md", "# Note\n\nBody text\n").await;
    let _preview = open_preview_for_active_editor(cx, &multi_workspace);
    cx.run_until_parked();

    let new_pane = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                workspace.split_and_clone(
                    workspace.active_pane().clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                )
            })
        })
        .unwrap()
        .await
        .unwrap();
    cx.run_until_parked();

    new_pane.read_with(cx, |pane, _| {
        assert!(
            pane.active_item()
                .and_then(|item| item.downcast::<MarkdownPreviewView>())
                .is_some(),
            "splitting a preview should clone it into a new pane"
        );
    });
}

#[gpui::test]
async fn go_back_returns_to_preview_after_opening_another_file(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({ "note.md": "# Note\n", "other.txt": "Other File\n" }),
        false,
    )
    .await;

    open_project_file(cx, &project, &multi_workspace, "note.md", None, true).await;
    let preview = open_preview_for_active_editor(cx, &multi_workspace);
    open_project_file(cx, &project, &multi_workspace, "other.txt", None, true).await;

    let go_back = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let pane = workspace.active_pane().downgrade();
                workspace.go_back(pane, window, cx)
            })
        })
        .unwrap();

    go_back.await.unwrap();
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace.active_item_as::<MarkdownPreviewView>(cx),
            Some(preview.clone()),
            "going back should return to the preview"
        );
    });
}

#[gpui::test]
async fn close_and_return_to_editor_closes_preview_and_focuses_source_editor(
    cx: &mut TestAppContext,
) {
    let (multi_workspace, editor) =
        open_markdown_file(cx, "note.md", "# Note\n\nBody text\n").await;
    let preview = open_preview_for_active_editor(cx, &multi_workspace);
    cx.run_until_parked();

    dispatch_close_and_return_to_editor(cx, &multi_workspace, &preview);
    cx.run_until_parked();

    assert_editor_is_active_and_focused(cx, &multi_workspace, &editor);
    assert_no_markdown_preview_items(cx, &multi_workspace);
}

#[gpui::test]
async fn close_and_return_to_editor_reopens_source_editor_when_editor_tab_was_closed(
    cx: &mut TestAppContext,
) {
    let (multi_workspace, editor) = open_markdown_file(cx, "note.md", "# Note\n").await;
    let preview = open_preview_for_active_editor(cx, &multi_workspace);
    cx.run_until_parked();

    let close_editor_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.close_item_by_id(editor.entity_id(), SaveIntent::Skip, window, cx)
                })
            })
        })
        .unwrap();
    close_editor_task.await.unwrap();
    cx.run_until_parked();

    multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().read(cx);
            assert!(
                preview.read(cx).focus_handle.contains_focused(window, cx),
                "preview should remain focused after closing the source editor tab"
            );
            assert!(
                workspace
                    .items_of_type::<Editor>(cx)
                    .all(|open_editor| open_editor != editor),
                "source editor should no longer be open in any pane"
            );
            assert_eq!(
                workspace.items_of_type::<MarkdownPreviewView>(cx).count(),
                1
            );
        })
        .unwrap();

    dispatch_close_and_return_to_editor(cx, &multi_workspace, &preview);
    cx.run_until_parked();

    assert_editor_is_active_and_focused(cx, &multi_workspace, &editor);
    assert_no_markdown_preview_items(cx, &multi_workspace);
}

#[gpui::test]
async fn close_and_return_to_editor_returns_to_source_when_auto_preview_is_enabled(
    cx: &mut TestAppContext,
) {
    let (project, workspace, multi_workspace) =
        markdown_workspace(cx, json!({ "note.md": "# Note\n" }), false).await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));

    open_project_file(cx, &project, &multi_workspace, "note.md", None, true).await;

    let preview = cx.update(|cx| {
        assert_eq!(workspace.read(cx).items_of_type::<Editor>(cx).count(), 0);
        workspace
            .read(cx)
            .active_item_as::<MarkdownPreviewView>(cx)
            .unwrap()
    });
    let editor = preview.read_with(cx, |preview, _| {
        preview.active_editor.as_ref().unwrap().editor.clone()
    });

    dispatch_close_and_return_to_editor(cx, &multi_workspace, &preview);
    cx.run_until_parked();

    assert_editor_is_active_and_focused(cx, &multi_workspace, &editor);
    assert_no_markdown_preview_items(cx, &multi_workspace);
}

#[gpui::test]
async fn preview_serialized_path_updates_when_source_file_is_renamed(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "todo.md": "![image](image.png)\n",
                "subdir": {},
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let open_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                let worktree_id = workspace
                    .project()
                    .read(cx)
                    .worktrees(cx)
                    .next()
                    .unwrap()
                    .read(cx)
                    .id();
                workspace.open_path((worktree_id, rel_path("todo.md")), None, true, window, cx)
            })
        })
        .unwrap();
    open_task.await.unwrap();
    cx.run_until_parked();

    let (preview, project, workspace_id) = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                workspace.set_random_database_id();
                let workspace_id = workspace.database_id().unwrap();
                let project = workspace.project().clone();
                let editor: Entity<Editor> = workspace
                    .active_item(cx)
                    .and_then(|item| item.act_as::<Editor>(cx))
                    .unwrap();
                let preview =
                    MarkdownPreviewView::create_markdown_view(workspace, editor, window, cx);
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                (preview, project, workspace_id)
            })
        })
        .unwrap();
    let workspace_serialization_tasks = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.flush_all_serialization(window, cx)
        })
        .unwrap();
    for task in workspace_serialization_tasks {
        task.await;
    }

    let serialize_task = multi_workspace
        .update(cx, |multi_workspace, _window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                preview
                    .update(cx, |preview, cx| {
                        preview.serialize(workspace, cx.entity_id().as_u64(), false, cx)
                    })
                    .unwrap()
            })
        })
        .unwrap();
    serialize_task.await.unwrap();

    assert_eq!(
        saved_preview_path(cx, preview.entity_id().as_u64(), workspace_id),
        PathBuf::from(path!("/dir/todo.md"))
    );

    let (entry_id, worktree_id, destination_path) = preview.read_with(cx, |preview, cx| {
        let editor = &preview.active_editor.as_ref().unwrap().editor;
        let buffer = editor.read(cx).buffer().read(cx).as_singleton().unwrap();
        let buffer = buffer.read(cx);
        let file = buffer.file().unwrap();
        let worktree_id = file.worktree_id(cx);
        let source_path = file.path();
        let mut destination_path = source_path.to_rel_path_buf();
        destination_path.pop();
        destination_path.push(rel_path("subdir/renamed.md"));
        let worktree = project.read(cx).worktree_for_id(worktree_id, cx).unwrap();
        let entry_id = worktree.read(cx).entry_for_path(source_path).unwrap().id;
        (
            entry_id,
            worktree_id,
            destination_path.as_rel_path().into_arc(),
        )
    });
    project
        .update(cx, |project, cx| {
            project.rename_entry(entry_id, (worktree_id, destination_path).into(), cx)
        })
        .await
        .unwrap();
    wait_for_preview_serialization(cx).await;

    assert_eq!(
        preview.read_with(cx, |preview, _| preview.base_directory.clone()),
        Some(PathBuf::from(path!("/dir/subdir")))
    );
    assert_eq!(
        saved_preview_path(cx, preview.entity_id().as_u64(), workspace_id),
        PathBuf::from(path!("/dir/subdir/renamed.md"))
    );
}

#[gpui::test]
async fn follow_preview_serialized_path_updates_when_followed_editor_changes(
    cx: &mut TestAppContext,
) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "a.md": "# A\n",
                "b.md": "# B\n",
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let worktree_id = multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .project()
                .read(cx)
                .worktrees(cx)
                .next()
                .unwrap()
                .read(cx)
                .id()
        })
        .unwrap();

    let open_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.open_path((worktree_id, rel_path("a.md")), None, true, window, cx)
            })
        })
        .unwrap();
    let opened_item = open_task.await.unwrap();
    cx.run_until_parked();
    let editor_a = cx.update(|cx| opened_item.act_as::<Editor>(cx).unwrap());

    let open_task = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.open_path((worktree_id, rel_path("b.md")), None, true, window, cx)
            })
        })
        .unwrap();
    let opened_item = open_task.await.unwrap();
    cx.run_until_parked();
    let editor_b = cx.update(|cx| opened_item.act_as::<Editor>(cx).unwrap());
    let editor_b_path = editor_source_path(cx, &editor_b);
    assert_eq!(editor_b_path.as_ref(), rel_path("b.md"));

    let (preview, workspace_id) = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.set_random_database_id();
                let workspace_id = workspace.database_id().unwrap();
                let preview = MarkdownPreviewView::create_following_markdown_view(
                    workspace, editor_a, window, cx,
                );
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                (preview, workspace_id)
            })
        })
        .unwrap();
    let workspace_serialization_tasks = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.flush_all_serialization(window, cx)
        })
        .unwrap();
    for task in workspace_serialization_tasks {
        task.await;
    }
    wait_for_preview_serialization(cx).await;

    let serialize_task = multi_workspace
        .update(cx, |multi_workspace, _window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                preview
                    .update(cx, |preview, cx| {
                        preview.serialize(workspace, cx.entity_id().as_u64(), false, cx)
                    })
                    .unwrap()
            })
        })
        .unwrap();
    serialize_task.await.unwrap();

    assert_eq!(
        saved_preview_path(cx, preview.entity_id().as_u64(), workspace_id),
        PathBuf::from(path!("/dir/a.md"))
    );

    multi_workspace
        .update(cx, |_, window, cx| {
            preview.update(cx, |preview, cx| {
                preview.set_editor(editor_b, window, cx);
            });
        })
        .unwrap();
    wait_for_preview_serialization(cx).await;

    let followed_path = preview_source_path(cx, &preview);
    assert_eq!(followed_path.as_ref(), rel_path("b.md"));

    assert_eq!(
        saved_preview_path(cx, preview.entity_id().as_u64(), workspace_id),
        PathBuf::from(path!("/dir/b.md")),
        "a Follow preview should persist the source editor it most recently followed"
    );
}

#[gpui::test]
async fn default_preview_stays_bound_to_invoking_editor_across_splits(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "todo.md": "- [ ] Finish work\n"
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir/todo.md"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let (preview, second_editor) = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                let first_editor: Entity<Editor> = workspace
                    .active_item(cx)
                    .and_then(|item| item.act_as::<Editor>(cx))
                    .unwrap();
                let buffer = first_editor
                    .read(cx)
                    .buffer()
                    .read(cx)
                    .as_singleton()
                    .unwrap();
                let project = workspace.project().clone();

                let second_editor =
                    cx.new(|cx| Editor::for_buffer(buffer, Some(project), window, cx));
                let new_pane = workspace.split_pane(
                    workspace.active_pane().clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                );
                new_pane.update(cx, |pane, cx| {
                    pane.add_item(
                        Box::new(second_editor.clone()),
                        true,
                        true,
                        None,
                        window,
                        cx,
                    )
                });

                let preview = MarkdownPreviewView::create_markdown_view(
                    workspace,
                    second_editor.clone(),
                    window,
                    cx,
                );
                new_pane.update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                (preview, second_editor)
            })
        })
        .unwrap();
    cx.run_until_parked();

    let bound_editor = preview.read_with(cx, |preview, _| {
        preview.active_editor.as_ref().unwrap().editor.clone()
    });
    assert_eq!(
        bound_editor, second_editor,
        "a Default preview must stay bound to the editor it was opened from, not another \
             editor that happens to share the same buffer in a different split"
    );
}

async fn open_markdown_file(
    cx: &mut TestAppContext,
    file_name: &str,
    contents: &str,
) -> (WindowHandle<MultiWorkspace>, Entity<Editor>) {
    let app_state = init_test(cx);
    let mut entries = serde_json::Map::new();
    entries.insert(file_name.to_string(), json!(contents));
    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/dir"), serde_json::Value::Object(entries))
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir")).join(file_name)],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let editor = multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_item_as::<Editor>(cx)
                .unwrap()
        })
        .unwrap();
    (multi_workspace, editor)
}

fn open_preview_for_active_editor(
    cx: &mut TestAppContext,
    multi_workspace: &WindowHandle<MultiWorkspace>,
) -> Entity<MarkdownPreviewView> {
    multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                let editor: Entity<Editor> = workspace.active_item_as(cx).unwrap();
                let preview =
                    MarkdownPreviewView::create_markdown_view(workspace, editor, window, cx);
                workspace.active_pane().update(cx, |pane, cx| {
                    pane.add_item(Box::new(preview.clone()), true, true, None, window, cx)
                });
                preview
            })
        })
        .unwrap()
}

fn dispatch_close_and_return_to_editor(
    cx: &mut TestAppContext,
    multi_workspace: &WindowHandle<MultiWorkspace>,
    preview: &Entity<MarkdownPreviewView>,
) {
    multi_workspace
        .update(cx, |_, window, cx| {
            assert!(
                preview.read(cx).focus_handle.contains_focused(window, cx),
                "preview must be focused for the keyboard action to dispatch to it"
            );
            window.dispatch_action(Box::new(CloseAndReturnToEditor), cx);
        })
        .unwrap();
}

fn assert_editor_is_active_and_focused(
    cx: &mut TestAppContext,
    multi_workspace: &WindowHandle<MultiWorkspace>,
    expected_editor: &Entity<Editor>,
) {
    multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().read(cx);
            let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();
            assert_eq!(active_editor, *expected_editor);
            assert!(
                expected_editor
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx),
                "source editor should be focused"
            );
        })
        .unwrap();
}

fn assert_no_markdown_preview_items(
    cx: &mut TestAppContext,
    multi_workspace: &WindowHandle<MultiWorkspace>,
) {
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            assert_eq!(
                multi_workspace
                    .workspace()
                    .read(cx)
                    .items_of_type::<MarkdownPreviewView>(cx)
                    .count(),
                0
            );
        })
        .unwrap();
}

#[gpui::test]
async fn opens_markdown_files_in_preview_when_enabled(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "automatic.md": "# Automatic\n",
            "plain.txt": "Plain text\n",
            "targeted.md": "# Targeted\n",
        }),
        false,
    )
    .await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));

    let automatic_editor =
        open_project_file(cx, &project, &multi_workspace, "automatic.md", None, true).await;
    cx.update(|cx| {
        assert_editor_replaced_by_preview(workspace.read(cx), automatic_editor.as_ref(), cx);
    });

    open_project_file(cx, &project, &multi_workspace, "plain.txt", None, true).await;
    cx.update(|cx| {
        assert!(workspace.read(cx).active_item_as::<Editor>(cx).is_some());
    });

    let (target_pane, other_pane) = multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let target_pane = workspace.active_pane().clone();
                let other_pane = workspace.split_pane(
                    target_pane.clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                );
                (target_pane, other_pane)
            })
        })
        .unwrap();
    open_project_file(
        cx,
        &project,
        &multi_workspace,
        "targeted.md",
        Some(&target_pane),
        true,
    )
    .await;
    let preview = cx.update(|cx| {
        let preview = target_pane
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .expect("the Markdown preview should open in the requested pane");
        assert_eq!(
            other_pane
                .read(cx)
                .items_of_type::<MarkdownPreviewView>()
                .count(),
            0
        );
        preview
    });
    assert_eq!(
        preview_source_path(cx, &preview).as_ref(),
        rel_path("targeted.md")
    );
}

#[gpui::test]
async fn first_markdown_file_opens_in_preview_before_language_load(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) =
        markdown_workspace(cx, json!({ "note.md": "# Note\n" }), true).await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));
    let editor = open_project_file(cx, &project, &multi_workspace, "note.md", None, true)
        .await
        .downcast::<Editor>()
        .unwrap();

    cx.update(|cx| {
        assert_editor_replaced_by_preview(workspace.read(cx), &editor, cx);
    });
}

#[gpui::test]
async fn workspace_restore_does_not_auto_preview_markdown(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "restored.md": "# Restored\n",
            "ordinary.md": "# Ordinary\n",
        }),
        false,
    )
    .await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));
    workspace.update(cx, |workspace, _| workspace.set_restoring_workspace(true));

    let restored_editor =
        open_project_file(cx, &project, &multi_workspace, "restored.md", None, true)
            .await
            .downcast::<Editor>()
            .unwrap();
    cx.update(|cx| {
        let workspace = workspace.read(cx);
        assert_eq!(
            workspace.active_item_as::<Editor>(cx),
            Some(restored_editor)
        );
        assert_eq!(
            workspace.items_of_type::<MarkdownPreviewView>(cx).count(),
            0
        );
    });

    workspace.update(cx, |workspace, _| workspace.set_restoring_workspace(false));
    let ordinary_editor =
        open_project_file(cx, &project, &multi_workspace, "ordinary.md", None, true)
            .await
            .downcast::<Editor>()
            .unwrap();
    cx.update(|cx| {
        assert_editor_replaced_by_preview(workspace.read(cx), &ordinary_editor, cx);
    });
}

#[gpui::test]
async fn dirty_markdown_editor_is_retained_when_auto_preview_runs(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) =
        markdown_workspace(cx, json!({ "note.md": "# Note\n" }), false).await;
    let editor = open_project_file(cx, &project, &multi_workspace, "note.md", None, true)
        .await
        .downcast::<Editor>()
        .unwrap();
    editor.update(cx, |editor, cx| {
        let end = editor.buffer().read(cx).snapshot(cx).len();
        editor.edit([(end..end, "dirty\n")], cx);
    });
    cx.update(|cx| set_auto_preview_enabled(cx, true));

    multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let workspace = workspace.read(cx);
        assert!(
            workspace
                .panes()
                .iter()
                .any(|pane| pane.read(cx).index_for_item(&editor).is_some())
        );
        assert_eq!(
            workspace.items_of_type::<MarkdownPreviewView>(cx).count(),
            1
        );
    });
}

#[gpui::test]
async fn automatic_previews_preserve_temporary_tab_semantics(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "first.md": "# First\n",
            "second.md": "# Second\n",
        }),
        false,
    )
    .await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));

    for path in ["first.md", "second.md"] {
        let open = multi_workspace
            .update(cx, |_, window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.open_path_preview(
                        test_project_path(&project, path, cx),
                        None,
                        true,
                        true,
                        true,
                        window,
                        cx,
                    )
                })
            })
            .unwrap();
        open.await.unwrap();
        cx.run_until_parked();

        let preview = cx.update(|cx| {
            let pane = workspace.read(cx).active_pane().read(cx);
            let preview = pane
                .preview_item()
                .and_then(|item| item.downcast::<MarkdownPreviewView>())
                .unwrap();
            assert_eq!(pane.items_len(), 1);
            preview
        });
        assert_eq!(preview_source_path(cx, &preview).as_ref(), rel_path(path));
    }
}

#[gpui::test]
async fn automatic_preview_preserves_pane_activation_and_focus(cx: &mut TestAppContext) {
    let (project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({
            "plain.txt": "Plain\n",
            "active.md": "# Active\n",
            "background.md": "# Background\n",
        }),
        false,
    )
    .await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));
    let plain_editor = open_project_file(cx, &project, &multi_workspace, "plain.txt", None, true)
        .await
        .downcast::<Editor>()
        .unwrap();

    let (plain_pane, target_pane) = multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                let plain_pane = workspace.active_pane().clone();
                let target_pane = workspace.split_pane(
                    plain_pane.clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                );
                plain_editor.focus_handle(cx).focus(window, cx);
                (plain_pane, target_pane)
            })
        })
        .unwrap();
    open_project_file(
        cx,
        &project,
        &multi_workspace,
        "active.md",
        Some(&target_pane),
        false,
    )
    .await;

    let target_preview = multi_workspace
        .update(cx, |_, window, cx| {
            assert_eq!(workspace.read(cx).active_pane(), &target_pane);
            let target_preview = target_pane
                .read(cx)
                .active_item()
                .and_then(|item| item.downcast::<MarkdownPreviewView>())
                .unwrap();
            assert!(plain_editor.focus_handle(cx).contains_focused(window, cx));
            target_preview
        })
        .unwrap();
    multi_workspace
        .update(cx, |_, window, cx| {
            target_preview.focus_handle(cx).focus(window, cx);
        })
        .unwrap();

    let open_background = multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_path_preview(
                    test_project_path(&project, "background.md", cx),
                    Some(plain_pane.downgrade()),
                    false,
                    false,
                    false,
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    open_background.await.unwrap();
    cx.run_until_parked();

    multi_workspace
        .update(cx, |_, window, cx| {
            assert_eq!(workspace.read(cx).active_pane(), &target_pane);
            assert!(
                plain_pane
                    .read(cx)
                    .active_item()
                    .and_then(|item| item.downcast::<MarkdownPreviewView>())
                    .is_some()
            );
            assert!(target_preview.focus_handle(cx).contains_focused(window, cx));
        })
        .unwrap();
}

#[gpui::test]
async fn targeted_markdown_open_reveals_the_source_position(cx: &mut TestAppContext) {
    let (_project, workspace, multi_workspace) = markdown_workspace(
        cx,
        json!({ "note.md": "# Heading\n\nFirst line\nTarget line\n" }),
        false,
    )
    .await;
    cx.update(|cx| set_auto_preview_enabled(cx, true));
    let open_target = OpenTarget::Path(
        PathWithPosition {
            path: PathBuf::from(path!("/project/note.md")),
            row: Some(4),
            column: Some(3),
        },
        false,
        OpenTargetFoundBy::BackgroundPathResolution,
    );
    let open = multi_workspace
        .update(cx, |_, window, cx| {
            workspace.update(cx, |_, cx| {
                cx.spawn_in(window, async move |workspace, cx| {
                    open_resolved_target(&workspace, &open_target, cx).await
                })
            })
        })
        .unwrap();
    assert!(open.await.unwrap());
    cx.run_until_parked();

    multi_workspace
        .update(cx, |_, window, cx| {
            let preview = workspace
                .read(cx)
                .active_item_as::<MarkdownPreviewView>(cx)
                .unwrap();
            let editor = preview
                .read(cx)
                .active_editor
                .as_ref()
                .unwrap()
                .editor
                .clone();
            let source_index = editor
                .update(cx, |editor, cx| {
                    MarkdownPreviewView::selected_source_index(editor, cx)
                })
                .unwrap();
            assert_eq!(preview.read(cx).active_source_index, Some(source_index));
            assert!(preview.read(cx).focus_handle.is_focused(window));
            assert!(
                workspace
                    .read(cx)
                    .panes()
                    .iter()
                    .all(|pane| { pane.read(cx).index_for_item(&editor).is_none() })
            );
        })
        .unwrap();
}

#[gpui::test]
async fn preview_opens_for_the_given_pane_not_the_focused_editor(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/dir"),
            json!({
                "a.md": "# A\n",
                "b.md": "# B\n"
            }),
        )
        .await;

    cx.update(|cx| {
        open_paths(
            &[PathBuf::from(path!("/dir/a.md"))],
            app_state.clone(),
            workspace::OpenOptions::default(),
            cx,
        )
    })
    .await
    .unwrap();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    let workspace = multi_workspace
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let project = workspace.read_with(cx, |workspace, _| workspace.project().clone());
    let b_buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/b.md"), cx)
        })
        .await
        .unwrap();

    let (first_pane, a_editor, second_pane, b_editor) = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                let first_pane = workspace.active_pane().clone();
                let a_editor: Entity<Editor> = workspace
                    .active_item(cx)
                    .and_then(|item| item.act_as::<Editor>(cx))
                    .unwrap();
                let project = workspace.project().clone();
                let second_pane = workspace.split_pane(
                    first_pane.clone(),
                    workspace::SplitDirection::Right,
                    window,
                    cx,
                );
                let b_editor = cx.new(|cx| Editor::for_buffer(b_buffer, Some(project), window, cx));
                second_pane.update(cx, |pane, cx| {
                    pane.add_item(Box::new(b_editor.clone()), true, true, None, window, cx)
                });
                (first_pane, a_editor, second_pane, b_editor)
            })
        })
        .unwrap();
    cx.run_until_parked();

    // With focus in the second pane (`b.md`), simulate clicking the
    // preview button in the first pane's toolbar, which targets that
    // pane's own editor (`a.md`).
    multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            workspace.update(cx, |workspace, cx| {
                assert_eq!(
                    workspace.active_pane(),
                    &second_pane,
                    "test precondition: focus must be in the second pane"
                );
                MarkdownPreviewView::open_preview_in_pane(
                    workspace,
                    a_editor.clone(),
                    first_pane.clone(),
                    window,
                    cx,
                );
            })
        })
        .unwrap();
    cx.run_until_parked();

    cx.update(|cx| {
        let preview = first_pane
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<MarkdownPreviewView>())
            .expect("the preview must open in the pane whose button was clicked");
        let bound_editor = preview
            .read(cx)
            .active_editor
            .as_ref()
            .unwrap()
            .editor
            .clone();
        assert_eq!(
            bound_editor, a_editor,
            "the preview must be bound to the clicked pane's editor, not the focused editor"
        );
        assert_eq!(
            second_pane
                .read(cx)
                .active_item()
                .and_then(|item| item.downcast::<Editor>()),
            Some(b_editor),
            "the focused pane's content must be unaffected"
        );
    });
}

#[gpui::test]
async fn derives_remote_preview_source_directory(cx: &mut TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let worktree = project.update(cx, |project, cx| {
        project.add_test_remote_worktree("/remote/project", cx)
    });
    let file: Arc<dyn language::File> = Arc::new(project::File {
        worktree,
        path: rel_path("docs/readme.md").into(),
        disk_state: DiskState::New,
        entry_id: None,
        is_local: false,
        is_private: false,
    });
    let buffer = cx.new(|cx| {
        let mut buffer = Buffer::local("# readme\n", cx);
        buffer.file_updated(file, cx);
        buffer
    });
    let (editor, cx) =
        cx.add_window_view(|window, cx| Editor::for_buffer(buffer, Some(project), window, cx));

    let folder = editor.read_with(cx, |editor, cx| {
        MarkdownPreviewView::get_folder_for_active_editor(editor, cx)
    });
    assert_eq!(folder, Some(PathBuf::from("/remote/project/docs")));
}

fn init_test(cx: &mut TestAppContext) -> Arc<AppState> {
    cx.update(|cx| {
        cx.set_global(db::AppDatabase::test_new());
        let state = AppState::test(cx);
        editor::init(cx);
        crate::init(cx);
        state
    })
}

async fn markdown_workspace(
    cx: &mut TestAppContext,
    files: serde_json::Value,
    lazy_language: bool,
) -> (
    Entity<Project>,
    Entity<Workspace>,
    WindowHandle<MultiWorkspace>,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/project"), files).await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    if lazy_language {
        register_lazy_markdown_language(&project, cx);
    } else {
        register_markdown_language(&project, cx);
    }
    let multi_workspace =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    (project, workspace, multi_workspace)
}

async fn open_project_file(
    cx: &mut TestAppContext,
    project: &Entity<Project>,
    multi_workspace: &WindowHandle<MultiWorkspace>,
    path: &str,
    pane: Option<&Entity<Pane>>,
    focus_item: bool,
) -> Box<dyn ItemHandle> {
    let open = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.open_path(
                    test_project_path(project, path, cx),
                    pane.map(Entity::downgrade),
                    focus_item,
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    let item = open.await.unwrap();
    cx.run_until_parked();
    item
}

fn assert_editor_replaced_by_preview(workspace: &Workspace, editor: &dyn ItemHandle, cx: &App) {
    assert!(
        workspace
            .active_item_as::<MarkdownPreviewView>(cx)
            .is_some()
    );
    assert!(
        workspace
            .panes()
            .iter()
            .all(|pane| pane.read(cx).index_for_item(editor).is_none())
    );
}

fn set_auto_preview_enabled(cx: &mut App, enabled: bool) {
    settings::SettingsStore::update_global(cx, |store, cx| {
        store.update_user_settings(cx, |settings| {
            settings
                .markdown_preview
                .get_or_insert_default()
                .open_markdown_files_in_preview = Some(enabled);
        });
    });
}

fn test_project_path(project: &Entity<Project>, path: &str, cx: &App) -> ProjectPath {
    let worktree_id = project.read(cx).worktrees(cx).next().unwrap().read(cx).id();
    ProjectPath {
        worktree_id,
        path: rel_path(path).into(),
    }
}

fn markdown_language_config() -> language::LanguageConfig {
    language::LanguageConfig {
        name: "Markdown".into(),
        matcher: Arc::new(language::LanguageMatcher {
            path_suffixes: vec!["md".to_string(), "markdown".to_string()],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn register_markdown_language(project: &Entity<Project>, cx: &mut TestAppContext) {
    let languages = project.read_with(cx, |project, _| project.languages().clone());
    languages.add(Arc::new(language::Language::new(
        markdown_language_config(),
        None,
    )));
}

fn register_lazy_markdown_language(project: &Entity<Project>, cx: &mut TestAppContext) {
    project
        .read_with(cx, |project, _| project.languages().clone())
        .register_test_language(markdown_language_config());
}

async fn wait_for_preview_serialization(cx: &mut TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
}

fn saved_preview_path(
    cx: &mut TestAppContext,
    item_id: ItemId,
    workspace_id: WorkspaceId,
) -> PathBuf {
    cx.update(|cx| {
        super::persistence::MarkdownPreviewDb::global(cx)
            .get_preview(item_id, workspace_id)
            .unwrap()
            .unwrap()
            .0
    })
}

fn preview_source_path(
    cx: &mut TestAppContext,
    preview: &Entity<MarkdownPreviewView>,
) -> Arc<RelPath> {
    let editor = preview.read_with(cx, |preview, _| {
        preview.active_editor.as_ref().unwrap().editor.clone()
    });
    editor_source_path(cx, &editor)
}

fn editor_source_path(cx: &mut TestAppContext, editor: &Entity<Editor>) -> Arc<RelPath> {
    editor.read_with(cx, |editor, cx| {
        let buffer = editor.buffer().read(cx).as_singleton().unwrap();
        buffer.read(cx).file().unwrap().path().clone()
    })
}

fn click_tab_menu_target(
    cx: &mut VisualTestContext,
    selector: &'static str,
    button: MouseButton,
    click_count: usize,
) {
    cx.run_until_parked();
    let position = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing click target: {selector}"))
        .center();
    cx.simulate_event(MouseDownEvent {
        position,
        button,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position,
        button,
        modifiers: Modifiers::default(),
        click_count,
    });
}

fn markdown_fixture_directory(tree: &TempTree) -> PathBuf {
    tree.path().join("docs")
}

#[track_caller]
fn assert_resolved_preview_image_path(
    resolved: Option<ImageSource>,
    expected_path: &std::path::Path,
) {
    match resolved {
        Some(ImageSource::Resource(Resource::Path(path))) => {
            assert_eq!(path.as_ref(), expected_path);
        }
        _ => panic!("Expected preview image to resolve to a local path"),
    }
}

#[gpui::test]
fn finds_closed_mermaid_blocks_only(cx: &mut TestAppContext) {
    let markdown = cx.new(|cx| {
        markdown::Markdown::new(
            "```mermaid\nflowchart TD\nA --> B\n```\n\n- item\n\n  ```mermaid\n  pie\n  ```\n\n```rust\nfn main() {}\n```\n\n```mermaid\nunclosed\n"
                .into(),
            None,
            None,
            cx,
        )
    });
    cx.run_until_parked();
    markdown.read_with(cx, |markdown, _| {
        let parsed = markdown.parsed_markdown();
        assert_eq!(
            super::mermaid_sources(parsed.source(), parsed.events()),
            ["flowchart TD\nA --> B\n", "  pie\n"]
        );
    });
}
