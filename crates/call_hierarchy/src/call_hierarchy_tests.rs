use super::*;
use futures::StreamExt as _;
use gpui::{Hsla, TestAppContext, VisualTestContext};
use language::{FakeLspAdapter, LanguageConfig, LanguageMatcher, LanguageName};
use project::{CallHierarchyItem, FakeFs};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use theme::SyntaxTheme;
use util::{path, rel_path::rel_path};
use workspace::{AppState, MultiWorkspace};

#[gpui::test]
async fn test_call_display_basic(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"main.rs": source()}}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "my_function",
        path!("/test/src/main.rs").as_ref(),
        10,
        None,
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    #[cfg(not(windows))]
    let expected_path = "test/src/main.rs:11";
    #[cfg(windows)]
    let expected_path = "test\\src\\main.rs:11";

    assert_eq!(display.name, "my_function");
    assert_eq!(display.detail, None);
    assert_eq!(display.path.as_deref(), Some(expected_path));
}

#[gpui::test]
async fn test_call_display_external_path_compacted(cx: &mut TestAppContext) {
    init_test(cx);

    let home_dir = util::paths::home_dir();
    let external_path = home_dir
        .join("projects")
        .join("app")
        .join("src")
        .join("main.rs");

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    fs.insert_tree(
        &home_dir,
        json!({"projects": {"app": {"src": {"main.rs": source()}}}}),
    )
    .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call("my_function", &external_path, 10, None, &project, cx).await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "macos"))]
    let expected_path = "~/projects/app/src/main.rs:11".to_string();
    #[cfg(windows)]
    let expected_path = format!("{}:11", external_path.to_string_lossy());

    assert_eq!(display.name, "my_function");
    assert_eq!(display.detail, None);
    assert_eq!(display.path.as_deref(), Some(expected_path.as_str()));
}

#[gpui::test]
async fn test_call_display_with_detail(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"lib.rs": source()}}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "helper",
        path!("/test/src/lib.rs").as_ref(),
        5,
        Some("fn helper() -> i32".to_string()),
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    #[cfg(not(windows))]
    let expected_path = "test/src/lib.rs:6";
    #[cfg(windows)]
    let expected_path = "test\\src\\lib.rs:6";

    assert_eq!(display.name, "helper");
    assert_eq!(display.detail.as_deref(), Some("() -> i32"));
    assert_eq!(display.path.as_deref(), Some(expected_path));
}

#[gpui::test]
async fn test_call_display_prefers_label_suffix(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"lib.rs": source()}}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let mut call = make_call(
        "helper",
        path!("/test/src/lib.rs").as_ref(),
        5,
        Some("fn helper(&self) -> i32".to_string()),
        &project,
        cx,
    )
    .await;
    call.label = Some(Arc::new(CodeLabel::new(
        "fn helper(&self) -> i32".to_string(),
        3..9,
        Vec::new(),
    )));

    let display = cx.update(|cx| compute_call_display(&call, cx));
    assert_eq!(display.detail.as_deref(), Some("(&self) -> i32"));
}

#[gpui::test]
async fn test_call_display_trims_raw_detail_after_symbol_name(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"lib.rs": source()}}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "helper",
        path!("/test/src/lib.rs").as_ref(),
        5,
        Some("fn helper(&self, arg: i32) -> i32".to_string()),
        &project,
        cx,
    )
    .await;

    let display = cx.update(|cx| compute_call_display(&call, cx));
    assert_eq!(display.detail.as_deref(), Some("(&self, arg: i32) -> i32"));
}

#[gpui::test]
async fn test_call_display_multiline_detail(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "foo",
        path!("/test/main.rs").as_ref(),
        0,
        Some("line1\nline2\nline3".to_string()),
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    assert_eq!(display.name, "foo");
    assert_eq!(display.detail.as_deref(), Some("line1 line2 line3"));
}

#[gpui::test]
async fn test_call_display_multiline_where_clause(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "contains",
        path!("/test/main.rs").as_ref(),
        0,
        Some(
            "fn contains<Q>(&self, value: &Q) -> bool\nwhere\n    Q: ?Sized,\n    T: Borrow<Q>,"
                .to_string(),
        ),
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    assert_eq!(
        display.detail.as_deref(),
        Some("<Q>(&self, value: &Q) -> bool where Q: ?Sized, T: Borrow<Q>")
    );
}

