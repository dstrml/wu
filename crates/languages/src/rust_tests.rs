use std::num::NonZeroU32;

use super::*;
use crate::language;
use gpui::{BorrowAppContext, Hsla, TestAppContext};
use lsp::CompletionItemLabelDetails;
use pretty_assertions::assert_eq;
use settings::SettingsStore;
use theme::SyntaxTheme;
use util::{path, paths::SanitizedPath};

#[gpui::test]
async fn test_process_rust_diagnostics() {
    let markdown_message = lsp::MarkupContent {
        kind: lsp::MarkupKind::Markdown,
        value: "consider importing this struct: `use b::c;\n`".to_string(),
    };
    let plain_text_message = lsp::MarkupContent {
        kind: lsp::MarkupKind::PlainText,
        value: "consider importing this struct: `use b::c;\n`".to_string(),
    };
    let mut params = lsp::PublishDiagnosticsParams {
        uri: lsp::Uri::from_file_path(path!("/a")).unwrap(),
        version: None,
        diagnostics: vec![
            // no newlines
            lsp::Diagnostic {
                message: lsp::DiagnosticMessage::from("use of moved value `a`"),
                ..Default::default()
            },
            // newline at the end of a code span
            lsp::Diagnostic {
                message: lsp::DiagnosticMessage::from(
                    "consider importing this struct: `use b::c;\n`",
                ),
                ..Default::default()
            },
            // code span starting right after a newline
            lsp::Diagnostic {
                message: lsp::DiagnosticMessage::from(
                    "cannot borrow `self.d` as mutable\n`self` is a `&` reference".to_string(),
                ),
                ..Default::default()
            },
            lsp::Diagnostic {
                message: lsp::DiagnosticMessage::from(markdown_message.clone()),
                ..Default::default()
            },
            lsp::Diagnostic {
                message: lsp::DiagnosticMessage::from(plain_text_message.clone()),
                ..Default::default()
            },
        ],
    };
    RustLspAdapter.process_diagnostics(&mut params, LanguageServerId(0));

    assert_eq!(
        params.diagnostics[0].message,
        lsp::DiagnosticMessage::from("use of moved value `a`")
    );

    // remove trailing newline from code span
    assert_eq!(
        params.diagnostics[1].message,
        lsp::DiagnosticMessage::from("consider importing this struct: `use b::c;`")
    );

    // do not remove newline before the start of code span
    assert_eq!(
        params.diagnostics[2].message,
        lsp::DiagnosticMessage::from(
            "cannot borrow `self.d` as mutable\n`self` is a `&` reference"
        )
    );

    assert_eq!(
        params.diagnostics[3].message,
        lsp::DiagnosticMessage::from(markdown_message)
    );
    assert_eq!(
        params.diagnostics[4].message,
        lsp::DiagnosticMessage::from(plain_text_message)
    );
}

