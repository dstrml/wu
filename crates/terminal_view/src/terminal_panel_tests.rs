use std::num::NonZero;

use super::*;
use crate::persistence::{SerializedPane, SerializedPaneGroup};
use gpui::{TestAppContext, UpdateGlobal as _, VisualTestContext};
use pretty_assertions::assert_eq;
use project::FakeFs;
use settings::SettingsStore;
use workspace::{MultiWorkspace, WorkspaceId};

#[test]
fn test_prepare_empty_task() {
    let input = SpawnInTerminal::default();
    let shell = Shell::System;

    let result = prepare_task_for_spawn(&input, &shell, false);

    let expected_shell = util::get_system_shell();
    assert_eq!(result.env, HashMap::default());
    assert_eq!(result.cwd, None);
    assert_eq!(result.shell, Shell::System);
    assert_eq!(
        result.command,
        Some(expected_shell.clone()),
        "Empty tasks should spawn a -i shell"
    );
    assert_eq!(result.args, Vec::<String>::new());
    assert_eq!(
        result.command_label, expected_shell,
        "We show the shell launch for empty commands"
    );
}

#[gpui::test]
async fn test_bypass_max_tabs_limit(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    set_max_tabs(cx, Some(3));

    for _ in 0..5 {
        let task = window_handle
            .update(cx, |_, window, cx| {
                terminal_panel.update(cx, |panel, cx| {
                    panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
                })
            })
            .unwrap();
        task.await.unwrap();
    }

    cx.run_until_parked();

    let item_count =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    assert_eq!(
        item_count, 5,
        "Terminal panel should bypass max_tabs limit and have all 5 terminals"
    );
}

#[cfg(unix)]
#[test]
fn test_prepare_script_like_task() {
    let user_command = r#"REPO_URL=$(git remote get-url origin | sed -e \"s/^git@\\(.*\\):\\(.*\\)\\.git$/https:\\/\\/\\1\\/\\2/\"); COMMIT_SHA=$(git log -1 --format=\"%H\" -- \"${ZED_RELATIVE_FILE}\"); echo \"${REPO_URL}/blob/${COMMIT_SHA}/${ZED_RELATIVE_FILE}#L${ZED_ROW}-$(echo $(($(wc -l <<< \"$ZED_SELECTED_TEXT\") + $ZED_ROW - 1)))\" | xclip -selection clipboard"#.to_string();
    let expected_cwd = PathBuf::from("/some/work");

    let input = SpawnInTerminal {
        command: Some(user_command.clone()),
        cwd: Some(expected_cwd.clone()),
        ..SpawnInTerminal::default()
    };
    let shell = Shell::System;

    let result = prepare_task_for_spawn(&input, &shell, false);

    let system_shell = util::get_system_shell();
    assert_eq!(result.env, HashMap::default());
    assert_eq!(result.cwd, Some(expected_cwd));
    assert_eq!(result.shell, Shell::System);
    assert_eq!(result.command, Some(system_shell.clone()));
    assert_eq!(
        result.args,
        vec!["-i".to_string(), "-c".to_string(), user_command.clone()],
        "User command should have been moved into the arguments, as we're spawning a new -i shell",
    );
    assert_eq!(
        result.command_label,
        format!(
            "{system_shell} {interactive}-c '{user_command}'",
            interactive = if cfg!(windows) { "" } else { "-i " }
        ),
        "We want to show to the user the entire command spawned"
    );
}

#[gpui::test]
async fn renders_error_if_default_shell_fails(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.terminal.get_or_insert_default().project.shell =
                    Some(settings::Shell::Program("__nonexistent_shell__".to_owned()));
            });
        });
    });

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap_err();

    window_handle
        .update(cx, |_, _, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                assert!(
                    terminal_panel
                        .active_pane
                        .read(cx)
                        .items()
                        .any(|item| item.downcast::<FailedToSpawnTerminal>().is_some()),
                    "should spawn `FailedToSpawnTerminal` pane"
                );
                assert_eq!(terminal_panel.pending_terminals_to_add, 0);
            })
        })
        .unwrap();
}