#[gpui::test]
async fn test_call_display_multiline_params(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "hints",
        path!("/test/main.rs").as_ref(),
        0,
        Some(
            "fn hints(\n    hints: &mut Vec<InlayHint>,\n    ctx: &mut InlayHintCtx,\n)"
                .to_string(),
        ),
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    assert_eq!(
        display.detail.as_deref(),
        Some("(hints: &mut Vec<InlayHint>, ctx: &mut InlayHintCtx)")
    );
}

#[gpui::test]
async fn test_call_display_single_letter_name(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "f",
        path!("/test/main.rs").as_ref(),
        0,
        Some("fn f()".to_string()),
        &project,
        cx,
    )
    .await;
    let display = cx.update(|cx| compute_call_display(&call, cx));

    assert_eq!(display.detail.as_deref(), Some("()"));
}

#[gpui::test]
async fn test_signature_label_highlights(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"main.rs": source()}))
        .await;
    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;

    let call = make_call(
        "handle_event",
        path!("/test/main.rs").as_ref(),
        0,
        Some("fn handle_event(\n    ctx: &mut InlayHintCtx<'_>,\n) -> bool".to_string()),
        &project,
        cx,
    )
    .await;

    let language = rust_lang_with_highlights();
    let label = signature_label(&call.item, &language).expect("signature label");
    assert_eq!(
        label.text,
        "fn handle_event(ctx: &mut InlayHintCtx<'_>) -> bool"
    );
    assert_eq!(label.filter_range, 3..15);
    assert_eq!(&label.text[label.filter_range.clone()], "handle_event");

    let grammar = language.grammar().expect("grammar");
    let keyword = grammar.highlight_id_for_name("keyword").expect("keyword");
    let function = grammar.highlight_id_for_name("function").expect("function");
    let type_id = grammar.highlight_id_for_name("type").expect("type");
    let lifetime = grammar.highlight_id_for_name("lifetime").expect("lifetime");
    assert_eq!(
        label.runs,
        vec![
            (0..2, keyword),
            (3..15, function),
            (22..25, keyword),
            (26..38, type_id),
            (39..41, lifetime),
        ]
    );
}

#[test]
fn test_find_symbol_name() {
    assert_eq!(find_symbol_name("fn f()", "f"), Some(3));
    assert_eq!(find_symbol_name("static void a(int a)", "a"), Some(12));
    assert_eq!(
        find_symbol_name("fn contains<Q>(q: &Q)", "contains"),
        Some(3)
    );
    assert_eq!(find_symbol_name("fn foo_bar(foo: Foo)", "foo"), Some(11));
    assert_eq!(find_symbol_name("namespace::Class", "foo"), None);
    assert_eq!(find_symbol_name("fn foo()", ""), None);
}

#[gpui::test]
async fn test_call_hierarchy_modal_basic(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) =
        setup_modal_test("fn main() { helper(); }\nfn helper() {}\n", cx).await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("main", uri, 0)])) }
        }
    });

    fake_server.set_request_handler::<lsp::request::CallHierarchyOutgoingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyOutgoingCall {
                    to: make_lsp_call_hierarchy_item("helper", uri, 1),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("Call hierarchy modal should be open");
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.state, FetchState::Loaded);
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("main")
        );
        assert_eq!(delegate.calls.len(), 1);
        assert_eq!(delegate.calls[0].item.name, "helper");
        assert_eq!(delegate.calls[0].site_count, 1);
    });
}

