use super::*;
use crate::{
    PointForPosition,
    actions::ConfirmCompletion,
    editor_tests::{handle_completion_request, init_test},
    inlays::inlay_hints::tests::{cached_hint_labels, visible_hint_labels},
    test::editor_lsp_test_context::EditorLspTestContext,
};
use collections::BTreeSet;
use futures::stream::StreamExt;
use gpui::App;
use indoc::indoc;
use markdown::parser::MarkdownEvent;
use multi_buffer::MultiBuffer;
use project::InlayId;
use settings::InlayHintSettingsContent;
use settings::{DelayMs, SettingsStore};
use std::sync::atomic;
use std::sync::atomic::AtomicUsize;
use text::Bias;

fn get_hover_popover_delay(cx: &gpui::TestAppContext) -> u64 {
    cx.read(|cx: &App| -> u64 { EditorSettings::get_global(cx).hover_popover_delay.0 })
}

#[gpui::test]
fn test_hover_markdown_soft_breaks_reflow_per_commonmark(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let cx = cx.add_empty_window();
    // JSDoc / Rust doc comment / Go doc style: single newlines inside a
    // paragraph. Per CommonMark §6.7 these are soft breaks and must render
    // as spaces, producing one reflowing paragraph. See issue #60777.
    let text = concat!("This is a test\n", "for tooltip\n", "reflow");
    let markdown = cx.new(|cx| Markdown::new(text.into(), None, None, cx));
    cx.run_until_parked();

    let rendered = MarkdownElement::rendered_text(markdown, cx, hover_markdown_style);

    // No hard line breaks should appear: the two soft breaks collapse to spaces.
    assert_eq!(
        rendered.matches('\n').count(),
        0,
        "expected no hard line breaks, got {rendered:?}"
    );
    // The whole paragraph reflows onto a single line.
    assert_eq!(rendered, "This is a test for tooltip reflow");
}

#[gpui::test]
fn test_hover_markdown_explicit_hard_breaks_preserved(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let cx = cx.add_empty_window();
    // The spec-correct way for an LSP server to request line preservation
    // is to emit CommonMark hard breaks. PR #54165 also maps `<br>` tags to
    // hard breaks. Both must continue to render as forced line breaks under
    // the default hover style.
    let text = "first line  \nsecond line\\\nthird line";
    let markdown = cx.new(|cx| Markdown::new(text.into(), None, None, cx));
    cx.run_until_parked();

    let rendered = MarkdownElement::rendered_text(markdown, cx, hover_markdown_style);

    // Two explicit hard breaks (two trailing spaces, and a trailing `\`)
    // must render as two newline characters.
    assert_eq!(
        rendered.matches('\n').count(),
        2,
        "expected two hard line breaks, got {rendered:?}"
    );
    let lines: Vec<&str> = rendered.split('\n').collect();
    assert_eq!(lines, ["first line", "second line", "third line"]);
}

impl InfoPopover {
    fn get_rendered_text(&self, cx: &gpui::App) -> String {
        let mut rendered_text = String::new();
        if let Some(parsed_content) = self.parsed_content.clone() {
            let markdown = parsed_content.read(cx);
            let text = markdown.parsed_markdown().source().to_string();
            let data = markdown.parsed_markdown().events();
            let slice = data;

            for (range, event) in slice.iter() {
                match event {
                    MarkdownEvent::SubstitutedText(parsed) => {
                        rendered_text.push_str(parsed.as_str())
                    }
                    MarkdownEvent::Text | MarkdownEvent::Code => {
                        rendered_text.push_str(&text[range.clone()])
                    }
                    _ => {}
                }
            }
        }
        rendered_text
    }
}

#[gpui::test]
async fn test_mouse_hover_info_popover_with_autocomplete_popover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            completion_provider: Some(lsp::CompletionOptions {
                trigger_characters: Some(vec![".".to_string(), ":".to_string()]),
                resolve_provider: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        },
        cx,
    )
    .await;
    let counter = Arc::new(AtomicUsize::new(0));
    // Basic hover delays and then pops without moving the mouse
    cx.set_state(indoc! {"
                oneˇ
                two
                three
                fn test() { println!(); }
            "});

    //prompt autocompletion menu
    cx.simulate_keystroke(".");
    handle_completion_request(
        indoc! {"
                        one.|<>
                        two
                        three
                    "},
        vec!["first_completion", "second_completion"],
        true,
        counter.clone(),
        &mut cx,
    )
    .await;
    cx.condition(|editor, _| editor.context_menu_visible()) // wait until completion menu is visible
        .await;
    assert_eq!(counter.load(atomic::Ordering::Acquire), 1); // 1 completion request

    let hover_point = cx.display_point(indoc! {"
                one.
                two
                three
                fn test() { printˇln!(); }
            "});
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    assert!(!cx.editor(|editor, _window, _cx| editor.hover_state.visible()));

    // After delay, hover should be visible.
    let symbol_range = cx.lsp_range(indoc! {"
                one.
                two
                three
                fn test() { «println!»(); }
            "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    cx.editor(|editor, _window, cx| {
        assert!(editor.hover_state.visible());
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);
        assert_eq!(rendered_text, "some basic docs".to_string())
    });

    // check that the completion menu is still visible and that there still has only been 1 completion request
    cx.editor(|editor, _, _| assert!(editor.context_menu_visible()));
    assert_eq!(counter.load(atomic::Ordering::Acquire), 1);

    //apply a completion and check it was successfully applied
    let _apply_additional_edits = cx.update_editor(|editor, window, cx| {
        editor.context_menu_next(&Default::default(), window, cx);
        editor
            .confirm_completion(&ConfirmCompletion::default(), window, cx)
            .unwrap()
    });
    cx.assert_editor_state(indoc! {"
            one.second_completionˇ
            two
            three
            fn test() { println!(); }
        "});

    // check that the completion menu is no longer visible and that there still has only been 1 completion request
    cx.editor(|editor, _, _| assert!(!editor.context_menu_visible()));
    assert_eq!(counter.load(atomic::Ordering::Acquire), 1);

    //verify the information popover is still visible and unchanged
    cx.editor(|editor, _, cx| {
        assert!(editor.hover_state.visible());
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(rendered_text, "some basic docs".to_string())
    });

    // Mouse moved with no hover response dismisses
    let hover_point = cx.display_point(indoc! {"
                one.second_completionˇ
                two
                three
                fn teˇst() { println!(); }
            "});
    let mut request = cx
        .lsp
        .set_request_handler::<lsp::request::HoverRequest, _, _>(|_, _| async move { Ok(None) });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    request.next().await;

    // verify that the information popover is no longer visible
    cx.editor(|editor, _, _| {
        assert!(!editor.hover_state.visible());
    });
}

#[gpui::test]
async fn test_mouse_hover_info_popover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    // Basic hover delays and then pops without moving the mouse
    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});
    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});

    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    assert!(!cx.editor(|editor, _window, _cx| editor.hover_state.visible()));

    // After delay, hover should be visible.
    let symbol_range = cx.lsp_range(indoc! {"
            fn test() { «println!»(); }
        "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    cx.editor(|editor, _, cx| {
        assert!(editor.hover_state.visible());
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(rendered_text, "some basic docs".to_string())
    });

    // Mouse moved with no hover response dismisses
    let hover_point = cx.display_point(indoc! {"
            fn teˇst() { println!(); }
        "});
    let mut request = cx
        .lsp
        .set_request_handler::<lsp::request::HoverRequest, _, _>(|_, _| async move { Ok(None) });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    request.next().await;
    cx.editor(|editor, _, _| {
        assert!(!editor.hover_state.visible());
    });
}

#[gpui::test]
async fn test_mouse_hover_cancelled_before_delay(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});
    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});

    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx);
        hover_at(editor, None, None, window, cx);
    });

    let request_count = Arc::new(AtomicUsize::new(0));
    cx.set_request_handler::<lsp::request::HoverRequest, _, _>({
        let request_count = request_count.clone();
        move |_, _, _| {
            let request_count = request_count.clone();
            async move {
                request_count.fetch_add(1, atomic::Ordering::Release);
                Ok(Some(lsp::Hover {
                    contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                        kind: lsp::MarkupKind::Markdown,
                        value: "some basic docs".to_string(),
                    }),
                    range: None,
                }))
            }
        }
    });

    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    cx.background_executor.run_until_parked();
    cx.run_until_parked();

    assert_eq!(request_count.load(atomic::Ordering::Acquire), 0);
    cx.editor(|editor, _, _| {
        assert!(!editor.hover_state.visible());
    });
}