#[gpui::test]
async fn test_rust_label_for_completion() {
    let adapter = Arc::new(RustLspAdapter);
    let language = language("rust", tree_sitter_rust::LANGUAGE.into());
    let grammar = language.grammar().unwrap();
    let theme = SyntaxTheme::new_test([
        ("type", Hsla::default()),
        ("keyword", Hsla::default()),
        ("function", Hsla::default()),
        ("property", Hsla::default()),
    ]);

    language.set_theme(&theme);

    let highlight_function = grammar.highlight_id_for_name("function").unwrap();
    let highlight_type = grammar.highlight_id_for_name("type").unwrap();
    let highlight_keyword = grammar.highlight_id_for_name("keyword").unwrap();
    let highlight_field = grammar.highlight_id_for_name("property").unwrap();

    let macro_detail_label = adapter
        .label_for_completion(
            &lsp::CompletionItem {
                kind: Some(lsp::CompletionItemKind::FUNCTION),
                label: "println!".to_string(),
                detail: Some("macro_rules! println".to_string()),
                ..Default::default()
            },
            &language,
        )
        .await;

    let macro_description_label = adapter
        .label_for_completion(
            &lsp::CompletionItem {
                kind: Some(lsp::CompletionItemKind::FUNCTION),
                label: "println!".to_string(),
                label_details: Some(CompletionItemLabelDetails {
                    detail: None,
                    description: Some("macro_rules! println".to_string()),
                }),
                ..Default::default()
            },
            &language,
        )
        .await;

    assert_eq!(macro_detail_label, macro_description_label);

    let macro_label = macro_detail_label.unwrap();
    assert_eq!(macro_label.text, "println!");
    assert_eq!(macro_label.filter_range, 0..8);

    let macro_import_label = adapter
        .label_for_completion(
            &lsp::CompletionItem {
                kind: Some(lsp::CompletionItemKind::FUNCTION),
                label: "println!".to_string(),
                label_details: Some(CompletionItemLabelDetails {
                    detail: Some("(use std::println)".to_string()),
                    description: Some("macro_rules! println".to_string()),
                }),
                ..Default::default()
            },
            &language,
        )
        .await
        .unwrap();

    assert_eq!(macro_import_label.text, "println! (use std::println)");
    assert_eq!(macro_import_label.filter_range, 0..8);

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FUNCTION),
                    label: "hello(…)".to_string(),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: Some("(use crate::foo)".into()),
                        description: Some("fn(&mut Option<T>) -> Vec<T>".to_string())
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "hello(&mut Option<T>) -> Vec<T> (use crate::foo)".to_string(),
            0..5,
            vec![
                (0..5, highlight_function),
                (7..10, highlight_keyword),
                (11..17, highlight_type),
                (18..19, highlight_type),
                (25..28, highlight_type),
                (29..30, highlight_type),
            ],
        ))
    );
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FUNCTION),
                    label: "hello(…)".to_string(),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: Some("(use crate::foo)".into()),
                        description: Some("async fn(&mut Option<T>) -> Vec<T>".to_string()),
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "hello(&mut Option<T>) -> Vec<T> (use crate::foo)".to_string(),
            0..5,
            vec![
                (0..5, highlight_function),
                (7..10, highlight_keyword),
                (11..17, highlight_type),
                (18..19, highlight_type),
                (25..28, highlight_type),
                (29..30, highlight_type),
            ],
        ))
    );
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FIELD),
                    label: "len".to_string(),
                    detail: Some("usize".to_string()),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "len: usize".to_string(),
            0..3,
            vec![(0..3, highlight_field), (5..10, highlight_type),],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FUNCTION),
                    label: "hello(…)".to_string(),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: Some("(use crate::foo)".to_string()),
                        description: Some("fn(&mut Option<T>) -> Vec<T>".to_string()),
                    }),

                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "hello(&mut Option<T>) -> Vec<T> (use crate::foo)".to_string(),
            0..5,
            vec![
                (0..5, highlight_function),
                (7..10, highlight_keyword),
                (11..17, highlight_type),
                (18..19, highlight_type),
                (25..28, highlight_type),
                (29..30, highlight_type),
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FUNCTION),
                    label: "hello".to_string(),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: Some("(use crate::foo)".to_string()),
                        description: Some("fn(&mut Option<T>) -> Vec<T>".to_string()),
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "hello(&mut Option<T>) -> Vec<T> (use crate::foo)".to_string(),
            0..5,
            vec![
                (0..5, highlight_function),
                (7..10, highlight_keyword),
                (11..17, highlight_type),
                (18..19, highlight_type),
                (25..28, highlight_type),
                (29..30, highlight_type),
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::METHOD),
                    label: "await.as_deref_mut()".to_string(),
                    filter_text: Some("as_deref_mut".to_string()),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: None,
                        description: Some("fn(&mut self) -> IterMut<'_, T>".to_string()),
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "await.as_deref_mut(&mut self) -> IterMut<'_, T>".to_string(),
            6..18,
            vec![
                (6..18, HighlightId::new(2)),
                (20..23, HighlightId::new(1)),
                (33..40, HighlightId::new(0)),
                (45..46, HighlightId::new(0))
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::METHOD),
                    label: "as_deref_mut()".to_string(),
                    filter_text: Some("as_deref_mut".to_string()),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: None,
                        description: Some(
                            "pub fn as_deref_mut(&mut self) -> IterMut<'_, T>".to_string()
                        ),
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "pub fn as_deref_mut(&mut self) -> IterMut<'_, T>".to_string(),
            7..19,
            vec![
                (0..3, HighlightId::new(1)),
                (4..6, HighlightId::new(1)),
                (7..19, HighlightId::new(2)),
                (21..24, HighlightId::new(1)),
                (34..41, HighlightId::new(0)),
                (46..47, HighlightId::new(0))
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::METHOD),
                    label: "sync_all(…)".to_string(),
                    filter_text: Some("sync_allfsync".to_string()),
                    label_details: Some(CompletionItemLabelDetails {
                        detail: None,
                        description: Some("pub fn sync_all(&self) -> io::Result<()>".to_string()),
                    }),
                    ..Default::default()
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "pub fn sync_all(&self) -> io::Result<()>".to_string(),
            7..15,
            vec![
                (0..3, HighlightId::new(1)),
                (4..6, HighlightId::new(1)),
                (7..15, HighlightId::new(2)),
                (30..36, HighlightId::new(0))
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::FIELD),
                    label: "inner_value".to_string(),
                    filter_text: Some("value".to_string()),
                    detail: Some("String".to_string()),
                    ..Default::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "inner_value: String".to_string(),
            6..11,
            vec![(0..11, HighlightId::new(3)), (13..19, HighlightId::new(0))],
        ))
    );

    // Snippet with insert tabstop (empty placeholder)
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::SNIPPET),
                    label: "println!".to_string(),
                    insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: lsp::Range::default(),
                        new_text: "println!(\"$1\", $2)$0".to_string(),
                    })),
                    ..Default::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "println!(\"…\", …)".to_string(),
            0..8,
            vec![
                (10..13, HighlightId::TABSTOP_INSERT_ID),
                (16..19, HighlightId::TABSTOP_INSERT_ID),
                (0..8, HighlightId::new(2)),
            ],
        ))
    );

    // Snippet with replace tabstop (placeholder with default text)
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::SNIPPET),
                    label: "vec!".to_string(),
                    insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: lsp::Range::default(),
                        new_text: "vec![${1:elem}]$0".to_string(),
                    })),
                    ..Default::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "vec![elem]".to_string(),
            0..4,
            vec![
                (5..9, HighlightId::TABSTOP_REPLACE_ID),
                (0..4, HighlightId::new(2)),
            ],
        ))
    );

    // Snippet with tabstop appearing more than once
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::SNIPPET),
                    label: "if let".to_string(),
                    insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: lsp::Range::default(),
                        new_text: "if let ${1:pat} = $1 {\n    $0\n}".to_string(),
                    })),
                    ..Default::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "if let pat = … {\n    \n}".to_string(),
            0..6,
            vec![
                (7..10, HighlightId::TABSTOP_REPLACE_ID),
                (13..16, HighlightId::TABSTOP_INSERT_ID),
                (0..2, HighlightId::new(1)),
                (3..6, HighlightId::new(1)),
            ],
        ))
    );

    // Snippet with tabstops not in left-to-right order
    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::SNIPPET),
                    label: "for".to_string(),
                    insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: lsp::Range::default(),
                        new_text: "for ${2:item} in ${1:iter} {\n    $0\n}".to_string(),
                    })),
                    ..Default::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "for item in iter {\n    \n}".to_string(),
            0..3,
            vec![
                (4..8, HighlightId::TABSTOP_REPLACE_ID),
                (12..16, HighlightId::TABSTOP_REPLACE_ID),
                (0..3, HighlightId::new(1)),
                (9..11, HighlightId::new(1)),
            ],
        ))
    );

    assert_eq!(
        adapter
            .label_for_completion(
                &lsp::CompletionItem {
                    kind: Some(lsp::CompletionItemKind::SNIPPET),
                    label: "unimplemented".to_string(),
                    insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: lsp::Range::default(),
                        new_text: "unimplemented!(${1:\"$2\"})".to_string(),
                    })),
                    ..lsp::CompletionItem::default()
                },
                &language,
            )
            .await,
        Some(CodeLabel::new(
            "unimplemented!(\"…\")".to_string(),
            0..13,
            vec![
                (15..20, HighlightId::TABSTOP_REPLACE_ID),
                (16..19, HighlightId::TABSTOP_INSERT_ID),
                (0..14, HighlightId::new(2)),
            ],
        ))
    );

    // Postfix completion without actual tabstops (only implicit final $0)
    // The label should use completion.label so it can be filtered by "ref"
    let ref_completion = adapter
        .label_for_completion(
            &lsp::CompletionItem {
                kind: Some(lsp::CompletionItemKind::SNIPPET),
                label: "ref".to_string(),
                filter_text: Some("ref".to_string()),
                label_details: Some(CompletionItemLabelDetails {
                    detail: None,
                    description: Some("&expr".to_string()),
                }),
                detail: Some("&expr".to_string()),
                insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                    range: lsp::Range::default(),
                    new_text: "&String::new()".to_string(),
                })),
                ..Default::default()
            },
            &language,
        )
        .await;
    assert!(
        ref_completion.is_some(),
        "ref postfix completion should have a label"
    );
    let ref_label = ref_completion.unwrap();
    let filter_text = &ref_label.text[ref_label.filter_range.clone()];
    assert!(
        filter_text.contains("ref"),
        "filter range text '{filter_text}' should contain 'ref' for filtering to work",
    );

    // Test for correct range calculation with mixed empty and non-empty tabstops.(See https://github.com/zed-industries/zed/issues/44825)
    let res = adapter
        .label_for_completion(
            &lsp::CompletionItem {
                kind: Some(lsp::CompletionItemKind::STRUCT),
                label: "Particles".to_string(),
                insert_text_format: Some(lsp::InsertTextFormat::SNIPPET),
                text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                    range: lsp::Range::default(),
                    new_text: "Particles { pos_x: $1, pos_y: $2, vel_x: $3, vel_y: $4, acc_x: ${5:()}, acc_y: ${6:()}, mass: $7 }$0".to_string(),
                })),
                ..Default::default()
            },
            &language,
        )
        .await
        .unwrap();

    assert_eq!(
        res,
        CodeLabel::new(
            "Particles { pos_x: …, pos_y: …, vel_x: …, vel_y: …, acc_x: (), acc_y: (), mass: … }"
                .to_string(),
            0..9,
            vec![
                (19..22, HighlightId::TABSTOP_INSERT_ID),
                (31..34, HighlightId::TABSTOP_INSERT_ID),
                (43..46, HighlightId::TABSTOP_INSERT_ID),
                (55..58, HighlightId::TABSTOP_INSERT_ID),
                (67..69, HighlightId::TABSTOP_REPLACE_ID),
                (78..80, HighlightId::TABSTOP_REPLACE_ID),
                (88..91, HighlightId::TABSTOP_INSERT_ID),
                (0..9, highlight_type),
                (60..65, highlight_field),
                (71..76, highlight_field),
            ],
        )
    );
}

