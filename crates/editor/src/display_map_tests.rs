use super::*;
use crate::{
    movement,
    test::{marked_display_snapshot, test_font},
};
use Bias::*;
use block_map::BlockPlacement;
use gpui::{App, AppContext as _, BorrowAppContext, Element, Hsla, Rgba, div, font, observe, px};
use language::{
    Buffer, Diagnostic, DiagnosticEntry, DiagnosticSet, Language, LanguageConfig, LanguageMatcher,
};
use lsp::LanguageServerId;

use futures::stream::StreamExt;
use multi_buffer::PathKey;
use rand::{Rng, prelude::*};
use settings::{SettingsContent, SettingsStore};
use std::{env, sync::Arc};
use text::PointUtf16;
use theme::{LoadThemes, SyntaxTheme};
use unindent::Unindent as _;
use util::test::{marked_text_ranges, sample_text};

#[gpui::test(iterations = 100)]
async fn test_random_display_map(cx: &mut gpui::TestAppContext, mut rng: StdRng) {
    cx.background_executor.set_block_on_ticks(0..=50);
    let operations = env::var("OPERATIONS")
        .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
        .unwrap_or(10);

    let mut tab_size = rng.random_range(1..=4);
    let buffer_start_excerpt_header_height = rng.random_range(1..=5);
    let excerpt_header_height = rng.random_range(1..=5);
    let font_size = px(14.0);
    let max_wrap_width = 300.0;
    let mut wrap_width = if rng.random_bool(0.1) {
        None
    } else {
        Some(px(rng.random_range(0.0..=max_wrap_width)))
    };

    log::info!("tab size: {}", tab_size);
    log::info!("wrap width: {:?}", wrap_width);

    cx.update(|cx| {
        init_test(cx, &|s| {
            s.project.all_languages.defaults.tab_size = NonZeroU32::new(tab_size)
        });
    });

    let buffer = cx.update(|cx| {
        if rng.random() {
            let len = rng.random_range(0..10);
            let text = util::RandomCharIter::new(&mut rng)
                .take(len)
                .collect::<String>();
            MultiBuffer::build_simple(&text, cx)
        } else {
            MultiBuffer::build_random(&mut rng, cx)
        }
    });

    let font = test_font();
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font,
            font_size,
            wrap_width,
            buffer_start_excerpt_header_height,
            excerpt_header_height,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    let mut notifications = observe(&map, cx);
    let mut fold_count = 0;
    let mut blocks = Vec::new();

    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    log::info!("buffer text: {:?}", snapshot.buffer_snapshot().text());
    log::info!("fold text: {:?}", snapshot.fold_snapshot().text());
    log::info!("tab text: {:?}", snapshot.tab_snapshot().text());
    log::info!("wrap text: {:?}", snapshot.wrap_snapshot().text());
    log::info!("block text: {:?}", snapshot.block_snapshot.text());
    log::info!("display text: {:?}", snapshot.text());

    for _i in 0..operations {
        match rng.random_range(0..100) {
            0..=19 => {
                wrap_width = if rng.random_bool(0.2) {
                    None
                } else {
                    Some(px(rng.random_range(0.0..=max_wrap_width)))
                };
                log::info!("setting wrap width to {:?}", wrap_width);
                map.update(cx, |map, cx| map.set_wrap_width(wrap_width, cx));
            }
            20..=29 => {
                let mut tab_sizes = vec![1, 2, 3, 4];
                tab_sizes.remove((tab_size - 1) as usize);
                tab_size = *tab_sizes.choose(&mut rng).unwrap();
                log::info!("setting tab size to {:?}", tab_size);
                cx.update(|cx| {
                    cx.update_global::<SettingsStore, _>(|store, cx| {
                        store.update_user_settings(cx, |s| {
                            s.project.all_languages.defaults.tab_size = NonZeroU32::new(tab_size);
                        });
                    });
                });
            }
            30..=44 => {
                map.update(cx, |map, cx| {
                    if rng.random() || blocks.is_empty() {
                        let snapshot = map.snapshot(cx);
                        let buffer = snapshot.buffer_snapshot();
                        let block_properties = (0..rng.random_range(1..=1))
                            .map(|_| {
                                let position = buffer.anchor_after(buffer.clip_offset(
                                    rng.random_range(MultiBufferOffset(0)..=buffer.len()),
                                    Bias::Left,
                                ));

                                let placement = if rng.random() {
                                    BlockPlacement::Above(position)
                                } else {
                                    BlockPlacement::Below(position)
                                };
                                let height = rng.random_range(1..5);
                                log::info!(
                                    "inserting block {:?} with height {}",
                                    placement.as_ref().map(|p| p.to_point(&buffer)),
                                    height
                                );
                                let priority = rng.random_range(1..100);
                                BlockProperties {
                                    placement,
                                    style: BlockStyle::Fixed,
                                    height: Some(height),
                                    render: Arc::new(|_| div().into_any()),
                                    priority,
                                }
                            })
                            .collect::<Vec<_>>();
                        blocks.extend(map.insert_blocks(block_properties, cx));
                    } else {
                        blocks.shuffle(&mut rng);
                        let remove_count = rng.random_range(1..=4.min(blocks.len()));
                        let block_ids_to_remove = (0..remove_count)
                            .map(|_| blocks.remove(rng.random_range(0..blocks.len())))
                            .collect();
                        log::info!("removing block ids {:?}", block_ids_to_remove);
                        map.remove_blocks(block_ids_to_remove, cx);
                    }
                });
            }
            45..=79 => {
                let mut ranges = Vec::new();
                for _ in 0..rng.random_range(1..=3) {
                    buffer.read_with(cx, |buffer, cx| {
                        let buffer = buffer.read(cx);
                        let end = buffer.clip_offset(
                            rng.random_range(MultiBufferOffset(0)..=buffer.len()),
                            Right,
                        );
                        let start =
                            buffer.clip_offset(rng.random_range(MultiBufferOffset(0)..=end), Left);
                        ranges.push(start..end);
                    });
                }

                if rng.random() && fold_count > 0 {
                    log::info!("unfolding ranges: {:?}", ranges);
                    map.update(cx, |map, cx| {
                        map.unfold_intersecting(ranges, true, cx);
                    });
                } else {
                    log::info!("folding ranges: {:?}", ranges);
                    map.update(cx, |map, cx| {
                        map.fold(
                            ranges
                                .into_iter()
                                .map(|range| Crease::simple(range, FoldPlaceholder::test()))
                                .collect(),
                            cx,
                        );
                    });
                }
            }
            _ => {
                buffer.update(cx, |buffer, cx| buffer.randomly_mutate(&mut rng, 5, cx));
            }
        }

        if map.read_with(cx, |map, cx| map.is_rewrapping(cx)) {
            notifications.next().await.unwrap();
        }

        let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
        fold_count = snapshot.fold_count();
        log::info!("buffer text: {:?}", snapshot.buffer_snapshot().text());
        log::info!("fold text: {:?}", snapshot.fold_snapshot().text());
        log::info!("tab text: {:?}", snapshot.tab_snapshot().text());
        log::info!("wrap text: {:?}", snapshot.wrap_snapshot().text());
        log::info!("block text: {:?}", snapshot.block_snapshot.text());
        log::info!("display text: {:?}", snapshot.text());

        // Line boundaries
        let buffer = snapshot.buffer_snapshot();
        for _ in 0..5 {
            let row = rng.random_range(0..=buffer.max_point().row);
            let column = rng.random_range(0..=buffer.line_len(MultiBufferRow(row)));
            let point = buffer.clip_point(Point::new(row, column), Left);

            let (prev_buffer_bound, prev_display_bound) = snapshot.prev_line_boundary(point);
            let (next_buffer_bound, next_display_bound) = snapshot.next_line_boundary(point);

            assert!(prev_buffer_bound <= point);
            assert!(next_buffer_bound >= point);
            assert_eq!(prev_buffer_bound.column, 0);
            assert_eq!(prev_display_bound.column(), 0);
            if next_buffer_bound < buffer.max_point() {
                assert_eq!(buffer.chars_at(next_buffer_bound).next(), Some('\n'));
            }

            assert_eq!(
                prev_display_bound,
                prev_buffer_bound.to_display_point(&snapshot),
                "row boundary before {:?}. reported buffer row boundary: {:?}",
                point,
                prev_buffer_bound
            );
            assert_eq!(
                next_display_bound,
                next_buffer_bound.to_display_point(&snapshot),
                "display row boundary after {:?}. reported buffer row boundary: {:?}",
                point,
                next_buffer_bound
            );
            assert_eq!(
                prev_buffer_bound,
                prev_display_bound.to_point(&snapshot),
                "row boundary before {:?}. reported display row boundary: {:?}",
                point,
                prev_display_bound
            );
            assert_eq!(
                next_buffer_bound,
                next_display_bound.to_point(&snapshot),
                "row boundary after {:?}. reported display row boundary: {:?}",
                point,
                next_display_bound
            );
        }

        // Movement
        let min_point = snapshot.clip_point(DisplayPoint::new(DisplayRow(0), 0), Left);
        let max_point = snapshot.clip_point(snapshot.max_point(), Right);
        for _ in 0..5 {
            let row = rng.random_range(0..=snapshot.max_point().row().0);
            let column = rng.random_range(0..=snapshot.line_len(DisplayRow(row)));
            let point = snapshot.clip_point(DisplayPoint::new(DisplayRow(row), column), Left);

            log::info!("Moving from point {:?}", point);

            let moved_right = movement::right(&snapshot, point);
            log::info!("Right {:?}", moved_right);
            if point < max_point {
                assert!(moved_right > point);
                if point.column() == snapshot.line_len(point.row())
                    || snapshot.soft_wrap_indent(point.row()).is_some()
                        && point.column() == snapshot.line_len(point.row()) - 1
                {
                    assert!(moved_right.row() > point.row());
                }
            } else {
                assert_eq!(moved_right, point);
            }

            let moved_left = movement::left(&snapshot, point);
            log::info!("Left {:?}", moved_left);
            if point > min_point {
                assert!(moved_left < point);
                if point.column() == 0 {
                    assert!(moved_left.row() < point.row());
                }
            } else {
                assert_eq!(moved_left, point);
            }
        }
    }
}

