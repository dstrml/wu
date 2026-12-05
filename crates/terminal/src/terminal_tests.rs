use std::time::Duration;

use super::*;
use crate::{
    Cell, Content, IndexedCell, TerminalBounds, TerminalBuilder, content_index_for_mouse,
    rgb_for_index,
};
use collections::HashMap;
use gpui::{ClipboardItem, Entity, Pixels, TestAppContext, VisualTestContext, bounds, point, size};
use parking_lot::Mutex;
use rand::{Rng, distr, rngs::StdRng};
use task::{Shell, ShellBuilder};

#[test]
fn test_init_command_startup_marker_commands_do_not_contain_marker() {
    let marker_id = 42;
    let marker = init_command_startup_marker(marker_id);

    for shell_kind in [
        ShellKind::Posix,
        ShellKind::Csh,
        ShellKind::Tcsh,
        ShellKind::Rc,
        ShellKind::Fish,
        ShellKind::PowerShell,
        ShellKind::Pwsh,
        ShellKind::Nushell,
        ShellKind::Cmd,
        ShellKind::Xonsh,
        ShellKind::Elvish,
    ] {
        let command = init_command_startup_marker_command(shell_kind, marker_id);
        assert!(
            !command.contains(&marker),
            "startup marker command for {shell_kind:?} should not contain the full marker, got {command:?}"
        );
    }
}

#[gpui::test]
async fn test_init_command_startup_marker_ignores_echoed_command(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });
    let marker_id = 4242;
    let marker = init_command_startup_marker(marker_id);
    let command = init_command_startup_marker_command(ShellKind::Posix, marker_id);
    let (startup_tx, startup_rx) = async_channel::bounded(1);

    terminal.update(cx, |terminal, cx| {
        terminal.init_command_startup_marker = Some(marker.clone());
        terminal.init_command_startup_tx = Some(startup_tx);
        terminal.write_output(command.as_bytes(), cx);
    });
    assert!(matches!(
        startup_rx.try_recv(),
        Err(async_channel::TryRecvError::Empty)
    ));

    terminal.update(cx, |terminal, cx| {
        terminal.write_output(marker.as_bytes(), cx);
    });
    assert!(startup_rx.try_recv().is_ok());
}

#[test]
fn test_normalize_path_command_name() {
    assert_eq!(normalize_path_command_name("claude"), Some("claude".into()));
    assert_eq!(normalize_path_command_name("Cargo"), Some("cargo".into()));
    assert_eq!(normalize_path_command_name("node.exe"), Some("node".into()));
    assert_eq!(
        normalize_path_command_name("my-agent_cli.1"),
        Some("my-agent_cli.1".into())
    );
    assert_eq!(normalize_path_command_name("./local-agent"), None);
    assert_eq!(normalize_path_command_name("../local-agent"), None);
    assert_eq!(normalize_path_command_name("/usr/local/bin/cargo"), None);
    assert_eq!(
        normalize_path_command_name("target\\debug\\agent.exe"),
        None
    );
    assert_eq!(normalize_path_command_name(".hidden-agent"), None);
    assert_eq!(normalize_path_command_name("agent with spaces"), None);
    assert_eq!(normalize_path_command_name("zsh"), Some("zsh".into()));
    assert_eq!(normalize_path_command_name("-zsh"), None);
    assert_eq!(normalize_path_command_name("pwsh.exe"), Some("pwsh".into()));
}

#[test]
fn test_foreground_process_command_from_interpreter_wrapper() {
    assert_eq!(
        foreground_process_command_from_argv(&[
            "node".to_string(),
            "/opt/homebrew/lib/node_modules/@google/gemini-cli/dist/index.js".to_string(),
        ]),
        Some("gemini".to_string())
    );
    assert_eq!(
        foreground_process_command_from_argv(&[
            "python3".to_string(),
            "/Users/me/.local/bin/codex.py".to_string(),
        ]),
        Some("codex".to_string())
    );
    assert_eq!(
        foreground_process_command_from_argv(&[
            "node".to_string(),
            "/Users/me/private-project/scripts/customer-data-export.js".to_string(),
        ]),
        Some("customer-data-export".to_string())
    );
}

#[cfg(not(target_os = "windows"))]
fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = settings::SettingsStore::test(cx);
        cx.set_global(settings_store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
    });
}

/// Helper to build a test terminal running a shell command.
async fn build_test_terminal(
    cx: &mut TestAppContext,
    command: &str,
    args: &[&str],
) -> Entity<Terminal> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (program, args) =
        ShellBuilder::new(&Shell::System, false).build(Some(command.to_owned()), &args);
    build_test_terminal_with_arguments(cx, program, args).await
}

async fn build_test_terminal_with_arguments(
    cx: &mut TestAppContext,
    program: String,
    args: Vec<String>,
) -> Entity<Terminal> {
    let mode = TerminalMode::task(SpawnInTerminal {
        command: Some(program.clone()),
        args: args.clone(),
        ..Default::default()
    });
    let builder = cx
        .update(|cx| {
            TerminalBuilder::new(
                None,
                mode,
                task::Shell::WithArguments {
                    program,
                    args,
                    title_override: None,
                },
                HashMap::default(),
                SettingsCursorShape::default(),
                AlternateScroll::On,
                None,
                vec![],
                Duration::ZERO,
                false,
                0,
                cx,
                vec![],
                PathStyle::local(),
            )
        })
        .await
        .unwrap();
    cx.new(|cx| builder.subscribe(cx))
}

/// Builds a non-PTY (`no_pty`) task terminal, exercising the path used by
/// headless hosts (e.g. the eval CLI) where PTY allocation fails with
/// `ENOTTY`. The command runs as a plain subprocess whose piped output is
/// pumped into the emulator.
#[cfg(not(target_os = "windows"))]
async fn build_test_subprocess_terminal(
    cx: &mut TestAppContext,
    program: String,
    args: Vec<String>,
) -> Entity<Terminal> {
    let mode = TerminalMode::task(SpawnInTerminal {
        command: Some(program.clone()),
        args: args.clone(),
        ..Default::default()
    });
    let builder = cx
        .update(|cx| {
            cx.set_global(HeadlessTerminal(true));
            TerminalBuilder::new(
                None,
                mode,
                task::Shell::WithArguments {
                    program,
                    args,
                    title_override: None,
                },
                HashMap::default(),
                SettingsCursorShape::default(),
                AlternateScroll::On,
                None,
                vec![],
                Duration::ZERO,
                false,
                0,
                cx,
                vec![],
                PathStyle::local(),
            )
        })
        .await
        .unwrap();
    cx.new(|cx| builder.subscribe(cx))
}

#[test]
fn test_convert_lf_to_crlf_preserves_split_crlf() {
    let mut previous_byte_was_cr = false;
    assert_eq!(
        convert_lf_to_crlf(b"one\n", &mut previous_byte_was_cr),
        b"one\r\n"
    );
    assert!(!previous_byte_was_cr);

    let mut previous_byte_was_cr = false;
    assert_eq!(
        convert_lf_to_crlf(b"two\r", &mut previous_byte_was_cr),
        b"two\r"
    );
    assert!(previous_byte_was_cr);
    assert_eq!(
        convert_lf_to_crlf(b"\nthree", &mut previous_byte_was_cr),
        b"\nthree"
    );
    assert!(!previous_byte_was_cr);
}

/// Regression test for the agent terminal failing with `Not a tty (os error
/// 25)` in headless/eval sandboxes: a `no_pty` task terminal must run
/// without a PTY, capture stdout, and report its exit status.
#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_no_pty_task_terminal_captures_output(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (program, args) = ShellBuilder::new(&Shell::System, false)
        .non_interactive()
        .build(Some("echo hello-from-subprocess".to_owned()), &[]);
    let terminal = build_test_subprocess_terminal(cx, program, args).await;

    assert!(
        !terminal.update(cx, |term, _| term.is_pty()),
        "no_pty terminal should not be PTY-backed"
    );
    let exit_status = terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));
    assert_eq!(exit_status.await, Some(ExitStatus::default()));
    assert_content_eventually(&terminal, "hello-from-subprocess", cx).await;
}

fn init_terminal_test(cx: &mut TestAppContext, output: &[u8]) -> Entity<Terminal> {
    cx.update(|cx| {
        let settings_store = settings::SettingsStore::test(cx);
        cx.set_global(settings_store);
    });

    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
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

    cx.run_until_parked();

    terminal.update(cx, |terminal, _cx| {
        let term_lock = terminal.term.lock();
        terminal.last_content = make_content(&term_lock, &terminal.last_content);
        drop(term_lock);

        let terminal_bounds = TerminalBounds::new(
            px(20.0),
            px(10.0),
            bounds(point(px(0.0), px(0.0)), size(px(400.0), px(400.0))),
        );
        terminal.last_content.terminal_bounds = terminal_bounds;
        terminal.events.clear();
        terminal.take_pty_write_log();
    });

    terminal
}

fn init_terminal_test_with_window<'a>(
    cx: &'a mut TestAppContext,
    initial_content: &[u8],
) -> (Entity<Terminal>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        let settings_store = settings::SettingsStore::test(cx);
        cx.set_global(settings_store);
    });

    cx.executor().allow_parking();

    let window = cx.add_empty_window();
    let builder = window.update(|window, cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            window.window_handle().window_id().as_u64(),
            cx.background_executor(),
            PathStyle::local(),
        )
    });
    let terminal = window.new(|cx| builder.subscribe(cx));

    terminal.update(window, |term, cx| {
        term.write_output(initial_content, cx);
    });

    (terminal, window)
}

