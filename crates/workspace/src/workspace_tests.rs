use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

use super::*;
use crate::{
    dock::{PanelEvent, test::TestPanel},
    invalid_item_view::InvalidItemView,
    item::{
        ItemBufferKind, ItemEvent,
        test::{TestItem, TestProjectItem},
    },
    persistence::model::DockData,
};
use fs::FakeFs;
use gpui::{
    DismissEvent, Empty, EventEmitter, FocusHandle, Focusable, Render, TestAppContext,
    UpdateGlobal, VisualTestContext, px,
};
use project::{Project, ProjectEntryId, WorktreeId};
use serde_json::json;
use settings::SettingsStore;
use util::path;
use util::rel_path::rel_path;

#[test]
fn test_render_window_title_format_omits_empty_segments() {
    let context = WindowTitleContext {
        project_name: "project".to_string(),
        file_name: None,
        file_path: Some("/tmp/project/src/main.rs".to_string()),
        relative_path: Some("src/main.rs".to_string()),
        file_stem: Some("main".to_string()),
        remote_name: Some("nickname".to_string()),
        remote_host: Some("example.com".to_string()),
        app_name: "Zed",
        branch: Some("main".to_string()),
    };

    assert_eq!(
        render_window_title_format(
            "${projectName}${separator}${fileName}${separator}${remoteHost}",
            " — ",
            &context,
        ),
        "project — example.com"
    );
    assert_eq!(
        render_window_title_format(
            "${fileName}${separator}${projectName}${separator}${remoteName}",
            " — ",
            &context,
        ),
        "project — nickname"
    );
    assert_eq!(
        render_window_title_format(
            "${projectName}${separator}${relativePath}${separator}${remoteName}${separator}${remoteHost}",
            " — ",
            &context,
        ),
        "project — src/main.rs — nickname — example.com"
    );
    assert_eq!(
        render_window_title_format(
            "${projectName}${separator}${remoteHost}${separator}${fileName}",
            " | ",
            &context,
        ),
        "project | example.com"
    );
    assert_eq!(
        render_window_title_format("${projectName}${separator}", " — ", &context),
        "project"
    );
    assert_eq!(
        render_window_title_format("${projectName}${separator}${fileStem}", " — ", &context),
        "project — main"
    );
}

#[test]
fn test_render_window_title_format_omits_unknown_variables() {
    let context = WindowTitleContext {
        project_name: "project".to_string(),
        file_name: Some("main.rs".to_string()),
        file_path: Some("/tmp/project/src/main.rs".to_string()),
        relative_path: Some("src/main.rs".to_string()),
        file_stem: Some("main".to_string()),
        remote_name: None,
        remote_host: None,
        app_name: "Zed",
        branch: None,
    };

    assert_eq!(
        render_window_title_format(
            "${projectName}${separator}${typoName}${separator}${fileName}",
            " — ",
            &context,
        ),
        "project — main.rs"
    );
    assert_eq!(
        render_window_title_format("${typoName}", " — ", &context),
        ""
    );
}

#[test]
fn test_render_window_title_format_renders_new_variables() {
    let context = WindowTitleContext {
        project_name: "project".to_string(),
        app_name: "Zed",
        branch: Some("feature/foo".to_string()),
        ..Default::default()
    };

    assert_eq!(
        render_window_title_format("${projectName}${separator}${appName}", " — ", &context),
        "project — Zed"
    );
    assert_eq!(
        render_window_title_format("${projectName}${separator}${branch}", " — ", &context),
        "project — feature/foo"
    );
}

#[test]
fn test_window_title_needs_from_template() {
    let default = WindowTitleNeeds::from_template("${projectName}${separator}${fileName}");
    assert!(!default.file_path);
    assert!(!default.relative_path);
    assert!(!default.file_stem);
    assert!(!default.remote);
    assert!(!default.app_name);
    assert!(!default.branch);

    let all = WindowTitleNeeds::from_template(
        "${filePath} ${relativePath} ${fileStem} ${remoteName} ${remoteHost} ${appName} ${branch}",
    );
    assert!(all.file_path);
    assert!(all.relative_path);
    assert!(all.file_stem);
    assert!(all.remote);
    assert!(all.app_name);
    assert!(all.branch);

    // `remote` is shared between the two remote-* placeholders; either one
    // flips the flag on its own.
    assert!(WindowTitleNeeds::from_template("${remoteName}").remote);
    assert!(WindowTitleNeeds::from_template("${remoteHost}").remote);
    assert!(!WindowTitleNeeds::from_template("${projectName}").remote);

    // Substrings and unrelated text must not trigger the expensive path.
    let noise = WindowTitleNeeds::from_template("filePath relativePath remote ${projectName}");
    assert!(!noise.file_path);
    assert!(!noise.relative_path);
    assert!(!noise.remote);
    assert!(!noise.branch);
}

#[gpui::test]
async fn test_tab_disambiguation(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // Adding an item with no ambiguity renders the tab without detail.
    let item1 = cx.new(|cx| {
        let mut item = TestItem::new(cx);
        item.tab_descriptions = Some(vec!["c", "b1/c", "a/b1/c"]);
        item
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item1.clone()), None, true, window, cx);
    });
    item1.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(0)));

    // Adding an item that creates ambiguity increases the level of detail on
    // both tabs.
    let item2 = cx.new_window_entity(|_window, cx| {
        let mut item = TestItem::new(cx);
        item.tab_descriptions = Some(vec!["c", "b2/c", "a/b2/c"]);
        item
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item2.clone()), None, true, window, cx);
    });
    item1.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(1)));
    item2.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(1)));

    // Adding an item that creates ambiguity increases the level of detail only
    // on the ambiguous tabs. In this case, the ambiguity can't be resolved so
    // we stop at the highest detail available.
    let item3 = cx.new(|cx| {
        let mut item = TestItem::new(cx);
        item.tab_descriptions = Some(vec!["c", "b2/c", "a/b2/c"]);
        item
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item3.clone()), None, true, window, cx);
    });
    item1.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(1)));
    item2.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(3)));
    item3.read_with(cx, |item, _| assert_eq!(item.tab_detail.get(), Some(3)));
}

#[gpui::test]
async fn test_tracking_active_path(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root1",
        json!({
            "one.txt": "",
            "two.txt": "",
        }),
    )
    .await;
    fs.insert_tree(
        "/root2",
        json!({
            "three.txt": "",
        }),
    )
    .await;

    let project = Project::test(fs, ["root1".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });

    let item1 = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "one.txt", cx)]));
    let item2 = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(2, "two.txt", cx)]));

    // Add an item to an empty pane
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item1), None, true, window, cx)
    });
    project.update(cx, |project, cx| {
        assert_eq!(
            project.active_entry(),
            project
                .entry_for_path(&(worktree_id, rel_path("one.txt")).into(), cx)
                .map(|e| e.id)
        );
    });
    assert_eq!(cx.window_title().as_deref(), Some("root1 — one.txt"));

    // Add a second item to a non-empty pane
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item2), None, true, window, cx)
    });
    assert_eq!(cx.window_title().as_deref(), Some("root1 — two.txt"));
    project.update(cx, |project, cx| {
        assert_eq!(
            project.active_entry(),
            project
                .entry_for_path(&(worktree_id, rel_path("two.txt")).into(), cx)
                .map(|e| e.id)
        );
    });

    // Close the active item
    pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(&Default::default(), window, cx)
    })
    .await
    .unwrap();
    assert_eq!(cx.window_title().as_deref(), Some("root1 — one.txt"));
    project.update(cx, |project, cx| {
        assert_eq!(
            project.active_entry(),
            project
                .entry_for_path(&(worktree_id, rel_path("one.txt")).into(), cx)
                .map(|e| e.id)
        );
    });

    // Add a project folder
    project
        .update(cx, |project, cx| {
            project.find_or_create_worktree("root2", true, cx)
        })
        .await
        .unwrap();
    assert_eq!(cx.window_title().as_deref(), Some("root1, root2 — one.txt"));

    // Remove a project folder
    project.update(cx, |project, cx| project.remove_worktree(worktree_id, cx));
    assert_eq!(cx.window_title().as_deref(), Some("root2 — one.txt"));
}

#[gpui::test]
async fn test_document_path_updates_with_active_item(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            "one.txt": "",
            "two.txt": "",
        }),
    )
    .await;

    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });

    let item1 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[new_test_project_item(
            1,
            "one.txt",
            worktree_id,
            cx,
        )])
    });
    let item2 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[new_test_project_item(
            2,
            "two.txt",
            worktree_id,
            cx,
        )])
    });

    // Initially no document path
    assert_eq!(cx.document_path(), None);

    // Add an item - document path should be set
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item1), None, true, window, cx)
    });
    assert_eq!(
        cx.document_path(),
        Some(std::path::PathBuf::from("root/one.txt"))
    );

    // Add a second item - document path should update
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item2), None, true, window, cx)
    });
    assert_eq!(
        cx.document_path(),
        Some(std::path::PathBuf::from("root/two.txt"))
    );

    // Close the active item - document path should revert to first item
    pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(&Default::default(), window, cx)
    })
    .await
    .unwrap();
    assert_eq!(
        cx.document_path(),
        Some(std::path::PathBuf::from("root/one.txt"))
    );

    // Close all items - document path should be cleared
    pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(&Default::default(), window, cx)
    })
    .await
    .unwrap();
    assert_eq!(cx.document_path(), None);
}

#[gpui::test]
async fn test_window_title_format_setting(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, ["root1".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "src/one.txt", cx)])
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx)
    });
    assert_eq!(cx.window_title().as_deref(), Some("root1 — one.txt"));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format =
                    Some("${projectName}${separator}${relativePath}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    // `${relativePath}` renders with the project's path style, which uses
    // `\` separators on Windows.
    let expected_relative_path = cx.update(|_, cx| {
        let path_style = project.read(cx).path_style(cx);
        rel_path("src/one.txt").display(path_style).to_string()
    });
    assert_eq!(
        cx.window_title().as_deref(),
        Some(format!("root1 — {expected_relative_path}").as_str())
    );

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.close_panel_on_toggle = Some(true);
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(
        cx.window_title().as_deref(),
        Some(format!("root1 — {expected_relative_path}").as_str())
    );

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_separator = Some(" | ".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(
        cx.window_title().as_deref(),
        Some(format!("root1 | {expected_relative_path}").as_str())
    );

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format =
                    Some("${projectName}${separator}${remoteHost}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1"));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some("${typoName}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 | one.txt"));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some("  ".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 | one.txt"));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some(" ${remoteHost}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 | one.txt"));
}

#[gpui::test]
async fn test_window_title_format_path_variables(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root1"), json!({ "src": { "one.txt": "" } }))
        .await;
    fs.insert_tree(path!("/root2"), json!({})).await;
    let project = Project::test(
        fs.clone(),
        [path!("/root1").as_ref(), path!("/root2").as_ref()],
        cx,
    )
    .await;
    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some(
                    "${appName}${separator}${projectName}${separator}${fileStem}${separator}${filePath}"
                        .to_string(),
                );
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("Wu — root1, root2"));

    let item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new_in_worktree(
            1,
            "src/one.txt",
            worktree_id,
            cx,
        )])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx)
    });
    cx.executor().run_until_parked();
    let expected_file_path = path!("/root1/src/one.txt");
    assert_eq!(
        cx.window_title().as_deref(),
        Some(format!("Wu — root1, root2 — one — {expected_file_path}").as_str())
    );
}

#[gpui::test]
async fn test_window_title_format_empty_project(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (_workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format = Some("${fileName}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("empty project"));
}

#[gpui::test]
async fn test_window_title_format_branch(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root1"), json!({ ".git": {}, "a.txt": "" }))
        .await;
    fs.set_branch_name(Path::new(path!("/root1/.git")), Some("main"));
    let project = Project::test(fs.clone(), [path!("/root1").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format =
                    Some("${projectName}${separator}${branch}${separator}${fileName}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 — main"));

    let item =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "a.txt", cx)]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx)
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 — main — a.txt"));

    fs.set_branch_name(Path::new(path!("/root1/.git")), Some("feature"));
    cx.executor().run_until_parked();
    assert_eq!(
        cx.window_title().as_deref(),
        Some("root1 — feature — a.txt")
    );

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.window_title_format =
                    Some("${projectName}${separator}${fileName}".to_string());
            })
        });
    });
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 — a.txt"));

    fs.set_branch_name(Path::new(path!("/root1/.git")), Some("other"));
    cx.executor().run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1 — a.txt"));
}

#[gpui::test]
async fn test_item_listeners_go_away_when_the_item_leaves_its_pane(cx: &mut TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let item = cx.new(TestItem::new);
    let listened = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, _| {
            workspace
                .item_subscriptions
                .get(&item.entity_id())
                .map(Vec::len)
        })
    };
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    for _ in 0..2 {
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(listened(cx), Some(3));

        pane.update_in(cx, |pane, window, cx| {
            pane.remove_item(item.entity_id(), false, false, window, cx)
        });
        cx.run_until_parked();
        assert_eq!(listened(cx), None);
    }
}

#[gpui::test]
async fn test_close_window(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "one": "" })).await;

    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // When there are no dirty items, there's nothing to do.
    let item1 = cx.new(TestItem::new);
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item1.clone()), None, true, window, cx)
    });
    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::CloseWindow, window, cx)
    });
    assert!(task.await.unwrap());

    // When there are dirty untitled items, prompt to save each one. If the user
    // cancels any prompt, then abort.
    let item2 = cx.new(|cx| TestItem::new(cx).with_dirty(true));
    let item3 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item2.clone()), None, true, window, cx);
        w.add_item_to_active_pane(Box::new(item3.clone()), None, true, window, cx);
    });
    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::CloseWindow, window, cx)
    });
    cx.executor().run_until_parked();
    cx.simulate_prompt_answer("Cancel"); // cancel save all
    cx.executor().run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(!task.await.unwrap());
}

#[gpui::test]
async fn test_multi_workspace_close_window_multiple_workspaces_cancel(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "one": "" })).await;

    let project_a = Project::test(fs.clone(), ["root".as_ref()], cx).await;
    let project_b = Project::test(fs, ["root".as_ref()], cx).await;
    let multi_workspace_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project_a.clone(), window, cx));
    cx.run_until_parked();

    multi_workspace_handle
        .update(cx, |mw, _window, cx| {
            mw.retain_active_workspace(cx);
        })
        .unwrap();

    let workspace_a = multi_workspace_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let workspace_b = multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.test_add_workspace(project_b, window, cx)
        })
        .unwrap();

    // Activate workspace A
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.activate(workspace_a.clone(), None, window, cx);
        })
        .unwrap();

    let cx = &mut VisualTestContext::from_window(multi_workspace_handle.into(), cx);

    // Workspace A has a clean item
    let item_a = cx.new(TestItem::new);
    workspace_a.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item_a.clone()), None, true, window, cx)
    });

    // Workspace B has a dirty item
    let item_b = cx.new(|cx| TestItem::new(cx).with_dirty(true));
    workspace_b.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item_b.clone()), None, true, window, cx)
    });

    // Verify workspace A is active
    multi_workspace_handle
        .read_with(cx, |mw, _| {
            assert_eq!(mw.workspace(), &workspace_a);
        })
        .unwrap();

    // Dispatch CloseWindow — workspace A will pass, workspace B will prompt
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.close_window(&CloseWindow, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    // Workspace B should now be active since it has dirty items that need attention
    multi_workspace_handle
        .read_with(cx, |mw, _| {
            assert_eq!(
                mw.workspace(),
                &workspace_b,
                "workspace B should be activated when it prompts"
            );
        })
        .unwrap();

    // User cancels the save prompt from workspace B
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();

    // Window should still exist because workspace B's close was cancelled
    assert!(
        multi_workspace_handle.update(cx, |_, _, _| ()).is_ok(),
        "window should still exist after cancelling one workspace's close"
    );
}

#[gpui::test]
async fn test_remove_workspace_prompts_for_unsaved_changes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "one": "" })).await;

    let project_a = Project::test(fs.clone(), ["root".as_ref()], cx).await;
    let project_b = Project::test(fs.clone(), ["root".as_ref()], cx).await;
    let multi_workspace_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project_a.clone(), window, cx));
    cx.run_until_parked();

    multi_workspace_handle
        .update(cx, |mw, _window, cx| mw.retain_active_workspace(cx))
        .unwrap();

    let workspace_a = multi_workspace_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let workspace_b = multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.test_add_workspace(project_b, window, cx)
        })
        .unwrap();

    // Activate workspace A.
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.activate(workspace_a.clone(), None, window, cx);
        })
        .unwrap();

    let cx = &mut VisualTestContext::from_window(multi_workspace_handle.into(), cx);

    // Workspace B has a dirty item.
    let item_b = cx.new(|cx| TestItem::new(cx).with_dirty(true));
    workspace_b.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item_b.clone()), None, true, window, cx)
    });

    // Try to remove workspace B. It should prompt because of the dirty item.
    let remove_task = multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.remove(
                [workspace_b.clone()],
                RemovalIntent::CloseProject,
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    // The prompt should have activated workspace B.
    multi_workspace_handle
        .read_with(cx, |mw, _| {
            assert_eq!(
                mw.workspace(),
                &workspace_b,
                "workspace B should be active while prompting"
            );
        })
        .unwrap();

    // Cancel the prompt — user stays on workspace B.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    let removed = remove_task.await.unwrap();
    assert!(!removed, "removal should have been cancelled");

    multi_workspace_handle
        .read_with(cx, |mw, _cx| {
            assert_eq!(
                mw.workspace(),
                &workspace_b,
                "user should stay on workspace B after cancelling"
            );
            assert_eq!(mw.workspaces().count(), 2, "both workspaces should remain");
        })
        .unwrap();

    // Try again. This time accept the prompt.
    let remove_task = multi_workspace_handle
        .update(cx, |mw, window, cx| {
            // First switch back to A.
            mw.activate(workspace_a.clone(), None, window, cx);
            mw.remove(
                [workspace_b.clone()],
                RemovalIntent::CloseProject,
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();

    // Accept the save prompt.
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    let removed = remove_task.await.unwrap();
    assert!(removed, "removal should have succeeded");

    // Should be back on workspace A, and B should be gone.
    multi_workspace_handle
        .read_with(cx, |mw, _cx| {
            assert_eq!(
                mw.workspace(),
                &workspace_a,
                "should be back on workspace A after removing B"
            );
            assert_eq!(mw.workspaces().count(), 1, "only workspace A should remain");
        })
        .unwrap();
}

#[gpui::test]
async fn test_close_window_with_worktrees_hot_exits(cx: &mut TestAppContext) {
    init_test(cx);

    // Register TestItem as a serializable item
    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "one": "" })).await;

    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // When there are dirty untitled items, but they can serialize, then there is no prompt.
    let item1 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    let item2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item1.clone()), None, true, window, cx);
        w.add_item_to_active_pane(Box::new(item2.clone()), None, true, window, cx);
    });
    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::CloseWindow, window, cx)
    });
    assert!(task.await.unwrap());
}

// See https://github.com/zed-industries/zed/issues/55726.
//
// macOS only: on Linux/Windows, closing the last window sets
// `save_last_workspace`, which preserves the session (same as `Quit`),
// so hot-exit is safe there.
#[cfg(target_os = "macos")]
#[gpui::test]
async fn test_close_window_without_worktrees_prompts(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::CloseWindow, window, cx)
    });
    cx.executor().run_until_parked();

    assert!(
        cx.has_pending_prompt(),
        "closing a no-folder workspace with a dirty serializable item should prompt, \
             since the workspace will not be reachable after close"
    );
    cx.simulate_prompt_answer("Don't Save");
    cx.executor().run_until_parked();

    assert!(task.await.unwrap());
}

#[cfg(target_os = "macos")]
#[gpui::test]
async fn test_cancelled_close_window_resets_removing(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    multi_workspace.update_in(cx, |mw, window, cx| {
        mw.close_window(&CloseWindow, window, cx);
    });
    cx.executor().run_until_parked();

    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.executor().run_until_parked();

    assert!(!workspace.read_with(cx, |workspace, _| workspace.removing));
    let remaining_windows = cx.update(|_window, cx| cx.windows().len());
    assert_eq!(remaining_windows, 1);
}

#[gpui::test]
async fn test_failed_close_window_resets_removing(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_save_error("simulated save failure")
            .with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    multi_workspace.update_in(cx, |mw, window, cx| {
        mw.close_window(&CloseWindow, window, cx);
    });
    cx.executor().run_until_parked();

    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save");
    cx.executor().run_until_parked();

    assert!(!workspace.read_with(cx, |workspace, _| workspace.removing));
    let remaining_windows = cx.update(|_window, cx| cx.windows().len());
    assert_eq!(remaining_windows, 1);
}

#[gpui::test]
async fn test_quit_without_worktrees_hot_exits(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::Quit, window, cx)
    });
    cx.executor().run_until_parked();

    assert!(
        !cx.has_pending_prompt(),
        "quitting should hot-exit silently; the session restore on next \
             launch will bring the dirty buffer back"
    );
    assert!(task.await.unwrap());
}

// See https://github.com/zed-industries/zed/issues/55726.
#[gpui::test]
async fn test_replace_window_without_worktrees_prompts(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::ReplaceWindow, window, cx)
    });
    cx.executor().run_until_parked();

    assert!(
        cx.has_pending_prompt(),
        "replacing a workspace with a dirty serializable item should prompt, \
             since the workspace will be detached afterwards"
    );
    cx.simulate_prompt_answer("Don't Save");
    cx.executor().run_until_parked();

    assert!(task.await.unwrap());
}

#[gpui::test]
async fn test_replace_window_with_worktrees_hot_exits(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "one": "" })).await;

    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_serialize(|| Some(Task::ready(Ok(()))))
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::ReplaceWindow, window, cx)
    });
    cx.executor().run_until_parked();

    assert!(
        !cx.has_pending_prompt(),
        "replacing a workspace with folder paths should hot-exit silently; \
             the buffer is recoverable by reopening the project"
    );
    assert!(task.await.unwrap());
}

