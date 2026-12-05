use super::*;
use crate::{
    AcceptCommand, AgentKind, DismissCommands, SelectNextCommand, SelectPreviousCommand,
    session::tests::{new_store, run_until},
};
use gpui::{KeyBinding, TestAppContext, VisualTestContext};
use project::FakeFs;

fn bind_composer_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let composer = Some("AgentComposer > Editor");
        let menu = Some("AgentComposer && command_menu > Editor");
        cx.bind_keys([
            KeyBinding::new("enter", Send, composer),
            KeyBinding::new("up", SelectPreviousCommand, menu),
            KeyBinding::new("down", SelectNextCommand, menu),
            KeyBinding::new("enter", AcceptCommand, menu),
            KeyBinding::new("escape", DismissCommands, menu),
        ]);
    });
}

fn composer_text(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, cx| view.composer.read(cx).text(cx))
}

#[test]
fn clip_lines_wraps_only_the_visible_lines_and_counts_the_rest() {
    let text = format!("{}\nshort\n\n{}\n\n  \n", "a".repeat(25), "b".repeat(21));
    assert_eq!(
        clip_lines(&text, 10, 4),
        ClippedLines {
            lines: vec![
                "a".repeat(10),
                "a".repeat(10),
                "a".repeat(5),
                "short".into()
            ],
            hidden: 4,
        }
    );
    assert_eq!(
        clip_lines(&text, 10, 2),
        ClippedLines {
            lines: vec!["a".repeat(10), "a".repeat(10)],
            hidden: 6,
        }
    );
    assert_eq!(clip_lines(&text, 10, usize::MAX).hidden, 0);
    assert_eq!(clip_lines("é".repeat(3).as_str(), 2, 1).lines, ["éé"]);
    assert_eq!(clip_lines("one\ntwo", usize::MAX, 1).hidden, 1);
    assert!(clip_lines(" \n\n", 10, 4).lines.is_empty());
}

fn matches(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, cx| view.completion_names(cx))
}

const SHOWN_IN_FULL: RowFlags = RowFlags {
    working: false,
    compact: false,
    standalone: true,
};

fn row(turn: usize, kind: RowKind) -> Row {
    Row { turn, kind }
}

fn identities(rows: &[Row]) -> Vec<Row> {
    rows.iter().map(|row| row.identity()).collect()
}

fn tool_call(id: &str, name: &str) -> agent_harness::AgentEvent {
    agent_harness::AgentEvent::ToolCall {
        id: id.into(),
        call: ToolCall::Unknown {
            name: name.into(),
            input: None,
        },
    }
}

fn text(text: &str) -> agent_harness::AgentEvent {
    agent_harness::AgentEvent::TextDelta { text: text.into() }
}

struct ShownRows {
    transcript: Transcript,
    list: Vec<Row>,
}

impl ShownRows {
    fn sync(
        &mut self,
        session: &Entity<AgentSession>,
        flags: RowFlags,
        expanded_work: &HashSet<usize>,
        cx: &mut TestAppContext,
    ) -> RowEdits {
        session.read_with(cx, |session, _| {
            let entries = session.entries();
            let edits = self.transcript.sync(entries, flags, expanded_work);
            self.apply(&edits);
            let mut rebuilt = Transcript::default();
            rebuilt.sync(entries, flags, expanded_work);
            assert_eq!(self.transcript.turns, group_turns(entries));
            assert_eq!(self.transcript.turns, rebuilt.turns);
            assert_eq!(self.transcript.rows, rebuilt.rows);
            assert_eq!(self.transcript.turn_rows, rebuilt.turn_rows);
            assert_eq!(identities(&self.list), identities(&rebuilt.rows));
            edits
        })
    }

    fn apply(&mut self, edits: &RowEdits) {
        if let Some((range, count)) = edits.splice.clone() {
            let inserted = self.transcript.rows[range.start..range.start + count].to_vec();
            self.list.splice(range, inserted);
        }
        for row in &edits.remeasure {
            assert!(
                *row < self.list.len(),
                "remeasured a row that does not exist"
            );
        }
    }
}

