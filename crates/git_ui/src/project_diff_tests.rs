use buffer_diff::DiffHunkSecondaryStatus;
use db::indoc;
use editor::test::editor_test_context::{EditorTestContext, assert_state_with_diff};
use gpui::{TestAppContext, VisualTestContext};
use multi_buffer::PathKey;
use project::{FakeFs, git_store::MAX_CONCURRENT_OBJECT_READS};
use serde_json::json;
use settings::{DiffViewStyle, GitPanelGroupBy, GitPanelSortBy, SettingsStore};
use std::path::Path;
use unindent::Unindent as _;
use util::{path, rel_path::rel_path};

use workspace::MultiWorkspace;

use super::*;

#[ctor::ctor(unsafe)]
fn init_logger() {
    zlog::init_test();
}

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.diff_view_style = Some(DiffViewStyle::Unified);
            });
        });
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        crate::init(cx);
    });
}

use wu_actions::git as git_actions;

use crate::branch_diff::BranchDiff;
use crate::project_diff::{self, ProjectDiff};

#[test]
fn test_legacy_branch_diff_rows_migrate_to_their_own_kind() {
    use db::sqlez::{
        connection::Connection,
        domain::{Domain as _, Migrator as _},
    };

    let connection = Connection::open_memory(Some(
        "test_legacy_branch_diff_rows_migrate_to_their_own_kind",
    ));
    connection.exec("PRAGMA foreign_keys = OFF").unwrap()().unwrap();
    workspace::WorkspaceDb::migrate(&connection).unwrap();
    connection
        .migrate(
            persistence::ProjectDiffDb::NAME,
            &persistence::ProjectDiffDb::MIGRATIONS[..1],
            &mut |_, _, _| false,
        )
        .unwrap();

    connection
        .exec(
            "INSERT INTO workspaces(workspace_id) VALUES (1);
                INSERT INTO panes(pane_id, workspace_id, active) VALUES (1, 1, 1);
                INSERT INTO items(item_id, workspace_id, pane_id, kind, position, active) VALUES
                    (1, 1, 1, 'ProjectDiff', 0, 1),
                    (2, 1, 1, 'ProjectDiff', 1, 0)",
        )
        .unwrap()()
    .unwrap();
    let head = serde_json::to_string(&DiffBase::Head).unwrap();
    let merge = serde_json::to_string(&DiffBase::Merge {
        base_ref: "main".into(),
    })
    .unwrap();
    connection
        .exec_bound::<(String, String)>(
            "INSERT INTO project_diffs(workspace_id, item_id, diff_base) VALUES (1, 1, ?), (1, 2, ?)",
        )
        .unwrap()((head, merge))
    .unwrap();

    persistence::ProjectDiffDb::migrate(&connection).unwrap();

    let kinds = connection
        .select::<(i64, String)>("SELECT item_id, kind FROM items ORDER BY item_id")
        .unwrap()()
    .unwrap();
    assert_eq!(
        kinds,
        [
            (1, "ProjectDiff".to_string()),
            (2, "BranchDiff".to_string())
        ]
    );
}