#[gpui::test]
async fn test_failed_task_spawn_does_not_leak_pending_terminal_count(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.add_terminal_task(
                    SpawnInTerminal {
                        command: Some("__nonexistent_program__".to_owned()),
                        ..SpawnInTerminal::default()
                    },
                    RevealStrategy::Never,
                    window,
                    cx,
                )
            })
        })
        .unwrap()
        .await
        .unwrap_err();

    cx.run_until_parked();
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        assert_eq!(terminal_panel.pending_terminals_to_add, 0);
        assert_eq!(terminal_panel.active_pane.read(cx).items_len(), 0);
    });
}

#[gpui::test]
async fn test_pending_terminal_count_tracks_spawn_lifecycle(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    let task = window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                let task =
                    terminal_panel.add_terminal_shell(false, None, RevealStrategy::Never, window, cx);
                assert_eq!(
                    terminal_panel.pending_terminals_to_add, 1,
                    "pending count should be incremented synchronously to avoid double default terminal spawns"
                );
                assert!(!terminal_panel.has_no_terminals(cx));
                task
            })
        })
        .unwrap();
    task.await.unwrap();

    cx.run_until_parked();
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        assert_eq!(terminal_panel.pending_terminals_to_add, 0);
        assert_eq!(terminal_panel.active_pane.read(cx).items_len(), 1);
    });
}

#[gpui::test]
async fn test_pending_terminal_count_resets_when_spawn_cancelled(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                let task = terminal_panel.add_terminal_shell(
                    false,
                    None,
                    RevealStrategy::Never,
                    window,
                    cx,
                );
                assert_eq!(terminal_panel.pending_terminals_to_add, 1);
                drop(task);
            })
        })
        .unwrap();

    cx.run_until_parked();
    terminal_panel.read_with(cx, |terminal_panel, _| {
        assert_eq!(terminal_panel.pending_terminals_to_add, 0);
    });
}

#[gpui::test]
async fn test_load_without_serialized_state_does_not_persist_empty_state(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let serialization_key = window_handle
        .update(cx, |multi_workspace, _, cx| {
            TerminalPanel::serialization_key(multi_workspace.workspace().read(cx)).unwrap()
        })
        .unwrap();

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().downgrade();
            window.spawn(cx, async move |cx| {
                TerminalPanel::load(workspace, cx.clone()).await
            })
        })
        .unwrap()
        .await
        .unwrap();

    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();

    terminal_panel.read_with(cx, |terminal_panel, cx| {
        assert!(!terminal_panel.restoring);
        assert_eq!(terminal_panel.active_pane.read(cx).items_len(), 0);
    });
    let serialized_state = cx
        .update(|cx| KeyValueStore::global(cx))
        .read_kvp(&serialization_key)
        .unwrap();
    assert_eq!(serialized_state, None);
}

#[gpui::test]
async fn test_terminal_added_during_restore_is_serialized_after_restore(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let serialization_key = window_handle
        .update(cx, |multi_workspace, _, cx| {
            TerminalPanel::serialization_key(multi_workspace.workspace().read(cx)).unwrap()
        })
        .unwrap();

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.restoring = true;
                terminal_panel.add_terminal_shell(false, None, RevealStrategy::Never, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap();

    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let suppressed_state = cx
        .update(|cx| KeyValueStore::global(cx))
        .read_kvp(&serialization_key)
        .unwrap();
    assert_eq!(
        suppressed_state, None,
        "serialization should stay suppressed while the panel is restoring"
    );

    let default_shell_task = window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.finish_restoration(false, window, cx)
            })
        })
        .unwrap();
    assert!(
        default_shell_task.is_none(),
        "no default terminal should spawn when a terminal already exists"
    );

    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    let serialized_state = cx
        .update(|cx| KeyValueStore::global(cx))
        .read_kvp(&serialization_key)
        .unwrap();
    assert!(
        serialized_state.is_some(),
        "terminal added during restore must be serialized once restoration finishes"
    );
}