#[gpui::test(retries = 5)]
async fn test_soft_wraps(cx: &mut gpui::TestAppContext) {
    cx.background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);
    cx.update(|cx| {
        init_test(cx, &|_| {});
    });

    let mut cx = crate::test::editor_test_context::EditorTestContext::new(cx).await;
    let editor = cx.editor.clone();
    let window = cx.window;

    _ = cx.update_window(window, |_, window, cx| {
        let text_layout_details =
            editor.update(cx, |editor, cx| editor.text_layout_details(window, cx));

        let font_size = px(12.0);
        let wrap_width = Some(px(96.));

        let text = "one two three four five\nsix seven eight";
        let buffer = MultiBuffer::build_simple(text, cx);
        let map = cx.new(|cx| {
            DisplayMap::new(
                buffer.clone(),
                font("Helvetica"),
                font_size,
                wrap_width,
                1,
                1,
                FoldPlaceholder::test(),
                DiagnosticSeverity::Warning,
                cx,
            )
        });

        let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
        assert_eq!(
            snapshot.text_chunks(DisplayRow(0)).collect::<String>(),
            "one two \nthree four \nfive\nsix seven \neight"
        );
        assert_eq!(
            snapshot.clip_point(DisplayPoint::new(DisplayRow(0), 8), Bias::Left),
            DisplayPoint::new(DisplayRow(0), 7)
        );
        assert_eq!(
            snapshot.clip_point(DisplayPoint::new(DisplayRow(0), 8), Bias::Right),
            DisplayPoint::new(DisplayRow(1), 0)
        );
        assert_eq!(
            movement::right(&snapshot, DisplayPoint::new(DisplayRow(0), 7)),
            DisplayPoint::new(DisplayRow(1), 0)
        );
        assert_eq!(
            movement::left(&snapshot, DisplayPoint::new(DisplayRow(1), 0)),
            DisplayPoint::new(DisplayRow(0), 7)
        );

        let x = snapshot
            .x_for_display_point(DisplayPoint::new(DisplayRow(1), 10), &text_layout_details);
        assert_eq!(
            movement::up(
                &snapshot,
                DisplayPoint::new(DisplayRow(1), 10),
                language::SelectionGoal::None,
                false,
                &text_layout_details,
            ),
            (
                DisplayPoint::new(DisplayRow(0), 7),
                language::SelectionGoal::HorizontalPosition(f64::from(x))
            )
        );
        assert_eq!(
            movement::down(
                &snapshot,
                DisplayPoint::new(DisplayRow(0), 7),
                language::SelectionGoal::HorizontalPosition(f64::from(x)),
                false,
                &text_layout_details
            ),
            (
                DisplayPoint::new(DisplayRow(1), 10),
                language::SelectionGoal::HorizontalPosition(f64::from(x))
            )
        );
        assert_eq!(
            movement::down(
                &snapshot,
                DisplayPoint::new(DisplayRow(1), 10),
                language::SelectionGoal::HorizontalPosition(f64::from(x)),
                false,
                &text_layout_details
            ),
            (
                DisplayPoint::new(DisplayRow(2), 4),
                language::SelectionGoal::HorizontalPosition(f64::from(x))
            )
        );

        let ix = MultiBufferOffset(snapshot.buffer_snapshot().text().find("seven").unwrap());
        buffer.update(cx, |buffer, cx| {
            buffer.edit([(ix..ix, "and ")], None, cx);
        });

        let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
        assert_eq!(
            snapshot.text_chunks(DisplayRow(1)).collect::<String>(),
            "three four \nfive\nsix and \nseven eight"
        );

        // Re-wrap on font size changes
        map.update(cx, |map, cx| {
            map.set_font(font("Helvetica"), font_size + Pixels::from(3.), cx)
        });

        let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
        assert_eq!(
            snapshot.text_chunks(DisplayRow(1)).collect::<String>(),
            "three \nfour five\nsix and \nseven \neight"
        )
    });
}