#[gpui::test]
async fn test_diff_action_follows_diff_base_setting(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "committed.txt": "head\n",
        }),
    )
    .await;
    fs.set_head_and_index_for_repo(
        Path::new(path!("/project/.git")),
        &[("committed.txt", "head\n".into())],
    );
    fs.set_merge_base_content_for_repo(
        Path::new(path!("/project/.git")),
        &[("committed.txt", "base\n".into())],
    );

    let project = Project::test(fs, [Path::new(path!("/project"))], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());
    cx.focus(&workspace);

    cx.update(|_window, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git.get_or_insert_default().diff_base =
                    Some(GitDiffBaseSetting::DefaultBranch);
            });
        });
    });
    cx.run_until_parked();
    project.read_with(cx, |project, cx| {
        assert_eq!(
            project.git_store().read(cx).diff_base(),
            GitDiffBaseSetting::DefaultBranch
        );
    });

    cx.update(|window, cx| {
        window.dispatch_action(ToggleDiffBase.boxed_clone(), cx);
    });
    cx.run_until_parked();
    project.read_with(cx, |project, cx| {
        assert_eq!(
            project.git_store().read(cx).diff_base(),
            GitDiffBaseSetting::DefaultBranch
        );
    });

    cx.update(|window, cx| {
        window.dispatch_action(ToggleDiffBase.boxed_clone(), cx);
    });
    cx.run_until_parked();
    project.read_with(cx, |project, cx| {
        assert_eq!(
            project.git_store().read(cx).diff_base(),
            GitDiffBaseSetting::Head
        );
    });

    cx.update(|window, cx| {
        window.dispatch_action(ToggleDiffBase.boxed_clone(), cx);
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        window.dispatch_action(Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.active_item_as::<BranchDiff>(cx).is_some());
        assert_eq!(workspace.items_of_type::<ProjectDiff>(cx).count(), 0);
    });

    cx.update(|window, cx| {
        window.dispatch_action(DiffHead.boxed_clone(), cx);
    });
    cx.run_until_parked();
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.active_item_as::<ProjectDiff>(cx).is_some());
    });

    cx.update(|_window, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git.get_or_insert_default().diff_base = Some(GitDiffBaseSetting::Head);
            });
        });
    });
    cx.run_until_parked();
    let repository_id = project.read_with(cx, |project, cx| {
        assert_eq!(
            project.git_store().read(cx).diff_base(),
            GitDiffBaseSetting::Head
        );
        project.active_repository(cx).unwrap().read(cx).id
    });

    cx.update(|window, cx| {
        window.dispatch_action(DeployBranchDiff.boxed_clone(), cx);
    });
    cx.run_until_parked();
    project.read_with(cx, |project, cx| {
        assert!(
            project
                .git_store()
                .read(cx)
                .display_diff_for_repo(repository_id)
                .is_none()
        );
    });
}

#[gpui::test]
async fn test_update_on_uncommit(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "README.md": "# My cool project\n".to_owned()
        }),
    )
    .await;
    fs.set_head_and_index_for_repo(
        Path::new(path!("/project/.git")),
        &[("README.md", "# My cool project\n".to_owned())],
    );
    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    cx.run_until_parked();

    let _editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path("README.md")), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();
    let item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    cx.focus(&item);
    let editor = item.read_with(cx, |item, cx| item.editor(cx).read(cx).rhs_editor().clone());

    fs.set_head_and_index_for_repo(
        Path::new(path!("/project/.git")),
        &[(
            "README.md",
            "# My cool project\nDetails to come.\n".to_owned(),
        )],
    );
    cx.run_until_parked();

    let mut cx = EditorTestContext::for_editor_in(editor, cx).await;

    cx.assert_excerpts_with_selections("[EXCERPT]\nˇ# My cool project\nDetails to come.\n");
}

