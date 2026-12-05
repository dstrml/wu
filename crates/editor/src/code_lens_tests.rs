use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use collections::HashSet;
use futures::StreamExt;
use gpui::TestAppContext;
use indoc::indoc;
use settings::CodeLens;
use util::path;

use multi_buffer::{MultiBufferRow, ToPoint as _};
use text::Point;

use super::{CODE_LENS_SEPARATOR, displayed_title};
use crate::{
    Editor, LSP_REQUEST_DEBOUNCE_TIMEOUT,
    editor_tests::{init_test, update_test_editor_settings},
    test::editor_lsp_test_context::EditorLspTestContext,
};

#[gpui::test]
async fn test_code_lens_blocks(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                    command: Some(lsp::Command {
                        title: "2 references".to_owned(),
                        command: "lens_cmd".to_owned(),
                        arguments: None,
                    }),
                    data: None,
                },
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(1, 0), lsp::Position::new(1, 19)),
                    command: Some(lsp::Command {
                        title: "0 references".to_owned(),
                        command: "lens_cmd".to_owned(),
                        arguments: None,
                    }),
                    data: None,
                },
            ]))
        });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received a code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, cx| {
        assert_eq!(
            editor.code_lens_enabled(),
            true,
            "code lens should be enabled"
        );
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 2 references
                    Line 1: function hello() {}

                    Lenses: 0 references
                    Line 2: function world() {}
                "#},
            "both lenses should render their server-provided titles"
        );
    });
}

#[gpui::test]
async fn test_code_lens_refresh_requeries_open_document(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let lens_title = Arc::new(Mutex::new("Initial lens".to_string()));
    let mut code_lens_request = cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>({
        let lens_title = lens_title.clone();
        move |_, _, _| {
            let lens_title = lens_title.clone();
            async move {
                let title = lens_title.lock().unwrap().clone();
                Ok(Some(vec![lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                    command: Some(lsp::Command {
                        title,
                        command: "lens_cmd".to_owned(),
                        arguments: None,
                    }),
                    data: None,
                }]))
            }
        }
    });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");
    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();
    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: Initial lens
                    Line 1: function hello() {}
                "#},
            "initial fetch should render the server title"
        );
    });

    *lens_title.lock().unwrap() = "Refreshed lens".to_string();
    cx.lsp
        .request::<lsp::request::CodeLensRefresh>((), lsp::DEFAULT_LSP_REQUEST_TIMEOUT)
        .await
        .into_response()
        .expect("code lens refresh request failed");
    cx.executor()
        .advance_clock(LSP_REQUEST_DEBOUNCE_TIMEOUT * 2);
    cx.run_until_parked();
    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: Refreshed lens
                    Line 1: function hello() {}
                "#},
            "refresh should update the displayed lens to the new server title"
        );
    });
}

#[gpui::test]
async fn test_code_lens_dynamic_registration_requeries_open_document(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    // The server advertises no code lens capability up front; it registers
    // `textDocument/codeLens` dynamically only after the document is open.
    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let _code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: Some(lsp::Command {
                    title: "Dynamic lens".to_owned(),
                    command: "lens_cmd".to_owned(),
                    arguments: None,
                }),
                data: None,
            }]))
        });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");
    // Drain any debounced refresh scheduled before the capability exists, so
    // the post-registration re-query can only come from the dynamic
    // registration handling itself.
    cx.executor()
        .advance_clock(LSP_REQUEST_DEBOUNCE_TIMEOUT * 2);
    cx.run_until_parked();
    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            "\n",
            "no lenses should render before the capability is registered"
        );
    });

    cx.lsp
        .request::<lsp::request::RegisterCapability>(
            lsp::RegistrationParams {
                registrations: vec![lsp::Registration {
                    id: "code-lens".to_string(),
                    method: "textDocument/codeLens".to_string(),
                    register_options: Some(
                        serde_json::to_value(lsp::CodeLensOptions {
                            resolve_provider: None,
                        })
                        .unwrap(),
                    ),
                }],
            },
            lsp::DEFAULT_LSP_REQUEST_TIMEOUT,
        )
        .await
        .into_response()
        .expect("register capability request failed");
    cx.executor()
        .advance_clock(LSP_REQUEST_DEBOUNCE_TIMEOUT * 2);
    cx.run_until_parked();
    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: Dynamic lens
                    Line 1: function hello() {}
                "#},
            "dynamic textDocument/codeLens registration should re-query and display lenses for the open document"
        );
    });
}