#[gpui::test]
fn test_text_chunks(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    let text = sample_text(6, 6, 'a');
    let buffer = MultiBuffer::build_simple(&text, cx);

    let font_size = px(14.0);
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            vec![
                (
                    MultiBufferPoint::new(1, 0)..MultiBufferPoint::new(1, 0),
                    "\t",
                ),
                (
                    MultiBufferPoint::new(1, 1)..MultiBufferPoint::new(1, 1),
                    "\t",
                ),
                (
                    MultiBufferPoint::new(2, 1)..MultiBufferPoint::new(2, 1),
                    "\t",
                ),
            ],
            None,
            cx,
        )
    });

    assert_eq!(
        map.update(cx, |map, cx| map.snapshot(cx))
            .text_chunks(DisplayRow(1))
            .collect::<String>()
            .lines()
            .next(),
        Some("    b   bbbbb")
    );
    assert_eq!(
        map.update(cx, |map, cx| map.snapshot(cx))
            .text_chunks(DisplayRow(2))
            .collect::<String>()
            .lines()
            .next(),
        Some("c   ccccc")
    );
}

#[gpui::test]
fn test_inlays_with_newlines_after_blocks(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.new(|cx| Buffer::local("a", cx));
    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));

    let font_size = px(14.0);
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    map.update(cx, |map, cx| {
        map.insert_blocks(
            [BlockProperties {
                placement: BlockPlacement::Above(buffer_snapshot.anchor_before(Point::new(0, 0))),
                height: Some(2),
                style: BlockStyle::Sticky,
                render: Arc::new(|_| div().into_any()),
                priority: 0,
            }],
            cx,
        );
    });
    map.update(cx, |m, cx| assert_eq!(m.snapshot(cx).text(), "\n\na"));

    map.update(cx, |map, cx| {
        map.splice_inlays(
            &[],
            vec![Inlay::mock_hint(
                0,
                buffer_snapshot.anchor_after(MultiBufferOffset(0)),
                "\n",
            )],
            cx,
        );
    });
    map.update(cx, |m, cx| assert_eq!(m.snapshot(cx).text(), "\n\n\na"));

    // Regression test: updating the display map does not crash when a
    // block is immediately followed by a multi-line inlay.
    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [(MultiBufferOffset(1)..MultiBufferOffset(1), "b")],
            None,
            cx,
        );
    });
    map.update(cx, |m, cx| assert_eq!(m.snapshot(cx).text(), "\n\n\nab"));
}

#[gpui::test]
async fn test_chunks(cx: &mut gpui::TestAppContext) {
    let text = r#"
            fn outer() {}

            mod module {
                fn inner() {}
            }"#
    .unindent();

    let theme = SyntaxTheme::new_test(vec![("mod.body", Hsla::red()), ("fn.name", Hsla::blue())]);
    let language = Arc::new(
        Language::new(
            LanguageConfig {
                name: "Test".into(),
                matcher: (LanguageMatcher {
                    path_suffixes: vec![".test".to_string()],
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(tree_sitter_rust::LANGUAGE.into()),
        )
        .with_highlights_query(
            r#"
                (mod_item name: (identifier) body: _ @mod.body)
                (function_item name: (identifier) @fn.name)
                "#,
        )
        .unwrap(),
    );
    language.set_theme(&theme);

    cx.update(|cx| {
        init_test(cx, &|s| {
            s.project.all_languages.defaults.tab_size = Some(2.try_into().unwrap())
        })
    });

    let buffer = cx.new(|cx| Buffer::local(text, cx).with_language(language, cx));
    cx.condition(&buffer, |buf, _| !buf.is_parsing()).await;
    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));

    let font_size = px(14.0);

    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer,
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(0)..DisplayRow(5), &map, &theme, cx)),
        vec![
            ("fn ".to_string(), None),
            ("outer".to_string(), Some(Hsla::blue())),
            ("() {}\n\nmod module ".to_string(), None),
            ("{\n    fn ".to_string(), Some(Hsla::red())),
            ("inner".to_string(), Some(Hsla::blue())),
            ("() {}\n}".to_string(), Some(Hsla::red())),
        ]
    );
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(3)..DisplayRow(5), &map, &theme, cx)),
        vec![
            ("    fn ".to_string(), Some(Hsla::red())),
            ("inner".to_string(), Some(Hsla::blue())),
            ("() {}\n}".to_string(), Some(Hsla::red())),
        ]
    );

    map.update(cx, |map, cx| {
        map.fold(
            vec![Crease::simple(
                MultiBufferPoint::new(0, 6)..MultiBufferPoint::new(3, 2),
                FoldPlaceholder::test(),
            )],
            cx,
        )
    });
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(0)..DisplayRow(2), &map, &theme, cx)),
        vec![
            ("fn ".to_string(), None),
            ("out".to_string(), Some(Hsla::blue())),
            ("⋯".to_string(), None),
            ("  fn ".to_string(), Some(Hsla::red())),
            ("inner".to_string(), Some(Hsla::blue())),
            ("() {}\n}".to_string(), Some(Hsla::red())),
        ]
    );
}

#[gpui::test]
async fn test_chunks_with_syntax_highlighting_across_blocks(cx: &mut gpui::TestAppContext) {
    cx.background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);

    let text = r#"
            const A: &str = "
                one
                two
                three
            ";
            const B: &str = "four";
        "#
    .unindent();

    let theme = SyntaxTheme::new_test(vec![
        ("string", Hsla::red()),
        ("punctuation", Hsla::blue()),
        ("keyword", Hsla::green()),
    ]);
    let language = Arc::new(
        Language::new(
            LanguageConfig {
                name: "Rust".into(),
                ..Default::default()
            },
            Some(tree_sitter_rust::LANGUAGE.into()),
        )
        .with_highlights_query(
            r#"
                (string_literal) @string
                "const" @keyword
                [":" ";"] @punctuation
                "#,
        )
        .unwrap(),
    );
    language.set_theme(&theme);

    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.new(|cx| Buffer::local(text, cx).with_language(language, cx));
    cx.condition(&buffer, |buf, _| !buf.is_parsing()).await;
    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));

    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer,
            font("Courier"),
            px(16.0),
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    // Insert two blocks in the middle of a multi-line string literal.
    // The second block has zero height.
    map.update(cx, |map, cx| {
        map.insert_blocks(
            [
                BlockProperties {
                    placement: BlockPlacement::Below(
                        buffer_snapshot.anchor_before(Point::new(1, 0)),
                    ),
                    height: Some(1),
                    style: BlockStyle::Sticky,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                },
                BlockProperties {
                    placement: BlockPlacement::Below(
                        buffer_snapshot.anchor_before(Point::new(2, 0)),
                    ),
                    height: None,
                    style: BlockStyle::Sticky,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                },
            ],
            cx,
        )
    });

    pretty_assertions::assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(0)..DisplayRow(7), &map, &theme, cx)),
        [
            ("const".into(), Some(Hsla::green())),
            (" A".into(), None),
            (":".into(), Some(Hsla::blue())),
            (" &str = ".into(), None),
            ("\"\n    one\n".into(), Some(Hsla::red())),
            ("\n".into(), None),
            ("    two\n    three\n\"".into(), Some(Hsla::red())),
            (";".into(), Some(Hsla::blue())),
            ("\n".into(), None),
            ("const".into(), Some(Hsla::green())),
            (" B".into(), None),
            (":".into(), Some(Hsla::blue())),
            (" &str = ".into(), None),
            ("\"four\"".into(), Some(Hsla::red())),
            (";".into(), Some(Hsla::blue())),
            ("\n".into(), None),
        ]
    );
}