#[gpui::test]
async fn test_deploy_at_respects_active_repository_selection(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project_a"),
        json!({
            ".git": {},
            "a.txt": "CHANGED_A\n",
        }),
    )
    .await;
    fs.insert_tree(
        path!("/project_b"),
        json!({
            ".git": {},
            "b.txt": "CHANGED_B\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        Path::new(path!("/project_a/.git")),
        &[("a.txt", "original_a\n".to_string())],
    );
    fs.set_head_and_index_for_repo(
        Path::new(path!("/project_b/.git")),
        &[("b.txt", "original_b\n".to_string())],
    );

    let project = Project::test(
        fs.clone(),
        [
            Path::new(path!("/project_a")),
            Path::new(path!("/project_b")),
        ],
        cx,
    )
    .await;

    let (worktree_a_id, worktree_b_id) = project.read_with(cx, |project, cx| {
        let mut worktrees: Vec<_> = project.worktrees(cx).collect();
        worktrees.sort_by_key(|w| w.read(cx).abs_path());
        (worktrees[0].read(cx).id(), worktrees[1].read(cx).id())
    });

    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    cx.run_until_parked();

    // Select project A explicitly and open the diff.
    workspace.update(cx, |workspace, cx| {
        let git_store = workspace.project().read(cx).git_store().clone();
        git_store.update(cx, |git_store, cx| {
            git_store.set_active_repo_for_worktree(worktree_a_id, cx);
        });
    });
    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let diff_item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    let paths_a = diff_item.read_with(cx, |diff, cx| diff.excerpt_paths(cx));
    assert_eq!(paths_a.len(), 1);
    assert_eq!(*paths_a[0], *"a.txt");

    // Switch the explicit active repository to project B and re-run the diff action.
    workspace.update(cx, |workspace, cx| {
        let git_store = workspace.project().read(cx).git_store().clone();
        git_store.update(cx, |git_store, cx| {
            git_store.set_active_repo_for_worktree(worktree_b_id, cx);
        });
    });
    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let same_diff_item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    assert_eq!(diff_item.entity_id(), same_diff_item.entity_id());

    let paths_b = diff_item.read_with(cx, |diff, cx| diff.excerpt_paths(cx));
    assert_eq!(paths_b.len(), 1);
    assert_eq!(*paths_b[0], *"b.txt");

    let active_repository_path = project.read_with(cx, |project, cx| {
        project
            .active_repository(cx)
            .map(|repository| repository.read(cx).work_directory_abs_path.clone())
    });

    assert_eq!(
        active_repository_path.as_deref(),
        Some(Path::new(path!("/project_b"))),
        "Project B should remain the active repository"
    );
}

#[gpui::test]
async fn test_project_diff_actions_filter_mixed_staged_and_unstaged_hunks(cx: &mut TestAppContext) {
    init_test(cx);

    let committed_contents = r#"
            fn main() {
                println!("hello world");
            }
        "#
    .unindent();
    let staged_contents = r#"
            fn main() {
                println!("goodbye world");
            }
        "#
    .unindent();
    let file_contents = r#"
            // print goodbye
            fn main() {
                println!("goodbye world");
            }
        "#
    .unindent();

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "src": {
                "main.rs": file_contents,
            }
        }),
    )
    .await;

    fs.set_head_for_repo(
        Path::new(path!("/project/.git")),
        &[("src/main.rs", committed_contents)],
        "deadbeef",
    );
    fs.set_index_for_repo(
        Path::new(path!("/project/.git")),
        &[("src/main.rs", staged_contents)],
    );

    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    cx.run_until_parked();

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let diff_item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    let diff_editor =
        diff_item.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());
    assert_eq!(
        diff_editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], &snapshot)
                .map(|hunk| hunk.status.secondary)
                .collect::<Vec<_>>()
        }),
        vec![
            DiffHunkSecondaryStatus::HasSecondaryHunk,
            DiffHunkSecondaryStatus::NoSecondaryHunk,
        ]
    );

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(git_actions::ViewUnstagedChanges.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let unstaged_item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<UnstagedDiff>(cx).unwrap()
    });
    assert_ne!(diff_item.entity_id(), unstaged_item.entity_id());
    let unstaged_editor = workspace.update(cx, |workspace, cx| {
        let active_item = workspace.active_item(cx).unwrap();
        assert_eq!(active_item.tab_content_text(0, cx), "Unstaged Changes");
        active_item
            .act_as::<DiffMultibuffer>(cx)
            .unwrap()
            .read(cx)
            .editor()
            .read(cx)
            .rhs_editor()
            .clone()
    });
    assert_eq!(
        unstaged_editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], &snapshot)
                .map(|hunk| hunk.status.secondary)
                .collect::<Vec<_>>()
        }),
        vec![DiffHunkSecondaryStatus::NoSecondaryHunk]
    );

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(git_actions::ViewUncommittedChanges.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let uncommitted_item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    assert_eq!(diff_item.entity_id(), uncommitted_item.entity_id());
    assert_eq!(
        uncommitted_item.read_with(cx, |diff, cx| diff.tab_content_text(0, cx)),
        "Uncommitted Changes"
    );
    let uncommitted_editor =
        uncommitted_item.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());
    assert_eq!(
        uncommitted_editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], &snapshot)
                .map(|hunk| hunk.status.secondary)
                .collect::<Vec<_>>()
        }),
        vec![
            DiffHunkSecondaryStatus::HasSecondaryHunk,
            DiffHunkSecondaryStatus::NoSecondaryHunk,
        ]
    );

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(git_actions::ViewStagedChanges.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let staged_editor = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<StagedDiff>(cx).unwrap();
        let active_item = workspace.active_item(cx).unwrap();
        assert_eq!(active_item.tab_content_text(0, cx), "Staged Changes");
        active_item
            .act_as::<DiffMultibuffer>(cx)
            .unwrap()
            .read(cx)
            .editor()
            .read(cx)
            .rhs_editor()
            .clone()
    });
    assert_eq!(
        staged_editor.read_with(cx, |editor, cx| {
            let snapshot = editor.buffer().read(cx).snapshot(cx);
            editor
                .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], &snapshot)
                .map(|hunk| hunk.status.secondary)
                .collect::<Vec<_>>()
        }),
        vec![DiffHunkSecondaryStatus::NoSecondaryHunk]
    );
}