#[gpui::test]
async fn test_call_hierarchy_modal_incoming_mode(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) =
        setup_modal_test("fn main() { helper(); }\nfn helper() {}\n", cx).await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("helper", uri, 1)])) }
        }
    });

    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("main", uri, 0),
                    from_ranges: vec![lsp::Range {
                        start: lsp::Position {
                            line: 0,
                            character: 12,
                        },
                        end: lsp::Position {
                            line: 0,
                            character: 18,
                        },
                    }],
                }]))
            }
        }
    });

    cx.dispatch_action(ShowIncomingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("Call hierarchy modal should be open in incoming mode");
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.mode, CallHierarchyMode::Incoming);
        assert_eq!(delegate.calls.len(), 1);
        assert_eq!(delegate.calls[0].item.name, "main");
        let target_start = delegate.calls[0]
            .target
            .range
            .start
            .to_point(&delegate.calls[0].target.buffer.read(cx).snapshot());
        assert_eq!(target_start, language::Point::new(0, 12));
    });

    let editor = workspace
        .update(cx, |workspace, cx| workspace.active_item_as::<Editor>(cx))
        .expect("editor should be open");
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.dispatch_action(menu::SelectNext);
    let highlighted_rows = highlighted_display_rows(&editor, cx);
    assert_eq!(
        highlighted_rows,
        vec![0],
        "selecting a call should preview its call site in the editor"
    );

    cx.dispatch_action(menu::Cancel);
    let highlighted_rows = highlighted_display_rows(&editor, cx);
    assert_eq!(
        highlighted_rows,
        Vec::<u32>::new(),
        "dismissing the modal should clear the preview highlights"
    );
}

#[gpui::test]
async fn test_call_hierarchy_modal_filtering(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) = setup_modal_test(
        "fn main() { foo(); bar(); baz(); }\nfn foo() {}\nfn bar() {}\nfn baz() {}\n",
        cx,
    )
    .await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("main", uri, 0)])) }
        }
    });

    fake_server.set_request_handler::<lsp::request::CallHierarchyOutgoingCalls, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(vec![
                    lsp::CallHierarchyOutgoingCall {
                        to: make_lsp_call_hierarchy_item("foo", uri.clone(), 1),
                        from_ranges: Vec::new(),
                    },
                    lsp::CallHierarchyOutgoingCall {
                        to: make_lsp_call_hierarchy_item("bar_1", uri.clone(), 2),
                        from_ranges: Vec::new(),
                    },
                    lsp::CallHierarchyOutgoingCall {
                        to: make_lsp_call_hierarchy_item("bar_2", uri.clone(), 2),
                        from_ranges: Vec::new(),
                    },
                    lsp::CallHierarchyOutgoingCall {
                        to: make_lsp_call_hierarchy_item("baz", uri, 3),
                        from_ranges: Vec::new(),
                    },
                ]))
            }
        }
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor().run_until_parked();

    let modal = workspace.update(cx, |workspace, cx| {
        workspace.active_modal::<CallHierarchyView>(cx)
    });
    assert!(modal.is_some(), "Modal should be open");

    let modal = modal.unwrap();
    let match_count_before =
        modal.read_with(cx, |view, cx| view.picker.read(cx).delegate.matches.len());
    assert_eq!(match_count_before, 4, "Should have 4 matches initially");

    let task = modal.update_in(cx, |view, window, cx| {
        view.picker.update(cx, |picker, cx| {
            picker
                .delegate
                .update_matches("bar".to_string(), window, cx)
        })
    });
    task.await;
    cx.executor().run_until_parked();

    let match_count_after =
        modal.read_with(cx, |view, cx| view.picker.read(cx).delegate.matches.len());
    assert_eq!(
        match_count_after, 2,
        "Filter 'bar' should match 2 entries (bar, baz)"
    );
}

#[gpui::test]
async fn test_call_hierarchy_modal_direction_toggle(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) =
        setup_modal_test("fn main() { helper(); }\nfn helper() {}\n", cx).await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("helper", uri, 1)])) }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyOutgoingCalls, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyOutgoingCall {
                    to: make_lsp_call_hierarchy_item("callee", uri, 1),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("caller", uri, 0),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.mode, CallHierarchyMode::Outgoing);
        assert_eq!(delegate.calls[0].item.name, "callee");
    });

    let picker_focused = cx.update(|window, cx| {
        modal
            .read(cx)
            .picker
            .focus_handle(cx)
            .contains_focused(window, cx)
    });
    assert!(picker_focused, "opening the modal should focus the picker");

    cx.dispatch_action(ToggleDirection);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.mode, CallHierarchyMode::Incoming);
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("helper"),
            "toggling direction should keep the same root"
        );
        assert_eq!(delegate.calls[0].item.name, "caller");
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.mode, CallHierarchyMode::Outgoing);
        assert_eq!(delegate.calls[0].item.name, "callee");
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    let has_modal = workspace.update(cx, |workspace, cx| {
        workspace.active_modal::<CallHierarchyView>(cx).is_some()
    });
    assert!(
        !has_modal,
        "dispatching the current mode's action should dismiss the modal"
    );
}

