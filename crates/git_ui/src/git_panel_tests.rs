use editor::SplittableEditor;
use git::{
    repository::repo_path,
    status::{StatusCode, TrackedStatus, UnmergedStatus, UnmergedStatusCode},
};
use gpui::{Modifiers, TestAppContext, UpdateGlobal, VisualTestContext, px};
use project::FakeFs;
use search::{BufferSearchBar, buffer_search::Deploy};
use serde_json::json;
use settings::SettingsStore;
use std::any::TypeId;
use theme::LoadThemes;
use util::path;
use util::rel_path::rel_path;

use workspace::{
    ActivatePaneLeft, ActivatePaneRight, ItemHandle as _, MultiWorkspace, ToolbarItemEvent,
    ToolbarItemLocation, item::test::TestItem,
};

use super::*;

fn init_test(cx: &mut gpui::TestAppContext) {
    zlog::init_test();

    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        theme_settings::init(LoadThemes::JustBase, cx);
        editor::init(cx);
        crate::init(cx);
    });
}

#[test]
fn test_tree_view_directory_expansion_is_scoped_to_section() {
    let entry = |path, status| GitStatusEntry {
        repo_path: repo_path(path),
        status,
        staging: StageStatus::Unstaged,
        diff_stat: None,
    };
    let mut state = TreeViewState::default();
    let mut seen_directories = HashSet::default();

    state.build_tree_entries(
        Section::Tracked,
        vec![entry("src/tracked.rs", StatusCode::Modified.worktree())],
        &mut seen_directories,
    );
    state.build_tree_entries(
        Section::New,
        vec![entry("src/new.rs", FileStatus::Untracked)],
        &mut seen_directories,
    );

    let tracked_key = TreeKey {
        section: Section::Tracked,
        path: repo_path("src"),
    };
    let new_key = TreeKey {
        section: Section::New,
        path: repo_path("src"),
    };
    state.expanded_dirs.insert(tracked_key.clone(), false);

    let tracked_entries = state.build_tree_entries(
        Section::Tracked,
        vec![entry("src/tracked.rs", StatusCode::Modified.worktree())],
        &mut seen_directories,
    );
    let new_entries = state.build_tree_entries(
        Section::New,
        vec![entry("src/new.rs", FileStatus::Untracked)],
        &mut seen_directories,
    );

    assert_eq!(state.expanded_dirs.get(&tracked_key), Some(&false));
    assert_eq!(state.expanded_dirs.get(&new_key), Some(&true));
    assert!(matches!(
        tracked_entries.first(),
        Some((GitListEntry::Directory(entry), _)) if !entry.expanded
    ));
    assert!(matches!(
        new_entries.first(),
        Some((GitListEntry::Directory(entry), _)) if entry.expanded
    ));
}

fn register_git_commit_language(project: &Entity<Project>, cx: &mut VisualTestContext) {
    project.read_with(cx, |project, _| {
        project.languages().add(Arc::new(language::Language::new(
            language::LanguageConfig {
                name: "Git Commit".into(),
                ..Default::default()
            },
            None,
        )));
    });
}

fn entry_index_for_repo_path(panel: &GitPanel, repo_path: &RepoPath) -> Option<usize> {
    panel.entries.iter().position(|entry| {
        entry
            .status_entry()
            .is_some_and(|entry| &entry.repo_path == repo_path)
    })
}

fn mark_file(panel: &mut GitPanel, path: &str) {
    let index = entry_index_for_repo_path(panel, &repo_path(path))
        .unwrap_or_else(|| panic!("{path} should have a row"));
    mark_file_row(panel, index);
}

fn mark_file_in_section(panel: &mut GitPanel, path: &str, section: Section) {
    let index = panel
        .entry_by_path_in_section(&repo_path(path), section)
        .unwrap_or_else(|| panic!("{path} should have a row in {section:?}"));
    mark_file_row(panel, index);
}

fn mark_file_row(panel: &mut GitPanel, index: usize) {
    let key = panel.file_row_key(index).expect("row should be a file row");
    panel.marked_entries.insert(key);
}

fn marked_paths(panel: &GitPanel) -> HashSet<RepoPath> {
    panel
        .marked_entries
        .iter()
        .map(|key| key.path.clone())
        .collect()
}

async fn await_git_panel_entries(panel: &Entity<GitPanel>, cx: &mut VisualTestContext) {
    let handle = cx.update_window_entity(panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;
}

fn assert_editor_opened_with_path(
    workspace: &Entity<Workspace>,
    expected_path: &Path,
    cx: &mut VisualTestContext,
) {
    workspace.update_in(cx, |workspace, _window, cx| {
        let editor = workspace
            .item_of_type::<editor::Editor>(cx)
            .expect("Editor should exist after View File");
        let file_path = editor
            .read(cx)
            .active_buffer(cx)
            .expect("Buffer should have an active buffer")
            .read(cx)
            .file()
            .cloned()
            .expect("Buffer should have a file");
        assert_eq!(file_path.path().as_ref().as_std_path(), expected_path);
    });
}

async fn setup_git_panel_with_changes(
    cx: &mut TestAppContext,
    tree: serde_json::Value,
    status_entries: &[(&str, git::status::StatusCode)],
) -> (
    Arc<FakeFs>,
    Entity<Project>,
    Entity<Workspace>,
    Entity<GitPanel>,
    VisualTestContext,
) {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/project"), tree).await;

    if !status_entries.is_empty() {
        fs.set_status_for_repo(
            path!("/project/.git").as_ref(),
            &status_entries
                .iter()
                .map(|(path, status)| (*path, status.worktree()))
                .collect::<Vec<_>>(),
        );
    }

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    (fs, project, workspace, panel, cx)
}

#[gpui::test]
async fn test_cancelling_picker_prompt_resolves_to_none(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/project"), json!({})).await;
    let project = Project::test(fs, [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    let selection = workspace.update_in(cx, |workspace, window, cx| {
        picker_prompt::prompt(
            "Pick which remote to pull from",
            vec!["origin".into(), "upstream".into()],
            workspace.weak_handle(),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    let prompt = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<picker_prompt::PickerPrompt>(cx)
        })
        .expect("prompt should be open");
    prompt.update_in(cx, |prompt, window, cx| {
        prompt.picker.update(cx, |picker, cx| {
            picker.cancel(&Default::default(), window, cx)
        })
    });

    assert_eq!(selection.await, None);
}

#[gpui::test]
async fn test_skip_hooks_toggle(cx: &mut TestAppContext) {
    init_test(cx);
    let (_, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "file": "modified\n",
        }),
        &[("file", StatusCode::Modified)],
    )
    .await;

    panel.update_in(&mut cx, |panel, window, cx| {
        assert!(!panel.skip_hooks_enabled());
        panel.toggle_skip_hooks(&SkipHooks, window, cx);
        assert!(panel.skip_hooks_enabled());
        assert!(panel.commit_options().no_verify);

        panel.toggle_skip_hooks(&SkipHooks, window, cx);
        assert!(!panel.skip_hooks_enabled());
        assert!(!panel.commit_options().no_verify);
    });
}

#[gpui::test]
async fn test_skip_hooks_clears_after_successful_commit(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "file": "modified\n",
        }),
        &[("file", StatusCode::Modified)],
    )
    .await;

    panel.update_in(&mut cx, |panel, window, cx| {
        panel
            .commit_message_buffer(cx)
            .update(cx, |buffer, cx| buffer.set_text("Test commit", cx));
        panel.toggle_skip_hooks(&SkipHooks, window, cx);
        assert!(panel.commit_options().no_verify);

        let focus_handle = panel.commit_editor.focus_handle(cx);
        focus_handle.focus(window, cx);
        assert!(panel.commit(&focus_handle, window, cx));
    });
    cx.run_until_parked();

    panel.read_with(&cx, |panel, _| {
        assert!(!panel.skip_hooks_enabled());
    });
    let commit_count = fs
        .with_git_state(path!("/project/.git").as_ref(), false, |state| {
            state.commit_history.len()
        })
        .expect("fake repository should exist");
    assert_eq!(commit_count, 1);
}

#[gpui::test]
async fn test_skip_hooks_remains_enabled_after_failed_commit(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "file": "modified\n",
        }),
        &[("file", StatusCode::Modified)],
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[("file", StatusCode::Modified.index())],
    );
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;
    fs.with_git_state(path!("/project/.git").as_ref(), false, |state| {
        state.index_contents = state.head_contents.clone();
    })
    .expect("fake repository should exist");

    panel.update_in(&mut cx, |panel, window, cx| {
        panel
            .commit_message_buffer(cx)
            .update(cx, |buffer, cx| buffer.set_text("Test commit", cx));
        panel.toggle_skip_hooks(&SkipHooks, window, cx);
        assert!(panel.commit_options().no_verify);

        let focus_handle = panel.commit_editor.focus_handle(cx);
        focus_handle.focus(window, cx);
        assert!(panel.commit(&focus_handle, window, cx));
    });
    cx.run_until_parked();

    panel.read_with(&cx, |panel, _| {
        assert!(panel.skip_hooks_enabled());
    });
    let commit_count = fs
        .with_git_state(path!("/project/.git").as_ref(), false, |state| {
            state.commit_history.len()
        })
        .expect("fake repository should exist");
    assert_eq!(commit_count, 0);
}

#[gpui::test]
async fn test_refresh_and_window_focus_reread_git_state(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/project"), json!({".git": {}, "a.txt": "a"}))
        .await;
    let dot_git = Path::new(path!("/project/.git"));
    fs.set_status_for_repo(dot_git, &[("a.txt", StatusCode::Modified.worktree())]);
    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.run_until_parked();
    let repository = project.read_with(&cx, |project, cx| {
        project
            .active_repository(cx)
            .expect("the project is a repository")
    });
    let changed_files = |cx: &mut VisualTestContext| {
        repository.read_with(cx, |repository, _| repository.cached_status().count())
    };
    assert_eq!(changed_files(&mut cx), 1);

    fs.pause_events();
    fs.set_status_for_repo(dot_git, &[]);
    cx.run_until_parked();
    assert_eq!(changed_files(&mut cx), 1);
    cx.dispatch_action(git::Refresh);
    cx.run_until_parked();
    assert_eq!(changed_files(&mut cx), 0);

    fs.set_status_for_repo(dot_git, &[("a.txt", StatusCode::Modified.worktree())]);
    cx.run_until_parked();
    assert_eq!(changed_files(&mut cx), 0);
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(
        changed_files(&mut cx),
        0,
        "a focus right after a full scan does not scan again"
    );

    cx.executor()
        .advance_clock(crate::WINDOW_ACTIVATION_RESCAN_COOLDOWN);
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(changed_files(&mut cx), 1);

    fs.set_status_for_repo(dot_git, &[]);
    cx.dispatch_action(git::Refresh);
    cx.run_until_parked();
    assert_eq!(
        changed_files(&mut cx),
        0,
        "an explicit refresh always scans again"
    );
}

#[gpui::test]
async fn test_load_file_at_commit_reads_one_text_file(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/project"), json!({".git": {}, "text.txt": "new\n"}))
        .await;
    let dot_git = Path::new(path!("/project/.git"));
    let sha = "0123456789012345678901234567890123456789";
    fs.set_head_and_index_for_repo(
        dot_git,
        &[
            ("text.txt", "committed\n".into()),
            ("binary.dat", "a\0b".into()),
        ],
    );
    fs.with_git_state(dot_git, false, |state| {
        state.refs.insert("HEAD".into(), sha.into());
    })
    .unwrap();
    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    cx.run_until_parked();
    let repository = project.read_with(cx, |project, cx| {
        project
            .active_repository(cx)
            .expect("the project is a repository")
    });
    let load = |path: &str, cx: &mut TestAppContext| {
        repository.update(cx, |repository, _| {
            repository.load_file_at_commit(sha.to_string(), repo_path(path))
        })
    };

    assert_eq!(
        load("text.txt", cx).await.unwrap().unwrap(),
        Some("committed\n".to_string())
    );
    assert_eq!(load("binary.dat", cx).await.unwrap().unwrap(), None);
    assert_eq!(load("missing.txt", cx).await.unwrap().unwrap(), None);
}

#[gpui::test]
async fn test_view_file_tracked(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "tracked": "tracked\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("tracked", "old tracked\n".into())],
    );

    let project = Project::test(fs, [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    let entry_index = panel
        .read_with(&cx, |panel, _| {
            entry_index_for_repo_path(panel, &repo_path("tracked"))
        })
        .expect("tracked file should exist in the changes list");

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry = Some(entry_index);
        panel.view_file(&ViewFile, window, cx);
    });
    cx.run_until_parked();

    assert_editor_opened_with_path(&workspace, Path::new("tracked"), &mut cx);
}

#[gpui::test]
async fn test_view_file_untracked(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "tracked": "tracked\n",
            "untracked": "\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("tracked", "old tracked\n".into())],
    );

    let project = Project::test(fs, [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().sort_by = Some(GitPanelSortBy::Path);
            })
        });
    });

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    let entry_index = panel
        .read_with(&cx, |panel, _| {
            entry_index_for_repo_path(panel, &repo_path("untracked"))
        })
        .expect("untracked file should exist in the changes list");

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry = Some(entry_index);
        panel.view_file(&ViewFile, window, cx);
    });
    cx.run_until_parked();

    assert_editor_opened_with_path(&workspace, Path::new("untracked"), &mut cx);
}

#[gpui::test]
async fn test_view_file_tree_view(cx: &mut TestAppContext) {
    init_test(cx);

    let (_, _project, workspace, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "src": {
                "a": {
                    "foo.rs": "fn foo() {}",
                },
            },
        }),
        &[("src/a/foo.rs", StatusCode::Modified)],
    )
    .await;

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });
    await_git_panel_entries(&panel, &mut cx).await;

    let entry_index = panel
        .read_with(&cx, |panel, _| {
            entry_index_for_repo_path(panel, &repo_path("src/a/foo.rs"))
        })
        .expect("foo.rs should exist in the tree view changes list");

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry = Some(entry_index);
        panel.view_file(&ViewFile, window, cx);
    });
    cx.run_until_parked();

    assert_editor_opened_with_path(&workspace, Path::new("src/a/foo.rs"), &mut cx);
}

#[gpui::test]
async fn test_copy_paths(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });

    let (_, _, workspace, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "src": {
                "main.rs": "fn main() {}",
            },
        }),
        &[("src/main.rs", StatusCode::Modified)],
    )
    .await;

    workspace.update_in(&mut cx, |workspace, window, cx| {
        workspace.add_panel(panel.clone(), window, cx);
        workspace.open_panel::<GitPanel>(window, cx);
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        let entry_index = entry_index_for_repo_path(panel, &repo_path("src/main.rs"))
            .expect("main.rs should exist in the changes list");
        panel.selected_entry = Some(entry_index);
        panel.focus_handle.focus(window, cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    cx.dispatch_action(CopyRelativePath);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(path!("src/main.rs").to_owned())
    );

    cx.dispatch_action(CopyPath);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(path!("/project/src/main.rs").to_owned())
    );

    panel.update(&mut cx, |panel, _| {
        let entry_index = panel
            .entries
            .iter()
            .position(|entry| {
                matches!(entry, GitListEntry::Directory(dir) if dir.key.path == repo_path("src"))
            })
            .expect("src directory should exist in the changes list");
        panel.selected_entry = Some(entry_index);
    });

    cx.dispatch_action(CopyRelativePath);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(path!("src").to_owned())
    );

    cx.dispatch_action(CopyPath);
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(path!("/project/src").to_owned())
    );
}

async fn history_panel_for_project(fs: Arc<FakeFs>, cx: &mut TestAppContext) -> Entity<GitPanel> {
    let project = Project::test(fs, [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);
    panel.update_in(cx, |panel, window, cx| {
        panel.activate_history_tab(&ActivateHistoryTab, window, cx);
    });
    cx.run_until_parked();
    panel
}

async fn wait_for_commit_history_to_settle(panel: &Entity<GitPanel>, cx: &mut TestAppContext) {
    cx.condition(panel, |panel, _| {
        !matches!(panel.commit_history, CommitHistory::Loading)
    })
    .await;
}

#[gpui::test]
async fn test_history_tab_stops_loading_for_unborn_branch(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    fs.set_branch_name(dot_git, Some("main"));
    fs.with_git_state(dot_git, false, |state| {
        state.refs.remove("HEAD");
    })
    .unwrap();

    let panel = history_panel_for_project(fs.clone(), cx).await;

    wait_for_commit_history_to_settle(&panel, cx).await;
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.commit_history, CommitHistory::Loaded(Rc::from([])));
    });
}