#[gpui::test]
async fn test_code_lens_blocks_kept_across_refresh(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: Some(lsp::Command {
                    title: "1 reference".to_owned(),
                    command: "lens_cmd".to_owned(),
                    arguments: None,
                }),
                data: None,
            }]))
        });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    let initial_block_ids = cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 1 reference
                    Line 1: function hello() {}
                "#},
            "initial fetch should render the server title"
        );
        editor
            .code_lens
            .as_ref()
            .map(|s| {
                s.blocks
                    .values()
                    .flatten()
                    .map(|b| b.block_id)
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default()
    });

    cx.update_editor(|editor, window, cx| {
        editor.move_to_end(&crate::actions::MoveToEnd, window, cx);
        editor.handle_input("\n// trailing comment", window, cx);
    });
    cx.executor()
        .advance_clock(LSP_REQUEST_DEBOUNCE_TIMEOUT + Duration::from_millis(50));
    assert!(
        code_lens_request.next().await.is_some(),
        "should have received another code lens request after edit"
    );
    cx.run_until_parked();

    let refreshed_block_ids = cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 1 reference
                    Line 1: function hello() {}
                "#},
            "refreshed block should keep rendering the same title"
        );
        editor
            .code_lens
            .as_ref()
            .map(|s| {
                s.blocks
                    .values()
                    .flatten()
                    .map(|b| b.block_id)
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default()
    });
    assert_eq!(
        refreshed_block_ids, initial_block_ids,
        "Code lens blocks should be preserved across refreshes when their content is unchanged"
    );
}

#[gpui::test]
async fn test_code_lens_blocks_kept_when_only_resolve_fills_titles(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    // The LSP returns shallow code lenses on every fetch; only `resolve`
    // populates the command/title. This is the realistic flow with
    // servers like rust-analyzer and exercises the path where each
    // post-edit refresh comes back unresolved before the resolve catches
    // up.
    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: None,
                data: Some(serde_json::json!({"id": "lens_1"})),
            }]))
        });

    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>(|lens, _| async move {
            Ok(lsp::CodeLens {
                command: Some(lsp::Command {
                    title: "1 reference".to_owned(),
                    command: "resolved_cmd".to_owned(),
                    arguments: None,
                }),
                ..lens
            })
        });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    let initial = cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 1 reference
                    Line 1: function hello() {}
                "#},
            "resolve should fill the placeholder with the server title"
        );
        editor
            .code_lens
            .as_ref()
            .map(|s| {
                s.blocks
                    .values()
                    .flatten()
                    .map(|b| b.block_id)
                    .collect::<HashSet<_>>()
            })
            .unwrap_or_default()
    });

    for keystroke in [" ", "x", "y"] {
        cx.update_editor(|editor, window, cx| {
            editor.move_to_end(&crate::actions::MoveToEnd, window, cx);
            editor.handle_input(keystroke, window, cx);
        });
        cx.executor()
            .advance_clock(LSP_REQUEST_DEBOUNCE_TIMEOUT + Duration::from_millis(50));
        assert!(
            code_lens_request.next().await.is_some(),
            "should have received another (shallow) code lens request after edit"
        );
        cx.run_until_parked();

        let after = cx.editor(|editor, _, cx| {
            assert_eq!(
                code_lens_assertion_text(editor, cx),
                indoc! {r#"
                        Lenses: 1 reference
                        Line 1: function hello() {}
                    "#},
                "refresh+resolve cycle should keep rendering the same title"
            );
            editor
                .code_lens
                .as_ref()
                .map(|s| {
                    s.blocks
                        .values()
                        .flatten()
                        .map(|b| b.block_id)
                        .collect::<HashSet<_>>()
                })
                .unwrap_or_default()
        });
        assert_eq!(
            after, initial,
            "Block IDs must survive the unresolved-fetch → resolve cycle without churn"
        );
    }
}