#[gpui::test(iterations = 10)]
async fn test_excerpts_are_ordered_by_path(cx: &mut TestAppContext) {
    init_test(cx);

    const FILE_COUNT: usize = 20;

    let names = (0..FILE_COUNT)
        .map(|index| format!("f{index:02}.txt"))
        .collect::<Vec<_>>();

    let fs = FakeFs::new(cx.executor());
    let mut tree = serde_json::Map::new();
    tree.insert(".git".to_owned(), json!({}));
    for (index, name) in names.iter().enumerate() {
        tree.insert(name.clone(), json!(format!("new-{index:02}\n")));
    }
    fs.insert_tree(path!("/project"), serde_json::Value::Object(tree))
        .await;

    let head = names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), format!("old-{index:02}\n")))
        .collect::<Vec<_>>();
    fs.set_head_and_index_for_repo(Path::new(path!("/project/.git")), &head);

    let project = Project::test(fs, [Path::new(path!("/project"))], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    cx.run_until_parked();

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });
    cx.run_until_parked();

    let item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    let editor = item.read_with(cx, |item, cx| item.editor(cx).read(cx).rhs_editor().clone());
    let text = editor.update(cx, |editor, cx| {
        editor.buffer().read(cx).snapshot(cx).text()
    });

    // Unique per-file content, so appearance order is excerpt order.
    let actual = text
        .lines()
        .filter(|line| line.starts_with("new-"))
        .collect::<Vec<_>>();
    let expected = (0..FILE_COUNT)
        .map(|index| format!("new-{index:02}"))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
}

#[gpui::test]
async fn test_merge_base_loading_is_incremental(cx: &mut TestAppContext) {
    init_test(cx);

    const FILE_COUNT: usize = MAX_CONCURRENT_OBJECT_READS + 4;

    let names = (0..FILE_COUNT)
        .map(|index| format!("f{index:02}.txt"))
        .collect::<Vec<_>>();

    let project_root = Path::new(path!("/project"));
    let dot_git = project_root.join(".git");

    let fs = FakeFs::new(cx.executor());
    let mut tree = serde_json::Map::new();
    tree.insert(".git".to_owned(), json!({}));
    for (index, name) in names.iter().enumerate() {
        tree.insert(name.clone(), json!(format!("new-{index:02}\n")));
    }
    fs.insert_tree(project_root, serde_json::Value::Object(tree))
        .await;

    let merge_base = names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.as_str(), format!("old-{index:02}\n")))
        .collect::<Vec<_>>();
    let oids = fs.set_merge_base_content_for_repo(&dot_git, &merge_base);
    let gate = fs.install_blob_read_gate_for_repo(&dot_git);

    let project = Project::test(fs, [project_root], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let branch_diff = cx
        .update(|window, cx| {
            BranchDiff::new_with_default_branch(project.clone(), workspace, window, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();

    assert!(gate.waiting() > 0 && gate.waiting() < FILE_COUNT);

    let editor =
        branch_diff.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());
    let shown = |cx: &mut VisualTestContext| {
        editor
            .update(cx, |editor, cx| {
                editor.buffer().read(cx).snapshot(cx).text()
            })
            .lines()
            .filter(|line| line.starts_with("new-"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };

    assert!(shown(cx).is_empty());

    assert!(gate.release(oids[0]));
    cx.run_until_parked();
    assert_eq!(shown(cx), vec!["new-00".to_owned()]);

    gate.open();
    cx.run_until_parked();
    let expected = (0..FILE_COUNT)
        .map(|index| format!("new-{index:02}"))
        .collect::<Vec<_>>();
    assert_eq!(shown(cx), expected);
}

#[gpui::test]
async fn test_go_to_prev_hunk_multibuffer(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/a"),
        json!({
            ".git": {},
            "a.txt": "created\n",
            "b.txt": "really changed\n",
            "c.txt": "unchanged\n"
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        Path::new(path!("/a/.git")),
        &[
            ("b.txt", "before\n".to_string()),
            ("c.txt", "unchanged\n".to_string()),
            ("d.txt", "deleted\n".to_string()),
        ],
    );

    let project = Project::test(fs, [Path::new(path!("/a"))], cx).await;
    let (created_entry_id, changed_entry_id) = project.read_with(cx, |project, cx| {
        let entry_id = |path| {
            let project_path = project
                .find_project_path(path, cx)
                .expect("diff path should resolve");
            project
                .entry_for_path(&project_path, cx)
                .expect("diff path should have a project entry")
                .id
        };
        (entry_id(path!("/a/a.txt")), entry_id(path!("/a/b.txt")))
    });
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    cx.run_until_parked();

    cx.focus(&workspace);
    cx.update(|window, cx| {
        window.dispatch_action(project_diff::Diff.boxed_clone(), cx);
    });

    cx.run_until_parked();

    let item = workspace.update(cx, |workspace, cx| {
        workspace.active_item_as::<ProjectDiff>(cx).unwrap()
    });
    cx.focus(&item);
    let editor = item.read_with(cx, |item, cx| item.editor(cx).read(cx).rhs_editor().clone());

    let mut cx = EditorTestContext::for_editor_in(editor, cx).await;

    cx.set_selections_state(indoc!(
        "
            before
            really changed

            deleted

            ˇcreated
        "
    ));
    assert_eq!(
        project.read_with(&cx.cx, |project, _| project.active_entry()),
        Some(created_entry_id)
    );

    cx.dispatch_action(editor::actions::GoToPreviousHunk);

    cx.assert_excerpts_with_selections(indoc!(
        "
            [EXCERPT]
            before
            really changed
            [EXCERPT]
            ˇ[FOLDED]
            [EXCERPT]
            created
        "
    ));
    assert_eq!(
        project.read_with(&cx.cx, |project, _| project.active_entry()),
        None
    );

    cx.dispatch_action(editor::actions::GoToPreviousHunk);

    cx.assert_excerpts_with_selections(indoc!(
        "
            [EXCERPT]
            ˇbefore
            really changed
            [EXCERPT]
            [FOLDED]
            [EXCERPT]
            created
        "
    ));
    assert_eq!(
        project.read_with(&cx.cx, |project, _| project.active_entry()),
        Some(changed_entry_id)
    );

    cx.cx.update(|_, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.diff_view_style = Some(DiffViewStyle::Split);
            });
        });
    });
    cx.cx.run_until_parked();

    let lhs_editor = item.read_with(&cx.cx, |item, cx| {
        item.editor(cx)
            .read(cx)
            .lhs_editor()
            .cloned()
            .expect("split diff should have a left editor")
    });
    let mut lhs_cx = EditorTestContext::for_editor_in(lhs_editor, &mut cx.cx).await;
    lhs_cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([multi_buffer::Anchor::Max..multi_buffer::Anchor::Max]);
        });
    });
    lhs_cx.update_editor(|editor, window, cx| {
        editor.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([multi_buffer::Anchor::Min..multi_buffer::Anchor::Min]);
        });
    });
    assert_eq!(
        project.read_with(&lhs_cx.cx, |project, _| project.active_entry()),
        Some(changed_entry_id)
    );
}