#[gpui::test]
async fn test_close_window_with_failing_serialize_prompts(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item = cx.new(|cx| {
        TestItem::new(cx).with_dirty(true).with_serialize(|| {
            Some(Task::ready(Err(anyhow::anyhow!(
                "FOREIGN KEY constraint failed"
            ))))
        })
    });
    workspace.update_in(cx, |w, window, cx| {
        w.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    let task = workspace.update_in(cx, |w, window, cx| {
        w.prepare_to_close(CloseIntent::CloseWindow, window, cx)
    });
    cx.executor().run_until_parked();

    // The failing serialization must not short-circuit the close; a
    // save/discard prompt must be shown for the dirty scratch item.
    assert!(
        cx.has_pending_prompt(),
        "a save/discard prompt should be shown for the dirty scratch item \
             when its serialization fails"
    );
    cx.simulate_prompt_answer("Don't Save");
    cx.executor().run_until_parked();

    // Preparing to close succeeds, even though serialization failed.
    assert!(task.await.unwrap());
}

#[gpui::test]
async fn test_close_pane_items(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let item1 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_project_items(&[dirty_project_item(1, "1.txt", cx)])
    });
    let item2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_conflict(true)
            .with_project_items(&[dirty_project_item(2, "2.txt", cx)])
    });
    let item3 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_conflict(true)
            .with_project_items(&[dirty_project_item(3, "3.txt", cx)])
    });
    let item4 = cx.new(|cx| {
        TestItem::new(cx).with_dirty(true).with_project_items(&[{
            let project_item = TestProjectItem::new_untitled(cx);
            project_item.update(cx, |project_item, _| project_item.is_dirty = true);
            project_item
        }])
    });
    let pane = workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item1.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(Box::new(item2.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(Box::new(item3.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(Box::new(item4.clone()), None, true, window, cx);
        workspace.active_pane().clone()
    });

    let close_items = pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(1, true, true, window, cx);
        assert_eq!(pane.active_item().unwrap().item_id(), item2.item_id());
        let item1_id = item1.item_id();
        let item3_id = item3.item_id();
        let item4_id = item4.item_id();
        pane.close_items(window, cx, SaveIntent::Close, &move |id| {
            [item1_id, item3_id, item4_id].contains(&id)
        })
    });
    cx.executor().run_until_parked();

    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Save all");

    cx.executor().run_until_parked();

    // Item 1 is saved. There's a prompt to save item 3.
    pane.update(cx, |pane, cx| {
        assert_eq!(item1.read(cx).save_count, 1);
        assert_eq!(item1.read(cx).save_as_count, 0);
        assert_eq!(item1.read(cx).reload_count, 0);
        assert_eq!(pane.items_len(), 3);
        assert_eq!(pane.active_item().unwrap().item_id(), item3.item_id());
    });
    assert!(cx.has_pending_prompt());

    // Cancel saving item 3.
    cx.simulate_prompt_answer("Discard Edits");
    cx.executor().run_until_parked();

    // Item 3 is reloaded. There's a prompt to save item 4.
    pane.update(cx, |pane, cx| {
        assert_eq!(item3.read(cx).save_count, 0);
        assert_eq!(item3.read(cx).save_as_count, 0);
        assert_eq!(item3.read(cx).reload_count, 1);
        assert_eq!(pane.items_len(), 2);
        assert_eq!(pane.active_item().unwrap().item_id(), item4.item_id());
    });

    // There's a prompt for a path for item 4.
    cx.simulate_new_path_selection(|_| Some(Default::default()));
    close_items.await.unwrap();

    // The requested items are closed.
    pane.update(cx, |pane, cx| {
        assert_eq!(item4.read(cx).save_count, 1);
        assert_eq!(item4.read(cx).save_as_count, 1);
        assert_eq!(item4.read(cx).reload_count, 0);
        assert_eq!(pane.items_len(), 1);
        assert_eq!(pane.active_item().unwrap().item_id(), item2.item_id());
    });
}

#[gpui::test]
async fn test_prompting_to_save_only_on_last_item_for_entry(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Create several workspace items with single project entries, and two
    // workspace items with multiple project entries.
    let single_entry_items = (0..=4)
        .map(|project_entry_id| {
            cx.new(|cx| {
                TestItem::new(cx)
                    .with_dirty(true)
                    .with_project_items(&[dirty_project_item(
                        project_entry_id,
                        &format!("{project_entry_id}.txt"),
                        cx,
                    )])
            })
        })
        .collect::<Vec<_>>();
    let item_2_3 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_buffer_kind(ItemBufferKind::Multibuffer)
            .with_project_items(&[
                single_entry_items[2].read(cx).project_items[0].clone(),
                single_entry_items[3].read(cx).project_items[0].clone(),
            ])
    });
    let item_3_4 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_buffer_kind(ItemBufferKind::Multibuffer)
            .with_project_items(&[
                single_entry_items[3].read(cx).project_items[0].clone(),
                single_entry_items[4].read(cx).project_items[0].clone(),
            ])
    });

    // Create two panes that contain the following project entries:
    //   left pane:
    //     multi-entry items:   (2, 3)
    //     single-entry items:  0, 2, 3, 4
    //   right pane:
    //     single-entry items:  4, 1
    //     multi-entry items:   (3, 4)
    let (left_pane, right_pane) = workspace.update_in(cx, |workspace, window, cx| {
        let left_pane = workspace.active_pane().clone();
        workspace.add_item_to_active_pane(Box::new(item_2_3.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(
            single_entry_items[0].boxed_clone(),
            None,
            true,
            window,
            cx,
        );
        workspace.add_item_to_active_pane(
            single_entry_items[2].boxed_clone(),
            None,
            true,
            window,
            cx,
        );
        workspace.add_item_to_active_pane(
            single_entry_items[3].boxed_clone(),
            None,
            true,
            window,
            cx,
        );
        workspace.add_item_to_active_pane(
            single_entry_items[4].boxed_clone(),
            None,
            true,
            window,
            cx,
        );

        let right_pane =
            workspace.split_and_clone(left_pane.clone(), SplitDirection::Right, window, cx);

        let boxed_clone = single_entry_items[1].boxed_clone();
        let right_pane = window.spawn(cx, async move |cx| {
            right_pane.await.inspect(|right_pane| {
                right_pane
                    .update_in(cx, |pane, window, cx| {
                        pane.add_item(boxed_clone, true, true, None, window, cx);
                        pane.add_item(Box::new(item_3_4.clone()), true, true, None, window, cx);
                    })
                    .unwrap();
            })
        });

        (left_pane, right_pane)
    });
    let right_pane = right_pane.await.unwrap();
    cx.focus(&right_pane);

    let close = right_pane.update_in(cx, |pane, window, cx| {
        pane.close_all_items(&CloseAllItems::default(), window, cx)
            .unwrap()
    });
    cx.executor().run_until_parked();

    let msg = cx.pending_prompt().unwrap().0;
    assert!(msg.contains("1.txt"));
    assert!(!msg.contains("2.txt"));
    assert!(!msg.contains("3.txt"));
    assert!(!msg.contains("4.txt"));

    // With best-effort close, cancelling item 1 keeps it open but items 4
    // and (3,4) still close since their entries exist in left pane.
    cx.simulate_prompt_answer("Cancel");
    close.await;

    right_pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 1);
    });

    // Remove item 3 from left pane, making (2,3) the only item with entry 3.
    left_pane
        .update_in(cx, |left_pane, window, cx| {
            left_pane.close_item_by_id(
                single_entry_items[3].entity_id(),
                SaveIntent::Skip,
                window,
                cx,
            )
        })
        .await
        .unwrap();

    let close = left_pane.update_in(cx, |pane, window, cx| {
        pane.close_all_items(&CloseAllItems::default(), window, cx)
            .unwrap()
    });
    cx.executor().run_until_parked();

    let details = cx.pending_prompt().unwrap().1;
    assert!(details.contains("0.txt"));
    assert!(details.contains("3.txt"));
    assert!(details.contains("4.txt"));
    // Ideally 2.txt wouldn't appear since entry 2 still exists in item 2.
    // But we can only save whole items, so saving (2,3) for entry 3 includes 2.
    // assert!(!details.contains("2.txt"));

    cx.simulate_prompt_answer("Save all");
    cx.executor().run_until_parked();
    close.await;

    left_pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 0);
    });
}

#[gpui::test]
async fn test_autosave(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    let item =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)]));
    let item_id = item.entity_id();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    // Autosave on window change.
    item.update(cx, |item, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnWindowChange);
            })
        });
        item.is_dirty = true;
    });

    // Deactivating the window saves the file.
    cx.deactivate_window();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 1));

    // Re-activating the window doesn't save the file.
    cx.update(|window, _| window.activate_window());
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 1));

    // Autosave on focus change.
    item.update_in(cx, |item, window, cx| {
        cx.focus_self(window);
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnFocusChange);
            })
        });
        item.is_dirty = true;
    });
    // Focus leaving the item (via window deactivation) saves the file.
    // Deferred autosaves are flushed when focus lands elsewhere (pane, panel)
    // or when the window is deactivated.
    cx.deactivate_window();
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 2));
    cx.update(|window, _| window.activate_window());

    // Deactivating the window still saves the file.
    item.update_in(cx, |item, window, cx| {
        cx.focus_self(window);
        item.is_dirty = true;
    });
    cx.deactivate_window();
    item.update(cx, |item, _| assert_eq!(item.save_count, 3));

    // Autosave after delay.
    item.update(cx, |item, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::AfterDelay {
                    milliseconds: 500.into(),
                });
            })
        });
        item.is_dirty = true;
        cx.emit(ItemEvent::Edit);
    });

    // Delay hasn't fully expired, so the file is still dirty and unsaved.
    cx.executor().advance_clock(Duration::from_millis(250));
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 3));

    // After delay expires, the file is saved.
    cx.executor().advance_clock(Duration::from_millis(250));
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 4));

    // Autosave after delay, should save earlier than delay if tab is closed
    item.update(cx, |item, cx| {
        item.is_dirty = true;
        cx.emit(ItemEvent::Edit);
    });
    cx.executor().advance_clock(Duration::from_millis(250));
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 4));

    // // Ensure auto save with delay saves the item on close, even if the timer hasn't yet run out.
    pane.update_in(cx, |pane, window, cx| {
        pane.close_items(window, cx, SaveIntent::Close, &move |id| id == item_id)
    })
    .await
    .unwrap();
    assert!(!cx.has_pending_prompt());
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 5));

    // Add the item again, ensuring autosave is prevented if the underlying file has been deleted.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });
    item.update_in(cx, |item, _window, cx| {
        item.is_dirty = true;
        for project_item in &mut item.project_items {
            project_item.update(cx, |project_item, _| project_item.is_dirty = true);
        }
    });
    cx.run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 5));

    // Autosave on focus change, ensuring closing the tab counts as such.
    item.update(cx, |item, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnFocusChange);
            })
        });
        item.is_dirty = true;
        for project_item in &mut item.project_items {
            project_item.update(cx, |project_item, _| project_item.is_dirty = true);
        }
    });

    pane.update_in(cx, |pane, window, cx| {
        pane.close_items(window, cx, SaveIntent::Close, &move |id| id == item_id)
    })
    .await
    .unwrap();
    assert!(!cx.has_pending_prompt());
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 6));

    // Add the item again, ensuring autosave is prevented if the underlying file has been deleted.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });
    item.update_in(cx, |item, window, cx| {
        item.project_items[0].update(cx, |item, _| {
            item.entry_id = None;
        });
        item.is_dirty = true;
        window.blur(cx);
    });
    cx.run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 6));

    // Ensure autosave is prevented for deleted files also when closing the buffer.
    let _close_items = pane.update_in(cx, |pane, window, cx| {
        pane.close_items(window, cx, SaveIntent::Close, &move |id| id == item_id)
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 6));
}

#[gpui::test]
async fn test_autosave_on_focus_change_in_multibuffer(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Create a multibuffer-like item with two child focus handles,
    // simulating individual buffer editors within a multibuffer.
    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
            .with_child_focus_handles(2, cx)
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    // Set autosave to OnFocusChange and focus the first child handle,
    // simulating the user's cursor being inside one of the multibuffer's excerpts.
    item.update_in(cx, |item, window, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnFocusChange);
            })
        });
        item.is_dirty = true;
        window.focus(&item.child_focus_handles[0], cx);
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 0));

    // Moving focus from one child to another within the same item should
    // NOT trigger autosave — focus is still within the item's focus hierarchy.
    item.update_in(cx, |item, window, cx| {
        window.focus(&item.child_focus_handles[1], cx);
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 0,
            "Switching focus between children within the same item should not autosave"
        );
    });

    // Focus leaving the item saves the file. This is the core regression scenario:
    // with `on_blur`, this would NOT trigger because `on_blur` only fires when
    // the item's own focus handle is the leaf that lost focus. In a multibuffer,
    // the leaf is always a child focus handle, so `on_blur` never detected
    // focus leaving the item.
    //
    // With deferred saves, the save happens when focus lands on a pane/panel or
    // the window deactivates.
    cx.deactivate_window();
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 1,
            "Window deactivation should trigger autosave when focus was on a child of the item"
        );
    });
    cx.update(|window, _| window.activate_window());

    // Deactivating the window should also trigger autosave when a child of
    // the multibuffer item currently owns focus.
    item.update_in(cx, |item, window, cx| {
        item.is_dirty = true;
        window.focus(&item.child_focus_handles[0], cx);
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| assert_eq!(item.save_count, 1));

    cx.deactivate_window();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 2,
            "Deactivating window should trigger autosave when focus was on a child"
        );
    });
}

#[gpui::test]
async fn test_autosave_deferred_for_modals(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let item =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)]));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    item.update_in(cx, |item, window, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnFocusChange);
            })
        });
        item.is_dirty = true;
        cx.focus_self(window);
    });
    cx.executor().run_until_parked();

    // Opening a modal moves focus away from the item, but autosave should be
    // deferred until focus lands on a pane or panel (not saved immediately).
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 0,
            "Opening a modal should NOT immediately trigger autosave"
        );
    });

    // If focus returns to the same item (modal dismissed), the deferred save
    // should be skipped.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.modal_layer.update(cx, |modal, cx| {
            modal.hide_modal(window, cx);
        });
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 0,
            "Returning focus to the same item should skip deferred save"
        );
    });

    // Open modal again with a dirty item.
    item.update_in(cx, |item, window, cx| {
        item.is_dirty = true;
        cx.focus_self(window);
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(item.save_count, 0, "Modal open should not trigger save");
    });

    // Window deactivation should flush deferred saves.
    cx.deactivate_window();
    cx.executor().run_until_parked();
    item.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 1,
            "Window deactivation should flush deferred saves"
        );
    });
}

#[gpui::test]
async fn test_autosave_deferred_until_pane_focus(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let item1 =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)]));
    let item2 =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(2, "2.txt", cx)]));

    let pane = workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item1.clone()), None, false, window, cx);
        workspace.add_item_to_active_pane(Box::new(item2.clone()), None, false, window, cx);
        workspace.active_pane().clone()
    });
    // Ensure added_to_pane is called for both items (sets up focus handlers)
    cx.executor().run_until_parked();

    // Activate item1 (at index 0) and focus it.
    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(0, true, true, window, cx);
    });
    cx.executor().run_until_parked();

    // Set up OnFocusChange autosave and make item1 dirty.
    item1.update(cx, |item, cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.workspace.autosave = Some(AutosaveSetting::OnFocusChange);
            })
        });
        item.is_dirty = true;
    });
    cx.executor().run_until_parked();

    // Activate item2 via the pane - this should trigger autosave of item1.
    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(1, true, true, window, cx);
    });
    cx.executor().run_until_parked();

    item1.read_with(cx, |item, _| {
        assert_eq!(
            item.save_count, 1,
            "Switching to another item should trigger deferred save of the previous item"
        );
    });
}

#[gpui::test]
async fn test_pane_navigation(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let item =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)]));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let toolbar = pane.read_with(cx, |pane, _| pane.toolbar().clone());
    let toolbar_notify_count = Rc::new(RefCell::new(0));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
        let toolbar_notification_count = toolbar_notify_count.clone();
        cx.observe_in(&toolbar, window, move |_, _, _, _| {
            *toolbar_notification_count.borrow_mut() += 1
        })
        .detach();
    });

    pane.read_with(cx, |pane, _| {
        assert!(!pane.can_navigate_backward());
        assert!(!pane.can_navigate_forward());
    });

    item.update_in(cx, |item, _, cx| {
        item.set_state("one".to_string(), cx);
    });

    // Toolbar must be notified to re-render the navigation buttons
    assert_eq!(*toolbar_notify_count.borrow(), 1);

    pane.read_with(cx, |pane, _| {
        assert!(pane.can_navigate_backward());
        assert!(!pane.can_navigate_forward());
    });

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.go_back(pane.downgrade(), window, cx)
        })
        .await
        .unwrap();

    assert_eq!(*toolbar_notify_count.borrow(), 2);
    pane.read_with(cx, |pane, _| {
        assert!(!pane.can_navigate_backward());
        assert!(pane.can_navigate_forward());
    });
}

/// Tests that the navigation history deduplicates entries for the same item.
///
/// When navigating back and forth between items (e.g., A -> B -> A -> B -> A -> B -> C),
/// the navigation history deduplicates by keeping only the most recent visit to each item,
/// resulting in [A, B, C] instead of [A, B, A, B, A, B, C]. This ensures that Go Back (Ctrl-O)
/// navigates through unique items efficiently: C -> B -> A, rather than bouncing between
/// repeated entries: C -> B -> A -> B -> A -> B -> A.
///
/// This behavior prevents the navigation history from growing unnecessarily large and provides
/// a better user experience by eliminating redundant navigation steps when jumping between files.
#[gpui::test]
async fn test_navigation_history_deduplication(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let item_a =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "a.txt", cx)]));
    let item_b =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(2, "b.txt", cx)]));
    let item_c =
        cx.new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(3, "c.txt", cx)]));

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_a.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(Box::new(item_b.clone()), None, true, window, cx);
        workspace.add_item_to_active_pane(Box::new(item_c.clone()), None, true, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_a, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_b, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_a, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_b, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_a, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_b, false, false, window, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_item(&item_c, false, false, window, cx);
    });
    cx.run_until_parked();

    let backward_count = pane.read_with(cx, |pane, cx| {
        let mut count = 0;
        pane.nav_history().for_each_entry(cx, &mut |_, _| {
            count += 1;
        });
        count
    });
    assert!(
        backward_count <= 4,
        "Should have at most 4 entries, got {}",
        backward_count
    );

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.go_back(pane.downgrade(), window, cx)
        })
        .await
        .unwrap();

    let active_item = workspace.read_with(cx, |workspace, cx| {
        workspace.active_item(cx).unwrap().item_id()
    });
    assert_eq!(
        active_item,
        item_b.entity_id(),
        "After first go_back, should be at item B"
    );

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.go_back(pane.downgrade(), window, cx)
        })
        .await
        .unwrap();

    let active_item = workspace.read_with(cx, |workspace, cx| {
        workspace.active_item(cx).unwrap().item_id()
    });
    assert_eq!(
        active_item,
        item_a.entity_id(),
        "After second go_back, should be at item A"
    );

    pane.read_with(cx, |pane, _| {
        assert!(pane.can_navigate_forward(), "Should be able to go forward");
    });
}

#[gpui::test]
async fn test_clear_navigation_history_clears_persisted_recent_paths(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/src"), json!({ "a.txt": "" })).await;
    let project = Project::test(fs, [path!("/src").as_ref()], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update(cx, |workspace, cx| {
        workspace
            .persisted_recent_navigation_history
            .push(PathBuf::from(path!("/src/a.txt")));
        workspace.last_active_project_path = Some(ProjectPath {
            worktree_id: WorktreeId::from_usize(1),
            path: rel_path("a.txt").into(),
        });
        assert_eq!(workspace.recent_navigation_history(None, cx).len(), 1);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.clear_navigation_history(window, cx);
        assert!(workspace.persisted_recent_navigation_history.is_empty());
        assert!(workspace.last_active_project_path.is_none());
        assert!(workspace.recent_navigation_history(None, cx).is_empty());
    });
}

#[gpui::test]
async fn test_activate_last_pane(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    workspace.update_in(cx, |workspace, window, cx| {
        let first_item = cx.new(|cx| {
            TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
        });
        workspace.add_item_to_active_pane(Box::new(first_item), None, true, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
    });

    let (first_pane_id, target_last_pane_id) = workspace.update(cx, |workspace, _cx| {
        let panes = workspace.center.panes();
        assert!(panes.len() >= 2);
        (
            panes.first().expect("at least one pane").entity_id(),
            panes.last().expect("at least one pane").entity_id(),
        )
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.activate_pane_at_index(&ActivatePane(0), window, cx);
    });
    workspace.update(cx, |workspace, _| {
        assert_eq!(workspace.active_pane().entity_id(), first_pane_id);
        assert_ne!(workspace.active_pane().entity_id(), target_last_pane_id);
    });

    cx.dispatch_action(ActivateLastPane);

    workspace.update(cx, |workspace, _| {
        assert_eq!(workspace.active_pane().entity_id(), target_last_pane_id);
    });
}

#[gpui::test]
async fn test_reset_pane_sizes(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    // A horizontal split of three panes whose last child is itself a vertical
    // split, so equalizing has to recurse into the nested axis.
    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(|cx| {
            TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "1.txt", cx)])
        });
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Down,
            window,
            cx,
        );
    });

    let nested_axis = |workspace: &Workspace| {
        let Member::Axis(top) = &workspace.center.root else {
            panic!("expected the center to be a split axis");
        };
        let nested = top
            .members
            .iter()
            .find_map(|member| match member {
                Member::Axis(axis) => Some(axis.clone()),
                Member::Pane(_) => None,
            })
            .expect("expected a nested split axis");
        (top.clone(), nested)
    };

    // Skew every axis away from uniform sizes.
    workspace.update(cx, |workspace, _| {
        let (top, nested) = nested_axis(workspace);
        *top.flexes.lock() = vec![1.6, 0.7, 0.7];
        *nested.flexes.lock() = vec![1.3, 0.7];
    });

    cx.run_until_parked();
    cx.dispatch_action(ResetPaneSizes);

    workspace.update(cx, |workspace, _| {
        let (top, nested) = nested_axis(workspace);
        assert_eq!(*top.flexes.lock(), vec![1.0; top.members.len()]);
        assert_eq!(*nested.flexes.lock(), vec![1.0; nested.members.len()]);
    });
}