#[gpui::test]
async fn test_legacy_serialized_restore_keeps_interim_terminal_active(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.add_terminal_shell(false, None, RevealStrategy::Never, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap();
    let interim_item_id = terminal_panel.read_with(cx, |terminal_panel, cx| {
        let pane = terminal_panel.active_pane.read(cx);
        assert_eq!(pane.items_len(), 1);
        pane.active_item().unwrap().item_id()
    });

    let restored_items = window_handle
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let project = workspace.read(cx).project().clone();
            deserialize_terminal_panel(
                workspace.downgrade(),
                project,
                WorkspaceId::default(),
                SerializedTerminalPanel {
                    items: SerializedItems::NoSplits(vec![12345]),
                    active_item_id: Some(12345),
                },
                terminal_panel.downgrade(),
                window,
                cx,
            )
        })
        .unwrap()
        .await
        .unwrap();
    cx.run_until_parked();

    assert_eq!(restored_items, 1);
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        let pane = terminal_panel.active_pane.read(cx);
        assert_eq!(pane.items_len(), 2);
        assert_eq!(
            pane.active_item().map(|item| item.item_id()),
            Some(interim_item_id),
            "interim terminal must stay active after a legacy format restore"
        );
    });
}

#[gpui::test]
async fn test_split_restore_grafts_interim_pane(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.add_terminal_shell(false, None, RevealStrategy::Never, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap();
    let interim_pane =
        terminal_panel.read_with(cx, |terminal_panel, _| terminal_panel.active_pane.clone());

    let restored_items = window_handle
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let project = workspace.read(cx).project().clone();
            deserialize_terminal_panel(
                workspace.downgrade(),
                project,
                WorkspaceId::default(),
                SerializedTerminalPanel {
                    items: SerializedItems::WithSplits(SerializedPaneGroup::Pane(SerializedPane {
                        active: true,
                        children: vec![12345],
                        active_item: Some(12345),
                        pinned_count: 0,
                    })),
                    active_item_id: None,
                },
                terminal_panel.downgrade(),
                window,
                cx,
            )
        })
        .unwrap()
        .await
        .unwrap();
    cx.run_until_parked();

    assert_eq!(restored_items, 1);
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        let panes = terminal_panel.center.panes();
        assert_eq!(
            panes.len(),
            2,
            "both the restored pane and the interim pane must survive"
        );
        let interim_panes_kept = panes.iter().filter(|pane| **pane == &interim_pane).count();
        assert_eq!(
            interim_panes_kept, 1,
            "interim pane must be grafted into the restored center"
        );
        assert_eq!(interim_pane.read(cx).items_len(), 1);
        assert_ne!(
            terminal_panel.active_pane, interim_pane,
            "unfocused interim pane must not become the active pane"
        );
    });
}

#[gpui::test]
async fn test_local_terminal_in_local_project(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                cx.new(|cx| TerminalPanel::new(workspace, window, cx))
            })
        })
        .unwrap();

    let result = window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                terminal_panel.add_terminal_shell(true, None, RevealStrategy::Always, window, cx)
            })
        })
        .unwrap()
        .await;

    assert!(
        result.is_ok(),
        "local terminal should successfully create in local project"
    );
}

struct FocusOnlyModal {
    focus_handle: gpui::FocusHandle,
}
impl gpui::EventEmitter<gpui::DismissEvent> for FocusOnlyModal {}
impl gpui::Focusable for FocusOnlyModal {
    fn focus_handle(&self, _: &gpui::App) -> gpui::FocusHandle {
        self.focus_handle.clone()
    }
}
impl Render for FocusOnlyModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().track_focus(&self.focus_handle)
    }
}
impl workspace::ModalView for FocusOnlyModal {}