#[gpui::test]
async fn rows_follow_the_chat_without_rebuilding_earlier_rows(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
    let working = RowFlags {
        working: true,
        ..SHOWN_IN_FULL
    };
    let mut expanded_work = HashSet::default();
    let mut shown = ShownRows {
        transcript: Transcript::default(),
        list: Vec::new(),
    };

    crate::session::tests::feed_user(&session, "first", cx);
    shown.sync(&session, SHOWN_IN_FULL, &expanded_work, cx);
    assert_eq!(shown.transcript.rows, [row(0, RowKind::User(0))]);

    crate::session::tests::feed_events(&session, vec![text("On it.")], cx);
    let edits = shown.sync(&session, working, &expanded_work, cx);
    assert_eq!(edits.splice, Some((1..1, 2)));
    assert_eq!(
        shown.transcript.rows,
        [
            row(0, RowKind::User(0)),
            row(0, RowKind::Message(1)),
            row(0, RowKind::Working),
        ]
    );

    crate::session::tests::feed_events(&session, vec![text(" Looking around.")], cx);
    let edits = shown.sync(&session, working, &expanded_work, cx);
    assert_eq!(edits, RowEdits::default(), "streamed text changes no rows");

    crate::session::tests::feed_events(&session, vec![tool_call("a", "Bash")], cx);
    let edits = shown.sync(&session, working, &expanded_work, cx);
    assert_eq!(edits.splice, Some((2..2, 1)));

    crate::session::tests::feed_events(&session, vec![tool_call("b", "Bash")], cx);
    let edits = shown.sync(&session, working, &expanded_work, cx);
    assert_eq!(
        edits,
        RowEdits {
            splice: None,
            remeasure: vec![2],
        },
        "a tool joining the last group only remeasures that group"
    );

    crate::session::tests::feed_events(
        &session,
        vec![tool_call("c", "Agent: explore"), text("Done.")],
        cx,
    );
    let edits = shown.sync(&session, working, &expanded_work, cx);
    assert_eq!(edits.splice, Some((3..3, 2)));
    assert_eq!(
        shown.transcript.rows,
        [
            row(0, RowKind::User(0)),
            row(0, RowKind::Message(1)),
            row(0, RowKind::ToolGroup { start: 2, end: 4 }),
            row(0, RowKind::ToolGroup { start: 4, end: 5 }),
            row(0, RowKind::Message(5)),
            row(0, RowKind::Working),
        ]
    );
    for (entry, row) in [(0, 0), (1, 1), (2, 2), (3, 2), (4, 3), (5, 4)] {
        assert_eq!(
            shown.transcript.row_for_entry(entry),
            Some(row),
            "entry {entry}"
        );
        assert_eq!(shown.transcript.turn_for_entry(entry), Some(0));
    }
    assert_eq!(shown.transcript.row_for_entry(6), None);

    let edits = shown.sync(&session, SHOWN_IN_FULL, &expanded_work, cx);
    assert_eq!(edits.splice, Some((5..6, 1)));
    assert_eq!(
        shown.transcript.rows.last(),
        Some(&row(0, RowKind::Actions))
    );

    let compact = RowFlags {
        compact: true,
        ..SHOWN_IN_FULL
    };
    shown.sync(&session, compact, &expanded_work, cx);
    assert_eq!(
        shown.transcript.rows,
        [
            row(0, RowKind::User(0)),
            row(0, RowKind::Worked),
            row(0, RowKind::Message(5)),
            row(0, RowKind::Actions),
        ]
    );
    assert_eq!(
        shown.transcript.row_for_entry(3),
        Some(1),
        "a folded entry maps to the row that folds it"
    );

    expanded_work.insert(0);
    let edits = session.read_with(cx, |session, _| {
        shown
            .transcript
            .rebuild_rows(0, session.entries(), &expanded_work)
    });
    shown.apply(&edits);
    assert_eq!(edits.splice, Some((2..2, 3)));
    assert_eq!(shown.transcript.rows.len(), 7);
    assert_eq!(identities(&shown.list), identities(&shown.transcript.rows));

    crate::session::tests::feed_user(&session, "second", cx);
    let edits = shown.sync(&session, compact, &expanded_work, cx);
    assert_eq!(edits.splice, Some((7..7, 1)));
    assert_eq!(
        shown.transcript.rows.last(),
        Some(&row(1, RowKind::User(6)))
    );
    assert_eq!(shown.transcript.turn_rows(1), 7..8);
    assert_eq!(shown.transcript.entry_for_row(7), Some(6));

    let other = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
    crate::session::tests::feed_events(&other, vec![text("Hello."), tool_call("z", "Bash")], cx);
    let regroups = shown.transcript.regroups;
    shown.sync(&other, compact, &expanded_work, cx);
    assert_eq!(
        shown.transcript.regroups,
        regroups + 1,
        "replaced entries fall back to a full regroup"
    );
    assert_eq!(shown.transcript.turns.len(), 1);
    assert_eq!(shown.transcript.turns[0].user, None);
}