#[gpui::test]
async fn test_keyboard_hover_info_popover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    // Hover with keyboard has no delay
    cx.set_state(indoc! {"
            fˇn test() { println!(); }
        "});
    cx.update_editor(|editor, window, cx| hover(editor, &Hover, window, cx));
    let symbol_range = cx.lsp_range(indoc! {"
            «fn» test() { println!(); }
        "});

    cx.editor(|editor, _window, _cx| {
        assert!(!editor.hover_state.visible());

        assert_eq!(
            editor.hover_state.info_popovers.len(),
            0,
            "Expected no hovers but got but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
    });

    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some other basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });

    requests.next().await;
    cx.dispatch_action(Hover);

    cx.condition(|editor, _| editor.hover_state.visible()).await;
    cx.editor(|editor, _, cx| {
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );

        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(rendered_text, "some other basic docs".to_string())
    });
}

#[gpui::test]
async fn test_empty_hovers_filtered(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    // Hover with keyboard has no delay
    cx.set_state(indoc! {"
            fˇn test() { println!(); }
        "});
    cx.update_editor(|editor, window, cx| hover(editor, &Hover, window, cx));
    let symbol_range = cx.lsp_range(indoc! {"
            «fn» test() { println!(); }
        "});
    cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
        Ok(Some(lsp::Hover {
            contents: lsp::HoverContents::Array(vec![
                lsp::MarkedString::String("regular text for hover to show".to_string()),
                lsp::MarkedString::String("".to_string()),
                lsp::MarkedString::LanguageString(lsp::LanguageString {
                    language: "Rust".to_string(),
                    value: "".to_string(),
                }),
            ]),
            range: Some(symbol_range),
        }))
    })
    .next()
    .await;
    cx.dispatch_action(Hover);

    cx.condition(|editor, _| editor.hover_state.visible()).await;
    cx.editor(|editor, _, cx| {
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(
            rendered_text,
            "regular text for hover to show".to_string(),
            "No empty string hovers should be shown"
        );
    });
}

#[gpui::test]
async fn test_oversized_hover_truncated(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fˇn test() { println!(); }
        "});
    cx.update_editor(|editor, window, cx| hover(editor, &Hover, window, cx));
    let symbol_range = cx.lsp_range(indoc! {"
            «fn» test() { println!(); }
        "});

    let oversized_content = "a".repeat(MAX_HOVER_BYTES + 1234);
    cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| {
        let contents = oversized_content.clone();
        async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: contents,
                }),
                range: Some(symbol_range),
            }))
        }
    })
    .next()
    .await;
    cx.dispatch_action(Hover);

    cx.condition(|editor, _| editor.hover_state.visible()).await;
    cx.editor(|editor, _, cx| {
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(
            rendered_text,
            "a".repeat(MAX_HOVER_BYTES - "…".len()) + "…",
            "Oversized hover contents should be truncated before display"
        );
    });
}

#[test]
fn test_truncate_hover_markdown_closes_open_code_fence() {
    let text = "intro\n```rust\nlet aaa = 1;";
    assert_eq!(
        truncate_hover_markdown(text, text.len() - 1 + "…\n```".len()),
        "intro\n```rust\nlet aaa = 1…\n```",
        "Truncating inside a code block should close its fence"
    );

    let text = "~~~~\ncode\nmore code";
    assert_eq!(
        truncate_hover_markdown(text, text.len() - 5 + "…\n~~~~".len()),
        "~~~~\ncode\nmore…\n~~~~",
        "The closing fence should match the opening fence's character and length"
    );

    let text = "```rust\ncode\n```\nafter text";
    assert_eq!(
        truncate_hover_markdown(text, text.len() - 5 + "…".len()),
        "```rust\ncode\n```\nafter…",
        "Truncating after a closed code block should not add a fence"
    );
}

#[test]
fn test_truncate_hover_markdown_respects_char_boundaries() {
    assert_eq!(
        truncate_hover_markdown("€€€€€", 12),
        "€€€…",
        "Three euro signs and the ellipsis fill the budget exactly"
    );
    assert_eq!(
        truncate_hover_markdown("€€€€€", 11),
        "€€…",
        "Truncation should back off to the nearest char boundary"
    );
}

#[test]
fn test_truncate_hover_markdown_never_exceeds_budget() {
    let text = format!("intro\n{}\n{}", "`".repeat(1000), "x".repeat(2000));
    assert_eq!(
        truncate_hover_markdown(&text, 500),
        "intro\n…",
        "A budget landing inside a giant fence run must not emit the run unclosed"
    );
    assert_eq!(
        truncate_hover_markdown(&text, 2000),
        "intro\n…",
        "A block whose closing fence cannot fit must be dropped entirely"
    );
}

#[test]
fn test_truncate_hover_markdown_ellipsis_preserves_fence_lines() {
    let prefix = "intro\n```rust\ncode\n```";
    let text = format!("{prefix}\nmore text past the budget");
    assert_eq!(
        truncate_hover_markdown(&text, prefix.len() + "\n…".len()),
        format!("{prefix}\n…"),
        "An ellipsis appended right after a closing fence would reopen the block"
    );

    let prefix = "body\n```rust";
    let text = format!("{prefix}\ncode past the budget");
    assert_eq!(
        truncate_hover_markdown(&text, prefix.len() + "\n…\n```".len()),
        format!("{prefix}\n…\n```"),
        "An ellipsis appended to an opening fence would join its info string"
    );
}

#[test]
fn test_backtick_fence_with_backtick_info_is_not_a_fence() {
    let text = "```js`x\nnot a code block";
    assert_eq!(
        truncate_hover_markdown(text, text.len() - 6 + "…".len()),
        "```js`x\nnot a code…",
        "A backtick fence with a backtick in its info string is paragraph text"
    );
}

#[test]
fn test_truncation_does_not_forge_fences_from_partial_lines() {
    let text = "```js`x\nnot a code block";
    assert_eq!(
        truncate_hover_markdown(text, "```js".len() + "…".len()),
        "…",
        "Cutting \"```js`x\" down to \"```js\" would forge a fence out of paragraph text"
    );

    let text = "intro\n```rustacean\ncode";
    assert_eq!(
        truncate_hover_markdown(text, "intro\n```rust".len() + "…".len()),
        "intro\n…",
        "A fence with a cut-off info string would open a block the original does not have"
    );

    let text = "intro\n```rust\ncode\n``` and more text";
    assert_eq!(
        truncate_hover_markdown(text, "intro\n```rust\ncode\n```".len() + "\n…".len()),
        "intro\n```rust\ncode\n…\n```",
        "\"``` and more text\" does not close the block, so the cut must stay inside it"
    );
}

