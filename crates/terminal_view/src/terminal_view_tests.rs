use super::*;
use gpui::{TestAppContext, UpdateGlobal, VisualTestContext};
use project::{Entry, Project, ProjectPath, Worktree};
use remote::RemoteClient;
use std::path::{Path, PathBuf};
use util::paths::PathStyle;
use util::rel_path::RelPath;
use workspace::item::test::{TestItem, TestProjectItem};
use workspace::{AppState, MultiWorkspace, SelectedEntry};

fn expected_drop_text(paths: &[PathBuf]) -> String {
    let mut text = String::new();
    for path in paths {
        text.push(' ');
        text.push_str(&shlex::try_quote(path.to_str().unwrap()).unwrap());
    }
    text.push(' ');
    text
}

fn assert_drop_writes_to_terminal(
    pane: &Entity<Pane>,
    terminal_view_index: usize,
    terminal: &Entity<Terminal>,
    dropped: &dyn Any,
    expected_text: &str,
    window: &mut Window,
    cx: &mut Context<MultiWorkspace>,
) {
    let _ = terminal.update(cx, |terminal, _| terminal.take_input_log());

    let handled = pane.update(cx, |pane, cx| {
        pane.item_for_index(terminal_view_index)
            .unwrap()
            .handle_drop(pane, dropped, window, cx)
    });
    assert!(handled, "handle_drop should return true for {:?}", dropped);

    let mut input_log = terminal.update(cx, |terminal, _| terminal.take_input_log());
    assert_eq!(input_log.len(), 1, "expected exactly one write to terminal");
    let written =
        String::from_utf8(input_log.remove(0)).expect("terminal write should be valid UTF-8");
    assert_eq!(written, expected_text);
}

// DEC private mode 1049: a program writes this to enter the alternate screen buffer.
const ENTER_ALT_SCREEN: &[u8] = b"\x1b[?1049h";

// CSI `1;2A` = cursor-up with the xterm Shift modifier (`1 + 1` for Shift).
const SHIFT_UP_ESCAPE: &[u8] = b"\x1b[1;2A";

#[gpui::test]
async fn edit_menu_copy_and_paste_are_available_when_terminal_is_focused(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;
    let (_pane, terminal, _terminal_view) =
        add_display_only_terminal(&project, window_handle, true, cx);

    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        assert!(window.is_action_available(&editor::actions::Copy, cx));
        assert!(window.is_action_available(&editor::actions::Paste, cx));

        cx.write_to_clipboard(gpui::ClipboardItem::new_string("foo".to_string()));
        terminal.update(cx, |terminal, _| terminal.take_input_log());
        window.dispatch_action(Box::new(editor::actions::Paste), cx);
    });
    cx.run_until_parked();

    cx.update(|_, cx| {
        let input_log = terminal.update(cx, |terminal, _| terminal.take_input_log());
        assert_eq!(input_log, vec![b"foo".to_vec()]);
    });
}

#[gpui::test]
async fn shift_up_scrolls_history_in_normal_screen(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;
    cx.update(load_default_keymap);
    let (_pane, terminal, _terminal_view) =
        add_display_only_terminal(&project, window_handle, true, cx);

    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.run_until_parked();

    let output = (0..200)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    cx.update(|window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.write_output(output.as_bytes(), cx);
            terminal.sync(window, cx);
        });
    });
    terminal.read_with(&cx, |terminal, _| {
        assert!(!terminal.last_content.mode.contains(Modes::ALT_SCREEN));
        assert_eq!(terminal.last_content.display_offset, 0);
    });

    cx.simulate_keystrokes("shift-up");
    cx.update(|window, cx| {
        terminal.update(cx, |terminal, cx| terminal.sync(window, cx));
    });

    assert_eq!(
        terminal.read_with(&cx, |terminal, _| terminal.last_content.display_offset),
        1,
        "shift-up should scroll terminal history in the normal screen",
    );
    assert!(
        terminal
            .update(&mut cx, |terminal, _| terminal.take_input_log())
            .is_empty(),
        "shift-up in the normal screen should not be forwarded to the shell",
    );
}