#[gpui::test]
async fn test_save_after_restore(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "foo.txt": "FOO\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;

    fs.set_head_for_repo(
        path!("/project/.git").as_ref(),
        &[("foo.txt", "foo\n".into())],
        "deadbeef",
    );
    fs.set_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("foo.txt", "foo\n".into())],
    );

    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    let editor = diff.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());
    assert_state_with_diff(
        &editor,
        cx,
        &"
                - ˇfoo
                + FOO
            "
        .unindent(),
    );

    editor
        .update_in(cx, |editor, window, cx| {
            editor.git_restore(&Default::default(), window, cx);
            editor.save(SaveOptions::default(), project.clone(), window, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();

    assert_state_with_diff(&editor, cx, &"ˇ".unindent());

    let text = String::from_utf8(fs.read_file_sync("/project/foo.txt").unwrap()).unwrap();
    assert_eq!(text, "foo\n");
}

#[gpui::test]
async fn test_scroll_to_beginning_with_deletion(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "bar": "BAR\n",
            "foo": "FOO\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("bar", "bar\n".into()), ("foo", "foo\n".into())],
    );
    cx.run_until_parked();

    let editor = cx.update_window_entity(&diff, |diff, window, cx| {
        diff.diff.update(cx, |diff, cx| {
            diff.move_to_path(
                PathKey::with_sort_prefix(2, rel_path("foo").into_arc()),
                window,
                cx,
            )
        });
        diff.editor(cx).read(cx).rhs_editor().clone()
    });
    assert_state_with_diff(
        &editor,
        cx,
        &"
                - bar
                + BAR

                - ˇfoo
                + FOO
            "
        .unindent(),
    );

    let editor = cx.update_window_entity(&diff, |diff, window, cx| {
        diff.diff.update(cx, |diff, cx| {
            diff.move_to_path(
                PathKey::with_sort_prefix(2, rel_path("bar").into_arc()),
                window,
                cx,
            )
        });
        diff.editor(cx).read(cx).rhs_editor().clone()
    });
    assert_state_with_diff(
        &editor,
        cx,
        &"
                - ˇbar
                + BAR

                - foo
                + FOO
            "
        .unindent(),
    );
}

#[gpui::test]
async fn test_hunks_after_restore_then_modify(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "foo": "modified\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    fs.set_head_for_repo(
        path!("/project/.git").as_ref(),
        &[("foo", "original\n".into())],
        "deadbeef",
    );

    let buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/project/foo"), cx)
        })
        .await
        .unwrap();
    let buffer_editor = cx.new_window_entity(|window, cx| {
        Editor::for_buffer(buffer, Some(project.clone()), window, cx)
    });
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    let diff_editor = diff.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());

    assert_state_with_diff(
        &diff_editor,
        cx,
        &"
                - ˇoriginal
                + modified
            "
        .unindent(),
    );

    let prev_buffer_hunks = cx.update_window_entity(&buffer_editor, |buffer_editor, window, cx| {
        let snapshot = buffer_editor.snapshot(window, cx);
        let snapshot = &snapshot.buffer_snapshot();
        let prev_buffer_hunks = buffer_editor
            .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], snapshot)
            .collect::<Vec<_>>();
        buffer_editor.git_restore(&Default::default(), window, cx);
        prev_buffer_hunks
    });
    assert_eq!(prev_buffer_hunks.len(), 1);
    cx.run_until_parked();

    let new_buffer_hunks = cx.update_window_entity(&buffer_editor, |buffer_editor, window, cx| {
        let snapshot = buffer_editor.snapshot(window, cx);
        let snapshot = &snapshot.buffer_snapshot();
        buffer_editor
            .diff_hunks_in_ranges(&[editor::Anchor::Min..editor::Anchor::Max], snapshot)
            .collect::<Vec<_>>()
    });
    assert_eq!(new_buffer_hunks.as_slice(), &[]);

    cx.update_window_entity(&buffer_editor, |buffer_editor, window, cx| {
        buffer_editor.set_text("different\n", window, cx);
        buffer_editor.save(
            SaveOptions {
                format: false,
                force_format: false,
                autosave: false,
            },
            project.clone(),
            window,
            cx,
        )
    })
    .await
    .unwrap();

    cx.run_until_parked();

    cx.update_window_entity(&buffer_editor, |buffer_editor, window, cx| {
        buffer_editor.expand_all_diff_hunks(&Default::default(), window, cx);
    });

    assert_state_with_diff(
        &buffer_editor,
        cx,
        &"
                - original
                + different
                  ˇ"
        .unindent(),
    );

    assert_state_with_diff(
        &diff_editor,
        cx,
        &"
                - ˇoriginal
                + different
            "
        .unindent(),
    );
}