fn left_mouse_down_at(
    terminal: &mut Terminal,
    position: GpuiPoint<Pixels>,
    cx: &mut Context<Terminal>,
) {
    let mouse_down = MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: true,
    };
    terminal.mouse_down(&mouse_down, cx);
}

fn left_mouse_up_at(
    terminal: &mut Terminal,
    position: GpuiPoint<Pixels>,
    cx: &mut Context<Terminal>,
) {
    let mouse_up = MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::none(),
        click_count: 1,
    };
    terminal.mouse_up(&mouse_up, cx);
}

fn left_mouse_drag_to(
    terminal: &mut Terminal,
    position: GpuiPoint<Pixels>,
    cx: &mut Context<Terminal>,
) {
    let region = terminal.last_content.terminal_bounds.bounds;
    let drag_event = MouseMoveEvent {
        position,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::none(),
    };
    terminal.mouse_drag(&drag_event, region, cx);
}

/// A left click that jitters by a pixel or two (e.g. the window-focusing
/// click) must not begin a selection, otherwise `copy_on_select` would
/// overwrite the clipboard. Regression test for #58970.
#[gpui::test]
async fn test_terminal_click_jitter_does_not_start_selection(cx: &mut TestAppContext) {
    let terminal = init_terminal_test(cx, b"hello world\r\n");

    terminal.update(cx, |terminal, cx| {
        left_mouse_down_at(terminal, point(px(50.0), px(10.0)), cx);
        terminal.events.clear();

        // One pixel of movement is below the drag threshold.
        left_mouse_drag_to(terminal, point(px(51.0), px(10.0)), cx);

        assert!(
            !terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::UpdateSelection(_))),
            "a sub-threshold click jitter should not start a selection"
        );
        assert!(terminal.selection_phase == SelectionPhase::Ended);
    });
}

/// A deliberate drag past the threshold must still start a selection.
#[gpui::test]
async fn test_terminal_deliberate_drag_starts_selection(cx: &mut TestAppContext) {
    let terminal = init_terminal_test(cx, b"hello world\r\n");

    terminal.update(cx, |terminal, cx| {
        left_mouse_down_at(terminal, point(px(50.0), px(10.0)), cx);
        terminal.events.clear();

        // Well beyond the drag threshold.
        left_mouse_drag_to(terminal, point(px(90.0), px(10.0)), cx);

        assert!(
            terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::UpdateSelection(_))),
            "a deliberate drag should start a selection"
        );
        assert!(terminal.selection_phase == SelectionPhase::Selecting);
    });
}

/// With mouse tracking active (e.g. htop), Shift is the escape hatch to
/// select terminal text. Shift+drag must start a selection rather than being
/// swallowed as a "extend existing selection" no-op. Regression test for #60254.
#[gpui::test]
async fn test_terminal_shift_drag_selects_while_mouse_tracking(cx: &mut TestAppContext) {
    // `?1002h` enables button-event mouse tracking, `?1006h` selects SGR encoding.
    let terminal = init_terminal_test(cx, b"\x1b[?1002h\x1b[?1006hhello world\r\n");

    terminal.update(cx, |terminal, cx| {
        assert!(
            terminal.last_content.mode.intersects(Modes::MOUSE_MODE),
            "mouse tracking should be active"
        );

        let shift = Modifiers {
            shift: true,
            ..Modifiers::none()
        };
        terminal.mouse_down(
            &MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(50.0), px(10.0)),
                modifiers: shift,
                click_count: 1,
                first_mouse: true,
            },
            cx,
        );

        // With no selection yet, the shift press must anchor a new selection
        // so the following drag has something to extend.
        assert!(
            terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::SetSelection(Some(_)))),
            "shift+click with no existing selection should anchor a selection"
        );
        terminal.events.clear();

        let region = terminal.last_content.terminal_bounds.bounds;
        terminal.mouse_drag(
            &MouseMoveEvent {
                position: point(px(90.0), px(10.0)),
                pressed_button: Some(MouseButton::Left),
                modifiers: shift,
            },
            region,
            cx,
        );

        assert!(
            terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::UpdateSelection(_))),
            "shift+drag should extend the selection while mouse tracking is active"
        );
        assert!(terminal.selection_phase == SelectionPhase::Selecting);
    });
}

/// Shift+click with a selection already on screen must keep extending it
/// (the behavior added in #25143), not re-anchor a fresh one.
#[gpui::test]
async fn test_terminal_shift_click_extends_existing_selection(cx: &mut TestAppContext) {
    let terminal = init_terminal_test(cx, b"hello world\r\n");

    terminal.update(cx, |terminal, cx| {
        // A visible selection, as a sync would have populated in production.
        terminal.last_content.selection = Some(SelectionRange {
            start: Point::new(0, 0),
            end: Point::new(0, 5),
            is_block: false,
        });
        terminal.events.clear();

        terminal.mouse_down(
            &MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(90.0), px(10.0)),
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::none()
                },
                click_count: 1,
                first_mouse: true,
            },
            cx,
        );

        assert!(
            terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::UpdateSelection(_))),
            "shift+click with an existing selection should extend it"
        );
        assert!(
            !terminal
                .events
                .iter()
                .any(|event| matches!(event, InternalEvent::SetSelection(Some(_)))),
            "shift+click should extend, not re-anchor, an existing selection"
        );
    });
}

#[gpui::test]
async fn test_basic_terminal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let terminal = build_test_terminal(cx, "echo", &["hello"]).await;
    let exit_status = terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));
    assert_eq!(exit_status.await, Some(ExitStatus::default()));
    assert_content_eventually(&terminal, "hello", cx).await;

    // Inject additional output directly into the emulator (display-only path)
    terminal.update(cx, |term, cx| {
        term.write_output(b"\nfrom_injection", cx);
    });

    let content_after = terminal.update(cx, |term, _| term.get_content());
    assert!(
        content_after.contains("from_injection"),
        "expected injected output to appear, got: {content_after}"
    );
}

#[cfg(unix)]
#[gpui::test]
async fn test_foreground_process_command_tracks_path_command(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let terminal =
        build_test_terminal_with_arguments(cx, "sleep".to_string(), vec!["1".to_string()]).await;

    assert_foreground_process_command_eventually(&terminal, "sleep", cx).await;

    let exit_status = terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));
    assert!(
        exit_status.await.is_some(),
        "expected terminal completion after sleep exits"
    );
}

// TODO should be tested on Linux too, but does not work there well
#[cfg(target_os = "macos")]
#[gpui::test(iterations = 10)]
async fn test_terminal_eof(cx: &mut TestAppContext) {
    init_test(cx);

    cx.executor().allow_parking();

    let (completion_tx, completion_rx) = async_channel::unbounded();
    let builder = cx
        .update(|cx| {
            TerminalBuilder::new(
                None,
                TerminalMode::interactive_with_completion(completion_tx),
                task::Shell::System,
                HashMap::default(),
                SettingsCursorShape::default(),
                AlternateScroll::On,
                None,
                vec![],
                Duration::ZERO,
                false,
                0,
                cx,
                Vec::new(),
                PathStyle::local(),
            )
        })
        .await
        .unwrap();
    // Build an empty command, which will result in a tty shell spawned.
    let terminal = cx.new(|cx| builder.subscribe(cx));

    let (event_tx, event_rx) = async_channel::unbounded::<Event>();
    cx.update(|cx| {
        cx.subscribe(&terminal, move |_, e, _| {
            event_tx.send_blocking(e.clone()).unwrap();
        })
    })
    .detach();
    cx.background_spawn(async move {
        assert_eq!(
            completion_rx.recv().await.unwrap(),
            Some(ExitStatus::default()),
            "EOF should result in the tty shell exiting successfully",
        );
    })
    .detach();

    let first_event = event_rx.recv().await.expect("No wakeup event received");

    terminal.update(cx, |terminal, _| {
        let success = terminal.try_keystroke(&Keystroke::parse("ctrl-d").unwrap(), false);
        assert!(success, "Should have registered ctrl-d sequence");
    });

    let mut all_events = vec![first_event];
    while let Ok(new_event) = event_rx.recv().await {
        all_events.push(new_event.clone());
        if new_event == Event::CloseTerminal {
            break;
        }
    }
    assert!(
        all_events.contains(&Event::CloseTerminal),
        "EOF command sequence should have triggered a TTY terminal exit, but got events: {all_events:?}",
    );
}