#[gpui::test]
async fn test_rust_label_for_symbol() {
    let adapter = Arc::new(RustLspAdapter);
    let language = language("rust", tree_sitter_rust::LANGUAGE.into());
    let grammar = language.grammar().unwrap();
    let theme = SyntaxTheme::new_test([
        ("type", Hsla::default()),
        ("keyword", Hsla::default()),
        ("function", Hsla::default()),
        ("property", Hsla::default()),
    ]);

    language.set_theme(&theme);

    let highlight_function = grammar.highlight_id_for_name("function").unwrap();
    let highlight_type = grammar.highlight_id_for_name("type").unwrap();
    let highlight_keyword = grammar.highlight_id_for_name("keyword").unwrap();

    assert_eq!(
        adapter
            .label_for_symbol(
                &language::Symbol {
                    name: "hello".to_string(),
                    kind: language::SymbolKind::Function,
                    container_name: None,
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "fn hello".to_string(),
            3..8,
            vec![(0..2, highlight_keyword), (3..8, highlight_function)],
        ))
    );

    assert_eq!(
        adapter
            .label_for_symbol(
                &language::Symbol {
                    name: "World".to_string(),
                    kind: language::SymbolKind::TypeParameter,
                    container_name: None,
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "type World".to_string(),
            5..10,
            vec![(0..4, highlight_keyword), (5..10, highlight_type)],
        ))
    );

    assert_eq!(
        adapter
            .label_for_symbol(
                &language::Symbol {
                    name: "zed".to_string(),
                    kind: language::SymbolKind::Package,
                    container_name: None,
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "extern crate zed".to_string(),
            13..16,
            vec![(0..6, highlight_keyword), (7..12, highlight_keyword),],
        ))
    );

    assert_eq!(
        adapter
            .label_for_symbol(
                &language::Symbol {
                    name: "Variant".to_string(),
                    kind: language::SymbolKind::EnumMember,
                    container_name: None,
                },
                &language
            )
            .await,
        Some(CodeLabel::new(
            "Variant".to_string(),
            0..7,
            vec![(0..7, highlight_type)],
        ))
    );
}