#[gpui::test]
async fn scrolling_up_into_a_saved_message_does_not_jump(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
    crate::session::tests::feed_user(&session, "a long task", cx);
    let paragraphs = vec!["A paragraph about this step."; 30].join("\n\n");
    for step in 0..12 {
        crate::session::tests::feed_events(
            &session,
            vec![
                text(&format!("Step {step}.\n\n{paragraphs}")),
                tool_call(&format!("tool-{step}"), "Bash"),
            ],
            cx,
        );
    }
    session.update(cx, |session, cx| {
        session.update_settings(
            |settings| settings.permission = agent_harness::PermissionMode::FullAccess,
            cx,
        )
    });
    let id = session.read_with(cx, |session, _| session.metadata().id.clone());
    cx.executor().advance_clock(Duration::from_secs(60));
    let saved_entries = directory.path().join(format!("{id}.entries.json"));
    run_until(cx, |_| saved_entries.exists());
    let reopened_store = new_store(directory.path(), cx);
    cx.run_until_parked();
    let reopened = reopened_store
        .update(cx, |store, cx| store.open_session(&id, cx))
        .await
        .expect("chat reopens");

    let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (chat, cx) = cx.add_window_view(|window, cx| {
        ChatView::new(
            reopened.clone(),
            store.clone(),
            project,
            WeakEntity::new_invalid(),
            window,
            cx,
        )
    });
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    draw(cx);
    let tool_row = chat.read_with(cx, |chat, _| {
        let rows = &chat.transcript.rows;
        (1..rows.len())
            .rev()
            .filter(|&ix| {
                matches!(rows[ix].kind, RowKind::ToolGroup { .. })
                    && matches!(rows[ix - 1].kind, RowKind::Message(_))
            })
            .nth(3)
            .expect("a tool row below a reply")
    });
    chat.update(cx, |chat, cx| {
        chat.list.scroll_to(ListOffset {
            item_ix: tool_row,
            offset_in_item: px(0.),
        });
        cx.notify();
    });
    draw(cx);
    draw(cx);
    let tool_row_top = |cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, _| {
            chat.list
                .bounds_for_item(tool_row)
                .expect("tool row is on screen")
                .top()
        })
    };
    let before = tool_row_top(cx);
    chat.update(cx, |chat, cx| {
        chat.list.scroll_by(px(-30.));
        cx.notify();
    });
    draw(cx);
    assert_eq!(tool_row_top(cx) - before, px(30.));
}

#[gpui::test]
async fn new_output_leaves_the_reading_position_alone(cx: &mut TestAppContext) {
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
    crate::session::tests::feed_user(&session, "a long task", cx);
    for step in 0..40 {
        crate::session::tests::feed_events(
            &session,
            vec![
                text(&format!("Step {step}.\n\nMore about it.")),
                tool_call(&format!("tool-{step}"), "Bash"),
            ],
            cx,
        );
    }
    let (chat, cx) = cx.add_window_view(|window, cx| {
        ChatView::new(
            session.clone(),
            store.clone(),
            project,
            WeakEntity::new_invalid(),
            window,
            cx,
        )
    });
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    draw(cx);
    let rows_in_sync = |cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, _| {
            (chat.list.item_count(), chat.transcript.rows.len())
        })
    };
    assert_eq!(rows_in_sync(cx), (82, 82), "one long turn is many rows");
    let painted = chat.read_with(cx, |chat, _| chat.painted_rows.borrow().len());
    assert!(painted < 40, "only the rows on screen are drawn: {painted}");

    chat.update(cx, |chat, cx| {
        chat.list.scroll_to(ListOffset {
            item_ix: 12,
            offset_in_item: px(4.),
        });
        cx.notify();
    });
    draw(cx);
    let reading_position = |cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, _| {
            let top = chat.list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        })
    };
    assert_eq!(reading_position(cx), (12, px(4.)));
    for step in 40..44 {
        crate::session::tests::feed_events(
            &session,
            vec![
                text(&format!("Step {step}.")),
                tool_call(&format!("tool-{step}"), "Bash"),
                tool_call(&format!("tool-{step}-again"), "Bash"),
            ],
            cx,
        );
        draw(cx);
    }
    assert_eq!(rows_in_sync(cx), (90, 90));
    assert_eq!(reading_position(cx), (12, px(4.)));
}