#[cfg(not(target_os = "windows"))]
#[gpui::test(iterations = 10)]
async fn test_terminal_closes_after_nonzero_exit(cx: &mut TestAppContext) {
    init_test(cx);

    cx.executor().allow_parking();

    let builder = cx
        .update(|cx| {
            TerminalBuilder::new(
                None,
                TerminalMode::interactive(),
                task::Shell::System,
                HashMap::default(),
                SettingsCursorShape::default(),
                AlternateScroll::On,
                None,
                vec![],
                Duration::ZERO,
                false,
                0,
                cx,
                Vec::new(),
                PathStyle::local(),
            )
        })
        .await
        .unwrap();
    let terminal = cx.new(|cx| builder.subscribe(cx));

    let (event_tx, event_rx) = async_channel::unbounded::<Event>();
    cx.update(|cx| {
        cx.subscribe(&terminal, move |_, e, _| {
            event_tx.send_blocking(e.clone()).unwrap();
        })
    })
    .detach();

    let first_event = event_rx.recv().await.expect("No wakeup event received");

    terminal.update(cx, |terminal, _| {
        terminal.input(b"false\r".to_vec());
    });
    cx.executor().timer(Duration::from_millis(500)).await;
    terminal.update(cx, |terminal, _| {
        terminal.input(b"exit\r".to_vec());
    });

    let mut all_events = vec![first_event];
    while let Ok(new_event) = event_rx.recv().await {
        all_events.push(new_event.clone());
        if new_event == Event::CloseTerminal {
            break;
        }
    }
    assert!(
        all_events.contains(&Event::CloseTerminal),
        "Shell exiting after `false && exit` should close terminal, but got events: {all_events:?}",
    );
}

#[gpui::test(iterations = 10)]
async fn test_terminal_no_exit_on_spawn_failure(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let (completion_tx, completion_rx) = async_channel::unbounded();
    let (program, args) = ShellBuilder::new(&Shell::System, false)
        .build(Some("asdasdasdasd".to_owned()), &["@@@@@".to_owned()]);
    let builder = cx
        .update(|cx| {
            TerminalBuilder::new(
                None,
                TerminalMode::interactive_with_completion(completion_tx),
                task::Shell::WithArguments {
                    program,
                    args,
                    title_override: None,
                },
                HashMap::default(),
                SettingsCursorShape::default(),
                AlternateScroll::On,
                None,
                Vec::new(),
                Duration::ZERO,
                false,
                0,
                cx,
                Vec::new(),
                PathStyle::local(),
            )
        })
        .await
        .unwrap();
    let terminal = cx.new(|cx| builder.subscribe(cx));

    let all_events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
    cx.update({
        let all_events = all_events.clone();
        |cx| {
            cx.subscribe(&terminal, move |_, e, _| {
                all_events.lock().push(e.clone());
            })
        }
    })
    .detach();
    let completion_check_task = cx.background_spawn(async move {
        // The channel may be closed if the terminal is dropped before sending
        // the completion signal, which can happen with certain task scheduling orders.
        let exit_status = completion_rx.recv().await.ok().flatten();
        if let Some(exit_status) = exit_status {
            assert!(
                !exit_status.success(),
                "Wrong shell command should result in a failure"
            );
            #[cfg(target_os = "windows")]
            assert_eq!(exit_status.code(), Some(1));
            #[cfg(not(target_os = "windows"))]
            assert_eq!(exit_status.code(), Some(127)); // code 127 means "command not found" on Unix
        }
    });

    completion_check_task.await;
    cx.executor().timer(Duration::from_millis(500)).await;

    assert!(
        !all_events
            .lock()
            .iter()
            .any(|event| event == &Event::CloseTerminal),
        "Wrong shell command should update the title but not should not close the terminal to show the error message, but got events: {all_events:?}",
    );
}

#[test]
fn test_rgb_for_index() {
    // Test every possible value in the color cube.
    for i in 16..=231 {
        let (r, g, b) = rgb_for_index(i);
        assert_eq!(i, 16 + 36 * r + 6 * g + b);
    }
}

#[gpui::test]
fn test_mouse_to_cell_test(mut rng: StdRng) {
    const ITERATIONS: usize = 10;
    const PRECISION: usize = 1000;

    for _ in 0..ITERATIONS {
        let viewport_cells = rng.random_range(15..20);
        let cell_size = rng.random_range(5 * PRECISION..20 * PRECISION) as f32 / PRECISION as f32;

        let size = crate::TerminalBounds {
            cell_width: Pixels::from(cell_size),
            line_height: Pixels::from(cell_size),
            bounds: bounds(
                GpuiPoint::default(),
                size(
                    Pixels::from(cell_size * (viewport_cells as f32)),
                    Pixels::from(cell_size * (viewport_cells as f32)),
                ),
            ),
        };

        let cells = get_cells(size, &mut rng);
        let content = convert_cells_to_content(size, &cells);

        for row in 0..(viewport_cells - 1) {
            let row = row as usize;
            for col in 0..(viewport_cells - 1) {
                let col = col as usize;

                let row_offset = rng.random_range(0..PRECISION) as f32 / PRECISION as f32;
                let col_offset = rng.random_range(0..PRECISION) as f32 / PRECISION as f32;

                let mouse_pos = point(
                    Pixels::from(col as f32 * cell_size + col_offset),
                    Pixels::from(row as f32 * cell_size + row_offset),
                );

                let content_index = content_index_for_mouse(mouse_pos, &content.terminal_bounds);
                let mouse_cell = content.cells[content_index].character();
                let real_cell = cells[row][col];

                assert_eq!(mouse_cell, real_cell);
            }
        }
    }
}

#[gpui::test]
fn test_mouse_to_cell_clamp(mut rng: StdRng) {
    let size = crate::TerminalBounds {
        cell_width: Pixels::from(10.),
        line_height: Pixels::from(10.),
        bounds: bounds(
            GpuiPoint::default(),
            size(Pixels::from(100.), Pixels::from(100.)),
        ),
    };

    let cells = get_cells(size, &mut rng);
    let content = convert_cells_to_content(size, &cells);

    assert_eq!(
        content.cells[content_index_for_mouse(
            point(Pixels::from(-10.), Pixels::from(-10.)),
            &content.terminal_bounds,
        )]
        .character(),
        cells[0][0]
    );
    assert_eq!(
        content.cells[content_index_for_mouse(
            point(Pixels::from(1000.), Pixels::from(1000.)),
            &content.terminal_bounds,
        )]
        .character(),
        cells[9][9]
    );
}

#[gpui::test]
async fn test_set_size_coalesces_pixel_only_changes(cx: &mut TestAppContext) {
    let builder = cx.update(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::Block,
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
    });
    let mut terminal = builder.terminal;

    let base_bounds = TerminalBounds {
        cell_width: Pixels::from(10.),
        line_height: Pixels::from(10.),
        bounds: bounds(
            GpuiPoint::default(),
            size(Pixels::from(100.), Pixels::from(100.)),
        ),
    };

    terminal.set_size(base_bounds);
    terminal.events.clear();
    assert_eq!(terminal.last_content.terminal_bounds, base_bounds);

    // Pixel-only change: height grows by 1px but still the same number of rows/cols.
    let mut pixel_changed = base_bounds;
    pixel_changed.bounds.size.height = Pixels::from(101.);
    terminal.set_size(pixel_changed);
    assert!(terminal.events.is_empty());
    assert_eq!(terminal.last_content.terminal_bounds, pixel_changed);

    // Grid change: height increases enough to add a row.
    let mut grid_changed = base_bounds;
    grid_changed.bounds.size.height = Pixels::from(110.);
    terminal.set_size(grid_changed);
    assert!(matches!(
        terminal.events.back(),
        Some(InternalEvent::Resize(_))
    ));
}

fn get_cells(size: TerminalBounds, rng: &mut StdRng) -> Vec<Vec<char>> {
    let mut cells = Vec::new();

    for _ in 0..size.num_lines() {
        let mut row_vec = Vec::new();
        for _ in 0..size.num_columns() {
            let cell_char = rng.sample(distr::Alphanumeric) as char;
            row_vec.push(cell_char)
        }
        cells.push(row_vec)
    }

    cells
}

fn convert_cells_to_content(terminal_bounds: TerminalBounds, cells: &[Vec<char>]) -> Content {
    let mut ic = Vec::new();

    for (index, row) in cells.iter().enumerate() {
        for (cell_index, cell_char) in row.iter().enumerate() {
            let mut cell = Cell::default();
            cell.set_character(*cell_char);
            ic.push(IndexedCell {
                point: Point::new(index as i32, cell_index),
                cell,
            });
        }
    }

    Content {
        cells: ic,
        terminal_bounds,
        ..Default::default()
    }
}

#[gpui::test]
async fn test_write_init_command_after_startup_clears_without_shell_command(
    cx: &mut TestAppContext,
) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"startup output\nprompt", cx);
    });

    let wrote = terminal.update(cx, |terminal, cx| {
        terminal.cwd_history.push(CwdHistoryEntry {
            scrollback_position: 42,
            working_directory: PathBuf::from("/stale/cwd"),
        });
        terminal.write_init_command_after_startup(b"agent\r".to_vec(), cx)
    });
    assert!(wrote);
    let (content, cwd_history) = terminal.update(cx, |terminal, _| {
        (terminal.get_content(), terminal.cwd_history.clone())
    });
    assert!(cwd_history.is_empty());
    assert!(
        !content.contains("startup output"),
        "startup output should be cleared internally before writing the init command"
    );
    let input_log = terminal.update(cx, |terminal, _| terminal.take_input_log());
    assert_eq!(input_log, vec![b"agent\r".to_vec()]);
}