#[gpui::test]
async fn test_call_hierarchy_modal_expand_and_back(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) = setup_modal_test(
        "fn main() { alpha(); helper(); zeta(); }\nfn alpha() {}\nfn helper() { leaf(); }\nfn zeta() {}\nfn leaf() {}\n",
        cx,
    )
    .await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("main", uri, 0)])) }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyOutgoingCalls, _, _>({
        move |params, _| {
            let uri = test_uri.clone();
            async move {
                let callees = match params.item.name.as_str() {
                    "main" => vec![
                        make_lsp_call_hierarchy_item("alpha", uri.clone(), 1),
                        make_lsp_call_hierarchy_item("helper", uri.clone(), 2),
                        make_lsp_call_hierarchy_item("zeta", uri, 3),
                    ],
                    "helper" => vec![make_lsp_call_hierarchy_item("leaf", uri, 4)],
                    _ => Vec::new(),
                };
                Ok(Some(
                    callees
                        .into_iter()
                        .map(|to| lsp::CallHierarchyOutgoingCall {
                            to,
                            from_ranges: Vec::new(),
                        })
                        .collect(),
                ))
            }
        }
    });

    cx.dispatch_action(ShowOutgoingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    let picker = modal.read_with(cx, |view, _| view.picker.clone());
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .calls
                .iter()
                .map(|call| call.item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "helper", "zeta"]
        );
    });

    cx.update(|_, cx| {
        cx.bind_keys([
            gpui::KeyBinding::new("right", editor::actions::MoveRight, Some("Editor")),
            gpui::KeyBinding::new("left", editor::actions::MoveLeft, Some("Editor")),
            gpui::KeyBinding::new("down", menu::SelectNext, Some("Picker > Editor")),
            gpui::KeyBinding::new(
                "cmd-k right",
                menu::SelectChild,
                Some("CallHierarchyPicker > Picker > Editor"),
            ),
            gpui::KeyBinding::new(
                "cmd-k left",
                menu::SelectParent,
                Some("CallHierarchyPicker > Picker > Editor"),
            ),
        ]);
    });

    cx.simulate_keystrokes("down cmd-k right");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("helper"),
            "the expand chord should re-root the hierarchy at the selected call"
        );
        assert_eq!(
            delegate
                .root_stack
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            vec!["main"]
        );
        assert_eq!(delegate.calls[0].item.name, "leaf");
        assert_eq!(view.picker.read(cx).query(cx), "");
    });

    cx.simulate_keystrokes("cmd-k right");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("leaf")
        );
        assert_eq!(delegate.state, FetchState::Loaded);
        assert_eq!(
            delegate.calls.len(),
            0,
            "leaf function should have no callees"
        );
    });

    cx.simulate_keystrokes("cmd-k left");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("helper"),
            "the back chord should step back up from the empty leaf state"
        );
        assert_eq!(delegate.selected_index, 0);
        assert_eq!(
            delegate.selected_call().map(|call| call.item.name.as_str()),
            Some("leaf"),
            "stepping back should select the item we drilled into"
        );
    });

    cx.simulate_keystrokes("cmd-k left");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("main")
        );
        assert_eq!(delegate.root_stack.len(), 0);
        assert_eq!(
            delegate.selected_index, 1,
            "stepping back should reselect the item we drilled into, not the first row"
        );
        assert_eq!(
            delegate.selected_call().map(|call| call.item.name.as_str()),
            Some("helper")
        );
    });

    let collapsed_again = picker.update_in(cx, |picker, window, cx| {
        picker.delegate.select_parent(window, cx)
    });
    assert_eq!(collapsed_again, None);

    cx.simulate_input("he");
    cx.simulate_keystrokes("right");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("main"),
            "a bare arrow must not expand the hierarchy"
        );
        assert_eq!(view.picker.read(cx).query(cx), "he");
    });

    cx.simulate_keystrokes("cmd-k right");
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate
                .root_item
                .as_ref()
                .map(|root_item| root_item.name.as_str()),
            Some("helper"),
            "expanding a filtered selection should drill into it"
        );
        assert_eq!(view.picker.read(cx).query(cx), "");
    });
}