#[gpui::test]
async fn test_chunks_with_diagnostics_across_blocks(cx: &mut gpui::TestAppContext) {
    cx.background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);

    let text = r#"
            struct A {
                b: usize;
            }
            const c: usize = 1;
        "#
    .unindent();

    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.new(|cx| Buffer::local(text, cx));

    buffer.update(cx, |buffer, cx| {
        buffer.update_diagnostics(
            LanguageServerId(0),
            DiagnosticSet::new(
                [DiagnosticEntry::new(
                    PointUtf16::new(0, 0)..PointUtf16::new(2, 1),
                    Diagnostic {
                        severity: lsp::DiagnosticSeverity::ERROR,
                        group_id: 1,
                        message: "hi".into(),
                        ..Default::default()
                    },
                )],
                buffer,
            ),
            cx,
        )
    });

    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));

    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer,
            font("Courier"),
            px(16.0),
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    let black = gpui::black().to_rgb();
    let red = gpui::red().to_rgb();

    // Insert a block in the middle of a multi-line diagnostic.
    map.update(cx, |map, cx| {
        map.highlight_text(
            HighlightKey::Editor,
            vec![
                buffer_snapshot.anchor_before(Point::new(3, 9))
                    ..buffer_snapshot.anchor_after(Point::new(3, 14)),
                buffer_snapshot.anchor_before(Point::new(3, 17))
                    ..buffer_snapshot.anchor_after(Point::new(3, 18)),
            ],
            red.into(),
            false,
            cx,
        );
        map.insert_blocks(
            [BlockProperties {
                placement: BlockPlacement::Below(buffer_snapshot.anchor_before(Point::new(1, 0))),
                height: Some(1),
                style: BlockStyle::Sticky,
                render: Arc::new(|_| div().into_any()),
                priority: 0,
            }],
            cx,
        )
    });

    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    let mut chunks = Vec::<(String, Option<lsp::DiagnosticSeverity>, Rgba)>::new();
    for chunk in snapshot.chunks(
        DisplayRow(0)..DisplayRow(5),
        LanguageAwareStyling {
            tree_sitter: true,
            diagnostics: true,
        },
        Default::default(),
    ) {
        let color = chunk
            .highlight_style
            .and_then(|style| style.color)
            .map_or(black, |color| color.to_rgb());
        if let Some((last_chunk, last_severity, last_color)) = chunks.last_mut()
            && *last_severity == chunk.diagnostic_severity
            && *last_color == color
        {
            last_chunk.push_str(chunk.text);
            continue;
        }

        chunks.push((chunk.text.to_string(), chunk.diagnostic_severity, color));
    }

    assert_eq!(
        chunks,
        [
            (
                "struct A {\n    b: usize;\n".into(),
                Some(lsp::DiagnosticSeverity::ERROR),
                black
            ),
            ("\n".into(), None, black),
            ("}".into(), Some(lsp::DiagnosticSeverity::ERROR), black),
            ("\nconst c: ".into(), None, black),
            ("usize".into(), None, red),
            (" = ".into(), None, black),
            ("1".into(), None, red),
            (";\n".into(), None, black),
        ]
    );
}

#[gpui::test]
async fn test_point_translation_with_replace_blocks(cx: &mut gpui::TestAppContext) {
    cx.background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);

    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.update(|cx| MultiBuffer::build_simple("abcde\nfghij\nklmno\npqrst", cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Courier"),
            px(16.0),
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    let snapshot = map.update(cx, |map, cx| {
        map.insert_blocks(
            [BlockProperties {
                placement: BlockPlacement::Replace(
                    buffer_snapshot.anchor_before(Point::new(1, 2))
                        ..=buffer_snapshot.anchor_after(Point::new(2, 3)),
                ),
                height: Some(4),
                style: BlockStyle::Fixed,
                render: Arc::new(|_| div().into_any()),
                priority: 0,
            }],
            cx,
        );
        map.snapshot(cx)
    });

    assert_eq!(snapshot.text(), "abcde\n\n\n\n\npqrst");

    let point_to_display_points = [
        (Point::new(1, 0), DisplayPoint::new(DisplayRow(1), 0)),
        (Point::new(2, 0), DisplayPoint::new(DisplayRow(1), 0)),
        (Point::new(3, 0), DisplayPoint::new(DisplayRow(5), 0)),
    ];
    for (buffer_point, display_point) in point_to_display_points {
        assert_eq!(
            snapshot.point_to_display_point(buffer_point, Bias::Left),
            display_point,
            "point_to_display_point({:?}, Bias::Left)",
            buffer_point
        );
        assert_eq!(
            snapshot.point_to_display_point(buffer_point, Bias::Right),
            display_point,
            "point_to_display_point({:?}, Bias::Right)",
            buffer_point
        );
    }

    let display_points_to_points = [
        (
            DisplayPoint::new(DisplayRow(1), 0),
            Point::new(1, 0),
            Point::new(2, 5),
        ),
        (
            DisplayPoint::new(DisplayRow(2), 0),
            Point::new(1, 0),
            Point::new(2, 5),
        ),
        (
            DisplayPoint::new(DisplayRow(3), 0),
            Point::new(1, 0),
            Point::new(2, 5),
        ),
        (
            DisplayPoint::new(DisplayRow(4), 0),
            Point::new(1, 0),
            Point::new(2, 5),
        ),
        (
            DisplayPoint::new(DisplayRow(5), 0),
            Point::new(3, 0),
            Point::new(3, 0),
        ),
    ];
    for (display_point, left_buffer_point, right_buffer_point) in display_points_to_points {
        assert_eq!(
            snapshot.display_point_to_point(display_point, Bias::Left),
            left_buffer_point,
            "display_point_to_point({:?}, Bias::Left)",
            display_point
        );
        assert_eq!(
            snapshot.display_point_to_point(display_point, Bias::Right),
            right_buffer_point,
            "display_point_to_point({:?}, Bias::Right)",
            display_point
        );
    }
}

#[gpui::test]
async fn test_chunks_with_soft_wrapping(cx: &mut gpui::TestAppContext) {
    cx.background_executor
        .set_block_on_ticks(usize::MAX..=usize::MAX);

    let text = r#"
            fn outer() {}

            mod module {
                fn inner() {}
            }"#
    .unindent();

    let theme = SyntaxTheme::new_test(vec![("mod.body", Hsla::red()), ("fn.name", Hsla::blue())]);
    let language = Arc::new(
        Language::new(
            LanguageConfig {
                name: "Test".into(),
                matcher: (LanguageMatcher {
                    path_suffixes: vec![".test".to_string()],
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(tree_sitter_rust::LANGUAGE.into()),
        )
        .with_highlights_query(
            r#"
                (mod_item name: (identifier) body: _ @mod.body)
                (function_item name: (identifier) @fn.name)
                "#,
        )
        .unwrap(),
    );
    language.set_theme(&theme);

    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.new(|cx| Buffer::local(text, cx).with_language(language, cx));
    cx.condition(&buffer, |buf, _| !buf.is_parsing()).await;
    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));

    let font_size = px(16.0);

    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer,
            font("Courier"),
            font_size,
            Some(px(40.0)),
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(0)..DisplayRow(5), &map, &theme, cx)),
        [
            ("fn \n".to_string(), None),
            ("oute".to_string(), Some(Hsla::blue())),
            ("\n".to_string(), None),
            ("r".to_string(), Some(Hsla::blue())),
            ("() \n{}\n\n".to_string(), None),
        ]
    );
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(3)..DisplayRow(5), &map, &theme, cx)),
        [("{}\n\n".to_string(), None)]
    );

    map.update(cx, |map, cx| {
        map.fold(
            vec![Crease::simple(
                MultiBufferPoint::new(0, 6)..MultiBufferPoint::new(3, 2),
                FoldPlaceholder::test(),
            )],
            cx,
        )
    });
    assert_eq!(
        cx.update(|cx| syntax_chunks(DisplayRow(1)..DisplayRow(4), &map, &theme, cx)),
        [
            ("out".to_string(), Some(Hsla::blue())),
            ("⋯\n".to_string(), None),
            ("  ".to_string(), Some(Hsla::red())),
            ("\n".to_string(), None),
            ("fn ".to_string(), Some(Hsla::red())),
            ("i".to_string(), Some(Hsla::blue())),
            ("\n".to_string(), None)
        ]
    );
}