#[gpui::test]
async fn shift_up_is_forwarded_to_program_in_alt_screen(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;
    cx.update(load_default_keymap);
    let (_pane, terminal, _terminal_view) =
        add_display_only_terminal(&project, window_handle, true, cx);

    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.write_output(ENTER_ALT_SCREEN, cx);
            terminal.sync(window, cx);
        });
    });
    terminal.read_with(&cx, |terminal, _| {
        assert!(terminal.last_content.mode.contains(Modes::ALT_SCREEN));
    });

    cx.simulate_keystrokes("shift-up");
    assert_eq!(
        terminal.update(&mut cx, |terminal, _| terminal.take_input_log()),
        vec![SHIFT_UP_ESCAPE.to_vec()],
        "shift-up should be forwarded to the program in the alternate screen",
    );
}

#[cfg(target_os = "linux")]
#[gpui::test]
async fn ctrl_q_is_forwarded_to_terminal_not_quit(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;
    cx.update(load_default_keymap);
    let (_pane, terminal, _terminal_view) =
        add_display_only_terminal(&project, window_handle, true, cx);

    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.run_until_parked();

    cx.simulate_keystrokes("ctrl-q");
    assert_eq!(
        terminal.update(&mut cx, |terminal, _| terminal.take_input_log()),
        vec![vec![0x11]],
        "ctrl-q in a focused terminal should send 0x11 to the PTY, not trigger zed::Quit",
    );
}

#[gpui::test]
async fn altgr_character_input_is_not_swallowed_as_meta_sequence(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.terminal.get_or_insert_default().option_as_meta = Some(true);
            });
        });
    });
    let (_pane, terminal, _terminal_view) =
        add_display_only_terminal(&project, window_handle, true, cx);

    let mut cx = VisualTestContext::from_window(window_handle.into(), cx);
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    cx.run_until_parked();

    let mut altgr_a = Keystroke::parse("ctrl-alt-a").unwrap();
    altgr_a.key_char = Some("ą".to_string());

    let propagate = cx.update(|window, cx| {
        window
            .dispatch_event(
                gpui::PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: altgr_a.clone(),
                    is_held: false,
                    prefer_character_input: true,
                }),
                cx,
            )
            .propagate
    });
    assert!(
        propagate,
        "a keystroke that produced a character must propagate so the platform can commit the text",
    );
    assert_eq!(
        terminal.update(&mut cx, |terminal, _| terminal.take_input_log()),
        Vec::<Vec<u8>>::new(),
        "AltGr-produced characters must not be sent as meta escape sequences",
    );

    let propagate = cx.update(|window, cx| {
        window
            .dispatch_event(
                gpui::PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: altgr_a,
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            )
            .propagate
    });
    assert!(!propagate);
    assert_eq!(
        terminal.update(&mut cx, |terminal, _| terminal.take_input_log()),
        vec![b"\x1b\x01".to_vec()],
        "ctrl-alt-a without character input preference is still sent as meta ctrl-a",
    );
}

// Working directory calculation tests

// No Worktrees in project -> home_dir()
#[gpui::test]
async fn no_worktree(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let active_entry = project.read(cx).active_entry();

        //Make sure environment is as expected
        assert!(active_entry.is_none());
        assert!(workspace.worktrees(cx).next().is_none());

        let res = default_working_directory(workspace, cx);
        assert_eq!(res, dirs::home_dir());
        let res = first_project_directory(workspace, cx);
        assert_eq!(res, None);
    });
}

#[gpui::test]
async fn remote_no_worktree_uses_remote_shell_default_cwd(
    cx: &mut TestAppContext,
    server_cx: &mut TestAppContext,
) {
    let (_project, workspace) = init_remote_test(cx, server_cx).await;

    cx.read(|cx| {
        let workspace = workspace.read(cx);

        assert!(workspace.project().read(cx).is_remote());
        assert!(workspace.worktrees(cx).next().is_none());
        assert_eq!(default_working_directory(workspace, cx), None);
    });
}

// No active entry, but a worktree, worktree is a file -> parent directory
#[gpui::test]
async fn no_active_entry_worktree_is_file(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;

    create_file_wt(project.clone(), "/root.txt", cx).await;
    cx.read(|cx| {
        let workspace = workspace.read(cx);
        let active_entry = project.read(cx).active_entry();

        //Make sure environment is as expected
        assert!(active_entry.is_none());
        assert!(workspace.worktrees(cx).next().is_some());

        let res = default_working_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/").to_path_buf()));
        let res = first_project_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/").to_path_buf()));
    });
}