#[gpui::test]
async fn test_history_tab_loads_detached_head(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    let sha: Oid = "0123456789012345678901234567890123456789".parse().unwrap();
    fs.with_git_state(dot_git, false, |state| {
        state.current_branch_name = None;
        state.refs.insert("HEAD".into(), sha.to_string());
        state.graph_commits = vec![Arc::new(git::repository::InitialGraphCommitData {
            sha,
            parents: SmallVec::new(),
            ref_names: Vec::new(),
        })];
    })
    .unwrap();

    let panel = history_panel_for_project(fs.clone(), cx).await;

    wait_for_commit_history_to_settle(&panel, cx).await;
    panel.read_with(cx, |panel, _| {
        assert_eq!(
            panel.commit_history,
            CommitHistory::Loaded(Rc::from([CommitHistoryEntry {
                sha,
                tag_names: Vec::new(),
            }]))
        );
    });
}

#[gpui::test]
async fn test_history_starts_at_the_top_after_switching_tabs(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    let commits: Vec<Oid> = ["1111", "2222", "3333"]
        .into_iter()
        .map(|prefix| format!("{prefix:0<40}").parse().unwrap())
        .collect();
    fs.with_git_state(dot_git, false, |state| {
        state.current_branch_name = None;
        state.refs.insert("HEAD".into(), commits[0].to_string());
        state.graph_commits = commits
            .iter()
            .map(|sha| {
                Arc::new(git::repository::InitialGraphCommitData {
                    sha: *sha,
                    parents: SmallVec::new(),
                    ref_names: Vec::new(),
                })
            })
            .collect();
    })
    .unwrap();

    let panel = history_panel_for_project(fs.clone(), cx).await;
    wait_for_commit_history_to_settle(&panel, cx).await;

    panel.update(cx, |panel, cx| {
        assert_eq!(panel.history_rows.len(), 3);
        panel.commit_history_list.scroll_to(ListOffset::default());
        panel.set_commit_history(CommitHistory::Loading, cx);
        panel.load_commit_history(cx);
    });
    wait_for_commit_history_to_settle(&panel, cx).await;

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.history_rows.len(), 3);
        assert_eq!(panel.commit_history_list.logical_scroll_top().item_ix, 0);
    });
}

#[gpui::test]
async fn test_history_commits_expand_to_their_files(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    let newer: Oid = "1111111111111111111111111111111111111111".parse().unwrap();
    let older: Oid = "2222222222222222222222222222222222222222".parse().unwrap();
    fs.with_git_state(dot_git, false, |state| {
        state.current_branch_name = None;
        state.refs.insert("HEAD".into(), newer.to_string());
        state.graph_commits = [newer, older]
            .into_iter()
            .map(|sha| {
                Arc::new(git::repository::InitialGraphCommitData {
                    sha,
                    parents: SmallVec::new(),
                    ref_names: Vec::new(),
                })
            })
            .collect();
    })
    .unwrap();

    let panel = history_panel_for_project(fs.clone(), cx).await;
    wait_for_commit_history_to_settle(&panel, cx).await;

    let rows = |panel: &GitPanel| {
        assert_eq!(
            panel.commit_history_list.item_count(),
            panel.history_rows.len()
        );
        panel.history_rows.to_vec()
    };

    panel.update(cx, |panel, cx| {
        assert_eq!(rows(panel), [HistoryRow::Commit(0), HistoryRow::Commit(1)]);
        panel.toggle_history_commit(0, cx);
        assert!(panel.is_history_commit_expanded(0));
        assert_eq!(rows(panel), [HistoryRow::Commit(0), HistoryRow::Commit(1)]);
    });
    cx.run_until_parked();

    panel.update(cx, |panel, cx| {
        let files = ["src/main.rs", "README.md"]
            .into_iter()
            .map(|path| HistoryFile {
                path: repo_path(path),
                status: StatusCode::Modified,
            })
            .collect::<Vec<_>>();
        panel.focused_history_entry = Some(2);
        let anchor = panel.history_anchor();
        panel
            .expanded_history_commits
            .insert(newer, HistoryCommitFiles::Loaded(files.into()));
        panel.rebuild_history_rows(anchor, cx);
        assert_eq!(panel.focused_history_entry, Some(3));
        assert_eq!(
            rows(panel),
            [
                HistoryRow::Commit(0),
                HistoryRow::File { commit: 0, file: 0 },
                HistoryRow::File { commit: 0, file: 1 },
                HistoryRow::Commit(1)
            ]
        );

        panel.focused_history_entry = Some(2);
        panel.collapse_history_row(cx);
        assert_eq!(rows(panel), [HistoryRow::Commit(0), HistoryRow::Commit(1)]);
        assert_eq!(panel.focused_history_entry, Some(0));

        panel.toggle_history_commit(0, cx);
        assert_eq!(
            rows(panel),
            [
                HistoryRow::Commit(0),
                HistoryRow::File { commit: 0, file: 0 },
                HistoryRow::File { commit: 0, file: 1 },
                HistoryRow::Commit(1)
            ]
        );
    });
}

#[gpui::test]
async fn test_toggle_history_graph_saves_the_history_style_setting(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;
    let panel = history_panel_for_project(fs, cx).await;
    let window = cx.windows()[0];
    let toggle = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |panel, cx| {
                panel.toggle_history_graph(&ToggleHistoryGraph, window, cx)
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| GitPanelSettings::get_global(cx).history_style)
    };
    assert_eq!(toggle(cx), GitPanelHistoryStyle::Graph);
    assert_eq!(toggle(cx), GitPanelHistoryStyle::Detailed);
}

#[gpui::test]
async fn test_history_graph_follows_the_history_style_setting(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    let newer: Oid = "1111111111111111111111111111111111111111".parse().unwrap();
    let older: Oid = "2222222222222222222222222222222222222222".parse().unwrap();
    fs.with_git_state(dot_git, false, |state| {
        state.current_branch_name = None;
        state.refs.insert("HEAD".into(), newer.to_string());
        state.graph_commits = vec![
            Arc::new(git::repository::InitialGraphCommitData {
                sha: newer,
                parents: SmallVec::from_slice(&[older]),
                ref_names: Vec::new(),
            }),
            Arc::new(git::repository::InitialGraphCommitData {
                sha: older,
                parents: SmallVec::new(),
                ref_names: Vec::new(),
            }),
        ];
    })
    .unwrap();

    let panel = history_panel_for_project(fs.clone(), cx).await;
    wait_for_commit_history_to_settle(&panel, cx).await;
    panel.read_with(cx, |panel, _| {
        assert!(panel.history_graph.entry(0).is_none());
    });

    let set_style = |style, cx: &mut TestAppContext| {
        cx.update(|cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.git_panel.get_or_insert_default().history_style = Some(style);
                })
            });
        });
        cx.run_until_parked();
    };

    set_style(GitPanelHistoryStyle::Graph, cx);
    panel.read_with(cx, |panel, _| {
        let lanes: Vec<_> = (0..2)
            .map(|row| panel.history_graph.entry(row).map(|entry| entry.lane))
            .collect();
        assert_eq!(lanes, [Some(0), Some(0)]);
    });

    set_style(GitPanelHistoryStyle::Detailed, cx);
    panel.read_with(cx, |panel, _| {
        assert!(panel.history_graph.entry(0).is_none());
    });
}

#[gpui::test]
async fn test_history_tab_surfaces_load_error(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": { ".git": {} } }))
        .await;

    let dot_git = Path::new(path!("/root/project/.git"));
    let sha: Oid = "0123456789012345678901234567890123456789".parse().unwrap();
    fs.with_git_state(dot_git, false, |state| {
        state.current_branch_name = None;
        state.refs.insert("HEAD".into(), sha.to_string());
        state.graph_commits = vec![Arc::new(git::repository::InitialGraphCommitData {
            sha,
            parents: SmallVec::new(),
            ref_names: Vec::new(),
        })];
    })
    .unwrap();
    fs.set_graph_error(dot_git, Some("simulated git log failure".into()));

    let panel = history_panel_for_project(fs.clone(), cx).await;

    wait_for_commit_history_to_settle(&panel, cx).await;
    panel.read_with(cx, |panel, _| {
        assert!(matches!(panel.commit_history, CommitHistory::Error(_)));
    });
}

#[gpui::test]
async fn test_history_tab_without_repository(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree("/root", json!({ "project": {} })).await;

    let panel = history_panel_for_project(fs.clone(), cx).await;

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.commit_history, CommitHistory::Loading);
    });
}

#[gpui::test]
async fn test_git_init_ignores_single_file_worktrees(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/demo"), json!({ "plain.txt": "hello" }))
        .await;

    let project = Project::test(fs.clone(), [Path::new(path!("/demo/plain.txt"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    cx.run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);
    panel.update_in(cx, |panel, window, cx| panel.git_init(window, cx));
    cx.run_until_parked();

    assert!(
        cx.has_pending_prompt(),
        "git init should ask for a directory instead of running in a single-file worktree"
    );
    assert!(
        !fs.is_dir(Path::new(path!("/demo/plain.txt/.git"))).await,
        "git init should not run inside a single-file worktree"
    );
}

#[test]
fn test_commit_history_from_response() {
    let sha: Oid = "0123456789012345678901234567890123456789".parse().unwrap();
    let error = SharedString::from("git log failed");
    let entries: Rc<[CommitHistoryEntry]> = Rc::from([CommitHistoryEntry {
        sha,
        tag_names: Vec::new(),
    }]);
    let no_entries: Rc<[CommitHistoryEntry]> = Rc::from([]);

    // Commits win even while the fetch task still reports `is_loading`.
    assert_eq!(
        commit_history_from_response(entries.clone(), true, None),
        CommitHistory::Loaded(entries.clone())
    );
    assert_eq!(
        commit_history_from_response(entries.clone(), false, None),
        CommitHistory::Loaded(entries.clone())
    );
    // Commits also take precedence over a concurrently reported error.
    assert_eq!(
        commit_history_from_response(entries.clone(), true, Some(error.clone())),
        CommitHistory::Loaded(entries)
    );

    // With no commits a terminal error beats the loading state.
    assert_eq!(
        commit_history_from_response(no_entries.clone(), true, Some(error.clone())),
        CommitHistory::Error(error.clone())
    );
    assert_eq!(
        commit_history_from_response(no_entries.clone(), false, Some(error.clone())),
        CommitHistory::Error(error)
    );

    // When no commits and no error, loading vs. finished-empty hinges on `is_loading`.
    assert_eq!(
        commit_history_from_response(no_entries.clone(), true, None),
        CommitHistory::Loading
    );
    assert_eq!(
        commit_history_from_response(no_entries.clone(), false, None),
        CommitHistory::Loaded(no_entries)
    );
}

#[gpui::test]
async fn test_entry_worktree_paths(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "zed": {
                ".git": {},
                "crates": {
                    "gpui": {
                        "gpui.rs": "fn main() {}"
                    },
                    "util": {
                        "util.rs": "fn do_it() {}"
                    }
                }
            },
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/zed/.git")),
        &[
            ("crates/gpui/gpui.rs", StatusCode::Modified.worktree()),
            ("crates/util/util.rs", StatusCode::Modified.worktree()),
        ],
    );
    let project = Project::test(fs.clone(), [path!("/root/zed/crates/gpui").as_ref()], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    pretty_assertions::assert_eq!(
        entries,
        [
            GitListEntry::Header(GitHeaderEntry {
                header: Section::Tracked
            }),
            GitListEntry::Status(GitStatusEntry {
                repo_path: repo_path("crates/gpui/gpui.rs"),
                status: StatusCode::Modified.worktree(),
                staging: StageStatus::Unstaged,
                diff_stat: Some(DiffStat {
                    added: 1,
                    deleted: 1,
                }),
            }),
            GitListEntry::Status(GitStatusEntry {
                repo_path: repo_path("crates/util/util.rs"),
                status: StatusCode::Modified.worktree(),
                staging: StageStatus::Unstaged,
                diff_stat: Some(DiffStat {
                    added: 1,
                    deleted: 1,
                }),
            },),
        ],
    );

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;
    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    pretty_assertions::assert_eq!(
        entries,
        [
            GitListEntry::Header(GitHeaderEntry {
                header: Section::Tracked
            }),
            GitListEntry::Status(GitStatusEntry {
                repo_path: repo_path("crates/gpui/gpui.rs"),
                status: StatusCode::Modified.worktree(),
                staging: StageStatus::Unstaged,
                diff_stat: Some(DiffStat {
                    added: 1,
                    deleted: 1,
                }),
            }),
            GitListEntry::Status(GitStatusEntry {
                repo_path: repo_path("crates/util/util.rs"),
                status: StatusCode::Modified.worktree(),
                staging: StageStatus::Unstaged,
                diff_stat: Some(DiffStat {
                    added: 1,
                    deleted: 1,
                }),
            },),
        ],
    );
}

#[gpui::test]
async fn test_discard_prompt_escapes_markdown_in_file_name(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "__somefile__": "modified\n",
            },
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[("__somefile__", StatusCode::Modified.worktree())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(1);
        panel.revert_selected(&git::RestoreFile::default(), window, cx);
    });

    let (message, _detail) = cx
        .pending_prompt()
        .expect("discard should show a confirmation prompt");

    assert_eq!(
        message,
        "Are you sure you want to discard changes to `__somefile__`?"
    );
}

#[gpui::test]
async fn test_group_by_staging_section_membership_and_order(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "conflict.rs": "conflicted content",
            "new.rs": "new content",
            "partial.rs": "partial content",
            "partial_new.rs": "partial new content",
            "staged.rs": "staged content",
            "unstaged.rs": "unstaged content",
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            (
                "conflict.rs",
                UnmergedStatus {
                    first_head: UnmergedStatusCode::Updated,
                    second_head: UnmergedStatusCode::Updated,
                }
                .into(),
            ),
            ("new.rs", FileStatus::Untracked),
            (
                "partial.rs",
                TrackedStatus {
                    index_status: StatusCode::Modified,
                    worktree_status: StatusCode::Modified,
                }
                .into(),
            ),
            (
                "partial_new.rs",
                TrackedStatus {
                    index_status: StatusCode::Added,
                    worktree_status: StatusCode::Modified,
                }
                .into(),
            ),
            ("staged.rs", FileStatus::index(StatusCode::Modified)),
            ("unstaged.rs", StatusCode::Modified.worktree()),
        ],
    );
    fs.with_git_state(path!("/project/.git").as_ref(), true, |state| {
        state.head_contents.insert(
            repo_path("partial.rs"),
            "head one\nhead two\nhead three\nhead four".into(),
        );
        state
            .index_contents
            .insert(repo_path("partial.rs"), "index one\nindex two".into());
    })
    .expect("fake repository should exist");

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    let entries = panel.read_with(&mut cx, |panel, _| {
        assert_eq!(panel.entry_count, 6);
        assert_eq!(
            panel
                .change_entries_by_path()
                .filter(|entry| entry.status.is_created())
                .map(|entry| &*entry.repo_path)
                .sorted()
                .collect::<Vec<_>>(),
            [rel_path("new.rs"), rel_path("partial_new.rs")]
        );

        let partial_path = repo_path("partial.rs");
        let projections = panel
            .projected_entries_by_path
            .get(&partial_path)
            .expect("partially staged entry should have projections");
        assert_eq!(
            projections.as_slice(),
            &[
                ProjectedChangeEntry {
                    section: Section::Staged,
                    index: 3,
                },
                ProjectedChangeEntry {
                    section: Section::Unstaged,
                    index: 8,
                },
            ]
        );
        assert_eq!(
            panel.stage_intent_for_entry_index(projections[0].index),
            StageIntent::Unstage
        );
        assert_eq!(
            panel.stage_intent_for_entry_index(projections[1].index),
            StageIntent::Stage
        );
        assert_eq!(
            panel.entries[projections[0].index]
                .status_entry()
                .and_then(|entry| entry.diff_stat),
            Some(DiffStat {
                added: 2,
                deleted: 4,
            })
        );
        assert_eq!(
            panel.entries[projections[1].index]
                .status_entry()
                .and_then(|entry| entry.diff_stat),
            Some(DiffStat {
                added: 1,
                deleted: 2,
            })
        );
        assert_eq!(panel.section_file_counts.get(&Section::Conflict), Some(&1));
        assert_eq!(panel.section_file_counts.get(&Section::Staged), Some(&3));
        assert_eq!(panel.section_file_counts.get(&Section::Unstaged), Some(&4));
        panel.entries.clone()
    });

    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Conflict }),
            Status(GitStatusEntry { status: FileStatus::Unmerged(..), staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::Staged }),
            Status(GitStatusEntry { staging: StageStatus::PartiallyStaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::PartiallyStaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::Unstaged }),
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::PartiallyStaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::PartiallyStaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );
    assert_entry_paths(
        &entries,
        &[
            None,
            Some("conflict.rs"),
            None,
            Some("partial.rs"),
            Some("partial_new.rs"),
            Some("staged.rs"),
            None,
            Some("new.rs"),
            Some("partial.rs"),
            Some("partial_new.rs"),
            Some("unstaged.rs"),
        ],
    );

    let worktree_id = cx.read(|cx| project.read(cx).worktrees(cx).next().unwrap().read(cx).id());
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.select_entry_by_path(
            ProjectPath {
                worktree_id,
                path: rel_path("partial.rs").into_arc(),
            },
            window,
            cx,
        );
    });
    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            panel.selected_entry,
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Staged)
        );
    });

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry =
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Unstaged);
        panel.select_entry_by_path(
            ProjectPath {
                worktree_id,
                path: rel_path("partial.rs").into_arc(),
            },
            window,
            cx,
        );
    });
    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            panel.selected_entry,
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Unstaged)
        );
    });

    panel.update_in(&mut cx, |panel, _window, _cx| {
        panel.selected_entry =
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Staged);
    });

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            (
                "conflict.rs",
                UnmergedStatus {
                    first_head: UnmergedStatusCode::Updated,
                    second_head: UnmergedStatusCode::Updated,
                }
                .into(),
            ),
            ("new.rs", FileStatus::Untracked),
            ("partial.rs", StatusCode::Modified.worktree()),
            (
                "partial_new.rs",
                TrackedStatus {
                    index_status: StatusCode::Added,
                    worktree_status: StatusCode::Modified,
                }
                .into(),
            ),
            ("staged.rs", FileStatus::index(StatusCode::Modified)),
            ("unstaged.rs", StatusCode::Modified.worktree()),
        ],
    );
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        let selected_entry = panel
            .get_selected_entry()
            .and_then(GitListEntry::status_entry)
            .expect("selected change should remain selected");
        assert_eq!(selected_entry.repo_path, repo_path("partial.rs"));
        assert_eq!(
            panel.selected_entry,
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Unstaged)
        );
    });
}