#[gpui::test]
async fn test_chunks_with_text_highlights(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| init_test(cx, &|_| {}));

    let theme = SyntaxTheme::new_test(vec![("operator", Hsla::red()), ("string", Hsla::green())]);
    let language = Arc::new(
        Language::new(
            LanguageConfig {
                name: "Test".into(),
                matcher: (LanguageMatcher {
                    path_suffixes: vec![".test".to_string()],
                    ..Default::default()
                })
                .into(),
                ..Default::default()
            },
            Some(tree_sitter_rust::LANGUAGE.into()),
        )
        .with_highlights_query(
            r#"
                ":" @operator
                (string_literal) @string
                "#,
        )
        .unwrap(),
    );
    language.set_theme(&theme);

    let (text, highlighted_ranges) = marked_text_ranges(r#"constˇ «a»«:» B = "c «d»""#, false);

    let buffer = cx.new(|cx| Buffer::local(text, cx).with_language(language, cx));
    cx.condition(&buffer, |buf, _| !buf.is_parsing()).await;

    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));

    let font_size = px(16.0);
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer,
            font("Courier"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    let style = HighlightStyle {
        color: Some(Hsla::blue()),
        ..Default::default()
    };

    map.update(cx, |map, cx| {
        map.highlight_text(
            HighlightKey::Editor,
            highlighted_ranges
                .into_iter()
                .map(|range| MultiBufferOffset(range.start)..MultiBufferOffset(range.end))
                .map(|range| {
                    buffer_snapshot.anchor_before(range.start)
                        ..buffer_snapshot.anchor_before(range.end)
                })
                .collect(),
            style,
            false,
            cx,
        );
    });

    assert_eq!(
        cx.update(|cx| chunks(DisplayRow(0)..DisplayRow(10), &map, &theme, cx)),
        [
            ("const ".to_string(), None, None),
            ("a".to_string(), None, Some(Hsla::blue())),
            (":".to_string(), Some(Hsla::red()), Some(Hsla::blue())),
            (" B = ".to_string(), None, None),
            ("\"c ".to_string(), Some(Hsla::green()), None),
            ("d".to_string(), Some(Hsla::green()), Some(Hsla::blue())),
            ("\"".to_string(), Some(Hsla::green()), None),
        ]
    );
}

#[gpui::test]
fn test_clip_point(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    fn assert(text: &str, shift_right: bool, bias: Bias, cx: &mut gpui::App) {
        let (unmarked_snapshot, mut markers) = marked_display_snapshot(text, cx);

        match bias {
            Bias::Left => {
                if shift_right {
                    *markers[1].column_mut() += 1;
                }

                assert_eq!(unmarked_snapshot.clip_point(markers[1], bias), markers[0])
            }
            Bias::Right => {
                if shift_right {
                    *markers[0].column_mut() += 1;
                }

                assert_eq!(unmarked_snapshot.clip_point(markers[0], bias), markers[1])
            }
        };
    }

    use Bias::{Left, Right};
    assert("ˇˇα", false, Left, cx);
    assert("ˇˇα", true, Left, cx);
    assert("ˇˇα", false, Right, cx);
    assert("ˇαˇ", true, Right, cx);
    assert("ˇˇ✋", false, Left, cx);
    assert("ˇˇ✋", true, Left, cx);
    assert("ˇˇ✋", false, Right, cx);
    assert("ˇ✋ˇ", true, Right, cx);
    assert("ˇˇ🍐", false, Left, cx);
    assert("ˇˇ🍐", true, Left, cx);
    assert("ˇˇ🍐", false, Right, cx);
    assert("ˇ🍐ˇ", true, Right, cx);
    assert("ˇˇ\t", false, Left, cx);
    assert("ˇˇ\t", true, Left, cx);
    assert("ˇˇ\t", false, Right, cx);
    assert("ˇ\tˇ", true, Right, cx);
    assert(" ˇˇ\t", false, Left, cx);
    assert(" ˇˇ\t", true, Left, cx);
    assert(" ˇˇ\t", false, Right, cx);
    assert(" ˇ\tˇ", true, Right, cx);
    assert("   ˇˇ\t", false, Left, cx);
    assert("   ˇˇ\t", false, Right, cx);
}

#[gpui::test]
fn test_clip_at_line_ends(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    fn assert(text: &str, cx: &mut gpui::App) {
        let (mut unmarked_snapshot, markers) = marked_display_snapshot(text, cx);
        unmarked_snapshot.clip_at_line_ends = true;
        assert_eq!(
            unmarked_snapshot.clip_point(markers[1], Bias::Left),
            markers[0]
        );
    }

    assert("ˇˇ", cx);
    assert("ˇaˇ", cx);
    assert("aˇbˇ", cx);
    assert("aˇαˇ", cx);
}