#[gpui::test]
async fn test_write_init_command_after_startup_skips_after_keyboard_input(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    let wrote = terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"startup output\nprompt", cx);
        terminal.input(b"user input".to_vec());
        terminal.write_init_command_after_startup(b"agent\r".to_vec(), cx)
    });
    assert!(!wrote);
    let content = terminal.update(cx, |terminal, _| terminal.get_content());
    assert!(
        content.contains("startup output"),
        "startup output should be left alone when the init command is skipped"
    );
    let input_log = terminal.update(cx, |terminal, _| terminal.take_input_log());
    assert_eq!(input_log, vec![b"user input".to_vec()]);
}

#[gpui::test]
async fn test_write_init_command_after_startup_skips_after_child_exit(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"shell failed to start\nprompt", cx);
        #[cfg(unix)]
        let exit_status = <ExitStatus as std::os::unix::process::ExitStatusExt>::from_raw(1 << 8);
        #[cfg(windows)]
        let exit_status = <ExitStatus as std::os::windows::process::ExitStatusExt>::from_raw(1);
        terminal.register_task_finished(Some(exit_status), cx);
    });

    let wrote = terminal.update(cx, |terminal, cx| {
        terminal.write_init_command_after_startup(b"agent\r".to_vec(), cx)
    });
    assert!(!wrote);
    let content = terminal.update(cx, |terminal, _| terminal.get_content());
    assert!(
        content.contains("shell failed to start"),
        "startup failure output should be preserved when the init command is skipped"
    );
    let input_log = terminal.update(cx, |terminal, _| terminal.take_input_log());
    assert!(
        input_log.is_empty(),
        "init command should not be written after the child has exited, got {input_log:?}"
    );
}

#[gpui::test]
async fn test_write_output_converts_lf_to_crlf(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    // Test simple LF conversion
    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"line1\nline2\n", cx);
    });

    // Get the content by directly accessing the term
    let content = terminal.update(cx, |terminal, _cx| {
        let term = terminal.term.lock_unfair();
        make_content(&term, &terminal.last_content)
    });

    // If LF is properly converted to CRLF, each line should start at column 0
    // The diagonal staircase bug would cause increasing column positions

    // Get the cells and check that lines start at column 0
    let cells = &content.cells;
    let mut line1_col0 = false;
    let mut line2_col0 = false;

    for cell in cells {
        if cell.character() == 'l' && cell.point.column == 0 {
            if cell.point.line == 0 && !line1_col0 {
                line1_col0 = true;
            } else if cell.point.line == 1 && !line2_col0 {
                line2_col0 = true;
            }
        }
    }

    assert!(line1_col0, "First line should start at column 0");
    assert!(line2_col0, "Second line should start at column 0");
}

#[gpui::test]
async fn test_write_output_preserves_existing_crlf(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    // Test that existing CRLF doesn't get doubled
    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"line1\r\nline2\r\n", cx);
    });

    // Get the content by directly accessing the term
    let content = terminal.update(cx, |terminal, _cx| {
        let term = terminal.term.lock_unfair();
        make_content(&term, &terminal.last_content)
    });

    let cells = &content.cells;

    // Check that both lines start at column 0
    let mut found_lines_at_column_0 = 0;
    for cell in cells {
        if cell.character() == 'l' && cell.point.column == 0 {
            found_lines_at_column_0 += 1;
        }
    }

    assert!(
        found_lines_at_column_0 >= 2,
        "Both lines should start at column 0"
    );
}

#[gpui::test]
async fn test_write_output_preserves_bare_cr(cx: &mut TestAppContext) {
    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    // Test that bare CR (without LF) is preserved
    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"hello\rworld", cx);
    });

    // Get the content by directly accessing the term
    let content = terminal.update(cx, |terminal, _cx| {
        let term = terminal.term.lock_unfair();
        make_content(&term, &terminal.last_content)
    });

    let cells = &content.cells;

    // Check that we have "world" at the beginning of the line
    let mut text = String::new();
    for cell in cells.iter().take(5) {
        if cell.point.line == 0 {
            text.push(cell.character());
        }
    }

    assert!(
        text.starts_with("world"),
        "Bare CR should allow overwriting: got '{}'",
        text
    );
}

fn display_only_terminal(cx: &mut TestAppContext) -> Entity<Terminal> {
    cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    })
}

fn raw_content(chunks: &[&[u8]], cx: &mut TestAppContext) -> Content {
    let terminal = display_only_terminal(cx);
    for chunk in chunks {
        terminal.update(cx, |terminal, cx| terminal.write_raw_output(chunk, cx));
    }
    terminal.read_with(cx, |terminal, _| {
        let term = terminal.term.lock_unfair();
        make_content(&term, &terminal.last_content)
    })
}

#[gpui::test]
async fn test_write_raw_output_preserves_line_control_semantics(cx: &mut TestAppContext) {
    let bytes = b"a\nb\rc\r\nd";
    let raw = raw_content(&[bytes], cx);

    let normalized_terminal = display_only_terminal(cx);
    normalized_terminal.update(cx, |terminal, cx| terminal.write_output(bytes, cx));
    let normalized = normalized_terminal.read_with(cx, |terminal, _| {
        let term = terminal.term.lock_unfair();
        make_content(&term, &terminal.last_content)
    });

    let raw_cells = raw
        .cells
        .iter()
        .map(|cell| (cell.point.line, cell.point.column, cell.character()))
        .collect::<Vec<_>>();
    let normalized_cells = normalized
        .cells
        .iter()
        .map(|cell| (cell.point.line, cell.point.column, cell.character()))
        .collect::<Vec<_>>();

    assert!(raw_cells.contains(&(0, 0, 'a')));
    assert!(raw_cells.contains(&(1, 0, 'c')));
    assert!(raw_cells.contains(&(1, 1, 'b')));
    assert!(raw_cells.contains(&(2, 0, 'd')));
    assert!(!normalized_cells.contains(&(1, 1, 'b')));
    assert!(normalized_cells.contains(&(1, 0, 'c')));
    assert!(normalized_cells.contains(&(2, 0, 'd')));
    assert_eq!(raw.cursor.point, Point::new(2, 1));
    assert_eq!(normalized.cursor.point, Point::new(2, 1));
}

#[gpui::test]
async fn test_write_raw_output_is_independent_of_chunk_boundaries(cx: &mut TestAppContext) {
    let bytes = b"A\nB\rC\r\n\x1b[31mR\xc3\xa9\x1b[0m\x1b[2;6HX";
    let whole = raw_content(&[bytes], cx);
    let cells = |content: &Content| {
        content
            .cells
            .iter()
            .map(|cell| (cell.point, cell.cell.clone()))
            .collect::<Vec<_>>()
    };
    let whole_cells = cells(&whole);
    let whole_cursor = whole.cursor.point;

    let red_r = whole
        .cells
        .iter()
        .find(|cell| cell.character() == 'R')
        .expect("raw output should contain the styled R");
    assert_eq!(red_r.point, Point::new(2, 0));
    assert_eq!(red_r.foreground(), Color::Named(NamedColor::Red));
    let accented = whole
        .cells
        .iter()
        .find(|cell| cell.character() == 'é')
        .expect("raw output should contain the complete UTF-8 character");
    assert_eq!(accented.point, Point::new(2, 1));
    assert_eq!(accented.foreground(), Color::Named(NamedColor::Red));
    let positioned = whole
        .cells
        .iter()
        .find(|cell| cell.point == Point::new(1, 5))
        .expect("cursor movement should position X");
    assert_eq!(positioned.character(), 'X');
    assert_eq!(
        positioned.foreground(),
        Color::Named(NamedColor::Foreground)
    );
    assert_eq!(
        positioned.background(),
        Color::Named(NamedColor::Background)
    );
    assert_eq!(whole_cursor, Point::new(1, 6));

    for split in 0..=bytes.len() {
        let (first, second) = bytes.split_at(split);
        let split_content = raw_content(&[b"", first, b"", second, b""], cx);
        assert_eq!(
            cells(&split_content),
            whole_cells,
            "two-part split at byte {split}"
        );
        assert_eq!(
            split_content.cursor.point, whole_cursor,
            "two-part cursor at byte {split}"
        );
    }

    let byte_chunks = bytes
        .iter()
        .map(std::slice::from_ref)
        .chain(std::iter::once(&[][..]))
        .collect::<Vec<_>>();
    let bytewise = raw_content(&byte_chunks, cx);
    assert_eq!(cells(&bytewise), whole_cells);
    assert_eq!(bytewise.cursor.point, whole_cursor);
}

#[gpui::test]
async fn test_display_only_write_output_ignores_osc52(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = settings::SettingsStore::test(cx);
        cx.set_global(settings_store);
        cx.write_to_clipboard(ClipboardItem::new_string("original".to_string()));
    });

    let terminal = cx.new(|cx| {
        TerminalBuilder::new_display_only(
            SettingsCursorShape::default(),
            AlternateScroll::On,
            None,
            0,
            cx.background_executor(),
            PathStyle::local(),
        )
        .subscribe(cx)
    });

    for write_output in [Terminal::write_output, Terminal::write_raw_output] {
        terminal.update(cx, |terminal, cx| {
            write_output(terminal, b"\x1b]52;c;b3ZlcndyaXR0ZW4=\x07", cx);
        });
        cx.run_until_parked();

        let clipboard_text = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(clipboard_text.as_deref(), Some("original"));
    }
}

mod hyperlinks {
    use super::{
        init_terminal_test, init_terminal_test_with_window, left_mouse_down_at, left_mouse_up_at,
    };
    use crate::*;
    use gpui::{
        Context, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        Pixels, Subscription, TestAppContext, VisualContext, VisualTestContext, point,
    };
    use std::ops::RangeInclusive;
    use util::default;