#[gpui::test]
async fn test_staging_conflict_mark_resolved_transition(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "conflict.rs": "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n",
        }),
    )
    .await;

    let unresolved_status = FileStatus::Unmerged(UnmergedStatus {
        first_head: UnmergedStatusCode::Updated,
        second_head: UnmergedStatusCode::Updated,
    });
    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[("conflict.rs", unresolved_status)],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    let conflict_entry = panel.read_with(&cx, |panel, _| {
        pretty_assertions::assert_matches!(
            panel.entries.as_slice(),
            &[
                Header(GitHeaderEntry {
                    header: Section::Conflict
                }),
                Status(GitStatusEntry {
                    status: FileStatus::Unmerged(..),
                    ..
                }),
                Header(GitHeaderEntry {
                    header: Section::Staged
                }),
                EmptySection(Section::Staged),
                Header(GitHeaderEntry {
                    header: Section::Unstaged
                }),
                EmptySection(Section::Unstaged),
            ],
        );
        panel
            .entries
            .get(1)
            .and_then(GitListEntry::status_entry)
            .cloned()
            .expect("conflict entry should exist")
    });

    panel.update_in(&mut cx, |panel, _window, cx| {
        panel.change_file_stage(true, vec![conflict_entry.clone()], cx);
    });
    cx.run_until_parked();

    panel.read_with(&cx, |panel, _| {
        assert!(matches!(
            panel.entries.as_slice(),
            [
                Header(GitHeaderEntry {
                    header: Section::Conflict
                }),
                Status(GitStatusEntry {
                    status: FileStatus::Unmerged(..),
                    ..
                }),
                Header(GitHeaderEntry {
                    header: Section::Staged
                }),
                EmptySection(Section::Staged),
                Header(GitHeaderEntry {
                    header: Section::Unstaged
                }),
                EmptySection(Section::Unstaged),
            ]
        ));
    });

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[("conflict.rs", FileStatus::index(StatusCode::Modified))],
    );
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        pretty_assertions::assert_matches!(
            panel.entries.as_slice(),
            &[
                Header(GitHeaderEntry {
                    header: Section::Staged
                }),
                Status(GitStatusEntry {
                    staging: StageStatus::Staged,
                    ..
                }),
                Header(GitHeaderEntry {
                    header: Section::Unstaged
                }),
                EmptySection(Section::Unstaged),
            ],
        );
        assert_eq!(panel.entry_count, 1);
    });
}

#[gpui::test]
async fn test_resolved_conflict_is_locked_against_unstaging(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "conflict.rs": "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n",
            "staged.rs": "staged content",
            "unstaged.rs": "unstaged content",
        }),
    )
    .await;

    let unresolved_status = FileStatus::Unmerged(UnmergedStatus {
        first_head: UnmergedStatusCode::Updated,
        second_head: UnmergedStatusCode::Updated,
    });
    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("conflict.rs", unresolved_status),
            ("staged.rs", FileStatus::index(StatusCode::Modified)),
            ("unstaged.rs", StatusCode::Modified.worktree()),
        ],
    );
    // With MERGE_HEAD present (an in-progress merge), a resolved conflict
    // keeps rendering under the Conflict section instead of moving to Staged.
    fs.with_git_state(path!("/project/.git").as_ref(), true, |state| {
        state.refs.insert("MERGE_HEAD".into(), "merge-sha".into());
    })
    .unwrap();

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    fn stage_status_of(
        panel: &Entity<GitPanel>,
        cx: &VisualTestContext,
        path: &str,
    ) -> StageStatus {
        panel.read_with(cx, |panel, cx| {
            let repo = panel
                .active_repository
                .as_ref()
                .expect("active repository should exist")
                .read(cx);
            let entry = panel
                .change_entries_by_path()
                .find(|entry| entry.repo_path == repo_path(path))
                .expect("entry should exist")
                .clone();
            GitPanel::stage_status_for_entry(&entry, repo)
        })
    }

    let conflict_entry = panel.read_with(&cx, |panel, _| {
        pretty_assertions::assert_matches!(
            panel.entries.as_slice(),
            &[
                Header(GitHeaderEntry {
                    header: Section::Conflict
                }),
                Status(GitStatusEntry {
                    status: FileStatus::Unmerged(..),
                    ..
                }),
                Header(GitHeaderEntry {
                    header: Section::Staged
                }),
                Status(GitStatusEntry {
                    staging: StageStatus::Staged,
                    ..
                }),
                Header(GitHeaderEntry {
                    header: Section::Unstaged
                }),
                Status(GitStatusEntry {
                    staging: StageStatus::Unstaged,
                    ..
                }),
            ],
        );
        panel
            .entries
            .get(1)
            .and_then(GitListEntry::status_entry)
            .cloned()
            .expect("conflict entry should exist")
    });

    // Resolve the conflict: simulate what `git add` does to the status.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(
            &GitListEntry::Status(conflict_entry.clone()),
            StageIntent::Toggle,
            window,
            cx,
        );
    });
    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("conflict.rs", FileStatus::index(StatusCode::Modified)),
            ("staged.rs", FileStatus::index(StatusCode::Modified)),
            ("unstaged.rs", StatusCode::Modified.worktree()),
        ],
    );
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    // The resolved conflict stays in the Conflict section, staged.
    panel.read_with(&cx, |panel, cx| {
        assert_eq!(
            panel.section_for_entry_index(
                panel
                    .entry_by_path(&repo_path("conflict.rs"))
                    .expect("conflict entry should exist")
            ),
            Some(Section::Conflict)
        );
        assert!(
            panel.is_resolved_conflict(panel.entry_by_path(&repo_path("conflict.rs")).unwrap(), cx)
        );
    });
    assert_eq!(
        stage_status_of(&panel, &cx, "conflict.rs"),
        StageStatus::Staged
    );

    // The keyboard toggle must not unstage a resolved conflict.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry = panel.entry_by_path(&repo_path("conflict.rs"));
        panel.toggle_staged_for_selected(&ToggleStaged, window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        stage_status_of(&panel, &cx, "conflict.rs"),
        StageStatus::Staged
    );

    // "Unstage All" on the Staged header must skip resolved conflicts while
    // still unstaging regular staged files.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(
            &GitListEntry::Header(GitHeaderEntry {
                header: Section::Staged,
            }),
            StageIntent::Unstage,
            window,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        stage_status_of(&panel, &cx, "staged.rs"),
        StageStatus::Unstaged
    );
    assert_eq!(
        stage_status_of(&panel, &cx, "conflict.rs"),
        StageStatus::Staged
    );

    // A shift-click range sweep anchored at the conflict must skip it too.
    let staged_entry = panel.read_with(&cx, |panel, _| {
        panel
            .change_entries_by_path()
            .find(|entry| entry.repo_path == repo_path("staged.rs"))
            .cloned()
            .expect("staged entry should exist")
    });
    panel.update_in(&mut cx, |panel, _window, cx| {
        panel.change_file_stage(true, vec![staged_entry], cx);
    });
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, _window, cx| {
        panel.set_bulk_staging_anchor(repo_path("conflict.rs"), cx);
        let last_index = panel.entries.len() - 1;
        panel.stage_bulk(last_index, false, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        stage_status_of(&panel, &cx, "staged.rs"),
        StageStatus::Unstaged
    );
    assert_eq!(
        stage_status_of(&panel, &cx, "conflict.rs"),
        StageStatus::Staged
    );
}

#[gpui::test]
async fn test_group_by_staging_primary_action_stages_partially_staged_files(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "partial.rs": "partial content",
            "staged.rs": "staged content",
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            (
                "partial.rs",
                TrackedStatus {
                    index_status: StatusCode::Modified,
                    worktree_status: StatusCode::Modified,
                }
                .into(),
            ),
            ("staged.rs", FileStatus::index(StatusCode::Modified)),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    panel.read_with(&mut cx, |panel, _| {
        assert_eq!(panel.entry_count, 2);
        assert_eq!(panel.total_staged_count(), panel.entry_count);
        assert!(panel.has_unstaged_changes());
        assert!(panel.primary_changes_action_stages());
    });
}

#[gpui::test]
async fn test_group_by_staging_open_diff_uses_section_diff(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(search::buffer_search::init);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "partial.rs": "partial content",
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[(
            "partial.rs",
            TrackedStatus {
                index_status: StatusCode::Modified,
                worktree_status: StatusCode::Modified,
            }
            .into(),
        )],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    let project_path = project.read_with(&cx, |project, cx| {
        project
            .find_project_path(path!("/project/partial.rs"), cx)
            .expect("partial.rs should have a project path")
    });

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry =
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Staged);
        panel.open_diff(&menu::Confirm, window, cx);
    });
    cx.run_until_parked();

    workspace.read_with(&cx, |workspace, cx| {
        let staged_diff = workspace
            .active_item_as::<StagedDiff>(cx)
            .expect("StagedDiff should be active");
        assert_eq!(staged_diff.project_path(cx), Some(project_path.clone()));
        assert_eq!(workspace.items_of_type::<StagedDiff>(cx).count(), 1);
        assert_eq!(workspace.items_of_type::<UnstagedDiff>(cx).count(), 0);
        assert_eq!(workspace.items_of_type::<ProjectDiff>(cx).count(), 0);
    });

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.open_solo_diff(&menu::SecondaryConfirm, window, cx);
    });
    cx.run_until_parked();

    let search_bar = workspace.update_in(&mut cx, |workspace, window, cx| {
        let search_bar = cx.new(|cx| BufferSearchBar::new(None, window, cx));
        workspace.active_pane().update(cx, |pane, cx| {
            pane.toolbar().update(cx, |toolbar, cx| {
                toolbar.add_item(search_bar.clone(), window, cx)
            });
        });
        search_bar
    });

    let split_editor = workspace.read_with(&cx, |workspace, cx| {
        let solo_diff = workspace
            .active_item_as::<SoloDiffView>(cx)
            .expect("SoloDiffView should be active");
        assert_eq!(solo_diff.project_path(cx), Some(project_path.clone()));
        let searchable = solo_diff
            .read(cx)
            .as_searchable(&solo_diff, cx)
            .expect("SoloDiffView should expose its editor to buffer search");
        let split_editor = searchable
            .act_as_type(TypeId::of::<SplittableEditor>(), cx)
            .and_then(|entity| entity.downcast::<SplittableEditor>().ok())
            .expect("the split editor should be the searchable item");
        assert_eq!(workspace.items_of_type::<StagedDiff>(cx).count(), 1);
        assert_eq!(workspace.items_of_type::<SoloDiffView>(cx).count(), 1);
        split_editor
    });

    let mut search_bar_events = cx.events::<ToolbarItemEvent, BufferSearchBar>(&search_bar);
    cx.dispatch_action(Deploy::find());
    cx.run_until_parked();
    cx.read(|cx| assert!(!search_bar.read(cx).is_dismissed()));
    assert_eq!(
        search_bar_events
            .try_recv()
            .expect("search bar location event"),
        ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::Secondary)
    );

    search_bar
        .update_in(&mut cx, |search_bar, window, cx| {
            search_bar.search("partial", None, false, window, cx)
        })
        .await
        .expect("buffer search should complete");

    let focused_editor = cx.read(|cx| split_editor.read(cx).focused_editor().clone());
    focused_editor.update_in(&mut cx, |editor, _window, cx| {
        assert_eq!(editor.search_background_highlights(cx).len(), 1);
    });

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry =
            panel.entry_by_path_in_section(&repo_path("partial.rs"), Section::Unstaged);
        panel.open_diff(&menu::Confirm, window, cx);
    });
    cx.run_until_parked();

    workspace.read_with(&cx, |workspace, cx| {
        let unstaged_diff = workspace
            .active_item_as::<UnstagedDiff>(cx)
            .expect("UnstagedDiff should be active");
        assert_eq!(unstaged_diff.project_path(cx), Some(project_path));
        assert_eq!(workspace.items_of_type::<StagedDiff>(cx).count(), 1);
        assert_eq!(workspace.items_of_type::<UnstagedDiff>(cx).count(), 1);
        assert_eq!(workspace.items_of_type::<ProjectDiff>(cx).count(), 0);
    });
}

#[gpui::test]
async fn test_bulk_staging(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}",
                    "lib.rs": "pub fn hello() {}",
                    "utils.rs": "pub fn util() {}"
                },
                "tests": {
                    "test.rs": "fn test() {}"
                },
                "new_file.txt": "new content",
                "another_new.rs": "// new file",
                "conflict.txt": "conflicted content"
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[
            ("src/main.rs", StatusCode::Modified.worktree()),
            ("src/lib.rs", StatusCode::Modified.worktree()),
            ("tests/test.rs", StatusCode::Modified.worktree()),
            ("new_file.txt", FileStatus::Untracked),
            ("another_new.rs", FileStatus::Untracked),
            ("src/utils.rs", FileStatus::Untracked),
            (
                "conflict.txt",
                UnmergedStatus {
                    first_head: UnmergedStatusCode::Updated,
                    second_head: UnmergedStatusCode::Updated,
                }
                .into(),
            ),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.section_file_counts.get(&Section::Conflict), Some(&1));
        assert_eq!(panel.section_file_counts.get(&Section::Tracked), Some(&3));
        assert_eq!(panel.section_file_counts.get(&Section::New), Some(&3));
    });
    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Conflict }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );

    let second_status_entry = entries[3].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&second_status_entry, StageIntent::Toggle, window, cx);
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(7);
        panel.stage_range(&git::StageRange, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Conflict }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );

    let third_status_entry = entries[4].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&third_status_entry, StageIntent::Toggle, window, cx);
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(9);
        panel.stage_range(&git::StageRange, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Conflict }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
        ],
    );
}