// No active entry, but a worktree, worktree is a folder -> worktree_folder
#[gpui::test]
async fn no_active_entry_worktree_is_dir(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;

    let (_wt, _entry) = create_folder_wt(project.clone(), "/root/", cx).await;
    cx.update(|cx| {
        let workspace = workspace.read(cx);
        let active_entry = project.read(cx).active_entry();

        assert!(active_entry.is_none());
        assert!(workspace.worktrees(cx).next().is_some());

        let res = default_working_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root/").to_path_buf()));
        let res = first_project_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root/").to_path_buf()));
    });
}

// Active entry with a work tree, worktree is a file -> worktree_folder()
#[gpui::test]
async fn active_entry_worktree_is_file(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;

    let (_wt, _entry) = create_folder_wt(project.clone(), "/root1/", cx).await;
    let (wt2, entry2) = create_file_wt(project.clone(), "/root2.txt", cx).await;
    insert_active_entry_for(wt2, entry2, project.clone(), cx);

    cx.update(|cx| {
        let workspace = workspace.read(cx);
        let active_entry = project.read(cx).active_entry();

        assert!(active_entry.is_some());

        let res = default_working_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root1/").to_path_buf()));
        let res = first_project_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root1/").to_path_buf()));
    });
}

// Active entry, with a worktree, worktree is a folder -> worktree_folder
#[gpui::test]
async fn active_entry_worktree_is_dir(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;

    let (_wt, _entry) = create_folder_wt(project.clone(), "/root1/", cx).await;
    let (wt2, entry2) = create_folder_wt(project.clone(), "/root2/", cx).await;
    insert_active_entry_for(wt2, entry2, project.clone(), cx);

    cx.update(|cx| {
        let workspace = workspace.read(cx);
        let active_entry = project.read(cx).active_entry();

        assert!(active_entry.is_some());

        let res = default_working_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root2/").to_path_buf()));
        let res = first_project_directory(workspace, cx);
        assert_eq!(res, Some(Path::new("/root1/").to_path_buf()));
    });
}

// active_entry_directory: No active entry -> returns None (used by CurrentFileDirectory)
#[gpui::test]
async fn active_entry_directory_no_active_entry(cx: &mut TestAppContext) {
    let (project, _workspace) = init_test(cx).await;

    let (_wt, _entry) = create_folder_wt(project.clone(), "/root/", cx).await;

    cx.update(|cx| {
        assert!(project.read(cx).active_entry().is_none());

        let res = project.read(cx).active_entry_directory(cx);
        assert_eq!(res, None);
    });
}

// active_entry_directory: Active entry is file -> returns parent directory (used by CurrentFileDirectory)
#[gpui::test]
async fn active_entry_directory_active_file(cx: &mut TestAppContext) {
    let (project, _workspace) = init_test(cx).await;

    let (wt, _entry) = create_folder_wt(project.clone(), "/root/", cx).await;
    let entry = create_file_in_worktree(wt.clone(), "src/main.rs", cx).await;
    insert_active_entry_for(wt, entry, project.clone(), cx);

    cx.update(|cx| {
        let res = project.read(cx).active_entry_directory(cx);
        assert_eq!(res, Some(Path::new("/root/src").to_path_buf()));
    });
}

// active_entry_directory: Active entry is directory -> returns that directory (used by CurrentFileDirectory)
#[gpui::test]
async fn active_entry_directory_active_dir(cx: &mut TestAppContext) {
    let (project, _workspace) = init_test(cx).await;

    let (wt, entry) = create_folder_wt(project.clone(), "/root/", cx).await;
    insert_active_entry_for(wt, entry, project.clone(), cx);

    cx.update(|cx| {
        let res = project.read(cx).active_entry_directory(cx);
        assert_eq!(res, Some(Path::new("/root/").to_path_buf()));
    });
}

/// Creates a worktree with 1 file: /root.txt
pub async fn init_test(cx: &mut TestAppContext) -> (Entity<Project>, Entity<Workspace>) {
    let (project, workspace, _) = init_test_with_window(cx).await;
    (project, workspace)
}

fn load_default_keymap(cx: &mut App) {
    cx.bind_keys(
        settings::KeymapFile::load_asset_allow_partial_failure(settings::DEFAULT_KEYMAP_PATH, cx)
            .unwrap(),
    );
}