#[gpui::test]
async fn lookups_wait_until_the_chat_is_shown(cx: &mut TestAppContext) {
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
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let chat = workspace.update_in(cx, |_, window, cx| {
        let weak = cx.entity().downgrade();
        cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        })
    });
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    draw(cx);
    assert!(!chat.read_with(cx, |chat, _| chat.has_rendered));

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx)
    });
    draw(cx);
    assert!(chat.read_with(cx, |chat, _| chat.has_rendered));
}

#[gpui::test]
async fn the_tab_updates_only_when_what_it_shows_changes(cx: &mut TestAppContext) {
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
    let tab_updates = Rc::new(Cell::new(0));
    cx.update(|_, cx| {
        cx.subscribe(&view, {
            let tab_updates = tab_updates.clone();
            move |_, event: &ItemEvent, _| {
                if matches!(event, ItemEvent::UpdateTab) {
                    tab_updates.set(tab_updates.get() + 1);
                }
            }
        })
        .detach()
    });
    let notify = |cx: &mut VisualTestContext| {
        session.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    };

    notify(cx);
    assert_eq!(tab_updates.get(), 0);

    crate::session::tests::feed_events(&session, vec![text("First words")], cx);
    notify(cx);
    assert_eq!(tab_updates.get(), 1, "the tab starts showing its spinner");

    for _ in 0..5 {
        crate::session::tests::feed_events(&session, vec![text(" and more")], cx);
        notify(cx);
    }
    assert_eq!(tab_updates.get(), 1, "streamed text leaves the tab alone");

    session.update(cx, |session, cx| {
        session.update_metadata(|metadata| metadata.title = "Renamed".into(), cx)
    });
    cx.run_until_parked();
    assert_eq!(tab_updates.get(), 2, "a new title reaches the tab");
}