#[gpui::test]
async fn test_bulk_staging_with_sort_by_paths(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}",
                    "lib.rs": "pub fn hello() {}",
                    "utils.rs": "pub fn util() {}"
                },
                "tests": {
                    "test.rs": "fn test() {}"
                },
                "new_file.txt": "new content",
                "another_new.rs": "// new file",
                "conflict.txt": "conflicted content"
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[
            ("src/main.rs", StatusCode::Modified.worktree()),
            ("src/lib.rs", StatusCode::Modified.worktree()),
            ("tests/test.rs", StatusCode::Modified.worktree()),
            ("new_file.txt", FileStatus::Untracked),
            ("another_new.rs", FileStatus::Untracked),
            ("src/utils.rs", FileStatus::Untracked),
            (
                "conflict.txt",
                UnmergedStatus {
                    first_head: UnmergedStatusCode::Updated,
                    second_head: UnmergedStatusCode::Updated,
                }
                .into(),
            ),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Conflict }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );

    assert_entry_paths(
        &entries,
        &[
            None,
            Some("conflict.txt"),
            None,
            Some("src/lib.rs"),
            Some("src/main.rs"),
            Some("tests/test.rs"),
            None,
            Some("another_new.rs"),
            Some("new_file.txt"),
            Some("src/utils.rs"),
        ],
    );

    let second_status_entry = entries[3].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&second_status_entry, StageIntent::Toggle, window, cx);
    });

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by = Some(GitPanelGroupBy::None);
            })
        });
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(7);
        panel.stage_range(&git::StageRange, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Unmerged(..), staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Unstaged, .. }),
        ],
    );

    assert_entry_paths(
        &entries,
        &[
            Some("another_new.rs"),
            Some("conflict.txt"),
            Some("new_file.txt"),
            Some("src/lib.rs"),
            Some("src/main.rs"),
            Some("src/utils.rs"),
            Some("tests/test.rs"),
        ],
    );

    let third_status_entry = entries[4].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&third_status_entry, StageIntent::Toggle, window, cx);
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(9);
        panel.stage_range(&git::StageRange, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Unmerged(..), staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { status: FileStatus::Untracked, staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { status: FileStatus::Tracked(..), staging: StageStatus::Unstaged, .. }),
        ],
    );

    assert_entry_paths(
        &entries,
        &[
            Some("another_new.rs"),
            Some("conflict.txt"),
            Some("new_file.txt"),
            Some("src/lib.rs"),
            Some("src/main.rs"),
            Some("src/utils.rs"),
            Some("tests/test.rs"),
        ],
    );
}

#[gpui::test]
async fn test_amend_commit_message_handling(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    let panel = workspace.update_in(cx, GitPanel::new);

    // Test: User has commit message, enables amend (saves message), then disables (restores message)
    panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "Initial commit message")], None, cx);
        });

        panel.set_amend_pending(true, cx);
        assert!(panel.original_commit_message.is_some());

        panel.set_amend_pending(false, cx);
        let current_message = panel.commit_message_buffer(cx).read(cx).text();
        assert_eq!(current_message, "Initial commit message");
        assert!(panel.original_commit_message.is_none());
    });

    // Test: User has empty commit message, enables amend, then disables (clears message)
    panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "")], None, cx);
        });

        panel.set_amend_pending(true, cx);
        assert!(panel.original_commit_message.is_none());

        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "Previous commit message")], None, cx);
        });

        panel.set_amend_pending(false, cx);
        let current_message = panel.commit_message_buffer(cx).read(cx).text();
        assert_eq!(current_message, "");
    });
}

#[gpui::test]
async fn test_repositories_section_switches_the_active_repository(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project-a": { ".git": {}, "a.rs": "" },
            "project-b": { ".git": {}, "b.rs": "" },
        }),
    )
    .await;
    fs.set_status_for_repo(
        Path::new(path!("/root/project-b/.git")),
        &[("b.rs", StatusCode::Modified.worktree())],
    );

    let project = Project::test(
        fs.clone(),
        [
            Path::new(path!("/root/project-a")),
            Path::new(path!("/root/project-b")),
        ],
        cx,
    )
    .await;
    let repository_a = project.read_with(cx, |project, cx| {
        project
            .git_store()
            .read(cx)
            .repositories()
            .values()
            .find(|repository| {
                repository.read(cx).work_directory_abs_path.as_ref()
                    == Path::new(path!("/root/project-a"))
            })
            .cloned()
            .expect("should have repository for project-a")
    });
    repository_a.update(cx, |repository, cx| repository.set_as_active_repository(cx));
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    let panel = workspace.update_in(cx, GitPanel::new);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_panel(panel.clone(), window, cx);
        workspace.open_panel::<GitPanel>(window, cx);
    });
    cx.run_until_parked();

    panel.update(cx, |panel, cx| {
        panel.git_access = Some(GitAccess::No);
        cx.notify();
    });
    cx.run_until_parked();

    let project_b_row = cx
        .debug_bounds("repository-row-project-b")
        .expect("project-b should be listed even when the active repository is unsafe");
    cx.simulate_click(project_b_row.center(), Modifiers::none());
    cx.run_until_parked();

    let active_path = panel.read_with(cx, |panel, cx| {
        panel
            .active_repository
            .as_ref()
            .map(|repository| repository.read(cx).work_directory_abs_path.clone())
    });
    assert_eq!(
        active_path.as_deref(),
        Some(Path::new(path!("/root/project-b")))
    );

    let header = cx
        .debug_bounds("repositories-header")
        .expect("the section should have a header");
    cx.simulate_click(header.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("repository-row-project-a").is_none());
}

#[gpui::test]
async fn test_repositories_section_is_hidden_for_a_single_repository(cx: &mut TestAppContext) {
    init_test(cx);
    let (_, _project, workspace, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({ ".git": {}, "tracked": "tracked\n" }),
        &[("tracked", StatusCode::Modified)],
    )
    .await;
    workspace.update_in(&mut cx, |workspace, window, cx| {
        workspace.add_panel(panel.clone(), window, cx);
        workspace.open_panel::<GitPanel>(window, cx);
    });
    cx.run_until_parked();

    assert!(cx.debug_bounds("repositories-header").is_none());
}

#[gpui::test]
async fn test_commit_message_restored_after_reconnect(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project-a": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            },
            "project-b": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project-a/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );
    fs.set_status_for_repo(
        Path::new(path!("/root/project-b/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );

    let project = Project::test(
        fs.clone(),
        [
            Path::new(path!("/root/project-a")),
            Path::new(path!("/root/project-b")),
        ],
        cx,
    )
    .await;
    let (repository_a, repository_b) = project.read_with(cx, |project, cx| {
        let git_store = project.git_store().clone();
        let mut repository_a = None;
        let mut repository_b = None;
        for repository in git_store.read(cx).repositories().values() {
            let work_directory_abs_path = &repository.read(cx).work_directory_abs_path;
            if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-a")) {
                repository_a = Some(repository.clone());
            } else if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-b")) {
                repository_b = Some(repository.clone());
            }
        }
        (
            repository_a.expect("should have repository for project-a"),
            repository_b.expect("should have repository for project-b"),
        )
    });
    repository_a.update(cx, |repository, cx| repository.set_as_active_repository(cx));

    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    register_git_commit_language(&project, cx);
    let panel = workspace.update_in(cx, GitPanel::new);
    cx.run_until_parked();

    let message_a = "Restore repository A message";
    panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, message_a)], None, cx);
        });
    });

    repository_b.update(cx, |repository, cx| repository.set_as_active_repository(cx));
    cx.run_until_parked();

    let message_b = "Restore repository B message";
    let serialized_panel = panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, message_b)], None, cx);
        });

        SerializedGitPanel {
            signoff_enabled: false,
            commit_messages: panel.serialized_commit_messages(cx),
        }
    });

    for repository in [&repository_a, &repository_b] {
        let buffer = repository.read_with(cx, |repository, _| {
            repository
                .commit_message_buffer()
                .expect("repository commit message buffer should be open")
                .clone()
        });
        buffer.update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "")], None, cx);
        });
    }

    let restored_panel = workspace.update_in(cx, |workspace, window, cx| {
        GitPanel::new_with_serialized_panel(workspace, Some(serialized_panel), window, cx)
    });
    cx.run_until_parked();

    restored_panel.read_with(cx, |panel, cx| {
        assert_eq!(panel.commit_message_buffer(cx).read(cx).text(), message_b);
    });

    repository_a.update(cx, |repository, cx| repository.set_as_active_repository(cx));
    cx.run_until_parked();

    restored_panel.read_with(cx, |panel, cx| {
        assert_eq!(panel.commit_message_buffer(cx).read(cx).text(), message_a);
    });

    restored_panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "")], None, cx);
        });
    });

    let mismatched_serialized_panel = SerializedGitPanel {
        signoff_enabled: false,
        commit_messages: BTreeMap::from_iter([(
            path!("/root/other-project").to_string(),
            SerializedCommitMessage {
                message: Some(message_a.to_string()),
                original_message: None,
                ..Default::default()
            },
        )]),
    };
    let mismatched_panel = workspace.update_in(cx, |workspace, window, cx| {
        GitPanel::new_with_serialized_panel(
            workspace,
            Some(mismatched_serialized_panel),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    mismatched_panel.read_with(cx, |panel, cx| {
        // The draft is not restored because the serialized work directory
        // does not match the active repository, so it cannot leak across
        // repositories.
        assert_eq!(panel.commit_message_buffer(cx).read(cx).text(), "");
    });
}

#[gpui::test]
async fn test_commit_template_applied_fresh_after_template_file_change(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": { "main.rs": "fn main() {}" }
            }
        }),
    )
    .await;
    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );
    fs.with_git_state(Path::new(path!("/root/project/.git")), false, |state| {
        state.commit_template = Some(GitCommitTemplate {
            template: "Template1\n".to_string(),
        })
    })
    .unwrap();

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let repository = project.read_with(cx, |project, cx| {
        project
            .git_store()
            .read(cx)
            .repositories()
            .values()
            .next()
            .unwrap()
            .clone()
    });
    repository.update(cx, |repository, cx| repository.set_as_active_repository(cx));

    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    register_git_commit_language(&project, cx);

    let panel = workspace.update_in(cx, GitPanel::new);
    cx.run_until_parked();

    panel.read_with(cx, |panel, cx| {
        assert_eq!(
            panel.commit_message_buffer(cx).read(cx).text(),
            "Template1\n",
            "template should be applied initially"
        );
    });

    // Update the commit template returned by the fake git repository and
    // simulate restart: empty the active commit buffer and reload the panel
    // from the same serialized state the previous session would have written.
    fs.with_git_state(Path::new(path!("/root/project/.git")), false, |state| {
        state.commit_template = Some(GitCommitTemplate {
            template: "Template2\n".to_string(),
        })
    })
    .unwrap();
    let serialized_panel = panel.update(cx, |panel, cx| SerializedGitPanel {
        signoff_enabled: false,
        commit_messages: panel.serialized_commit_messages(cx),
    });
    let buffer = repository.read_with(cx, |repository, _| {
        repository.commit_message_buffer().unwrap().clone()
    });
    buffer.update(cx, |buffer, cx| {
        let start = buffer.anchor_before(0);
        let end = buffer.anchor_after(buffer.len());
        buffer.edit([(start..end, "")], None, cx);
    });

    let restored_panel = workspace.update_in(cx, |workspace, window, cx| {
        GitPanel::new_with_serialized_panel(workspace, Some(serialized_panel), window, cx)
    });
    cx.run_until_parked();

    restored_panel.read_with(cx, |panel, cx| {
        assert_eq!(
            panel.commit_message_buffer(cx).read(cx).text(),
            "Template2\n",
            "updated commit template should be re-applied across restarts"
        );
    });
}

#[gpui::test]
async fn test_user_draft_preserved_when_template_changes(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": { "main.rs": "fn main() {}" }
            }
        }),
    )
    .await;
    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );
    fs.with_git_state(Path::new(path!("/root/project/.git")), false, |state| {
        state.commit_template = Some(GitCommitTemplate {
            template: "Template1\n".to_string(),
        })
    })
    .unwrap();

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let repository = project.read_with(cx, |project, cx| {
        project
            .git_store()
            .read(cx)
            .repositories()
            .values()
            .next()
            .unwrap()
            .clone()
    });
    repository.update(cx, |repository, cx| repository.set_as_active_repository(cx));

    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    register_git_commit_language(&project, cx);

    let panel = workspace.update_in(cx, GitPanel::new);
    cx.run_until_parked();

    // User edits the buffer after the template was applied.
    let user_message = "fix: my actual commit\n";
    panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, user_message)], None, cx);
        });
    });

    // The commit template returned by the fake git repository changes
    // after the user has already started typing. We must not clobber the
    // user's draft.
    fs.with_git_state(Path::new(path!("/root/project/.git")), false, |state| {
        state.commit_template = Some(GitCommitTemplate {
            template: "Template2\n".to_string(),
        })
    })
    .unwrap();
    let serialized_panel = panel.update(cx, |panel, cx| SerializedGitPanel {
        signoff_enabled: false,
        commit_messages: panel.serialized_commit_messages(cx),
    });

    // Simulate a restart and restore from the serialized state.
    let buffer = repository.read_with(cx, |repository, _| {
        repository.commit_message_buffer().unwrap().clone()
    });
    buffer.update(cx, |buffer, cx| {
        let start = buffer.anchor_before(0);
        let end = buffer.anchor_after(buffer.len());
        buffer.edit([(start..end, "")], None, cx);
    });

    let restored_panel = workspace.update_in(cx, |workspace, window, cx| {
        GitPanel::new_with_serialized_panel(workspace, Some(serialized_panel), window, cx)
    });
    cx.run_until_parked();

    restored_panel.read_with(cx, |panel, cx| {
        assert_eq!(
            panel.commit_message_buffer(cx).read(cx).text(),
            user_message,
            "user-typed draft must be restored verbatim, never overwritten by a later template"
        );
    });
}

#[gpui::test]
async fn test_pending_commit_state_is_per_repository(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project-a": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            },
            "project-b": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project-a/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );
    fs.set_status_for_repo(
        Path::new(path!("/root/project-b/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );

    let project = Project::test(
        fs.clone(),
        [
            Path::new(path!("/root/project-a")),
            Path::new(path!("/root/project-b")),
        ],
        cx,
    )
    .await;
    let (repository_a, repository_b) = project.read_with(cx, |project, cx| {
        let git_store = project.git_store().clone();
        let mut repository_a = None;
        let mut repository_b = None;
        for repository in git_store.read(cx).repositories().values() {
            let work_directory_abs_path = &repository.read(cx).work_directory_abs_path;
            if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-a")) {
                repository_a = Some(repository.clone());
            } else if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-b")) {
                repository_b = Some(repository.clone());
            }
        }
        (
            repository_a.expect("should have repository for project-a"),
            repository_b.expect("should have repository for project-b"),
        )
    });
    repository_a.update(cx, |repository, cx| repository.set_as_active_repository(cx));

    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    register_git_commit_language(&project, cx);
    let panel = workspace.update_in(cx, GitPanel::new);
    cx.run_until_parked();

    // Enter an amend on repository A, then simulate the amend flow loading
    // the last commit message into the editor.
    panel.update(cx, |panel, cx| {
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "Draft for A")], None, cx);
        });
        panel.set_amend_pending(true, cx);
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            let start = buffer.anchor_before(0);
            let end = buffer.anchor_after(buffer.len());
            buffer.edit([(start..end, "Amended message")], None, cx);
        });
        assert!(panel.amend_pending());
        panel.set_skip_hooks_enabled(true, cx);
        assert!(panel.skip_hooks_enabled());
    });

    // Switching the active repository away exits the amend state instead of
    // carrying it over to repository B.
    repository_b.update(cx, |repository, cx| repository.set_as_active_repository(cx));
    cx.run_until_parked();

    panel.update(cx, |panel, cx| {
        assert!(!panel.amend_pending());
        assert!(!panel.skip_hooks_enabled());
        // Only the active repository may serialize a pending amend, and we
        // just left repository A's amend, so nothing is left pending.
        let serialized = panel.serialized_commit_messages(cx);
        assert!(serialized.values().all(|message| !message.amend_pending));
    });

    // Repository A's pre-amend draft is restored, discarding the amend edit.
    let buffer_a = repository_a.read_with(cx, |repository, _| {
        repository
            .commit_message_buffer()
            .expect("repository commit message buffer should be open")
            .clone()
    });
    buffer_a.read_with(cx, |buffer, _| {
        assert_eq!(buffer.text(), "Draft for A");
    });
}