#[gpui::test]
async fn test_toggle_docks_and_panels(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);

        workspace
            .right_dock()
            .update(cx, |right_dock, cx| right_dock.set_open(true, window, cx));

        panel
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    pane.update_in(cx, |pane, window, cx| {
        let item = cx.new(TestItem::new);
        pane.add_item(Box::new(item), true, true, None, window, cx);
    });

    // Transfer focus from center to panel
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(!panel.is_zoomed(window, cx));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Transfer focus from panel to center
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(!panel.is_zoomed(window, cx));
        assert!(!panel.read(cx).focus_handle(cx).contains_focused(window, cx));
        assert!(pane.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Close the dock
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.right_dock().read(cx).is_open());
        assert!(!panel.is_zoomed(window, cx));
        assert!(!panel.read(cx).focus_handle(cx).contains_focused(window, cx));
        assert!(pane.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Open the dock
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(!panel.is_zoomed(window, cx));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Focus and zoom panel
    panel.update_in(cx, |panel, window, cx| {
        cx.focus_self(window);
        panel.set_zoomed(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Transfer focus to the center closes the dock
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(!panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Transferring focus back to the panel keeps it zoomed
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Close the dock while it is zoomed
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(workspace.zoomed.is_none());
        assert!(!panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Opening the dock, when it's zoomed, retains focus
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(workspace.zoomed.is_some());
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Unzoom and close the panel, zoom the active pane.
    panel.update_in(cx, |panel, window, cx| panel.set_zoomed(false, window, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx)
    });
    pane.update_in(cx, |pane, window, cx| {
        pane.toggle_zoom(&Default::default(), window, cx)
    });

    // Opening a dock unzooms the pane.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_dock(DockPosition::Right, window, cx)
    });
    workspace.update_in(cx, |workspace, window, cx| {
        let pane = pane.read(cx);
        assert!(!pane.is_zoomed());
        assert!(!pane.focus_handle(cx).is_focused(window));
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(workspace.zoomed.is_none());
    });
}

#[gpui::test]
async fn test_panel_activation_and_region_navigation_focus_activation_handle(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new_with_activation_child(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    let activation_focus_handle = workspace.update_in(cx, |_workspace, window, cx| {
        let activation_focus_handle = panel
            .read(cx)
            .activation_focus_handle
            .clone()
            .expect("test panel should have an activation child");
        assert!(activation_focus_handle.is_focused(window));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
        activation_focus_handle
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.active_pane().focus_handle(cx).focus(window, cx);
        workspace.move_part_focus(true, window, cx);
    });
    workspace.update_in(cx, |_workspace, window, _cx| {
        assert!(activation_focus_handle.is_focused(window));
    });
}

#[gpui::test]
async fn test_close_panel_on_toggle(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    pane.update_in(cx, |pane, window, cx| {
        let item = cx.new(TestItem::new);
        pane.add_item(Box::new(item), true, true, None, window, cx);
    });

    // Enable close_panel_on_toggle
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_panel_on_toggle = Some(true);
        });
    });

    // Panel starts closed. Toggling should open and focus it.
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.right_dock().read(cx).is_open());
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Dock should be open after toggling from center"
        );
        assert!(
            panel.read(cx).focus_handle(cx).contains_focused(window, cx),
            "Panel should be focused after toggling from center"
        );
    });

    // Panel is open and focused. Toggling should close the panel and
    // return focus to the center.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            !workspace.right_dock().read(cx).is_open(),
            "Dock should be closed after toggling from focused panel"
        );
        assert!(
            !panel.read(cx).focus_handle(cx).contains_focused(window, cx),
            "Panel should not be focused after toggling from focused panel"
        );
    });

    // Open the dock and focus something else so the panel is open but not
    // focused. Toggling should focus the panel (not close it).
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .right_dock()
            .update(cx, |dock, cx| dock.set_open(true, window, cx));
        window.focus(&pane.read(cx).focus_handle(cx), cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(!panel.read(cx).focus_handle(cx).contains_focused(window, cx));
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Dock should remain open when toggling focuses an open-but-unfocused panel"
        );
        assert!(
            panel.read(cx).focus_handle(cx).contains_focused(window, cx),
            "Panel should be focused after toggling an open-but-unfocused panel"
        );
    });

    // Now disable the setting and verify the original behavior: toggling
    // from a focused panel moves focus to center but leaves the dock open.
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_panel_on_toggle = Some(false);
        });
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Dock should remain open when setting is disabled"
        );
        assert!(
            !panel.read(cx).focus_handle(cx).contains_focused(window, cx),
            "Panel should not be focused after toggling with setting disabled"
        );
    });
}

#[gpui::test]
async fn test_pane_zoom_in_out(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let pane = workspace.update_in(cx, |workspace, _window, _cx| {
        workspace.active_pane().clone()
    });

    // Add an item to the pane so it can be zoomed
    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(TestItem::new);
        workspace.add_item(pane.clone(), Box::new(item), None, true, true, window, cx);
    });

    // Initially not zoomed
    workspace.update_in(cx, |workspace, _window, cx| {
        assert!(!pane.read(cx).is_zoomed(), "Pane starts unzoomed");
        assert!(
            workspace.zoomed.is_none(),
            "Workspace should track no zoomed pane"
        );
        assert!(pane.read(cx).items_len() > 0, "Pane should have items");
    });

    // Zoom In
    pane.update_in(cx, |pane, window, cx| {
        pane.zoom_in(&crate::ZoomIn, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            pane.read(cx).is_zoomed(),
            "Pane should be zoomed after ZoomIn"
        );
        assert!(
            workspace.zoomed.is_some(),
            "Workspace should track the zoomed pane"
        );
        assert!(
            pane.read(cx).focus_handle(cx).contains_focused(window, cx),
            "ZoomIn should focus the pane"
        );
    });

    // Zoom In again is a no-op
    pane.update_in(cx, |pane, window, cx| {
        pane.zoom_in(&crate::ZoomIn, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(pane.read(cx).is_zoomed(), "Second ZoomIn keeps pane zoomed");
        assert!(
            workspace.zoomed.is_some(),
            "Workspace still tracks zoomed pane"
        );
        assert!(
            pane.read(cx).focus_handle(cx).contains_focused(window, cx),
            "Pane remains focused after repeated ZoomIn"
        );
    });

    // Zoom Out
    pane.update_in(cx, |pane, window, cx| {
        pane.zoom_out(&crate::ZoomOut, window, cx);
    });

    workspace.update_in(cx, |workspace, _window, cx| {
        assert!(
            !pane.read(cx).is_zoomed(),
            "Pane should unzoom after ZoomOut"
        );
        assert!(
            workspace.zoomed.is_none(),
            "Workspace clears zoom tracking after ZoomOut"
        );
    });

    // Zoom Out again is a no-op
    pane.update_in(cx, |pane, window, cx| {
        pane.zoom_out(&crate::ZoomOut, window, cx);
    });

    workspace.update_in(cx, |workspace, _window, cx| {
        assert!(
            !pane.read(cx).is_zoomed(),
            "Second ZoomOut keeps pane unzoomed"
        );
        assert!(
            workspace.zoomed.is_none(),
            "Workspace remains without zoomed pane"
        );
    });
}

#[gpui::test]
async fn test_toggle_editor_zoom(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let pane_a = workspace.update_in(cx, |workspace, _window, _cx| {
        workspace.active_pane().clone()
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(TestItem::new);
        workspace.add_item(pane_a.clone(), Box::new(item), None, true, true, window, cx);
    });

    let pane_b = split_pane(cx, &workspace);
    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(TestItem::new);
        workspace.add_item(pane_b.clone(), Box::new(item), None, true, true, window, cx);
    });

    // Toggle editor zoom maximizes the active pane
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_editor_zoom(&ToggleEditorZoom, window, cx);
        assert!(workspace.is_pane_maximized());
        assert_eq!(
            workspace.maximized_pane.as_ref().and_then(|w| w.upgrade()),
            Some(pane_b.clone()),
        );
    });

    // Toggle again un-maximizes
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_editor_zoom(&ToggleEditorZoom, window, cx);
        assert!(!workspace.is_pane_maximized());
    });

    // Toggle editor zoom while zoomed: should unzoom then maximize
    pane_b.update_in(cx, |pane, window, cx| {
        pane.zoom_in(&ZoomIn, window, cx);
    });
    workspace.update_in(cx, |_workspace, _window, cx| {
        assert!(pane_b.read(cx).is_zoomed());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_editor_zoom(&ToggleEditorZoom, window, cx);
        assert!(!pane_b.read(cx).is_zoomed());
        assert!(workspace.zoomed.is_none());
        assert!(workspace.is_pane_maximized());
    });

    // Un-maximize for next test
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_editor_zoom(&ToggleEditorZoom, window, cx);
    });

    // Maximized pane cleared when it is removed
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_editor_zoom(&ToggleEditorZoom, window, cx);
        assert!(workspace.is_pane_maximized());
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.remove_pane(pane_b.clone(), None, window, cx);
        assert!(!workspace.is_pane_maximized());
    });
}

#[gpui::test]
async fn test_toggle_all_docks(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        // Open two docks
        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);

        left_dock.update(cx, |dock, cx| dock.set_open(true, window, cx));
        right_dock.update(cx, |dock, cx| dock.set_open(true, window, cx));

        assert!(left_dock.read(cx).is_open());
        assert!(right_dock.read(cx).is_open());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Toggle all docks - should close both
        workspace.toggle_all_docks(&ToggleAllDocks, window, cx);

        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);
        assert!(!left_dock.read(cx).is_open());
        assert!(!right_dock.read(cx).is_open());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Toggle again - should reopen both
        workspace.toggle_all_docks(&ToggleAllDocks, window, cx);

        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);
        assert!(left_dock.read(cx).is_open());
        assert!(right_dock.read(cx).is_open());
    });
}

#[gpui::test]
async fn test_toggle_all_with_manual_close(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    workspace.update_in(cx, |workspace, window, cx| {
        // Open two docks
        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);

        left_dock.update(cx, |dock, cx| dock.set_open(true, window, cx));
        right_dock.update(cx, |dock, cx| dock.set_open(true, window, cx));

        assert!(left_dock.read(cx).is_open());
        assert!(right_dock.read(cx).is_open());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Close them manually
        workspace.toggle_dock(DockPosition::Left, window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);

        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);
        assert!(!left_dock.read(cx).is_open());
        assert!(!right_dock.read(cx).is_open());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Toggle all docks - only last closed (right dock) should reopen
        workspace.toggle_all_docks(&ToggleAllDocks, window, cx);

        let left_dock = workspace.dock_at_position(DockPosition::Left);
        let right_dock = workspace.dock_at_position(DockPosition::Right);
        assert!(!left_dock.read(cx).is_open());
        assert!(right_dock.read(cx).is_open());
    });
}

#[gpui::test]
async fn test_opening_a_dock_skips_a_turned_off_panel(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    workspace.update_in(cx, |workspace, window, cx| {
        let first = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
        let second = cx.new(|cx| TestPanel::new(DockPosition::Left, 101, cx));
        workspace.add_panel(first.clone(), window, cx);
        workspace.add_panel(second.clone(), window, cx);
        let dock = workspace.left_dock().clone();
        dock.update(cx, |dock, cx| {
            let second_index = dock
                .panels()
                .position(|panel| panel.panel_id() == second.panel_id())
                .expect("panels were added");
            dock.activate_panel(second_index, window, cx);
        });
        second.update(cx, |panel, _| panel.enabled = false);

        workspace.toggle_dock(DockPosition::Left, window, cx);
        let visible = dock.read(cx).visible_panel().map(|panel| panel.panel_id());
        assert_eq!(visible, Some(first.panel_id()));
    });
}

#[gpui::test]
async fn test_toggle_all_docks_after_dock_move(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    // Open two docks (left and right) with one panel each
    let (left_panel, right_panel) = workspace.update_in(cx, |workspace, window, cx| {
        let left_panel = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
        workspace.add_panel(left_panel.clone(), window, cx);

        let right_panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 101, cx));
        workspace.add_panel(right_panel.clone(), window, cx);

        workspace.toggle_dock(DockPosition::Left, window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);

        // Verify initial state
        assert!(
            workspace.left_dock().read(cx).is_open(),
            "Left dock should be open"
        );
        assert_eq!(
            workspace
                .left_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            left_panel.panel_id(),
            "Left panel should be visible in left dock"
        );
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Right dock should be open"
        );
        assert_eq!(
            workspace
                .right_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            right_panel.panel_id(),
            "Right panel should be visible in right dock"
        );
        assert!(
            !workspace.bottom_dock().read(cx).is_open(),
            "Bottom dock should be closed"
        );

        (left_panel, right_panel)
    });

    // Focus the left panel and move it to the next position (bottom dock)
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx); // Focus left panel
        assert!(
            left_panel.read(cx).focus_handle(cx).is_focused(window),
            "Left panel should be focused"
        );
    });

    cx.dispatch_action(MoveFocusedPanelToNextPosition);

    // Verify the left panel has moved to the bottom dock, and the bottom dock is now open
    workspace.update(cx, |workspace, cx| {
        assert!(
            !workspace.left_dock().read(cx).is_open(),
            "Left dock should be closed"
        );
        assert!(
            workspace.bottom_dock().read(cx).is_open(),
            "Bottom dock should now be open"
        );
        assert_eq!(
            left_panel.read(cx).position,
            DockPosition::Bottom,
            "Left panel should now be in the bottom dock"
        );
        assert_eq!(
            workspace
                .bottom_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            left_panel.panel_id(),
            "Left panel should be the visible panel in the bottom dock"
        );
    });

    // Toggle all docks off
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_all_docks(&ToggleAllDocks, window, cx);
        assert!(
            !workspace.left_dock().read(cx).is_open(),
            "Left dock should be closed"
        );
        assert!(
            !workspace.right_dock().read(cx).is_open(),
            "Right dock should be closed"
        );
        assert!(
            !workspace.bottom_dock().read(cx).is_open(),
            "Bottom dock should be closed"
        );
    });

    // Toggle all docks back on and verify positions are restored
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_all_docks(&ToggleAllDocks, window, cx);
        assert!(
            !workspace.left_dock().read(cx).is_open(),
            "Left dock should remain closed"
        );
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Right dock should remain open"
        );
        assert!(
            workspace.bottom_dock().read(cx).is_open(),
            "Bottom dock should remain open"
        );
        assert_eq!(
            left_panel.read(cx).position,
            DockPosition::Bottom,
            "Left panel should remain in the bottom dock"
        );
        assert_eq!(
            right_panel.read(cx).position,
            DockPosition::Right,
            "Right panel should remain in the right dock"
        );
        assert_eq!(
            workspace
                .bottom_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            left_panel.panel_id(),
            "Left panel should be the visible panel in the right dock"
        );
    });
}

#[gpui::test]
async fn test_join_pane_into_next(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Let's arrange the panes like this:
    //
    // +-----------------------+
    // |         top           |
    // +------+--------+-------+
    // | left | center | right |
    // +------+--------+-------+
    // |        bottom         |
    // +-----------------------+

    let top_item = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "top.txt", cx)]));
    let bottom_item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(2, "bottom.txt", cx)])
    });
    let left_item = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(3, "left.txt", cx)]));
    let right_item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(4, "right.txt", cx)])
    });
    let center_item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(5, "center.txt", cx)])
    });

    let top_pane_id = workspace.update_in(cx, |workspace, window, cx| {
        let top_pane_id = workspace.active_pane().entity_id();
        workspace.add_item_to_active_pane(Box::new(top_item.clone()), None, false, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Down,
            window,
            cx,
        );
        top_pane_id
    });
    let bottom_pane_id = workspace.update_in(cx, |workspace, window, cx| {
        let bottom_pane_id = workspace.active_pane().entity_id();
        workspace.add_item_to_active_pane(Box::new(bottom_item.clone()), None, false, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Up,
            window,
            cx,
        );
        bottom_pane_id
    });
    let left_pane_id = workspace.update_in(cx, |workspace, window, cx| {
        let left_pane_id = workspace.active_pane().entity_id();
        workspace.add_item_to_active_pane(Box::new(left_item.clone()), None, false, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );
        left_pane_id
    });
    let right_pane_id = workspace.update_in(cx, |workspace, window, cx| {
        let right_pane_id = workspace.active_pane().entity_id();
        workspace.add_item_to_active_pane(Box::new(right_item.clone()), None, false, window, cx);
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Left,
            window,
            cx,
        );
        right_pane_id
    });
    let center_pane_id = workspace.update_in(cx, |workspace, window, cx| {
        let center_pane_id = workspace.active_pane().entity_id();
        workspace.add_item_to_active_pane(Box::new(center_item.clone()), None, false, window, cx);
        center_pane_id
    });
    cx.executor().run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(center_pane_id, workspace.active_pane().entity_id());

        // Join into next from center pane into right
        workspace.join_pane_into_next(workspace.active_pane().clone(), window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let active_pane = workspace.active_pane();
        assert_eq!(right_pane_id, active_pane.entity_id());
        assert_eq!(2, active_pane.read(cx).items_len());
        let item_ids_in_pane =
            HashSet::from_iter(active_pane.read(cx).items().map(|item| item.item_id()));
        assert!(item_ids_in_pane.contains(&center_item.item_id()));
        assert!(item_ids_in_pane.contains(&right_item.item_id()));

        // Join into next from right pane into bottom
        workspace.join_pane_into_next(workspace.active_pane().clone(), window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let active_pane = workspace.active_pane();
        assert_eq!(bottom_pane_id, active_pane.entity_id());
        assert_eq!(3, active_pane.read(cx).items_len());
        let item_ids_in_pane =
            HashSet::from_iter(active_pane.read(cx).items().map(|item| item.item_id()));
        assert!(item_ids_in_pane.contains(&center_item.item_id()));
        assert!(item_ids_in_pane.contains(&right_item.item_id()));
        assert!(item_ids_in_pane.contains(&bottom_item.item_id()));

        // Join into next from bottom pane into left
        workspace.join_pane_into_next(workspace.active_pane().clone(), window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let active_pane = workspace.active_pane();
        assert_eq!(left_pane_id, active_pane.entity_id());
        assert_eq!(4, active_pane.read(cx).items_len());
        let item_ids_in_pane =
            HashSet::from_iter(active_pane.read(cx).items().map(|item| item.item_id()));
        assert!(item_ids_in_pane.contains(&center_item.item_id()));
        assert!(item_ids_in_pane.contains(&right_item.item_id()));
        assert!(item_ids_in_pane.contains(&bottom_item.item_id()));
        assert!(item_ids_in_pane.contains(&left_item.item_id()));

        // Join into next from left pane into top
        workspace.join_pane_into_next(workspace.active_pane().clone(), window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let active_pane = workspace.active_pane();
        assert_eq!(top_pane_id, active_pane.entity_id());
        assert_eq!(5, active_pane.read(cx).items_len());
        let item_ids_in_pane =
            HashSet::from_iter(active_pane.read(cx).items().map(|item| item.item_id()));
        assert!(item_ids_in_pane.contains(&center_item.item_id()));
        assert!(item_ids_in_pane.contains(&right_item.item_id()));
        assert!(item_ids_in_pane.contains(&bottom_item.item_id()));
        assert!(item_ids_in_pane.contains(&left_item.item_id()));
        assert!(item_ids_in_pane.contains(&top_item.item_id()));

        // Single pane left: no-op
        workspace.join_pane_into_next(workspace.active_pane().clone(), window, cx)
    });

    workspace.update(cx, |workspace, _cx| {
        let active_pane = workspace.active_pane();
        assert_eq!(top_pane_id, active_pane.entity_id());
    });
}

fn add_an_item_to_active_pane(
    cx: &mut VisualTestContext,
    workspace: &Entity<Workspace>,
    item_id: u64,
) -> Entity<TestItem> {
    let item = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(
            item_id,
            "item{item_id}.txt",
            cx,
        )])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, false, window, cx);
    });
    item
}

fn split_pane(cx: &mut VisualTestContext, workspace: &Entity<Workspace>) -> Entity<Pane> {
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        )
    })
}

fn render_center_group(
    workspace: &Workspace,
    window: &mut Window,
    cx: &mut App,
) -> pane_group::PaneRenderResult {
    workspace.center.root.render(
        0,
        None,
        None,
        &PaneRenderContext {
            active_pane: &workspace.active_pane,
            app_state: &workspace.app_state,
            project: &workspace.project,
            workspace: &workspace.weak_self,
        },
        window,
        cx,
    )
}

#[gpui::test]
async fn test_active_pane_decorations_follow_window_focus(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Decorations are only painted for splits, so a second pane is needed.
    add_an_item_to_active_pane(cx, &workspace, 1);
    let second_pane = split_pane(cx, &workspace);
    add_an_item_to_active_pane(cx, &workspace, 2);

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Left, 0, cx));
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(workspace.active_pane(), &second_pane);
        let result = render_center_group(workspace, window, cx);
        assert!(result.contains_active_pane);
        assert_eq!(
            result.decorated_pane_ix,
            Some(1),
            "the active pane should be decorated while it has focus"
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |_, window, cx| {
        assert!(panel.focus_handle(cx).is_focused(window));
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(workspace.active_pane(), &second_pane);
        let result = render_center_group(workspace, window, cx);
        assert!(result.contains_active_pane);
        assert_eq!(
            result.decorated_pane_ix, None,
            "an unfocused group should not decorate its active pane"
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let focus_handle = workspace.active_pane().read(cx).focus_handle(cx);
        window.focus(&focus_handle, cx);
    });
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        let result = render_center_group(workspace, window, cx);
        assert_eq!(result.decorated_pane_ix, Some(1));
    });
}