fn add_display_only_terminal(
    project: &Entity<Project>,
    window_handle: gpui::WindowHandle<MultiWorkspace>,
    focus: bool,
    cx: &mut TestAppContext,
) -> (Entity<Pane>, Entity<Terminal>, Entity<TerminalView>) {
    let project = project.clone();
    window_handle
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let active_pane = workspace.read(cx).active_pane().clone();

            let terminal = cx.new(|cx| {
                terminal::TerminalBuilder::new_display_only(
                    CursorShape::default(),
                    terminal::terminal_settings::AlternateScroll::On,
                    None,
                    0,
                    cx.background_executor(),
                    PathStyle::local(),
                )
                .subscribe(cx)
            });
            let terminal_view = cx.new(|cx| {
                TerminalView::new(
                    terminal.clone(),
                    workspace.downgrade(),
                    None,
                    project.downgrade(),
                    window,
                    cx,
                )
            });

            active_pane.update(cx, |pane, cx| {
                pane.add_item(
                    Box::new(terminal_view.clone()),
                    true,
                    false,
                    None,
                    window,
                    cx,
                );
            });

            if focus {
                let focus_handle = terminal_view.read(cx).focus_handle.clone();
                focus_handle.focus(window, cx);
            }

            (active_pane, terminal, terminal_view)
        })
        .unwrap()
}

/// Creates a worktree with 1 file /root.txt and returns the project, workspace, and window handle.
async fn init_test_with_window(
    cx: &mut TestAppContext,
) -> (
    Entity<Project>,
    Entity<Workspace>,
    gpui::WindowHandle<MultiWorkspace>,
) {
    let params = cx.update(AppState::test);
    cx.update(|cx| {
        theme_settings::init(theme::LoadThemes::JustBase, cx);
    });

    let project = Project::test(params.fs.clone(), [], cx).await;
    let window_handle =
        cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    (project, workspace, window_handle)
}

async fn init_remote_test(
    cx: &mut TestAppContext,
    server_cx: &mut TestAppContext,
) -> (Entity<Project>, Entity<Workspace>) {
    cx.update(|cx| {
        release_channel::init(semver::Version::new(0, 0, 0), cx);
    });
    server_cx.update(|cx| {
        release_channel::init(semver::Version::new(0, 0, 0), cx);
    });

    let params = cx.update(AppState::test);
    let (opts, server_session, connect_guard) = RemoteClient::fake_server(cx, server_cx);
    let ping_handler = server_cx.new(|_| ());
    server_session.add_request_handler::<rpc::proto::Ping, _, _, _>(
        ping_handler.downgrade(),
        |_entity, _envelope, _cx| async { Ok(rpc::proto::Ack {}) },
    );
    drop(connect_guard);

    let remote_client = RemoteClient::connect_mock(opts, cx).await;
    let project = cx.update(|cx| {
        Project::remote(
            remote_client,
            params.client.clone(),
            params.node_runtime.clone(),
            params.user_store.clone(),
            params.languages.clone(),
            params.fs.clone(),
            false,
            cx,
        )
    });

    let window_handle = cx.add_window({
        let params = params.clone();
        let project_for_workspace = project.clone();
        move |window, cx| {
            window.activate_window();
            let workspace = cx.new(|cx| {
                Workspace::new(
                    None,
                    project_for_workspace.clone(),
                    params.clone(),
                    window,
                    cx,
                )
            });
            MultiWorkspace::new(workspace, window, cx)
        }
    });
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    (project, workspace)
}

/// Creates a file in the given worktree and returns its entry.
async fn create_file_in_worktree(
    worktree: Entity<Worktree>,
    relative_path: impl AsRef<Path>,
    cx: &mut TestAppContext,
) -> Entry {
    cx.update(|cx| {
        worktree.update(cx, |worktree, cx| {
            worktree.create_entry(
                RelPath::new(relative_path.as_ref(), PathStyle::local())
                    .unwrap()
                    .as_ref()
                    .into(),
                false,
                None,
                cx,
            )
        })
    })
    .await
    .unwrap()
    .into_included()
    .unwrap()
}

/// Creates a worktree with 1 folder: /root{suffix}/
async fn create_folder_wt(
    project: Entity<Project>,
    path: impl AsRef<Path>,
    cx: &mut TestAppContext,
) -> (Entity<Worktree>, Entry) {
    create_wt(project, true, path, cx).await
}