#[gpui::test]
async fn test_amend(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}"
                }
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[("src/main.rs", StatusCode::Modified.worktree())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    // Wait for the project scanning to finish so that `head_commit(cx)` is
    // actually set, otherwise no head commit would be available from which
    // to fetch the latest commit message from.
    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);
    panel.read_with(cx, |panel, cx| {
        assert!(panel.active_repository.is_some());
        assert!(panel.head_commit(cx).is_some());
    });

    panel.update_in(cx, |panel, window, cx| {
        // Update the commit editor's message to ensure that its contents
        // are later restored, after amending is finished.
        panel.commit_message_buffer(cx).update(cx, |buffer, cx| {
            buffer.set_text("refactor: update main.rs", cx);
        });

        // Start amending the previous commit.
        panel.focus_editor(&Default::default(), window, cx);
        panel.on_amend(&Amend, window, cx);
    });

    // Since `GitPanel.amend` attempts to fetch the latest commit message in
    // a background task, we need to wait for it to complete before being
    // able to assert that the commit message editor's state has been
    // updated.
    cx.run_until_parked();

    panel.update_in(cx, |panel, window, cx| {
        assert_eq!(
            panel.commit_message_buffer(cx).read(cx).text(),
            "initial commit"
        );
        assert_eq!(
            panel.original_commit_message,
            Some("refactor: update main.rs".to_string())
        );

        // Finish amending the previous commit.
        panel.focus_editor(&Default::default(), window, cx);
        panel.on_amend(&Amend, window, cx);
    });

    // Since the actual commit logic is run in a background task, we need to
    // await its completion to actually ensure that the commit message
    // editor's contents are set to the original message and haven't been
    // cleared.
    cx.run_until_parked();

    panel.update_in(cx, |panel, _window, cx| {
        // After amending, the commit editor's message should be restored to
        // the original message.
        assert_eq!(
            panel.commit_message_buffer(cx).read(cx).text(),
            "refactor: update main.rs"
        );
        assert!(panel.original_commit_message.is_none());
    });
}

#[gpui::test]
async fn test_open_diff(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "tracked": "tracked\n",
            "untracked": "\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("tracked", "old tracked\n".into())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    let panel = workspace.update_in(cx, GitPanel::new);

    // Disable status grouping and wait for entries to be updated,
    // as there should no longer be separators between Tracked and Untracked
    // files.
    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by = Some(GitPanelGroupBy::None);
            })
        });
    });

    cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    })
    .await;

    // Confirm that `Open Diff` still works for the untracked file, updating
    // the Project Diff's active path.
    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(1);
        panel.open_diff(&menu::Confirm, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, _window, cx| {
        let active_path = workspace
            .item_of_type::<ProjectDiff>(cx)
            .expect("ProjectDiff should exist")
            .read(cx)
            .active_project_path(cx)
            .expect("active_project_path should exist");

        assert_eq!(active_path.path, rel_path("untracked").into_arc());
    });
}

#[gpui::test]
async fn test_remote_operation_serialization(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    let panel = workspace.update_in(cx, GitPanel::new);

    panel.update(cx, |panel, cx| {
        // The first remote operation starts and records its kind, which the
        // button uses to render an "in progress" tooltip.
        assert!(panel.start_remote_operation(RemoteOperationKind::Fetch, cx));
        assert!(matches!(
            panel.pending_remote_operation,
            Some(RemoteOperationKind::Fetch)
        ));

        // A second remote operation is refused while one is pending, even a
        // different kind: we serialize all remote ops.
        assert!(!panel.start_remote_operation(RemoteOperationKind::Push, cx));

        // Clearing the pending operation re-opens the gate.
        panel.clear_remote_operation(cx);
        assert!(panel.pending_remote_operation.is_none());
        assert!(panel.start_remote_operation(RemoteOperationKind::Pull, cx));
    });
}

#[gpui::test]
async fn test_tree_view_without_status_grouping_combines_statuses(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "src": {
                "main.rs": "fn main() {}",
                "utils.rs": "pub fn util() {}",
            },
            "tests": {
                "main_test.rs": "#[test] fn test_main() {}",
            },
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("src/main.rs", StatusCode::Modified.worktree()),
            ("src/utils.rs", FileStatus::Untracked),
            ("tests/main_test.rs", StatusCode::Modified.worktree()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();
    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                let git_panel = settings.git_panel.get_or_insert_default();
                git_panel.tree_view = Some(true);
                git_panel.group_by = Some(GitPanelGroupBy::None);
            })
        });
    });

    let panel = workspace.update_in(cx, GitPanel::new);
    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });

    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    panel.read_with(cx, |panel, _| {
        assert!(
            panel
                .entries
                .iter()
                .all(|entry| !matches!(entry, GitListEntry::Header(_))),
            "status headers should not be shown when grouping is disabled",
        );

        let tree_state = panel
            .view_mode
            .tree_state()
            .expect("tree view state should exist");
        let src_key = panel
            .entries
            .iter()
            .find_map(|entry| match entry {
                GitListEntry::Directory(dir) if dir.key.path == repo_path("src") => Some(&dir.key),
                _ => None,
            })
            .expect("src directory should exist in tree view");
        let src_descendants = tree_state
            .directory_descendants
            .get(src_key)
            .expect("src descendants should be tracked");

        assert!(
            src_descendants
                .iter()
                .any(|entry| entry.repo_path == repo_path("src/main.rs"))
        );
        assert!(
            src_descendants
                .iter()
                .any(|entry| entry.repo_path == repo_path("src/utils.rs"))
        );
    });
}

#[gpui::test]
async fn test_tree_view_reveals_collapsed_parent_on_select_entry_by_path(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "src": {
                "a": {
                    "foo.rs": "fn foo() {}",
                },
                "b": {
                    "bar.rs": "fn bar() {}",
                },
            },
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("src/a/foo.rs", StatusCode::Modified.worktree()),
            ("src/b/bar.rs", StatusCode::Modified.worktree()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let src_key = panel.read_with(cx, |panel, _| {
        panel
            .entries
            .iter()
            .find_map(|entry| match entry {
                GitListEntry::Directory(dir) if dir.key.path == repo_path("src") => {
                    Some(dir.key.clone())
                }
                _ => None,
            })
            .expect("src directory should exist in tree view")
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_directory(&src_key, window, cx);
    });

    panel.read_with(cx, |panel, _| {
        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view state should exist");
        assert_eq!(state.expanded_dirs.get(&src_key).copied(), Some(false));
    });

    let worktree_id = cx.read(|cx| project.read(cx).worktrees(cx).next().unwrap().read(cx).id());
    let project_path = ProjectPath {
        worktree_id,
        path: RelPath::from_unix_str("src/a/foo.rs").unwrap().into_arc(),
    };

    panel.update_in(cx, |panel, window, cx| {
        panel.select_entry_by_path(project_path, window, cx);
    });

    panel.read_with(cx, |panel, _| {
        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view state should exist");
        assert_eq!(state.expanded_dirs.get(&src_key).copied(), Some(true));

        let selected_ix = panel.selected_entry.expect("selection should be set");
        assert!(state.logical_indices.contains(&selected_ix));

        let selected_entry = panel
            .entries
            .get(selected_ix)
            .and_then(|entry| entry.status_entry())
            .expect("selected entry should be a status entry");
        assert_eq!(selected_entry.repo_path, repo_path("src/a/foo.rs"));
    });
}

#[gpui::test]
async fn test_tree_view_select_next_at_last_visible_collapsed_directory(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "bar": {
                "bar1.py": "print('bar1')",
                "bar2.py": "print('bar2')",
            },
            "foo": {
                "foo1.py": "print('foo1')",
                "foo2.py": "print('foo2')",
            },
            "foobar.py": "print('foobar')",
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("bar/bar1.py", StatusCode::Modified.worktree()),
            ("bar/bar2.py", StatusCode::Modified.worktree()),
            ("foo/foo1.py", StatusCode::Modified.worktree()),
            ("foo/foo2.py", StatusCode::Modified.worktree()),
            ("foobar.py", FileStatus::Untracked),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();
    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });

    let panel = workspace.update_in(cx, GitPanel::new);
    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });

    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let foo_key = panel.read_with(cx, |panel, _| {
        panel
            .entries
            .iter()
            .find_map(|entry| match entry {
                GitListEntry::Directory(dir) if dir.key.path == repo_path("foo") => {
                    Some(dir.key.clone())
                }
                _ => None,
            })
            .expect("foo directory should exist in tree view")
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_directory(&foo_key, window, cx);
    });

    let foo_idx = panel.read_with(cx, |panel, _| {
        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view state should exist");
        assert_eq!(state.expanded_dirs.get(&foo_key).copied(), Some(false));

        let foo_idx = panel
            .entries
            .iter()
            .enumerate()
            .find_map(|(index, entry)| match entry {
                GitListEntry::Directory(dir) if dir.key.path == repo_path("foo") => Some(index),
                _ => None,
            })
            .expect("foo directory should exist in tree view");

        let foo_logical_idx = state
            .logical_indices
            .iter()
            .position(|&index| index == foo_idx)
            .expect("foo directory should be visible");
        let next_logical_idx = state.logical_indices[foo_logical_idx + 1];
        assert!(matches!(
            panel.entries.get(next_logical_idx),
            Some(GitListEntry::Header(GitHeaderEntry {
                header: Section::New
            }))
        ));

        foo_idx
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(foo_idx);
        panel.select_next(&menu::SelectNext, window, cx);
    });

    panel.read_with(cx, |panel, _| {
        let selected_idx = panel.selected_entry.expect("selection should be set");
        let selected_entry = panel
            .entries
            .get(selected_idx)
            .and_then(|entry| entry.status_entry())
            .expect("selected entry should be a status entry");
        assert_eq!(selected_entry.repo_path, repo_path("foobar.py"));
    });
}

#[gpui::test]
async fn test_tree_view_select_first_skips_collapsed_section(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });

    let (_, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "modified.rs": "fn main() {}",
        }),
        &[("modified.rs", StatusCode::Modified)],
    )
    .await;

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.selected_entry = None;
        panel.toggle_section_collapsed(Section::Tracked, window, cx);

        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view state should exist");
        assert_eq!(state.logical_indices, [0]);
        assert!(panel.selected_entry.is_none());

        panel.toggle_section_collapsed(Section::Tracked, window, cx);

        let selected_entry = panel
            .get_selected_entry()
            .and_then(GitListEntry::status_entry)
            .expect("the first visible file should be selected");
        assert_eq!(selected_entry.repo_path, repo_path("modified.rs"));
    });
}

fn assert_entry_paths(entries: &[GitListEntry], expected_paths: &[Option<&str>]) {
    assert_eq!(entries.len(), expected_paths.len());
    for (entry, expected_path) in entries.iter().zip(expected_paths) {
        assert_eq!(
            entry.status_entry().map(|status| status
                .repo_path
                .as_ref()
                .as_std_path()
                .to_string_lossy()
                .to_string()),
            expected_path.map(|s| s.to_string())
        );
    }
}

#[gpui::test]
async fn test_suggest_commit_message(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "tracked": "tracked\n",
            "untracked": "\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("tracked", "old tracked\n".into())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());

    // GitPanel
    // - Tracked:
    // - [] tracked
    // - Untracked
    // - [] untracked
    //
    // The commit message should now read:
    // "Update tracked"
    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert_eq!(message, Some("Update tracked".to_string()));

    let first_status_entry = entries[1].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&first_status_entry, StageIntent::Toggle, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    // GitPanel
    // - Tracked:
    // - [x] tracked
    // - Untracked
    // - [] untracked
    //
    // The commit message should still read:
    // "Update tracked"
    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert_eq!(message, Some("Update tracked".to_string()));

    let second_status_entry = entries[3].clone();
    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&second_status_entry, StageIntent::Toggle, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    // GitPanel
    // - Tracked:
    // - [x] tracked
    // - Untracked
    // - [x] untracked
    //
    // The commit message should now read:
    // "Enter commit message"
    // (which means we should see None returned).
    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert!(message.is_none());

    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&first_status_entry, StageIntent::Toggle, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    // GitPanel
    // - Tracked:
    // - [] tracked
    // - Untracked
    // - [x] untracked
    //
    // The commit message should now read:
    // "Update untracked"
    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert_eq!(message, Some("Create untracked".to_string()));

    panel.update_in(cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&second_status_entry, StageIntent::Toggle, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    // GitPanel
    // - Tracked:
    // - [] tracked
    // - Untracked
    // - [] untracked
    //
    // The commit message should now read:
    // "Update tracked"
    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert_eq!(message, Some("Update tracked".to_string()));

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            });
        });
    });
    await_git_panel_entries(&panel, cx).await;

    let message = panel.update(cx, |panel, cx| panel.suggest_commit_message(cx));
    assert_eq!(message, Some("Update tracked".to_string()));
}

#[test]
fn test_git_output_handler_strips_ansi_codes() {
    let cases = [
        ("no escape codes here\n", "no escape codes here\n"),
        ("\x1b[31mhello\x1b[0m", "hello"),
        ("\x1b[1;32mfoo\x1b[0m bar", "foo bar"),
        ("progress 10%\rprogress 100%\n", "progress 100%\n"),
    ];

    for (input, expected) in cases {
        assert_eq!(terminal::strip_ansi_text(input.as_bytes()), expected);
    }
}

#[test]
fn test_remote_branch_names() {
    let branches = [
        "refs/heads/main",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
        "refs/remotes/origin/feature/login",
        "refs/remotes/origin-fork/main",
        "refs/remotes/upstream/dev",
    ]
    .map(|ref_name| Branch {
        is_head: false,
        ref_name: ref_name.into(),
        upstream: None,
        most_recent_commit: None,
    });

    assert_eq!(
        remote_branch_names(&branches, "origin"),
        vec![
            SharedString::from("main"),
            SharedString::from("feature/login")
        ]
    );
    assert_eq!(
        remote_branch_names(&branches, "upstream"),
        vec![SharedString::from("dev")]
    );
    assert!(remote_branch_names(&branches, "missing").is_empty());
}

#[test]
fn test_commit_title_exceeds_limit() {
    // ASCII only
    let within_ascii = "abcde";
    let exceeds_ascii = "abcdef";
    assert!(!commit_title_exceeds_limit(within_ascii, 5));
    assert!(commit_title_exceeds_limit(exceeds_ascii, 5));

    // Multi-byte characters are counted as grapheme clusters
    let within_japanese = "あいうえお"; // 5 chars, 15 bytes
    let exceeds_japanese = "あいうえおか"; // 6 chars, 18 bytes
    assert!(!commit_title_exceeds_limit(within_japanese, 5));
    assert!(commit_title_exceeds_limit(exceeds_japanese, 5));

    // Mixed ASCII + multi-byte
    let within_mixed = "abcあ";
    let exceeds_mixed = "abcああ";
    assert!(!commit_title_exceeds_limit(within_mixed, 4));
    assert!(commit_title_exceeds_limit(exceeds_mixed, 4));

    // Emoji counts as one character each
    let within_emoji = "🚀";
    let exceeds_emoji = "🚀🚀";
    assert!(!commit_title_exceeds_limit(within_emoji, 1));
    assert!(commit_title_exceeds_limit(exceeds_emoji, 1));

    // A max_length of 0 disables the limit check
    assert!(!commit_title_exceeds_limit(
        "anything goes when disabled",
        0
    ));
    assert!(!commit_title_exceeds_limit("", 0));

    // Empty title never exceeds a positive limit
    assert!(!commit_title_exceeds_limit("", 72));
}