async fn open_center_display_terminal(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    workspace
        .update_in(cx, |workspace, window, cx| {
            TerminalPanel::add_center_terminal(workspace, window, cx, |_, cx| {
                let terminal = cx.new(|cx| {
                    terminal::TerminalBuilder::new_display_only(
                        terminal::terminal_settings::CursorShape::default(),
                        terminal::terminal_settings::AlternateScroll::On,
                        None,
                        0,
                        cx.background_executor(),
                        util::paths::PathStyle::local(),
                    )
                    .subscribe(cx)
                });
                gpui::Task::ready(Ok(terminal))
            })
        })
        .await
        .unwrap();
    cx.run_until_parked();
}

#[gpui::test]
async fn test_center_terminal_keeps_focus_on_active_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window_handle
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    let modal_focus_handle = workspace.update_in(cx, |workspace, window, cx| {
        let focus_handle = cx.focus_handle();
        workspace.toggle_modal(window, cx, {
            let focus_handle = focus_handle.clone();
            move |_, _| FocusOnlyModal { focus_handle }
        });
        focus_handle
    });

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(workspace.has_active_modal(window, cx));
        assert!(
            modal_focus_handle.is_focused(window),
            "the modal should hold focus before the terminal is created"
        );
    });

    open_center_display_terminal(&workspace, cx).await;

    workspace.update_in(cx, |_, window, _| {
        assert!(
            modal_focus_handle.is_focused(window),
            "a background center terminal must not steal focus from an active modal"
        );
    });
}

#[gpui::test]
async fn test_center_terminal_takes_focus_without_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window_handle
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    open_center_display_terminal(&workspace, cx).await;

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.has_active_modal(window, cx));
        let terminal_view = workspace
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<TerminalView>())
            .expect("the new center terminal should be the active item");
        assert!(
            terminal_view.focus_handle(cx).contains_focused(window, cx),
            "with no modal open, a new center terminal should take focus"
        );
    });
}

#[gpui::test]
async fn test_panel_terminal_keeps_focus_on_active_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;
    let workspace = window_handle
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .expect("Failed to read workspace");
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    let modal_focus_handle = workspace.update_in(cx, |workspace, window, cx| {
        let focus_handle = cx.focus_handle();
        workspace.toggle_modal(window, cx, {
            let focus_handle = focus_handle.clone();
            move |_, _| FocusOnlyModal { focus_handle }
        });
        focus_handle
    });

    terminal_panel
        .update_in(cx, |terminal_panel, window, cx| {
            terminal_panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
        })
        .await
        .expect("Failed to spawn a panel terminal");
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.has_active_modal(window, cx),
            "a panel terminal that finishes spawning must not dismiss an active modal"
        );
        assert!(
            modal_focus_handle.is_focused(window),
            "a panel terminal that finishes spawning must not steal focus from an active modal"
        );
    });
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        assert_eq!(
            terminal_panel.active_pane.read(cx).items_len(),
            1,
            "the terminal should still be added to the panel"
        );
    });
}

#[gpui::test]
async fn test_panel_terminal_takes_focus_without_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    terminal_panel
        .update_in(cx, |terminal_panel, window, cx| {
            terminal_panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
        })
        .await
        .expect("Failed to spawn a panel terminal");
    cx.run_until_parked();

    terminal_panel.update_in(cx, |terminal_panel, window, cx| {
        let terminal_view = terminal_panel
            .active_pane
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<TerminalView>())
            .expect("the new terminal should be the active panel item");
        assert!(
            terminal_view.focus_handle(cx).contains_focused(window, cx),
            "with no modal open, a new panel terminal should take focus"
        );
    });
}

