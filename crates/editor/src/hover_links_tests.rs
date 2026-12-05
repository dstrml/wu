use super::*;
use crate::{
    DisplayPoint,
    display_map::ToDisplayPoint,
    editor_tests::init_test,
    inlays::inlay_hints::tests::{cached_hint_labels, visible_hint_labels},
    test::editor_lsp_test_context::EditorLspTestContext,
};
use futures::StreamExt;
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MousePressureEvent, MouseUpEvent, PlatformInput,
    PressureStage,
};
use indoc::indoc;
use language::Point;
use lsp::request::{GotoDefinition, GotoTypeDefinition, References};
use multi_buffer::{MultiBufferOffset, PathKey};
use settings::InlayHintSettingsContent;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use util::{assert_set_eq, path};
use workspace::item::Item;

#[test]
fn test_document_link_target_to_hover_link_file_uri_with_fragment() {
    let server_id = LanguageServerId(0);
    let target = "file:///Users/me/work/local_test/document-links-test.json#9,16";
    match document_link_target_to_hover_link(target, server_id) {
        HoverLink::LspLocation(location, returned_id) => {
            assert_eq!(returned_id, server_id);
            assert_eq!(
                location.uri.as_str(),
                "file:///Users/me/work/local_test/document-links-test.json#9,16",
            );
            assert_eq!(
                location.range,
                lsp::Range {
                    start: lsp::Position {
                        line: 8,
                        character: 15,
                    },
                    end: lsp::Position {
                        line: 8,
                        character: 15,
                    },
                }
            );
        }
        other => panic!("expected LspLocation variant, got {other:?}"),
    }
}

#[test]
fn test_document_link_target_to_hover_link_http_url() {
    let server_id = LanguageServerId(0);
    let target = "https://opensource.org/licenses/MIT";
    match document_link_target_to_hover_link(target, server_id) {
        HoverLink::Url(url) => assert_eq!(url, target),
        other => panic!("expected Url variant, got {other:?}"),
    }
}