#[gpui::test]
async fn test_dispatch_context_with_focus_states(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "tracked": "tracked\n",
        }),
    )
    .await;

    fs.set_head_and_index_for_repo(
        path!("/project/.git").as_ref(),
        &[("tracked", "old tracked\n".into())],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    // Case 1: Focus the commit editor — should have "CommitEditor" but NOT "menu"/"ChangesList"
    panel.update_in(cx, |panel, window, cx| {
        panel.focus_editor(&FocusEditor, window, cx);
        let editor_is_focused = panel.commit_editor.read(cx).is_focused(window);
        assert!(
            editor_is_focused,
            "commit editor should be focused after focus_editor action"
        );
        let context = panel.dispatch_context(window, cx);
        assert!(
            context.contains("GitPanel"),
            "should always have GitPanel context"
        );
        assert!(
            context.contains("CommitEditor"),
            "should have CommitEditor context when commit editor is focused"
        );
        assert!(
            !context.contains("menu"),
            "should not have menu context when commit editor is focused"
        );
        assert!(
            !context.contains("ChangesList"),
            "should not have ChangesList context when commit editor is focused"
        );
        assert!(
            !context.contains("HistoryList"),
            "should not have HistoryList context when commit editor is focused"
        );
    });

    // Case 2: Focus the panel's focus handle directly — should have "menu" and "ChangesList".
    // We force a draw via simulate_resize to ensure the dispatch tree is populated,
    // since contains_focused() depends on the rendered dispatch tree.
    panel.update_in(cx, |panel, window, cx| {
        panel.focus_handle.focus(window, cx);
    });
    cx.simulate_resize(gpui::size(px(800.), px(600.)));

    panel.update_in(cx, |panel, window, cx| {
        let context = panel.dispatch_context(window, cx);
        assert!(
            context.contains("GitPanel"),
            "should always have GitPanel context"
        );
        assert!(
            context.contains("menu"),
            "should have menu context when changes list is focused"
        );
        assert!(
            context.contains("ChangesList"),
            "should have ChangesList context when changes list is focused"
        );
        assert!(
            !context.contains("HistoryList"),
            "should not have HistoryList context when changes list is focused"
        );
        assert!(
            !context.contains("CommitEditor"),
            "should not have CommitEditor context when changes list is focused"
        );
    });

    // Case 3: Switch to the History tab and verify its list context.
    panel.update_in(cx, |panel, window, cx| {
        panel.active_tab = GitPanelTab::History;
        let context = panel.dispatch_context(window, cx);
        assert!(
            context.contains("menu"),
            "should have menu context when history list is focused"
        );
        assert!(
            context.contains("HistoryList"),
            "should have HistoryList context when history list is focused"
        );
        assert!(
            !context.contains("ChangesList"),
            "should not have ChangesList context when history list is focused"
        );
        panel.active_tab = GitPanelTab::Changes;
    });

    // Case 4: Switch back to commit editor and verify context switches correctly
    panel.update_in(cx, |panel, window, cx| {
        panel.focus_editor(&FocusEditor, window, cx);
    });

    panel.update_in(cx, |panel, window, cx| {
        let context = panel.dispatch_context(window, cx);
        assert!(
            context.contains("CommitEditor"),
            "should have CommitEditor after switching focus back to editor"
        );
        assert!(
            !context.contains("menu"),
            "should not have menu after switching focus back to editor"
        );
    });

    // Case 5: Re-focus changes list and verify it transitions back correctly
    panel.update_in(cx, |panel, window, cx| {
        panel.focus_handle.focus(window, cx);
    });
    cx.simulate_resize(gpui::size(px(800.), px(600.)));

    panel.update_in(cx, |panel, window, cx| {
        assert!(
            panel.focus_handle.contains_focused(window, cx),
            "panel focus handle should report contains_focused when directly focused"
        );
        let context = panel.dispatch_context(window, cx);
        assert!(
            context.contains("menu"),
            "should have menu context after re-focusing changes list"
        );
        assert!(
            context.contains("ChangesList"),
            "should have ChangesList context after re-focusing changes list"
        );
    });

    // Case 5: Focus a newly opened context menu before it appears in the
    // rendered dispatch tree. It should preserve the "menu" and
    // "ChangesList" contexts so the resolved bindings do not flicker.
    panel.update_in(cx, |panel, window, cx| {
        panel.focus_editor(&FocusEditor, window, cx);
    });
    cx.simulate_resize(gpui::size(px(800.), px(600.)));

    panel.update_in(cx, |panel, window, cx| {
        assert!(panel.commit_editor.read(cx).is_focused(window));

        let context_menu = ContextMenu::build(window, cx, |menu, _, _| {
            menu.context(panel.focus_handle.clone())
                .action("Stage All", StageAll.boxed_clone())
        });

        panel.set_context_menu(
            context_menu.clone(),
            gpui::point(px(0.), px(0.)),
            None,
            window,
            cx,
        );

        let context_menu_focus_handle = context_menu.focus_handle(cx);
        context_menu_focus_handle.focus(window, cx);

        // The menu was focused without rendering another frame, so the
        // previous dispatch tree does not yet recognize it as a descendant
        // of `GitPanel`.
        assert!(context_menu_focus_handle.is_focused(window));
        assert!(!panel.focus_handle.contains_focused(window, cx));

        // Ensure that, even if the panel doesn't contain the focused
        // handle, we still have the `menu` and `ChangesList` contexts
        // present if the context menu is opened.
        let context = panel.dispatch_context(window, cx);
        assert!(context.contains("GitPanel"));
        assert!(context.contains("ChangesList"));
        assert!(context.contains("menu"));
        assert!(!context.contains("CommitEditor"));
    })
}

#[gpui::test]
async fn test_commit_editor_context_menu_clipboard_actions(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;

    for in_panel in [true, false] {
        let window_handle = cx.add_window(|window, cx| {
            let buffer = cx.new(|cx| Buffer::local("commit message", cx));
            commit_message_editor(buffer, None, project.clone(), in_panel, window, cx)
        });
        let editor = window_handle.root(cx).expect("commit editor should exist");
        let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
        editor.update_in(cx, |editor, window, cx| {
            editor.focus_handle(cx).focus(window, cx);
            editor.select_all(&Default::default(), window, cx);
        });
        cx.run_until_parked();

        let position = editor.read_with(cx, |editor, _| {
            editor
                .last_bounds()
                .expect("editor should be rendered")
                .origin
                + gpui::point(px(10.), px(10.))
        });
        let open_menu = |cx: &mut VisualTestContext| {
            cx.simulate_mouse_down(position, gpui::MouseButton::Right, Modifiers::none());
            // MouseContextMenu waits two frames before focusing its deferred element.
            for _ in 0..2 {
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                });
            }
            editor.update_in(cx, |editor, window, cx| {
                assert!(editor.has_mouse_context_menu());
                assert!(editor.mouse_menu_is_focused(window, cx));
            });
        };
        open_menu(cx);
        editor.update_in(cx, |editor, window, cx| {
            assert!(
                editor.mouse_menu_is_focused(window, cx),
                "menu should have focus"
            );
            assert!(
                editor.has_non_empty_selection(&editor.display_snapshot(cx)),
                "selection should remain"
            );
        });
        cx.dispatch_action(menu::SelectFirst);
        cx.dispatch_action(menu::SelectNext);
        cx.dispatch_action(menu::Confirm);
        assert!(
            editor.read_with(cx, |editor, _| !editor.has_mouse_context_menu()),
            "menu should close after Copy"
        );
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("commit message".to_string())
        );

        cx.write_to_clipboard(gpui::ClipboardItem::new_string("replacement".to_string()));
        open_menu(cx);
        cx.dispatch_action(menu::SelectLast);
        cx.dispatch_action(menu::Confirm);
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "replacement"
        );

        cx.write_to_clipboard(gpui::ClipboardItem::new_string(" suffix".to_string()));
        open_menu(cx);
        cx.dispatch_action(menu::SelectFirst);
        cx.dispatch_action(menu::Confirm);
        assert_eq!(
            editor.read_with(cx, |editor, cx| editor.text(cx)),
            "replacement suffix",
            "with no selection, menu navigation should skip disabled Cut and Copy and select Paste"
        );
        editor.update_in(cx, |editor, window, cx| {
            editor.select_all(&Default::default(), window, cx);
        });
        open_menu(cx);
        cx.dispatch_action(menu::SelectFirst);
        cx.dispatch_action(menu::Confirm);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("replacement suffix".to_string())
        );
        assert_eq!(editor.read_with(cx, |editor, cx| editor.text(cx)), "");
        assert!(editor.read_with(cx, |editor, _| !editor.has_mouse_context_menu()));
        editor.update_in(cx, |editor, window, _| {
            assert!(editor.is_focused(window));
        });
    }
}

#[gpui::test]
async fn test_fill_commit_editor_toggle(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({ "project": { ".git": {}, "src": { "main.rs": "fn main() {}" } } }),
    )
    .await;

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);
    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    panel.update_in(cx, |panel, window, cx| {
        assert!(!panel.commit_editor_expanded);
        assert!(matches!(
            panel.commit_editor.read(cx).mode().clone(),
            EditorMode::AutoHeight { .. }
        ));

        panel.toggle_fill_commit_editor(&ToggleFillCommitEditor, window, cx);
        assert!(panel.commit_editor_expanded);
        assert!(matches!(
            panel.commit_editor.read(cx).mode().clone(),
            EditorMode::Full { .. }
        ));

        panel.toggle_fill_commit_editor(&ToggleFillCommitEditor, window, cx);
        assert!(!panel.commit_editor_expanded);
        assert!(matches!(
            panel.commit_editor.read(cx).mode().clone(),
            EditorMode::AutoHeight { .. }
        ));
    });
}

#[gpui::test]
async fn test_focus_handle(cx: &mut TestAppContext) {
    init_test(cx);

    let (_, _project, workspace, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "tracked": "tracked\n",
        }),
        &[("tracked", StatusCode::Modified)],
    )
    .await;

    workspace.update_in(&mut cx, |workspace, window, cx| {
        workspace.add_panel(panel.clone(), window, cx);
    });

    // With changes present and the editor not expanded, the panel's own
    // focus handle should be returned, in order for
    // `git_panel::ToggleFocus` to focus on the panel itself.
    panel.update_in(&mut cx, |panel, _window, cx| {
        assert!(!panel.entries.is_empty());
        assert!(!panel.commit_editor_expanded);
        assert_eq!(panel.focus_handle(cx), panel.focus_handle.clone());
    });

    // Expand the editor so we can later confirm that toggling focus
    // actually focuses on the commit editor, seeing as it has been
    // expanded.
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.toggle_fill_commit_editor(&ToggleFillCommitEditor, window, cx);
        assert!(panel.commit_editor_expanded);
    });

    cx.dispatch_action(super::ToggleFocus);
    panel.update_in(&mut cx, |panel, window, cx| {
        assert!(panel.commit_editor.focus_handle(cx).is_focused(window));
    });
}

#[gpui::test]
async fn test_history_tab_pane_navigation_focuses_rendered_panel(cx: &mut TestAppContext) {
    init_test(cx);

    let (_, _project, workspace, panel, mut cx) =
        setup_git_panel_with_changes(cx, json!({ ".git": {} }), &[]).await;

    let center_item = workspace.update_in(&mut cx, |workspace, window, cx| {
        let center_item = cx.new(TestItem::new);
        workspace.add_item_to_active_pane(Box::new(center_item.clone()), None, true, window, cx);
        workspace.add_panel(panel.clone(), window, cx);
        workspace.open_panel::<GitPanel>(window, cx);
        center_item
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        assert!(panel.entries.is_empty());
        panel.activate_history_tab(&ActivateHistoryTab, window, cx);
    });
    center_item.update_in(&mut cx, |center_item, window, cx| {
        center_item.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();

    cx.dispatch_action(ActivatePaneLeft);
    cx.run_until_parked();

    let history_panel_was_focused = panel.update_in(&mut cx, |panel, window, cx| {
        panel.focus_handle.contains_focused(window, cx)
    });

    cx.dispatch_action(ActivatePaneRight);
    cx.run_until_parked();

    let center_item_is_focused = center_item.update_in(&mut cx, |center_item, window, cx| {
        center_item.focus_handle(cx).is_focused(window)
    });
    assert!(
        history_panel_was_focused && center_item_is_focused,
        "pane navigation should focus the History panel after moving left and restore the center item after moving right; History panel focused after moving left: {history_panel_was_focused}, center item focused after moving right: {center_item_is_focused}"
    );
}

#[test]
fn test_directory_discard_tracked_changes() {
    let entry = |path, status: FileStatus| GitStatusEntry {
        repo_path: repo_path(path),
        staging: status.staging(),
        status,
        diff_stat: None,
    };

    // 1. Single tracked file that is staged.
    let entries = vec![entry(
        "directory/tracked.rs",
        FileStatus::index(StatusCode::Modified),
    )];
    let has_staged_tracked_changes = GitPanel::contains_staged_tracked_entry(&entries);
    assert!(has_staged_tracked_changes);
    assert_eq!(GitPanel::staged_tracked_entries(&entries).len(), 1);

    // 2. Single untracked file that is staged.
    let entries = vec![entry(
        "directory/new.rs",
        FileStatus::index(StatusCode::Added),
    )];
    let has_staged_tracked_changes = GitPanel::contains_staged_tracked_entry(&entries);
    assert!(!has_staged_tracked_changes);
    assert_eq!(GitPanel::staged_tracked_entries(&entries).len(), 0);

    // 3. Single tracked file that is unstaged.
    let entries = vec![entry(
        "directory/tracked.rs",
        StatusCode::Modified.worktree(),
    )];
    let has_staged_tracked_changes = GitPanel::contains_staged_tracked_entry(&entries);
    assert!(!has_staged_tracked_changes);
    assert_eq!(GitPanel::staged_tracked_entries(&entries).len(), 0);

    // 4. Single untracked file that is unstaged.
    let entries = vec![entry("directory/new.rs", FileStatus::Untracked)];
    let has_staged_tracked_changes = GitPanel::contains_staged_tracked_entry(&entries);
    assert!(!has_staged_tracked_changes);
    assert_eq!(GitPanel::staged_tracked_entries(&entries).len(), 0);

    // 5. Mixed tracked and untracked files that are both staged and
    // unstaged.
    let entries = vec![
        entry(
            "directory/staged_tracked.rs",
            FileStatus::index(StatusCode::Modified),
        ),
        entry(
            "directory/staged_new.rs",
            FileStatus::index(StatusCode::Added),
        ),
        entry(
            "directory/unstaged_tracked.rs",
            StatusCode::Modified.worktree(),
        ),
        entry("directory/unstaged_new.rs", FileStatus::Untracked),
    ];
    let has_staged_tracked_changes = GitPanel::contains_staged_tracked_entry(&entries);
    assert!(has_staged_tracked_changes);
    assert_eq!(GitPanel::staged_tracked_entries(&entries).len(), 1);
}

#[gpui::test]
async fn test_discard_tracked_changes_respects_staging(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "staged_a.rs": "staged a content\n",
                "staged_b.rs": "staged b content\n",
                "unstaged.rs": "unstaged content\n",
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[
            ("staged_a.rs", FileStatus::index(StatusCode::Modified)),
            ("staged_b.rs", FileStatus::index(StatusCode::Modified)),
            ("unstaged.rs", StatusCode::Modified.worktree()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;
    cx.executor().run_until_parked();

    panel.update_in(cx, |panel, window, cx| {
        panel.restore_tracked_files(&RestoreTrackedFiles, window, cx);
    });

    let (message, detail) = cx
        .pending_prompt()
        .expect("discard tracked should show a confirmation prompt");
    assert_eq!(message, "Discard changes to these files?");
    assert!(
        detail.contains("staged_a.rs"),
        "prompt should list staged_a.rs, got: {detail}"
    );
    assert!(
        detail.contains("staged_b.rs"),
        "prompt should list staged_b.rs, got: {detail}"
    );
    assert!(
        !detail.contains("unstaged.rs"),
        "prompt should NOT list unstaged.rs, got: {detail}"
    );
}

#[gpui::test]
async fn test_collapse_selected_entry(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "files": {
                "docs": {
                    "README.md": "Don't look here!"
                },
                "notes.txt": "Remember this."
            },
            "README.md": "Project's README."
        }),
    )
    .await;

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("files/docs/README.md", StatusCode::Modified.worktree()),
            ("files/notes.txt", StatusCode::Modified.worktree()),
            ("README.md", StatusCode::Modified.worktree()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();
    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });

    let worktree_id = cx.read(|cx| project.read(cx).worktrees(cx).next().unwrap().read(cx).id());
    let panel = workspace.update_in(cx, GitPanel::new);
    await_git_panel_entries(&panel, cx).await;

    // Build the `TreeKey` for both the `files/` and `files/docs/` folders
    // so we can later assert that these entries are selected.
    let files_key = TreeKey {
        section: Section::Tracked,
        path: repo_path("files/"),
    };
    let docs_key = TreeKey {
        section: Section::Tracked,
        path: repo_path("files/docs/"),
    };

    // We'll start by selecting the `README.md` file and confirming that,
    // collapsing it should simply select the previous entry
    // (`files/notes.txt`), as there's no parent folder for `README.md`.
    panel.update_in(cx, |panel, window, cx| {
        panel.select_entry_by_path(
            ProjectPath {
                worktree_id,
                path: RelPath::from_unix_str("README.md").unwrap().into_arc(),
            },
            window,
            cx,
        );
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);

        let selected_entry = panel
            .get_selected_entry()
            .and_then(GitListEntry::status_entry)
            .expect("the previous file should be selected");
        assert_eq!(selected_entry.repo_path, repo_path("files/notes.txt"));
    });

    // Confirm that, collapsing `files/docs/README.md` should select and
    // collapse the parent directory (`files/docs/`).
    panel.update_in(cx, |panel, window, cx| {
        panel.select_entry_by_path(
            ProjectPath {
                worktree_id,
                path: RelPath::from_unix_str("files/docs/README.md")
                    .unwrap()
                    .into_arc(),
            },
            window,
            cx,
        );
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);

        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view should be enabled");

        assert_eq!(state.expanded_dirs.get(&docs_key), Some(&false));
        assert_eq!(state.expanded_dirs.get(&files_key), Some(&true));
        assert_eq!(
            panel
                .get_selected_entry()
                .and_then(GitListEntry::directory_entry)
                .map(|directory| &directory.key),
            Some(&docs_key)
        );
    });

    // With `files/docs/` already collapsed, and selected, collapsing a
    // second time should now collapse the parent directory, `files/`.
    panel.update_in(cx, |panel, window, cx| {
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);

        let state = panel
            .view_mode
            .tree_state()
            .expect("tree view should be enabled");

        assert_eq!(state.expanded_dirs.get(&docs_key), Some(&false));
        assert_eq!(state.expanded_dirs.get(&files_key), Some(&false));
        assert_eq!(
            panel
                .get_selected_entry()
                .and_then(GitListEntry::directory_entry)
                .map(|directory| &directory.key),
            Some(&files_key)
        );
    });
}