#[gpui::test]
async fn test_task_terminal_keeps_focus_on_active_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;
    let workspace = window_handle
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .expect("Failed to read workspace");
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    let modal_focus_handle = workspace.update_in(cx, |workspace, window, cx| {
        let focus_handle = cx.focus_handle();
        workspace.toggle_modal(window, cx, {
            let focus_handle = focus_handle.clone();
            move |_, _| FocusOnlyModal { focus_handle }
        });
        focus_handle
    });

    terminal_panel
        .update_in(cx, |terminal_panel, window, cx| {
            terminal_panel.add_terminal_task(echo_task(), RevealStrategy::Always, window, cx)
        })
        .await
        .expect("Failed to spawn a task terminal");
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.has_active_modal(window, cx),
            "a task terminal that finishes spawning must not dismiss an active modal"
        );
        assert!(
            modal_focus_handle.is_focused(window),
            "a task terminal that finishes spawning must not steal focus from an active modal"
        );
    });
    terminal_panel.read_with(cx, |terminal_panel, cx| {
        assert_eq!(
            terminal_panel.active_pane.read(cx).items_len(),
            1,
            "the task terminal should still be added to the panel"
        );
    });
}

#[gpui::test]
async fn test_task_terminal_takes_focus_without_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    terminal_panel
        .update_in(cx, |terminal_panel, window, cx| {
            terminal_panel.add_terminal_task(echo_task(), RevealStrategy::Always, window, cx)
        })
        .await
        .expect("Failed to spawn a task terminal");
    cx.run_until_parked();

    terminal_panel.update_in(cx, |terminal_panel, window, cx| {
        let terminal_view = terminal_panel
            .active_pane
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<TerminalView>())
            .expect("the new task terminal should be the active panel item");
        assert!(
            terminal_view.focus_handle(cx).contains_focused(window, cx),
            "with no modal open, a new task terminal should take focus"
        );
    });
}

#[gpui::test]
async fn test_finished_restoration_keeps_focus_on_active_modal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;
    let workspace = window_handle
        .update(cx, |multi_workspace, _, _| {
            multi_workspace.workspace().clone()
        })
        .expect("Failed to read workspace");
    let cx = &mut VisualTestContext::from_window(window_handle.into(), cx);

    terminal_panel
        .update_in(cx, |terminal_panel, window, cx| {
            terminal_panel.add_terminal_shell(false, None, RevealStrategy::Never, window, cx)
        })
        .await
        .expect("Failed to spawn a panel terminal");
    workspace.update_in(cx, |workspace, window, cx| {
        workspace.open_panel::<TerminalPanel>(window, cx);
    });
    cx.run_until_parked();

    let modal_focus_handle = workspace.update_in(cx, |workspace, window, cx| {
        let focus_handle = cx.focus_handle();
        workspace.toggle_modal(window, cx, {
            let focus_handle = focus_handle.clone();
            move |_, _| FocusOnlyModal { focus_handle }
        });
        focus_handle
    });
    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.active_item(cx).is_none()
                && workspace
                    .is_dock_at_position_open(terminal_panel.read(cx).position(window, cx), cx),
            "the restoration focus conditions should hold, otherwise this test is vacuous"
        );
    });

    window_handle
        .update(cx, |_, window, cx| {
            let workspace = workspace.downgrade();
            let terminal_panel = terminal_panel.downgrade();
            window.spawn(cx, async move |cx| {
                TerminalPanel::restore_serialized_state(workspace, terminal_panel, cx).await
            })
        })
        .expect("Failed to restore serialized state")
        .await
        .expect("Failed to restore serialized state");
    cx.run_until_parked();

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(
            workspace.has_active_modal(window, cx),
            "finishing restoration must not dismiss an active modal"
        );
        assert!(
            modal_focus_handle.is_focused(window),
            "finishing restoration must not steal focus from an active modal"
        );
    });
}

// On Windows `echo` is a shell builtin rather than an executable, so spawning it directly fails.
fn echo_task() -> SpawnInTerminal {
    let (command, args) = if cfg!(windows) {
        ("cmd.exe", vec!["/C".to_owned(), "echo".to_owned()])
    } else {
        ("echo", Vec::new())
    };
    SpawnInTerminal {
        command: Some(command.to_owned()),
        args,
        ..SpawnInTerminal::default()
    }
}