/// Creates a worktree with 1 file: /root{suffix}.txt
async fn create_file_wt(
    project: Entity<Project>,
    path: impl AsRef<Path>,
    cx: &mut TestAppContext,
) -> (Entity<Worktree>, Entry) {
    create_wt(project, false, path, cx).await
}

async fn create_wt(
    project: Entity<Project>,
    is_dir: bool,
    path: impl AsRef<Path>,
    cx: &mut TestAppContext,
) -> (Entity<Worktree>, Entry) {
    let (wt, _) = project
        .update(cx, |project, cx| {
            project.find_or_create_worktree(path, true, cx)
        })
        .await
        .unwrap();

    let entry = cx
        .update(|cx| {
            wt.update(cx, |wt, cx| {
                wt.create_entry(RelPath::empty_arc(), is_dir, None, cx)
            })
        })
        .await
        .unwrap()
        .into_included()
        .unwrap();

    (wt, entry)
}

pub fn insert_active_entry_for(
    wt: Entity<Worktree>,
    entry: Entry,
    project: Entity<Project>,
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        let p = ProjectPath {
            worktree_id: wt.read(cx).id(),
            path: entry.path,
        };
        project.update(cx, |project, cx| project.set_active_path(Some(p), cx));
    });
}

// Terminal drag/drop test

#[gpui::test]
async fn test_handle_drop_writes_paths_for_all_drop_types(cx: &mut TestAppContext) {
    let (project, _workspace, window_handle) = init_test_with_window(cx).await;

    let (worktree, _) = create_folder_wt(project.clone(), "/root/", cx).await;
    let first_entry = create_file_in_worktree(worktree.clone(), "first.txt", cx).await;
    let second_entry = create_file_in_worktree(worktree.clone(), "second.txt", cx).await;

    let worktree_id = worktree.read_with(cx, |worktree, _| worktree.id());
    let first_path = project
        .read_with(cx, |project, cx| {
            project.absolute_path(
                &ProjectPath {
                    worktree_id,
                    path: first_entry.path.clone(),
                },
                cx,
            )
        })
        .unwrap();
    let second_path = project
        .read_with(cx, |project, cx| {
            project.absolute_path(
                &ProjectPath {
                    worktree_id,
                    path: second_entry.path.clone(),
                },
                cx,
            )
        })
        .unwrap();

    let (active_pane, terminal, terminal_view) =
        add_display_only_terminal(&project, window_handle, false, cx);

    let tab_item = window_handle
        .update(cx, |_, window, cx| {
            let tab_project_item = cx.new(|_| TestProjectItem {
                entry_id: Some(second_entry.id),
                project_path: Some(ProjectPath {
                    worktree_id,
                    path: second_entry.path.clone(),
                }),
                is_dirty: false,
            });
            let tab_item = cx.new(|cx| TestItem::new(cx).with_project_items(&[tab_project_item]));
            active_pane.update(cx, |pane, cx| {
                pane.add_item(Box::new(tab_item.clone()), true, false, None, window, cx);
            });
            tab_item
        })
        .unwrap();

    cx.run_until_parked();

    window_handle
        .update(cx, |multi_workspace, window, cx| {
            let workspace = multi_workspace.workspace().clone();
            let terminal_view_index = active_pane.read(cx).index_for_item(&terminal_view).unwrap();
            let dragged_tab_index = active_pane.read(cx).index_for_item(&tab_item).unwrap();

            assert!(
                workspace.read(cx).pane_for(&terminal_view).is_some(),
                "terminal view not registered with workspace after run_until_parked"
            );

            // Dragging an external file should write its path to the terminal
            let external_paths = ExternalPaths(vec![first_path.clone()].into());
            assert_drop_writes_to_terminal(
                &active_pane,
                terminal_view_index,
                &terminal,
                &external_paths,
                &expected_drop_text(std::slice::from_ref(&first_path)),
                window,
                cx,
            );

            // Dragging a tab should write the path of the tab's item to the terminal
            let dragged_tab = DraggedTab {
                pane: active_pane.clone(),
                item: Box::new(tab_item.clone()),
                ix: dragged_tab_index,
                detail: 0,
                is_active: false,
            };
            assert_drop_writes_to_terminal(
                &active_pane,
                terminal_view_index,
                &terminal,
                &dragged_tab,
                &expected_drop_text(std::slice::from_ref(&second_path)),
                window,
                cx,
            );

            // Dragging multiple selections should write both paths to the terminal
            let dragged_selection = DraggedSelection {
                active_selection: SelectedEntry {
                    worktree_id,
                    entry_id: first_entry.id,
                },
                marked_selections: Arc::from([
                    SelectedEntry {
                        worktree_id,
                        entry_id: first_entry.id,
                    },
                    SelectedEntry {
                        worktree_id,
                        entry_id: second_entry.id,
                    },
                ]),
            };
            assert_drop_writes_to_terminal(
                &active_pane,
                terminal_view_index,
                &terminal,
                &dragged_selection,
                &expected_drop_text(&[first_path.clone(), second_path.clone()]),
                window,
                cx,
            );

            // Dropping a project entry should write the entry's path to the terminal
            let dropped_entry_id = first_entry.id;
            assert_drop_writes_to_terminal(
                &active_pane,
                terminal_view_index,
                &terminal,
                &dropped_entry_id,
                &expected_drop_text(&[first_path]),
                window,
                cx,
            );
        })
        .unwrap();
}