#[gpui::test]
async fn test_call_hierarchy_modal_refreshes_on_buffer_registration(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) =
        setup_modal_test("fn main() { helper(); }\nfn helper() {}\n", cx).await;

    let server_ready = Arc::new(AtomicBool::new(false));
    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        let server_ready = server_ready.clone();
        move |_, _| {
            let uri = uri.clone();
            let server_ready = server_ready.clone();
            async move {
                if server_ready.load(Ordering::Acquire) {
                    Ok(Some(vec![make_lsp_call_hierarchy_item("helper", uri, 1)]))
                } else {
                    Ok(Some(Vec::new()))
                }
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("main", uri, 0),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });

    cx.dispatch_action(ShowIncomingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    let (project, buffer_id) = modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate.state,
            FetchState::NoSymbol,
            "prepare against a not-yet-ready server should find nothing"
        );
        assert_eq!(
            delegate.root_item.as_ref().map(|item| item.name.as_str()),
            None
        );
        let buffer = delegate
            .queried_buffer
            .clone()
            .expect("queried buffer should be recorded");
        (delegate.project.clone(), buffer.read(cx).remote_id())
    });

    let emit_registered = |cx: &mut VisualTestContext| {
        project.update(cx, |_, cx| {
            cx.emit(project::Event::LanguageServerBufferRegistered {
                server_id: lsp::LanguageServerId(0),
                buffer_id,
                buffer_abs_path: std::path::PathBuf::from(path!("/test/src/main.rs")),
                name: None,
            });
        });
    };

    server_ready.store(true, Ordering::Release);
    emit_registered(cx);
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate.root_item.as_ref().map(|item| item.name.as_str()),
            Some("helper"),
            "buffer registration should retry the preparation"
        );
        assert_eq!(delegate.calls[0].item.name, "main");
    });

    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("other", uri, 0),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });
    emit_registered(cx);
    emit_work_end(&project, cx);
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate.calls[0].item.name, "main",
            "server events after results arrived should not refetch"
        );
    });
}

#[gpui::test]
async fn test_call_hierarchy_modal_refreshes_on_lsp_work_end(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) =
        setup_modal_test("fn main() { helper(); }\nfn helper() {}\n", cx).await;

    let server_ready = Arc::new(AtomicBool::new(false));
    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        let server_ready = server_ready.clone();
        move |_, _| {
            let uri = uri.clone();
            let server_ready = server_ready.clone();
            async move {
                if server_ready.load(Ordering::Acquire) {
                    Ok(Some(vec![make_lsp_call_hierarchy_item("helper", uri, 1)]))
                } else {
                    Ok(Some(Vec::new()))
                }
            }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("main", uri, 0),
                    from_ranges: Vec::new(),
                }]))
            }
        }
    });

    cx.dispatch_action(ShowIncomingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    let project = modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.state, FetchState::NoSymbol);
        delegate.project.clone()
    });

    emit_work_end(&project, cx);
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        assert_eq!(
            view.picker.read(cx).delegate.state,
            FetchState::NoSymbol,
            "a retry against a still-empty server should stay empty"
        );
    });

    server_ready.store(true, Ordering::Release);
    emit_work_end(&project, cx);
    cx.executor().run_until_parked();
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate.root_item.as_ref().map(|item| item.name.as_str()),
            Some("helper"),
            "finished language server work should retry the preparation"
        );
        assert_eq!(delegate.calls[0].item.name, "main");
    });
}