#[gpui::test]
async fn test_centered_layout_with_zoomed_pane(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    add_an_item_to_active_pane(cx, &workspace, 1);
    let second_pane = split_pane(cx, &workspace);
    add_an_item_to_active_pane(cx, &workspace, 2);

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_centered_layout(&ToggleCenteredLayout, window, cx);
    });
    cx.run_until_parked();

    assert_eq!(
        zoomed_padding_bounds(cx),
        (None, None),
        "nothing is zoomed, so the zoom overlay should not be padded"
    );

    second_pane.update_in(cx, |pane, window, cx| pane.zoom_in(&ZoomIn, window, cx));
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.zoomed,
            Some(second_pane.downgrade().into()),
            "the pane should be zoomed"
        );
        assert_eq!(
            workspace.center.panes().len(),
            2,
            "the split should survive the zoom"
        );
    });

    assert_zoomed_pane_is_padded(cx);

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_centered_layout(&ToggleCenteredLayout, window, cx);
    });
    cx.run_until_parked();

    assert_eq!(
        zoomed_padding_bounds(cx),
        (None, None),
        "turning the centered layout off should remove the padding"
    );

    workspace.read_with(cx, |workspace, _| {
        assert_eq!(
            workspace.zoomed,
            Some(second_pane.downgrade().into()),
            "the pane should stay zoomed while toggling the centered layout"
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_centered_layout(&ToggleCenteredLayout, window, cx);
    });
    cx.run_until_parked();

    assert_zoomed_pane_is_padded(cx);
}

#[gpui::test]
async fn test_centered_layout_with_zoomed_dock(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    add_an_item_to_active_pane(cx, &workspace, 1);
    let panel = workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_centered_layout(&ToggleCenteredLayout, window, cx);
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);
        panel
    });
    cx.run_until_parked();

    panel.update(cx, |_, cx| cx.emit(PanelEvent::ZoomIn));
    cx.run_until_parked();

    workspace.read_with(cx, |workspace, _| {
        assert!(workspace.centered_layout);
        assert_eq!(workspace.zoomed, Some(panel.to_any().downgrade()));
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
    });
    assert_eq!(
        zoomed_padding_bounds(cx),
        (None, None),
        "a zoomed dock should not receive centered layout padding"
    );
}

fn zoomed_padding_bounds(
    cx: &mut VisualTestContext,
) -> (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>) {
    (
        cx.debug_bounds("zoomed_centered_layout_left_padding"),
        cx.debug_bounds("zoomed_centered_layout_right_padding"),
    )
}

fn assert_zoomed_pane_is_padded(cx: &mut VisualTestContext) {
    let (Some(left), Some(right)) = zoomed_padding_bounds(cx) else {
        panic!("a centered zoomed pane should have padding on both sides");
    };
    let content = cx
        .debug_bounds("zoomed_centered_layout_content")
        .expect("a centered zoomed pane should render its content");
    assert!(left.size.width > px(0.));
    assert_eq!(
        left.size.width, right.size.width,
        "the zoomed pane should be horizontally centered"
    );
    assert!(content.size.width > px(0.));
    assert!(
        left.right() <= content.left() && content.right() <= right.left(),
        "the zoomed pane should sit between the paddings: left {left:?}, content {content:?}, right {right:?}"
    );
}

#[gpui::test]
async fn test_join_all_panes(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, None, cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    add_an_item_to_active_pane(cx, &workspace, 1);
    split_pane(cx, &workspace);
    add_an_item_to_active_pane(cx, &workspace, 2);
    split_pane(cx, &workspace); // empty pane
    split_pane(cx, &workspace);
    let last_item = add_an_item_to_active_pane(cx, &workspace, 3);

    cx.executor().run_until_parked();

    workspace.update(cx, |workspace, cx| {
        let num_panes = workspace.panes().len();
        let num_items_in_current_pane = workspace.active_pane().read(cx).items().count();
        let active_item = workspace
            .active_pane()
            .read(cx)
            .active_item()
            .expect("item is in focus");

        assert_eq!(num_panes, 4);
        assert_eq!(num_items_in_current_pane, 1);
        assert_eq!(active_item.item_id(), last_item.item_id());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.join_all_panes(window, cx);
    });

    workspace.update(cx, |workspace, cx| {
        let num_panes = workspace.panes().len();
        let num_items_in_current_pane = workspace.active_pane().read(cx).items().count();
        let active_item = workspace
            .active_pane()
            .read(cx)
            .active_item()
            .expect("item is in focus");

        assert_eq!(num_panes, 1);
        assert_eq!(num_items_in_current_pane, 3);
        assert_eq!(active_item.item_id(), last_item.item_id());
    });
}

#[gpui::test]
async fn test_flexible_dock_sizing(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    workspace.update(cx, |workspace, _cx| {
        workspace.set_random_database_id();
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);

        let right_dock = workspace.right_dock().clone();
        right_dock.update(cx, |dock, cx| {
            dock.set_panel_size_state(
                &panel,
                dock::PanelSizeState {
                    size: None,
                    flex: Some(1.0),
                },
                cx,
            );
        });
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(|cx| {
            TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "one.txt", cx)])
        });
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx);
        workspace.bounds.size.width = px(1920.);

        let dock = workspace.right_dock().read(cx);
        let initial_width = workspace
            .dock_size(&dock, window, cx)
            .expect("flexible dock should have an initial width");

        assert_eq!(initial_width, px(960.));
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );

        let center_column_count = workspace.center.full_height_column_count();
        assert_eq!(center_column_count, 2);

        let dock = workspace.right_dock().read(cx);
        assert_eq!(workspace.dock_size(&dock, window, cx).unwrap(), px(640.));

        workspace.bounds.size.width = px(2400.);

        let dock = workspace.right_dock().read(cx);
        assert_eq!(workspace.dock_size(&dock, window, cx).unwrap(), px(800.));
    });
}

#[gpui::test]
async fn test_clamp_panel_size_only_skips_flexible_width(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update_in(cx, |workspace, window, cx| {
        let bottom_panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Bottom, 100, cx));
        let right_panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Right, 100, cx));
        workspace.add_panel(bottom_panel.clone(), window, cx);
        workspace.add_panel(right_panel.clone(), window, cx);

        let max_size = px(200.);
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.clamp_panel_size(max_size, window, cx);
            assert_eq!(
                dock.stored_panel_size_state(&bottom_panel)
                    .and_then(|state| state.size),
                Some(max_size - dock::RESIZE_HANDLE_SIZE)
            );
        });
        workspace.right_dock().update(cx, |dock, cx| {
            dock.clamp_panel_size(max_size, window, cx);
            assert_eq!(
                dock.stored_panel_size_state(&right_panel)
                    .and_then(|state| state.size),
                None
            );
        });
    });
}

#[gpui::test]
async fn test_dock_resize_follows_the_pointer_past_the_activity_bar(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let set_activity_bar = |show: bool, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings.activity_bar.get_or_insert_default().show = Some(show);
                });
            });
        });
    };

    set_activity_bar(true, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bounds.origin.x = px(10.);
        let bar = activity_bar::bar_width(window, cx);
        assert_eq!(
            workspace.left_dock_size_at(px(10.) + bar + px(300.), window, cx),
            px(300.)
        );
    });

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.activity_bar.get_or_insert_default().position =
                    Some(settings::ActivityBarPosition::Right);
            });
        });
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bounds = Bounds::new(point(px(10.), px(0.)), size(px(1000.), px(600.)));
        let bar = activity_bar::bar_width(window, cx);
        assert_eq!(workspace.left_dock_size_at(px(310.), window, cx), px(300.));
        assert_eq!(
            workspace.right_dock_size_at(px(1010.) - bar - px(300.), window, cx),
            px(300.)
        );
    });

    set_activity_bar(false, cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bounds = Bounds::new(point(px(10.), px(0.)), size(px(1000.), px(600.)));
        assert_eq!(workspace.left_dock_size_at(px(310.), window, cx), px(300.));
        assert_eq!(workspace.right_dock_size_at(px(710.), window, cx), px(300.));
    });
}

#[gpui::test]
async fn test_activity_bar_follows_the_ui_font_size_unless_set(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let project = Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (_multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    cx.update(|window, cx| {
        window.set_rem_size(px(20.));
        assert_eq!(activity_bar::bar_width(window, cx), px(25. + 24.));
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.activity_bar.get_or_insert_default().icon_size =
                    Some(settings::ActivityBarIconSize(30.));
            });
        });
        assert_eq!(activity_bar::bar_width(window, cx), px(30. + 24.));
    });
}

#[gpui::test]
async fn test_panel_size_state_persistence(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    // Fixed-width panel: pixel size is persisted to KVP and restored on re-add.
    {
        let project = Project::test(fs.clone(), [], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

        workspace.update(cx, |workspace, _cx| {
            workspace.set_random_database_id();
            workspace.bounds.size.width = px(800.);
        });

        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let panel = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
            workspace.add_panel(panel.clone(), window, cx);
            workspace.toggle_dock(DockPosition::Left, window, cx);
            panel
        });

        workspace.update_in(cx, |workspace, window, cx| {
            workspace.resize_left_dock(px(350.), window, cx);
        });

        cx.run_until_parked();

        let persisted = workspace.read_with(cx, |workspace, cx| {
            workspace.persisted_panel_size_state(TestPanel::panel_key(), cx)
        });
        assert_eq!(
            persisted.and_then(|s| s.size),
            Some(px(350.)),
            "fixed-width panel size should be persisted to KVP"
        );

        // Remove the panel and re-add a fresh instance with the same key.
        // The new instance should have its size state restored from KVP.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.remove_panel(&panel, window, cx);
        });

        workspace.update_in(cx, |workspace, window, cx| {
            let new_panel = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
            workspace.add_panel(new_panel, window, cx);

            let left_dock = workspace.left_dock().read(cx);
            let size_state = left_dock
                .panel::<TestPanel>()
                .and_then(|p| left_dock.stored_panel_size_state(&p));
            assert_eq!(
                size_state.and_then(|s| s.size),
                Some(px(350.)),
                "re-added fixed-width panel should restore persisted size from KVP"
            );
        });
    }

    // Flexible panel: both pixel size and ratio are persisted and restored.
    {
        let project = Project::test(fs.clone(), [], cx).await;
        let (multi_workspace, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
        let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

        workspace.update(cx, |workspace, _cx| {
            workspace.set_random_database_id();
            workspace.bounds.size.width = px(800.);
        });

        let panel = workspace.update_in(cx, |workspace, window, cx| {
            let item = cx.new(|cx| {
                TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "one.txt", cx)])
            });
            workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx);

            let panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Right, 100, cx));
            workspace.add_panel(panel.clone(), window, cx);
            workspace.toggle_dock(DockPosition::Right, window, cx);
            panel
        });

        workspace.update_in(cx, |workspace, window, cx| {
            workspace.resize_right_dock(px(300.), window, cx);
        });

        cx.run_until_parked();

        let persisted = workspace
            .read_with(cx, |workspace, cx| {
                workspace.persisted_panel_size_state(TestPanel::panel_key(), cx)
            })
            .expect("flexible panel state should be persisted to KVP");
        assert_eq!(
            persisted.size, None,
            "flexible panel should not persist a redundant pixel size"
        );
        let original_ratio = persisted.flex.expect("panel's flex should be persisted");

        // Remove the panel and re-add: both size and ratio should be restored.
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.remove_panel(&panel, window, cx);
        });

        workspace.update_in(cx, |workspace, window, cx| {
            let new_panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Right, 100, cx));
            workspace.add_panel(new_panel, window, cx);

            let right_dock = workspace.right_dock().read(cx);
            let size_state = right_dock
                .panel::<TestPanel>()
                .and_then(|p| right_dock.stored_panel_size_state(&p))
                .expect("re-added flexible panel should have restored size state from KVP");
            assert_eq!(
                size_state.size, None,
                "re-added flexible panel should not have a persisted pixel size"
            );
            assert_eq!(
                size_state.flex,
                Some(original_ratio),
                "re-added flexible panel should restore persisted flex"
            );
        });
    }
}

#[gpui::test]
async fn test_default_size_change_resets_saved_size(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs.clone(), [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    workspace.update(cx, |workspace, _cx| {
        workspace.set_random_database_id();
        workspace.bounds.size.width = px(800.);
    });

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Left, window, cx);
        panel
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.resize_left_dock(px(350.), window, cx);
    });

    cx.run_until_parked();

    let dock_size = workspace.read_with(cx, |workspace, cx| {
        workspace
            .left_dock()
            .read(cx)
            .panel::<TestPanel>()
            .and_then(|panel| {
                workspace
                    .left_dock()
                    .read(cx)
                    .stored_panel_size_state(&panel)
            })
            .and_then(|s| s.size)
    });
    assert_eq!(dock_size, Some(px(350.)));

    panel.update(cx, |panel, cx| {
        panel.default_size = px(500.);
        cx.update_global::<SettingsStore, _>(|_, _| {});
    });

    cx.run_until_parked();

    let dock_size = workspace.read_with(cx, |workspace, cx| {
        workspace
            .left_dock()
            .read(cx)
            .panel::<TestPanel>()
            .and_then(|panel| {
                workspace
                    .left_dock()
                    .read(cx)
                    .stored_panel_size_state(&panel)
            })
            .and_then(|s| s.size)
    });
    assert_eq!(
        dock_size, None,
        "saved size should be cleared after default_size changes"
    );
}

#[gpui::test]
async fn test_reset_all_panel_sizes_in_dock(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.resize_all_panels_in_dock = Some(vec![settings::DockPosition::Left]);
        });
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());

    let (first_panel, second_panel) = workspace.update_in(cx, |workspace, window, cx| {
        let first_panel = cx.new(|cx| {
            let mut panel = TestPanel::new(DockPosition::Left, 100, cx);
            panel.default_size = px(350.);
            panel
        });
        let second_panel = cx.new(|cx| {
            let mut panel = TestPanel::new(DockPosition::Left, 200, cx);
            panel.default_size = px(500.);
            panel
        });
        workspace.add_panel(first_panel.clone(), window, cx);
        workspace.add_panel(second_panel.clone(), window, cx);
        workspace.left_dock().update(cx, |dock, cx| {
            dock.activate_panel(0, window, cx);
            dock.set_open(true, window, cx);
        });
        workspace.resize_left_dock(px(400.), window, cx);
        (first_panel, second_panel)
    });

    cx.dispatch_action(ResetOpenDocksSize);

    workspace.update_in(cx, |workspace, window, cx| {
        let dock = workspace.left_dock().read(cx);
        let first_panel_size = dock.stored_panel_size(&first_panel, window, cx);
        let second_panel_size = dock.stored_panel_size(&second_panel, window, cx);

        assert_eq!(first_panel_size, Some(px(350.)));
        assert_eq!(second_panel_size, Some(px(350.)));
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.left_dock().update(cx, |dock, cx| {
            dock.activate_panel(1, window, cx);
        });
        workspace.resize_left_dock(px(450.), window, cx);
    });
    cx.dispatch_action(ResetOpenDocksSize);

    workspace.update_in(cx, |workspace, window, cx| {
        let dock = workspace.left_dock().read(cx);
        let first_panel_size = dock.stored_panel_size(&first_panel, window, cx);
        let second_panel_size = dock.stored_panel_size(&second_panel, window, cx);

        assert_eq!(first_panel_size, Some(px(500.)));
        assert_eq!(second_panel_size, Some(px(500.)));
    });

    first_panel.update(cx, |panel, _| panel.flexible = true);
    second_panel.update(cx, |panel, _| panel.flexible = true);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.resize_left_dock(px(350.), window, cx);
        workspace.left_dock().update(cx, |dock, cx| {
            dock.reset_panel_sizes(window, cx);
        });
        let dock = workspace.left_dock().read(cx);
        let first_panel_flex = dock
            .stored_panel_size_state(&first_panel)
            .and_then(|state| state.flex);
        let second_panel_flex = dock
            .stored_panel_size_state(&second_panel)
            .and_then(|state| state.flex);

        assert_eq!(
            workspace.dock_size(&dock, window, cx),
            Some(workspace.bounds.size.width / 2.)
        );
        assert!(first_panel_flex.is_none());
        assert!(second_panel_flex.is_none());
    });

    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.resize_all_panels_in_dock = Some(Vec::new());
        });
    });
    workspace.update_in(cx, |workspace, window, cx| {
        first_panel.update(cx, |panel, _| panel.flexible = false);
        second_panel.update(cx, |panel, _| panel.flexible = false);
        workspace.left_dock().update(cx, |dock, cx| {
            dock.activate_panel(0, window, cx);
        });
        workspace.resize_left_dock(px(400.), window, cx);
        workspace.left_dock().update(cx, |dock, cx| {
            dock.reset_panel_sizes(window, cx);
        });

        let dock = workspace.left_dock().read(cx);
        let first_panel_size = dock.stored_panel_size(&first_panel, window, cx);
        let second_panel_size = dock.stored_panel_size(&second_panel, window, cx);

        assert_eq!(first_panel_size, Some(px(350.)));
        assert_eq!(second_panel_size, Some(px(500.)));
    });
}

#[gpui::test]
async fn test_reset_panel_mixed_modes(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.resize_all_panels_in_dock = Some(vec![settings::DockPosition::Left]);
        });
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());

    // Create 4 panels, 2 with fixed width and another 2 with flexible width
    // so that we can later confirm that updating a flexible width panel
    // only affects other flexible panels, and the same with fixed width
    // panels.
    let (fixed_panel_a, fixed_panel_b, flexible_panel_a, flexible_panel_b) =
        workspace.update_in(cx, |workspace, window, cx| {
            let fixed_panel_a = cx.new(|cx| {
                let mut panel = TestPanel::new(DockPosition::Left, 100, cx);
                panel.default_size = px(350.);
                panel
            });

            let fixed_panel_b = cx.new(|cx| {
                let mut panel = TestPanel::new(DockPosition::Left, 200, cx);
                panel.default_size = px(375.);
                panel
            });

            let flexible_panel_a =
                cx.new(|cx| TestPanel::new_flexible(DockPosition::Left, 300, cx));

            let flexible_panel_b =
                cx.new(|cx| TestPanel::new_flexible(DockPosition::Left, 400, cx));

            workspace.add_panel(fixed_panel_a.clone(), window, cx);
            workspace.add_panel(fixed_panel_b.clone(), window, cx);
            workspace.add_panel(flexible_panel_a.clone(), window, cx);
            workspace.add_panel(flexible_panel_b.clone(), window, cx);

            (
                fixed_panel_a,
                fixed_panel_b,
                flexible_panel_a,
                flexible_panel_b,
            )
        });

    // We'll start by activating one of the flexible panels and ensuring
    // that resizing the dock will sync the state between the flexible
    // panels.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.left_dock().update(cx, |dock, cx| {
            dock.activate_panel(2, window, cx);
            dock.set_open(true, window, cx);
        });

        workspace.resize_left_dock(px(450.0), window, cx);

        let dock = workspace.left_dock().read(cx);
        let fixed_panel_a_size = dock.stored_panel_size(&fixed_panel_a, window, cx);
        let fixed_panel_b_size = dock.stored_panel_size(&fixed_panel_b, window, cx);
        let flexible_panel_a_flex = dock
            .stored_panel_size_state(&flexible_panel_a)
            .and_then(|state| state.flex);
        let flexible_panel_b_flex = dock
            .stored_panel_size_state(&flexible_panel_b)
            .and_then(|state| state.flex);

        assert_eq!(fixed_panel_a_size, Some(px(350.)));
        assert_eq!(fixed_panel_b_size, Some(px(375.)));
        assert!(flexible_panel_a_flex.is_some());
        assert_eq!(flexible_panel_a_flex, flexible_panel_b_flex);
    });

    // Resetting the active panel's size should continue syncing the state
    // between flexible width panels but not affect fixed width panels.
    cx.dispatch_action(ResetOpenDocksSize);

    workspace.update_in(cx, |workspace, window, cx| {
        let dock = workspace.left_dock().read(cx);
        let fixed_panel_a_size = dock.stored_panel_size(&fixed_panel_a, window, cx);
        let fixed_panel_b_size = dock.stored_panel_size(&fixed_panel_b, window, cx);
        let flexible_panel_a_flex = dock
            .stored_panel_size_state(&flexible_panel_a)
            .and_then(|state| state.flex);
        let flexible_panel_b_flex = dock
            .stored_panel_size_state(&flexible_panel_b)
            .and_then(|state| state.flex);

        assert_eq!(fixed_panel_a_size, Some(px(350.)));
        assert_eq!(fixed_panel_b_size, Some(px(375.)));
        assert_eq!(flexible_panel_a_flex, None);
        assert_eq!(flexible_panel_b_flex, None);
    });

    // Lastly, activate a fixed width panel and ensure that resetting its
    // size will affect all other fixed width panels.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.left_dock().update(cx, |dock, cx| {
            dock.activate_panel(0, window, cx);
        });

        workspace.resize_left_dock(px(450.), window, cx);
    });

    cx.dispatch_action(ResetOpenDocksSize);

    workspace.update_in(cx, |workspace, window, cx| {
        let dock = workspace.left_dock().read(cx);
        let fixed_panel_a_size = dock.stored_panel_size(&fixed_panel_a, window, cx);
        let fixed_panel_b_size = dock.stored_panel_size(&fixed_panel_b, window, cx);
        let flexible_panel_a_flex = dock
            .stored_panel_size_state(&flexible_panel_a)
            .and_then(|state| state.flex);
        let flexible_panel_b_flex = dock
            .stored_panel_size_state(&flexible_panel_b)
            .and_then(|state| state.flex);

        assert_eq!(fixed_panel_a_size, Some(px(350.)));
        assert_eq!(fixed_panel_b_size, Some(px(350.)));
        assert_eq!(flexible_panel_a_flex, None);
        assert_eq!(flexible_panel_b_flex, None);
    });
}