async fn init_workspace_with_panel(
    cx: &mut TestAppContext,
) -> (gpui::WindowHandle<MultiWorkspace>, Entity<TerminalPanel>) {
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;
    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));

    let terminal_panel = window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let panel = cx.new(|cx| TerminalPanel::new(workspace, window, cx));
                workspace.add_panel(panel.clone(), window, cx);
                panel
            })
        })
        .expect("Failed to initialize workspace with terminal panel");

    (window_handle, terminal_panel)
}

#[gpui::test]
async fn test_terminal_panel_starts_open_follows_setting(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                assert!(
                    !terminal_panel.starts_open(window, cx),
                    "terminal panel should not start open by default"
                );
            });
        })
        .expect("Failed to read terminal panel starts_open default");

    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.terminal.get_or_insert_default().starts_open = Some(true);
        });
    });

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |terminal_panel, cx| {
                assert!(
                    terminal_panel.starts_open(window, cx),
                    "terminal panel should start open when configured"
                );
            });
        })
        .expect("Failed to read configured terminal panel starts_open");
}

#[gpui::test]
async fn test_new_terminal_opens_in_panel_by_default(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    let panel_items_before =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());
    let center_items_before = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::new_terminal(
                    workspace,
                    &workspace::NewTerminal::default(),
                    window,
                    cx,
                );
            })
        })
        .expect("Failed to dispatch new_terminal");

    cx.run_until_parked();

    let panel_items_after =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());
    let center_items_after = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    assert_eq!(
        panel_items_after,
        panel_items_before + 1,
        "Terminal should be added to the panel when no center terminal is focused"
    );
    assert_eq!(
        center_items_after, center_items_before,
        "Center pane should not gain a new terminal"
    );
}

#[gpui::test]
async fn test_new_terminal_opens_in_center_when_center_terminal_focused(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::add_center_terminal(workspace, window, cx, |project, cx| {
                    project.create_terminal_shell(None, cx)
                })
            })
        })
        .expect("Failed to update workspace")
        .await
        .expect("Failed to create center terminal");
    cx.run_until_parked();

    let center_items_before = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");
    assert_eq!(center_items_before, 1, "Center pane should have 1 terminal");

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let active_item = workspace
                    .active_pane()
                    .read(cx)
                    .active_item()
                    .expect("Center pane should have an active item");
                let terminal_view = active_item
                    .downcast::<TerminalView>()
                    .expect("Active center item should be a TerminalView");
                window.focus(&terminal_view.focus_handle(cx), cx);
            })
        })
        .expect("Failed to focus terminal view");
    cx.run_until_parked();

    let panel_items_before =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::new_terminal(
                    workspace,
                    &workspace::NewTerminal::default(),
                    window,
                    cx,
                );
            })
        })
        .expect("Failed to dispatch new_terminal");
    cx.run_until_parked();

    let center_items_after = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");
    let panel_items_after =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    assert_eq!(
        center_items_after,
        center_items_before + 1,
        "New terminal should be added to the center pane"
    );
    assert_eq!(
        panel_items_after, panel_items_before,
        "Terminal panel should not gain a new terminal"
    );
}

#[gpui::test]
async fn test_new_terminal_opens_in_panel_when_panel_focused(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |panel, cx| {
                panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
            })
        })
        .expect("Failed to update workspace")
        .await
        .expect("Failed to create panel terminal");
    cx.run_until_parked();

    window_handle
        .update(cx, |_, window, cx| {
            window.focus(&terminal_panel.read(cx).focus_handle(cx), cx);
        })
        .expect("Failed to focus terminal panel");
    cx.run_until_parked();

    let panel_items_before =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    let center_items_before = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::new_terminal(
                    workspace,
                    &workspace::NewTerminal::default(),
                    window,
                    cx,
                );
            })
        })
        .expect("Failed to dispatch new_terminal");
    cx.run_until_parked();

    let panel_items_after =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());
    let center_items_after = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    assert_eq!(
        panel_items_after,
        panel_items_before + 1,
        "New terminal should be added to the panel when panel is focused"
    );
    assert_eq!(
        center_items_after, center_items_before,
        "Center pane should not gain a new terminal"
    );
}