#[test]
fn test_hover_blocks_share_byte_budget() {
    let blocks = [
        HoverBlock {
            text: "a".repeat(MAX_HOVER_BYTES - 20),
            kind: HoverBlockKind::Markdown,
        },
        HoverBlock {
            text: "b".repeat(100),
            kind: HoverBlockKind::Markdown,
        },
        HoverBlock {
            text: "never shown".to_owned(),
            kind: HoverBlockKind::Markdown,
        },
    ];
    let second_block_budget = 20 - "\n\n…".len() - "\n\n".len();
    let combined = combine_hover_blocks(&blocks);
    assert_eq!(
        combined,
        format!(
            "{}\n\n{}…\n\n…",
            "a".repeat(MAX_HOVER_BYTES - 20),
            "b".repeat(second_block_budget - "…".len())
        ),
        "The byte budget applies to the hover as a whole, and dropping the last block must leave a marker"
    );
    assert_eq!(
        combined.len(),
        MAX_HOVER_BYTES,
        "The truncated hover must use the whole byte budget"
    );
}

#[test]
fn test_dropped_hover_blocks_leave_ellipsis() {
    let blocks = [
        HoverBlock {
            text: "a".repeat(MAX_HOVER_BYTES - "\n\n…".len()),
            kind: HoverBlockKind::Markdown,
        },
        HoverBlock {
            text: "never shown".to_owned(),
            kind: HoverBlockKind::Markdown,
        },
    ];
    let combined = combine_hover_blocks(&blocks);
    assert_eq!(
        combined,
        format!("{}\n\n…", "a".repeat(MAX_HOVER_BYTES - "\n\n…".len())),
        "Blocks dropped after an exactly fitting block must leave a truncation indicator"
    );
    assert_eq!(
        combined.len(),
        MAX_HOVER_BYTES,
        "The dropped-blocks indicator must fit within the byte budget"
    );
}

#[test]
fn test_whitespace_hover_blocks_are_skipped() {
    let mut blocks = vec![HoverBlock {
        text: "a".repeat(MAX_HOVER_BYTES - 6),
        kind: HoverBlockKind::Markdown,
    }];
    blocks.extend((0..100).map(|_| HoverBlock {
        text: " ".to_owned(),
        kind: HoverBlockKind::Markdown,
    }));
    blocks.push(HoverBlock {
        text: "bbb".to_owned(),
        kind: HoverBlockKind::Markdown,
    });
    let combined = combine_hover_blocks(&blocks);
    assert_eq!(
        combined,
        format!("{}\n\nbbb", "a".repeat(MAX_HOVER_BYTES - 6)),
        "Whitespace-only blocks must not emit separators or consume the byte budget"
    );
}

#[test]
fn test_unaffordable_code_fence_overhead_drops_the_block() {
    let blocks = [
        HoverBlock {
            text: "a".repeat(MAX_HOVER_BYTES - 6),
            kind: HoverBlockKind::Markdown,
        },
        HoverBlock {
            text: "let x = 1;".to_owned(),
            kind: HoverBlockKind::Code {
                language: "rust".to_owned(),
            },
        },
    ];
    let combined = combine_hover_blocks(&blocks);
    assert_eq!(
        combined,
        format!("{}\n\n…", "a".repeat(MAX_HOVER_BYTES - 6)),
        "A code block whose fence overhead does not fit must be dropped, not overflow the budget"
    );
}

#[test]
fn test_dropping_the_last_block_stays_within_the_budget() {
    let blocks = [
        HoverBlock {
            text: "a".repeat(MAX_HOVER_BYTES - 2),
            kind: HoverBlockKind::Markdown,
        },
        HoverBlock {
            text: "bbb".to_owned(),
            kind: HoverBlockKind::Markdown,
        },
    ];
    let combined = combine_hover_blocks(&blocks);
    assert_eq!(
        combined,
        format!("{}…\n\n…", "a".repeat(MAX_HOVER_BYTES - 8)),
        "Reserving the dropped-blocks marker must keep the total within the budget"
    );
    assert_eq!(combined.len(), MAX_HOVER_BYTES);
}

#[test]
fn test_code_hover_budget_includes_fence_overhead() {
    let blocks = [HoverBlock {
        text: "x".repeat(MAX_HOVER_BYTES),
        kind: HoverBlockKind::Code {
            language: "rust".to_owned(),
        },
    }];
    let overhead = "```rust\n".len() + "…\n```".len();
    assert_eq!(
        combine_hover_blocks(&blocks),
        format!("```rust\n{}…\n```", "x".repeat(MAX_HOVER_BYTES - overhead)),
        "The fence markup must be counted against the byte budget"
    );
}

#[test]
fn test_truncation_does_not_split_fence_runs() {
    let text = "text\n`````\ncode";
    assert_eq!(
        truncate_hover_markdown(text, 10),
        "text\n…",
        "Cutting a ````` run down to ``` would forge a fence the original does not have"
    );
    assert_eq!(
        truncate_hover_markdown(text, 10 + "\n…\n`````".len()),
        "text\n`````\n…\n`````",
        "A cut right after a full fence run keeps the fence and closes it"
    );
}

#[test]
fn test_tab_indented_fence_is_content() {
    let text = "```rust\ncode\n\t```\nmore code";
    assert_eq!(
        truncate_hover_markdown(text, text.len() - 5 + "…\n```".len()),
        "```rust\ncode\n\t```\nmore…\n```",
        "A tab-indented fence is indented too far to close the block"
    );
}

#[test]
fn test_code_hover_language_is_sanitized() {
    let blocks = [HoverBlock {
        text: "let x = 1;".to_owned(),
        kind: HoverBlockKind::Code {
            language: "ru`st\n".to_owned(),
        },
    }];
    assert_eq!(
        combine_hover_blocks(&blocks),
        "```rust\nlet x = 1;\n```",
        "Backticks and newlines in the language id would break the fence line"
    );
}

#[test]
fn test_wrapping_code_fence_outgrows_content_backticks() {
    assert_eq!(wrapping_code_fence("let a = 1;"), "```");
    assert_eq!(wrapping_code_fence("let a = \"``\";"), "```");
    assert_eq!(wrapping_code_fence("docs with ``` inside"), "````");
    assert_eq!(wrapping_code_fence("````"), "`````");
}

#[gpui::test]
async fn test_line_ends_trimmed(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    // Hover with keyboard has no delay
    cx.set_state(indoc! {"
            fˇn test() { println!(); }
        "});
    cx.update_editor(|editor, window, cx| hover(editor, &Hover, window, cx));
    let symbol_range = cx.lsp_range(indoc! {"
            «fn» test() { println!(); }
        "});

    let code_str = "\nlet hovered_point: Vector2F // size = 8, align = 0x4\n";
    let markdown_string = format!("\n```rust\n{code_str}```");

    let closure_markdown_string = markdown_string.clone();
    cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| {
        let future_markdown_string = closure_markdown_string.clone();
        async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: future_markdown_string,
                }),
                range: Some(symbol_range),
            }))
        }
    })
    .next()
    .await;

    cx.dispatch_action(Hover);

    cx.condition(|editor, _| editor.hover_state.visible()).await;
    cx.editor(|editor, _, cx| {
        assert_eq!(
            editor.hover_state.info_popovers.len(),
            1,
            "Expected exactly one hover but got: {:?}",
            editor.hover_state.info_popovers.len()
        );
        let rendered_text = editor
            .hover_state
            .info_popovers
            .first()
            .unwrap()
            .get_rendered_text(cx);

        assert_eq!(
            rendered_text, code_str,
            "Should not have extra line breaks at end of rendered hover"
        );
    });
}