// Terminal rename tests

#[gpui::test]
async fn test_custom_title_initially_none(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, _cx| {
        assert!(view.custom_title().is_none());
    });
}

#[gpui::test]
async fn test_set_custom_title(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, cx| {
        view.set_custom_title(Some("frontend".to_string()), cx);
        assert_eq!(view.custom_title(), Some("frontend"));
    });
}

#[gpui::test]
async fn test_set_custom_title_empty_becomes_none(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, cx| {
        view.set_custom_title(Some("test".to_string()), cx);
        assert_eq!(view.custom_title(), Some("test"));

        view.set_custom_title(Some("".to_string()), cx);
        assert!(view.custom_title().is_none());

        view.set_custom_title(Some("  ".to_string()), cx);
        assert!(view.custom_title().is_none());
    });
}

#[gpui::test]
async fn test_custom_title_marks_needs_serialize(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, cx| {
        view.needs_serialize = false;
        view.set_custom_title(Some("new_label".to_string()), cx);
        assert!(view.needs_serialize);
    });
}

#[gpui::test]
async fn test_tab_content_uses_custom_title(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, cx| {
        view.set_custom_title(Some("my-server".to_string()), cx);
        let text = view.tab_content_text(0, cx);
        assert_eq!(text.as_ref(), "my-server");
    });

    terminal_view.update(cx, |view, cx| {
        view.set_custom_title(None, cx);
        let text = view.tab_content_text(0, cx);
        assert_ne!(text.as_ref(), "my-server");
    });
}