#[gpui::test]
async fn spawn_rows_open_the_subagent_in_the_side_pane(cx: &mut TestAppContext) {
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
    crate::session::tests::feed_subagent(&session, cx);
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let chat = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let chat = cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
        chat
    });
    let open = |cx: &mut VisualTestContext| {
        chat.update_in(cx, |chat, window, cx| {
            let call = ToolCall::Unknown {
                name: "Agent: scan the repo".into(),
                input: None,
            };
            chat.open_subagent("spawn-1".into(), &call, window, cx)
        });
        cx.run_until_parked();
    };
    open(cx);
    open(cx);
    let tab_count = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |workspace, cx| {
            workspace.items_of_type::<ChatView>(cx).count()
        })
    };
    assert_eq!(
        tab_count(cx),
        1,
        "the subagent opens beside the chat, not in a tab"
    );
    chat.read_with(cx, |chat, cx| {
        let Some(side_pane::SidePaneContent::Subagent { view, .. }) = chat.side_pane_content()
        else {
            panic!("expected the subagent in the side pane");
        };
        let view = view.read(cx);
        assert_eq!(view.title(cx), "scan the repo");
        assert_eq!(view.entries(cx).len(), 3);
    });

    chat.update_in(cx, |chat, window, cx| {
        chat.move_side_pane_to_tab(window, cx)
    });
    cx.run_until_parked();
    open(cx);
    chat.update_in(cx, |chat, window, cx| {
        chat.move_side_pane_to_tab(window, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        tab_count(cx),
        2,
        "moving to a tab twice reuses the subagent tab"
    );
    assert!(chat.read_with(cx, |chat, _| chat.side_pane_content().is_none()));
    let subagent_view = workspace
        .read_with(cx, |workspace, cx| {
            workspace
                .items_of_type::<ChatView>(cx)
                .find(|view| view.read(cx).is_subagent())
        })
        .expect("subagent tab");
    subagent_view.read_with(cx, |view, cx| {
        assert_eq!(view.title(cx), "scan the repo");
        assert_eq!(view.entries(cx).len(), 3);
    });
}

#[gpui::test]
async fn pane_keeps_focus_while_the_agent_streams(cx: &mut TestAppContext) {
    use agent_harness::AgentEvent;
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
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let chat = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let chat = cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
        chat
    });
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    crate::session::tests::feed_events(
        &session,
        vec![AgentEvent::TextDelta {
            text: "First reply with some words.".into(),
        }],
        cx,
    );
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    draw(cx);
    let focus_targets: Vec<(&str, FocusHandle)> = cx.update(|_, cx| {
        let markdown = chat
            .read(cx)
            .entries(cx)
            .iter()
            .find_map(|entry| match entry {
                Entry::Assistant { markdown, .. } => Some(markdown.focus_handle(cx)),
                _ => None,
            });
        [
            ("composer", Some(chat.read(cx).composer.focus_handle(cx))),
            ("reply", markdown),
        ]
        .into_iter()
        .filter_map(|(name, handle)| Some((name, handle?)))
        .collect()
    });
    for (name, target) in focus_targets {
        cx.update(|window, cx| window.focus(&target, cx));
        draw(cx);
        let mut lost = Vec::new();
        for step in 0..40 {
            let events = match step % 5 {
                0 => vec![AgentEvent::ReasoningDelta {
                    text: format!("thinking {step} "),
                }],
                1 => vec![AgentEvent::ToolCall {
                    id: format!("tool-{step}"),
                    call: ToolCall::Unknown {
                        name: "Bash".into(),
                        input: None,
                    },
                }],
                2 => vec![AgentEvent::ToolResult {
                    id: format!("tool-{}", step - 1),
                    is_error: false,
                    output: Some("ok".into()),
                    diff: None,
                }],
                3 => vec![AgentEvent::TextDelta {
                    text: format!("more text {step} "),
                }],
                _ => vec![AgentEvent::AssistantMessageCompleted {
                    assistant_message_id: String::new(),
                }],
            };
            crate::session::tests::feed_events(&session, events, cx);
            draw(cx);
            let focused = cx.update(|window, cx| pane.read(cx).has_focus(window, cx));
            if !focused {
                lost.push(step);
            }
        }
        assert!(
            lost.is_empty(),
            "pane lost focus ({name} focused) at steps {lost:?}"
        );
    }
}

#[gpui::test]
async fn generated_images_reserve_their_height_before_they_load(cx: &mut TestAppContext) {
    use agent_harness::AgentEvent;
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    let directory = tempfile::tempdir().expect("temporary directory");
    let picture = directory.path().join("picture.png");
    image::RgbImage::new(1024, 768)
        .save(&picture)
        .expect("write png");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Codex, directory.path().to_path_buf(), cx)
    });
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let chat = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let chat = cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
        chat
    });
    cx.run_until_parked();
    crate::session::tests::feed_events(
        &session,
        vec![AgentEvent::GeneratedImage {
            id: "image".into(),
            path: picture.to_string_lossy().into_owned(),
            name: "picture.png".into(),
            mime_type: "image/png".into(),
        }],
        cx,
    );
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    let turn_height = chat.read_with(cx, |chat, _| {
        chat.list
            .bounds_for_item(0)
            .map(|bounds| bounds.size.height)
    });
    assert!(
        turn_height.is_some_and(|height| height >= px(384.)),
        "{turn_height:?}"
    );
}