#[gpui::test]
async fn test_new_hunk_in_modified_file(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "foo.txt": "
                    one
                    two
                    three
                    four
                    five
                    six
                    seven
                    eight
                    nine
                    ten
                    ELEVEN
                    twelve
                ".unindent()
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    fs.set_head_and_index_for_repo(
        Path::new(path!("/project/.git")),
        &[(
            "foo.txt",
            "
                    one
                    two
                    three
                    four
                    five
                    six
                    seven
                    eight
                    nine
                    ten
                    eleven
                    twelve
                "
            .unindent(),
        )],
    );
    cx.run_until_parked();

    let editor = diff.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());

    assert_state_with_diff(
        &editor,
        cx,
        &"
                  ˇnine
                  ten
                - eleven
                + ELEVEN
                  twelve
            "
        .unindent(),
    );

    // The project diff updates its excerpts when a new hunk appears in a buffer that already has a diff.
    let buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/project/foo.txt"), cx)
        })
        .await
        .unwrap();
    buffer.update(cx, |buffer, cx| {
        buffer.edit_via_marked_text(
            &"
                    one
                    «TWO»
                    three
                    four
                    five
                    six
                    seven
                    eight
                    nine
                    ten
                    ELEVEN
                    twelve
                "
            .unindent(),
            None,
            cx,
        );
    });
    project
        .update(cx, |project, cx| project.save_buffer(buffer.clone(), cx))
        .await
        .unwrap();
    cx.run_until_parked();

    assert_state_with_diff(
        &editor,
        cx,
        &"
                  one
                - two
                + TWO
                  three
                  four
                  five
                  ˇnine
                  ten
                - eleven
                + ELEVEN
                  twelve
            "
        .unindent(),
    );
}