#[gpui::test]
async fn test_flexible_panel_left_dock_sizing(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    workspace.update(cx, |workspace, _cx| {
        workspace.bounds.size.width = px(900.);
    });

    // Step 1: Add a tab to the center pane then open a flexible panel in the left
    // dock. With one full-width center pane the default ratio is 0.5, so the panel
    // and the center pane each take half the workspace width.
    workspace.update_in(cx, |workspace, window, cx| {
        let item = cx.new(|cx| {
            TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "one.txt", cx)])
        });
        workspace.add_item_to_active_pane(Box::new(item), None, true, window, cx);

        let panel = cx.new(|cx| TestPanel::new_flexible(DockPosition::Left, 100, cx));
        workspace.add_panel(panel, window, cx);
        workspace.toggle_dock(DockPosition::Left, window, cx);

        let left_dock = workspace.left_dock().read(cx);
        let left_width = workspace
            .dock_size(&left_dock, window, cx)
            .expect("left dock should have an active panel");

        assert_eq!(
            left_width,
            workspace.bounds.size.width / 2.,
            "flexible left panel should split evenly with the center pane"
        );
    });

    // Step 2: Split the center pane left/right. The flexible panel is treated as one
    // average center column, so with two center columns it should take one third of
    // the workspace width.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Right,
            window,
            cx,
        );

        let left_dock = workspace.left_dock().read(cx);
        let left_width = workspace
            .dock_size(&left_dock, window, cx)
            .expect("left dock should still have an active panel after horizontal split");

        assert_eq!(
            left_width,
            workspace.bounds.size.width / 3.,
            "flexible left panel width should match the average center column width"
        );
    });

    // Step 3: Split the active center pane vertically (top/bottom). Vertical splits do
    // not change the number of center columns, so the flexible panel width stays the same.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(
            workspace.active_pane().clone(),
            SplitDirection::Down,
            window,
            cx,
        );

        let left_dock = workspace.left_dock().read(cx);
        let left_width = workspace
            .dock_size(&left_dock, window, cx)
            .expect("left dock should still have an active panel after vertical split");

        assert_eq!(
            left_width,
            workspace.bounds.size.width / 3.,
            "flexible left panel width should still match the average center column width"
        );
    });

    // Step 4: Open a fixed-width panel in the right dock. The right dock's default
    // size reduces the available width, so the flexible left panel keeps matching one
    // average center column within the remaining space.
    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 200, cx));
        workspace.add_panel(panel, window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);

        let right_dock = workspace.right_dock().read(cx);
        let right_width = workspace
            .dock_size(&right_dock, window, cx)
            .expect("right dock should have an active panel");

        let left_dock = workspace.left_dock().read(cx);
        let left_width = workspace
            .dock_size(&left_dock, window, cx)
            .expect("left dock should still have an active panel");

        let available_width = workspace.bounds.size.width - right_width;
        assert_eq!(
            left_width,
            available_width / 3.,
            "flexible left panel should keep matching one average center column"
        );
    });

    // Step 5: Toggle the right dock's panel to flexible. Now both docks use
    // column-equivalent flex sizing and the workspace width is divided among
    // left-flex, two center columns, and right-flex.
    workspace.update_in(cx, |workspace, window, cx| {
        let right_dock = workspace.right_dock().clone();
        let right_panel = right_dock
            .read(cx)
            .visible_panel()
            .expect("right dock should have a visible panel")
            .clone();
        workspace.toggle_dock_panel_flexible_size(&right_dock, right_panel.as_ref(), window, cx);

        let right_dock = right_dock.read(cx);
        let right_panel = right_dock
            .visible_panel()
            .expect("right dock should still have a visible panel");
        assert!(
            right_panel.has_flexible_size(window, cx),
            "right panel should now be flexible"
        );

        let right_size_state = right_dock
            .stored_panel_size_state(right_panel.as_ref())
            .expect("right panel should have a stored size state after toggling");
        let right_flex = right_size_state
            .flex
            .expect("right panel should have a flex value after toggling");

        let left_dock = workspace.left_dock().read(cx);
        let left_width = workspace
            .dock_size(&left_dock, window, cx)
            .expect("left dock should still have an active panel");
        let right_width = workspace
            .dock_size(&right_dock, window, cx)
            .expect("right dock should still have an active panel");

        let left_flex = workspace
            .default_dock_flex(DockPosition::Left)
            .expect("left dock should have a default flex");
        let center_column_count = workspace.center.full_height_column_count() as f32;

        let total_flex = left_flex + center_column_count + right_flex;
        let expected_left = left_flex / total_flex * workspace.bounds.size.width;
        let expected_right = right_flex / total_flex * workspace.bounds.size.width;
        assert_eq!(
            left_width, expected_left,
            "flexible left panel should share workspace width via flex ratios"
        );
        assert_eq!(
            right_width, expected_right,
            "flexible right panel should share workspace width via flex ratios"
        );
    });
}

struct TestModal(FocusHandle);

impl TestModal {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Self(cx.focus_handle())
    }
}

impl EventEmitter<DismissEvent> for TestModal {}

impl Focusable for TestModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl ModalView for TestModal {}

impl Render for TestModal {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<TestModal>) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}

// Registers its focus handle as a reopenable picker on construction, like a real
// `Picker` does, so the modal layer recognizes it by focus identity.
struct ReopenableTestModal(FocusHandle);

impl ReopenableTestModal {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        register_reopenable_picker(&focus_handle, cx);
        Self(focus_handle)
    }
}

impl EventEmitter<DismissEvent> for ReopenableTestModal {}

impl Focusable for ReopenableTestModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl ModalView for ReopenableTestModal {}

impl Render for ReopenableTestModal {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<ReopenableTestModal>,
    ) -> impl IntoElement {
        div().track_focus(&self.0)
    }
}

#[gpui::test]
async fn test_reopen_last_picker(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // A non-reopenable modal is dropped on dismissal and cannot be revealed.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    assert!(workspace.read_with(cx, |workspace, cx| {
        workspace.active_modal::<TestModal>(cx).is_some()
    }));
    workspace.update_in(cx, |workspace, window, cx| {
        let revealed = workspace.modal_layer.update(cx, |modal_layer, cx| {
            modal_layer.hide_modal(window, cx);
            modal_layer.reveal_stashed_modal(window, cx)
        });
        assert!(!revealed, "a non-reopenable modal should not be revealable");
    });

    // A reopenable modal is stashed on dismissal and revealed as the *same*
    // entity, so its prior state is preserved exactly.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, ReopenableTestModal::new);
    });
    cx.executor().run_until_parked();
    let original_id = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_modal::<ReopenableTestModal>(cx)
            .unwrap()
            .entity_id()
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .modal_layer
            .update(cx, |modal_layer, cx| modal_layer.hide_modal(window, cx));
    });
    cx.executor().run_until_parked();
    assert!(workspace.read_with(cx, |workspace, cx| {
        workspace.active_modal::<ReopenableTestModal>(cx).is_none()
    }));
    workspace.update_in(cx, |workspace, window, cx| {
        let revealed = workspace.modal_layer.update(cx, |modal_layer, cx| {
            modal_layer.reveal_stashed_modal(window, cx)
        });
        assert!(revealed, "a reopenable modal should be revealable");
    });
    cx.executor().run_until_parked();
    let revealed_id = workspace.read_with(cx, |workspace, cx| {
        workspace
            .active_modal::<ReopenableTestModal>(cx)
            .unwrap()
            .entity_id()
    });
    assert_eq!(
        original_id, revealed_id,
        "reveal should restore the same modal entity rather than building a new one"
    );

    workspace.update_in(cx, |workspace, window, cx| {
        let revealed = workspace.modal_layer.update(cx, |modal_layer, cx| {
            modal_layer.reveal_stashed_modal(window, cx)
        });
        assert!(!revealed, "reveal should be a no-op while a modal is open");
    });

    // A non-reopenable modal must not discard the stash, which is what lets the
    // command palette be used to trigger the reopen.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .modal_layer
            .update(cx, |modal_layer, cx| modal_layer.hide_modal(window, cx));
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        let revealed = workspace.modal_layer.update(cx, |modal_layer, cx| {
            modal_layer.hide_modal(window, cx);
            modal_layer.reveal_stashed_modal(window, cx)
        });
        assert!(
            revealed,
            "a non-reopenable modal must not discard the stash"
        );
    });
    cx.executor().run_until_parked();

    // Reopen triggered from within a modal that dismisses asynchronously and
    // dispatches the action in the same cycle, as the command palette does.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .modal_layer
            .update(cx, |modal_layer, cx| modal_layer.hide_modal(window, cx));
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        // Mirror the command palette's confirm: emit DismissEvent on itself and
        // dispatch the reopen action within the same update.
        let palette = workspace.active_modal::<TestModal>(cx).unwrap();
        palette.update(cx, |_, cx| cx.emit(DismissEvent));
        workspace.reopen_last_picker(&ReopenLastPicker, window, cx);
    });
    cx.executor().run_until_parked();
    assert!(
        workspace.read_with(cx, |workspace, cx| workspace
            .active_modal::<ReopenableTestModal>(cx)
            .is_some()),
        "reopen triggered from within a dismissing modal should reveal the stash"
    );
}

#[gpui::test]
async fn test_reopen_last_picker_with_active_leader_modal(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Stash a reopenable modal.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, ReopenableTestModal::new);
    });
    cx.executor().run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .modal_layer
            .update(cx, |modal_layer, cx| modal_layer.hide_modal(window, cx));
    });
    cx.executor().run_until_parked();

    // A non-reopenable modal (e.g. the which-key popup) is already
    // active when the reopen fires, and it dismisses *after* the action rather
    // than before it (which-key dismisses when pending input clears).
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, TestModal::new);
    });
    cx.executor().run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        // Reopen fires first (chord completes and dispatches the action)...
        workspace.reopen_last_picker(&ReopenLastPicker, window, cx);
        // ...then the modal dismisses
        let modal = workspace.active_modal::<TestModal>(cx).unwrap();
        modal.update(cx, |_, cx| cx.emit(DismissEvent));
    });
    cx.executor().run_until_parked();
    assert!(
        workspace.read_with(cx, |workspace, cx| workspace
            .active_modal::<ReopenableTestModal>(cx)
            .is_some()),
        "reopen with an active modal that dismisses after the action should reveal the stash"
    );
}

#[gpui::test]
async fn test_panels(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let (panel_1, panel_2) = workspace.update_in(cx, |workspace, window, cx| {
        let panel_1 = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
        workspace.add_panel(panel_1.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Left, window, cx);
        let panel_2 = cx.new(|cx| TestPanel::new(DockPosition::Right, 101, cx));
        workspace.add_panel(panel_2.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);

        let left_dock = workspace.left_dock();
        assert_eq!(
            left_dock.read(cx).visible_panel().unwrap().panel_id(),
            panel_1.panel_id()
        );
        assert_eq!(
            workspace.dock_size(&left_dock.read(cx), window, cx),
            Some(px(300.))
        );

        workspace.resize_left_dock(px(1337.), window, cx);
        assert_eq!(
            workspace
                .right_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            panel_2.panel_id(),
        );

        (panel_1, panel_2)
    });

    // Move panel_1 to the right
    panel_1.update_in(cx, |panel_1, window, cx| {
        panel_1.set_position(DockPosition::Right, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Since panel_1 was visible on the left, it should now be visible now that it's been moved to the right.
        // Since it was the only panel on the left, the left dock should now be closed.
        assert!(!workspace.left_dock().read(cx).is_open());
        assert!(workspace.left_dock().read(cx).visible_panel().is_none());
        let right_dock = workspace.right_dock();
        assert_eq!(
            right_dock.read(cx).visible_panel().unwrap().panel_id(),
            panel_1.panel_id()
        );
        assert_eq!(
            right_dock
                .read(cx)
                .active_panel_size()
                .unwrap()
                .size
                .unwrap(),
            px(1337.)
        );

        // Now we move panel_2 to the left
        panel_2.set_position(DockPosition::Left, window, cx);
    });

    workspace.update(cx, |workspace, cx| {
        // Since panel_2 was not visible on the right, we don't open the left dock.
        assert!(!workspace.left_dock().read(cx).is_open());
        // And the right dock is unaffected in its displaying of panel_1
        assert!(workspace.right_dock().read(cx).is_open());
        assert_eq!(
            workspace
                .right_dock()
                .read(cx)
                .visible_panel()
                .unwrap()
                .panel_id(),
            panel_1.panel_id(),
        );
    });

    // Move panel_1 back to the left
    panel_1.update_in(cx, |panel_1, window, cx| {
        panel_1.set_position(DockPosition::Left, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Since panel_1 was visible on the right, we open the left dock and make panel_1 active.
        let left_dock = workspace.left_dock();
        assert!(left_dock.read(cx).is_open());
        assert_eq!(
            left_dock.read(cx).visible_panel().unwrap().panel_id(),
            panel_1.panel_id()
        );
        assert_eq!(
            workspace.dock_size(&left_dock.read(cx), window, cx),
            Some(px(1337.))
        );
        // And the right dock should be closed as it no longer has any panels.
        assert!(!workspace.right_dock().read(cx).is_open());

        // Now we move panel_1 to the bottom
        panel_1.set_position(DockPosition::Bottom, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        // Since panel_1 was visible on the left, we close the left dock.
        assert!(!workspace.left_dock().read(cx).is_open());
        // The bottom dock is sized based on the panel's default size,
        // since the panel orientation changed from vertical to horizontal.
        let bottom_dock = workspace.bottom_dock();
        assert_eq!(
            workspace.dock_size(&bottom_dock.read(cx), window, cx),
            Some(px(300.))
        );
        // Close bottom dock and move panel_1 back to the left.
        bottom_dock.update(cx, |bottom_dock, cx| {
            bottom_dock.set_open(false, window, cx)
        });
        panel_1.set_position(DockPosition::Left, window, cx);
    });

    // Emit activated event on panel 1
    panel_1.update(cx, |_, cx| cx.emit(PanelEvent::Activate));

    // Now the left dock is open and panel_1 is active and focused.
    workspace.update_in(cx, |workspace, window, cx| {
        let left_dock = workspace.left_dock();
        assert!(left_dock.read(cx).is_open());
        assert_eq!(
            left_dock.read(cx).visible_panel().unwrap().panel_id(),
            panel_1.panel_id(),
        );
        assert!(panel_1.focus_handle(cx).is_focused(window));
    });

    // Emit closed event on panel 2, which is not active
    panel_2.update(cx, |_, cx| cx.emit(PanelEvent::Close));

    // Wo don't close the left dock, because panel_2 wasn't the active panel
    workspace.update(cx, |workspace, cx| {
        let left_dock = workspace.left_dock();
        assert!(left_dock.read(cx).is_open());
        assert_eq!(
            left_dock.read(cx).visible_panel().unwrap().panel_id(),
            panel_1.panel_id(),
        );
    });

    // Emitting a ZoomIn event shows the panel as zoomed.
    panel_1.update(cx, |_, cx| cx.emit(PanelEvent::ZoomIn));
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, Some(panel_1.to_any().downgrade()));
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Left));
    });

    // Move panel to another dock while it is zoomed
    panel_1.update_in(cx, |panel, window, cx| {
        panel.set_position(DockPosition::Right, window, cx)
    });
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, Some(panel_1.to_any().downgrade()));

        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
    });

    // This is a helper for getting a:
    // - valid focus on an element,
    // - that isn't a part of the panes and panels system of the Workspace,
    // - and doesn't trigger the 'on_focus_lost' API.
    let focus_other_view = {
        let workspace = workspace.clone();
        move |cx: &mut VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                if workspace.active_modal::<TestModal>(cx).is_some() {
                    workspace.toggle_modal(window, cx, TestModal::new);
                    workspace.toggle_modal(window, cx, TestModal::new);
                } else {
                    workspace.toggle_modal(window, cx, TestModal::new);
                }
            })
        }
    };

    // If focus is transferred to another view that's not a panel or another pane, we still show
    // the panel as zoomed.
    focus_other_view(cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, Some(panel_1.to_any().downgrade()));
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
    });

    // If focus is transferred elsewhere in the workspace, the panel is no longer zoomed.
    workspace.update_in(cx, |_workspace, window, cx| {
        cx.focus_self(window);
    });
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, None);
        assert_eq!(workspace.zoomed_position, None);
    });

    // If focus is transferred again to another view that's not a panel or a pane, we won't
    // show the panel as zoomed because it wasn't zoomed before.
    focus_other_view(cx);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, None);
        assert_eq!(workspace.zoomed_position, None);
    });

    // When the panel is activated, it is zoomed again.
    cx.dispatch_action(ToggleRightDock);
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, Some(panel_1.to_any().downgrade()));
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
    });

    // Emitting a ZoomOut event unzooms the panel.
    panel_1.update(cx, |_, cx| cx.emit(PanelEvent::ZoomOut));
    workspace.read_with(cx, |workspace, _| {
        assert_eq!(workspace.zoomed, None);
        assert_eq!(workspace.zoomed_position, None);
    });

    // Emit closed event on panel 1, which is active
    panel_1.update(cx, |_, cx| cx.emit(PanelEvent::Close));

    // Now the left dock is closed, because panel_1 was the active panel
    workspace.update(cx, |workspace, cx| {
        let right_dock = workspace.right_dock();
        assert!(!right_dock.read(cx).is_open());
    });
}

#[gpui::test]
async fn test_zoomed_panel_stays_open_when_focus_is_lost(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);
        panel
    });
    cx.executor().run_until_parked();

    panel.update(cx, |_, cx| cx.emit(PanelEvent::ZoomIn));
    cx.executor().run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    cx.update(|window, cx| window.blur(cx));
    cx.executor().run_until_parked();
    workspace.update(cx, |_, cx| cx.notify());
    cx.executor().run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert_eq!(workspace.zoomed_position, Some(DockPosition::Right));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });
}

#[gpui::test]
async fn test_focus_restores_to_panel_when_focused_child_is_removed(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new_with_activation_child(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_dock(DockPosition::Right, window, cx);
        panel
    });
    cx.executor().run_until_parked();

    workspace.update_in(cx, |_workspace, window, cx| {
        assert!(
            panel
                .read(cx)
                .activation_focus_handle
                .as_ref()
                .unwrap()
                .is_focused(window)
        );
    });

    panel.update(cx, |panel, cx| {
        panel.activation_focus_handle = None;
        cx.notify();
    });
    cx.executor().run_until_parked();
    workspace.update(cx, |_, cx| cx.notify());
    cx.executor().run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
        assert!(
            !workspace
                .active_pane()
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        );
    });
}

#[gpui::test]
async fn test_no_save_prompt_when_multi_buffer_dirty_items_closed(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    let dirty_regular_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("1.txt")
            .with_project_items(&[dirty_project_item(1, "1.txt", cx)])
    });
    let dirty_regular_buffer_2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("2.txt")
            .with_project_items(&[dirty_project_item(2, "2.txt", cx)])
    });
    let dirty_multi_buffer_with_both = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_buffer_kind(ItemBufferKind::Multibuffer)
            .with_label("Fake Project Search")
            .with_project_items(&[
                dirty_regular_buffer.read(cx).project_items[0].clone(),
                dirty_regular_buffer_2.read(cx).project_items[0].clone(),
            ])
    });
    let multi_buffer_with_both_files_id = dirty_multi_buffer_with_both.item_id();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_regular_buffer.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_regular_buffer_2.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_multi_buffer_with_both.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(2, true, true, window, cx);
        assert_eq!(
            pane.active_item().unwrap().item_id(),
            multi_buffer_with_both_files_id,
            "Should select the multi buffer in the pane"
        );
    });
    let close_all_but_multi_buffer_task = pane.update_in(cx, |pane, window, cx| {
        pane.close_other_items(
            &CloseOtherItems {
                save_intent: Some(SaveIntent::Save),
                close_pinned: true,
            },
            None,
            window,
            cx,
        )
    });
    cx.background_executor.run_until_parked();
    assert!(!cx.has_pending_prompt());
    close_all_but_multi_buffer_task
        .await
        .expect("Closing all buffers but the multi buffer failed");
    pane.update(cx, |pane, cx| {
        assert_eq!(dirty_regular_buffer.read(cx).save_count, 1);
        assert_eq!(dirty_multi_buffer_with_both.read(cx).save_count, 0);
        assert_eq!(dirty_regular_buffer_2.read(cx).save_count, 1);
        assert_eq!(pane.items_len(), 1);
        assert_eq!(
            pane.active_item().unwrap().item_id(),
            multi_buffer_with_both_files_id,
            "Should have only the multi buffer left in the pane"
        );
        assert!(
            dirty_multi_buffer_with_both.read(cx).is_dirty,
            "The multi buffer containing the unsaved buffer should still be dirty"
        );
    });

    dirty_regular_buffer.update(cx, |buffer, cx| {
        buffer.project_items[0].update(cx, |pi, _| pi.is_dirty = true)
    });

    let close_multi_buffer_task = pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(
            &CloseActiveItem {
                save_intent: Some(SaveIntent::Close),
                close_pinned: false,
            },
            window,
            cx,
        )
    });
    cx.background_executor.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "Dirty multi buffer should prompt a save dialog"
    );
    cx.simulate_prompt_answer("Save");
    cx.background_executor.run_until_parked();
    close_multi_buffer_task
        .await
        .expect("Closing the multi buffer failed");
    pane.update(cx, |pane, cx| {
        assert_eq!(
            dirty_multi_buffer_with_both.read(cx).save_count,
            1,
            "Multi buffer item should get be saved"
        );
        // Test impl does not save inner items, so we do not assert them
        assert_eq!(
            pane.items_len(),
            0,
            "No more items should be left in the pane"
        );
        assert!(pane.active_item().is_none());
    });
}

#[gpui::test]
async fn test_save_prompt_when_dirty_multi_buffer_closed_with_some_of_its_dirty_items_not_present_in_the_pane(
    cx: &mut TestAppContext,
) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    let dirty_regular_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("1.txt")
            .with_project_items(&[dirty_project_item(1, "1.txt", cx)])
    });
    let dirty_regular_buffer_2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("2.txt")
            .with_project_items(&[dirty_project_item(2, "2.txt", cx)])
    });
    let clear_regular_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("3.txt")
            .with_project_items(&[TestProjectItem::new(3, "3.txt", cx)])
    });

    let dirty_multi_buffer_with_both = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_buffer_kind(ItemBufferKind::Multibuffer)
            .with_label("Fake Project Search")
            .with_project_items(&[
                dirty_regular_buffer.read(cx).project_items[0].clone(),
                dirty_regular_buffer_2.read(cx).project_items[0].clone(),
                clear_regular_buffer.read(cx).project_items[0].clone(),
            ])
    });
    let multi_buffer_with_both_files_id = dirty_multi_buffer_with_both.item_id();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_regular_buffer.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_multi_buffer_with_both.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(1, true, true, window, cx);
        assert_eq!(
            pane.active_item().unwrap().item_id(),
            multi_buffer_with_both_files_id,
            "Should select the multi buffer in the pane"
        );
    });
    let _close_multi_buffer_task = pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(
            &CloseActiveItem {
                save_intent: None,
                close_pinned: false,
            },
            window,
            cx,
        )
    });
    cx.background_executor.run_until_parked();
    assert!(
        cx.has_pending_prompt(),
        "With one dirty item from the multi buffer not being in the pane, a save prompt should be shown"
    );
}