#[gpui::test]
fn test_creases(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    let text = "aaa\nbbb\nccc\nddd\neee\nfff\nggg\nhhh\niii\njjj\nkkk\nlll";
    let buffer = MultiBuffer::build_simple(text, cx);
    let font_size = px(14.0);
    cx.new(|cx| {
        let mut map = DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        );
        let snapshot = map.buffer.read(cx).snapshot(cx);
        let range =
            snapshot.anchor_before(Point::new(2, 0))..snapshot.anchor_after(Point::new(3, 3));

        map.crease_map.insert(
            [Crease::inline(
                range,
                FoldPlaceholder::test(),
                |_row, _status, _toggle, _window, _cx| div(),
                |_row, _status, _window, _cx| div(),
            )],
            &map.buffer.read(cx).snapshot(cx),
        );

        map
    });
}

#[gpui::test]
fn test_tabs_with_multibyte_chars(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    let text = "✅\t\tα\nβ\t\n🏀β\t\tγ";
    let buffer = MultiBuffer::build_simple(text, cx);
    let font_size = px(14.0);

    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    let map = map.update(cx, |map, cx| map.snapshot(cx));
    assert_eq!(map.text(), "✅       α\nβ   \n🏀β      γ");
    assert_eq!(
        map.text_chunks(DisplayRow(0)).collect::<String>(),
        "✅       α\nβ   \n🏀β      γ"
    );
    assert_eq!(
        map.text_chunks(DisplayRow(1)).collect::<String>(),
        "β   \n🏀β      γ"
    );
    assert_eq!(
        map.text_chunks(DisplayRow(2)).collect::<String>(),
        "🏀β      γ"
    );

    let point = MultiBufferPoint::new(0, "✅\t\t".len() as u32);
    let display_point = DisplayPoint::new(DisplayRow(0), "✅       ".len() as u32);
    assert_eq!(point.to_display_point(&map), display_point);
    assert_eq!(display_point.to_point(&map), point);

    let point = MultiBufferPoint::new(1, "β\t".len() as u32);
    let display_point = DisplayPoint::new(DisplayRow(1), "β   ".len() as u32);
    assert_eq!(point.to_display_point(&map), display_point);
    assert_eq!(display_point.to_point(&map), point,);

    let point = MultiBufferPoint::new(2, "🏀β\t\t".len() as u32);
    let display_point = DisplayPoint::new(DisplayRow(2), "🏀β      ".len() as u32);
    assert_eq!(point.to_display_point(&map), display_point);
    assert_eq!(display_point.to_point(&map), point,);

    // Display points inside of expanded tabs
    assert_eq!(
        DisplayPoint::new(DisplayRow(0), "✅      ".len() as u32).to_point(&map),
        MultiBufferPoint::new(0, "✅\t".len() as u32),
    );
    assert_eq!(
        DisplayPoint::new(DisplayRow(0), "✅ ".len() as u32).to_point(&map),
        MultiBufferPoint::new(0, "✅".len() as u32),
    );

    // Clipping display points inside of multi-byte characters
    assert_eq!(
        map.clip_point(
            DisplayPoint::new(DisplayRow(0), "✅".len() as u32 - 1),
            Left
        ),
        DisplayPoint::new(DisplayRow(0), 0)
    );
    assert_eq!(
        map.clip_point(
            DisplayPoint::new(DisplayRow(0), "✅".len() as u32 - 1),
            Bias::Right
        ),
        DisplayPoint::new(DisplayRow(0), "✅".len() as u32)
    );
}

#[gpui::test]
fn test_max_point(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    let buffer = MultiBuffer::build_simple("aaa\n\t\tbbb", cx);
    let font_size = px(14.0);
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    assert_eq!(
        map.update(cx, |map, cx| map.snapshot(cx)).max_point(),
        DisplayPoint::new(DisplayRow(1), 11)
    )
}

fn syntax_chunks(
    rows: Range<DisplayRow>,
    map: &Entity<DisplayMap>,
    theme: &SyntaxTheme,
    cx: &mut App,
) -> Vec<(String, Option<Hsla>)> {
    chunks(rows, map, theme, cx)
        .into_iter()
        .map(|(text, color, _)| (text, color))
        .collect()
}

fn chunks(
    rows: Range<DisplayRow>,
    map: &Entity<DisplayMap>,
    theme: &SyntaxTheme,
    cx: &mut App,
) -> Vec<(String, Option<Hsla>, Option<Hsla>)> {
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    let mut chunks: Vec<(String, Option<Hsla>, Option<Hsla>)> = Vec::new();
    for chunk in snapshot.chunks(
        rows,
        LanguageAwareStyling {
            tree_sitter: true,
            diagnostics: true,
        },
        HighlightStyles::default(),
    ) {
        let syntax_color = chunk
            .syntax_highlight_id
            .and_then(|id| theme.get(id)?.color);

        let highlight_color = chunk.highlight_style.and_then(|style| style.color);
        if let Some((last_chunk, last_syntax_color, last_highlight_color)) = chunks.last_mut()
            && syntax_color == *last_syntax_color
            && highlight_color == *last_highlight_color
        {
            last_chunk.push_str(chunk.text);
            continue;
        }
        chunks.push((chunk.text.to_string(), syntax_color, highlight_color));
    }
    chunks
}

/// Asserts that every header-like block in the snapshot references a
/// buffer that is still present in the multibuffer: the invariant whose
/// violation panics at render time with "buffer snapshot not found for
/// excerpt boundary" (ZED-7G6).
#[track_caller]
fn assert_headers_resolve(snapshot: &DisplaySnapshot) {
    let end_row = DisplayRow(snapshot.max_point().row().0 + 1);
    for (row, block) in snapshot.blocks_in_range(DisplayRow(0)..end_row) {
        let excerpt = match block {
            Block::BufferHeader { excerpt, .. } | Block::ExcerptBoundary { excerpt, .. } => excerpt,
            Block::FoldedBuffer { first_excerpt, .. } => first_excerpt,
            _ => continue,
        };
        assert!(
            snapshot
                .buffer_snapshot()
                .buffer_for_id(excerpt.buffer_id())
                .is_some(),
            "stale header block {:?} at {row:?} references buffer {:?}, \
                 which is no longer in the multibuffer",
            block.id(),
            excerpt.buffer_id(),
        );
    }
}