#[gpui::test]
async fn test_stage_section_scopes_to_selected_section(cx: &mut TestAppContext) {
    use GitListEntry::*;

    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/root",
        json!({
            "project": {
                ".git": {},
                "src": {
                    "main.rs": "fn main() {}",
                    "lib.rs": "pub fn hello() {}",
                },
                "new_file.txt": "new content",
                "another_new.rs": "// new file",
            }
        }),
    )
    .await;

    fs.set_status_for_repo(
        Path::new(path!("/root/project/.git")),
        &[
            ("src/main.rs", StatusCode::Modified.worktree()),
            ("src/lib.rs", StatusCode::Modified.worktree()),
            ("new_file.txt", FileStatus::Untracked),
            ("another_new.rs", FileStatus::Untracked),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let panel = workspace.update_in(cx, GitPanel::new);

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );

    // Staging from an untracked row must leave the tracked section alone.
    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(4);
        panel.stage_section(&git::StageSection, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
        ],
    );

    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(1);
        panel.stage_section(&git::StageSection, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
        ],
    );

    // Unstaging is likewise section-scoped, and unlike the header checkbox it
    // has a fixed direction rather than toggling.
    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(4);
        panel.unstage_section(&git::UnstageSection, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );

    // Re-issuing the same direction is idempotent, where a toggle would flip back.
    panel.update_in(cx, |panel, window, cx| {
        panel.selected_entry = Some(4);
        panel.unstage_section(&git::UnstageSection, window, cx);
    });

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;

    cx.executor().run_until_parked();

    let handle = cx.update_window_entity(&panel, |panel, _, _| {
        std::mem::replace(&mut panel.update_visible_entries_task, Task::ready(()))
    });
    cx.executor().advance_clock(2 * UPDATE_DEBOUNCE);
    handle.await;

    let entries = panel.read_with(cx, |panel, _| panel.entries.clone());
    #[rustfmt::skip]
    pretty_assertions::assert_matches!(
        entries.as_slice(),
        &[
            Header(GitHeaderEntry { header: Section::Tracked }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Staged, .. }),
            Header(GitHeaderEntry { header: Section::New }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
            Status(GitStatusEntry { staging: StageStatus::Unstaged, .. }),
        ],
    );
}

async fn setup_git_panel_with_index_contents(
    cx: &mut TestAppContext,
    head: &[(&str, &str)],
    index: &[(&str, &str)],
    worktree: serde_json::Value,
) -> (Arc<FakeFs>, Entity<GitPanel>, VisualTestContext) {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/project"), worktree).await;
    let dot_git = Path::new(path!("/project/.git"));
    fs.set_head_for_repo(
        dot_git,
        &head
            .iter()
            .map(|(path, content)| (*path, content.to_string()))
            .collect::<Vec<_>>(),
        "deadbeef",
    );
    fs.set_index_for_repo(
        dot_git,
        &index
            .iter()
            .map(|(path, content)| (*path, content.to_string()))
            .collect::<Vec<_>>(),
    );

    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().group_by =
                    Some(GitPanelGroupBy::Staging);
            })
        });
    });

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;
    cx.run_until_parked();

    (fs, panel, cx)
}

fn discard_row(panel: &Entity<GitPanel>, path: &str, section: Section, cx: &mut VisualTestContext) {
    panel.update_in(cx, |panel, window, cx| {
        let index = panel
            .entry_by_path_in_section(&repo_path(path), section)
            .unwrap_or_else(|| panic!("{path} should have a row in {section:?}"));
        panel.selected_entry = Some(index);
        panel.revert_selected(&git::RestoreFile { skip_prompt: true }, window, cx);
    });
    cx.run_until_parked();
}

async fn worktree_and_index(fs: &FakeFs, path: &str) -> (String, Option<String>) {
    let worktree = fs
        .load(&Path::new(path!("/project")).join(path))
        .await
        .unwrap();
    let index = fs
        .with_git_state(Path::new(path!("/project/.git")), false, |state| {
            state
                .index_contents
                .get(&repo_path(path))
                .map(|content| String::from_utf8_lossy(content).into_owned())
        })
        .unwrap();
    (worktree, index)
}

#[gpui::test]
async fn test_discard_row_scope_follows_section(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[("partial.txt", "head\n")],
        &[("partial.txt", "staged\n"), ("added.txt", "staged\n")],
        json!({
            ".git": {},
            "partial.txt": "unstaged\n",
            "added.txt": "unstaged\n",
        }),
    )
    .await;

    discard_row(&panel, "partial.txt", Section::Unstaged, &mut cx);
    discard_row(&panel, "added.txt", Section::Unstaged, &mut cx);
    await_git_panel_entries(&panel, &mut cx).await;
    for path in ["partial.txt", "added.txt"] {
        assert_eq!(
            worktree_and_index(&fs, path).await,
            ("staged\n".into(), Some("staged\n".into())),
            "{path}"
        );
    }

    discard_row(&panel, "partial.txt", Section::Staged, &mut cx);
    await_git_panel_entries(&panel, &mut cx).await;
    assert_eq!(
        worktree_and_index(&fs, "partial.txt").await,
        ("head\n".into(), Some("head\n".into()))
    );
}

#[gpui::test]
async fn test_discard_untracked_file_in_unstaged_section_trashes_it(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[],
        &[],
        json!({
            ".git": {},
            "untracked.txt": "untracked\n",
        }),
    )
    .await;

    discard_row(&panel, "untracked.txt", Section::Unstaged, &mut cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Trash");
    cx.run_until_parked();

    assert!(!fs.is_file(path!("/project/untracked.txt").as_ref()).await);
}

#[gpui::test]
async fn test_discard_unstaged_row_of_file_removed_from_index_trashes_it(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[("removed.txt", "head\n")],
        &[],
        json!({
            ".git": {},
            "removed.txt": "head\n",
        }),
    )
    .await;

    discard_row(&panel, "removed.txt", Section::Unstaged, &mut cx);
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Trash");
    cx.run_until_parked();

    assert!(!fs.is_file(path!("/project/removed.txt").as_ref()).await);
}

#[gpui::test]
async fn test_selection_stays_in_unstaged_section_after_unstaged_discard(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[("a.txt", "head\n"), ("b.txt", "head\n")],
        &[("a.txt", "staged\n"), ("b.txt", "head\n")],
        json!({
            ".git": {},
            "a.txt": "unstaged\n",
            "b.txt": "changed\n",
        }),
    )
    .await;

    fs.pause_events();
    discard_row(&panel, "a.txt", Section::Unstaged, &mut cx);

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.update_visible_entries(window, cx);
        let selected = panel.selected_entry.expect("a row should be selected");
        assert_eq!(
            panel.section_for_entry_index(selected),
            Some(Section::Unstaged)
        );
        assert_eq!(
            panel.entries[selected].status_entry().unwrap().repo_path,
            repo_path("b.txt")
        );
    });
    fs.unpause_events_and_flush();
    cx.run_until_parked();
}

#[gpui::test]
async fn test_discard_unstaged_changes_keeps_staged_row_staged(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[("partial.txt", "head\n")],
        &[("partial.txt", "staged\n")],
        json!({
            ".git": {},
            "partial.txt": "unstaged\n",
        }),
    )
    .await;

    // Hold back the status scan so the discard's pending op stays around.
    fs.pause_events();
    discard_row(&panel, "partial.txt", Section::Unstaged, &mut cx);
    assert_eq!(
        worktree_and_index(&fs, "partial.txt").await,
        ("staged\n".into(), Some("staged\n".into()))
    );

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.update_visible_entries(window, cx);
        let index = panel
            .entry_by_path_in_section(&repo_path("partial.txt"), Section::Staged)
            .expect("the staged row should stay");
        let entry = panel.entries[index].status_entry().unwrap().clone();
        let repo = panel.active_repository.as_ref().unwrap().read(cx);
        assert!(GitPanel::stage_status_for_entry(&entry, repo).has_staged());
        assert!(panel.has_staged_changes());
    });

    fs.unpause_events_and_flush();
    await_git_panel_entries(&panel, &mut cx).await;
    cx.run_until_parked();
    panel.read_with(&cx, |panel, _| {
        assert!(
            panel
                .entry_by_path_in_section(&repo_path("partial.txt"), Section::Unstaged)
                .is_none()
        );
        assert!(panel.has_staged_changes());
    });
}

#[gpui::test]
async fn test_discard_marked_rows_scope_follows_section(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[
            ("partial.txt", "head\n"),
            ("both.txt", "head\n"),
            ("staged.txt", "head\n"),
        ],
        &[
            ("partial.txt", "staged\n"),
            ("both.txt", "staged\n"),
            ("staged.txt", "staged\n"),
        ],
        json!({
            ".git": {},
            "partial.txt": "unstaged\n",
            "both.txt": "unstaged\n",
            "staged.txt": "staged\n",
        }),
    )
    .await;

    panel.update_in(&mut cx, |panel, window, cx| {
        mark_file_in_section(panel, "partial.txt", Section::Unstaged);
        mark_file_in_section(panel, "both.txt", Section::Unstaged);
        mark_file_in_section(panel, "both.txt", Section::Staged);
        mark_file_in_section(panel, "staged.txt", Section::Staged);
        let partial_staged_row = panel
            .entry_by_path_in_section(&repo_path("partial.txt"), Section::Staged)
            .unwrap();
        assert!(!panel.row_is_marked(partial_staged_row));

        panel.selected_entry =
            panel.entry_by_path_in_section(&repo_path("partial.txt"), Section::Unstaged);
        panel.revert_selected(&git::RestoreFile { skip_prompt: true }, window, cx);
    });
    cx.run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    assert_eq!(
        worktree_and_index(&fs, "partial.txt").await,
        ("staged\n".into(), Some("staged\n".into()))
    );
    for path in ["both.txt", "staged.txt"] {
        assert_eq!(
            worktree_and_index(&fs, path).await,
            ("head\n".into(), Some("head\n".into())),
            "{path}"
        );
    }
}

async fn setup_flat_marks_fixture(
    cx: &mut TestAppContext,
) -> (
    Arc<FakeFs>,
    Entity<Project>,
    Entity<GitPanel>,
    VisualTestContext,
) {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "a.txt": "a",
            "b.txt": "b",
            "c.txt": "c",
            "new1.txt": "1",
            "new2.txt": "2",
        }),
    )
    .await;
    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("a.txt", StatusCode::Modified.worktree()),
            ("b.txt", StatusCode::Modified.worktree()),
            ("c.txt", StatusCode::Modified.worktree()),
            ("new1.txt", FileStatus::Untracked),
            ("new2.txt", FileStatus::Untracked),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    (fs, project, panel, cx)
}

async fn settle_git_panel(
    project: &Entity<Project>,
    panel: &Entity<GitPanel>,
    cx: &mut VisualTestContext,
) {
    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();
    await_git_panel_entries(panel, cx).await;
}

fn staging_for(panel: &GitPanel, path: &RepoPath) -> StageStatus {
    panel
        .entries
        .iter()
        .filter_map(|entry| entry.status_entry())
        .find(|entry| &entry.repo_path == path)
        .expect("entry should exist")
        .staging
}

#[gpui::test]
async fn test_mark_range_flat(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, _cx| {
        let a_ix = entry_index_for_repo_path(panel, &repo_path("a.txt")).unwrap();
        let new1_ix = entry_index_for_repo_path(panel, &repo_path("new1.txt")).unwrap();

        panel.mark_range(a_ix, new1_ix);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("a.txt"),
                repo_path("b.txt"),
                repo_path("c.txt"),
                repo_path("new1.txt"),
            ]),
            "range should mark all files between anchor and target, skipping the header",
        );

        panel.marked_entries.clear();
        panel.mark_range(new1_ix, a_ix);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("a.txt"),
                repo_path("b.txt"),
                repo_path("c.txt"),
                repo_path("new1.txt"),
            ]),
            "a reversed range should mark the same entries",
        );
    });
}

#[gpui::test]
async fn test_mark_range_tree_marks_dirs_skips_headers(cx: &mut TestAppContext) {
    init_test(cx);
    let (_, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "src": {
                "a.rs": "a",
                "b.rs": "b",
            },
            "top.txt": "top",
        }),
        &[
            ("src/a.rs", StatusCode::Modified),
            ("src/b.rs", StatusCode::Modified),
            ("top.txt", StatusCode::Modified),
        ],
    )
    .await;

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        let dir_key = panel
            .entries
            .iter()
            .find_map(|entry| entry.directory_entry().map(|dir| dir.key.clone()))
            .expect("tree view should contain a directory row");

        panel.mark_range(0, panel.entries.len() - 1);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("src/a.rs"),
                repo_path("src/b.rs"),
                repo_path("top.txt"),
            ]),
            "header rows should not be marked",
        );
        assert_eq!(
            panel.marked_directories,
            HashSet::from_iter([dir_key.clone()]),
            "directory rows inside the range should be marked",
        );

        panel.clear_marks();
        panel.toggle_directory(&dir_key, window, cx);

        let src_ix = panel
            .entries
            .iter()
            .position(|entry| entry.directory_entry().is_some())
            .unwrap();
        let top_ix = entry_index_for_repo_path(panel, &repo_path("top.txt")).unwrap();
        panel.mark_range(src_ix, top_ix);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("top.txt")]),
            "files hidden in the collapsed directory are not marked individually",
        );
        assert_eq!(
            panel.marked_directories,
            HashSet::from_iter([dir_key.clone()]),
            "a collapsed directory inside the range is selected as a unit",
        );
        assert_eq!(
            panel
                .effective_status_entries()
                .iter()
                .map(|entry| entry.repo_path.clone())
                .collect::<HashSet<_>>(),
            HashSet::from_iter([
                repo_path("src/a.rs"),
                repo_path("src/b.rs"),
                repo_path("top.txt"),
            ]),
            "operations expand the selected directory to its files",
        );

        panel.clear_marks();
        let hidden_ix = entry_index_for_repo_path(panel, &repo_path("src/a.rs"))
            .expect("collapsed entries should stay in the entry list");
        panel.mark_range(hidden_ix, top_ix);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("top.txt")]),
            "an anchor hidden in a collapsed directory should mark the target only",
        );
        assert_eq!(panel.marked_directories, HashSet::default());
    });
}

#[gpui::test]
async fn test_shift_range_shrinks_when_reversed(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, _cx| {
        // A mark from before the gesture must survive the whole gesture.
        mark_file(panel, "new1.txt");
        let a_ix = entry_index_for_repo_path(panel, &repo_path("a.txt")).unwrap();
        panel.selected_entry = Some(a_ix);
    });

    cx.simulate_modifiers_change(Modifiers {
        shift: true,
        ..Default::default()
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.select_next(&menu::SelectNext, window, cx);
        panel.select_next(&menu::SelectNext, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("a.txt"),
                repo_path("b.txt"),
                repo_path("c.txt"),
                repo_path("new1.txt"),
            ]),
            "shift+down twice should mark the anchor and two more rows",
        );

        panel.select_previous(&menu::SelectPrevious, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("a.txt"),
                repo_path("b.txt"),
                repo_path("new1.txt"),
            ]),
            "shift+up should shrink the range back toward the anchor",
        );

        panel.select_previous(&menu::SelectPrevious, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt"), repo_path("new1.txt")]),
            "shrinking to the anchor leaves only the anchor and prior marks",
        );
    });

    // Releasing shift and navigating ends the gesture; the next shift
    // press starts a new range anchored at the current cursor.
    cx.simulate_modifiers_change(Modifiers::default());
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.select_next(&menu::SelectNext, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt"), repo_path("new1.txt")]),
            "plain navigation must not change the marks",
        );
    });
    cx.simulate_modifiers_change(Modifiers {
        shift: true,
        ..Default::default()
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.select_next(&menu::SelectNext, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([
                repo_path("a.txt"),
                repo_path("b.txt"),
                repo_path("c.txt"),
                repo_path("new1.txt"),
            ]),
            "a new gesture anchors at the row plain navigation moved to",
        );
    });
}