#[gpui::test]
async fn test_rust_autoindent(cx: &mut TestAppContext) {
    // cx.executor().set_block_on_ticks(usize::MAX..=usize::MAX);
    cx.update(|cx| {
        let test_settings = SettingsStore::test(cx);
        cx.set_global(test_settings);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |s| {
                s.project.all_languages.defaults.tab_size = NonZeroU32::new(2);
            });
        });
    });

    let language = crate::language("rust", tree_sitter_rust::LANGUAGE.into());

    cx.new(|cx| {
        let mut buffer = Buffer::local("", cx).with_language(language, cx);

        // indent between braces
        buffer.set_text("fn a() {}", cx);
        let ix = buffer.len() - 1;
        buffer.edit([(ix..ix, "\n\n")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "fn a() {\n  \n}");

        // indent between braces, even after empty lines
        buffer.set_text("fn a() {\n\n\n}", cx);
        let ix = buffer.len() - 2;
        buffer.edit([(ix..ix, "\n")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "fn a() {\n\n\n  \n}");

        // indent a line that continues a field expression
        buffer.set_text("fn a() {\n  \n}", cx);
        let ix = buffer.len() - 2;
        buffer.edit([(ix..ix, "b\n.c")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "fn a() {\n  b\n    .c\n}");

        // indent further lines that continue the field expression, even after empty lines
        let ix = buffer.len() - 2;
        buffer.edit([(ix..ix, "\n\n.d")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "fn a() {\n  b\n    .c\n    \n    .d\n}");

        // dedent the line after the field expression
        let ix = buffer.len() - 2;
        buffer.edit([(ix..ix, ";\ne")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(
            buffer.text(),
            "fn a() {\n  b\n    .c\n    \n    .d;\n  e\n}"
        );

        // indent inside a struct within a call
        buffer.set_text("const a: B = c(D {});", cx);
        let ix = buffer.len() - 3;
        buffer.edit([(ix..ix, "\n\n")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "const a: B = c(D {\n  \n});");

        // indent further inside a nested call
        let ix = buffer.len() - 4;
        buffer.edit([(ix..ix, "e: f(\n\n)")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(buffer.text(), "const a: B = c(D {\n  e: f(\n    \n  )\n});");

        // keep that indent after an empty line
        let ix = buffer.len() - 8;
        buffer.edit([(ix..ix, "\n")], Some(AutoindentMode::EachLine), cx);
        assert_eq!(
            buffer.text(),
            "const a: B = c(D {\n  e: f(\n    \n    \n  )\n});"
        );

        buffer
    });
}

#[test]
fn test_package_name_from_pkgid() {
    for (input, expected) in [
        (
            "path+file:///absolute/path/to/project/zed/crates/zed#0.131.0",
            "zed",
        ),
        (
            "path+file:///absolute/path/to/project/custom-package#my-custom-package@0.1.0",
            "my-custom-package",
        ),
    ] {
        assert_eq!(package_name_from_pkgid(input), Some(expected));
    }
}

#[test]
fn test_target_info_from_metadata() {
    for (input, absolute_path, expected) in [
        (
            r#"{"packages":[{"id":"path+file:///absolute/path/to/project/zed/crates/zed#0.131.0","manifest_path":"/path/to/zed/Cargo.toml","targets":[{"name":"zed","kind":["bin"],"src_path":"/path/to/zed/src/main.rs"}]}]}"#,
            "/path/to/zed/src/main.rs",
            Some((
                Some(TargetInfo {
                    package_name: "zed".into(),
                    target_name: "zed".into(),
                    required_features: Vec::new(),
                    target_kind: TargetKind::Bin,
                }),
                Arc::from("/path/to/zed".as_ref()),
            )),
        ),
        (
            r#"{"packages":[{"id":"path+file:///path/to/custom-package#my-custom-package@0.1.0","manifest_path":"/path/to/custom-package/Cargo.toml","targets":[{"name":"my-custom-bin","kind":["bin"],"src_path":"/path/to/custom-package/src/main.rs"}]}]}"#,
            "/path/to/custom-package/src/main.rs",
            Some((
                Some(TargetInfo {
                    package_name: "my-custom-package".into(),
                    target_name: "my-custom-bin".into(),
                    required_features: Vec::new(),
                    target_kind: TargetKind::Bin,
                }),
                Arc::from("/path/to/custom-package".as_ref()),
            )),
        ),
        (
            r#"{"packages":[{"id":"path+file:///path/to/custom-package#my-custom-package@0.1.0","targets":[{"name":"my-custom-bin","kind":["example"],"src_path":"/path/to/custom-package/src/main.rs"}],"manifest_path":"/path/to/custom-package/Cargo.toml"}]}"#,
            "/path/to/custom-package/src/main.rs",
            Some((
                Some(TargetInfo {
                    package_name: "my-custom-package".into(),
                    target_name: "my-custom-bin".into(),
                    required_features: Vec::new(),
                    target_kind: TargetKind::Example,
                }),
                Arc::from("/path/to/custom-package".as_ref()),
            )),
        ),
        (
            r#"{"packages":[{"id":"path+file:///path/to/custom-package#my-custom-package@0.1.0","manifest_path":"/path/to/custom-package/Cargo.toml","targets":[{"name":"my-custom-bin","kind":["example"],"src_path":"/path/to/custom-package/src/main.rs","required-features":["foo","bar"]}]}]}"#,
            "/path/to/custom-package/src/main.rs",
            Some((
                Some(TargetInfo {
                    package_name: "my-custom-package".into(),
                    target_name: "my-custom-bin".into(),
                    required_features: vec!["foo".to_owned(), "bar".to_owned()],
                    target_kind: TargetKind::Example,
                }),
                Arc::from("/path/to/custom-package".as_ref()),
            )),
        ),
        (
            r#"{"packages":[{"id":"path+file:///path/to/custom-package#my-custom-package@0.1.0","targets":[{"name":"my-custom-bin","kind":["example"],"src_path":"/path/to/custom-package/src/main.rs","required-features":[]}],"manifest_path":"/path/to/custom-package/Cargo.toml"}]}"#,
            "/path/to/custom-package/src/main.rs",
            Some((
                Some(TargetInfo {
                    package_name: "my-custom-package".into(),
                    target_name: "my-custom-bin".into(),
                    required_features: vec![],
                    target_kind: TargetKind::Example,
                }),
                Arc::from("/path/to/custom-package".as_ref()),
            )),
        ),
        (
            r#"{"packages":[{"id":"path+file:///path/to/custom-package#my-custom-package@0.1.0","targets":[{"name":"my-custom-package","kind":["lib"],"src_path":"/path/to/custom-package/src/main.rs"}],"manifest_path":"/path/to/custom-package/Cargo.toml"}]}"#,
            "/path/to/custom-package/src/main.rs",
            Some((None, Arc::from("/path/to/custom-package".as_ref()))),
        ),
    ] {
        let metadata: CargoMetadata = serde_json::from_str(input).context(input).unwrap();

        let absolute_path = Path::new(absolute_path);

        assert_eq!(target_info_from_metadata(metadata, absolute_path), expected);
    }
}

#[test]
fn target_info_from_abs_path_without_manifest() -> Result<()> {
    let temporary_directory = tempfile::tempdir()?;
    let project_root = temporary_directory.path().canonicalize()?;
    let project_root = SanitizedPath::new(&project_root);

    for relative_path in ["main.rs", "nested/src/main.rs"] {
        let source_path = project_root.join(relative_path);
        std::fs::create_dir_all(source_path.parent().context("source has no parent")?)?;
        std::fs::write(&source_path, "fn main() {}")?;

        assert_eq!(
            smol::block_on(target_info_from_abs_path(&source_path, None))?,
            None
        );
    }

    Ok(())
}

#[test]
fn target_info_from_abs_path_with_ancestor_manifest() -> Result<()> {
    let temporary_directory = tempfile::tempdir()?;
    let project_root = temporary_directory.path().canonicalize()?;
    let project_root = SanitizedPath::new(&project_root);
    let source_directory = project_root.join("src/nested");
    let source_path = source_directory.join("main.rs");
    std::fs::create_dir_all(&source_directory)?;
    std::fs::write(&source_path, "fn main() {}")?;
    std::fs::write(
        project_root.join("Cargo.toml"),
        r#"
[package]
name = "task-context-package"
version = "0.1.0"
edition = "2021"

[[bin]]
name = "task-context-bin"
path = "src/nested/main.rs"

[workspace]
"#,
    )?;

    assert_eq!(
        smol::block_on(target_info_from_abs_path(&source_path, None))?,
        Some((
            Some(TargetInfo {
                package_name: "task-context-package".into(),
                target_name: "task-context-bin".into(),
                target_kind: TargetKind::Bin,
                required_features: Vec::new(),
            }),
            Arc::from(project_root.as_path()),
        ))
    );

    Ok(())
}

#[test]
fn target_info_from_abs_path_failed() {
    let project_root = tempfile::tempdir().unwrap();
    let cargo_toml_path = project_root.path().join("Cargo.toml");
    let src_dir = project_root.path().join("src");
    let main_rs_path = src_dir.join("main.rs");

    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(&cargo_toml_path, "invalid_toml = {[[{").unwrap();
    std::fs::write(&main_rs_path, "// rust").unwrap();

    let e = smol::block_on(target_info_from_abs_path(&main_rs_path, None)).unwrap_err();
    assert!(e.to_string().contains("Cargo metadata failed"));
}

#[test]
fn test_rust_test_fragment() {
    #[track_caller]
    fn check(
        variables: impl IntoIterator<Item = (VariableName, &'static str)>,
        path: &str,
        expected: &str,
    ) {
        let path = Path::new(path);
        let found = test_fragment(
            &TaskVariables::from_iter(variables.into_iter().map(|(k, v)| (k, v.to_owned()))),
            path,
            path.file_stem().unwrap().to_str().unwrap(),
        );
        assert_eq!(expected, found);
    }

    check([], "/project/src/lib.rs", "--lib");
    check([], "/project/src/foo/mod.rs", "foo");
    check(
        [
            (RUST_BIN_KIND_TASK_VARIABLE.clone(), "bin"),
            (RUST_BIN_NAME_TASK_VARIABLE, "x"),
        ],
        "/project/src/main.rs",
        "--bin=x",
    );
    check([], "/project/src/main.rs", "--");
}

#[test]
fn test_convert_rust_analyzer_schema() {
    let raw_schema = serde_json::json!([
        {
            "title": "Assist",
            "properties": {
                "rust-analyzer.assist.emitMustUse": {
                    "markdownDescription": "Insert #[must_use] when generating `as_` methods for enum variants.",
                    "default": false,
                    "type": "boolean"
                }
            }
        },
        {
            "title": "Assist",
            "properties": {
                "rust-analyzer.assist.expressionFillDefault": {
                    "markdownDescription": "Placeholder expression to use for missing expressions in assists.",
                    "default": "todo",
                    "type": "string"
                }
            }
        },
        {
            "title": "Cache Priming",
            "properties": {
                "rust-analyzer.cachePriming.enable": {
                    "markdownDescription": "Warm up caches on project load.",
                    "default": true,
                    "type": "boolean"
                }
            }
        }
    ]);

    let converted = RustLspAdapter::convert_rust_analyzer_schema(&raw_schema);

    assert_eq!(
        converted.get("type").and_then(|v| v.as_str()),
        Some("object")
    );

    let properties = converted
        .pointer("/properties")
        .expect("should have properties")
        .as_object()
        .expect("properties should be object");

    assert!(properties.contains_key("assist"));
    assert!(properties.contains_key("cachePriming"));
    assert!(!properties.contains_key("rust-analyzer"));

    let assist_props = properties
        .get("assist")
        .expect("should have assist")
        .pointer("/properties")
        .expect("assist should have properties")
        .as_object()
        .expect("assist properties should be object");

    assert!(assist_props.contains_key("emitMustUse"));
    assert!(assist_props.contains_key("expressionFillDefault"));

    let emit_must_use = assist_props
        .get("emitMustUse")
        .expect("should have emitMustUse");
    assert_eq!(
        emit_must_use.get("type").and_then(|v| v.as_str()),
        Some("boolean")
    );
    assert_eq!(
        emit_must_use.get("default").and_then(|v| v.as_bool()),
        Some(false)
    );

    let cache_priming_props = properties
        .get("cachePriming")
        .expect("should have cachePriming")
        .pointer("/properties")
        .expect("cachePriming should have properties")
        .as_object()
        .expect("cachePriming properties should be object");

    assert!(cache_priming_props.contains_key("enable"));
}