    fn ctrl_mouse_down_at(
        terminal: &mut Terminal,
        position: GpuiPoint<Pixels>,
        cx: &mut Context<Terminal>,
    ) {
        let mouse_down = MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::secondary_key(),
            click_count: 1,
            first_mouse: true,
        };
        terminal.mouse_down(&mouse_down, cx);
    }

    fn ctrl_mouse_drag_to(
        terminal: &mut Terminal,
        position: GpuiPoint<Pixels>,
        cx: &mut Context<Terminal>,
    ) {
        let terminal_bounds = terminal.last_content.terminal_bounds.bounds;
        let drag_event = MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::secondary_key(),
        };
        terminal.mouse_drag(&drag_event, terminal_bounds, cx);
    }

    fn ctrl_mouse_up_at(
        terminal: &mut Terminal,
        position: GpuiPoint<Pixels>,
        cx: &mut Context<Terminal>,
    ) {
        let mouse_up = MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::secondary_key(),
            click_count: 1,
        };
        terminal.mouse_up(&mouse_up, cx);
    }

    macro_rules! any_event_matches {
        ($terminal:ident, $event:pat) => {
            $terminal.events.iter().any(|event| matches!(event, $event))
        };
    }

    #[gpui::test]
    async fn test_ctrl_click_same_position(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        terminal.update(cx, |terminal, cx| {
            let click_position = point(px(80.0), px(10.0));
            ctrl_mouse_down_at(terminal, click_position, cx);
            ctrl_mouse_up_at(terminal, click_position, cx);

            assert!(
                any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, true)),
                "Should have ProcessHyperlink event when ctrl+clicking on same hyperlink position"
            );
        });
    }

    #[gpui::test]
    async fn test_hyperlink_ctrl_click_same_position_in_mouse_mode(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        terminal.update(cx, |terminal, cx| {
        terminal.last_content.mode = Modes::MOUSE_MODE;

        let click_position = point(px(80.0), px(10.0));
        ctrl_mouse_down_at(terminal, click_position, cx);
        ctrl_mouse_up_at(terminal, click_position, cx);

        assert!(
            any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, true)),
            "Should have ProcessHyperlink event when ctrl+clicking on same hyperlink position in mouse mode"
        );
        assert!(
            terminal.take_pty_write_log().is_empty(),
            "a consumed link click must not be reported to the PTY"
        );
    });
    }

    #[gpui::test]
    async fn test_hyperlink_ctrl_click_mismatch_in_mouse_mode_consumes_gesture(
        cx: &mut TestAppContext,
    ) {
        let terminal = init_terminal_test(
            cx,
            b"Visit https://zed.dev/ for more\r\nThis is another line\r\n",
        );

        terminal.update(cx, |terminal, cx| {
        terminal.last_content.mode = Modes::MOUSE_MODE;
        terminal.take_pty_write_log();

        let down_position = point(px(80.0), px(10.0));
        let up_position = point(px(10.0), px(30.0));

        ctrl_mouse_down_at(terminal, down_position, cx);
        terminal.mouse_move(
            &MouseMoveEvent {
                position: up_position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::secondary_key(),
            },
            cx,
        );
        ctrl_mouse_up_at(terminal, up_position, cx);

        assert!(
            !any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, _)),
            "Should NOT open a link when press and release land on different hyperlinks"
        );
        let pty_writes = terminal.take_pty_write_log();
        assert!(
            pty_writes.is_empty(),
            "a captured press must consume the whole gesture, but reports leaked to the PTY: {pty_writes:?}"
        );
    });
    }

    #[gpui::test]
    async fn test_plain_click_on_hyperlink_in_mouse_mode_is_reported(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        terminal.update(cx, |terminal, cx| {
            terminal.last_content.mode = Modes::MOUSE_MODE;
            terminal.take_pty_write_log();

            let click_position = point(px(80.0), px(10.0));
            left_mouse_down_at(terminal, click_position, cx);
            left_mouse_up_at(terminal, click_position, cx);

            assert!(
                !any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, _)),
                "a plain click must not open a link"
            );
            let pty_writes = terminal.take_pty_write_log();
            assert_eq!(
                pty_writes.len(),
                2,
                "expected press and release reports, got {pty_writes:?}"
            );
        });
    }

    #[gpui::test]
    async fn test_ctrl_click_on_non_hyperlink_in_mouse_mode_is_reported(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        terminal.update(cx, |terminal, cx| {
            terminal.last_content.mode = Modes::MOUSE_MODE;
            terminal.take_pty_write_log();

            // Past the end of the line: nothing link-like under the cursor.
            let click_position = point(px(370.0), px(10.0));
            ctrl_mouse_down_at(terminal, click_position, cx);
            ctrl_mouse_up_at(terminal, click_position, cx);

            assert!(
                !any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, _)),
                "a secondary click off a link must not open anything"
            );
            let pty_writes = terminal.take_pty_write_log();
            assert_eq!(
                pty_writes.len(),
                2,
                "expected press and release reports, got {pty_writes:?}"
            );
        });
    }

    #[gpui::test]
    async fn test_ctrl_click_in_mouse_mode_forwards_when_setting_disabled(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        cx.update_global(|store: &mut settings::SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .terminal
                    .get_or_insert_default()
                    .open_links_in_mouse_mode = Some(false);
            });
        });

        terminal.update(cx, |terminal, cx| {
            terminal.last_content.mode = Modes::MOUSE_MODE;

            let click_position = point(px(80.0), px(10.0));
            ctrl_mouse_down_at(terminal, click_position, cx);
            ctrl_mouse_up_at(terminal, click_position, cx);

            assert!(
                !any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, _)),
                "with the setting disabled, ctrl+click must not open links in mouse mode"
            );
            let pty_writes = terminal.take_pty_write_log();
            assert_eq!(
                pty_writes.len(),
                2,
                "expected press and release reports, got {pty_writes:?}"
            );
        });
    }

    #[gpui::test]
    async fn test_hyperlink_ctrl_click_drag_outside_bounds(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(
            cx,
            b"Visit https://zed.dev/ for more\r\nThis is another line\r\n",
        );

        terminal.update(cx, |terminal, cx| {
            let down_position = point(px(80.0), px(10.0));
            let up_position = point(px(10.0), px(50.0));

            ctrl_mouse_down_at(terminal, down_position, cx);
            ctrl_mouse_drag_to(terminal, up_position, cx);
            ctrl_mouse_up_at(terminal, up_position, cx);

            assert!(
                !any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, _)),
                "Should NOT have ProcessHyperlink event when dragging outside the hyperlink"
            );
        });
    }

    #[gpui::test]
    async fn test_ctrl_click_drag_within_bounds(cx: &mut TestAppContext) {
        let terminal = init_terminal_test(cx, b"Visit https://zed.dev/ for more\r\n");

        terminal.update(cx, |terminal, cx| {
            let down_position = point(px(70.0), px(10.0));
            let up_position = point(px(130.0), px(10.0));

            ctrl_mouse_down_at(terminal, down_position, cx);
            ctrl_mouse_drag_to(terminal, up_position, cx);
            ctrl_mouse_up_at(terminal, up_position, cx);

            assert!(
                any_event_matches!(terminal, InternalEvent::ProcessHyperlink(_, true)),
                "Should have ProcessHyperlink event when dragging within hyperlink bounds"
            );
        });
    }

    impl<T: AsRef<str>> From<(T, RangeInclusive<(i32, usize)>, usize)> for HoveredWord {
        fn from(value: (T, RangeInclusive<(i32, usize)>, usize)) -> Self {
            let match_start = Point::new(value.1.start().0, value.1.start().1);
            let match_end = Point::new(value.1.end().0, value.1.end().1);
            Self {
                word: value.0.as_ref().to_string(),
                word_match: Range::new(match_start, match_end),
                id: value.2,
            }
        }
    }

    trait WithLineAndId {
        fn with_line(&self, line: i32) -> Self;
        fn with_id(&self, id: usize) -> Self;
        fn with_line_and_id(&self, line: i32, id: usize) -> Self;
    }

    impl WithLineAndId for HoveredWord {
        fn with_line(&self, line: i32) -> Self {
            Self::from((
                self.word.clone(),
                (line, self.word_match.start().column)..=(line, self.word_match.end().column),
                self.id,
            ))
        }

        fn with_id(&self, id: usize) -> Self {
            Self {
                word: self.word.clone(),
                word_match: self.word_match,
                id,
            }
        }

        fn with_line_and_id(&self, line: i32, id: usize) -> Self {
            Self::from((
                self.word.clone(),
                (line, self.word_match.start().column)..=(line, self.word_match.end().column),
                id,
            ))
        }
    }

    struct HyperlinkVisualTestContext<'a, 'b> {
        terminal: &'a mut Terminal,
        window: &'a mut Window,
        cx: &'a mut Context<'b, Terminal>,
    }

    impl<'a, 'b> HyperlinkVisualTestContext<'a, 'b> {
        fn new(
            terminal: &'a mut Terminal,
            window: &'a mut Window,
            cx: &'a mut Context<'b, Terminal>,
        ) -> Self {
            Self {
                terminal,
                window,
                cx,
            }
        }

        #[track_caller]
        fn assert_visible_lines_match(
            &self,
            expected_lines: impl IntoIterator<Item = &'static str>,
        ) {
            fn visible_lines(terminal: &Terminal) -> Vec<String> {
                terminal.with_renderable_cells(|cells| {
                    let mut text_lines = Vec::new();
                    let linegroups = cells.into_iter().chunk_by(|cell| cell.point.line);
                    for (_, (_, line)) in linegroups.into_iter().enumerate() {
                        let mut previous_cell_had_extras = false;
                        let mut text = String::new();
                        for IndexedCell { cell, .. } in line {
                            // Skip wide character spacers - they're just placeholders for the second cell of wide characters
                            if cell.is_wide_char_spacer() {
                                continue;
                            }

                            // Skip spaces that follow cells with extras (emoji variation sequences)
                            if cell.character() == ' ' && previous_cell_had_extras {
                                previous_cell_had_extras = false;
                                continue;
                            }
                            // Update tracking for next iteration
                            previous_cell_had_extras =
                                matches!(cell.zerowidth(), Some(chars) if !chars.is_empty());

                            text.push(cell.character());
                        }

                        text_lines.push(text.trim_end().to_string());
                    }

                    text_lines
                })
            }

            let lines = visible_lines(self.terminal);
            let mut expected_lines = expected_lines.into_iter();
            for (line, text) in lines.into_iter().enumerate() {
                let Some(expected_text) = expected_lines.next() else {
                    // More actual lines than expected lines, ignore
                    return;
                };
                assert_eq!(text, expected_text, "Mismatched text at line {line}");
            }

            assert!(expected_lines.next().is_none(), "Extra expected lines")
        }

        #[track_caller]
        fn assert_display_offset(&self, expected_display_offset: usize) {
            assert_eq!(
                self.terminal.last_content().display_offset,
                expected_display_offset,
                "Mismatched display offset"
            );
        }

        #[track_caller]
        fn assert_hovered_word(&self, expected_hovered_word: Option<&HoveredWord>) {
            assert_eq!(
                self.terminal.last_content().last_hovered_word.as_ref(),
                expected_hovered_word,
                "Mismatched hovered word"
            );
        }

        fn ctrl_mouse_move_to(&mut self, position: GpuiPoint<Pixels>) {
            let modifiers = Modifiers::secondary_key();
            let move_event = MouseMoveEvent {
                position,
                modifiers,
                ..default()
            };
            self.window.simulate_mouse_move(position, self.cx);
            self.unthrottle();
            self.terminal.mouse_move(&move_event, self.cx);
        }

        fn try_modifiers_change(&mut self, modifiers: Modifiers) {
            self.window.set_modifiers(modifiers);
            self.unthrottle();
            self.terminal
                .try_modifiers_change(&modifiers, self.window, self.cx);
        }

        fn write_output_lines(&mut self, output: &str, repeat: usize) {
            for _ in 0..repeat {
                self.terminal.write_output(output.as_bytes(), self.cx);
                self.terminal.write_output(b"\n", self.cx);
            }
        }

        fn scroll_up_by_and_sync(&mut self, lines: usize) {
            self.terminal.scroll_up_by(lines);
            self.sync();
        }

        fn set_size_and_sync(&mut self, new_bounds: TerminalBounds) {
            self.terminal.set_size(new_bounds);
            self.sync();
        }

        fn sync(&mut self) {
            self.unthrottle();
            self.terminal.sync(self.window, self.cx);
        }

        fn unthrottle(&mut self) {
            // Suppress hyperlink throttling for testing
            self.terminal.suppress_hyperlink_throttle_once = true;
        }

        fn set_window_secondary_key(&mut self) {
            self.window.set_modifiers(Modifiers::secondary_key());
        }

        fn clear_window_secondary_key(&mut self) {
            self.window.set_modifiers(default());
        }
    }

    struct TestView {
        wakeups: usize,
        notifies: usize,
        _terminal_subscriptions: Vec<Subscription>,
    }

    impl TestView {
        fn new(terminal: &Entity<Terminal>, window: &mut Window, cx: &mut Context<Self>) -> Self {
            Self {
                wakeups: 0,
                notifies: 0,
                _terminal_subscriptions: Self::subscribe_for_terminal_events(terminal, window, cx),
            }
        }

        fn subscribe_for_terminal_events(
            terminal: &Entity<Terminal>,
            window: &mut Window,
            cx: &mut Context<TestView>,
        ) -> Vec<Subscription> {
            let terminal_subscription =
                cx.observe_in(terminal, window, |test_view, terminal, window, cx| {
                    test_view.notifies += 1;
                    cx.update_entity(&terminal, |terminal, cx| {
                        terminal.suppress_hyperlink_throttle_once = true;
                        terminal.sync(window, cx)
                    })
                });
            let terminal_events_subscription = cx.subscribe_in(
                terminal,
                window,
                |test_view, terminal, event, window, cx| match event {
                    Event::Wakeup => {
                        test_view.wakeups += 1;
                        cx.update_entity(terminal, |terminal, cx| {
                            terminal.suppress_hyperlink_throttle_once = true;
                            terminal.sync(window, cx)
                        })
                    }
                    _ => {}
                },
            );
            vec![terminal_subscription, terminal_events_subscription]
        }
    }

    struct Wakeups(usize);
    struct Notifies(usize);
    struct Expected(Wakeups, Notifies);

    #[track_caller]
    fn assert_wakeups_and_notifies(
        Expected(Wakeups(wakeups), Notifies(notifies)): Expected,
        test_view: &Entity<TestView>,
        cx: &mut VisualTestContext,
    ) {
        let (actual_wakeups, actual_notifies) = cx.update_entity(&test_view, |test_view, _| {
            (
                std::mem::take(&mut test_view.wakeups),
                std::mem::take(&mut test_view.notifies),
            )
        });
        assert_eq!(actual_wakeups, wakeups, "Mismatched wakeups");
        assert_eq!(actual_notifies, notifies, "Mismatced notifies");
    }

    struct TestEntities {
        terminal: Entity<Terminal>,
        test_view: Entity<TestView>,
    }

    impl TestEntities {
        fn new(terminal: &Entity<Terminal>, test_view: &Entity<TestView>) -> Self {
            Self {
                terminal: terminal.clone(),
                test_view: test_view.clone(),
            }
        }
    }

    #[track_caller]
    fn update_test_entities(
        TestEntities {
            terminal,
            test_view,
        }: &TestEntities,
        cx: &mut VisualTestContext,
        update: impl FnOnce(&mut HyperlinkVisualTestContext) -> Option<Expected>,
    ) {
        let expected = cx.update_window_entity(terminal, |terminal, window, cx| {
            update(&mut HyperlinkVisualTestContext::new(terminal, window, cx))
        });
        cx.run_until_parked();
        if let Some(expected) = expected {
            assert_wakeups_and_notifies(expected, test_view, cx)
        }
    }

    async fn init_ctrl_hover_hyperlink_test_with_window(
        cx: &mut TestAppContext,
    ) -> (TestEntities, HoveredWord, &mut VisualTestContext) {
        let (terminal, cx) = init_terminal_test_with_window(cx, b"");
        let test_view = cx.new_window_entity(|window, cx| TestView::new(&terminal, window, cx));
        let test_entities = TestEntities::new(&terminal, &test_view);
        let expected_hovered_word: HoveredWord = (ZED_DEV_STR, (0, 6)..=(0, 21), 0).into();
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            // Set initial expected hovered word
            cx.write_output_lines(OUTPUT_ZED_DEV, 1);
            Some(Expected(Wakeups(2), Notifies(0)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.assert_display_offset(0);
            cx.assert_visible_lines_match(vec![OUTPUT_ZED_DEV]);
            cx.set_window_secondary_key();
            cx.ctrl_mouse_move_to(ZED_DEV_PT);
            Some(Expected(Wakeups(0), Notifies(2)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.assert_hovered_word(Some(&expected_hovered_word));
            None
        });
        (test_entities, expected_hovered_word, cx)
    }

    const OUTPUT_ZED_DEV: &str = "Visit https://zed.dev/ for more";
    const OUTPUT_NONE: &str = "None";
    const ZED_DEV_STR: &str = "https://zed.dev/";
    const ZED_DEV_PT: GpuiPoint<Pixels> = point(px(30.0), px(2.5));

    #[gpui::test]
    async fn test_ctrl_hover_with_changing_content(cx: &mut TestAppContext) {
        let (test_entities, mut expected_hovered_word, cx) =
            init_ctrl_hover_hyperlink_test_with_window(cx).await;
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.write_output_lines(OUTPUT_ZED_DEV, 1);
            Some(Expected(Wakeups(2), Notifies(0)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.assert_display_offset(0);
            cx.assert_visible_lines_match(vec![OUTPUT_ZED_DEV, OUTPUT_ZED_DEV]);
            // Existing hovered_word IS reused when viewport is static
            cx.assert_hovered_word(Some(&expected_hovered_word));
            cx.write_output_lines(OUTPUT_ZED_DEV, 8);
            // Explicitly sync here, because the next sync will emit a wake up, which will
            // trigger another sync, and we need to check in-between them.
            cx.sync();
            cx.assert_display_offset(0);
            cx.assert_visible_lines_match(vec![
                OUTPUT_ZED_DEV,
                OUTPUT_ZED_DEV,
                OUTPUT_ZED_DEV,
                OUTPUT_ZED_DEV,
                OUTPUT_ZED_DEV,
            ]);
            // Existing hovered_word IS NOT reused when viewport is changing (total lines changed,
            // but display offset did not have a corresponding change)
            cx.assert_hovered_word(None);
            // NOTE: 16 of these wakeups are from write_output() (2x8). The 17th is the important
            // one we are testing that comes from sync() and results in the hovered word being
            // set again, which we asserted below.
            Some(Expected(Wakeups(17), Notifies(1)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.clear_window_secondary_key();
            // ...AND new hovered_word is set if secondary was held.
            expected_hovered_word = expected_hovered_word.with_id(expected_hovered_word.id + 1);
            cx.assert_hovered_word(Some(&expected_hovered_word));
            cx.set_window_secondary_key();
            for _ in 0..5 {
                cx.write_output_lines(OUTPUT_ZED_DEV, 1);
                cx.write_output_lines(OUTPUT_NONE, 1);
            }
            Some(Expected(Wakeups(21), Notifies(1)))
        });
        for _ in 0..5 {
            update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
                // Should not have a hovered word from previous iteration
                cx.assert_hovered_word(None);
                cx.write_output_lines(OUTPUT_ZED_DEV, 1);
                // Explicitly sync here, because the next sync will emit a wake up, which will
                // trigger another sync, and we need to check in-between them.
                cx.sync();
                cx.assert_hovered_word(None);
                None
            });
            update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
                expected_hovered_word = expected_hovered_word.with_id(expected_hovered_word.id + 1);
                cx.assert_hovered_word(Some(&expected_hovered_word));
                cx.write_output_lines(OUTPUT_NONE, 1);
                // Explicitly sync here, because the next sync will emit a wake up, which will
                // trigger another sync, and we need to check in-between them.
                cx.sync();
                cx.assert_hovered_word(None);
                None
            });
        }
        assert_wakeups_and_notifies(
            Expected(Wakeups(30), Notifies(10)),
            &test_entities.test_view,
            cx,
        );
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.scroll_up_by_and_sync(3);
            // Existing hovered word IS NOT reused when scrolling
            cx.assert_hovered_word(None);
            cx.ctrl_mouse_move_to(ZED_DEV_PT);
            Some(Expected(Wakeups(0), Notifies(2)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.assert_display_offset(3);
            cx.assert_visible_lines_match(vec![
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
            ]);
            None
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            expected_hovered_word =
                expected_hovered_word.with_line_and_id(-3, expected_hovered_word.id + 2);
            cx.assert_hovered_word(Some(&expected_hovered_word));
            // Use an odd number of lines so the previous grid coordinate contains
            // OUTPUT_NONE after the scrollback coordinates shift.
            cx.write_output_lines(OUTPUT_ZED_DEV, 1);
            // All wakeups here are from write_output()
            Some(Expected(Wakeups(2), Notifies(0)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.assert_display_offset(4);
            cx.assert_visible_lines_match(vec![
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
                OUTPUT_ZED_DEV,
                OUTPUT_NONE,
            ]);
            // Existing hovered word IS reused (and adjusted) when total lines changed, but
            // visible lines unchanged
            expected_hovered_word = expected_hovered_word.with_line(-4);
            cx.assert_hovered_word(Some(&expected_hovered_word));
            None
        });
    }

    #[gpui::test]
    async fn test_ctrl_hover_with_changing_bounds(cx: &mut TestAppContext) {
        let (test_entities, mut expected_hovered_word, cx) =
            init_ctrl_hover_hyperlink_test_with_window(cx).await;
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.set_size_and_sync(TerminalBounds::new(
                px(5.0),
                px(5.0),
                Bounds {
                    origin: GpuiPoint::default(),
                    size: Size {
                        width: px(161.8),
                        height: px(61.8),
                    },
                },
            ));
            cx.assert_display_offset(0);
            cx.assert_visible_lines_match(vec![OUTPUT_ZED_DEV]);
            // Existing hovered word IS NOT reused when bounds change
            cx.assert_hovered_word(None);
            Some(Expected(Wakeups(1), Notifies(2)))
        });
        update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
            cx.clear_window_secondary_key();
            // ...AND new hovered_word is set if secondary was held.
            expected_hovered_word = expected_hovered_word.with_id(expected_hovered_word.id + 1);
            cx.assert_hovered_word(Some(&expected_hovered_word));
            Some(Expected(Wakeups(0), Notifies(0)))
        });
    }

    #[gpui::test]
    async fn test_ctrl_hover_with_modifier_change_only(cx: &mut TestAppContext) {
        let (test_entities, mut expected_hovered_word, cx) =
            init_ctrl_hover_hyperlink_test_with_window(cx).await;
        for _ in 0..10 {
            update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
                cx.try_modifiers_change(default());
                Some(Expected(Wakeups(0), Notifies(0)))
            });
            update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
                // Existing hovered_word cleared when secondary not held
                cx.assert_hovered_word(None);

                cx.try_modifiers_change(Modifiers::secondary_key());
                Some(Expected(Wakeups(0), Notifies(2)))
            });
            update_test_entities(&test_entities, cx, |cx: &mut HyperlinkVisualTestContext| {
                expected_hovered_word = expected_hovered_word.with_id(expected_hovered_word.id + 1);
                // hovered_word set when secondary is held
                cx.assert_hovered_word(Some(&expected_hovered_word));
                None
            });
        }
    }
}