async fn draw_standalone_terminal(
    output: &[u8],
    cx: &mut TestAppContext,
) -> (gpui::Bounds<Pixels>, gpui::Size<Pixels>) {
    let (project, workspace) = init_test(cx).await;
    let terminal = cx.new(|cx| {
        terminal::TerminalBuilder::new_display_only(
            CursorShape::default(),
            terminal::terminal_settings::AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });
    terminal.update(cx, |terminal, cx| {
        terminal.write_output(output, cx);
    });

    let (terminal_view, cx) = cx.add_window_view(|window, cx| {
        TerminalView::new(
            terminal.clone(),
            workspace.downgrade(),
            None,
            project.downgrade(),
            window,
            cx,
        )
    });

    let draw_size = gpui::size(px(400.), px(201.));
    cx.simulate_resize(draw_size);
    cx.draw(gpui::Point::default(), draw_size, |_, _| {
        terminal_view.clone().into_any_element()
    });
    cx.run_until_parked();
    cx.draw(gpui::Point::default(), draw_size, |_, _| {
        terminal_view.clone().into_any_element()
    });

    let bounds = terminal.read_with(cx, |terminal, _| {
        terminal.last_content().terminal_bounds.bounds
    });
    (bounds, draw_size)
}

#[gpui::test]
async fn test_short_standalone_terminal_stays_top_anchored_on_resize(cx: &mut TestAppContext) {
    let (bounds, _) = draw_standalone_terminal(b"$ ", cx).await;
    assert_eq!(bounds.origin.y, px(0.));
}

#[gpui::test]
async fn test_full_standalone_terminal_stays_bottom_anchored_on_resize(cx: &mut TestAppContext) {
    let (bounds, draw_size) = draw_standalone_terminal(
        b"one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n",
        cx,
    )
    .await;
    assert!(bounds.origin.y > px(0.));
    assert_eq!(bounds.bottom(), draw_size.height);
}

#[gpui::test]
async fn test_short_alt_screen_stays_bottom_anchored_on_resize(cx: &mut TestAppContext) {
    let (bounds, draw_size) = draw_standalone_terminal(b"\x1b[?1049h$ ", cx).await;
    assert!(bounds.origin.y > px(0.));
    assert_eq!(bounds.bottom(), draw_size.height);
}

#[gpui::test]
async fn test_inline_terminal_displays_all_of_its_lines(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;
    let terminal = cx.new(|cx| {
        terminal::TerminalBuilder::new_display_only(
            CursorShape::default(),
            terminal::terminal_settings::AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });
    let (terminal_view, cx) = cx.add_window_view(|window, cx| {
        let mut terminal_view = TerminalView::new(
            terminal.clone(),
            workspace.downgrade(),
            None,
            project.downgrade(),
            window,
            cx,
        );
        terminal_view.set_embedded_mode(None, cx);
        terminal_view
    });

    for _ in 1..=20 {
        terminal.update(cx, |terminal, cx| {
            terminal.write_output(b"line\n", cx);
        });
        cx.draw(
            gpui::Point::default(),
            gpui::size(px(400.), px(100.)),
            |_, _| terminal_view.clone().into_any_element(),
        );
        terminal.read_with(cx, |terminal, _| {
            assert_eq!(terminal.viewport_lines(), terminal.total_lines());
        })
    }
}

#[gpui::test]
async fn test_inline_terminal_shrinks_after_clear(cx: &mut TestAppContext) {
    let (project, workspace) = init_test(cx).await;
    let terminal = cx.new(|cx| {
        terminal::TerminalBuilder::new_display_only(
            CursorShape::default(),
            terminal::terminal_settings::AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });
    let (terminal_view, cx) = cx.add_window_view(|window, cx| {
        let mut terminal_view = TerminalView::new(
            terminal.clone(),
            workspace.downgrade(),
            None,
            project.downgrade(),
            window,
            cx,
        );
        terminal_view.set_embedded_mode(None, cx);
        terminal_view
    });

    for _ in 1..=20 {
        terminal.update(cx, |terminal, cx| {
            terminal.write_output(b"line\n", cx);
        });
        cx.draw(
            gpui::Point::default(),
            gpui::size(px(400.), px(100.)),
            |_, _| terminal_view.clone().into_any_element(),
        );
    }
    terminal.read_with(cx, |terminal, _| {
        assert_eq!(terminal.total_lines(), 21);
    });

    terminal.update(cx, |terminal, _| terminal.clear());
    for _ in 1..=2 {
        cx.draw(
            gpui::Point::default(),
            gpui::size(px(400.), px(100.)),
            |_, _| terminal_view.clone().into_any_element(),
        );
    }
    terminal.read_with(cx, |terminal, _| {
        assert_eq!(terminal.total_lines(), 1);
        assert_eq!(terminal.viewport_lines(), 1);
    });
}

#[gpui::test]
async fn test_tab_content_shows_terminal_title_when_custom_title_directly_set_empty(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();

    let (project, workspace) = init_test(cx).await;

    let terminal = project
        .update(cx, |project, cx| project.create_terminal_shell(None, cx))
        .await
        .unwrap();

    let terminal_view = cx
        .add_window(|window, cx| {
            TerminalView::new(
                terminal,
                workspace.downgrade(),
                None,
                project.downgrade(),
                window,
                cx,
            )
        })
        .root(cx)
        .unwrap();

    terminal_view.update(cx, |view, cx| {
        view.custom_title = Some("".to_string());
        let text = view.tab_content_text(0, cx);
        assert!(
            !text.is_empty(),
            "Tab should show terminal title, not empty string; got: '{}'",
            text
        );
    });

    terminal_view.update(cx, |view, cx| {
        view.custom_title = Some("   ".to_string());
        let text = view.tab_content_text(0, cx);
        assert!(
            !text.is_empty() && text.as_ref() != "   ",
            "Tab should show terminal title, not whitespace; got: '{}'",
            text
        );
    });
}