/// Deterministic end-to-end regression test for ZED-7G6 ("buffer snapshot
/// not found for excerpt boundary"), driving a real `DisplayMap` with
/// ordinary operations. In a diff-backed multibuffer with all hunks
/// expanded, two folds inside an expanded deleted hunk are ordered only by
/// their diff base anchors. Replacing the diff's base text used to invert
/// that order (comparison filtered diff base anchors on validity, which
/// the base edit revoked for one anchor of the pair), silently unsorting
/// the fold map's persistent fold tree; subsequent syncs walked it with
/// forward-only cursors and emitted edits that misdescribed the changed
/// rows, until removing a buffer left its header block referencing a
/// buffer absent from the snapshot -- the state whose render-time
/// resolution panics.
///
/// On pre-fix code this fails in the display map layers' internal
/// checks; in production builds, where those checks don't run, the same
/// corruption propagated to the stale header instead.
#[gpui::test]
async fn test_removing_buffer_removes_header_after_diff_base_changes(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| init_test(cx, &|_| {}));

    fn excerpt_buffer(
        multibuffer: &Entity<MultiBuffer>,
        path: u64,
        buffer: &Entity<Buffer>,
        cx: &mut gpui::TestAppContext,
    ) {
        multibuffer.update(cx, |multibuffer, cx| {
            let max_point = buffer.read(cx).max_point();
            multibuffer.set_excerpts_for_path(
                PathKey::sorted(path),
                buffer.clone(),
                [Point::zero()..max_point],
                0,
                cx,
            );
        });
        cx.run_until_parked();
    }

    async fn set_base_text(
        diff: &Entity<buffer_diff::BufferDiff>,
        buffer: &Entity<Buffer>,
        base_text: &str,
        cx: &mut gpui::TestAppContext,
    ) {
        let snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
        diff.update(cx, |diff, cx| {
            diff.set_base_text(Some(base_text.to_string().into()), snapshot, cx)
        })
        .await;
        cx.run_until_parked();
    }

    #[track_caller]
    fn assert_headers(display_map: &Entity<DisplayMap>, cx: &mut gpui::TestAppContext) {
        cx.run_until_parked();
        let snapshot = display_map.update(cx, |display_map, cx| display_map.snapshot(cx));
        assert_headers_resolve(&snapshot);
    }

    let buffer_a = cx.new(|cx| Buffer::local("bbb\nccc\nddd\n", cx));
    let diff_a = cx.new(|cx| {
        buffer_diff::BufferDiff::new_with_base_text(
            "DEL1\nDEL2\nbbb\nccc\nddd\n",
            &buffer_a.read(cx).text_snapshot(),
            cx,
        )
    });
    let buffer_b = cx.new(|cx| Buffer::local("xxx\nyyy\n", cx));
    let buffer_b_id = buffer_b.read_with(cx, |buffer, _| buffer.remote_id());
    let multibuffer = cx.new(|cx| {
        let mut multibuffer = MultiBuffer::new(language::Capability::ReadWrite);
        multibuffer.set_all_diff_hunks_expanded(cx);
        multibuffer
    });
    excerpt_buffer(&multibuffer, 0, &buffer_a, cx);
    excerpt_buffer(&multibuffer, 1, &buffer_b, cx);
    multibuffer.update(cx, |multibuffer, cx| {
        multibuffer.add_diff(diff_a.clone(), cx);
    });
    cx.run_until_parked();

    let display_map = cx.new(|cx| {
        DisplayMap::new(
            multibuffer.clone(),
            test_font(),
            px(14.0),
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });
    assert_headers(&display_map, cx);

    // Two folds inside the expanded deleted hunk (rows 0 and 1 are
    // materialized from the base text), sharing a buffer position and
    // ordered only by their diff base anchors: a narrow fold within
    // "DEL1", then a wider fold from "DEL2" into the buffer's own rows.
    display_map.update(cx, |display_map, cx| {
        display_map.fold(
            vec![
                Crease::simple(Point::new(0, 1)..Point::new(1, 0), FoldPlaceholder::test()),
                Crease::simple(Point::new(1, 1)..Point::new(2, 2), FoldPlaceholder::test()),
            ],
            cx,
        );
    });
    assert_headers(&display_map, cx);

    // Keep "DEL1" (the first fold's base anchors survive) but delete
    // "DEL2" (the second fold's start anchor is tombstoned): the folds'
    // relative order must not change.
    set_base_text(&diff_a, &buffer_a, "DEL1\nbbb\nccc\nddd\n", cx).await;
    assert_headers(&display_map, cx);

    // Churn the buffers, the diff base, and buffer B's excerpts the way
    // the original fuzz sequence did, syncing the display map after each
    // group of operations.
    multibuffer.update(cx, |multibuffer, cx| {
        multibuffer.remove_excerpts_for_buffer(buffer_b_id, cx);
    });
    buffer_a.update(cx, |buffer, cx| {
        buffer.edit([(4..5, "")], None, cx);
    });
    assert_headers(&display_map, cx);

    excerpt_buffer(&multibuffer, 1, &buffer_b, cx);
    set_base_text(&diff_a, &buffer_a, "DEL1\nbbb\nccc\nddd\n", cx).await;
    buffer_a.update(cx, |buffer, cx| {
        buffer.edit([(1..1, "Q\n")], None, cx);
    });
    assert_headers(&display_map, cx);

    set_base_text(&diff_a, &buffer_a, "DEL1\nbbb\nccc\nddd\n", cx).await;
    assert_headers(&display_map, cx);

    set_base_text(&diff_a, &buffer_a, "DEL2\nbbb\nccc\nddd\n", cx).await;
    buffer_a.update(cx, |buffer, cx| {
        buffer.edit([(2..2, "Q\n")], None, cx);
    });
    assert_headers(&display_map, cx);

    multibuffer.update(cx, |multibuffer, cx| {
        multibuffer.remove_excerpts_for_buffer(buffer_b_id, cx);
    });
    excerpt_buffer(&multibuffer, 1, &buffer_b, cx);
    assert_headers(&display_map, cx);

    // Removing B must remove its header block: with the fold tree
    // corrupted, the removal edit's rows were misdescribed by the time
    // they reached the block map, B's header row went uncovered, and the
    // header survived pointing at a buffer absent from the snapshot.
    multibuffer.update(cx, |multibuffer, cx| {
        multibuffer.remove_excerpts_for_buffer(buffer_b_id, cx);
    });
    assert_headers(&display_map, cx);
}

fn init_test(cx: &mut App, f: &dyn Fn(&mut SettingsContent)) {
    let settings = SettingsStore::test(cx);
    cx.set_global(settings);
    crate::init(cx);
    theme_settings::init(LoadThemes::JustBase, cx);
    cx.update_global::<SettingsStore, _>(|store, cx| {
        store.update_user_settings(cx, f);
    });
}