/// Tests that when `close_on_file_delete` is enabled, files are automatically
/// closed when they are deleted from disk.
#[gpui::test]
async fn test_close_on_disk_deletion_enabled(cx: &mut TestAppContext) {
    init_test(cx);

    // Enable the close_on_disk_deletion setting
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_on_file_delete = Some(true);
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    // Create a test item that simulates a file
    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("test.txt")
            .with_project_items(&[TestProjectItem::new(1, "test.txt", cx)])
    });

    // Add item to workspace
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(item.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    // Verify the item is in the pane
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items().count(), 1);
    });

    // Simulate file deletion by setting the item's deleted state
    item.update(cx, |item, _| {
        item.set_has_deleted_file(true);
    });

    // Emit UpdateTab event to trigger the close behavior
    cx.run_until_parked();
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateTab);
    });

    // Allow the close operation to complete
    cx.run_until_parked();

    // Verify the item was automatically closed
    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.items().count(),
            0,
            "Item should be automatically closed when file is deleted"
        );
    });
}

/// Tests that when `close_on_file_delete` is disabled (default), files remain
/// open with a strikethrough when they are deleted from disk.
#[gpui::test]
async fn test_close_on_disk_deletion_disabled(cx: &mut TestAppContext) {
    init_test(cx);

    // Ensure close_on_disk_deletion is disabled (default)
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_on_file_delete = Some(false);
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    // Create a test item that simulates a file
    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("test.txt")
            .with_project_items(&[TestProjectItem::new(1, "test.txt", cx)])
    });

    // Add item to workspace
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(item.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    // Verify the item is in the pane
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items().count(), 1);
    });

    // Simulate file deletion
    item.update(cx, |item, _| {
        item.set_has_deleted_file(true);
    });

    // Emit UpdateTab event
    cx.run_until_parked();
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateTab);
    });

    // Allow any potential close operation to complete
    cx.run_until_parked();

    // Verify the item remains open (with strikethrough)
    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.items().count(),
            1,
            "Item should remain open when close_on_disk_deletion is disabled"
        );
    });

    // Verify the item shows as deleted
    item.read_with(cx, |item, _| {
        assert!(
            item.has_deleted_file,
            "Item should be marked as having deleted file"
        );
    });
}

/// Tests that dirty files are not automatically closed when deleted from disk,
/// even when `close_on_file_delete` is enabled. This ensures users don't lose
/// unsaved changes without being prompted.
#[gpui::test]
async fn test_close_on_disk_deletion_with_dirty_file(cx: &mut TestAppContext) {
    init_test(cx);

    // Enable the close_on_file_delete setting
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_on_file_delete = Some(true);
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    // Create a dirty test item
    let item = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("test.txt")
            .with_project_items(&[TestProjectItem::new(1, "test.txt", cx)])
    });

    // Add item to workspace
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(item.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    // Simulate file deletion
    item.update(cx, |item, _| {
        item.set_has_deleted_file(true);
    });

    // Emit UpdateTab event to trigger the close behavior
    cx.run_until_parked();
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateTab);
    });

    // Allow any potential close operation to complete
    cx.run_until_parked();

    // Verify the item remains open (dirty files are not auto-closed)
    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.items().count(),
            1,
            "Dirty items should not be automatically closed even when file is deleted"
        );
    });

    // Verify the item is marked as deleted and still dirty
    item.read_with(cx, |item, _| {
        assert!(
            item.has_deleted_file,
            "Item should be marked as having deleted file"
        );
        assert!(item.is_dirty, "Item should still be dirty");
    });
}

/// Tests that navigation history is cleaned up when files are auto-closed
/// due to deletion from disk.
#[gpui::test]
async fn test_close_on_disk_deletion_cleans_navigation_history(cx: &mut TestAppContext) {
    init_test(cx);

    // Enable the close_on_file_delete setting
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.close_on_file_delete = Some(true);
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    // Create test items
    let item1 = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("test1.txt")
            .with_project_items(&[TestProjectItem::new(1, "test1.txt", cx)])
    });
    let item1_id = item1.item_id();

    let item2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("test2.txt")
            .with_project_items(&[TestProjectItem::new(2, "test2.txt", cx)])
    });

    // Add items to workspace
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(item1.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(item2.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    // Activate item1 to ensure it gets navigation entries
    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(0, true, true, window, cx);
    });

    // Switch to item2 and back to create navigation history
    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(1, true, true, window, cx);
    });
    cx.run_until_parked();

    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(0, true, true, window, cx);
    });
    cx.run_until_parked();

    // Simulate file deletion for item1
    item1.update(cx, |item, _| {
        item.set_has_deleted_file(true);
    });

    // Emit UpdateTab event to trigger the close behavior
    item1.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateTab);
    });
    cx.run_until_parked();

    // Verify item1 was closed
    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.items().count(),
            1,
            "Should have 1 item remaining after auto-close"
        );
    });

    // Check navigation history after close
    let has_item = pane.read_with(cx, |pane, cx| {
        let mut has_item = false;
        pane.nav_history().for_each_entry(cx, &mut |entry, _| {
            if entry.item.id() == item1_id {
                has_item = true;
            }
        });
        has_item
    });

    assert!(
        !has_item,
        "Navigation history should not contain closed item entries"
    );
}

#[gpui::test]
async fn test_reopen_closed_item_skips_items_without_paths(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());

    let project = Project::test(fs, [], cx).await;

    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let reopenable_item = cx.new(TestItem::new);

    let active_item = cx.new(TestItem::new);
    let unreopenable_item = cx.new(TestItem::new);

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(
            Box::new(reopenable_item.clone()),
            None,
            true,
            window,
            cx,
        );
        workspace.add_item_to_active_pane(Box::new(active_item.clone()), None, true, window, cx);
    });

    pane.update(cx, |pane, _| {
        pane.nav_history_mut().set_mode(NavigationMode::ClosingItem);
    });

    reopenable_item.update_in(cx, |item, window, cx| {
        item.deactivated(window, cx);
    });

    pane.update(cx, |pane, _| {
        pane.nav_history_mut().set_mode(NavigationMode::Normal);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(
            Box::new(unreopenable_item.clone()),
            None,
            true,
            window,
            cx,
        );
    });

    pane.update_in(cx, |pane, window, cx| {
        pane.close_item_by_id(unreopenable_item.item_id(), SaveIntent::Skip, window, cx)
            .detach_and_log_err(cx);
    });

    cx.run_until_parked();

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.reopen_closed_item(window, cx)
        })
        .await
        .unwrap();

    pane.read_with(cx, |pane, _| {
        assert_eq!(
            pane.active_item().unwrap().item_id(),
            reopenable_item.item_id()
        );
    });
}

#[gpui::test]
async fn test_no_save_prompt_when_dirty_multi_buffer_closed_with_all_of_its_dirty_items_present_in_the_pane(
    cx: &mut TestAppContext,
) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

    let dirty_regular_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("1.txt")
            .with_project_items(&[dirty_project_item(1, "1.txt", cx)])
    });
    let dirty_regular_buffer_2 = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_label("2.txt")
            .with_project_items(&[dirty_project_item(2, "2.txt", cx)])
    });
    let clear_regular_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_label("3.txt")
            .with_project_items(&[TestProjectItem::new(3, "3.txt", cx)])
    });

    let dirty_multi_buffer = cx.new(|cx| {
        TestItem::new(cx)
            .with_dirty(true)
            .with_buffer_kind(ItemBufferKind::Multibuffer)
            .with_label("Fake Project Search")
            .with_project_items(&[
                dirty_regular_buffer.read(cx).project_items[0].clone(),
                dirty_regular_buffer_2.read(cx).project_items[0].clone(),
                clear_regular_buffer.read(cx).project_items[0].clone(),
            ])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_regular_buffer.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_regular_buffer_2.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
        workspace.add_item(
            pane.clone(),
            Box::new(dirty_multi_buffer.clone()),
            None,
            false,
            false,
            window,
            cx,
        );
    });

    pane.update_in(cx, |pane, window, cx| {
        pane.activate_item(2, true, true, window, cx);
        assert_eq!(
            pane.active_item().unwrap().item_id(),
            dirty_multi_buffer.item_id(),
            "Should select the multi buffer in the pane"
        );
    });
    let close_multi_buffer_task = pane.update_in(cx, |pane, window, cx| {
        pane.close_active_item(
            &CloseActiveItem {
                save_intent: None,
                close_pinned: false,
            },
            window,
            cx,
        )
    });
    cx.background_executor.run_until_parked();
    assert!(
        !cx.has_pending_prompt(),
        "All dirty items from the multi buffer are in the pane still, no save prompts should be shown"
    );
    close_multi_buffer_task
        .await
        .expect("Closing multi buffer failed");
    pane.update(cx, |pane, cx| {
        assert_eq!(dirty_regular_buffer.read(cx).save_count, 0);
        assert_eq!(dirty_multi_buffer.read(cx).save_count, 0);
        assert_eq!(dirty_regular_buffer_2.read(cx).save_count, 0);
        assert_eq!(
            pane.items()
                .map(|item| item.item_id())
                .sorted()
                .collect::<Vec<_>>(),
            vec![
                dirty_regular_buffer.item_id(),
                dirty_regular_buffer_2.item_id(),
            ],
            "Should have no multi buffer left in the pane"
        );
        assert!(dirty_regular_buffer.read(cx).is_dirty);
        assert!(dirty_regular_buffer_2.read(cx).is_dirty);
    });
}

#[gpui::test]
async fn test_move_focused_panel_to_next_position(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    // Add a new panel to the right dock, opening the dock and setting the
    // focus to the new panel.
    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);

        workspace
            .right_dock()
            .update(cx, |right_dock, cx| right_dock.set_open(true, window, cx));

        workspace.toggle_panel_focus::<TestPanel>(window, cx);

        panel
    });

    // Dispatch the `MoveFocusedPanelToNextPosition` action, moving the
    // panel to the next valid position which, in this case, is the left
    // dock.
    cx.dispatch_action(MoveFocusedPanelToNextPosition);
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.left_dock().read(cx).is_open());
        assert_eq!(panel.read(cx).position, DockPosition::Left);
    });

    // Dispatch the `MoveFocusedPanelToNextPosition` action, moving the
    // panel to the next valid position which, in this case, is the bottom
    // dock.
    cx.dispatch_action(MoveFocusedPanelToNextPosition);
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.bottom_dock().read(cx).is_open());
        assert_eq!(panel.read(cx).position, DockPosition::Bottom);
    });

    // Dispatch the `MoveFocusedPanelToNextPosition` action again, this time
    // around moving the panel to its initial position, the right dock.
    cx.dispatch_action(MoveFocusedPanelToNextPosition);
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert_eq!(panel.read(cx).position, DockPosition::Right);
    });

    // Remove focus from the panel, ensuring that, if the panel is not
    // focused, the `MoveFocusedPanelToNextPosition` action does not update
    // the panel's position, so the panel is still in the right dock.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    cx.dispatch_action(MoveFocusedPanelToNextPosition);
    workspace.update(cx, |workspace, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert_eq!(panel.read(cx).position, DockPosition::Right);
    });
}

#[gpui::test]
async fn test_active_pane_updates_to_focus_target_on_removal(cx: &mut TestAppContext) {
    assert_active_pane_is_replaced_after_removal(cx, true).await;
}

#[gpui::test]
async fn test_active_pane_updates_to_fallback_on_removal(cx: &mut TestAppContext) {
    assert_active_pane_is_replaced_after_removal(cx, false).await;
}

async fn assert_active_pane_is_replaced_after_removal(
    cx: &mut TestAppContext,
    use_focus_target: bool,
) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    workspace.update_in(cx, |workspace, window, cx| {
        let first_pane = workspace.active_pane().clone();
        let second_pane =
            workspace.split_pane(first_pane.clone(), SplitDirection::Right, window, cx);
        workspace.set_active_pane(&second_pane, window, cx);

        let focus_target = use_focus_target.then(|| first_pane.clone());
        workspace.remove_pane(second_pane, focus_target, window, cx);

        assert_eq!(workspace.active_pane(), &first_pane);
        assert!(
            workspace
                .panes()
                .iter()
                .any(|pane| pane == workspace.active_pane()),
            "active pane should be one of the remaining workspace panes"
        );
    });
}

#[gpui::test]
async fn test_moving_items_create_panes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item_1 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "first.txt", cx)])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_1), None, true, window, cx);
        workspace.move_item_to_pane_in_direction(
            &MoveItemToPaneInDirection {
                direction: SplitDirection::Right,
                focus: true,
                clone: false,
            },
            window,
            cx,
        );
        workspace.move_item_to_pane_at_index(
            &MoveItemToPane {
                destination: 3,
                focus: true,
                clone: false,
            },
            window,
            cx,
        );

        assert_eq!(workspace.panes.len(), 1, "No new panes were created");
        assert_eq!(
            pane_items_paths(&workspace.active_pane, cx),
            vec!["first.txt".to_string()],
            "Single item was not moved anywhere"
        );
    });

    let item_2 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(2, "second.txt", cx)])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_2), None, true, window, cx);
        assert_eq!(
            pane_items_paths(&workspace.panes[0], cx),
            vec!["first.txt".to_string(), "second.txt".to_string()],
        );
        workspace.move_item_to_pane_in_direction(
            &MoveItemToPaneInDirection {
                direction: SplitDirection::Right,
                focus: true,
                clone: false,
            },
            window,
            cx,
        );

        assert_eq!(workspace.panes.len(), 2, "A new pane should be created");
        assert_eq!(
            pane_items_paths(&workspace.panes[0], cx),
            vec!["first.txt".to_string()],
            "After moving, one item should be left in the original pane"
        );
        assert_eq!(
            pane_items_paths(&workspace.panes[1], cx),
            vec!["second.txt".to_string()],
            "New item should have been moved to the new pane"
        );
    });

    let item_3 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(3, "third.txt", cx)])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        let original_pane = workspace.panes[0].clone();
        workspace.set_active_pane(&original_pane, window, cx);
        workspace.add_item_to_active_pane(Box::new(item_3), None, true, window, cx);
        assert_eq!(workspace.panes.len(), 2, "No new panes were created");
        assert_eq!(
            pane_items_paths(&workspace.active_pane, cx),
            vec!["first.txt".to_string(), "third.txt".to_string()],
            "New pane should be ready to move one item out"
        );

        workspace.move_item_to_pane_at_index(
            &MoveItemToPane {
                destination: 3,
                focus: true,
                clone: false,
            },
            window,
            cx,
        );
        assert_eq!(workspace.panes.len(), 3, "A new pane should be created");
        assert_eq!(
            pane_items_paths(&workspace.active_pane, cx),
            vec!["first.txt".to_string()],
            "After moving, one item should be left in the original pane"
        );
        assert_eq!(
            pane_items_paths(&workspace.panes[1], cx),
            vec!["second.txt".to_string()],
            "Previously created pane should be unchanged"
        );
        assert_eq!(
            pane_items_paths(&workspace.panes[2], cx),
            vec!["third.txt".to_string()],
            "New item should have been moved to the new pane"
        );
    });
}

#[gpui::test]
async fn test_moving_items_can_clone_panes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let item_1 = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "first.txt", cx)])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_1), None, true, window, cx);
        workspace.move_item_to_pane_in_direction(
            &MoveItemToPaneInDirection {
                direction: SplitDirection::Right,
                focus: true,
                clone: true,
            },
            window,
            cx,
        );
    });
    cx.run_until_parked();
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.move_item_to_pane_at_index(
            &MoveItemToPane {
                destination: 3,
                focus: true,
                clone: true,
            },
            window,
            cx,
        );
    });
    cx.run_until_parked();

    workspace.update(cx, |workspace, cx| {
        assert_eq!(workspace.panes.len(), 3, "Two new panes were created");
        for pane in workspace.panes() {
            assert_eq!(
                pane_items_paths(pane, cx),
                vec!["first.txt".to_string()],
                "Single item exists in all panes"
            );
        }
    });

    // verify that the active pane has been updated after waiting for the
    // pane focus event to fire and resolve
    workspace.read_with(cx, |workspace, _app| {
        assert_eq!(
            workspace.active_pane(),
            &workspace.panes[2],
            "The third pane should be the active one: {:?}",
            workspace.panes
        );
    })
}

#[gpui::test]
async fn test_close_item_in_all_panes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "test.txt": "" })).await;

    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    let pane_a = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    // Add item to pane A with project path
    let item_a = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "test.txt", cx)]));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_a.clone()), None, true, window, cx)
    });

    // Split to create pane B
    let pane_b = workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(pane_a.clone(), SplitDirection::Right, window, cx)
    });

    // Add item with SAME project path to pane B, and pin it
    let item_b = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "test.txt", cx)]));
    pane_b.update_in(cx, |pane, window, cx| {
        pane.add_item(Box::new(item_b.clone()), true, true, None, window, cx);
        pane.set_pinned_count(1);
    });

    assert_eq!(pane_a.read_with(cx, |pane, _| pane.items_len()), 1);
    assert_eq!(pane_b.read_with(cx, |pane, _| pane.items_len()), 1);

    // close_pinned: false should only close the unpinned copy
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.close_item_in_all_panes(
            &CloseItemInAllPanes {
                save_intent: Some(SaveIntent::Close),
                close_pinned: false,
            },
            window,
            cx,
        )
    });
    cx.executor().run_until_parked();

    let item_count_a = pane_a.read_with(cx, |pane, _| pane.items_len());
    let item_count_b = pane_b.read_with(cx, |pane, _| pane.items_len());
    assert_eq!(item_count_a, 0, "Unpinned item in pane A should be closed");
    assert_eq!(item_count_b, 1, "Pinned item in pane B should remain");

    // Split again, seeing as closing the previous item also closed its
    // pane, so only pane remains, which does not allow us to properly test
    // that both items close when `close_pinned: true`.
    let pane_c = workspace.update_in(cx, |workspace, window, cx| {
        workspace.split_pane(pane_b.clone(), SplitDirection::Right, window, cx)
    });

    // Add an item with the same project path to pane C so that
    // close_item_in_all_panes can determine what to close across all panes
    // (it reads the active item from the active pane, and split_pane
    // creates an empty pane).
    let item_c = cx
        .new(|cx| TestItem::new(cx).with_project_items(&[TestProjectItem::new(1, "test.txt", cx)]));
    pane_c.update_in(cx, |pane, window, cx| {
        pane.add_item(Box::new(item_c.clone()), true, true, None, window, cx);
    });

    // close_pinned: true should close the pinned copy too
    workspace.update_in(cx, |workspace, window, cx| {
        let panes_count = workspace.panes().len();
        assert_eq!(panes_count, 2, "Workspace should have two panes (B and C)");

        workspace.close_item_in_all_panes(
            &CloseItemInAllPanes {
                save_intent: Some(SaveIntent::Close),
                close_pinned: true,
            },
            window,
            cx,
        )
    });
    cx.executor().run_until_parked();

    let item_count_b = pane_b.read_with(cx, |pane, _| pane.items_len());
    let item_count_c = pane_c.read_with(cx, |pane, _| pane.items_len());
    assert_eq!(item_count_b, 0, "Pinned item in pane B should be closed");
    assert_eq!(item_count_c, 0, "Unpinned item in pane C should be closed");
}

#[gpui::test]
async fn test_slow_items_do_not_hold_back_the_rest_of_a_restored_pane(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "test.txt": "" })).await;
    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let slow = crate::item::test::SLOW_TEST_ITEM_ID;
    let serialized_pane = SerializedPane::new(
        vec![
            SerializedItem::new("TestItem", 1, false, false),
            SerializedItem::new("TestItem", slow, true, false),
            SerializedItem::new("TestItem", 3, false, false),
        ],
        true,
        0,
    );
    let (pane, task) = workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.add_pane(window, cx);
        let weak_pane = pane.downgrade();
        let project = workspace.project().clone();
        let workspace = cx.entity().downgrade();
        let task = window.spawn(cx, async move |cx| {
            serialized_pane
                .deserialize_to(
                    &project,
                    &weak_pane,
                    WorkspaceId::from_i64(1),
                    workspace,
                    cx,
                )
                .await
        });
        (pane, task)
    });
    let labels = |cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, cx| {
            pane.items()
                .map(|item| item.downcast::<TestItem>().unwrap().read(cx).label.clone())
                .collect::<Vec<_>>()
        })
    };

    cx.run_until_parked();
    assert_eq!(labels(cx), ["1", "3"]);

    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    task.await.unwrap();
    assert_eq!(labels(cx), ["1", slow.to_string().as_str(), "3"]);
    let active_label = pane.read_with(cx, |pane, cx| {
        let item = pane.active_item().unwrap().downcast::<TestItem>().unwrap();
        item.read(cx).label.clone()
    });
    assert_eq!(active_label, slow.to_string());
}