#[gpui::test]
async fn test_code_lens_placeholder_block_before_resolve(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            let mut lenses = Vec::new();
            lenses.push(lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: None,
                data: Some(serde_json::json!({"id": "lens_1"})),
            });
            Ok(Some(lenses))
        });

    let (resolve_tx, resolve_rx) = futures::channel::oneshot::channel::<()>();
    let resolve_rx = std::sync::Mutex::new(Some(resolve_rx));
    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>(move |lens, _| {
            let rx = resolve_rx.lock().unwrap().take();
            async move {
                if let Some(rx) = rx {
                    rx.await.ok();
                }
                Ok(lsp::CodeLens {
                    command: Some(lsp::Command {
                        title: "1 reference".to_owned(),
                        command: "resolved_cmd".to_owned(),
                        arguments: None,
                    }),
                    ..lens
                })
            }
        });

    cx.set_state("ˇfunction hello() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: <placeholder>
                    Line 1: function hello() {}
                "#},
            "placeholder spacer should be reserved with no rendered text before resolve"
        );
    });

    resolve_tx.send(()).ok();
    cx.run_until_parked();

    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 1 reference
                    Line 1: function hello() {}
                "#},
            "after resolve the placeholder should display the server title"
        );
    });
}

#[gpui::test]
async fn test_code_lens_placeholder_kept_when_resolve_yields_empty_title(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            let mut lenses = Vec::new();
            lenses.push(lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: None,
                data: Some(serde_json::json!({"id": "lens_1"})),
            });
            Ok(Some(lenses))
        });

    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>(|lens, _| async move {
            Ok(lsp::CodeLens {
                command: Some(lsp::Command {
                    title: String::new(),
                    command: "noop".to_owned(),
                    arguments: None,
                }),
                ..lens
            })
        });

    cx.set_state("ˇfunction hello() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 0 references
                    Line 1: function hello() {}
                "#},
            "lens resolved to an empty title should fall back to the synthetic label"
        );
    });
}

#[gpui::test]
async fn test_code_lens_same_range_lenses_resolve_independently(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    // Two shallow lenses on the same range, distinguished only by `data`
    // — exactly the shape vtsls/TypeScript-LS uses for the
    // "references" + "implementations" pair on the same line.
    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                    command: None,
                    data: Some(serde_json::json!({"kind": "references"})),
                },
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                    command: None,
                    data: Some(serde_json::json!({"kind": "implementations"})),
                },
            ]))
        });

    let resolve_calls = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>({
            let resolve_calls = resolve_calls.clone();
            move |lens, _| {
                let resolve_calls = resolve_calls.clone();
                async move {
                    let kind = lens
                        .data
                        .as_ref()
                        .and_then(|d| d.get("kind"))
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    resolve_calls.lock().unwrap().push(kind.clone());
                    let title = match kind.as_str() {
                        Some("references") => "2 references",
                        Some("implementations") => "1 implementation",
                        _ => "",
                    };
                    Ok(lsp::CodeLens {
                        command: Some(lsp::Command {
                            title: title.to_owned(),
                            command: "noop".to_owned(),
                            arguments: None,
                        }),
                        ..lens
                    })
                }
            }
        });

    cx.set_state("ˇfunction hello() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    let calls = resolve_calls.lock().unwrap().clone();
    assert_eq!(
        calls.len(),
        2,
        "both same-range lenses should be resolved independently, got {calls:?}"
    );
    let kinds: Vec<&str> = calls.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(kinds.contains(&"references"), true);
    assert_eq!(kinds.contains(&"implementations"), true);

    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 2 references | 1 implementation
                    Line 1: function hello() {}
                "#},
            "both same-range lenses should render their resolved titles"
        );
    });
}

#[gpui::test]
async fn test_code_lens_placeholder_kept_when_resolve_yields_no_command(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: None,
                data: Some(serde_json::json!({"id": "lens_1"})),
            }]))
        });

    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>(|lens, _| async move {
            Ok(lsp::CodeLens {
                command: None,
                ..lens
            })
        });

    cx.set_state("ˇfunction hello() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received the initial code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, cx| {
        assert_eq!(
            code_lens_assertion_text(editor, cx),
            indoc! {r#"
                    Lenses: 0 references
                    Line 1: function hello() {}
                "#},
            "lens resolved without a command should fall back to the synthetic label"
        );
    });
}

#[gpui::test]
async fn test_code_lens_disabled_by_default(cx: &mut TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.lsp
        .set_request_handler::<lsp::request::CodeLensRequest, _, _>(|_, _| async move {
            panic!("Should not request code lenses when disabled");
        });

    cx.set_state("ˇfunction hello() {}");
    cx.run_until_parked();

    cx.editor(|editor, _, _cx| {
        assert_eq!(
            editor.code_lens_enabled(),
            false,
            "code lens should not be enabled when setting is off"
        );
    });
}