#[gpui::test]
async fn test_call_hierarchy_modal_no_symbol(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, _test_uri, cx) = setup_modal_test("fn main() {}\n", cx).await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>(
        move |_, _| async move { Ok(Some(Vec::new())) },
    );

    cx.dispatch_action(ShowIncomingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(delegate.state, FetchState::NoSymbol);
        assert_eq!(delegate.calls.len(), 0);
    });
}

#[gpui::test]
async fn test_call_hierarchy_modal_groups_call_sites(cx: &mut TestAppContext) {
    init_test(cx);
    let (workspace, fake_server, test_uri, cx) = setup_modal_test(
        "fn main() { helper(); helper(); helper(); }\nfn helper() {}\n",
        cx,
    )
    .await;

    fake_server.set_request_handler::<lsp::request::CallHierarchyPrepare, _, _>({
        let uri = test_uri.clone();
        move |_, _| {
            let uri = uri.clone();
            async move { Ok(Some(vec![make_lsp_call_hierarchy_item("helper", uri, 1)])) }
        }
    });
    fake_server.set_request_handler::<lsp::request::CallHierarchyIncomingCalls, _, _>({
        move |_, _| {
            let uri = test_uri.clone();
            let site = |start: u32, end: u32| lsp::Range {
                start: lsp::Position {
                    line: 0,
                    character: start,
                },
                end: lsp::Position {
                    line: 0,
                    character: end,
                },
            };
            async move {
                Ok(Some(vec![lsp::CallHierarchyIncomingCall {
                    from: make_lsp_call_hierarchy_item("main", uri, 0),
                    from_ranges: vec![site(22, 28), site(12, 18), site(32, 38)],
                }]))
            }
        }
    });

    cx.dispatch_action(ShowIncomingCalls);
    cx.executor().run_until_parked();

    let modal = workspace
        .update(cx, |workspace, cx| {
            workspace.active_modal::<CallHierarchyView>(cx)
        })
        .expect("modal should be open");
    modal.read_with(cx, |view, cx| {
        let delegate = &view.picker.read(cx).delegate;
        assert_eq!(
            delegate.calls.len(),
            1,
            "call sites should be grouped per caller"
        );
        let call = &delegate.calls[0];
        assert_eq!(call.item.name, "main");
        assert_eq!(call.site_count, 3);
        let target_start = call
            .target
            .range
            .start
            .to_point(&call.target.buffer.read(cx).snapshot());
        assert_eq!(
            target_start,
            language::Point::new(0, 12),
            "target should be the earliest call site"
        );
        let path = compute_call_display(call, cx)
            .path
            .expect("path should be present");
        assert!(
            path.ends_with(":1 (3 calls)"),
            "path should mention the call site count, got {path:?}"
        );
    });
}

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let _state = AppState::test(cx);
        init(cx);
        editor::init(cx);
    });
}

fn rust_lang() -> Arc<Language> {
    Arc::new(Language::new(
        LanguageConfig {
            name: LanguageName::new("Rust"),
            matcher: Arc::new(LanguageMatcher {
                path_suffixes: vec!["rs".to_string()],
                ..LanguageMatcher::default()
            }),
            ..LanguageConfig::default()
        },
        Some(tree_sitter_rust::LANGUAGE.into()),
    ))
}

fn rust_lang_with_highlights() -> Arc<Language> {
    let language = Language::new(
        LanguageConfig {
            name: LanguageName::new("Rust"),
            matcher: Arc::new(LanguageMatcher {
                path_suffixes: vec!["rs".to_string()],
                ..LanguageMatcher::default()
            }),
            ..LanguageConfig::default()
        },
        Some(tree_sitter_rust::LANGUAGE.into()),
    )
    .with_highlights_query(
        r#"
            (function_item name: (identifier) @function)
            (function_signature_item name: (identifier) @function)
            (type_identifier) @type
            (lifetime) @lifetime
            "fn" @keyword
            (mutable_specifier) @keyword
            "#,
    )
    .unwrap();
    language.set_theme(&SyntaxTheme::new_test([
        ("function", Hsla::default()),
        ("keyword", Hsla::default()),
        ("type", Hsla::default()),
        ("lifetime", Hsla::default()),
    ]));
    Arc::new(language)
}