#[gpui::test]
async fn test_sort_by_name_tie_breaks_on_path(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                let git_panel = settings.git_panel.get_or_insert_default();
                git_panel.sort_by = Some(GitPanelSortBy::Name);
                git_panel.group_by = Some(GitPanelGroupBy::None);
            });
        });
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "lib": { "foo.rs": "LIB FOO\n" },
            "src": { "foo.rs": "SRC FOO\n" },
            "m.rs": "M\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("lib/foo.rs", "lib foo\n".into()),
            ("src/foo.rs", "src foo\n".into()),
            ("m.rs", "m\n".into()),
        ],
    );
    cx.run_until_parked();

    // Sorted by file name, the two `foo.rs` files come before `m.rs`, and the
    // tie between them is broken by the full path (`lib/` before `src/`).
    // A plain path sort would instead order them `lib/foo.rs`, `m.rs`,
    // `src/foo.rs`.
    let paths = diff.read_with(cx, |diff, cx| diff.excerpt_file_paths(cx));
    assert_eq!(paths, vec!["lib/foo.rs", "src/foo.rs", "m.rs"]);
}

#[gpui::test]
async fn test_tree_view_orders_directories_before_files(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                let git_panel = settings.git_panel.get_or_insert_default();
                git_panel.tree_view = Some(true);
                git_panel.group_by = Some(GitPanelGroupBy::None);
            });
        });
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "src": {
                "a.rs": "A\n",
                "m.rs": "M\n",
                "sub": { "b.rs": "B\n" },
            },
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("src/a.rs", "a\n".into()),
            ("src/m.rs", "m\n".into()),
            ("src/sub/b.rs", "b\n".into()),
        ],
    );
    cx.run_until_parked();

    // In tree view the `src/sub/` directory sorts before the files directly
    // in `src/`. A plain path sort would interleave them as `src/a.rs`,
    // `src/m.rs`, `src/sub/b.rs`.
    let paths = diff.read_with(cx, |diff, cx| diff.excerpt_file_paths(cx));
    assert_eq!(paths, vec!["src/sub/b.rs", "src/a.rs", "src/m.rs"]);
}

#[gpui::test]
async fn test_excerpts_splitting_after_restoring_the_middle_excerpt(cx: &mut TestAppContext) {
    init_test(cx);

    let git_contents = indoc! {r#"
            #[rustfmt::skip]
            fn main() {
                let x = 0.0; // this line will be removed
                // 1
                // 2
                // 3
                let y = 0.0; // this line will be removed
                // 1
                // 2
                // 3
                let arr = [
                    0.0, // this line will be removed
                    0.0, // this line will be removed
                    0.0, // this line will be removed
                    0.0, // this line will be removed
                ];
            }
        "#};
    let buffer_contents = indoc! {"
            #[rustfmt::skip]
            fn main() {
                // 1
                // 2
                // 3
                // 1
                // 2
                // 3
                let arr = [
                ];
            }
        "};

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/a"),
        json!({
            ".git": {},
            "main.rs": buffer_contents,
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        Path::new(path!("/a/.git")),
        &[("main.rs", git_contents.to_owned())],
    );

    let project = Project::test(fs, [Path::new(path!("/a"))], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    cx.run_until_parked();

    let diff =
        cx.new_window_entity(|window, cx| ProjectDiff::new(project.clone(), workspace, window, cx));
    cx.run_until_parked();
    let editor = diff.read_with(cx, |diff, cx| diff.editor(cx).read(cx).rhs_editor().clone());

    let mut cx = EditorTestContext::for_editor_in(editor, cx).await;

    cx.assert_excerpts_with_selections(&format!("[EXCERPT]\nˇ{git_contents}"));

    cx.dispatch_action(editor::actions::GoToHunk);
    cx.dispatch_action(editor::actions::GoToHunk);
    cx.dispatch_action(git::Restore);
    cx.dispatch_action(editor::actions::MoveToBeginning);

    cx.assert_excerpts_with_selections(&format!("[EXCERPT]\nˇ{git_contents}"));
}