#[gpui::test]
// https://github.com/zed-industries/zed/issues/15498
async fn test_info_hover_with_hrs(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn fuˇnc(abc def: i32) -> u32 {
            }
        "});

    cx.lsp
        .set_request_handler::<lsp::request::HoverRequest, _, _>({
            |_, _| async move {
                Ok(Some(lsp::Hover {
                    contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                        kind: lsp::MarkupKind::Markdown,
                        value: indoc!(
                            r#"
                    ### function `errands_data_read`

                    ---
                    → `char *`
                    Function to read a file into a string

                    ---
                    ```cpp
                    static char *errands_data_read()
                    ```
                    "#
                        )
                        .to_string(),
                    }),
                    range: None,
                }))
            }
        });
    cx.update_editor(|editor, window, cx| hover(editor, &Default::default(), window, cx));
    cx.run_until_parked();

    cx.update_editor(|editor, _, cx| {
        let popover = editor.hover_state.info_popovers.first().unwrap();
        let content = popover.get_rendered_text(cx);

        assert!(content.contains("Function to read a file"));
    });
}

#[gpui::test]
async fn test_hover_inlay_label_parts(cx: &mut gpui::TestAppContext) {
    init_test(cx, |settings| {
        settings.defaults.inlay_hints = Some(InlayHintSettingsContent {
            show_value_hints: Some(true),
            enabled: Some(true),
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
            inlay_hint_provider: Some(lsp::OneOf::Right(
                lsp::InlayHintServerCapabilities::Options(lsp::InlayHintOptions {
                    resolve_provider: Some(true),
                    ..Default::default()
                }),
            )),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            struct TestStruct;

            // ==================

            struct TestNewType<T>(T);

            fn main() {
                let variableˇ = TestNewType(TestStruct);
            }
        "});

    let hint_start_offset = cx.ranges(indoc! {"
            struct TestStruct;

            // ==================

            struct TestNewType<T>(T);

            fn main() {
                let variableˇ = TestNewType(TestStruct);
            }
        "})[0]
        .start;
    let hint_position = cx.to_lsp(MultiBufferOffset(hint_start_offset));
    let new_type_target_range = cx.lsp_range(indoc! {"
            struct TestStruct;

            // ==================

            struct «TestNewType»<T>(T);

            fn main() {
                let variable = TestNewType(TestStruct);
            }
        "});
    let struct_target_range = cx.lsp_range(indoc! {"
            struct «TestStruct»;

            // ==================

            struct TestNewType<T>(T);

            fn main() {
                let variable = TestNewType(TestStruct);
            }
        "});

    let uri = cx.buffer_lsp_url.clone();
    let new_type_label = "TestNewType";
    let struct_label = "TestStruct";
    let entire_hint_label = ": TestNewType<TestStruct>";
    let closure_uri = uri.clone();
    cx.lsp
        .set_request_handler::<lsp::request::InlayHintRequest, _, _>(move |params, _| {
            let task_uri = closure_uri.clone();
            async move {
                assert_eq!(params.text_document.uri, task_uri);
                Ok(Some(vec![lsp::InlayHint {
                    position: hint_position,
                    label: lsp::InlayHintLabel::LabelParts(vec![lsp::InlayHintLabelPart {
                        value: entire_hint_label.to_string(),
                        ..Default::default()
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
    cx.update_editor(|editor, _, cx| {
        let expected_layers = vec![entire_hint_label.to_string()];
        assert_eq!(expected_layers, cached_hint_labels(editor, cx));
        assert_eq!(expected_layers, visible_hint_labels(editor, cx));
    });

    let inlay_range = cx
        .ranges(indoc! {"
                struct TestStruct;

                // ==================

                struct TestNewType<T>(T);

                fn main() {
                    let variable« »= TestNewType(TestStruct);
                }
        "})
        .first()
        .cloned()
        .unwrap();
    let new_type_hint_part_hover_position = cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let previous_valid = MultiBufferOffset(inlay_range.start).to_display_point(&snapshot);
        let next_valid = MultiBufferOffset(inlay_range.end).to_display_point(&snapshot);
        assert_eq!(previous_valid.row(), next_valid.row());
        assert!(previous_valid.column() < next_valid.column());
        let exact_unclipped = DisplayPoint::new(
            previous_valid.row(),
            previous_valid.column()
                + (entire_hint_label.find(new_type_label).unwrap() + new_type_label.len() / 2)
                    as u32,
        );
        PointForPosition {
            previous_valid,
            next_valid,
            nearest_valid: previous_valid,
            exact_unclipped,
            column_overshoot_after_line_end: 0,
        }
    });
    cx.update_editor(|editor, window, cx| {
        editor.update_inlay_link_and_hover_points(
            &editor.snapshot(window, cx),
            new_type_hint_part_hover_position,
            None,
            true,
            false,
            window,
            cx,
        );
    });

    let resolve_closure_uri = uri.clone();
    cx.lsp
        .set_request_handler::<lsp::request::InlayHintResolveRequest, _, _>(
            move |mut hint_to_resolve, _| {
                let mut resolved_hint_positions = BTreeSet::new();
                let task_uri = resolve_closure_uri.clone();
                async move {
                    let inserted = resolved_hint_positions.insert(hint_to_resolve.position);
                    assert!(inserted, "Hint {hint_to_resolve:?} was resolved twice");

                    // `: TestNewType<TestStruct>`
                    hint_to_resolve.label = lsp::InlayHintLabel::LabelParts(vec![
                        lsp::InlayHintLabelPart {
                            value: ": ".to_string(),
                            ..Default::default()
                        },
                        lsp::InlayHintLabelPart {
                            value: new_type_label.to_string(),
                            location: Some(lsp::Location {
                                uri: task_uri.clone(),
                                range: new_type_target_range,
                            }),
                            tooltip: Some(lsp::InlayHintLabelPartTooltip::String(format!(
                                "A tooltip for `{new_type_label}`"
                            ))),
                            ..Default::default()
                        },
                        lsp::InlayHintLabelPart {
                            value: "<".to_string(),
                            ..Default::default()
                        },
                        lsp::InlayHintLabelPart {
                            value: struct_label.to_string(),
                            location: Some(lsp::Location {
                                uri: task_uri,
                                range: struct_target_range,
                            }),
                            tooltip: Some(lsp::InlayHintLabelPartTooltip::MarkupContent(
                                lsp::MarkupContent {
                                    kind: lsp::MarkupKind::Markdown,
                                    value: format!("A tooltip for `{struct_label}`"),
                                },
                            )),
                            ..Default::default()
                        },
                        lsp::InlayHintLabelPart {
                            value: ">".to_string(),
                            ..Default::default()
                        },
                    ]);

                    Ok(hint_to_resolve)
                }
            },
        )
        .next()
        .await;
    cx.background_executor.run_until_parked();

    cx.update_editor(|editor, window, cx| {
        editor.update_inlay_link_and_hover_points(
            &editor.snapshot(window, cx),
            new_type_hint_part_hover_position,
            None,
            true,
            false,
            window,
            cx,
        );
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    cx.background_executor.run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let hover_state = &editor.hover_state;
        assert!(hover_state.diagnostic_popover.is_none() && hover_state.info_popovers.len() == 1);
        let popover = hover_state.info_popovers.first().unwrap();
        let buffer_snapshot = editor.buffer().update(cx, |buffer, cx| buffer.snapshot(cx));
        assert_eq!(
            popover.symbol_range,
            RangeInEditor::Inlay(InlayHighlight {
                inlay: InlayId::Hint(0),
                inlay_position: buffer_snapshot.anchor_after(MultiBufferOffset(inlay_range.start)),
                range: ": ".len()..": ".len() + new_type_label.len(),
            }),
            "Popover range should match the new type label part"
        );
        assert_eq!(
            popover.get_rendered_text(cx),
            format!("A tooltip for {new_type_label}"),
        );
    });

    let struct_hint_part_hover_position = cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let previous_valid = MultiBufferOffset(inlay_range.start).to_display_point(&snapshot);
        let next_valid = MultiBufferOffset(inlay_range.end).to_display_point(&snapshot);
        assert_eq!(previous_valid.row(), next_valid.row());
        assert!(previous_valid.column() < next_valid.column());
        let exact_unclipped = DisplayPoint::new(
            previous_valid.row(),
            previous_valid.column()
                + (entire_hint_label.find(struct_label).unwrap() + struct_label.len() / 2) as u32,
        );
        PointForPosition {
            previous_valid,
            next_valid,
            nearest_valid: previous_valid,
            exact_unclipped,
            column_overshoot_after_line_end: 0,
        }
    });
    cx.update_editor(|editor, window, cx| {
        editor.update_inlay_link_and_hover_points(
            &editor.snapshot(window, cx),
            struct_hint_part_hover_position,
            None,
            true,
            false,
            window,
            cx,
        );
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    cx.background_executor.run_until_parked();
    cx.update_editor(|editor, _, cx| {
        let hover_state = &editor.hover_state;
        assert!(hover_state.diagnostic_popover.is_none() && hover_state.info_popovers.len() == 1);
        let popover = hover_state.info_popovers.first().unwrap();
        let buffer_snapshot = editor.buffer().update(cx, |buffer, cx| buffer.snapshot(cx));
        assert_eq!(
            popover.symbol_range,
            RangeInEditor::Inlay(InlayHighlight {
                inlay: InlayId::Hint(0),
                inlay_position: buffer_snapshot.anchor_after(MultiBufferOffset(inlay_range.start)),
                range: ": ".len() + new_type_label.len() + "<".len()
                    ..": ".len() + new_type_label.len() + "<".len() + struct_label.len(),
            }),
            "Popover range should match the struct label part"
        );
        assert_eq!(
            popover.get_rendered_text(cx),
            format!("A tooltip for {struct_label}"),
            "Rendered markdown element should remove backticks from text"
        );
    });
}

#[test]
fn test_find_hovered_hint_part_with_multibyte_characters() {
    use crate::display_map::InlayOffset;
    use multi_buffer::MultiBufferOffset;
    use project::InlayHintLabelPart;

    // Test with multi-byte UTF-8 character "→" (3 bytes, 1 character)
    let label = "→ app/Livewire/UserProfile.php";
    let label_parts = vec![InlayHintLabelPart {
        value: label.to_string(),
        tooltip: None,
        location: None,
        command: None,
    }];

    let hint_start = InlayOffset(MultiBufferOffset(100));

    // Verify the label has more bytes than characters (due to "→")
    assert_eq!(label.len(), 32); // bytes
    assert_eq!(label.chars().count(), 30); // characters

    // Test hovering at the last byte (should find the part)
    let last_byte_offset = InlayOffset(MultiBufferOffset(100 + label.len() - 1));
    let result = find_hovered_hint_part(label_parts.clone(), hint_start, last_byte_offset);
    assert!(
        result.is_some(),
        "Should find part when hovering at last byte"
    );
    let (part, range) = result.unwrap();
    assert_eq!(part.value, label);
    assert_eq!(range.start, hint_start);
    assert_eq!(range.end, InlayOffset(MultiBufferOffset(100 + label.len())));

    // Test hovering at the first byte of "→" (byte 0)
    let first_byte_offset = InlayOffset(MultiBufferOffset(100));
    let result = find_hovered_hint_part(label_parts.clone(), hint_start, first_byte_offset);
    assert!(
        result.is_some(),
        "Should find part when hovering at first byte"
    );

    // Test hovering in the middle of "→" (byte 1, still part of the arrow character)
    let mid_arrow_offset = InlayOffset(MultiBufferOffset(101));
    let result = find_hovered_hint_part(label_parts, hint_start, mid_arrow_offset);
    assert!(
        result.is_some(),
        "Should find part when hovering in middle of multi-byte char"
    );

    // Test with multiple parts containing multi-byte characters
    // Part ranges are [start, end) - start inclusive, end exclusive
    // "→ " occupies bytes [0, 4), "path" occupies bytes [4, 8)
    let parts = vec![
        InlayHintLabelPart {
            value: "→ ".to_string(), // 4 bytes (3 + 1)
            tooltip: None,
            location: None,
            command: None,
        },
        InlayHintLabelPart {
            value: "path".to_string(), // 4 bytes
            tooltip: None,
            location: None,
            command: None,
        },
    ];

    // Hover at byte 3 (last byte of "→ ", the space character)
    let arrow_last_byte = InlayOffset(MultiBufferOffset(100 + 3));
    let result = find_hovered_hint_part(parts.clone(), hint_start, arrow_last_byte);
    assert!(result.is_some(), "Should find first part at its last byte");
    let (part, range) = result.unwrap();
    assert_eq!(part.value, "→ ");
    assert_eq!(
        range,
        InlayOffset(MultiBufferOffset(100))..InlayOffset(MultiBufferOffset(104))
    );

    // Hover at byte 4 (first byte of "path", at the boundary)
    let path_start_offset = InlayOffset(MultiBufferOffset(100 + 4));
    let result = find_hovered_hint_part(parts.clone(), hint_start, path_start_offset);
    assert!(result.is_some(), "Should find second part at boundary");
    let (part, _) = result.unwrap();
    assert_eq!(part.value, "path");

    // Hover at byte 7 (last byte of "path")
    let path_end_offset = InlayOffset(MultiBufferOffset(100 + 7));
    let result = find_hovered_hint_part(parts, hint_start, path_end_offset);
    assert!(result.is_some(), "Should find second part at last byte");
    let (part, range) = result.unwrap();
    assert_eq!(part.value, "path");
    assert_eq!(
        range,
        InlayOffset(MultiBufferOffset(104))..InlayOffset(MultiBufferOffset(108))
    );
}

#[gpui::test]
async fn test_hover_popover_hiding_delay(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let custom_delay_ms = 500u64;
    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_sticky = Some(true);
                settings.editor.hover_popover_hiding_delay = Some(DelayMs(custom_delay_ms));
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});

    // Trigger hover on a symbol
    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});
    let symbol_range = cx.lsp_range(indoc! {"
            fn test() { «println!»(); }
        "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    // Hover should be visible
    cx.editor(|editor, _, _| {
        assert!(editor.hover_state.visible());
    });

    // Move mouse away (hover_at with None anchor triggers the hiding delay)
    cx.update_editor(|editor, window, cx| hover_at(editor, None, None, window, cx));

    // Popover should still be visible before the custom hiding delay expires
    cx.background_executor
        .advance_clock(Duration::from_millis(custom_delay_ms - 100));
    cx.editor(|editor, _, _| {
        assert!(
            editor.hover_state.visible(),
            "Popover should remain visible before the hiding delay expires"
        );
    });

    // After the full custom delay, the popover should be hidden
    cx.background_executor
        .advance_clock(Duration::from_millis(200));
    cx.editor(|editor, _, _| {
        assert!(
            !editor.hover_state.visible(),
            "Popover should be hidden after the hiding delay expires"
        );
    });
}

#[gpui::test]
async fn test_hover_popover_sticky_disabled(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_sticky = Some(false);
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});

    // Trigger hover on a symbol
    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});
    let symbol_range = cx.lsp_range(indoc! {"
            fn test() { «println!»(); }
        "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    // Hover should be visible
    cx.editor(|editor, _, _| {
        assert!(editor.hover_state.visible());
    });

    // Move mouse away — with sticky disabled, hide immediately
    cx.update_editor(|editor, window, cx| hover_at(editor, None, None, window, cx));

    // Popover should be hidden immediately without any delay
    cx.editor(|editor, _, _| {
        assert!(
            !editor.hover_state.visible(),
            "Popover should be hidden immediately when sticky is disabled"
        );
    });
}

#[gpui::test]
async fn test_hover_popover_hiding_delay_restarts_when_mouse_gets_closer(
    cx: &mut gpui::TestAppContext,
) {
    init_test(cx, |_| {});

    let custom_delay_ms = 600u64;
    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_sticky = Some(true);
                settings.editor.hover_popover_hiding_delay = Some(DelayMs(custom_delay_ms));
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});

    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});
    let symbol_range = cx.lsp_range(indoc! {"
            fn test() { «println!»(); }
        "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    cx.editor(|editor, _, _| {
        assert!(editor.hover_state.visible());
    });

    cx.update_editor(|editor, _, _| {
        let popover = editor.hover_state.info_popovers.first().unwrap();
        popover.last_bounds.set(Some(Bounds {
            origin: gpui::Point {
                x: px(100.0),
                y: px(100.0),
            },
            size: Size {
                width: px(100.0),
                height: px(60.0),
            },
        }));
    });

    let far_point = gpui::Point {
        x: px(260.0),
        y: px(130.0),
    };
    cx.update_editor(|editor, window, cx| hover_at(editor, None, Some(far_point), window, cx));

    cx.background_executor
        .advance_clock(Duration::from_millis(400));
    cx.background_executor.run_until_parked();

    let closer_point = gpui::Point {
        x: px(220.0),
        y: px(130.0),
    };
    cx.update_editor(|editor, window, cx| hover_at(editor, None, Some(closer_point), window, cx));

    cx.background_executor
        .advance_clock(Duration::from_millis(250));
    cx.background_executor.run_until_parked();

    cx.editor(|editor, _, _| {
        assert!(
            editor.hover_state.visible(),
            "Popover should remain visible because moving closer restarts the hiding timer"
        );
    });

    cx.background_executor
        .advance_clock(Duration::from_millis(350));
    cx.background_executor.run_until_parked();

    cx.editor(|editor, _, _| {
        assert!(
            !editor.hover_state.visible(),
            "Popover should hide after the restarted hiding timer expires"
        );
    });
}

#[gpui::test]
async fn test_hover_popover_cancel_hide_on_rehover(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    let custom_delay_ms = 500u64;
    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_sticky = Some(true);
                settings.editor.hover_popover_hiding_delay = Some(DelayMs(custom_delay_ms));
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});

    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});
    let symbol_range = cx.lsp_range(indoc! {"
            fn test() { «println!»(); }
        "});
    let mut requests =
        cx.set_request_handler::<lsp::request::HoverRequest, _, _>(move |_, _, _| async move {
            Ok(Some(lsp::Hover {
                contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                    kind: lsp::MarkupKind::Markdown,
                    value: "some basic docs".to_string(),
                }),
                range: Some(symbol_range),
            }))
        });
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(get_hover_popover_delay(&cx) + 100));
    requests.next().await;

    cx.editor(|editor, _, _| {
        assert!(editor.hover_state.visible());
    });

    // Move mouse away — starts the 500ms hide timer
    cx.update_editor(|editor, window, cx| hover_at(editor, None, None, window, cx));

    cx.background_executor
        .advance_clock(Duration::from_millis(300));
    cx.background_executor.run_until_parked();
    cx.editor(|editor, _, _| {
        assert!(
            editor.hover_state.visible(),
            "Popover should still be visible before hiding delay expires"
        );
    });

    // Move back to the symbol — should cancel the hiding timer
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });

    // Advance past the original deadline — popover should still be visible
    // because re-hovering cleared the hiding_delay_task
    cx.background_executor
        .advance_clock(Duration::from_millis(300));
    cx.background_executor.run_until_parked();
    cx.editor(|editor, _, _| {
        assert!(
            editor.hover_state.visible(),
            "Popover should remain visible after re-hovering the symbol"
        );
        assert!(
            editor.hover_state.hiding_delay_task.is_none(),
            "Hiding delay task should have been cleared by re-hover"
        );
    });

    // Move away again — starts a fresh 500ms timer
    cx.update_editor(|editor, window, cx| hover_at(editor, None, None, window, cx));

    cx.background_executor
        .advance_clock(Duration::from_millis(custom_delay_ms + 100));
    cx.background_executor.run_until_parked();
    cx.editor(|editor, _, _| {
        assert!(
            !editor.hover_state.visible(),
            "Popover should hide after the new hiding timer expires"
        );
    });
}

#[gpui::test]
async fn test_hover_popover_enabled_false_ignores_sticky(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});

    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.editor.hover_popover_enabled = Some(false);
                settings.editor.hover_popover_sticky = Some(true);
                settings.editor.hover_popover_hiding_delay = Some(DelayMs(500));
            });
        });
    });

    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    cx.set_state(indoc! {"
            fn ˇtest() { println!(); }
        "});

    let hover_point = cx.display_point(indoc! {"
            fn test() { printˇln!(); }
        "});

    // Trigger hover_at — should be gated by hover_popover_enabled=false
    cx.update_editor(|editor, window, cx| {
        let snapshot = editor.snapshot(window, cx);
        let anchor = snapshot
            .buffer_snapshot()
            .anchor_before(hover_point.to_offset(&snapshot, Bias::Left));
        hover_at(editor, Some(anchor), None, window, cx)
    });

    // No need to advance clock or wait for LSP — the gate should prevent any work
    cx.editor(|editor, _, _| {
        assert!(
            !editor.hover_state.visible(),
            "Popover should not appear when hover_popover_enabled is false"
        );
        assert!(
            editor.hover_state.info_task.is_none(),
            "No hover info task should be scheduled when hover is disabled"
        );
    });
}

async fn plain_text_lsp_context(cx: &mut gpui::TestAppContext) -> EditorLspTestContext {
    let plain_text_lang = language::Language::new(
        language::LanguageConfig {
            name: "Plain Text".into(),
            matcher: language::LanguageMatcher {
                path_suffixes: vec!["txt".into()],
                ..Default::default()
            }
            .into(),
            ..Default::default()
        },
        None,
    );

    EditorLspTestContext::new(
        plain_text_lang,
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await
}

fn handle_hover_requests(
    cx: &mut EditorLspTestContext,
    respond: impl Fn(lsp::Position) -> (&'static str, Option<lsp::Range>) + Send + 'static,
) -> Arc<AtomicUsize> {
    let request_count = Arc::new(AtomicUsize::new(0));
    cx.set_request_handler::<lsp::request::HoverRequest, _, _>({
        let request_count = request_count.clone();
        move |_, params, _| {
            request_count.fetch_add(1, atomic::Ordering::AcqRel);
            let (value, range) = respond(params.text_document_position_params.position);
            async move {
                Ok(Some(lsp::Hover {
                    contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                        kind: lsp::MarkupKind::Markdown,
                        value: value.to_string(),
                    }),
                    range,
                }))
            }
        }
    });
    request_count
}

fn assert_hovers(
    cx: &mut EditorLspTestContext,
    request_count: &AtomicUsize,
    cases: &[(&str, Range<usize>, &str, usize)],
) {
    for (marked_text, range, text, expected_requests) in cases {
        let display_point = cx.display_point(marked_text);
        let refresh_expected = *expected_requests > request_count.load(atomic::Ordering::Acquire);
        cx.update_editor(|editor, window, cx| {
            let snapshot = editor.snapshot(window, cx);
            let anchor = snapshot
                .buffer_snapshot()
                .anchor_before(display_point.to_offset(&snapshot, Bias::Left));
            hover_at(editor, Some(anchor), None, window, cx);
            if refresh_expected {
                assert!(
                    !editor.hover_state.visible(),
                    "previous hover should be hidden immediately at {marked_text}"
                );
            }
        });
        let delay = get_hover_popover_delay(cx);
        cx.background_executor
            .advance_clock(Duration::from_millis(delay + 100));
        cx.run_until_parked();

        let symbol = cx.editor(|editor, window, cx| {
            assert!(editor.hover_state.visible(), "hover at {marked_text}");
            let popover = editor.hover_state.info_popovers.first().unwrap();
            let snapshot = editor.snapshot(window, cx);
            let symbol_range = popover
                .symbol_range
                .as_text_range()
                .unwrap()
                .to_offset(&snapshot.buffer_snapshot());
            (
                symbol_range.start.0..symbol_range.end.0,
                popover.get_rendered_text(cx),
            )
        });
        assert_eq!(
            symbol,
            (range.clone(), text.to_string()),
            "hover at {marked_text}"
        );
        assert_eq!(
            request_count.load(atomic::Ordering::Acquire),
            *expected_requests,
            "hover at {marked_text}"
        );
    }
}

#[gpui::test]
async fn test_hover_without_usable_range_falls_back_to_word(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;
    cx.set_state("hello foˇobar world");
    let zero_width_range = cx.lsp_range("hello fo«»obar world");

    for lsp_range in [Some(zero_width_range), None] {
        let request_count = handle_hover_requests(&mut cx, move |_| ("docs", lsp_range));
        assert_hovers(
            &mut cx,
            &request_count,
            &[
                ("hello fˇoobar world", 6..12, "docs", 1),
                ("hello foobˇar world", 6..12, "docs", 1),
                ("hello foobarˇ world", 6..12, "docs", 1),
                ("hello foobar ˇworld", 13..18, "docs", 2),
            ],
        );
    }
}

#[gpui::test]
async fn test_fallback_hover_refreshes_at_token_boundaries(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;
    cx.set_state("fˇoo+=bar");
    let zero_width_range = cx.lsp_range("foo«»+=bar");

    let request_count = handle_hover_requests(&mut cx, move |position| match position.character {
        0..=2 => ("foo docs", None),
        3..=4 => ("operator docs", Some(zero_width_range)),
        _ => ("bar docs", None),
    });
    assert_hovers(
        &mut cx,
        &request_count,
        &[
            ("fˇoo+=bar", 0..3, "foo docs", 1),
            ("fooˇ+=bar", 3..3, "operator docs", 2),
            ("foo+ˇ=bar", 4..4, "operator docs", 3),
            ("foo+=ˇbar", 5..8, "bar docs", 4),
            ("fˇoo+=bar", 0..3, "foo docs", 5),
        ],
    );
}

#[gpui::test]
async fn test_fallback_hover_does_not_merge_punctuation(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;
    cx.set_state("foo()ˇ+bar");

    for zero_width_range in [false, true] {
        let request_count = handle_hover_requests(&mut cx, move |position| {
            let text = match position.character {
                3 => "open docs",
                4 => "close docs",
                5 => "plus docs",
                _ => "word docs",
            };
            let range = zero_width_range.then(|| lsp::Range::new(position, position));
            (text, range)
        });
        assert_hovers(
            &mut cx,
            &request_count,
            &[
                ("foo()ˇ+bar", 5..5, "plus docs", 1),
                ("foo(ˇ)+bar", 4..4, "close docs", 2),
                ("fooˇ()+bar", 3..3, "open docs", 3),
                ("fˇoo()+bar", 0..3, "word docs", 4),
            ],
        );
    }
}

#[gpui::test]
async fn test_fallback_hover_refreshes_after_external_edits(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;

    for (initial, initial_range, edit_range, replacement, edited, edited_range) in [
        ("fˇoo ", 0..3, 3..3, " bar", "foo ˇbar ", 4..7),
        (" fˇoo", 1..4, 1..1, "bar ", " ˇbar foo", 1..4),
        ("foo bˇar ", 4..7, 3..4, "", "foobarˇ ", 0..6),
        ("fooˇ+ ", 3..3, 3..4, "", "fooˇ ", 0..3),
    ] {
        cx.set_state(initial);
        let request_count = handle_hover_requests(&mut cx, |_| ("docs", None));
        assert_hovers(
            &mut cx,
            &request_count,
            &[(initial, initial_range, "docs", 1)],
        );

        cx.update_buffer(|buffer, cx| {
            buffer.edit([(edit_range, replacement)], None, cx);
        });
        assert_hovers(
            &mut cx,
            &request_count,
            &[(edited, edited_range, "docs", 2)],
        );
    }
}

#[gpui::test]
async fn test_fallback_hover_refreshes_after_language_change(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;
    cx.set_state("fooˇ# ");
    let request_count = handle_hover_requests(&mut cx, |_| ("docs", None));
    assert_hovers(&mut cx, &request_count, &[("fooˇ# ", 3..3, "docs", 1)]);

    cx.update_buffer(|buffer, cx| {
        let mut config = buffer
            .language()
            .expect("test buffer has a language")
            .config()
            .clone();
        config.word_characters.insert('#');
        buffer.set_language(Some(Arc::new(Language::new(config, None))), cx);
    });
    assert_hovers(&mut cx, &request_count, &[("fooˇ# ", 0..4, "docs", 2)]);
}

#[gpui::test]
async fn test_syntax_hover_refreshes_at_token_boundaries(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;
    cx.set_state("fn main(){fˇoo+=bar;}");

    let request_count = handle_hover_requests(&mut cx, |position| match position.character {
        10..=12 => ("foo docs", Some(lsp::Range::new(position, position))),
        13..=14 => ("operator docs", None),
        15..=17 => ("bar docs", Some(lsp::Range::new(position, position))),
        18 => ("semicolon docs", None),
        _ => ("brace docs", None),
    });
    assert_hovers(
        &mut cx,
        &request_count,
        &[
            ("fn main(){fˇoo+=bar;}", 10..13, "foo docs", 1),
            ("fn main(){foˇo+=bar;}", 10..13, "foo docs", 1),
            ("fn main(){fooˇ+=bar;}", 13..15, "operator docs", 2),
            ("fn main(){foo+ˇ=bar;}", 13..15, "operator docs", 2),
            ("fn main(){foo+=ˇbar;}", 15..18, "bar docs", 3),
            ("fn main(){foo+=bˇar;}", 15..18, "bar docs", 3),
            ("fn main(){foo+=barˇ;}", 18..19, "semicolon docs", 4),
            ("fn main(){foo+=bar;ˇ}", 19..20, "brace docs", 5),
            ("fn main(){foo+=bar;}ˇ", 19..20, "brace docs", 5),
            ("fn main(){fˇoo+=bar;}", 10..13, "foo docs", 6),
        ],
    );

    cx.set_state("fn main(){fooˇ+= bar; }");
    let request_count = handle_hover_requests(&mut cx, |position| match position.character {
        13..=15 => ("operator docs", None),
        19..=20 => ("semicolon docs", None),
        _ => ("brace docs", None),
    });
    assert_hovers(
        &mut cx,
        &request_count,
        &[
            ("fn main(){fooˇ+= bar; }", 13..15, "operator docs", 1),
            ("fn main(){foo+=ˇ bar; }", 13..15, "operator docs", 1),
            ("fn main(){foo+= barˇ; }", 19..20, "semicolon docs", 2),
            ("fn main(){foo+= bar;ˇ }", 19..20, "semicolon docs", 2),
            ("fn main(){foo+= bar; ˇ}", 21..22, "brace docs", 3),
        ],
    );
}

#[gpui::test]
async fn test_syntax_hover_on_whitespace(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;
    cx.set_state("fn foo() {}\nˇ\nfn bar() {}\n\n");

    for zero_width_range in [false, true] {
        let request_count = handle_hover_requests(&mut cx, move |position| {
            let text = match position.line {
                0 => "foo docs",
                2 => "bar docs",
                _ => "whitespace docs",
            };
            let range = zero_width_range.then(|| lsp::Range::new(position, position));
            (text, range)
        });
        assert_hovers(
            &mut cx,
            &request_count,
            &[
                (
                    "fn foo() {}\nˇ\nfn bar() {}\n\n",
                    12..12,
                    "whitespace docs",
                    1,
                ),
                ("fn fˇoo() {}\n\nfn bar() {}\n\n", 3..6, "foo docs", 2),
                (
                    "fn foo() {}\n\nfn bar() {}\nˇ\n",
                    25..25,
                    "whitespace docs",
                    3,
                ),
                ("fn foo() {}\n\nfn bˇar() {}\n\n", 16..19, "bar docs", 4),
            ],
        );
    }
}

#[gpui::test]
async fn test_syntax_hover_first_requested_at_end_of_buffer(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = EditorLspTestContext::new_rust(
        lsp::ServerCapabilities {
            hover_provider: Some(lsp::HoverProviderCapability::Simple(true)),
            ..Default::default()
        },
        cx,
    )
    .await;

    for trailing_whitespace in ["", " ", "\n"] {
        let text = format!("fn main(){{foo+=bar;}}{trailing_whitespace}");
        let end_marked_text = format!("{text}ˇ");
        let word_marked_text = format!("fn main(){{fˇoo+=bar;}}{trailing_whitespace}");
        let end_range = if trailing_whitespace.is_empty() {
            19..20
        } else {
            text.len()..text.len()
        };
        cx.set_state(&end_marked_text);

        for zero_width_range in [true, false] {
            let request_count = handle_hover_requests(&mut cx, move |position| {
                let text = if position.line == 0 && position.character == 11 {
                    "foo docs"
                } else {
                    "EOF docs"
                };
                let range = zero_width_range.then(|| lsp::Range::new(position, position));
                (text, range)
            });
            assert_hovers(
                &mut cx,
                &request_count,
                &[
                    (&end_marked_text, end_range.clone(), "EOF docs", 1),
                    (&word_marked_text, 10..13, "foo docs", 2),
                ],
            );
        }
    }
}

#[gpui::test]
async fn test_hover_preserves_lsp_and_end_of_buffer_boundaries(cx: &mut gpui::TestAppContext) {
    init_test(cx, |_| {});
    let mut cx = plain_text_lsp_context(cx).await;
    cx.set_state("fˇoo+=bar");
    let explicit_range = cx.lsp_range("«foo»+=bar");

    let request_count = handle_hover_requests(&mut cx, move |position| {
        if position.character <= 3 {
            ("foo docs", Some(explicit_range))
        } else {
            ("bar docs", None)
        }
    });
    assert_hovers(
        &mut cx,
        &request_count,
        &[
            ("fˇoo+=bar", 0..3, "foo docs", 1),
            ("fooˇ+=bar", 0..3, "foo docs", 1),
            ("foo+=ˇbar", 5..8, "bar docs", 2),
            ("foo+=barˇ", 5..8, "bar docs", 2),
        ],
    );
}

#[gpui::test]
fn test_fallback_hover_range(cx: &mut gpui::TestAppContext) {
    let cases: &[(&str, usize, Range<usize>)] = &[
        ("foo+=bar", 0, 0..3),
        ("foo+=bar", 1, 0..3),
        ("foo+=bar", 3, 3..3),
        ("foo+=bar", 4, 4..4),
        ("foo+-bar", 3, 3..3),
        ("foo+-bar", 4, 4..4),
        ("foo+=bar", 5, 5..8),
        ("foo+=bar", 8, 5..8),
        ("foo bar", 3, 0..3),
        ("foo bar", 4, 4..7),
        ("foo  bar", 4, 4..4),
        ("foo\n+bar", 3, 0..3),
        ("foo ", 4, 4..4),
        ("foo\n", 4, 4..4),
        ("", 0, 0..0),
        ("héllo+é", 6, 6..6),
        ("héllo+é", 7, 7..9),
        ("héllo+é", 9, 7..9),
    ];

    for (text, offset, expected) in cases {
        let snapshot = cx.update(|cx| {
            let buffer = MultiBuffer::build_simple(text, cx);
            buffer.read(cx).snapshot(cx)
        });
        let anchor = snapshot.anchor_before(MultiBufferOffset(*offset));
        let range = fallback_hover_range(&snapshot, anchor);
        assert_eq!(
            range.start.to_offset(&snapshot).0..range.end.to_offset(&snapshot).0,
            *expected,
            "text {text:?} at offset {offset}",
        );
        if !expected.is_empty() {
            assert_eq!(
                (range.start.bias(), range.end.bias()),
                (Bias::Right, Bias::Left),
                "text {text:?} at offset {offset}",
            );
        }
    }
}

#[test]
fn test_parse_file_links() {
    assert_eq!(
        parse_file_link("file:///path/to/file"),
        Some((PathBuf::from("/path/to/file"), None))
    );
    assert_eq!(
        parse_file_link("file:///path/to/file%20with%20spaces"),
        Some((PathBuf::from("/path/to/file with spaces"), None))
    );
    assert_eq!(
        parse_file_link("file:///path/to/file#123"),
        Some((PathBuf::from("/path/to/file"), Some("123".to_string())))
    );
    assert_eq!(parse_file_link("http://example.com/"), None,);
}