#[gpui::test]
async fn test_restoring_pinned_tabs_when_items_fail_to_deserialize(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "test.txt": "" })).await;
    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Items whose kind has no registered descriptor always fail to deserialize,
    // which is what happens to a real item when its file or serialized state is
    // gone by the time the workspace is restored.
    let pane = restore_pane(
        &workspace,
        SerializedPane::new(
            vec![
                SerializedItem::new("TestItem", 1, false, false),
                SerializedItem::new("Unrestorable", 2, false, false),
                SerializedItem::new("TestItem", 3, true, false),
                SerializedItem::new("TestItem", 4, false, false),
            ],
            true,
            2,
        ),
        cx,
    )
    .await;
    let (items_len, pinned_count) =
        pane.read_with(cx, |pane, _| (pane.items_len(), pane.pinned_count()));
    assert_eq!(items_len, 3);
    assert_eq!(
        pinned_count, 1,
        "only the pinned item that was restored should stay pinned"
    );

    let pane = restore_pane(
        &workspace,
        SerializedPane::new(
            vec![
                SerializedItem::new("TestItem", 1, false, false),
                SerializedItem::new("TestItem", 2, true, false),
                SerializedItem::new("Unrestorable", 3, false, false),
            ],
            true,
            2,
        ),
        cx,
    )
    .await;
    let (items_len, pinned_count) =
        pane.read_with(cx, |pane, _| (pane.items_len(), pane.pinned_count()));
    assert_eq!(items_len, 2);
    assert_eq!(
        pinned_count, 2,
        "an unpinned item failing to restore should not unpin anything"
    );
}

#[gpui::test]
async fn test_restoring_active_and_preview_tabs_when_items_fail_to_deserialize(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "test.txt": "" })).await;
    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // The active and preview tabs both sit behind an item that fails to restore, so
    // their serialized indices are one ahead of where those tabs end up.
    let pane = restore_pane(
        &workspace,
        SerializedPane::new(
            vec![
                SerializedItem::new("Unrestorable", 1, false, false),
                SerializedItem::new("TestItem", 2, true, false),
                SerializedItem::new("TestItem", 3, false, true),
            ],
            true,
            0,
        ),
        cx,
    )
    .await;
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 2);
        assert_eq!(pane.active_item_index(), 0);
        assert_eq!(
            pane.preview_item_id(),
            pane.item_for_index(1).map(|item| item.item_id()),
            "the preview tab should follow the item it was serialized with"
        );
    });

    // The active item itself fails to restore, so nothing should be activated in its
    // place and the pane should keep the tab it settled on.
    let pane = restore_pane(
        &workspace,
        SerializedPane::new(
            vec![
                SerializedItem::new("TestItem", 1, false, false),
                SerializedItem::new("Unrestorable", 2, true, true),
                SerializedItem::new("TestItem", 3, false, false),
            ],
            true,
            0,
        ),
        cx,
    )
    .await;
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 2);
        assert_eq!(pane.active_item_index(), 1);
        assert_eq!(pane.preview_item_id(), None);
    });
}

#[gpui::test]
async fn test_serializing_pinned_tabs_when_items_are_not_serializable(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        register_serializable_item::<TestItem>(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree("/root", json!({ "test.txt": "" })).await;
    let project = Project::test(fs, ["root".as_ref()], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // A pane where the last two of four pinned tabs cannot be serialized, which is
    // what an item that failed to open turns into. Every dropped tab has to be
    // counted against the pinned region of the original pane, not against the
    // count that the earlier drops already shrank.
    let pane = serialize_pane(&workspace, &[true, true, false, false, true, true], 4, cx);
    assert_eq!(pane.children.len(), 4);
    assert_eq!(
        pane.pinned_count, 2,
        "both dropped pinned tabs should shrink the pinned count"
    );

    // The same holds when the dropped tabs lead the pinned region.
    let pane = serialize_pane(&workspace, &[false, false, true, true, true], 4, cx);
    assert_eq!(pane.children.len(), 3);
    assert_eq!(pane.pinned_count, 2);

    // Dropping an unpinned tab must leave the pinned count alone.
    let pane = serialize_pane(&workspace, &[true, true, false, true], 2, cx);
    assert_eq!(pane.children.len(), 3);
    assert_eq!(
        pane.pinned_count, 2,
        "an unpinned tab that is not serialized should not unpin anything"
    );
}

/// Serializes a fresh pane holding one tab per entry of `serializable`, where a
/// `false` entry is a tab that `serialize_pane_handle` has to drop.
fn serialize_pane(
    workspace: &Entity<Workspace>,
    serializable: &[bool],
    pinned_count: usize,
    cx: &mut VisualTestContext,
) -> SerializedPane {
    workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.add_pane(window, cx);
        pane.update(cx, |pane, cx| {
            for (index, serializable) in serializable.iter().enumerate() {
                let item: Box<dyn ItemHandle> = if *serializable {
                    Box::new(cx.new(|cx| TestItem::new(cx)))
                } else {
                    Box::new(cx.new(|cx| {
                        InvalidItemView::new(
                            Path::new(&format!("/root/{index}.txt")),
                            true,
                            &anyhow::anyhow!("failed to open"),
                            window,
                            cx,
                        )
                    }))
                };
                pane.add_item(item, false, false, None, window, cx);
            }
            pane.set_pinned_count(pinned_count);
        });
        serialize_pane_handle(&pane, window, cx)
    })
}

async fn restore_pane(
    workspace: &Entity<Workspace>,
    serialized_pane: SerializedPane,
    cx: &mut VisualTestContext,
) -> Entity<Pane> {
    let (pane, task) = workspace.update_in(cx, |workspace, window, cx| {
        let pane = workspace.add_pane(window, cx);
        let weak_pane = pane.downgrade();
        let project = workspace.project().clone();
        let workspace = cx.entity().downgrade();
        let task = window.spawn(cx, async move |cx| {
            serialized_pane
                .deserialize_to(
                    &project,
                    &weak_pane,
                    WorkspaceId::from_i64(1),
                    workspace,
                    cx,
                )
                .await
        });
        (pane, task)
    });
    task.await.unwrap();
    pane
}

mod register_project_item_tests {

    use super::*;

    // View
    struct TestPngItemView {
        focus_handle: FocusHandle,
        project_item: Entity<TestPngItem>,
    }
    // Model
    struct TestPngItem {
        project_path: ProjectPath,
    }

    impl project::ProjectItem for TestPngItem {
        fn try_open(
            _project: &Entity<Project>,
            path: &ProjectPath,
            cx: &mut App,
        ) -> Option<Task<anyhow::Result<Entity<Self>>>> {
            if path.path.extension().unwrap() == "png" {
                let project_path = path.clone();
                Some(cx.spawn(async move |cx| Ok(cx.new(|_| TestPngItem { project_path }))))
            } else {
                None
            }
        }

        fn entry_id(&self, _: &App) -> Option<ProjectEntryId> {
            None
        }

        fn project_path(&self, _: &App) -> Option<ProjectPath> {
            Some(self.project_path.clone())
        }

        fn is_dirty(&self) -> bool {
            false
        }
    }

    impl Item for TestPngItemView {
        type Event = ();
        fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
            "".into()
        }

        fn for_each_project_item(
            &self,
            cx: &App,
            callback: &mut dyn FnMut(EntityId, &dyn project::ProjectItem),
        ) {
            callback(self.project_item.entity_id(), self.project_item.read(cx));
        }

        fn buffer_kind(&self, _cx: &App) -> ItemBufferKind {
            ItemBufferKind::Singleton
        }
    }
    impl EventEmitter<()> for TestPngItemView {}
    impl Focusable for TestPngItemView {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for TestPngItemView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl ProjectItem for TestPngItemView {
        type Item = TestPngItem;

        fn for_project_item(
            _project: Entity<Project>,
            _pane: Option<&Pane>,
            item: Entity<Self::Item>,
            _: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self
        where
            Self: Sized,
        {
            Self {
                focus_handle: cx.focus_handle(),
                project_item: item,
            }
        }
    }

    // View
    struct TestIpynbItemView {
        focus_handle: FocusHandle,
    }
    // Model
    struct TestIpynbItem {}

    impl project::ProjectItem for TestIpynbItem {
        fn try_open(
            _project: &Entity<Project>,
            path: &ProjectPath,
            cx: &mut App,
        ) -> Option<Task<anyhow::Result<Entity<Self>>>> {
            if path.path.extension().unwrap() == "ipynb" {
                Some(cx.spawn(async move |cx| Ok(cx.new(|_| TestIpynbItem {}))))
            } else {
                None
            }
        }

        fn entry_id(&self, _: &App) -> Option<ProjectEntryId> {
            None
        }

        fn project_path(&self, _: &App) -> Option<ProjectPath> {
            None
        }

        fn is_dirty(&self) -> bool {
            false
        }
    }

    impl Item for TestIpynbItemView {
        type Event = ();
        fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
            "".into()
        }
    }
    impl EventEmitter<()> for TestIpynbItemView {}
    impl Focusable for TestIpynbItemView {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for TestIpynbItemView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl ProjectItem for TestIpynbItemView {
        type Item = TestIpynbItem;

        fn for_project_item(
            _project: Entity<Project>,
            _pane: Option<&Pane>,
            _item: Entity<Self::Item>,
            _: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self
        where
            Self: Sized,
        {
            Self {
                focus_handle: cx.focus_handle(),
            }
        }
    }

    struct TestAlternatePngItemView {
        focus_handle: FocusHandle,
    }

    impl Item for TestAlternatePngItemView {
        type Event = ();
        fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
            "".into()
        }
    }

    impl EventEmitter<()> for TestAlternatePngItemView {}
    impl Focusable for TestAlternatePngItemView {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for TestAlternatePngItemView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl ProjectItem for TestAlternatePngItemView {
        type Item = TestPngItem;

        fn for_project_item(
            _project: Entity<Project>,
            _pane: Option<&Pane>,
            _item: Entity<Self::Item>,
            _: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self
        where
            Self: Sized,
        {
            Self {
                focus_handle: cx.focus_handle(),
            }
        }
    }

    #[gpui::test]
    async fn test_register_project_item(cx: &mut TestAppContext) {
        init_test(cx);

        cx.update(|cx| {
            register_project_item::<TestPngItemView>(cx);
            register_project_item::<TestIpynbItemView>(cx);
        });

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/root1",
            json!({
                "one.png": "BINARYDATAHERE",
                "two.ipynb": "{ totally a notebook }",
                "three.txt": "editing text, sure why not?"
            }),
        )
        .await;

        let project = Project::test(fs, ["root1".as_ref()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

        let worktree_id = project.update(cx, |project, cx| {
            project.worktrees(cx).next().unwrap().read(cx).id()
        });

        let handle = workspace
            .update_in(cx, |workspace, window, cx| {
                let project_path = (worktree_id, rel_path("one.png"));
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await
            .unwrap();

        // Now we can check if the handle we got back errored or not
        assert_eq!(
            handle.to_any_view().entity_type(),
            TypeId::of::<TestPngItemView>()
        );

        let handle = workspace
            .update_in(cx, |workspace, window, cx| {
                let project_path = (worktree_id, rel_path("two.ipynb"));
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await
            .unwrap();

        assert_eq!(
            handle.to_any_view().entity_type(),
            TypeId::of::<TestIpynbItemView>()
        );

        let handle = workspace
            .update_in(cx, |workspace, window, cx| {
                let project_path = (worktree_id, rel_path("three.txt"));
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await;
        assert!(handle.is_err());
    }

    #[gpui::test]
    async fn test_reveal_if_open(cx: &mut TestAppContext) {
        init_test(cx);
        cx.update(register_project_item::<TestPngItemView>);

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/root",
            json!({
                "one.png": "",
                "two.png": "",
            }),
        )
        .await;
        let project = Project::test(fs, ["root".as_ref()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
        let worktree_id = project.update(cx, |project, cx| {
            project.worktrees(cx).next().unwrap().read(cx).id()
        });
        let left_pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());

        let one_in_left_pane = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("one.png")),
                    Some(left_pane.downgrade()),
                    true,
                    window,
                    cx,
                )
            })
            .await
            .unwrap();
        let two_in_left_pane = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("two.png")),
                    Some(left_pane.downgrade()),
                    true,
                    window,
                    cx,
                )
            })
            .await
            .unwrap();

        let right_pane = workspace.update_in(cx, |workspace, window, cx| {
            let right_pane =
                workspace.split_pane(left_pane.clone(), SplitDirection::Right, window, cx);
            workspace.set_active_pane(&right_pane, window, cx);
            right_pane
        });

        workspace.read_with(cx, |_, cx| {
            assert!(!WorkspaceSettings::get_global(cx).reveal_if_open);
        });
        let one_in_right_pane = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("one.png")),
                    Some(right_pane.downgrade()),
                    true,
                    window,
                    cx,
                )
            })
            .await
            .unwrap();
        assert_ne!(one_in_left_pane.item_id(), one_in_right_pane.item_id());

        cx.update_global(|store: &mut SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.reveal_if_open = Some(true);
            });
        });

        let revealed_two = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path((worktree_id, rel_path("two.png")), None, true, window, cx)
            })
            .await
            .unwrap();

        assert_eq!(revealed_two.item_id(), two_in_left_pane.item_id());
        assert_eq!(left_pane.read_with(cx, |pane, _| pane.items_len()), 2);
        assert_eq!(right_pane.read_with(cx, |pane, _| pane.items_len()), 1);
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(workspace.active_pane(), &left_pane);
        });

        let two_in_right_pane = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_path(
                    (worktree_id, rel_path("two.png")),
                    Some(right_pane.downgrade()),
                    true,
                    window,
                    cx,
                )
            })
            .await
            .unwrap();

        assert_ne!(two_in_right_pane.item_id(), two_in_left_pane.item_id());
        assert_eq!(right_pane.read_with(cx, |pane, _| pane.items_len()), 2);

        let two_in_split_pane = workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.split_path((worktree_id, rel_path("two.png")), window, cx)
            })
            .await
            .unwrap();

        assert_ne!(two_in_split_pane.item_id(), two_in_left_pane.item_id());
        assert_ne!(two_in_split_pane.item_id(), two_in_right_pane.item_id());
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(workspace.panes.len(), 3);
        });
    }

    #[gpui::test]
    async fn test_register_project_item_two_enter_one_leaves(cx: &mut TestAppContext) {
        init_test(cx);

        cx.update(|cx| {
            register_project_item::<TestPngItemView>(cx);
            register_project_item::<TestAlternatePngItemView>(cx);
        });

        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            "/root1",
            json!({
                "one.png": "BINARYDATAHERE",
                "two.ipynb": "{ totally a notebook }",
                "three.txt": "editing text, sure why not?"
            }),
        )
        .await;
        let project = Project::test(fs, ["root1".as_ref()], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
        let worktree_id = project.update(cx, |project, cx| {
            project.worktrees(cx).next().unwrap().read(cx).id()
        });

        let handle = workspace
            .update_in(cx, |workspace, window, cx| {
                let project_path = (worktree_id, rel_path("one.png"));
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await
            .unwrap();

        // This _must_ be the second item registered
        assert_eq!(
            handle.to_any_view().entity_type(),
            TypeId::of::<TestAlternatePngItemView>()
        );

        let handle = workspace
            .update_in(cx, |workspace, window, cx| {
                let project_path = (worktree_id, rel_path("three.txt"));
                workspace.open_path(project_path, None, true, window, cx)
            })
            .await;
        assert!(handle.is_err());
    }
}

#[gpui::test]
async fn test_status_bar_visibility(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, _cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // Test with status bar shown (default)
    workspace.read_with(cx, |workspace, cx| {
        let visible = workspace.status_bar_visible(cx);
        assert!(visible, "Status bar should be visible by default");
    });

    // Test with status bar hidden
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.status_bar.get_or_insert_default().show = Some(false);
        });
    });

    workspace.read_with(cx, |workspace, cx| {
        let visible = workspace.status_bar_visible(cx);
        assert!(!visible, "Status bar should be hidden when show is false");
    });

    // Test with status bar shown explicitly
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.status_bar.get_or_insert_default().show = Some(true);
        });
    });

    workspace.read_with(cx, |workspace, cx| {
        let visible = workspace.status_bar_visible(cx);
        assert!(visible, "Status bar should be visible when show is true");
    });
}

#[gpui::test]
async fn test_pane_close_active_item(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);

        workspace
            .right_dock()
            .update(cx, |right_dock, cx| right_dock.set_open(true, window, cx));

        panel
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let item_a = cx.new(TestItem::new);
    let item_b = cx.new(TestItem::new);
    let item_a_id = item_a.entity_id();
    let item_b_id = item_b.entity_id();

    pane.update_in(cx, |pane, window, cx| {
        pane.add_item(Box::new(item_a.clone()), true, true, None, window, cx);
        pane.add_item(Box::new(item_b.clone()), true, true, None, window, cx);
    });

    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 2);
        assert_eq!(pane.active_item().unwrap().item_id(), item_b_id);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |_, window, cx| {
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Assert that the `pane::CloseActiveItem` action is handled at the
    // workspace level when one of the dock panels is focused and, in that
    // case, the center pane's active item is closed but the focus is not
    // moved.
    cx.dispatch_action(pane::CloseActiveItem::default());
    cx.run_until_parked();

    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 1);
        assert_eq!(pane.active_item().unwrap().item_id(), item_a_id);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });
}

#[gpui::test]
async fn test_pane_close_active_item_from_dock_with_all_tabs_pinned(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);

        workspace
            .right_dock()
            .update(cx, |right_dock, cx| right_dock.set_open(true, window, cx));

        panel
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    let item_a = cx.new(TestItem::new);
    let item_b = cx.new(TestItem::new);
    let item_b_id = item_b.entity_id();

    pane.update_in(cx, |pane, window, cx| {
        pane.add_item(Box::new(item_a.clone()), true, true, None, window, cx);
        pane.add_item(Box::new(item_b.clone()), true, true, None, window, cx);
        pane.set_pinned_count(2);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    workspace.update_in(cx, |_, window, cx| {
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Every center tab is pinned, so with `close_pinned` unset this must be
    // a no-op. Dispatching it from the focused dock used to panic by
    // re-entering the workspace while it was still mid-update.
    cx.dispatch_action(pane::CloseActiveItem::default());
    cx.run_until_parked();

    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.items_len(), 2);
        assert_eq!(pane.active_item().unwrap().item_id(), item_b_id);
    });
}

#[gpui::test]
async fn test_panel_zoom_preserved_across_workspace_switch(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project_a = Project::test(fs.clone(), [], cx).await;
    let project_b = Project::test(fs, [], cx).await;

    let multi_workspace_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project_a.clone(), window, cx));
    cx.run_until_parked();

    multi_workspace_handle
        .update(cx, |mw, _window, cx| {
            mw.retain_active_workspace(cx);
        })
        .unwrap();

    let workspace_a = multi_workspace_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let _workspace_b = multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.test_add_workspace(project_b, window, cx)
        })
        .unwrap();

    // Switch to workspace A
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            let workspace = mw.workspaces().next().unwrap().clone();
            mw.activate(workspace, None, window, cx);
        })
        .unwrap();

    let cx = &mut VisualTestContext::from_window(multi_workspace_handle.into(), cx);

    // Add a panel to workspace A's right dock and open the dock
    let panel = workspace_a.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace
            .right_dock()
            .update(cx, |dock, cx| dock.set_open(true, window, cx));
        panel
    });

    // Focus the panel through the workspace (matching existing test pattern)
    workspace_a.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    // Zoom the panel
    panel.update_in(cx, |panel, window, cx| {
        panel.set_zoomed(true, window, cx);
    });

    // Verify the panel is zoomed and the dock is open
    workspace_a.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "dock should be open before switch"
        );
        assert!(
            panel.is_zoomed(window, cx),
            "panel should be zoomed before switch"
        );
        assert!(
            panel.read(cx).focus_handle(cx).contains_focused(window, cx),
            "panel should be focused before switch"
        );
    });

    // Switch to workspace B
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            let workspace = mw.workspaces().nth(1).unwrap().clone();
            mw.activate(workspace, None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    // Switch back to workspace A
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            let workspace = mw.workspaces().next().unwrap().clone();
            mw.activate(workspace, None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();

    // Verify the panel is still zoomed and the dock is still open
    workspace_a.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "dock should still be open after switching back"
        );
        assert!(
            panel.is_zoomed(window, cx),
            "panel should still be zoomed after switching back"
        );
    });
}

#[gpui::test]
async fn test_window_title_follows_active_workspace(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root1"), json!({ "a.txt": "" }))
        .await;
    fs.insert_tree(path!("/root2"), json!({ "b.txt": "" }))
        .await;

    let project_a = Project::test(fs.clone(), [path!("/root1").as_ref()], cx).await;
    let project_b = Project::test(fs, [path!("/root2").as_ref()], cx).await;

    let multi_workspace_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project_a.clone(), window, cx));
    let workspace_a = multi_workspace_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let cx = &mut VisualTestContext::from_window(multi_workspace_handle.into(), cx);
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1"));

    // Activating a second workspace must update the shared window's title.
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.test_add_workspace(project_b.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root2"));

    // Switching back must update the title again, even though workspace A's
    // own computed title hasn't changed since it was last active. This is
    // the regression: the per-workspace title cache was stale relative to
    // the shared window title.
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.activate(workspace_a.clone(), None, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1"));
}

#[gpui::test]
async fn test_background_workspace_does_not_clobber_window_title(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/root1"), json!({ "a.txt": "" }))
        .await;
    fs.insert_tree(path!("/root2"), json!({ "b.txt": "" }))
        .await;
    fs.insert_tree(path!("/root3"), json!({ "c.txt": "" }))
        .await;

    let project_a = Project::test(fs.clone(), [path!("/root1").as_ref()], cx).await;
    let project_b = Project::test(fs.clone(), [path!("/root2").as_ref()], cx).await;

    let multi_workspace_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project_a.clone(), window, cx));

    let cx = &mut VisualTestContext::from_window(multi_workspace_handle.into(), cx);
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root1"));

    // Switch to workspace B; workspace A becomes a background workspace whose
    // event subscriptions are still live.
    multi_workspace_handle
        .update(cx, |mw, window, cx| {
            mw.test_add_workspace(project_b.clone(), window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root2"));

    // A title-affecting change in the background workspace A must not touch
    // the shared window's title, which belongs to the active workspace B.
    project_a
        .update(cx, |project, cx| {
            project.find_or_create_worktree(path!("/root3"), true, cx)
        })
        .await
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.window_title().as_deref(), Some("root2"));
}

fn pane_items_paths(pane: &Entity<Pane>, cx: &App) -> Vec<String> {
    pane.read(cx)
        .items()
        .flat_map(|item| {
            item.project_paths(cx)
                .into_iter()
                .map(|path| path.path.display(PathStyle::local()).into_owned())
        })
        .collect()
}

pub fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
    });
}