#[gpui::test]
async fn chats_rename_from_their_tab_whether_or_not_it_is_active(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let open_chat = |cx: &mut VisualTestContext| {
        let session = store.update(cx, |store, cx| {
            store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
        });
        session.update(cx, |session, cx| {
            session.update_metadata(|metadata| metadata.title = "Old name".into(), cx)
        });
        workspace.update_in(cx, |workspace, window, cx| {
            let weak = cx.entity().downgrade();
            let chat = cx.new(|cx| {
                ChatView::new(
                    session.clone(),
                    store.clone(),
                    project.clone(),
                    weak,
                    window,
                    cx,
                )
            });
            workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
            chat
        })
    };
    let background = open_chat(cx);
    let active = open_chat(cx);
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    let rename = |chat: &Entity<ChatView>,
                  text: &str,
                  finish: &dyn gpui::Action,
                  cx: &mut VisualTestContext| {
        draw(cx);
        cx.update(|window, cx| {
            let target = chat.read(cx).composer.focus_handle(cx);
            target.dispatch_action(&RenameChat, window, cx);
        });
        draw(cx);
        let editor = chat
            .read_with(cx, |chat, _| chat.rename_editor.clone())
            .expect("the tab should be renaming");
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| editor.set_text(text, window, cx));
            editor.focus_handle(cx).dispatch_action(finish, window, cx);
        });
        draw(cx);
        assert!(chat.read_with(cx, |chat, _| chat.rename_editor.is_none()));
    };
    let title = |chat: &Entity<ChatView>, cx: &mut VisualTestContext| {
        chat.read_with(cx, |chat, cx| chat.title(cx))
    };

    rename(&active, "Release notes", &menu::Confirm, cx);
    assert_eq!(title(&active, cx), "Release notes");

    rename(&background, "Ignored", &menu::Cancel, cx);
    assert_eq!(title(&background, cx), "Old name");
    rename(&background, "Background chat", &menu::Confirm, cx);
    assert_eq!(title(&background, cx), "Background chat");
}

#[gpui::test]
async fn focus_left_on_a_message_scrolled_out_of_view_moves_to_the_composer(
    cx: &mut TestAppContext,
) {
    use agent_harness::AgentEvent;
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
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    let chat = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let chat = cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
        chat
    });
    let pane = workspace.read_with(cx, |workspace, _| workspace.active_pane().clone());
    for turn in 0..60 {
        crate::session::tests::feed_user(&session, &format!("question {turn}"), cx);
        crate::session::tests::feed_events(
            &session,
            vec![AgentEvent::TextDelta {
                text: format!("Answer {turn}.\n\nSecond paragraph.\n\nThird paragraph."),
            }],
            cx,
        );
    }
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    };
    chat.update(cx, |chat, cx| {
        chat.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    });
    draw(cx);
    let first_reply = chat.read_with(cx, |chat, cx| {
        chat.entries(cx).iter().find_map(|entry| match entry {
            Entry::Assistant { markdown, .. } => Some(markdown.focus_handle(cx)),
            _ => None,
        })
    });
    let first_reply = first_reply.expect("an assistant reply");
    let other_session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
    let other_chat = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let other = cx.new(|cx| {
            ChatView::new(
                other_session,
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.split_item(
            workspace::SplitDirection::Right,
            Box::new(other.clone()),
            window,
            cx,
        );
        other
    });
    draw(cx);
    cx.update(|window, cx| window.focus(&other_chat.read(cx).composer.focus_handle(cx), cx));
    draw(cx);
    cx.update(|window, cx| window.focus(&first_reply, cx));
    draw(cx);
    assert!(cx.update(|window, cx| pane.read(cx).has_focus(window, cx)));

    chat.update(cx, |chat, cx| {
        chat.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    });
    let mut frames = String::new();
    for _ in 0..8 {
        draw(cx);
        frames.push(
            if cx.update(|window, cx| pane.read(cx).has_focus(window, cx)) {
                '+'
            } else {
                '-'
            },
        );
    }
    assert_eq!(frames, "++++++++", "pane focus per frame");
    let composer_focused =
        cx.update(|window, cx| chat.read(cx).composer.focus_handle(cx).is_focused(window));
    assert!(composer_focused, "focus falls back to the composer");
}

#[gpui::test]
async fn model_picker_closes_on_a_click_elsewhere(cx: &mut TestAppContext) {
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
    view.update_in(cx, |view, window, cx| view.model_picker.show(window, cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.model_picker.is_deployed()));
    cx.simulate_click(point(px(4.), px(4.)), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(!view.read_with(cx, |view, _| view.model_picker.is_deployed()));
}

#[gpui::test]
async fn at_mentions_search_project_files(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    bind_composer_keys(cx);
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/proj",
        serde_json::json!({ "src": { "main.rs": "", "lib.rs": "" }, "README.md": "" }),
    )
    .await;
    let project = project::Project::test(fs, [std::path::Path::new("/proj")], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, "/proj".into(), cx)
    });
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
    view.update_in(cx, |view, window, cx| {
        window.focus(&view.composer.focus_handle(cx), cx)
    });
    cx.simulate_input("look at @");
    cx.run_until_parked();
    assert_eq!(matches(&view, cx), ["src", "README.md"]);
    cx.simulate_input("mai");
    cx.run_until_parked();
    assert_eq!(matches(&view, cx), ["main.rs"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&view, cx), "look at @src/main.rs ");
    let shown = view.update(cx, |view, cx| {
        view.composer
            .update(cx, |editor, cx| editor.display_text(cx))
    });
    assert_eq!(shown, "look at ⋯ ");
    view.update_in(cx, |view, window, cx| {
        view.composer.update(cx, |editor, cx| {
            editor.backspace(&editor::actions::Backspace, window, cx);
            editor.backspace(&editor::actions::Backspace, window, cx);
        })
    });
    assert_eq!(composer_text(&view, cx), "look at ");
}