fn make_lsp_call_hierarchy_item(name: &str, uri: lsp::Uri, line: u32) -> lsp::CallHierarchyItem {
    lsp::CallHierarchyItem {
        name: name.to_string(),
        kind: lsp::SymbolKind::FUNCTION,
        tags: None,
        detail: Some(format!("fn {name}()")),
        uri,
        range: lsp::Range {
            start: lsp::Position { line, character: 0 },
            end: lsp::Position {
                line,
                character: 10,
            },
        },
        selection_range: lsp::Range {
            start: lsp::Position { line, character: 3 },
            end: lsp::Position {
                line,
                character: 3 + name.len() as u32,
            },
        },
        data: None,
    }
}

fn source() -> String {
    format!("{}\n", "x".repeat(30)).repeat(20)
}

async fn make_call(
    name: &str,
    abs_path: &std::path::Path,
    line: u32,
    detail: Option<String>,
    project: &Entity<Project>,
    cx: &mut TestAppContext,
) -> Call {
    let buffer = project
        .update(cx, |project, cx| project.open_local_buffer(abs_path, cx))
        .await
        .unwrap();
    let (range, selection_range) = buffer.read_with(cx, |buffer, _| {
        (
            buffer.anchor_after(language::Point::new(line, 0))
                ..buffer.anchor_before(language::Point::new(line, 10)),
            buffer.anchor_after(language::Point::new(line, 3))
                ..buffer.anchor_before(language::Point::new(line, 3 + name.len() as u32)),
        )
    });
    let target = Location {
        buffer: buffer.clone(),
        range: selection_range.clone(),
    };
    Call {
        item: CallHierarchyItem {
            buffer,
            server_id: lsp::LanguageServerId(0),
            name: name.to_string(),
            kind: lsp::SymbolKind::FUNCTION,
            detail,
            range,
            selection_range,
            data: None,
        },
        target,
        site_count: 1,
        label: None,
        display: CallDisplay::default(),
    }
}

fn emit_work_end(project: &Entity<Project>, cx: &mut VisualTestContext) {
    let lsp_store = project.read_with(cx, |project, _| project.lsp_store());
    lsp_store.update(cx, |_, cx| {
        cx.emit(LspStoreEvent::LanguageServerUpdate {
            language_server_id: lsp::LanguageServerId(0),
            name: None,
            message: proto::update_language_server::Variant::WorkEnd(proto::LspWorkEnd {
                token: None,
            }),
        });
    });
}

fn highlighted_display_rows(editor: &Entity<Editor>, cx: &mut VisualTestContext) -> Vec<u32> {
    editor.update_in(cx, |editor, window, cx| {
        editor
            .highlighted_display_rows(window, cx)
            .into_keys()
            .map(|row| row.0)
            .collect()
    })
}

async fn setup_modal_test<'a>(
    source_text: &str,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workspace>,
    lsp::FakeLanguageServer,
    lsp::Uri,
    &'a mut VisualTestContext,
) {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(path!("/test"), json!({"src": {"main.rs": source_text}}))
        .await;

    let project = Project::test(fs, [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));

    let mut fake_servers = project.read_with(cx, |project, _| {
        project.languages().register_fake_lsp(
            "Rust",
            FakeLspAdapter {
                capabilities: lsp::ServerCapabilities {
                    call_hierarchy_provider: Some(lsp::CallHierarchyServerCapability::Simple(true)),
                    ..lsp::ServerCapabilities::default()
                },
                ..FakeLspAdapter::default()
            },
        )
    });

    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace =
        multi_workspace.read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone());

    let worktree_id = workspace.update(cx, |workspace, cx| {
        workspace.project().update(cx, |project, cx| {
            project.worktrees(cx).next().unwrap().read(cx).id()
        })
    });

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path(
                (worktree_id, rel_path("src/main.rs")),
                None,
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();

    let fake_server = fake_servers.next().await.unwrap();
    cx.executor().run_until_parked();
    let test_uri = lsp::Uri::from_file_path(path!("/test/src/main.rs")).unwrap();
    (workspace, fake_server, test_uri, cx)
}