/// Polls the terminal content until `expected` appears, or panics after ~1s.
/// The PTY IO thread writes into the terminal grid independently of the
/// GPUI executor, so we need a real-time polling loop to synchronize.
async fn assert_content_eventually(
    terminal: &Entity<Terminal>,
    expected: &str,
    cx: &mut TestAppContext,
) {
    let mut content = String::new();
    for _ in 0..100 {
        content = terminal.update(cx, |term, _| term.get_content());
        if content.contains(expected) {
            return;
        }
        cx.background_executor
            .timer(Duration::from_millis(10))
            .await;
    }
    panic!("Expected terminal content to contain {expected:?}, got: {content}");
}

#[cfg(unix)]
async fn assert_foreground_process_command_eventually(
    terminal: &Entity<Terminal>,
    expected: &str,
    cx: &mut TestAppContext,
) {
    let mut command_name = None;
    for _ in 0..100 {
        terminal.update(cx, |terminal, _| {
            if let TerminalType::Pty { info, .. } = &terminal.terminal_type {
                info.load_for_test();
            }
        });
        command_name =
            terminal.update(cx, |terminal, _| terminal.foreground_process_command_name());
        if command_name.as_deref() == Some(expected) {
            return;
        }
        cx.background_executor
            .timer(Duration::from_millis(10))
            .await;
    }
    let process_info = terminal.update(cx, |terminal, _| match &terminal.terminal_type {
        TerminalType::Pty { info, .. } => format!(
            "pid={:?}, fallback_pid={:?}, has_current_info={}",
            info.pid(),
            info.pid_getter().fallback_pid(),
            info.current.read().is_some()
        ),
        TerminalType::DisplayOnly => "display-only".to_string(),
    });
    panic!(
        "Expected foreground process command name to be {expected:?}, got {command_name:?}; process info: {process_info:?}"
    );
}