#[gpui::test]
async fn test_toggle_theme_mode_persists_and_updates_active_theme(cx: &mut TestAppContext) {
    use settings::{ThemeName, ThemeSelection};
    use theme::SystemAppearance;
    use wu_actions::theme::ToggleMode;

    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let settings_fs: Arc<dyn fs::Fs> = fs.clone();

    fs.insert_tree(path!("/root"), json!({ "file.rs": "fn main() {}\n" }))
        .await;

    // Build a test project and workspace view so the test can invoke
    // the workspace action handler the same way the UI would.
    let project = Project::test(fs.clone(), [path!("/root").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // Seed the settings file with a plain static light theme so the
    // first toggle always starts from a known persisted state.
    workspace.update_in(cx, |_workspace, _window, cx| {
        *SystemAppearance::global_mut(cx) = SystemAppearance(theme::Appearance::Light);
        settings::update_settings_file(settings_fs.clone(), cx, |settings, _cx| {
            settings.theme.theme = Some(ThemeSelection::Static(ThemeName("One Light".into())));
        });
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    // Confirm the initial persisted settings contain the static theme
    // we just wrote before any toggling happens.
    let settings_text = SettingsStore::load_settings(&settings_fs).await.unwrap();
    assert!(settings_text.contains(r#""theme": "One Light""#));

    // Toggle once. This should migrate the persisted theme settings
    // into light/dark slots and enable system mode.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_theme_mode(&ToggleMode, window, cx);
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    // 1. Static -> Dynamic
    // this assertion checks theme changed from static to dynamic.
    let settings_text = SettingsStore::load_settings(&settings_fs).await.unwrap();
    let parsed: serde_json::Value = settings::parse_json_with_comments(&settings_text).unwrap();
    assert_eq!(
        parsed["theme"],
        serde_json::json!({
            "mode": "system",
            "light": settings::DEFAULT_LIGHT_THEME,
            "dark": settings::DEFAULT_DARK_THEME
        })
    );

    // 2. Toggle again, suppose it will change the mode to light
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_theme_mode(&ToggleMode, window, cx);
    });
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();

    let settings_text = SettingsStore::load_settings(&settings_fs).await.unwrap();
    assert!(settings_text.contains(r#""mode": "light""#));
}

fn dirty_project_item(id: u64, path: &str, cx: &mut App) -> Entity<TestProjectItem> {
    let item = TestProjectItem::new(id, path, cx);
    item.update(cx, |item, _| {
        item.is_dirty = true;
    });
    item
}

fn new_test_project_item(
    id: u64,
    path: &str,
    worktree_id: WorktreeId,
    cx: &mut App,
) -> Entity<TestProjectItem> {
    let item = TestProjectItem::new(id, path, cx);
    item.update(cx, |item, _| {
        if let Some(ref mut project_path) = item.project_path {
            project_path.worktree_id = worktree_id;
        }
    });
    item
}

#[gpui::test]
async fn test_zoomed_panel_without_pane_preserved_on_center_focus(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());

    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Right, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace
            .right_dock()
            .update(cx, |dock, cx| dock.set_open(true, window, cx));
        panel
    });

    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    pane.update_in(cx, |pane, window, cx| {
        let item = cx.new(TestItem::new);
        pane.add_item(Box::new(item), true, true, None, window, cx);
    });

    // Transfer focus to the panel, then zoom it. Using toggle_panel_focus
    // mirrors the real-world flow and avoids side effects from directly
    // focusing the panel while the center pane is active.
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });

    panel.update_in(cx, |panel, window, cx| {
        panel.set_zoomed(true, window, cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.right_dock().read(cx).is_open());
        assert!(panel.is_zoomed(window, cx));
        assert!(panel.read(cx).focus_handle(cx).contains_focused(window, cx));
    });

    // Simulate a spurious pane::Event::Focus on the center pane while the
    // panel still has focus. This mirrors what happens during macOS window
    // activation: the center pane fires a focus event even though actual
    // focus remains on the dock panel.
    pane.update_in(cx, |_, _, cx| {
        cx.emit(pane::Event::Focus);
    });

    // The dock must remain open because the panel had focus at the time the
    // event was processed. Before the fix, dock_to_preserve was None for
    // panels that don't implement pane(), causing the dock to close.
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Dock should stay open when its zoomed panel (without pane()) still has focus"
        );
        assert!(panel.is_zoomed(window, cx));
    });
}

#[gpui::test]
async fn test_panels_stay_open_after_position_change_and_settings_update(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    // Add two panels to the left dock and open it.
    let (panel_a, panel_b) = workspace.update_in(cx, |workspace, window, cx| {
        let panel_a = cx.new(|cx| TestPanel::new(DockPosition::Left, 100, cx));
        let panel_b = cx.new(|cx| TestPanel::new(DockPosition::Left, 101, cx));
        workspace.add_panel(panel_a.clone(), window, cx);
        workspace.add_panel(panel_b.clone(), window, cx);
        workspace.left_dock().update(cx, |dock, cx| {
            dock.set_open(true, window, cx);
            dock.activate_panel(0, window, cx);
        });
        (panel_a, panel_b)
    });

    workspace.update_in(cx, |workspace, _, cx| {
        assert!(workspace.left_dock().read(cx).is_open());
    });

    // Simulate a feature flag changing default dock positions: both panels
    // move from Left to Right.
    workspace.update_in(cx, |_workspace, _window, cx| {
        panel_a.update(cx, |p, _cx| p.position = DockPosition::Right);
        panel_b.update(cx, |p, _cx| p.position = DockPosition::Right);
        cx.update_global::<SettingsStore, _>(|_, _| {});
    });

    // Both panels should now be in the right dock.
    workspace.update_in(cx, |workspace, _, cx| {
        let right_dock = workspace.right_dock().read(cx);
        assert_eq!(right_dock.panels_len(), 2);
    });

    // Open the right dock and activate panel_b (simulating the user
    // opening the panel after it moved).
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.right_dock().update(cx, |dock, cx| {
            dock.set_open(true, window, cx);
            dock.activate_panel(1, window, cx);
        });
    });

    // Now trigger another SettingsStore change
    workspace.update_in(cx, |_workspace, _window, cx| {
        cx.update_global::<SettingsStore, _>(|_, _| {});
    });

    workspace.update_in(cx, |workspace, _, cx| {
        assert!(
            workspace.right_dock().read(cx).is_open(),
            "Right dock should still be open after a settings change"
        );
        assert_eq!(
            workspace.right_dock().read(cx).panels_len(),
            2,
            "Both panels should still be in the right dock"
        );
    });
}

#[gpui::test]
async fn test_most_recent_active_path_skips_read_only_paths(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "src": { "main.py": "" },
            ".venv": { "lib": { "dep.py": "" } },
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });

    // Configure .venv as read-only
    workspace.update_in(cx, |_workspace, _window, cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store
                .set_user_settings(r#"{"read_only_files": ["**/.venv/**"]}"#, cx)
                .ok();
        });
    });

    let item_dep = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new_in_worktree(
            1001,
            ".venv/lib/dep.py",
            worktree_id,
            cx,
        )])
    });

    // dep.py is active but matches read_only_files → should be skipped
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_dep.clone()), None, true, window, cx);
    });
    let path = workspace.read_with(cx, |workspace, cx| workspace.most_recent_active_path(cx));
    assert_eq!(path, None);
}

#[gpui::test]
async fn test_recent_navigation_history_includes_persisted_paths(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "a.rs": "",
            "b.rs": "",
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/project").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });

    let item_a = cx.new(|cx| {
        TestItem::new(cx).with_project_items(&[TestProjectItem::new_in_worktree(
            1,
            "a.rs",
            worktree_id,
            cx,
        )])
    });
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item_a), None, true, window, cx);
    });

    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        vec![PathBuf::from(path!("/project/a.rs"))]
    );

    workspace.update(cx, |workspace, _| {
        workspace.persisted_recent_navigation_history = vec![
            PathBuf::from(path!("/project/b.rs")),
            PathBuf::from(path!("/project/a.rs")),
            PathBuf::from(path!("/outside/z.rs")),
        ];
    });

    let history = workspace.read_with(cx, |workspace, cx| {
        workspace
            .recent_navigation_history_iter(cx)
            .map(|(project_path, _)| {
                <RelPath as AsRef<Path>>::as_ref(&project_path.path).to_path_buf()
            })
            .collect::<Vec<_>>()
    });

    assert_eq!(history, vec![PathBuf::from("a.rs"), PathBuf::from("b.rs")]);
}

#[gpui::test]
async fn test_active_project_path_changes_are_persisted(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    cx.update(register_serializable_item::<TestItem>);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "a.rs": "",
            "b.rs": "",
        }),
    )
    .await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let path_b = ProjectPath {
        worktree_id,
        path: rel_path("b.rs").into(),
    };

    let database = cx.update(|_, cx| WorkspaceDb::global(cx));
    let workspace_id = database.next_id().await.unwrap();
    workspace.update(cx, |workspace, _| workspace.set_database_id(workspace_id));

    let project_item =
        cx.update(|_, cx| TestProjectItem::new_in_worktree(1, "a.rs", worktree_id, cx));
    let item =
        cx.new(|cx| TestItem::new(cx).with_project_items(std::slice::from_ref(&project_item)));
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(item.clone()), None, true, window, cx);
    });

    cx.executor().advance_clock(SERIALIZATION_THROTTLE_TIME);
    cx.run_until_parked();
    assert_eq!(
        database
            .workspace_for_id(workspace_id)
            .unwrap()
            .recent_navigation_history,
        vec![PathBuf::from(path!("/project/a.rs"))]
    );
    assert!(workspace.read_with(cx, |workspace, _| {
        workspace.last_active_project_path.is_some()
    }));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.clear_navigation_history(window, cx);
        assert!(workspace.persisted_recent_navigation_history.is_empty());
        assert!(workspace.last_active_project_path.is_none());
    });
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateBreadcrumbs);
    });
    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        vec![PathBuf::from(path!("/project/a.rs"))]
    );

    project_item.update(cx, |project_item, _| {
        project_item.project_path = Some(path_b.clone());
    });
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateBreadcrumbs);
    });
    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        vec![
            PathBuf::from(path!("/project/b.rs")),
            PathBuf::from(path!("/project/a.rs")),
        ]
    );

    cx.executor().advance_clock(SERIALIZATION_THROTTLE_TIME);
    cx.run_until_parked();
    let serialized_workspace = database.workspace_for_id(workspace_id).unwrap();
    assert_eq!(
        serialized_workspace.recent_navigation_history,
        vec![
            PathBuf::from(path!("/project/b.rs")),
            PathBuf::from(path!("/project/a.rs")),
        ]
    );

    assert!(workspace.read_with(cx, |workspace, _| {
        workspace._schedule_serialize_workspace.is_none()
    }));
    item.update(cx, |_, cx| {
        cx.emit(ItemEvent::UpdateBreadcrumbs);
    });
    assert!(workspace.read_with(cx, |workspace, _| {
        workspace._schedule_serialize_workspace.is_none()
    }));

    workspace.update(cx, |workspace, _| {
        workspace.persisted_recent_navigation_history.clear();
    });
    workspace
        .update_in(cx, |_, window, cx| {
            Workspace::load_workspace(serialized_workspace, Vec::new(), window, cx)
        })
        .await
        .unwrap();
    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        vec![
            PathBuf::from(path!("/project/b.rs")),
            PathBuf::from(path!("/project/a.rs")),
        ]
    );
}

#[gpui::test]
async fn test_persisted_recent_navigation_history_is_bounded_mru(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/project"), json!({})).await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    for index in 0..=MAX_RECENT_SELECTIONS {
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.remember_navigation_history_path(
                &ProjectPath {
                    worktree_id,
                    path: rel_path(&format!("{index}.rs")).into(),
                },
                cx,
            ));
        });
    }

    let expected = (1..=MAX_RECENT_SELECTIONS)
        .rev()
        .map(|index| PathBuf::from(path!("/project")).join(format!("{index}.rs")))
        .collect::<Vec<_>>();
    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        expected
    );

    workspace.update(cx, |workspace, cx| {
        assert!(workspace.remember_navigation_history_path(
            &ProjectPath {
                worktree_id,
                path: rel_path("10.rs").into(),
            },
            cx,
        ));
    });
    let history = workspace.read_with(cx, |workspace, _| {
        workspace.persisted_recent_navigation_history.clone()
    });
    assert_eq!(history.len(), MAX_RECENT_SELECTIONS);
    assert_eq!(
        history.first(),
        Some(&PathBuf::from(path!("/project/10.rs")))
    );
    assert_eq!(
        history
            .iter()
            .filter(|path| *path == path!("/project/10.rs"))
            .count(),
        1
    );
}

#[gpui::test]
async fn test_project_rename_updates_persisted_navigation_history(cx: &mut gpui::TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/project"),
        json!({
            "dir": { "a.rs": "" },
            "other.rs": "",
        }),
    )
    .await;
    let project = Project::test(fs, [path!("/project").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));
    let (worktree_id, directory_entry_id) = project.update(cx, |project, cx| {
        let worktree_id = project.worktrees(cx).next().unwrap().read(cx).id();
        let directory_path = ProjectPath {
            worktree_id,
            path: rel_path("dir").into(),
        };
        let entry_id = project.entry_for_path(&directory_path, cx).unwrap().id;
        (worktree_id, entry_id)
    });

    workspace.update(cx, |workspace, _| {
        workspace.persisted_recent_navigation_history = vec![
            PathBuf::from(path!("/project/other.rs")),
            PathBuf::from(path!("/project/dir/a.rs")),
            PathBuf::from(path!("/project/renamed/a.rs")),
        ];
    });

    project
        .update(cx, |project, cx| {
            project.rename_entry(
                directory_entry_id,
                ProjectPath {
                    worktree_id,
                    path: rel_path("renamed").into(),
                },
                cx,
            )
        })
        .await
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        workspace.read_with(cx, |workspace, _| {
            workspace.persisted_recent_navigation_history.clone()
        }),
        vec![
            PathBuf::from(path!("/project/other.rs")),
            PathBuf::from(path!("/project/renamed/a.rs")),
        ]
    );
}

#[gpui::test]
async fn test_open_url_or_file_routes_urls(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/root",
        json!({
            "file.txt": "content",
            "subdir": {
                "nested.txt": "nested content"
            }
        }),
    )
    .await;

    let project = Project::test(fs, [path!("/root").as_ref()], cx).await;
    let (workspace, cx) =
        cx.add_window_view(|window, cx| Workspace::test_new(project.clone(), window, cx));

    // Test opening an HTTPS URL - should go to open_url
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_url_or_file("https://example.com", None, window, cx);
    });
    assert_eq!(cx.opened_url(), Some("https://example.com".to_string()));

    // Test opening an HTTP URL - should go to open_url
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_url_or_file("http://example.com", None, window, cx);
    });
    assert_eq!(cx.opened_url(), Some("http://example.com".to_string()));

    // Test opening other URI schemes - should go to open_url
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_url_or_file("mailto:test@example.com", None, window, cx);
    });
    assert_eq!(cx.opened_url(), Some("mailto:test@example.com".to_string()));

    // Test opening a path that doesn't exist and doesn't match project - should fallback to open_url
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_url_or_file("nonexistent.txt", None, window, cx);
    });
    assert_eq!(cx.opened_url(), Some("nonexistent.txt".to_string()));
}

#[gpui::test]
async fn test_serialized_dock_state_not_replayed_over_manual_panel_changes(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.restore_serialized_state(
                DockData {
                    visible: true,
                    active_panel: Some(SecondTestPanel::persistent_name().to_string()),
                    zoom: false,
                },
                window,
                cx,
            );
        });
    });

    let first_panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Bottom, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    let second_panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| SecondTestPanel {
            focus_handle: cx.focus_handle(),
            zoomed: false,
        });
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    workspace.read_with(cx, |workspace, cx| {
        let dock = workspace.bottom_dock().read(cx);
        assert!(dock.is_open());
        assert_eq!(
            dock.active_panel().map(|panel| panel.panel_id()),
            Some(second_panel.entity_id()),
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace
                .bottom_dock()
                .read(cx)
                .active_panel()
                .map(|panel| panel.panel_id()),
            Some(first_panel.entity_id()),
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Bottom, 300, cx));
        workspace.add_panel(panel, window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        let dock = workspace.bottom_dock().read(cx);
        assert!(dock.is_open());
        assert_eq!(
            dock.active_panel().map(|panel| panel.panel_id()),
            Some(first_panel.entity_id()),
        );
    });
}

#[gpui::test]
async fn test_closed_dock_not_reopened_by_late_serialized_panel(cx: &mut gpui::TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.restore_serialized_state(
                DockData {
                    visible: true,
                    active_panel: Some(SecondTestPanel::persistent_name().to_string()),
                    zoom: false,
                },
                window,
                cx,
            );
        });
    });
    workspace.read_with(cx, |workspace, cx| {
        assert!(workspace.bottom_dock().read(cx).is_open());
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .bottom_dock()
            .update(cx, |dock, cx| dock.set_open(false, window, cx));
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| SecondTestPanel {
            focus_handle: cx.focus_handle(),
            zoomed: false,
        });
        workspace.add_panel(panel, window, cx);
    });

    workspace.read_with(cx, |workspace, cx| {
        assert!(!workspace.bottom_dock().read(cx).is_open());
    });
}

#[gpui::test]
async fn test_stale_serialized_dock_state_discarded_when_panel_loading_finishes(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.restore_serialized_state(
                DockData {
                    visible: true,
                    active_panel: Some(SecondTestPanel::persistent_name().to_string()),
                    zoom: false,
                },
                window,
                cx,
            );
        });
    });

    workspace.update(cx, |workspace, cx| {
        workspace.finish_dock_restoration(cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| SecondTestPanel {
            focus_handle: cx.focus_handle(),
            zoomed: false,
        });
        workspace.add_panel(panel, window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        assert_eq!(
            workspace
                .bottom_dock()
                .read(cx)
                .active_panel()
                .map(|panel| panel.panel_id()),
            None,
            "stale dock restoration state should not replay after panel loading finished",
        );
    });
}

#[gpui::test]
async fn test_serialized_state_for_missing_panel_dropped_after_restoration_finishes(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    workspace.update(cx, |workspace, cx| {
        workspace.finish_dock_restoration(cx);
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.restore_serialized_state(
                DockData {
                    visible: true,
                    active_panel: Some(SecondTestPanel::persistent_name().to_string()),
                    zoom: false,
                },
                window,
                cx,
            );
        });
    });
    workspace.read_with(cx, |workspace, cx| {
        let dock = workspace.bottom_dock().read(cx);
        assert!(
            !dock.is_open(),
            "dock must not open for a panel that can no longer register",
        );
    });

    workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| SecondTestPanel {
            focus_handle: cx.focus_handle(),
            zoomed: false,
        });
        workspace.add_panel(panel, window, cx);
    });
    workspace.read_with(cx, |workspace, cx| {
        assert!(
            !workspace.bottom_dock().read(cx).is_open(),
            "stale dock state must not replay when the panel registers much later",
        );
    });
}

#[gpui::test]
async fn test_serialized_zoom_not_applied_while_waiting_for_serialized_panel(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

    let first_panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| TestPanel::new(DockPosition::Bottom, 100, cx));
        workspace.add_panel(panel.clone(), window, cx);
        workspace.toggle_panel_focus::<TestPanel>(window, cx);
        panel
    });

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.bottom_dock().update(cx, |dock, cx| {
            dock.restore_serialized_state(
                DockData {
                    visible: true,
                    active_panel: Some(SecondTestPanel::persistent_name().to_string()),
                    zoom: true,
                },
                window,
                cx,
            );
        });
    });
    workspace.read_with(cx, |_, cx| {
        assert!(
            !first_panel.read(cx).zoomed,
            "serialized zoom should not apply to another panel while the serialized active panel is loading",
        );
    });

    let second_panel = workspace.update_in(cx, |workspace, window, cx| {
        let panel = cx.new(|cx| SecondTestPanel {
            focus_handle: cx.focus_handle(),
            zoomed: false,
        });
        workspace.add_panel(panel.clone(), window, cx);
        panel
    });
    workspace.read_with(cx, |workspace, cx| {
        let dock = workspace.bottom_dock().read(cx);
        assert!(dock.is_open());
        assert_eq!(
            dock.active_panel().map(|panel| panel.panel_id()),
            Some(second_panel.entity_id()),
        );
        assert!(!first_panel.read(cx).zoomed);
        assert!(second_panel.read(cx).zoomed);
    });
}

struct SecondTestPanel {
    focus_handle: FocusHandle,
    zoomed: bool,
}

impl EventEmitter<PanelEvent> for SecondTestPanel {}

impl Focusable for SecondTestPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SecondTestPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("second-test-panel")
            .track_focus(&self.focus_handle(cx))
    }
}

impl Panel for SecondTestPanel {
    fn persistent_name() -> &'static str {
        "SecondTestPanel"
    }

    fn panel_key() -> &'static str {
        "SecondTestPanel"
    }

    fn position(&self, _: &Window, _: &App) -> DockPosition {
        DockPosition::Bottom
    }

    fn position_is_valid(&self, _: DockPosition) -> bool {
        true
    }

    fn set_position(&mut self, _: DockPosition, _: &mut Window, _: &mut Context<Self>) {}

    fn default_size(&self, _: &Window, _: &App) -> Pixels {
        px(300.)
    }

    fn icon(&self, _: &Window, _: &App) -> Option<ui::IconName> {
        None
    }

    fn icon_tooltip(&self, _: &Window, _: &App) -> Option<&'static str> {
        None
    }

    fn toggle_action(&self) -> Box<dyn Action> {
        crate::dock::test::ToggleTestPanel.boxed_clone()
    }

    fn activation_priority(&self) -> u32 {
        200
    }

    fn is_zoomed(&self, _: &Window, _: &App) -> bool {
        self.zoomed
    }

    fn set_zoomed(&mut self, zoomed: bool, _: &mut Window, _: &mut Context<Self>) {
        self.zoomed = zoomed;
    }
}