#[gpui::test]
async fn saved_messages_are_found_even_after_the_chat_changes(cx: &mut TestAppContext) {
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
    crate::session::tests::feed_stopped_turn(
        &session,
        "first question",
        1,
        ToolCall::Glob {
            pattern: "*.rs".into(),
        },
        cx,
    );
    crate::session::tests::feed_events(
        &session,
        vec![agent_harness::AgentEvent::TextDelta {
            text: "First answer".into(),
        }],
        cx,
    );
    crate::session::tests::feed_stopped_turn(
        &session,
        "second question",
        1,
        ToolCall::Glob {
            pattern: "*.md".into(),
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
    let reveal = |entry: usize, text: &str, cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            view.reveal_message(entry, text, cx)
                .then_some(view.revealed_turn)
                .flatten()
        })
    };
    let answer = session.read_with(cx, |session, _| {
        session
            .entries()
            .iter()
            .position(|entry| matches!(entry, Entry::Assistant { .. }))
    });
    assert_eq!(
        reveal(answer.expect("an answer"), "First answer", cx),
        Some(0)
    );
    assert_eq!(
        reveal(0, "second question", cx),
        Some(1),
        "a stale position falls back to the text"
    );
    assert_eq!(reveal(0, "never sent", cx), None);
}

#[gpui::test]
async fn editing_a_stopped_message_puts_it_back_in_the_input(cx: &mut TestAppContext) {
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
    crate::session::tests::feed_stopped_turn(
        &session,
        "fix teh bug",
        1,
        ToolCall::Glob {
            pattern: "*.rs".into(),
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
    view.update_in(cx, |view, window, cx| {
        view.composer
            .update(cx, |editor, cx| editor.set_text("and the docs", window, cx));
        view.edit_last_message(window, cx);
    });
    assert_eq!(composer_text(&view, cx), "fix teh bug\n\nand the docs");
    assert!(session.read_with(cx, |session, _| session.entries().is_empty()));
    assert_eq!(
        session.read_with(cx, |session, _| session.editable_message()),
        None
    );
}

#[gpui::test]
async fn at_mentions_start_with_recent_files_and_rank_files_first(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    bind_composer_keys(cx);
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/proj",
        serde_json::json!({
            "src": { "main.rs": "", "lib.rs": "" },
            "lib": {},
            "README.md": "",
        }),
    )
    .await;
    let project = project::Project::test(fs, [std::path::Path::new("/proj")], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, "/proj".into(), cx)
    });
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |multi, _| multi.workspace().clone());
    for path in ["/proj/src/lib.rs", "/proj/src/main.rs"] {
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(path.into(), Default::default(), window, cx)
            })
            .await
            .expect("open file");
    }
    let view = workspace.update_in(cx, |workspace, window, cx| {
        let weak = cx.entity().downgrade();
        let chat = cx.new(|cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project.clone(),
                weak,
                window,
                cx,
            )
        });
        workspace.add_item_to_active_pane(Box::new(chat.clone()), None, true, window, cx);
        chat
    });
    view.update_in(cx, |view, window, cx| {
        window.focus(&view.composer.focus_handle(cx), cx)
    });
    cx.simulate_input("@");
    cx.run_until_parked();
    assert_eq!(matches(&view, cx), ["main.rs", "lib.rs"]);
    cx.simulate_input("lib");
    cx.run_until_parked();
    assert_eq!(matches(&view, cx), ["lib.rs", "lib"]);
}