#[gpui::test]
fn test_isomorphic_display_point_ranges_for_buffer_range(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| init_test(cx, &|_| {}));

    let buffer = cx.new(|cx| Buffer::local("let x = 5;\n", cx));
    let buffer = cx.new(|cx| MultiBuffer::singleton(buffer, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, cx| buffer.snapshot(cx));

    let font_size = px(14.0);
    let map = cx.new(|cx| {
        DisplayMap::new(
            buffer.clone(),
            font("Helvetica"),
            font_size,
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    // Without inlays, a buffer range maps to a single display range.
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    let ranges = snapshot.isomorphic_display_point_ranges_for_buffer_range(
        MultiBufferOffset(4)..MultiBufferOffset(9),
    );
    assert_eq!(ranges.len(), 1);
    // "x = 5" is columns 4..9 with no inlays shifting anything.
    assert_eq!(ranges[0].start, DisplayPoint::new(DisplayRow(0), 4));
    assert_eq!(ranges[0].end, DisplayPoint::new(DisplayRow(0), 9));

    // Insert a 4-char inlay hint ": i32" at buffer offset 5 (after "x").
    map.update(cx, |map, cx| {
        map.splice_inlays(
            &[],
            vec![Inlay::mock_hint(
                0,
                buffer_snapshot.anchor_after(MultiBufferOffset(5)),
                ": i32",
            )],
            cx,
        );
    });
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    assert_eq!(snapshot.text(), "let x: i32 = 5;\n");

    // A buffer range [4..9] ("x = 5") now spans across the inlay.
    // It should be split into two display ranges that skip the inlay text.
    let ranges = snapshot.isomorphic_display_point_ranges_for_buffer_range(
        MultiBufferOffset(4)..MultiBufferOffset(9),
    );
    assert_eq!(
        ranges.len(),
        2,
        "expected the range to be split around the inlay, got: {:?}",
        ranges,
    );
    // First sub-range: buffer [4, 5) → "x" at display columns 4..5
    assert_eq!(ranges[0].start, DisplayPoint::new(DisplayRow(0), 4));
    assert_eq!(ranges[0].end, DisplayPoint::new(DisplayRow(0), 5));
    // Second sub-range: buffer [5, 9) → " = 5" at display columns 10..14
    // (shifted right by the 5-char ": i32" inlay)
    assert_eq!(ranges[1].start, DisplayPoint::new(DisplayRow(0), 10));
    assert_eq!(ranges[1].end, DisplayPoint::new(DisplayRow(0), 14));

    // A range entirely before the inlay is not split.
    let ranges = snapshot.isomorphic_display_point_ranges_for_buffer_range(
        MultiBufferOffset(0)..MultiBufferOffset(5),
    );
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].start, DisplayPoint::new(DisplayRow(0), 0));
    assert_eq!(ranges[0].end, DisplayPoint::new(DisplayRow(0), 5));

    // A range entirely after the inlay is not split.
    let ranges = snapshot.isomorphic_display_point_ranges_for_buffer_range(
        MultiBufferOffset(5)..MultiBufferOffset(9),
    );
    assert_eq!(ranges.len(), 1);
    assert_eq!(ranges[0].start, DisplayPoint::new(DisplayRow(0), 10));
    assert_eq!(ranges[0].end, DisplayPoint::new(DisplayRow(0), 14));

    map.update(cx, |map, cx| {
        map.splice_inlays(
            &[InlayId::Hint(0)],
            vec![
                Inlay::mock_hint(1, buffer_snapshot.anchor_after(MultiBufferOffset(5)), "L"),
                Inlay::mock_hint(2, buffer_snapshot.anchor_before(MultiBufferOffset(5)), "R"),
                Inlay::mock_hint(3, buffer_snapshot.anchor_after(MultiBufferOffset(7)), "I"),
            ],
            cx,
        );
    });
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));

    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(4)..MultiBufferOffset(5),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 4)..DisplayPoint::new(DisplayRow(0), 5)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(5)..MultiBufferOffset(6),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 7)..DisplayPoint::new(DisplayRow(0), 8)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(4)..MultiBufferOffset(6),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 4)..DisplayPoint::new(DisplayRow(0), 8)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(6)..MultiBufferOffset(7),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 8)..DisplayPoint::new(DisplayRow(0), 9)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(7)..MultiBufferOffset(8),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 10)..DisplayPoint::new(DisplayRow(0), 11)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(4)..MultiBufferOffset(9),
        ),
        Some(DisplayPoint::new(DisplayRow(0), 4)..DisplayPoint::new(DisplayRow(0), 12)),
    );
    assert_eq!(
        snapshot.contiguous_display_point_range_for_buffer_range(
            MultiBufferOffset(5)..MultiBufferOffset(5),
        ),
        None,
    );
}

#[test]
fn test_highlight_invisibles_preserves_compound_emojis() {
    let editor_style = EditorStyle::default();

    let pilot_emoji = "🧑\u{200d}✈\u{fe0f}";
    let chunk = HighlightedChunk {
        text: pilot_emoji,
        style: None,
        diagnostic_underline_severity: None,
        is_tab: false,
        is_inlay: false,
        replacement: None,
    };

    let chunks: Vec<_> = chunk
        .highlight_invisibles(&editor_style)
        .map(|chunk| chunk.text.to_string())
        .collect();

    assert_eq!(
        chunks.concat(),
        pilot_emoji,
        "all text bytes must be preserved"
    );
    assert_eq!(
        chunks.len(),
        1,
        "compound emoji should not be split into multiple chunks, got: {:?}",
        chunks,
    );
}

/// Regression test: Creating a DisplayMap when the MultiBuffer has pending
/// unsynced changes should not cause a desync between the subscription edits
/// and the InlayMap's buffer state.
///
/// The bug occurred because:
/// 1. DisplayMap::new created a subscription first
/// 2. Then called snapshot() which synced and published edits
/// 3. InlayMap was created with the post-sync snapshot
/// 4. But the subscription captured the sync edits, leading to double-application
#[gpui::test]
fn test_display_map_subscription_ordering(cx: &mut gpui::App) {
    init_test(cx, &|_| {});

    // Create a buffer with some initial text
    let buffer = cx.new(|cx| Buffer::local("initial", cx));
    let multibuffer = cx.new(|cx| MultiBuffer::singleton(buffer.clone(), cx));

    // Edit the buffer. This sets buffer_changed_since_sync = true.
    // Importantly, do NOT call multibuffer.snapshot() yet.
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(0..0, "prefix ")], None, cx);
    });

    // Create the DisplayMap. In the buggy code, this would:
    // 1. Create subscription (empty)
    // 2. Call snapshot() which syncs and publishes edits E1
    // 3. Create InlayMap with post-E1 snapshot
    // 4. Subscription now has E1, but InlayMap is already at post-E1 state
    let map = cx.new(|cx| {
        DisplayMap::new(
            multibuffer.clone(),
            font("Helvetica"),
            px(14.0),
            None,
            1,
            1,
            FoldPlaceholder::test(),
            DiagnosticSeverity::Warning,
            cx,
        )
    });

    // Verify initial state is correct
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    assert_eq!(snapshot.text(), "prefix initial");

    // Make another edit
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(7..7, "more ")], None, cx);
    });

    // This would crash in the buggy code because:
    // - InlayMap expects edits from V1 to V2
    // - But subscription has E1 ∘ E2 (from V0 to V2)
    // - The calculation `buffer_edit.new.end + (cursor.end().0 - buffer_edit.old.end)`
    //   would produce an offset exceeding the buffer length
    let snapshot = map.update(cx, |map, cx| map.snapshot(cx));
    assert_eq!(snapshot.text(), "prefix more initial");
}