#[gpui::test]
async fn test_new_local_terminal_opens_in_center_when_center_terminal_focused(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::add_center_terminal(workspace, window, cx, |project, cx| {
                    project.create_terminal_shell(None, cx)
                })
            })
        })
        .expect("Failed to update workspace")
        .await
        .expect("Failed to create center terminal");
    cx.run_until_parked();

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let active_item = workspace
                    .active_pane()
                    .read(cx)
                    .active_item()
                    .expect("Center pane should have an active item");
                let terminal_view = active_item
                    .downcast::<TerminalView>()
                    .expect("Active center item should be a TerminalView");
                window.focus(&terminal_view.focus_handle(cx), cx);
            })
        })
        .expect("Failed to focus terminal view");
    cx.run_until_parked();

    let center_items_before = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");
    let panel_items_before =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::new_terminal(
                    workspace,
                    &workspace::NewTerminal { local: true },
                    window,
                    cx,
                );
            })
        })
        .expect("Failed to dispatch new_terminal with local=true");
    cx.run_until_parked();

    let center_items_after = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");
    let panel_items_after =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());

    assert_eq!(
        center_items_after,
        center_items_before + 1,
        "New local terminal should be added to the center pane"
    );
    assert_eq!(
        panel_items_after, panel_items_before,
        "Terminal panel should not gain a new terminal"
    );
}

#[gpui::test]
async fn test_new_terminal_opens_in_panel_when_panel_focused_and_center_has_terminal(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    init_test(cx);

    let (window_handle, terminal_panel) = init_workspace_with_panel(cx).await;

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::add_center_terminal(workspace, window, cx, |project, cx| {
                    project.create_terminal_shell(None, cx)
                })
            })
        })
        .expect("Failed to update workspace")
        .await
        .expect("Failed to create center terminal");
    cx.run_until_parked();

    window_handle
        .update(cx, |_, window, cx| {
            terminal_panel.update(cx, |panel, cx| {
                panel.add_terminal_shell(false, None, RevealStrategy::Always, window, cx)
            })
        })
        .expect("Failed to update workspace")
        .await
        .expect("Failed to create panel terminal");
    cx.run_until_parked();

    window_handle
        .update(cx, |_, window, cx| {
            window.focus(&terminal_panel.read(cx).focus_handle(cx), cx);
        })
        .expect("Failed to focus terminal panel");
    cx.run_until_parked();

    let panel_items_before =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());
    let center_items_before = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                TerminalPanel::new_terminal(
                    workspace,
                    &workspace::NewTerminal::default(),
                    window,
                    cx,
                );
            })
        })
        .expect("Failed to dispatch new_terminal");
    cx.run_until_parked();

    let panel_items_after =
        terminal_panel.read_with(cx, |panel, cx| panel.active_pane.read(cx).items_len());
    let center_items_after = window_handle
        .read_with(cx, |multi_workspace, cx| {
            multi_workspace
                .workspace()
                .read(cx)
                .active_pane()
                .read(cx)
                .items_len()
        })
        .expect("Failed to read center pane items");

    assert_eq!(
        panel_items_after,
        panel_items_before + 1,
        "New terminal should go to panel when panel is focused, even if center has a terminal"
    );
    assert_eq!(
        center_items_after, center_items_before,
        "Center pane should not gain a new terminal when panel is focused"
    );
}

fn set_max_tabs(cx: &mut TestAppContext, value: Option<usize>) {
    cx.update_global(|store: &mut SettingsStore, cx| {
        store.update_user_settings(cx, |settings| {
            settings.workspace.max_tabs = value.map(|v| NonZero::new(v).unwrap())
        });
    });
}

pub fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        crate::init(cx);
    });
}