#[gpui::test]
async fn test_directory_selection_is_explicit(cx: &mut TestAppContext) {
    init_test(cx);
    let (_, _, _, panel, mut cx) = setup_git_panel_with_changes(
        cx,
        json!({
            ".git": {},
            "src": {
                "a.rs": "a",
                "nested": {
                    "c.rs": "c",
                },
            },
            "top.txt": "top",
        }),
        &[
            ("src/a.rs", StatusCode::Modified),
            ("src/nested/c.rs", StatusCode::Modified),
            ("top.txt", StatusCode::Modified),
        ],
    )
    .await;

    cx.update(|_window, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.git_panel.get_or_insert_default().tree_view = Some(true);
            })
        });
    });
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, _window, cx| {
        let directory = |panel: &GitPanel, name: &str| {
            panel
                .entries
                .iter()
                .filter_map(|entry| entry.directory_entry())
                .find(|dir| dir.name.as_ref() == name)
                .cloned()
                .expect("tree view should contain the directory row")
        };
        let src = directory(panel, "src");
        let src_ix = panel
            .entries
            .iter()
            .position(|entry| {
                entry
                    .directory_entry()
                    .is_some_and(|directory| directory.key == src.key)
            })
            .unwrap();

        panel.marked_entries.clear();
        mark_file(panel, "src/a.rs");
        mark_file(panel, "src/nested/c.rs");
        assert_eq!(
            panel.marked_directories,
            HashSet::default(),
            "marking every file must not implicitly select their directories",
        );

        panel.clear_marks();
        panel.selected_entry = Some(src_ix);
        panel.toggle_mark(src_ix, cx);
        assert_eq!(
            panel.marked_directories,
            HashSet::from_iter([src.key]),
            "toggling a directory selects the directory itself",
        );
        assert_eq!(
            panel
                .effective_status_entries()
                .iter()
                .map(|entry| entry.repo_path.clone())
                .collect::<HashSet<_>>(),
            HashSet::from_iter([repo_path("src/a.rs"), repo_path("src/nested/c.rs")]),
            "operations expand a selected directory to its recursive descendants",
        );

        mark_file(panel, "top.txt");
        panel.toggle_mark(src_ix, cx);
        assert_eq!(
            panel.marked_directories,
            HashSet::default(),
            "toggling a selected directory again deselects it",
        );
    });
}

#[gpui::test]
async fn test_toggle_mark_promotes_selection(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, cx| {
        let a_ix = entry_index_for_repo_path(panel, &repo_path("a.txt")).unwrap();
        let b_ix = entry_index_for_repo_path(panel, &repo_path("b.txt")).unwrap();

        panel.selected_entry = Some(a_ix);
        panel.toggle_mark(b_ix, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt"), repo_path("b.txt")]),
            "the first toggle should also mark the previously selected entry",
        );
        assert_eq!(panel.selected_entry, Some(b_ix));

        panel.toggle_mark(b_ix, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt")]),
            "toggling a marked entry should unmark it",
        );
    });
}

#[gpui::test]
async fn test_effective_status_entries_rule(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, _cx| {
        let a_ix = entry_index_for_repo_path(panel, &repo_path("a.txt")).unwrap();
        panel.selected_entry = Some(a_ix);

        let paths = |panel: &GitPanel| {
            panel
                .effective_status_entries()
                .iter()
                .map(|entry| entry.repo_path.clone())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            paths(panel),
            vec![repo_path("a.txt")],
            "no marks: the selection acts alone",
        );

        mark_file(panel, "b.txt");
        assert_eq!(
            paths(panel),
            vec![repo_path("a.txt")],
            "a single mark elsewhere should not override the selection",
        );

        mark_file(panel, "c.txt");
        assert_eq!(
            paths(panel),
            vec![repo_path("b.txt"), repo_path("c.txt")],
            "multiple marks win, in panel order",
        );
    });
}

#[gpui::test]
async fn test_bulk_toggle_staged_mixed(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    let entries = panel.read_with(&cx, |panel, _| panel.entries.clone());
    let a_entry = entries
        .iter()
        .find(|entry| {
            entry
                .status_entry()
                .is_some_and(|entry| entry.repo_path == repo_path("a.txt"))
        })
        .unwrap()
        .clone();
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.toggle_staged_for_entry(&a_entry, StageIntent::Toggle, window, cx);
    });
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        assert_eq!(staging_for(panel, &repo_path("a.txt")), StageStatus::Staged);
        mark_file(panel, "a.txt");
        mark_file(panel, "b.txt");
        panel.selected_entry = entry_index_for_repo_path(panel, &repo_path("a.txt"));
        panel.toggle_staged_for_selected(&git::ToggleStaged, window, cx);
    });
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        assert_eq!(
            staging_for(panel, &repo_path("a.txt")),
            StageStatus::Staged,
            "a mixed selection should be staged as a whole",
        );
        assert_eq!(staging_for(panel, &repo_path("b.txt")), StageStatus::Staged);

        panel.toggle_staged_for_selected(&git::ToggleStaged, window, cx);
    });
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            staging_for(panel, &repo_path("a.txt")),
            StageStatus::Unstaged,
            "a fully staged selection should be unstaged as a whole",
        );
        assert_eq!(
            staging_for(panel, &repo_path("b.txt")),
            StageStatus::Unstaged
        );
    });
}

#[gpui::test]
async fn test_marks_pruned_after_refresh(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, _cx| {
        mark_file(panel, "a.txt");
        mark_file(panel, "b.txt");
    });

    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("b.txt", StatusCode::Modified.worktree()),
            ("c.txt", StatusCode::Modified.worktree()),
            ("new1.txt", FileStatus::Untracked),
            ("new2.txt", FileStatus::Untracked),
        ],
    );
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("b.txt")]),
            "marks for entries that left the list should be pruned",
        );
    });
}

#[gpui::test]
async fn test_clear_marks_and_select(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, _window, cx| {
        mark_file(panel, "a.txt");
        mark_file(panel, "b.txt");

        let c_ix = entry_index_for_repo_path(panel, &repo_path("c.txt")).unwrap();
        panel.clear_marks_and_select(c_ix, cx);
        assert!(panel.marked_entries.is_empty());
        assert_eq!(panel.selected_entry, Some(c_ix));
    });
}

#[gpui::test]
async fn test_shift_select_next_extends_marks(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    let (a_ix, b_ix) = panel.update_in(&mut cx, |panel, _window, _cx| {
        let a_ix = entry_index_for_repo_path(panel, &repo_path("a.txt")).unwrap();
        panel.selected_entry = Some(a_ix);
        (
            a_ix,
            entry_index_for_repo_path(panel, &repo_path("b.txt")).unwrap(),
        )
    });

    cx.simulate_modifiers_change(Modifiers {
        shift: true,
        ..Default::default()
    });
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.select_next(&menu::SelectNext, window, cx);
    });

    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt"), repo_path("b.txt")]),
            "shift+down should mark the origin and the destination",
        );
        assert_eq!(panel.selected_entry, Some(b_ix));
        assert_ne!(a_ix, b_ix);
    });
}

#[gpui::test]
async fn test_bulk_revert_prompt_cancel_mixed(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        mark_file(panel, "a.txt");
        mark_file(panel, "new1.txt");
        panel.selected_entry = entry_index_for_repo_path(panel, &repo_path("a.txt"));
        panel.revert_selected(&git::RestoreFile::default(), window, cx);
    });

    assert!(cx.has_pending_prompt(), "bulk revert should prompt once");
    cx.simulate_prompt_answer("Cancel");
    cx.executor().run_until_parked();

    assert!(fs.is_file(path!("/project/a.txt").as_ref()).await);
    assert!(fs.is_file(path!("/project/new1.txt").as_ref()).await);
    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            staging_for(panel, &repo_path("a.txt")),
            StageStatus::Unstaged
        );
    });
}

#[gpui::test]
async fn test_bulk_revert_trashes_created_files(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/project"),
        json!({
            ".git": {},
            "new1.txt": "1",
            "new2.txt": "2",
        }),
    )
    .await;
    fs.set_status_for_repo(
        path!("/project/.git").as_ref(),
        &[
            ("new1.txt", FileStatus::Untracked),
            ("new2.txt", StatusCode::Added.index()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/project"))], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);

    cx.read(|cx| {
        project
            .read(cx)
            .worktrees(cx)
            .next()
            .unwrap()
            .read(cx)
            .as_local()
            .unwrap()
            .scan_complete()
    })
    .await;
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        mark_file(panel, "new1.txt");
        mark_file(panel, "new2.txt");
        panel.selected_entry = entry_index_for_repo_path(panel, &repo_path("new1.txt"));
        panel.revert_selected(&git::RestoreFile::default(), window, cx);
    });

    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Trash");
    cx.executor().run_until_parked();

    assert!(
        !fs.is_file(path!("/project/new1.txt").as_ref()).await,
        "created files should be trashed by bulk revert",
    );
    assert!(!fs.is_file(path!("/project/new2.txt").as_ref()).await);
}

#[gpui::test]
async fn test_trash_untracked_files_keeps_added_files(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, panel, mut cx) = setup_git_panel_with_index_contents(
        cx,
        &[],
        &[("added.txt", "staged\n")],
        json!({
            ".git": {},
            "added.txt": "unstaged\n",
            "untracked.txt": "untracked\n",
        }),
    )
    .await;

    panel.update_in(&mut cx, |panel, window, cx| {
        panel.clean_all(&TrashUntrackedFiles, window, cx);
    });
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Trash");
    cx.executor().run_until_parked();

    assert!(!fs.is_file(path!("/project/untracked.txt").as_ref()).await);
    assert_eq!(
        worktree_and_index(&fs, "added.txt").await,
        ("unstaged\n".into(), Some("staged\n".into()))
    );
}

#[gpui::test]
async fn test_stage_and_unstage_actions_apply_to_marks(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        mark_file(panel, "a.txt");
        mark_file(panel, "b.txt");
        panel.selected_entry = entry_index_for_repo_path(panel, &repo_path("a.txt"));
        panel.stage_selected(&git::StageFile, window, cx);
    });
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        assert_eq!(staging_for(panel, &repo_path("a.txt")), StageStatus::Staged);
        assert_eq!(staging_for(panel, &repo_path("b.txt")), StageStatus::Staged);
        assert_eq!(
            staging_for(panel, &repo_path("c.txt")),
            StageStatus::Unstaged,
            "unmarked entries should be untouched",
        );

        panel.unstage_selected(&git::UnstageFile, window, cx);
    });
    settle_git_panel(&project, &panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        assert_eq!(
            staging_for(panel, &repo_path("a.txt")),
            StageStatus::Unstaged
        );
        assert_eq!(
            staging_for(panel, &repo_path("b.txt")),
            StageStatus::Unstaged
        );
    });
}

#[gpui::test]
async fn test_cancel_clears_marks_only_on_changes_tab(cx: &mut TestAppContext) {
    init_test(cx);
    let (_fs, _project, panel, mut cx) = setup_flat_marks_fixture(cx).await;

    panel.update_in(&mut cx, |panel, window, cx| {
        mark_file(panel, "a.txt");
        mark_file(panel, "b.txt");

        panel.cancel(&menu::Cancel, window, cx);
        assert!(
            panel.marked_entries.is_empty(),
            "cancel on the changes tab should clear the marks",
        );

        panel.active_tab = GitPanelTab::History;
        mark_file(panel, "a.txt");
        panel.cancel(&menu::Cancel, window, cx);
        assert_eq!(
            marked_paths(panel),
            HashSet::from_iter([repo_path("a.txt")]),
            "cancel on the history tab should leave changes-tab marks alone",
        );
    });
}

#[gpui::test]
async fn test_marks_cleared_on_repo_switch(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "project-a": {
                ".git": {},
                "x.txt": "a",
            },
            "project-b": {
                ".git": {},
                "x.txt": "b",
            },
        }),
    )
    .await;
    fs.set_status_for_repo(
        path!("/root/project-a/.git").as_ref(),
        &[("x.txt", StatusCode::Modified.worktree())],
    );
    fs.set_status_for_repo(
        path!("/root/project-b/.git").as_ref(),
        &[("x.txt", StatusCode::Modified.worktree())],
    );

    let project = Project::test(
        fs.clone(),
        [
            Path::new(path!("/root/project-a")),
            Path::new(path!("/root/project-b")),
        ],
        cx,
    )
    .await;
    let (repository_a, repository_b) = project.read_with(cx, |project, cx| {
        let git_store = project.git_store().clone();
        let mut repository_a = None;
        let mut repository_b = None;
        for repository in git_store.read(cx).repositories().values() {
            let work_directory_abs_path = &repository.read(cx).work_directory_abs_path;
            if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-a")) {
                repository_a = Some(repository.clone());
            } else if work_directory_abs_path.as_ref() == Path::new(path!("/root/project-b")) {
                repository_b = Some(repository.clone());
            }
        }
        (
            repository_a.expect("should have repository for project-a"),
            repository_b.expect("should have repository for project-b"),
        )
    });
    repository_a.update(cx, |repository, cx| repository.set_as_active_repository(cx));

    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.executor().run_until_parked();

    let panel = workspace.update_in(&mut cx, GitPanel::new);
    await_git_panel_entries(&panel, &mut cx).await;

    panel.update_in(&mut cx, |panel, _window, _cx| {
        assert!(
            entry_index_for_repo_path(panel, &repo_path("x.txt")).is_some(),
            "repo A should list x.txt",
        );
        mark_file(panel, "x.txt");
    });

    repository_b.update(&mut cx, |repository, cx| {
        repository.set_as_active_repository(cx)
    });
    cx.executor().run_until_parked();
    await_git_panel_entries(&panel, &mut cx).await;

    panel.read_with(&cx, |panel, _| {
        assert!(
            entry_index_for_repo_path(panel, &repo_path("x.txt")).is_some(),
            "repo B should list its own x.txt",
        );
        assert!(
            panel.marked_entries.is_empty(),
            "marks must not carry over to another repository",
        );
    });
}

#[test]
fn small_commit_diffs_stay_whole() {
    let diff = indoc::indoc! {"
            --- a/file.txt
            +++ b/file.txt
            @@ -1,2 +1,2 @@
            -old
            +new
        "};
    assert_eq!(compress_commit_diff(diff, 1000), diff);
}

#[test]
fn long_lines_in_commit_diffs_are_cut() {
    let long_line = "🦀".repeat(300);
    let diff = indoc::formatdoc! {"
            --- a/file.txt
            +++ b/file.txt
            @@ -1,2 +1,3 @@
             context
            +{long_line}
             more context
        "};
    let result = compress_commit_diff(&diff, 400);
    assert!(result.contains("...[truncated]"));
    assert!(result.len() < diff.len());
}

#[test]
fn large_commit_diffs_drop_later_hunks() {
    let diff = indoc::indoc! {"
            --- a/file.txt
            +++ b/file.txt
            @@ -1,2 +1,2 @@
             context
            -old1
            +new1
            @@ -5,2 +5,2 @@
             context 2
            -old2
            +new2
            @@ -10,2 +10,2 @@
             context 3
            -old3
            +new3
        "};
    let expected = indoc::indoc! {"
            --- a/file.txt
            +++ b/file.txt
            @@ -1,2 +1,2 @@
             context
            -old1
            +new1
            [...skipped 2 hunks...]
        "};
    assert_eq!(compress_commit_diff(diff, 100), expected);
}

#[test]
fn single_hunk_commit_diffs_still_fit_the_limit() {
    let added_lines = "+line\n".repeat(1000);
    let diff = format!("--- /dev/null\n+++ b/package-lock.json\n@@ -0,0 +1,1000 @@\n{added_lines}");
    let result = compress_commit_diff(&diff, 200);
    assert!(
        result.len() <= 200 + "\n[diff truncated]\n".len(),
        "{}",
        result.len()
    );
    assert!(result.starts_with("--- /dev/null\n+++ b/package-lock.json\n"));
    assert!(result.ends_with("[diff truncated]\n"));
}

#[test]
fn commit_message_prompt_includes_instructions_and_draft() {
    let prompt = build_commit_message_prompt(Some("Write in Chinese"), "Fix crash\n", "DIFF");
    assert!(prompt.contains("<commit_message_instructions>\nWrite in Chinese\n"));
    assert!(prompt.contains("<draft>\nFix crash\n</draft>"));
    assert!(prompt.ends_with("Here are the changes in this commit:\nDIFF"));

    let bare = build_commit_message_prompt(None, "  ", "DIFF");
    assert!(!bare.contains("<commit_message_instructions>"));
    assert!(!bare.contains("<draft>"));
}