#[gpui::test]
async fn test_code_lens_toggling(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["lens_cmd".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![lsp::CodeLens {
                range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                command: Some(lsp::Command {
                    title: "1 reference".to_owned(),
                    command: "lens_cmd".to_owned(),
                    arguments: None,
                }),
                data: None,
            }]))
        });

    cx.set_state("ˇfunction hello() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received a code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, _cx| {
        assert_eq!(
            editor.code_lens_enabled(),
            true,
            "code lens should be enabled"
        );
        let total_blocks: usize = editor
            .code_lens
            .as_ref()
            .map(|s| s.blocks.values().map(|v| v.len()).sum())
            .unwrap_or(0);
        assert_eq!(total_blocks, 1, "Should have one code lens block");
    });

    cx.update_editor(|editor, _window, cx| {
        editor.clear_code_lenses(cx);
    });

    cx.editor(|editor, _, _cx| {
        assert_eq!(
            editor.code_lens_enabled(),
            false,
            "code lens should be disabled after clearing"
        );
    });
}

#[gpui::test]
async fn test_code_lens_resolve(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let mut cx = EditorLspTestContext::new_typescript(
        lsp::ServerCapabilities {
            code_lens_provider: Some(lsp::CodeLensOptions {
                resolve_provider: Some(true),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    let mut code_lens_request =
        cx.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _, _| async {
            Ok(Some(vec![
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(0, 0), lsp::Position::new(0, 19)),
                    command: None,
                    data: Some(serde_json::json!({"id": "lens_1"})),
                },
                lsp::CodeLens {
                    range: lsp::Range::new(lsp::Position::new(1, 0), lsp::Position::new(1, 19)),
                    command: None,
                    data: Some(serde_json::json!({"id": "lens_2"})),
                },
            ]))
        });

    cx.lsp
        .set_request_handler::<lsp::request::CodeLensResolve, _, _>(|lens, _| async move {
            let id = lens
                .data
                .as_ref()
                .and_then(|d| d.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let title = match id {
                "lens_1" => "3 references",
                "lens_2" => "1 implementation",
                _ => "unknown",
            };
            Ok(lsp::CodeLens {
                command: Some(lsp::Command {
                    title: title.to_owned(),
                    command: format!("resolved_{id}"),
                    arguments: None,
                }),
                ..lens
            })
        });

    cx.set_state("ˇfunction hello() {}\nfunction world() {}");

    assert!(
        code_lens_request.next().await.is_some(),
        "should have received a code lens request"
    );
    cx.run_until_parked();

    cx.editor(|editor, _, _cx| {
        let total_blocks: usize = editor
            .code_lens
            .as_ref()
            .map(|s| s.blocks.values().map(|v| v.len()).sum())
            .unwrap_or(0);
        assert_eq!(
            total_blocks, 2,
            "Unresolved lenses should have been resolved and displayed"
        );
    });
}

#[gpui::test]
async fn test_code_lens_resolve_only_visible(cx: &mut TestAppContext) {
    init_test(cx, |_| {});
    update_test_editor_settings(cx, &|settings| {
        settings.code_lens = Some(CodeLens::On);
    });

    let line_count: u32 = 100;
    let lens_every: u32 = 10;
    let lines = (0..line_count)
        .map(|i| format!("function func_{i}() {{}}"))
        .collect::<Vec<_>>()
        .join("\n");

    let lens_lines = (0..line_count)
        .filter(|i| i % lens_every == 0)
        .collect::<Vec<_>>();

    let resolved_lines = Arc::new(Mutex::new(Vec::<u32>::new()));

    let fs = project::FakeFs::new(cx.executor());
    fs.insert_tree(path!("/dir"), serde_json::json!({ "main.ts": lines }))
        .await;

    let project = project::Project::test(fs, [path!("/dir").as_ref()], cx).await;
    let (multi_workspace, cx) = cx.add_window_view(|window, cx| {
        workspace::MultiWorkspace::test_new(project.clone(), window, cx)
    });
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());

    let language_registry = project.read_with(cx, |project, _| project.languages().clone());
    language_registry.add(Arc::new(language::Language::new(
        language::LanguageConfig {
            name: "TypeScript".into(),
            matcher: (language::LanguageMatcher {
                path_suffixes: vec!["ts".to_string()],
                ..language::LanguageMatcher::default()
            })
            .into(),
            ..language::LanguageConfig::default()
        },
        Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
    )));

    let mut fake_servers = language_registry.register_fake_lsp(
        "TypeScript",
        language::FakeLspAdapter {
            capabilities: lsp::ServerCapabilities {
                code_lens_provider: Some(lsp::CodeLensOptions {
                    resolve_provider: Some(true),
                }),
                ..lsp::ServerCapabilities::default()
            },
            ..language::FakeLspAdapter::default()
        },
    );

    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                std::path::PathBuf::from(path!("/dir/main.ts")),
                workspace::OpenOptions::default(),
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let fake_server = fake_servers.next().await.unwrap();

    let lens_lines_for_handler = lens_lines.clone();
    fake_server.set_request_handler::<lsp::request::CodeLensRequest, _, _>(move |_, _| {
        let lens_lines = lens_lines_for_handler.clone();
        async move {
            Ok(Some(
                lens_lines
                    .iter()
                    .map(|&line| lsp::CodeLens {
                        range: lsp::Range::new(
                            lsp::Position::new(line, 0),
                            lsp::Position::new(line, 10),
                        ),
                        command: None,
                        data: Some(serde_json::json!({ "line": line })),
                    })
                    .collect(),
            ))
        }
    });

    {
        let resolved_lines = resolved_lines.clone();
        fake_server.set_request_handler::<lsp::request::CodeLensResolve, _, _>(move |lens, _| {
            let resolved_lines = resolved_lines.clone();
            async move {
                let line = lens
                    .data
                    .as_ref()
                    .and_then(|d| d.get("line"))
                    .and_then(|v| v.as_u64())
                    .unwrap() as u32;
                resolved_lines.lock().unwrap().push(line);
                Ok(lsp::CodeLens {
                    command: Some(lsp::Command {
                        title: format!("{line} references"),
                        command: format!("show_refs_{line}"),
                        arguments: None,
                    }),
                    ..lens
                })
            }
        });
    }

    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();

    let initial_resolved = resolved_lines
        .lock()
        .unwrap()
        .drain(..)
        .collect::<HashSet<_>>();
    assert_eq!(
        initial_resolved,
        HashSet::from_iter([0, 10, 20, 30, 40]),
        "Only lenses visible at the top should be resolved"
    );

    editor.update_in(cx, |editor, window, cx| {
        editor.move_to_end(&crate::actions::MoveToEnd, window, cx);
    });
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.run_until_parked();

    let after_scroll_resolved = resolved_lines
        .lock()
        .unwrap()
        .drain(..)
        .collect::<HashSet<_>>();
    // Row 60 is the topmost row still partly on screen after scrolling to the end.
    assert_eq!(
        after_scroll_resolved,
        HashSet::from_iter([60, 70, 80, 90]),
        "Only newly visible lenses at the bottom should be resolved, not middle ones"
    );
}

fn code_lens_assertion_text(editor: &Editor, cx: &ui::App) -> String {
    let snapshot = editor.buffer().read(cx).snapshot(cx);
    let mut blocks = editor
        .code_lens
        .as_ref()
        .map(|state| state.blocks.values().flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    blocks.sort_by_key(|block| block.anchor.to_point(&snapshot).row);

    let lens_label = "Lenses";
    let line_label = "Line";
    let mut text = blocks
        .into_iter()
        .map(|block| {
            let row = block.anchor.to_point(&snapshot).row;
            let line_len = snapshot.line_len(MultiBufferRow(row));
            let line_text = snapshot
                .text_for_range(Point::new(row, 0)..Point::new(row, line_len))
                .collect::<String>();
            let lens_text = block
                .line
                .items
                .iter()
                .map(|item| {
                    displayed_title(item)
                        .map(|title| title.to_string())
                        .unwrap_or_else(|| "<placeholder>".to_string())
                })
                .collect::<Vec<_>>()
                .join(CODE_LENS_SEPARATOR);
            let line_number = row + 1;
            let line_label = format!("{line_label} {line_number}");
            let label_width = line_label.len().max(lens_label.len());
            format!(
                "{lens_label:<label_width$}: {lens_text}\n\
                     {line_label:<label_width$}: {line_text}"
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    text.push('\n');
    text
}