/// Test that kill_active_task properly terminates both the foreground process
/// and the shell, allowing wait_for_completed_task to complete and output to be captured.
#[cfg(unix)]
#[gpui::test]
async fn test_kill_active_task_completes_and_captures_output(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    // Run a command that prints output then sleeps for a long time
    // The echo ensures we have output to capture before killing
    let terminal = build_test_terminal(cx, "echo", &["test_output_before_kill; sleep 60"]).await;

    assert_content_eventually(&terminal, "test_output_before_kill", cx).await;

    let wait_for_completion =
        terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));

    // Kill the active task
    terminal.update(cx, |term, _cx| {
        term.kill_active_task();
    });

    // The exit status should indicate the process was killed (not a clean exit)
    let exit_status = wait_for_completion.await;
    assert!(
        exit_status.is_some(),
        "Should have received an exit status after killing"
    );

    // Verify that output captured before killing is still available
    let content = terminal.update(cx, |term, _| term.get_content());
    assert!(
        content.contains("test_output_before_kill"),
        "Output from before kill should be captured, got: {content}"
    );
}

/// Test that kill_active_task on a task that's not running is a no-op
#[gpui::test]
async fn test_kill_active_task_on_completed_task_is_noop(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    // Run a command that exits immediately
    let terminal = build_test_terminal(cx, "echo", &["done"]).await;

    // Wait for the command to complete naturally
    let exit_status = terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));
    assert_eq!(exit_status.await, Some(ExitStatus::default()));

    assert_content_eventually(&terminal, "done", cx).await;

    // Now try to kill - should be a no-op since task already completed
    terminal.update(cx, |term, _cx| {
        term.kill_active_task();
    });

    // Content should still be there
    let content = terminal.update(cx, |term, _| term.get_content());
    assert!(
        content.contains("done"),
        "Output should still be present after no-op kill, got: {content}"
    );
}