#[gpui::test]
async fn file_links_open_read_only_in_the_side_pane(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        "/proj",
        serde_json::json!({ "src": { "main.rs": "fn main() {}\n" } }),
    )
    .await;
    let project = project::Project::test(fs, [std::path::Path::new("/proj")], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, "/proj".into(), cx)
    });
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
    let target = links::FileTarget {
        path: "/proj/src/main.rs".into(),
        line: Some(1),
    };
    view.update_in(cx, |view, window, cx| {
        view.open_file_in_side_pane(target, window, cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        let Some(side_pane::SidePaneContent::File { editor, .. }) = view.side_pane_content() else {
            panic!("expected the file in the side pane");
        };
        let editor = editor.read(cx);
        assert!(editor.read_only(cx));
        assert_eq!(editor.text(cx), "fn main() {}\n");
    });
    view.update_in(cx, |view, window, cx| view.close_side_pane(window, cx));
    assert!(view.read_with(cx, |view, _| view.side_pane_content().is_none()));
}

#[gpui::test]
async fn dollar_menu_lists_claude_skills(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    bind_composer_keys(cx);
    let directory = tempfile::tempdir().expect("temporary directory");
    let skill = directory.path().join(".claude/skills/review");
    std::fs::create_dir_all(&skill).expect("skill directory");
    std::fs::write(skill.join("SKILL.md"), "body").expect("skill file");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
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
    view.update_in(cx, |view, window, cx| {
        window.focus(&view.composer.focus_handle(cx), cx)
    });

    cx.simulate_input("use $");
    run_until(cx, |cx| {
        store.read_with(cx, |store, _| {
            store
                .commands(AgentKind::Claude, directory.path())
                .is_some_and(|catalog| catalog.loaded)
        })
    });
    assert_eq!(matches(&view, cx), ["review"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&view, cx), "use $review ");
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.composer_skills,
            [agent_harness::SkillRef {
                name: "review".into(),
                path: "claude-skill:review".into(),
            }]
        )
    });
}

#[gpui::test]
async fn slash_menu_inserts_agent_commands_and_runs_wu_commands(cx: &mut TestAppContext) {
    cx.update(|cx| {
        workspace::AppState::test(cx);
        editor::init(cx);
    });
    bind_composer_keys(cx);
    let directory = tempfile::tempdir().expect("temporary directory");
    let store = new_store(directory.path(), cx);
    store.update(cx, |store, _| store.skip_plan_usage());
    let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
    let session = store.update(cx, |store, cx| {
        store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
    });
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
    view.update_in(cx, |view, window, cx| {
        window.focus(&view.composer.focus_handle(cx), cx)
    });

    cx.simulate_input("/re");
    run_until(cx, |cx| {
        store.read_with(cx, |store, _| {
            store
                .commands(AgentKind::Claude, directory.path())
                .is_some_and(|catalog| catalog.loaded)
        })
    });
    assert_eq!(matches(&view, cx), ["review", "resume"]);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(composer_text(&view, cx), "/review ");
    let shown = view.update(cx, |view, cx| {
        view.composer
            .update(cx, |editor, cx| editor.display_text(cx))
    });
    assert_eq!(shown, "⋯ ");
    view.read_with(cx, |view, _| assert!(view.command_menu.is_none()));

    view.update_in(cx, |view, window, cx| {
        view.composer
            .update(cx, |editor, cx| editor.clear(window, cx))
    });
    cx.simulate_input("/");
    assert!(matches(&view, cx).contains(&"compact".to_string()));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |view, _| assert!(view.command_menu.is_none()));
    cx.simulate_input("sto");
    assert_eq!(matches(&view, cx), ["stop"]);
    cx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&view, cx), "");

    cx.simulate_input("/");
    let names = matches(&view, cx);
    assert!(!names.contains(&"usage".to_string()));
    assert_eq!(names.iter().filter(|name| *name == "model").count(), 1);
    cx.simulate_keystrokes("escape");
    cx.simulate_input("usage now");
    cx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&view, cx), "");
    session.read_with(cx, |session, _| assert!(session.entries().is_empty()));

    cx.simulate_input("/nothing-like-this");
    assert!(matches(&view, cx).is_empty());
    cx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&view, cx), "");
    session.read_with(cx, |session, _| {
        assert!(matches!(
            session.entries().first(),
            Some(Entry::User { text, .. }) if text.as_ref() == "/nothing-like-this"
        ))
    });
}