#[gpui::test]
async fn test_hover_type_links(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            type_definition_provider: Some(lsp::TypeDefinitionProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            struct A;
            let vˇariable = A;
        "});
    let screen_coord = cx.editor(|editor, _, cx| editor.pixel_position_of_cursor(cx));

    // Basic hold cmd+shift, expect highlight in region if response contains type definition
    let symbol_range = cx.lsp_range(indoc! {"
            struct A;
            let «variable» = A;
        "});
    let target_range = cx.lsp_range(indoc! {"
            struct «A»;
            let variable = A;
        "});

    cx.run_until_parked();

    let mut requests =
        cx.set_request_handler::<GotoTypeDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoTypeDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(symbol_range),
                    target_uri: url.clone(),
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    let modifiers = if cfg!(target_os = "macos") {
        Modifiers::command_shift()
    } else {
        Modifiers::control_shift()
    };

    cx.simulate_mouse_move(screen_coord.unwrap(), None, modifiers);

    requests.next().await;
    cx.run_until_parked();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            struct A;
            let «variable» = A;
        "},
    );

    cx.simulate_modifiers_change(Modifiers::secondary_key());
    cx.run_until_parked();
    // Assert no link highlights
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            struct A;
            let variable = A;
        "},
    );

    cx.simulate_click(screen_coord.unwrap(), modifiers);

    cx.assert_editor_state(indoc! {"
            struct «Aˇ»;
            let variable = A;
        "});
}

#[gpui::test]
async fn test_hover_link_after_multibuffer_path_changes(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(Default::default(), cx).await;
    cx.set_state("https://zed.dev/ˇreleases");
    let old_snapshot = cx.update_editor(|editor, window, cx| editor.snapshot(window, cx));
    let link_start = MultiBufferOffset(17).to_display_point(&old_snapshot.display_snapshot);
    let link_end = MultiBufferOffset(22).to_display_point(&old_snapshot.display_snapshot);
    let point_for_position = |point| PointForPosition {
        previous_valid: point,
        next_valid: point,
        nearest_valid: point,
        exact_unclipped: point,
        column_overshoot_after_line_end: 0,
    };

    let buffer = cx.editor(|editor, _, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("test editor should contain a singleton buffer")
    });
    cx.update_multibuffer(|multibuffer, cx| {
        let max_point = buffer.read(cx).max_point();
        multibuffer.set_excerpts_for_path(
            PathKey::sorted(1),
            buffer,
            [Point::zero()..max_point],
            0,
            cx,
        );
    });
    cx.run_until_parked();

    let modifiers = if cfg!(target_os = "macos") {
        Modifiers::command_shift()
    } else {
        Modifiers::control_shift()
    };
    cx.update_editor(|editor, window, cx| {
        editor.update_hovered_link(
            point_for_position(link_start),
            None,
            &old_snapshot,
            modifiers,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    cx.update_editor(|editor, window, cx| {
        editor.update_hovered_link(
            point_for_position(link_end),
            None,
            &old_snapshot,
            modifiers,
            window,
            cx,
        );
    });
}

#[gpui::test]
async fn test_cmd_click_on_file_link_to_current_file_falls_back_to_references(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            references_provider: Some(lsp::OneOf::Left(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"struct fileˇ;"});

    let target_range = cx.lsp_range(indoc! {"struct «file»;"});

    let _definitions =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Scalar(lsp::Location {
                uri: url,
                range: target_range,
            })))
        });

    let references_count = Arc::new(AtomicUsize::new(0));

    let _references = cx.set_request_handler::<References, _, _>({
        let request_count = references_count.clone();

        move |_, _, _| {
            request_count.fetch_add(1, Ordering::SeqCst);

            async move { Ok(Some(vec![])) }
        }
    });

    cx.run_until_parked();
    let screen_coord = cx.pixel_position(indoc! {"struct fiˇle;"});
    cx.run_until_parked();
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.run_until_parked();
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    cx.run_until_parked();
    assert_eq!(
        references_count.load(Ordering::SeqCst),
        1,
        "cmd-click on a symbol named after its file should fall back to find-all-references"
    );
}

#[gpui::test]
async fn test_cmd_click_on_file_link_to_another_file_still_navigates(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            definition_provider: Some(lsp::OneOf::Left(true)),
            references_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;
    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(path!("/root/dir/file2.rs"), "".as_bytes().to_vec())
        .await;

    cx.set_state(indoc! {
        "// see file2ˇ.rs"
    });

    let _definitions =
        cx.set_request_handler::<GotoDefinition, _, _>(move |_url, _, _| async move { Ok(None) });

    let references_count = Arc::new(AtomicUsize::new(0));

    let _references = cx.set_request_handler::<References, _, _>({
        let request_count = references_count.clone();

        move |_, _, _| {
            request_count.fetch_add(1, Ordering::SeqCst);
            async move { Ok(Some(vec![])) }
        }
    });

    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"// see fileˇ2.rs"});
    cx.run_until_parked();
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.run_until_parked();
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    cx.run_until_parked();
    cx.update_workspace(|workspace, _, cx| {
        let path = workspace
            .active_item(cx)
            .and_then(|item| item.project_path(cx))
            .expect("cmd-click should have opened a file");
        assert_eq!(
            path.path.as_unix_str(),
            "dir/file2.rs",
            "cmd-click on a file path should open that file"
        );
    });

    assert_eq!(
        references_count.load(Ordering::SeqCst),
        0,
        "a file link to a different file should navigate, not fall back to references"
    );
}

#[gpui::test]
async fn test_go_to_definition_link_dedup(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { do_work(); }
            fn do_work() { test(); }
        "});

    let request_count = Arc::new(AtomicUsize::new(0));
    let _requests = cx.set_request_handler::<GotoDefinition, _, _>({
        let request_count = request_count.clone();
        move |url, _, _| {
            request_count.fetch_add(1, Ordering::SeqCst);
            async move {
                // Return a bare `Location`, not an `originSelectionRange`
                // so we can confirm that jiggling the mouse within the same
                // symbol range does not trigger a second request, even
                // though `originSelectionRange` was not returned.
                Ok(Some(lsp::GotoDefinitionResponse::Scalar(lsp::Location {
                    uri: url,
                    range: lsp::Range::default(),
                })))
            }
        }
    });

    let symbol_start = cx.pixel_position(indoc! {"
            fn test() { ˇdo_work(); }
            fn do_work() { test(); }
        "});
    let symbol_end = cx.pixel_position(indoc! {"
            fn test() { do_worˇk(); }
            fn do_work() { test(); }
        "});
    let other_symbol = cx.pixel_position(indoc! {"
            fn test() { do_work(); }
            fn do_work() { teˇst(); }
        "});

    cx.simulate_mouse_move(symbol_start, None, Modifiers::secondary_key());
    cx.run_until_parked();

    cx.simulate_mouse_move(symbol_end, None, Modifiers::secondary_key());
    cx.run_until_parked();

    cx.simulate_mouse_move(other_symbol, None, Modifiers::secondary_key());
    cx.run_until_parked();

    assert_eq!(
        request_count.load(Ordering::SeqCst),
        2,
        "expected one request per symbol, reused within a symbol"
    );
}

#[gpui::test]
async fn test_go_to_definition_link_dedup_no_link(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { do_work(); }
            fn do_work() { test(); }
        "});

    let request_count = Arc::new(AtomicUsize::new(0));
    let _requests = cx.set_request_handler::<GotoDefinition, _, _>({
        let request_count = request_count.clone();

        move |_, _, _| {
            request_count.fetch_add(1, Ordering::SeqCst);

            // Simulate response from the language server, reporting
            // that no link was found.
            async move { Ok(None) }
        }
    });

    let first_point = cx.pixel_position(indoc! {"
            fn test() { do_wˇork(); }
            fn do_work() { test(); }
        "});
    let second_point = cx.pixel_position(indoc! {"
            fn test() { do_woˇrk(); }
            fn do_work() { test(); }
        "});

    cx.simulate_mouse_move(first_point, None, Modifiers::secondary_key());
    cx.run_until_parked();

    cx.simulate_mouse_move(second_point, None, Modifiers::secondary_key());
    cx.run_until_parked();

    // Jiggle within the same character should not produce a new request,
    // even though the previous response was empty and produced no link to
    // highlight.
    cx.simulate_mouse_move(second_point, None, Modifiers::secondary_key());
    cx.run_until_parked();

    assert_eq!(
        request_count.load(Ordering::SeqCst),
        2,
        "expected one definition request per distinct position"
    );
}

#[gpui::test]
async fn test_hover_links(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
                fn ˇtest() { do_work(); }
                fn do_work() { test(); }
            "});

    // Basic hold cmd, expect highlight in region if response contains definition
    let hover_point = cx.pixel_position(indoc! {"
                fn test() { do_wˇork(); }
                fn do_work() { test(); }
            "});
    let symbol_range = cx.lsp_range(indoc! {"
                fn test() { «do_work»(); }
                fn do_work() { test(); }
            "});
    let target_range = cx.lsp_range(indoc! {"
                fn test() { do_work(); }
                fn «do_work»() { test(); }
            "});

    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(symbol_range),
                    target_uri: url.clone(),
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    requests.next().await;
    cx.background_executor.run_until_parked();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { «do_work»(); }
                fn do_work() { test(); }
            "},
    );

    // Unpress cmd causes highlight to go away
    cx.simulate_modifiers_change(Modifiers::none());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );

    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(symbol_range),
                    target_uri: url.clone(),
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    requests.next().await;
    cx.background_executor.run_until_parked();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { «do_work»(); }
                fn do_work() { test(); }
            "},
    );

    // Moving mouse to location with no response dismisses highlight
    let hover_point = cx.pixel_position(indoc! {"
                fˇn test() { do_work(); }
                fn do_work() { test(); }
            "});
    let mut requests = cx
        .lsp
        .set_request_handler::<GotoDefinition, _, _>(move |_, _| async move {
            // No definitions returned
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![])))
        });
    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());

    requests.next().await;
    cx.background_executor.run_until_parked();

    // Assert no link highlights
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );

    // // Move mouse without cmd and then pressing cmd triggers highlight
    let hover_point = cx.pixel_position(indoc! {"
                fn test() { do_work(); }
                fn do_work() { teˇst(); }
            "});
    cx.simulate_mouse_move(hover_point, None, Modifiers::none());

    // Assert no link highlights
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );

    let symbol_range = cx.lsp_range(indoc! {"
                fn test() { do_work(); }
                fn do_work() { «test»(); }
            "});
    let target_range = cx.lsp_range(indoc! {"
                fn «test»() { do_work(); }
                fn do_work() { test(); }
            "});

    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(symbol_range),
                    target_uri: url,
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    cx.simulate_modifiers_change(Modifiers::secondary_key());

    requests.next().await;
    cx.background_executor.run_until_parked();

    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { «test»(); }
            "},
    );

    cx.deactivate_window();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );

    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { «test»(); }
            "},
    );

    // Moving again within the same symbol range doesn't re-request
    let hover_point = cx.pixel_position(indoc! {"
                fn test() { do_work(); }
                fn do_work() { tesˇt(); }
            "});
    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { «test»(); }
            "},
    );

    // Cmd click with existing definition doesn't re-request and dismisses highlight
    cx.simulate_click(hover_point, Modifiers::secondary_key());
    cx.lsp
        .set_request_handler::<GotoDefinition, _, _>(move |_, _| async move {
            // Empty definition response to make sure we aren't hitting the lsp and using
            // the cached location instead
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![])))
        });
    cx.background_executor.run_until_parked();
    cx.assert_editor_state(indoc! {"
                fn «testˇ»() { do_work(); }
                fn do_work() { test(); }
            "});

    // Assert no link highlights after jump
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );

    // Cmd click without existing definition requests and jumps
    let hover_point = cx.pixel_position(indoc! {"
                fn test() { do_wˇork(); }
                fn do_work() { test(); }
            "});
    let target_range = cx.lsp_range(indoc! {"
                fn test() { do_work(); }
                fn «do_work»() { test(); }
            "});

    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: None,
                    target_uri: url,
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });
    cx.simulate_click(hover_point, Modifiers::secondary_key());
    requests.next().await;
    cx.background_executor.run_until_parked();
    cx.assert_editor_state(indoc! {"
                fn test() { do_work(); }
                fn «do_workˇ»() { test(); }
            "});

    // 1. We have a pending selection, mouse point is over a symbol that we have a response for, hitting cmd and nothing happens
    // 2. Selection is completed, hovering
    let hover_point = cx.pixel_position(indoc! {"
                fn test() { do_wˇork(); }
                fn do_work() { test(); }
            "});
    let target_range = cx.lsp_range(indoc! {"
                fn test() { do_work(); }
                fn «do_work»() { test(); }
            "});
    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: None,
                    target_uri: url,
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    // create a pending selection
    let selection_range = cx.ranges(indoc! {"
                fn «test() { do_w»ork(); }
                fn do_work() { test(); }
            "})[0]
        .clone();
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let anchor_range = snapshot.anchor_before(MultiBufferOffset(selection_range.start))
            ..snapshot.anchor_after(MultiBufferOffset(selection_range.end));
        editor.change_selections(Default::default(), window, cx, |s| {
            s.set_pending_anchor_range(anchor_range, crate::SelectMode::Character)
        });
    });
    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    assert!(requests.try_recv().is_err());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
                fn test() { do_work(); }
                fn do_work() { test(); }
            "},
    );
    cx.background_executor.run_until_parked();
}

#[gpui::test]
async fn test_inlay_hover_links(cx: &mut gpui::TestAppContext) {
    init_test(cx, |settings| {
        settings.defaults.inlay_hints = Some(InlayHintSettingsContent {
            enabled: Some(true),
            show_value_hints: Some(false),
            edit_debounce_ms: Some(0),
            scroll_debounce_ms: Some(0),
            show_type_hints: Some(true),
            show_parameter_hints: Some(true),
            show_other_hints: Some(true),
            show_background: Some(false),
            toggle_on_modifiers_press: None,
        })
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            definition_provider: Some(lsp::OneOf::Left(true)),
            inlay_hint_provider: Some(lsp::OneOf::Left(true)),
            execute_command_provider: Some(lsp::ExecuteCommandOptions {
                commands: vec!["upgrade".to_string()],
                ..lsp::ExecuteCommandOptions::default()
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;
    cx.set_state(indoc! {"
                struct TestStruct;

                fn main() {
                    let variableˇ = TestStruct;
                }
            "});
    let hint_start_offset = cx.ranges(indoc! {"
                struct TestStruct;

                fn main() {
                    let variableˇ = TestStruct;
                }
            "})[0]
        .start;
    let hint_position = cx.to_lsp(MultiBufferOffset(hint_start_offset));
    let target_range = cx.lsp_range(indoc! {"
                struct «TestStruct»;

                fn main() {
                    let variable = TestStruct;
                }
            "});

    let expected_uri = cx.buffer_lsp_url.clone();
    let hint_label = ": TestStruct";
    cx.lsp
        .set_request_handler::<lsp::request::InlayHintRequest, _, _>(move |params, _| {
            let expected_uri = expected_uri.clone();
            async move {
                assert_eq!(params.text_document.uri, expected_uri);
                Ok(Some(vec![lsp::InlayHint {
                    position: hint_position,
                    label: lsp::InlayHintLabel::LabelParts(vec![lsp::InlayHintLabelPart {
                        value: hint_label.to_string(),
                        location: Some(lsp::Location {
                            uri: params.text_document.uri,
                            range: target_range,
                        }),
                        command: Some(lsp::Command {
                            title: "Upgrade".to_string(),
                            command: "upgrade".to_string(),
                            arguments: Some(vec![serde_json::json!("3.5.16")]),
                        }),
                        ..lsp::InlayHintLabelPart::default()
                    }]),
                    kind: Some(lsp::InlayHintKind::TYPE),
                    text_edits: None,
                    tooltip: None,
                    padding_left: Some(false),
                    padding_right: Some(false),
                    data: None,
                }]))
            }
        })
        .next()
        .await;
    cx.background_executor.run_until_parked();
    let mut command_requests = cx
        .lsp
        .set_request_handler::<lsp::request::ExecuteCommand, _, _>(|params, _| async move {
            assert_eq!(params.command, "upgrade");
            assert_eq!(params.arguments, vec![serde_json::json!("3.5.16")]);
            Ok(Some(serde_json::Value::Null))
        });
    cx.update_editor(|editor, _window, cx| {
        let expected_layers = vec![hint_label.to_string()];
        assert_eq!(expected_layers, cached_hint_labels(editor, cx));
        assert_eq!(expected_layers, visible_hint_labels(editor, cx));
    });

    let inlay_range = cx
        .ranges(indoc! {"
                struct TestStruct;

                fn main() {
                    let variable« »= TestStruct;
                }
            "})
        .first()
        .cloned()
        .unwrap();
    let midpoint = cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let previous_valid = MultiBufferOffset(inlay_range.start).to_display_point(&snapshot);
        let next_valid = MultiBufferOffset(inlay_range.end).to_display_point(&snapshot);
        assert_eq!(previous_valid.row(), next_valid.row());
        assert!(previous_valid.column() < next_valid.column());
        DisplayPoint::new(
            previous_valid.row(),
            previous_valid.column() + (hint_label.len() / 2) as u32,
        )
    });
    // Press cmd to trigger highlight
    let hover_point = cx.pixel_position_for(midpoint);
    cx.simulate_mouse_move(hover_point, None, Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let actual_highlights = snapshot
            .inlay_highlights(HighlightKey::HoveredLinkState)
            .into_iter()
            .flat_map(|highlights| highlights.values().map(|(_, highlight)| highlight))
            .collect::<Vec<_>>();

        let buffer_snapshot = editor.buffer().update(cx, |buffer, cx| buffer.snapshot(cx));
        let expected_highlight = InlayHighlight {
            inlay: InlayId::Hint(0),
            inlay_position: buffer_snapshot.anchor_after(MultiBufferOffset(inlay_range.start)),
            range: 0..hint_label.len(),
        };
        assert_set_eq!(actual_highlights, vec![&expected_highlight]);
    });

    cx.simulate_mouse_move(hover_point, None, Modifiers::none());
    // Assert no link highlights
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let actual_ranges = snapshot
            .text_highlight_ranges(HighlightKey::HoveredLinkState)
            .map(|ranges| ranges.as_ref().clone().1)
            .unwrap_or_default();

        assert!(
            actual_ranges.is_empty(),
            "When no cmd is pressed, should have no hint label selected, but got: {actual_ranges:?}"
        );
    });

    cx.update_editor(|editor, _window, cx| {
        let hovered_inlay = editor
            .display_map
            .read(cx)
            .current_inlays()
            .find(|inlay| inlay.id == InlayId::Hint(0))
            .cloned()
            .expect("hovered inlay");
        let hovered_inlay_id = hovered_inlay.id;
        editor.splice_inlays(&[hovered_inlay_id], vec![hovered_inlay], cx);
        assert!(
            editor.hovered_inlay_hint_command().is_none(),
            "replacing the hovered inlay should clear its command"
        );
    });
    cx.simulate_click(hover_point, Modifiers::none());
    cx.background_executor.run_until_parked();
    assert!(
        command_requests.try_recv().is_err(),
        "clicking without moving after hint replacement should not run the stale command"
    );

    cx.simulate_mouse_move(hover_point, None, Modifiers::none());
    cx.background_executor.run_until_parked();
    cx.simulate_click(hover_point, Modifiers::none());
    command_requests
        .next()
        .await
        .expect("execute command request");
    cx.background_executor.run_until_parked();
    cx.assert_editor_state(indoc! {"
                struct TestStruct;

                fn main() {
                    let variableˇ = TestStruct;
                }
            "});

    cx.simulate_event(MouseDownEvent {
        position: hover_point,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: hover_point,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count: 2,
    });
    cx.background_executor.run_until_parked();
    assert!(
        command_requests.try_recv().is_err(),
        "Second click of a double click should not re-run the inlay hint command"
    );

    cx.simulate_modifiers_change(Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    cx.simulate_click(hover_point, Modifiers::secondary_key());
    cx.background_executor.run_until_parked();
    let destination = indoc! {"
                struct «TestStructˇ»;

                fn main() {
                    let variable = TestStruct;
                }
            "};
    cx.assert_editor_state(destination);

    let source = cx.buffer_text().replace("= TestStruct", "= TeˇstStruct");
    let click_point = cx.pixel_position(&source);
    let hover_point = cx.pixel_position_for(midpoint);
    let mut definitions =
        cx.set_request_handler::<GotoDefinition, _, _>(move |uri, params, _| async move {
            let params = params.text_document_position_params;
            assert_eq!(params.text_document.uri, uri);
            assert_eq!(params.position, lsp::Position::new(3, 21));
            Ok(Some(lsp::GotoDefinitionResponse::Scalar(
                lsp::Location::new(uri, target_range),
            )))
        });
    let editor = cx.editor.clone();
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.simulate_mouse_move(hover_point, cx);
        let state = editor.read(cx).hovered_link_state.as_ref().expect("hover");
        assert!(matches!(
            state.last_trigger_point,
            TriggerPoint::InlayHint(..)
        ));
        assert!(state.links.is_empty());
        assert!(!state.task.as_ref().expect("hover task").is_ready());
        let down = MouseDownEvent {
            position: click_point,
            modifiers: Modifiers::secondary_key(),
            button: MouseButton::Left,
            click_count: 1,
            first_mouse: false,
        };
        let up = MouseUpEvent {
            position: down.position,
            modifiers: down.modifiers,
            button: down.button,
            click_count: down.click_count,
        };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    });
    cx.run_until_parked();
    assert_eq!(definitions.try_recv().ok(), Some(()));
    cx.assert_editor_state(destination);
}

#[gpui::test]
async fn test_urls(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            Let's test a [complex](https://zed.dev/channel/had-(oops)) caseˇ.
        "});

    let screen_coord = cx.pixel_position(indoc! {"
            Let's test a [complex](https://zed.dev/channel/had-(ˇoops)) case.
            "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            Let's test a [complex](«https://zed.dev/channel/had-(oops)ˇ») case.
        "},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    assert_eq!(
        cx.opened_url(),
        Some("https://zed.dev/channel/had-(oops)".into())
    );
}

#[gpui::test]
async fn test_reveal_clicked_links_picker_fallback(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    cx.update(|cx| {
        let mut settings = EditorSettings::get_global(cx).clone();
        settings.lsp_results_location = OpenResultsIn::Picker;
        settings.excerpt_context_lines = 0;
        EditorSettings::override_global(settings, cx);
    });
    for disabled in [false, true] {
        let mut cx = EditorLspTestContext::new_rust(lsp::ServerCapabilities::default(), cx).await;
        let source = cx.editor.clone();
        let (buffer, selections) = cx.update_editor(|editor, window, cx| {
            editor.set_text("origin\n\nfirst\n\n\n\n\n\nsecond\n", window, cx);
            (
                editor.buffer.read(cx).as_singleton().expect("buffer"),
                editor.selections.disjoint_anchors_arc(),
            )
        });
        cx.run_until_parked();
        cx.update_editor(|editor, window, cx| {
            let links = [(2, 5), (8, 6)].map(|(row, end)| {
                HoverLink::Text(LocationLink {
                    origin: None,
                    target: Location {
                        buffer: buffer.clone(),
                        range: buffer.read(cx).anchor_before(Point::new(row, 0))
                            ..buffer.read(cx).anchor_after(Point::new(row, end)),
                    },
                })
            });
            let position = editor.selections.newest_anchor().head();
            let origin = editor.navigation_entry(position, cx);
            editor.reveal_clicked_links(
                GotoDefinitionKind::Symbol,
                links.to_vec(),
                position,
                origin,
                false,
                window,
                cx,
            );
            if disabled {
                editor.disable_lsp_data();
            }
        });
        cx.run_until_parked();
        cx.editor(|editor, _, _| {
            assert_eq!(editor.selections.disjoint_anchors_arc(), selections);
        });
        cx.update_workspace(|workspace, window, cx| {
            assert!(!workspace.has_active_modal(window, cx));
            assert_eq!(workspace.items(cx).count(), if disabled { 1 } else { 2 });
            let active = workspace.active_item_as::<Editor>(cx).expect("editor");
            if disabled {
                assert_eq!(active, source);
                return;
            }
            assert_ne!(active, source);
            let multibuffer = active.read(cx).buffer().read(cx);
            assert!(!multibuffer.is_singleton());
            assert_eq!(
                multibuffer.all_buffers_iter().collect::<Vec<_>>(),
                std::slice::from_ref(&buffer)
            );
            assert_eq!(
                multibuffer
                    .snapshot(cx)
                    .excerpts()
                    .map(|excerpt| excerpt.primary.to_offset(buffer.read(cx)))
                    .collect::<Vec<_>>(),
                [8..13, 19..25],
            );
        });
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }
}

#[gpui::test]
async fn test_cmd_click_cached_links_survive_lsp_disable(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let capabilities = lsp::ServerCapabilities {
        definition_provider: Some(lsp::OneOf::Left(true)),
        type_definition_provider: Some(lsp::TypeDefinitionProviderCapability::Simple(true)),
        ..lsp::ServerCapabilities::default()
    };
    let delay = std::time::Duration::from_secs(1);
    let mut opened = Vec::new();
    for marked in ["hˇttps://zed.dev/", "fˇile2.rs"] {
        let mut cx = EditorLspTestContext::new_rust(capabilities.clone(), cx).await;
        let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
        fs.as_fake()
            .insert_file(path!("/root/dir/file2.rs"), b"target".to_vec())
            .await;
        cx.run_until_parked();
        let source = format!("{marked}\nfirst\nsecond\n");
        cx.set_state(&source);
        let mut symbols =
            cx.set_request_handler::<GotoDefinition, _, _>(|_, _, _| async { Ok(None) });
        let mut types =
            cx.set_request_handler::<GotoTypeDefinition, _, _>(move |uri, _, app| async move {
                app.background_executor().timer(delay).await;
                let locations = [1, 2].map(|line| {
                    let start = lsp::Position::new(line, 0);
                    let end = lsp::Position::new(line, 1);
                    lsp::Location::new(uri.clone(), lsp::Range::new(start, end))
                });
                Ok(Some(lsp::GotoDefinitionResponse::Array(locations.to_vec())))
            });
        let position = cx.pixel_position(&source);
        cx.simulate_mouse_move(position, None, Modifiers::secondary_key());
        assert_eq!(symbols.next().await, Some(()));
        cx.run_until_parked();
        cx.editor(|editor, _, _| {
            let state = editor.hovered_link_state.as_ref().expect("cached link");
            assert_eq!(state.preferred_kind, GotoDefinitionKind::Symbol);
            assert!(state.task.as_ref().expect("hover task").is_ready());
            assert_eq!(state.links.len(), 1, "{marked}");
        });
        let mut modifiers = Modifiers::secondary_key();
        modifiers.shift = true;
        cx.simulate_click(position, modifiers);
        assert!(types.try_recv().is_err());
        cx.update_editor(|editor, _, _| editor.disable_lsp_data());
        cx.executor().advance_clock(delay);
        assert_eq!(types.next().await, Some(()));
        cx.run_until_parked();
        cx.assert_editor_state(&source);
        let url = cx.opened_url();
        opened.push(cx.update_workspace(|workspace, window, cx| {
            assert!(!workspace.has_active_modal(window, cx));
            if marked.starts_with("h") {
                return url;
            }
            let editor = workspace.active_item_as::<Editor>(cx).expect("editor");
            let buffer = editor.read(cx).buffer().read(cx);
            let buffer = buffer.as_singleton().expect("buffer");
            let file = buffer.read(cx).file().expect("file");
            let path = file.as_local().expect("local").abs_path(cx);
            Some(path.to_string_lossy().into_owned())
        }));
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
    }
    assert_eq!(
        opened,
        ["https://zed.dev/", path!("/root/dir/file2.rs")].map(|target| Some(target.to_owned()))
    );
}

#[gpui::test]
async fn test_hover_preconditions(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    macro_rules! assert_no_highlight {
        ($cx:expr) => {
            // No highlight
            $cx.update_editor(|editor, window, cx| {
                assert!(
                    editor
                        .snapshot(window, cx)
                        .text_highlight_ranges(HighlightKey::HoveredLinkState)
                        .unwrap_or_default()
                        .1
                        .is_empty()
                );
            });
        };
    }

    // No link
    cx.set_state(indoc! {"
            Let's test a [complex](https://zed.dev/channel/) caseˇ.
        "});
    assert_no_highlight!(cx);

    // No modifier
    let screen_coord = cx.pixel_position(indoc! {"
            Let's test a [complex](https://zed.dev/channel/ˇ) case.
            "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::none());
    assert_no_highlight!(cx);

    // Modifier active
    let screen_coord = cx.pixel_position(indoc! {"
            Let's test a [complex](https://zed.dev/channeˇl/) case.
            "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            Let's test a [complex](«https://zed.dev/channel/ˇ») case.
        "},
    );
}

#[gpui::test]
async fn test_urls_at_beginning_of_buffer(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"https://zed.dev/releases is a cool ˇwebpage."});

    let screen_coord = cx.pixel_position(indoc! {"https://zed.dev/relˇeases is a cool webpage."});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"«https://zed.dev/releasesˇ» is a cool webpage."},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    assert_eq!(cx.opened_url(), Some("https://zed.dev/releases".into()));
}

#[gpui::test]
async fn test_urls_at_end_of_buffer(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"A cool ˇwebpage is https://zed.dev/releases"});

    let screen_coord = cx.pixel_position(indoc! {"A cool webpage is https://zed.dev/releˇases"});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"A cool webpage is «https://zed.dev/releasesˇ»"},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    assert_eq!(cx.opened_url(), Some("https://zed.dev/releases".into()));
}

#[test]
fn test_link_pattern_file_candidates() {
    // Full markdown link: [LinkTitle](link_file.txt)
    // Trimmed strips [ and ), regex extracts link destination, raw is fallback
    let candidates: Vec<String> = link_pattern_file_candidates("[LinkTitle](link_file.txt)")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(
        candidates,
        vec![
            "LinkTitle](link_file.txt",
            "link_file.txt",
            "[LinkTitle](link_file.txt)"
        ]
    );

    // Link title with spaces (token starts mid-link)
    let candidates: Vec<String> = link_pattern_file_candidates("LinkTitle](link_file.txt)")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(
        candidates,
        vec![
            "LinkTitle](link_file.txt",
            "link_file.txt",
            "LinkTitle](link_file.txt)"
        ]
    );

    // Link with escaped spaces
    let candidates: Vec<String> = link_pattern_file_candidates("LinkTitle](link\\ _file.txt)")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(
        candidates,
        vec![
            "LinkTitle](link\\ _file.txt",
            "link\\ _file.txt",
            "LinkTitle](link\\ _file.txt)"
        ]
    );

    // Bare parentheses: (link_file.txt)
    let candidates: Vec<String> = link_pattern_file_candidates("(link_file.txt)")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(candidates, vec!["link_file.txt", "(link_file.txt)"]);

    // Trailing paren only: link_file.txt)
    let candidates: Vec<String> = link_pattern_file_candidates("link_file.txt)")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(candidates, vec!["link_file.txt", "link_file.txt)"]);

    // Trailing backtick only: link_file.txt`
    let candidates: Vec<String> = link_pattern_file_candidates("link_file.txt`")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(candidates, vec!["link_file.txt", "link_file.txt`"]);

    // Wrapped in backticks: `link_file.txt`
    let candidates: Vec<String> = link_pattern_file_candidates("`link_file.txt`")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(candidates, vec!["link_file.txt", "`link_file.txt`"]);

    // Trailing period (sentence ending): link_file.txt.
    let candidates: Vec<String> = link_pattern_file_candidates("link_file.txt.")
        .into_iter()
        .map(|(c, _)| c)
        .collect();
    assert_eq!(candidates, vec!["link_file.txt", "link_file.txt."]);

    // Nested parens - regex finds first (...) capturing inner content
    let candidates: Vec<String> =
        link_pattern_file_candidates("LinkTitle](link_(link_file)file.txt)")
            .into_iter()
            .map(|(c, _)| c)
            .collect();
    assert_eq!(
        candidates,
        vec![
            "LinkTitle](link_(link_file)file.txt",
            "link_(link_file",
            "LinkTitle](link_(link_file)file.txt)"
        ]
    );
}

#[gpui::test]
async fn test_surrounding_filename(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    let test_cases = [
        ("file ˇ name", None),
        ("ˇfile name", Some("file")),
        ("file ˇname", Some("name")),
        ("fiˇle name", Some("file")),
        ("filenˇame", Some("filename")),
        // Absolute path
        ("foobar ˇ/home/user/f.txt", Some("/home/user/f.txt")),
        ("foobar /home/useˇr/f.txt", Some("/home/user/f.txt")),
        // Windows
        ("C:\\Useˇrs\\user\\f.txt", Some("C:\\Users\\user\\f.txt")),
        // Whitespace
        ("ˇfile\\ -\\ name.txt", Some("file - name.txt")),
        ("file\\ -\\ naˇme.txt", Some("file - name.txt")),
        // Tilde
        ("ˇ~/file.txt", Some("~/file.txt")),
        ("~/fiˇle.txt", Some("~/file.txt")),
        // Double quotes
        ("\"fˇile.txt\"", Some("file.txt")),
        ("ˇ\"file.txt\"", Some("file.txt")),
        ("ˇ\"fi\\ le.txt\"", Some("fi le.txt")),
        // Single quotes
        ("'fˇile.txt'", Some("file.txt")),
        ("ˇ'file.txt'", Some("file.txt")),
        ("ˇ'fi\\ le.txt'", Some("fi le.txt")),
        // Quoted multibyte characters
        (" ˇ\"常\"", Some("常")),
        (" \"ˇ常\"", Some("常")),
        ("ˇ\"常\"", Some("常")),
        // Backticks (surrounding_filename returns the full token including backticks)
        ("`fiˇle.txt`", Some("`file.txt`")),
        ("open `fiˇle.txt` please", Some("`file.txt`")),
        // Parentheses (surrounding_filename returns the full token including parens)
        ("(fiˇle.txt)", Some("(file.txt)")),
        ("open (fiˇle.txt) please", Some("(file.txt)")),
    ];

    for (input, expected) in test_cases {
        cx.set_state(input);

        let (position, snapshot) = cx.editor(|editor, _, cx| {
            let positions = editor
                .selections
                .newest_anchor()
                .head()
                .expect_text_anchor();
            let snapshot = editor
                .buffer()
                .clone()
                .read(cx)
                .as_singleton()
                .unwrap()
                .read(cx)
                .snapshot();
            (positions, snapshot)
        });

        let result = surrounding_filename(&snapshot, position);

        if let Some(expected) = expected {
            assert!(result.is_some(), "Failed to find file path: {}", input);
            let (_, path) = result.unwrap();
            assert_eq!(&path, expected, "Incorrect file path for input: {}", input);
        } else {
            assert!(
                result.is_none(),
                "Expected no result, but got one: {:?}",
                result
            );
        }
    }
}

#[gpui::test]
async fn test_hover_filenames(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    // Insert a new file
    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(
            path!("/root/dir/file2.rs"),
            "This is file2.rs".as_bytes().to_vec(),
        )
        .await;
    cx.run_until_parked();

    // Base document with {ABS} placeholder for absolute path prefix.
    // Each test case replaces a specific line to add cursor (ˇ) or highlight («»ˇ) markers.
    #[cfg(not(target_os = "windows"))]
    const ABS: &str = "/root/dir";
    #[cfg(target_os = "windows")]
    const ABS: &str = "C:/root/dir";

    let base = format!(
        "\
You can't go to a file that does_not_exist.txt.
Go to file2.rs if you want.
Or go to ../dir/file2.rs if you want.
Or go to {ABS}/file2.rs if project is local.
Or go to {ABS}/file2 if this is a Rust file.
Or `file2.rs` in backticks.
Or (file2.rs) in parens.
Or [link](file2.rs) markdown style.
A file (named file2.rs) in prose.
Read with `cat file2.rs` command.
Sentence ending file2.rs.
"
    );

    cx.set_state(&format!("{base}ˇ"));

    // Test cases: (original_line, cursor_line, highlight_line)
    // - cursor_line: the line with ˇ to position the mouse
    // - highlight_line: None = expect no highlight, Some(...) = expect this highlight
    let test_cases: &[(&str, &str, Option<&str>)] = &[
        // File does not exist - no highlight
        ("does_not_exist.txt", "dˇoes_not_exist.txt", None),
        // Simple filename
        (
            "Go to file2.rs if",
            "Go to fˇile2.rs if",
            Some("Go to «file2.rsˇ» if"),
        ),
        // Relative path
        (
            "Or go to ../dir/file2.rs if",
            "Or go to ../dir/fˇile2.rs if",
            Some("Or go to «../dir/file2.rsˇ» if"),
        ),
        // Absolute path
        (
            &format!("Or go to {ABS}/file2.rs if"),
            &format!("Or go to {ABS}/fiˇle2.rs if"),
            Some(&format!("Or go to «{ABS}/file2.rsˇ» if")),
        ),
        // Path without extension (language suffix added)
        (
            &format!("Or go to {ABS}/file2 if"),
            &format!("Or go to {ABS}/fiˇle2 if"),
            Some(&format!("Or go to «{ABS}/file2ˇ» if")),
        ),
        // Backticks
        (
            "Or `file2.rs` in backticks",
            "Or `fiˇle2.rs` in backticks",
            Some("Or `«file2.rsˇ»` in backticks"),
        ),
        // Parentheses
        (
            "Or (file2.rs) in parens",
            "Or (fiˇle2.rs) in parens",
            Some("Or («file2.rsˇ») in parens"),
        ),
        // Markdown link
        (
            "Or [link](file2.rs) markdown",
            "Or [link](fiˇle2.rs) markdown",
            Some("Or [link](«file2.rsˇ») markdown"),
        ),
        // Partial wrapper: trailing paren in prose like "(named file2.rs)"
        (
            "A file (named file2.rs) in",
            "A file (named fiˇle2.rs) in",
            Some("A file (named «file2.rsˇ») in"),
        ),
        // Partial wrapper: inside code span like "`cat file2.rs`"
        (
            "Read with `cat file2.rs` command",
            "Read with `cat fiˇle2.rs` command",
            Some("Read with `cat «file2.rsˇ»` command"),
        ),
        // Trailing period at end of sentence
        (
            "Sentence ending file2.rs.",
            "Sentence ending fiˇle2.rs.",
            Some("Sentence ending «file2.rsˇ»."),
        ),
    ];

    for (original, cursor_version, highlight_version) in test_cases {
        let position_text = base.replace(original, cursor_version);
        let screen_coord = cx.pixel_position(&position_text);
        cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());

        if let Some(highlight) = highlight_version {
            let expected = base.replace(original, highlight);
            cx.assert_editor_text_highlights(HighlightKey::HoveredLinkState, &expected);
        } else {
            // Expect no highlight
            cx.update_editor(|editor, window, cx| {
                assert!(
                    editor
                        .snapshot(window, cx)
                        .text_highlight_ranges(HighlightKey::HoveredLinkState)
                        .unwrap_or_default()
                        .1
                        .is_empty(),
                    "Expected no highlight for cursor at: {}",
                    cursor_version
                );
            });
        }
    }

    // Test click navigation on markdown link
    let position_text = base.replace(
        "Or [link](file2.rs) markdown",
        "Or [link](fiˇle2.rs) markdown",
    );
    let screen_coord = cx.pixel_position(&position_text);
    cx.simulate_click(screen_coord, Modifiers::secondary_key());

    cx.update_workspace(|workspace, _, cx| assert_eq!(workspace.items(cx).count(), 2));
    cx.update_workspace(|workspace, _, cx| {
        let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();

        let buffer = active_editor
            .read(cx)
            .buffer()
            .read(cx)
            .as_singleton()
            .unwrap();

        let file = buffer.read(cx).file().unwrap();
        let file_path = file.as_local().unwrap().abs_path(cx);

        assert_eq!(
            file_path,
            std::path::PathBuf::from(path!("/root/dir/file2.rs"))
        );
    });
}

#[gpui::test]
async fn test_hover_filename_with_row_column(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    // Insert a new file with multiple lines
    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(
            path!("/root/dir/file2.rs"),
            "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\nline 10\n"
                .as_bytes()
                .to_vec(),
        )
        .await;
    cx.run_until_parked();

    // file2.rs:5:3 should be highlighted and clickable
    cx.set_state(indoc! {"
            Go to file2.rs:5:3 for the fix.ˇ
        "});

    let screen_coord = cx.pixel_position(indoc! {"
            Go to filˇe2.rs:5:3 for the fix.
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            Go to «file2.rs:5:3ˇ» for the fix.
        "},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());

    cx.update_workspace(|workspace, _, cx| assert_eq!(workspace.items(cx).count(), 2));
    cx.update_workspace(|workspace, window, cx| {
        let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();
        {
            let editor = active_editor.read(cx);
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            let file = buffer.read(cx).file().unwrap();
            let file_path = file.as_local().unwrap().abs_path(cx);
            assert_eq!(
                file_path,
                std::path::PathBuf::from(path!("/root/dir/file2.rs"))
            );
        }

        // Check that the cursor is at row 5, column 3 (0-indexed: row 4, col 2)
        let (count, snapshot) = active_editor.update(cx, |editor, cx| {
            (editor.selections.count(), editor.snapshot(window, cx))
        });
        assert_eq!(count, 1);
        let selections = active_editor
            .read(cx)
            .selections
            .newest::<language::Point>(&snapshot.display_snapshot);
        assert_eq!(
            selections.head().row,
            4,
            "Expected cursor on row 5 (0-indexed: 4)"
        );
        assert_eq!(
            selections.head().column,
            2,
            "Expected cursor on column 3 (0-indexed: 2)"
        );
    });
}

#[gpui::test]
async fn test_hover_filename_with_row_only(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(
            path!("/root/dir/file2.rs"),
            "line 1\nline 2\nline 3\nline 4\nline 5\n"
                .as_bytes()
                .to_vec(),
        )
        .await;
    cx.run_until_parked();

    // file2.rs:3 should be highlighted and clickable
    cx.set_state(indoc! {"
            Go to file2.rs:3 please.ˇ
        "});

    let screen_coord = cx.pixel_position(indoc! {"
            Go to filˇe2.rs:3 please.
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            Go to «file2.rs:3ˇ» please.
        "},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());

    cx.update_workspace(|workspace, window, cx| {
        let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();
        let (count, snapshot) = active_editor.update(cx, |editor, cx| {
            (editor.selections.count(), editor.snapshot(window, cx))
        });
        assert_eq!(count, 1);
        let selections = active_editor
            .read(cx)
            .selections
            .newest::<language::Point>(&snapshot.display_snapshot);
        assert_eq!(
            selections.head().row,
            2,
            "Expected cursor on row 3 (0-indexed: 2)"
        );
        assert_eq!(selections.head().column, 0, "Expected cursor on column 0");
    });
}

#[gpui::test]
async fn test_hover_filename_with_non_numeric_suffix(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(
            path!("/root/dir/file2.rs"),
            "line 1\nline 2\nline 3\n".as_bytes().to_vec(),
        )
        .await;
    cx.run_until_parked();

    // file2.rs:2:in should resolve to file2.rs line 2 (like Ruby backtraces)
    cx.set_state(indoc! {"
            Error at file2.rs:2:in 'method'ˇ
        "});

    let screen_coord = cx.pixel_position(indoc! {"
            Error at filˇe2.rs:2:in 'method'
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            Error at «file2.rs:2:inˇ» 'method'
        "},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());

    cx.update_workspace(|workspace, window, cx| {
        let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();
        let (count, snapshot) = active_editor.update(cx, |editor, cx| {
            (editor.selections.count(), editor.snapshot(window, cx))
        });
        assert_eq!(count, 1);
        let selections = active_editor
            .read(cx)
            .selections
            .newest::<language::Point>(&snapshot.display_snapshot);
        assert_eq!(
            selections.head().row,
            1,
            "Expected cursor on row 2 (0-indexed: 1)"
        );
    });
}

#[gpui::test]
async fn test_hover_markdown_link_with_row_column(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file(
            path!("/root/dir/file2.rs"),
            "line 1\nline 2\nline 3\nline 4\nline 5\n"
                .as_bytes()
                .to_vec(),
        )
        .await;
    cx.run_until_parked();

    // Markdown link [text](file2.rs:3:2) should highlight only the inner link,
    // not the surrounding markdown syntax.
    cx.set_state(indoc! {"
            See [here](file2.rs:3:2) for details.ˇ
        "});

    let screen_coord = cx.pixel_position(indoc! {"
            See [here](filˇe2.rs:3:2) for details.
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            See [here](«file2.rs:3:2ˇ») for details.
        "},
    );

    cx.simulate_click(screen_coord, Modifiers::secondary_key());

    cx.update_workspace(|workspace, window, cx| {
        let active_editor = workspace.active_item_as::<Editor>(cx).unwrap();
        {
            let editor = active_editor.read(cx);
            let buffer = editor.buffer().read(cx).as_singleton().unwrap();
            let file = buffer.read(cx).file().unwrap();
            let file_path = file.as_local().unwrap().abs_path(cx);
            assert_eq!(
                file_path,
                std::path::PathBuf::from(path!("/root/dir/file2.rs"))
            );
        }

        // Check cursor is at row 3, column 2 (0-indexed: row 2, col 1)
        let (count, snapshot) = active_editor.update(cx, |editor, cx| {
            (editor.selections.count(), editor.snapshot(window, cx))
        });
        assert_eq!(count, 1);
        let selections = active_editor
            .read(cx)
            .selections
            .newest::<language::Point>(&snapshot.display_snapshot);
        assert_eq!(
            selections.head().row,
            2,
            "Expected cursor on row 3 (0-indexed: 2)"
        );
        assert_eq!(
            selections.head().column,
            1,
            "Expected cursor on column 2 (0-indexed: 1)"
        );
    });
}

#[gpui::test]
async fn test_hover_directories(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    // Insert a new file
    let fs = cx.update_workspace(|workspace, _, cx| workspace.project().read(cx).fs().clone());
    fs.as_fake()
        .insert_file("/root/dir/file2.rs", "This is file2.rs".as_bytes().to_vec())
        .await;

    cx.set_state(indoc! {"
            You can't open ../diˇr because it's a directory.
        "});

    // File does not exist
    let screen_coord = cx.pixel_position(indoc! {"
            You can't open ../diˇr because it's a directory.
        "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());

    // No highlight
    cx.update_editor(|editor, window, cx| {
        assert!(
            editor
                .snapshot(window, cx)
                .text_highlight_ranges(HighlightKey::HoveredLinkState)
                .unwrap_or_default()
                .1
                .is_empty()
        );
    });

    // Does not open the directory
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    cx.update_workspace(|workspace, _, cx| assert_eq!(workspace.items(cx).count(), 1));
}

#[gpui::test]
async fn test_hover_unicode(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            You can't open ˇ\"🤩\" because it's an emoji.
        "});

    // File does not exist
    let screen_coord = cx.pixel_position(indoc! {"
            You can't open ˇ\"🤩\" because it's an emoji.
        "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());

    // No highlight, does not panic...
    cx.update_editor(|editor, window, cx| {
        assert!(
            editor
                .snapshot(window, cx)
                .text_highlight_ranges(HighlightKey::HoveredLinkState)
                .unwrap_or_default()
                .1
                .is_empty()
        );
    });

    // Does not open the directory
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    cx.update_workspace(|workspace, _, cx| assert_eq!(workspace.items(cx).count(), 1));
}

#[gpui::test]
async fn test_pressure_links(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
                    fn ˇtest() { do_work(); }
                    fn do_work() { test(); }
                "});

    // Position the mouse over a symbol that has a definition
    let hover_point = cx.pixel_position(indoc! {"
                    fn test() { do_wˇork(); }
                    fn do_work() { test(); }
                "});
    let symbol_range = cx.lsp_range(indoc! {"
                    fn test() { «do_work»(); }
                    fn do_work() { test(); }
                "});
    let target_range = cx.lsp_range(indoc! {"
                    fn test() { do_work(); }
                    fn «do_work»() { test(); }
                "});

    let mut requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(symbol_range),
                    target_uri: url.clone(),
                    target_range,
                    target_selection_range: target_range,
                },
            ])))
        });

    cx.simulate_mouse_move(hover_point, None, Modifiers::none());

    // First simulate Normal pressure to set up the previous stage
    cx.simulate_event(MousePressureEvent {
        pressure: 0.5,
        stage: PressureStage::Normal,
        position: hover_point,
        modifiers: Modifiers::none(),
    });
    cx.background_executor.run_until_parked();

    // Now simulate Force pressure to trigger the force click and go-to definition
    cx.simulate_event(MousePressureEvent {
        pressure: 1.0,
        stage: PressureStage::Force,
        position: hover_point,
        modifiers: Modifiers::none(),
    });
    requests.next().await;
    cx.background_executor.run_until_parked();

    // Assert that we navigated to the definition
    cx.assert_editor_state(indoc! {"
                    fn test() { do_work(); }
                    fn «do_workˇ»() { test(); }
                "});
}

#[gpui::test]
async fn test_document_links(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            // See LICENSE for details
            fn main() {
                println!(\"hello\");
            }ˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // See «LICENSE» for details
            fn main() {
                println!(\"hello\");
            }
        "});

    let mut requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| async move {
            Ok(Some(vec![lsp::DocumentLink {
                range: link_range,
                target: Some(lsp::Uri::from_str("https://opensource.org/licenses/MIT").unwrap()),
                tooltip: Some("Open license".to_string()),
                data: None,
            }]))
        });

    // Trigger document link fetch via LSP data refresh
    cx.run_until_parked();
    requests.next().await;
    cx.run_until_parked();

    // Cmd-hover over "LICENSE" should highlight it as a link
    let screen_coord = cx.pixel_position(indoc! {"
            // See LICˇENSE for details
            fn main() {
                println!(\"hello\");
            }
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.run_until_parked();

    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            // See «LICENSEˇ» for details
            fn main() {
                println!(\"hello\");
            }
        "},
    );

    // Clicking opens the URL
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    assert_eq!(
        cx.opened_url(),
        Some("https://opensource.org/licenses/MIT".into())
    );
}

#[gpui::test]
async fn test_document_links_take_priority_over_url_detection(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    // Text contains a URL, but the LSP provides a document link that
    // covers a broader range and points to a different target.
    cx.set_state(indoc! {"
            // See https://example.com for more infoˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // «See https://example.com for more info»
        "});

    let mut requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| async move {
            Ok(Some(vec![lsp::DocumentLink {
                range: link_range,
                target: Some(lsp::Uri::from_str("https://lsp-provided.example.com").unwrap()),
                tooltip: None,
                data: None,
            }]))
        });

    cx.run_until_parked();
    requests.next().await;
    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"
            // See https://examˇple.com for more info
        "});

    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    cx.run_until_parked();

    // LSP document link range is highlighted, not just the URL portion
    cx.assert_editor_text_highlights(
        HighlightKey::HoveredLinkState,
        indoc! {"
            // «See https://example.com for more infoˇ»
        "},
    );

    // Clicking navigates to the LSP-provided target, not the detected URL.
    // (Uri::to_string normalizes "https://host" to "https://host/")
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    assert_eq!(
        cx.opened_url(),
        Some("https://lsp-provided.example.com/".into())
    );
}

#[gpui::test]
async fn test_cmd_hover_aggregates_document_link_and_definition(cx: &mut gpui::TestAppContext) {
    // VSCode behavior: when a position carries multiple link sources
    // (LSP document link, go-to-definition, ...), cmd-click should reveal
    // every applicable target. We assert this by inspecting the
    // aggregated `hovered_link_state.links` after a cmd-hover.
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            definition_provider: Some(lsp::OneOf::Left(true)),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            // See LICENSE for details
            fn definition() {}ˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // See «LICENSE» for details
            fn definition() {}
        "});
    let definition_target_range = cx.lsp_range(indoc! {"
            // See LICENSE for details
            fn «definition»() {}
        "});

    let mut document_link_requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| async move {
            Ok(Some(vec![lsp::DocumentLink {
                range: link_range,
                target: Some(lsp::Uri::from_str("https://opensource.org/licenses/MIT").unwrap()),
                tooltip: Some("Open license".to_string()),
                data: None,
            }]))
        });

    let mut definition_requests =
        cx.set_request_handler::<GotoDefinition, _, _>(move |url, _, _| async move {
            Ok(Some(lsp::GotoDefinitionResponse::Link(vec![
                lsp::LocationLink {
                    origin_selection_range: Some(link_range),
                    target_uri: url.clone(),
                    target_range: definition_target_range,
                    target_selection_range: definition_target_range,
                },
            ])))
        });

    cx.run_until_parked();
    document_link_requests.next().await;
    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"
            // See LICˇENSE for details
            fn definition() {}
        "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::secondary_key());
    definition_requests.next().await;
    cx.run_until_parked();

    cx.update_editor(|editor, _, _| {
        let links = &editor
            .hovered_link_state
            .as_ref()
            .expect("cmd-hover should populate `hovered_link_state`")
            .links;
        let url_count = links
            .iter()
            .filter(|link| matches!(link, HoverLink::Url(_)))
            .count();
        let text_count = links
            .iter()
            .filter(|link| matches!(link, HoverLink::Text(_)))
            .count();
        assert_eq!(
            url_count, 1,
            "document link should contribute exactly one Url hover link, got {links:?}"
        );
        assert_eq!(
            text_count, 1,
            "go-to-definition should contribute exactly one Text hover link, got {links:?}"
        );
    });

    // Cmd-click resolves the in-buffer location (definition) since the
    // mixed Url + Text case lets `navigate_to_hover_links` prefer the
    // location target over the external URL.
    cx.simulate_click(screen_coord, Modifiers::secondary_key());
    cx.run_until_parked();
    cx.assert_editor_state(indoc! {"
            // See LICENSE for details
            fn «definitionˇ»() {}
        "});
}

#[gpui::test]
async fn test_document_link_tooltip_popover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            // See LICENSE for detailsˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // See «LICENSE» for details
        "});

    let mut requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| async move {
            Ok(Some(vec![lsp::DocumentLink {
                range: link_range,
                target: Some(lsp::Uri::from_str("https://opensource.org/licenses/MIT").unwrap()),
                tooltip: Some("Open license".to_string()),
                data: None,
            }]))
        });

    cx.run_until_parked();
    requests.next().await;
    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"
            // See LICˇENSE for details
        "});
    // Plain hover (no modifier) is enough; the doc-link tooltip stacks
    // alongside the regular LSP hover popovers.
    cx.simulate_mouse_move(screen_coord, None, Modifiers::none());
    let delay_ms = cx.update(|_, cx| EditorSettings::get_global(cx).hover_popover_delay.0);
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(delay_ms + 100));
    cx.run_until_parked();

    cx.update_editor(|editor, _, cx| {
        let tooltip_text = editor
            .hover_state
            .info_popovers
            .iter()
            .find_map(|popover| {
                let parsed = popover.parsed_content.as_ref()?;
                let text = parsed.read(cx).parsed_markdown().source().to_string();
                (text == "Open license").then_some(text)
            })
            .expect("doc-link tooltip should appear in info_popovers on plain hover");
        assert_eq!(tooltip_text, "Open license");
    });

    // Move the mouse off the link; `show_hover` re-fires for the new
    // position and rebuilds `info_popovers` without the tooltip.
    let off_link = cx.pixel_position(indoc! {"
            // ˇSee LICENSE for details
        "});
    cx.simulate_mouse_move(off_link, None, Modifiers::none());
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(delay_ms + 100));
    cx.run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let still_present = editor.hover_state.info_popovers.iter().any(|popover| {
            popover
                .parsed_content
                .as_ref()
                .map(|parsed| *parsed.read(cx).parsed_markdown().source() == "Open license")
                .unwrap_or(false)
        });
        assert!(
            !still_present,
            "doc-link tooltip should be cleared once the mouse leaves the link"
        );
    });
}

#[gpui::test]
async fn test_document_link_resolve_on_hover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(true),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            // See LICENSE for detailsˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // See «LICENSE» for details
        "});
    let resolve_data = serde_json::json!({"id": 42});

    let mut document_link_requests = {
        let resolve_data = resolve_data.clone();
        cx.lsp
            .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| {
                let resolve_data = resolve_data.clone();
                async move {
                    Ok(Some(vec![lsp::DocumentLink {
                        range: link_range,
                        target: None,
                        tooltip: None,
                        data: Some(resolve_data),
                    }]))
                }
            })
    };

    let mut resolve_requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkResolve, _, _>(move |req, _| async move {
            Ok(lsp::DocumentLink {
                range: req.range,
                target: Some(lsp::Uri::from_str("https://opensource.org/licenses/MIT").unwrap()),
                tooltip: Some("Resolved tooltip".to_string()),
                data: None,
            })
        });

    cx.run_until_parked();
    document_link_requests.next().await;
    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"
            // See LICˇENSE for details
        "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::none());
    let delay_ms = cx.update(|_, cx| EditorSettings::get_global(cx).hover_popover_delay.0);
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(delay_ms + 100));
    cx.run_until_parked();
    // Hover triggers resolve, not a viewport sweep.
    resolve_requests.next().await;
    cx.run_until_parked();

    cx.update_editor(|editor, _, cx| {
        let tooltip_text = editor
            .hover_state
            .info_popovers
            .iter()
            .find_map(|popover| {
                let parsed = popover.parsed_content.as_ref()?;
                let text = parsed.read(cx).parsed_markdown().source().to_string();
                (text == "Resolved tooltip").then_some(text)
            })
            .expect("resolved doc-link tooltip should appear in info_popovers");
        assert_eq!(tooltip_text, "Resolved tooltip");
    });
}

#[gpui::test]
async fn test_document_link_tooltip_respects_hover_popover_enabled(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    cx.update(|cx| {
        use gpui::BorrowAppContext as _;
        cx.update_global::<settings::SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_enabled = Some(false);
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            document_link_provider: Some(lsp::DocumentLinkOptions {
                resolve_provider: Some(false),
                work_done_progress_options: lsp::WorkDoneProgressOptions::default(),
            }),
            ..lsp::ServerCapabilities::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            // See LICENSE for detailsˇ
        "});

    let link_range = cx.lsp_range(indoc! {"
            // See «LICENSE» for details
        "});

    let mut requests = cx
        .lsp
        .set_request_handler::<lsp::request::DocumentLinkRequest, _, _>(move |_, _| async move {
            Ok(Some(vec![lsp::DocumentLink {
                range: link_range,
                target: Some(lsp::Uri::from_str("https://opensource.org/licenses/MIT").unwrap()),
                tooltip: Some("Open license".to_string()),
                data: None,
            }]))
        });

    cx.run_until_parked();
    requests.next().await;
    cx.run_until_parked();

    let screen_coord = cx.pixel_position(indoc! {"
            // See LICˇENSE for details
        "});
    cx.simulate_mouse_move(screen_coord, None, Modifiers::none());
    cx.background_executor
        .advance_clock(std::time::Duration::from_millis(2000));
    cx.run_until_parked();

    cx.update_editor(|editor, _, _| {
        assert!(
            editor.hover_state.info_popovers.is_empty(),
            "no popovers should appear when hover_popover_enabled is false"
        );
    });
}