/// The parse buffer `write_output` needs is only built for injected bytes and
/// must not outlive the command, even though the terminal does.
#[gpui::test]
async fn test_release_pty_resources_drops_an_allocated_parse_buffer(cx: &mut TestAppContext) {
    cx.executor().allow_parking();

    let terminal = build_test_terminal(cx, "echo", &["captured_output"]).await;

    assert!(
        terminal.read_with(cx, |terminal, _| terminal.output_processor.is_none()),
        "a terminal that received no injected output should not hold a parse buffer"
    );

    let exit_status = terminal.read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx));
    assert_eq!(exit_status.await, Some(ExitStatus::default()));
    assert_content_eventually(&terminal, "captured_output", cx).await;

    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"injected_before_release\n", cx);
        terminal.write_raw_output(b"\x1b[", cx);
    });
    assert!(
        terminal.read_with(cx, |terminal, _| terminal.output_processor.is_some()),
        "injecting output should build the parse buffer"
    );

    terminal.update(cx, |terminal, _| terminal.release_pty_resources());
    assert!(
        terminal.read_with(cx, |terminal, _| terminal.output_processor.is_none()),
        "releasing the PTY should drop the parse buffer"
    );

    assert_content_eventually(&terminal, "captured_output", cx).await;
    terminal.update(cx, |terminal, cx| {
        terminal.write_output(b"injected_after_release\n", cx);
    });
    assert!(
        terminal.read_with(cx, |terminal, _| terminal.output_processor.is_some()),
        "injecting output after a release should build a new parse buffer"
    );
    assert_content_eventually(&terminal, "injected_after_release", cx).await;
}

mod perf {
    use super::{super::*, init_terminal_test_with_window};
    use gpui::{ScrollDelta, ScrollWheelEvent, TestAppContext, VisualContext, point};
    use util::default;
    use util_macros::perf;

    #[perf]
    #[gpui::test]
    async fn scroll_long_line_benchmark(cx: &mut TestAppContext) {
        let (terminal, cx) =
            init_terminal_test_with_window(cx, "long line ".repeat(1000).as_bytes());
        let wobble = point(FIND_HYPERLINK_THROTTLE_PX, px(0.0));
        let mut scroll_by = |lines: i32| {
            cx.update_window_entity(&terminal, |terminal, window, cx| {
                let bounds = terminal.last_content.terminal_bounds.bounds;
                let center = bounds.origin + bounds.center();
                let position = center + wobble * lines as f32;

                terminal.mouse_move(
                    &MouseMoveEvent {
                        position,
                        ..default()
                    },
                    cx,
                );

                terminal.scroll_wheel(
                    &ScrollWheelEvent {
                        position,
                        delta: ScrollDelta::Lines(GpuiPoint::new(0.0, lines as f32)),
                        ..default()
                    },
                    1.0,
                );

                assert!(
                    terminal
                        .events
                        .iter()
                        .any(|event| matches!(event, InternalEvent::Scroll(_))),
                    "Should have Scroll event when scrolling within terminal bounds"
                );
                terminal.sync(window, cx);
            });
        };

        for _ in 0..20000 {
            scroll_by(1);
            scroll_by(-1);
        }
    }

    #[test]
    fn test_num_lines_float_precision() {
        let line_heights = [
            20.1f32, 16.7, 18.3, 22.9, 14.1, 15.6, 17.8, 19.4, 21.3, 23.7,
        ];
        for &line_height in &line_heights {
            for n in 1..=100 {
                let height = n as f32 * line_height;
                let bounds = TerminalBounds::new(
                    px(line_height),
                    px(8.0),
                    Bounds {
                        origin: GpuiPoint::default(),
                        size: Size {
                            width: px(800.0),
                            height: px(height),
                        },
                    },
                );
                assert_eq!(
                    bounds.num_lines(),
                    n,
                    "num_lines() should be {n} for height={height}, line_height={line_height}"
                );
            }
        }
    }

    #[test]
    fn test_num_columns_float_precision() {
        let cell_widths = [8.1f32, 7.3, 9.7, 6.9, 10.1];
        for &cell_width in &cell_widths {
            for n in 1..=200 {
                let width = n as f32 * cell_width;
                let bounds = TerminalBounds::new(
                    px(20.0),
                    px(cell_width),
                    Bounds {
                        origin: GpuiPoint::default(),
                        size: Size {
                            width: px(width),
                            height: px(400.0),
                        },
                    },
                );
                assert_eq!(
                    bounds.num_columns(),
                    n,
                    "num_columns() should be {n} for width={width}, cell_width={cell_width}"
                );
            }
        }
    }
}

fn make_display_only_terminal() -> Terminal {
    let dispatcher = gpui::TestDispatcher::new(rand::random());
    let executor = gpui::BackgroundExecutor::new(std::sync::Arc::new(dispatcher));
    TerminalBuilder::new_display_only(
        SettingsCursorShape::default(),
        AlternateScroll::On,
        None,
        0,
        &executor,
        PathStyle::local(),
    )
    .terminal
}

#[test]
fn test_cwd_at_line_empty_history_returns_none() {
    let terminal = make_display_only_terminal();
    assert_eq!(terminal.cwd_at_line(0, 0), None);
}

#[test]
fn test_cwd_at_line_returns_cwd_for_line_at_or_after_recorded_position() {
    let mut terminal = make_display_only_terminal();
    let working_directory_a = PathBuf::from("/home/user/project_a");
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 5,
        working_directory: working_directory_a.clone(),
    });

    // click_pos = history_size(5) + line(3) = 8 >= 5
    assert_eq!(
        terminal.cwd_at_line(3, 5),
        Some(working_directory_a.clone())
    );
    // click_pos = history_size(5) + line(0) = 5 == 5 (exact match)
    assert_eq!(terminal.cwd_at_line(0, 5), Some(working_directory_a));
}

#[test]
fn test_cwd_at_line_ignores_history_at_scrollback_cap() {
    let mut terminal = make_display_only_terminal();
    terminal.term_config.scrolling_history = 10;
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 0,
        working_directory: PathBuf::from("/stale/cwd"),
    });

    assert_eq!(terminal.cwd_at_line(-5, 10), None);
}

#[test]
fn test_cwd_at_line_returns_none_when_line_is_before_any_recorded_cwd() {
    let mut terminal = make_display_only_terminal();
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 10,
        working_directory: PathBuf::from("/home/user/project_a"),
    });

    // click_pos = 0 + 3 = 3 < 10, no match, falls back to working_directory (None)
    assert_eq!(terminal.cwd_at_line(3, 0), None);
}

#[test]
fn test_cwd_at_line_selects_most_recent_cwd_before_click() {
    let mut terminal = make_display_only_terminal();
    let working_directory_a = PathBuf::from("/home/user/project_a");
    let working_directory_b = PathBuf::from("/home/user/project_b");
    let working_directory_c = PathBuf::from("/home/user/project_c");
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 0,
        working_directory: working_directory_a.clone(),
    });
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 10,
        working_directory: working_directory_b.clone(),
    });
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 20,
        working_directory: working_directory_c.clone(),
    });

    // click_pos=5: between 0 and 10, working_directory_a
    assert_eq!(terminal.cwd_at_line(5, 0), Some(working_directory_a));
    // click_pos=15: between 10 and 20, working_directory_b
    assert_eq!(terminal.cwd_at_line(15, 0), Some(working_directory_b));
    // click_pos=25: after 20, working_directory_c
    assert_eq!(terminal.cwd_at_line(25, 0), Some(working_directory_c));
}

#[test]
fn test_record_cwd_change_stores_entry_at_current_cursor_position() {
    let mut terminal = make_display_only_terminal();
    let working_directory = PathBuf::from("/tmp/test");
    terminal.record_cwd_change(working_directory.clone());

    assert_eq!(terminal.cwd_history.len(), 1);
    let entry = &terminal.cwd_history[0];
    assert_eq!(entry.scrollback_position, 0);
    assert_eq!(entry.working_directory, working_directory);
}

#[test]
fn test_record_cwd_change_uses_command_boundary() {
    let mut terminal = make_display_only_terminal();
    terminal.write_input(b"\r".to_vec());
    assert_eq!(terminal.pending_cwd_boundary, Some(0));

    let working_directory = PathBuf::from("/tmp/test");
    terminal.record_cwd_change(working_directory.clone());

    assert_eq!(terminal.pending_cwd_boundary, None);
    assert_eq!(
        terminal.cwd_history,
        vec![CwdHistoryEntry {
            scrollback_position: 0,
            working_directory,
        }]
    );
}

#[test]
fn test_remote_terminal_does_not_record_local_cwd() {
    let mut terminal = make_display_only_terminal();
    terminal.is_remote_terminal = true;
    terminal.write_input(b"\r".to_vec());
    terminal.record_cwd_change(PathBuf::from("/local/ssh/cwd"));

    assert_eq!(terminal.pending_cwd_boundary, None);
    assert!(terminal.cwd_history.is_empty());
    assert_eq!(terminal.cwd_at_line(0, 0), None);
}

#[test]
fn test_reset_cwd_history_discards_stale_coordinates() {
    let mut terminal = make_display_only_terminal();
    terminal.cwd_history.push(CwdHistoryEntry {
        scrollback_position: 42,
        working_directory: PathBuf::from("/tmp/test"),
    });
    terminal.pending_cwd_boundary = Some(43);

    terminal.reset_cwd_history();

    assert!(terminal.cwd_history.is_empty());
    assert_eq!(terminal.pending_cwd_boundary, None);
}
