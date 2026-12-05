use std::{any::TypeId, sync::Arc};

use buffer_diff::BufferDiff;
use collections::{HashMap, HashSet};
use fs::FakeFs;
use gpui::{AppContext as _, Entity, Pixels, VisualTestContext};
use gpui::{BorrowAppContext as _, Element as _};
use language::language_settings::SoftWrap;
use language::{Buffer, Capability};
use multi_buffer::{MultiBuffer, PathKey};
use pretty_assertions::assert_eq;
use project::Project;
use rand::rngs::StdRng;
use settings::{DiffViewStyle, SettingsStore};
use ui::{VisualContext as _, div, px};
use util::rel_path::rel_path;
use workspace::{Item, MultiWorkspace};

use crate::display_map::{BlockPlacement, BlockProperties, BlockStyle, Crease, FoldPlaceholder};
use crate::inlays::Inlay;
use crate::test::{editor_content_with_blocks_and_width, set_block_content_for_tests};
use crate::{Editor, SplittableEditor};
use multi_buffer::MultiBufferOffset;

async fn init_test(
    cx: &mut gpui::TestAppContext,
    soft_wrap: SoftWrap,
    style: DiffViewStyle,
) -> (Entity<SplittableEditor>, &mut VisualTestContext) {
    cx.update(|cx| {
        let store = SettingsStore::test(cx);
        cx.set_global(store);
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.diff_view_style = Some(style);
                // The soft-wrap expectations assume a gutter wide enough for four digits.
                settings
                    .editor
                    .gutter
                    .get_or_insert_default()
                    .min_line_number_digits = Some(4);
            });
        });
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        crate::init(cx);
    });
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs as Arc<dyn fs::Fs>, [], cx).await;
    let (multi_workspace, cx) =
        cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = multi_workspace.read_with(cx, |mw, _| mw.workspace().clone());
    let rhs_multibuffer = cx.new(|cx| {
        let mut multibuffer = MultiBuffer::new(Capability::ReadWrite);
        multibuffer.set_all_diff_hunks_expanded(cx);
        multibuffer
    });
    let editor = cx.new_window_entity(|window, cx| {
        let editor = SplittableEditor::new(
            style,
            rhs_multibuffer.clone(),
            project.clone(),
            workspace,
            window,
            cx,
        );
        editor.update_editors(cx, |editor, cx| {
            editor.set_soft_wrap_mode(soft_wrap, cx);
        });
        editor
    });
    (editor, cx)
}

fn buffer_with_diff(
    base_text: &str,
    current_text: &str,
    cx: &mut VisualTestContext,
) -> (Entity<Buffer>, Entity<BufferDiff>) {
    let buffer = cx.new(|cx| Buffer::local(current_text.to_string(), cx));
    let diff = cx
        .new(|cx| BufferDiff::new_with_base_text(base_text, &buffer.read(cx).text_snapshot(), cx));
    (buffer, diff)
}

#[track_caller]
fn assert_split_content(
    editor: &Entity<SplittableEditor>,
    expected_rhs: String,
    expected_lhs: String,
    cx: &mut VisualTestContext,
) {
    assert_split_content_with_widths(
        editor,
        px(3000.0),
        px(3000.0),
        expected_rhs,
        expected_lhs,
        cx,
    );
}

#[track_caller]
fn assert_split_content_with_widths(
    editor: &Entity<SplittableEditor>,
    rhs_width: Pixels,
    lhs_width: Pixels,
    expected_rhs: String,
    expected_lhs: String,
    cx: &mut VisualTestContext,
) {
    let (rhs_editor, lhs_editor) = editor.update(cx, |editor, _cx| {
        let lhs = editor.lhs.as_ref().expect("should have lhs editor");
        (editor.rhs_editor.clone(), lhs.editor.clone())
    });

    // Make sure both sides learn if the other has soft-wrapped
    let _ = editor_content_with_blocks_and_width(&rhs_editor, rhs_width, cx);
    cx.run_until_parked();
    let _ = editor_content_with_blocks_and_width(&lhs_editor, lhs_width, cx);
    cx.run_until_parked();

    let rhs_content = editor_content_with_blocks_and_width(&rhs_editor, rhs_width, cx);
    let lhs_content = editor_content_with_blocks_and_width(&lhs_editor, lhs_width, cx);

    if rhs_content != expected_rhs || lhs_content != expected_lhs {
        editor.update(cx, |editor, cx| editor.debug_print(cx));
    }

    assert_eq!(rhs_content, expected_rhs, "rhs");
    assert_eq!(lhs_content, expected_lhs, "lhs");
}

#[gpui::test(iterations = 25)]
async fn test_random_split_editor(mut rng: StdRng, cx: &mut gpui::TestAppContext) {
    use multi_buffer::ExpandExcerptDirection;
    use rand::prelude::*;
    use util::RandomCharIter;

    let (editor, cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;
    let operations = std::env::var("OPERATIONS")
        .map(|i| i.parse().expect("invalid `OPERATIONS` variable"))
        .unwrap_or(10);
    let rng = &mut rng;
    for _ in 0..operations {
        let buffers = editor.update(cx, |editor, cx| {
            editor.rhs_editor.read(cx).buffer().read(cx).all_buffers()
        });

        if buffers.is_empty() {
            log::info!("creating initial buffer");
            let len = rng.random_range(200..1000);
            let base_text: String = RandomCharIter::new(&mut *rng).take(len).collect();
            let buffer = cx.new(|cx| Buffer::local(base_text.clone(), cx));
            let buffer_snapshot = buffer.read_with(cx, |b, _| b.text_snapshot());
            let diff =
                cx.new(|cx| BufferDiff::new_with_base_text(&base_text, &buffer_snapshot, cx));
            let edit_count = rng.random_range(3..8);
            buffer.update(cx, |buffer, cx| {
                buffer.randomly_edit(rng, edit_count, cx);
            });
            let buffer_snapshot = buffer.read_with(cx, |b, _| b.text_snapshot());
            diff.update(cx, |diff, cx| {
                diff.recalculate_diff_sync(&buffer_snapshot, cx);
            });
            let diff_snapshot = diff.read_with(cx, |diff, cx| diff.snapshot(cx));
            let ranges = diff_snapshot
                .hunks(&buffer_snapshot)
                .map(|hunk| hunk.range)
                .collect::<Vec<_>>();
            let context_lines = rng.random_range(0..2);
            editor.update(cx, |editor, cx| {
                let path = PathKey::for_buffer(&buffer, cx);
                editor.update_excerpts_for_path(path, buffer, ranges, context_lines, diff, cx);
            });
            editor.update(cx, |editor, cx| {
                editor.check_invariants(true, cx);
            });
            continue;
        }

        let mut quiesced = false;

        match rng.random_range(0..100) {
            0..=14 if buffers.len() < 6 => {
                log::info!("creating new buffer and setting excerpts");
                let len = rng.random_range(200..1000);
                let base_text: String = RandomCharIter::new(&mut *rng).take(len).collect();
                let buffer = cx.new(|cx| Buffer::local(base_text.clone(), cx));
                let buffer_snapshot = buffer.read_with(cx, |b, _| b.text_snapshot());
                let diff =
                    cx.new(|cx| BufferDiff::new_with_base_text(&base_text, &buffer_snapshot, cx));
                let edit_count = rng.random_range(3..8);
                buffer.update(cx, |buffer, cx| {
                    buffer.randomly_edit(rng, edit_count, cx);
                });
                let buffer_snapshot = buffer.read_with(cx, |b, _| b.text_snapshot());
                diff.update(cx, |diff, cx| {
                    diff.recalculate_diff_sync(&buffer_snapshot, cx);
                });
                let diff_snapshot = diff.read_with(cx, |diff, cx| diff.snapshot(cx));
                let ranges = diff_snapshot
                    .hunks(&buffer_snapshot)
                    .map(|hunk| hunk.range)
                    .collect::<Vec<_>>();
                let context_lines = rng.random_range(0..2);
                editor.update(cx, |editor, cx| {
                    let path = PathKey::for_buffer(&buffer, cx);
                    editor.update_excerpts_for_path(path, buffer, ranges, context_lines, diff, cx);
                });
            }
            15..=29 => {
                log::info!("randomly editing multibuffer");
                let edit_count = rng.random_range(1..5);
                editor.update(cx, |editor, cx| {
                    editor.rhs_multibuffer.update(cx, |multibuffer, cx| {
                        multibuffer.randomly_edit(rng, edit_count, cx);
                    });
                });
            }
            30..=44 => {
                log::info!("randomly editing individual buffer");
                let buffer = buffers.iter().choose(rng).unwrap();
                let edit_count = rng.random_range(1..3);
                buffer.update(cx, |buffer, cx| {
                    buffer.randomly_edit(rng, edit_count, cx);
                });
            }
            45..=54 => {
                log::info!("recalculating diff and resetting excerpts for single buffer");
                let buffer = buffers.iter().choose(rng).unwrap();
                let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
                let diff = editor.update(cx, |editor, cx| {
                    editor
                        .rhs_multibuffer
                        .read(cx)
                        .diff_for(buffer.read(cx).remote_id())
                        .unwrap()
                });
                diff.update(cx, |diff, cx| {
                    diff.recalculate_diff_sync(&buffer_snapshot, cx);
                });
                cx.run_until_parked();
                let diff_snapshot = diff.read_with(cx, |diff, cx| diff.snapshot(cx));
                let ranges = diff_snapshot
                    .hunks(&buffer_snapshot)
                    .map(|hunk| hunk.range)
                    .collect::<Vec<_>>();
                let context_lines = rng.random_range(0..2);
                let buffer = buffer.clone();
                editor.update(cx, |editor, cx| {
                    let path = PathKey::for_buffer(&buffer, cx);
                    editor.update_excerpts_for_path(path, buffer, ranges, context_lines, diff, cx);
                });
            }
            55..=64 => {
                log::info!("randomly undoing/redoing in single buffer");
                let buffer = buffers.iter().choose(rng).unwrap();
                buffer.update(cx, |buffer, cx| {
                    buffer.randomly_undo_redo(rng, cx);
                });
            }
            65..=74 => {
                log::info!("removing excerpts for a random path");
                let ids = editor.update(cx, |editor, cx| {
                    let snapshot = editor.rhs_multibuffer.read(cx).snapshot(cx);
                    snapshot.all_buffer_ids().collect::<Vec<_>>()
                });
                if let Some(id) = ids.choose(rng) {
                    editor.update(cx, |editor, cx| {
                        let snapshot = editor.rhs_multibuffer.read(cx).snapshot(cx);
                        let path = snapshot.path_for_buffer(*id).unwrap();
                        editor.remove_excerpts_for_path(path.clone(), cx);
                    });
                }
            }
            75..=79 => {
                log::info!("unsplit, scroll stale lhs, and resplit");
                let Some(lhs_editor) = editor.update(cx, |editor, _cx| {
                    editor.lhs.as_ref().map(|lhs| lhs.editor.clone())
                }) else {
                    continue;
                };
                let lhs_max_row = lhs_editor.update(cx, |editor, cx| {
                    editor.display_snapshot(cx).max_point().row().0
                });
                editor.update_in(cx, |editor, window, cx| {
                    editor.unsplit(window, cx);
                });
                cx.run_until_parked();

                if lhs_max_row > 0 {
                    lhs_editor.update_in(cx, |editor, window, cx| {
                        editor.set_scroll_position(gpui::Point::new(0., 1.), window, cx);
                    });
                    editor.update(cx, |editor, cx| {
                        editor.check_invariants(false, cx);
                    });
                }

                editor.update_in(cx, |editor, window, cx| {
                    editor.split(window, cx);
                });
            }
            80..=89 => {
                let snapshot = editor.update(cx, |editor, cx| {
                    editor.rhs_multibuffer.read(cx).snapshot(cx)
                });
                let excerpts = snapshot.excerpts().collect::<Vec<_>>();
                if !excerpts.is_empty() {
                    let count = rng.random_range(1..=excerpts.len().min(3));
                    let chosen: Vec<_> = excerpts.choose_multiple(rng, count).cloned().collect();
                    let line_count = rng.random_range(1..5);
                    log::info!("expanding {count} excerpts by {line_count} lines");
                    editor.update(cx, |editor, cx| {
                        editor.expand_excerpts(
                            chosen.into_iter().map(|excerpt| {
                                snapshot.anchor_in_excerpt(excerpt.context.start).unwrap()
                            }),
                            line_count,
                            ExpandExcerptDirection::UpAndDown,
                            cx,
                        );
                    });
                }
            }
            _ => {
                log::info!("quiescing");
                for buffer in buffers {
                    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
                    let diff = editor.update(cx, |editor, cx| {
                        editor
                            .rhs_multibuffer
                            .read(cx)
                            .diff_for(buffer.read(cx).remote_id())
                            .unwrap()
                    });
                    diff.update(cx, |diff, cx| {
                        diff.recalculate_diff_sync(&buffer_snapshot, cx);
                    });
                    cx.run_until_parked();
                    let diff_snapshot = diff.read_with(cx, |diff, cx| diff.snapshot(cx));
                    let ranges = diff_snapshot
                        .hunks(&buffer_snapshot)
                        .map(|hunk| hunk.range)
                        .collect::<Vec<_>>();
                    editor.update(cx, |editor, cx| {
                        let path = PathKey::for_buffer(&buffer, cx);
                        editor.update_excerpts_for_path(path, buffer, ranges, 2, diff, cx);
                    });
                }
                quiesced = true;
            }
        }

        editor.update(cx, |editor, cx| {
            editor.check_invariants(quiesced, cx);
        });
    }
}

#[gpui::test]
async fn test_expand_excerpt_with_hunk_before_excerpt_start(cx: &mut gpui::TestAppContext) {
    use rope::Point;

    let (editor, cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "aaaaaaa rest_of_line\nsecond_line\nthird_line\nfourth_line";
    let current_text = "aaaaaaa rest_of_line\nsecond_line\nMODIFIED\nfourth_line";
    let (buffer, diff) = buffer_with_diff(base_text, current_text, cx);

    let buffer_snapshot = buffer.read_with(cx, |b, _| b.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });
    cx.run_until_parked();

    let diff_snapshot = diff.read_with(cx, |diff, cx| diff.snapshot(cx));
    let ranges = diff_snapshot
        .hunks(&buffer_snapshot)
        .map(|hunk| hunk.range)
        .collect::<Vec<_>>();

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(path, buffer.clone(), ranges, 0, diff.clone(), cx);
    });
    cx.run_until_parked();

    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [(Point::new(0, 7)..Point::new(1, 7), "\nnew_line\n")],
            None,
            cx,
        );
    });

    let excerpts = editor.update(cx, |editor, cx| {
        let snapshot = editor.rhs_multibuffer.read(cx).snapshot(cx);
        snapshot
            .excerpts()
            .map(|excerpt| snapshot.anchor_in_excerpt(excerpt.context.start).unwrap())
            .collect::<Vec<_>>()
    });
    editor.update(cx, |editor, cx| {
        editor.expand_excerpts(
            excerpts.into_iter(),
            2,
            multi_buffer::ExpandExcerptDirection::UpAndDown,
            cx,
        );
    });
}

#[gpui::test]
async fn test_basic_alignment(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
            eee
            fff
        "
    .unindent();
    let current_text = "
            aaa
            ddd
            eee
            fff
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            § spacer
            § spacer
            ddd
            eee
            fff"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee
            fff"
        .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(3, 0)..Point::new(3, 3), "FFF")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            § spacer
            § spacer
            ddd
            eee
            FFF"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee
            fff"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            § spacer
            § spacer
            ddd
            eee
            FFF"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee
            fff"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_deleting_unmodified_lines(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text1 = "
            aaa
            bbb
            ccc
            ddd
            eee"
    .unindent();

    let base_text2 = "
            fff
            ggg
            hhh
            iii
            jjj"
    .unindent();

    let (buffer1, diff1) = buffer_with_diff(&base_text1, &base_text1, &mut cx);
    let (buffer2, diff2) = buffer_with_diff(&base_text2, &base_text2, &mut cx);

    editor.update(cx, |editor, cx| {
        let path1 = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path1,
            buffer1.clone(),
            vec![Point::new(0, 0)..buffer1.read(cx).max_point()],
            0,
            diff1.clone(),
            cx,
        );
        let path2 = PathKey::sorted(1);
        editor.update_excerpts_for_path(
            path2,
            buffer2.clone(),
            vec![Point::new(0, 0)..buffer2.read(cx).max_point()],
            1,
            diff2.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    buffer1.update(cx, |buffer, cx| {
        buffer.edit(
            [
                (Point::new(0, 0)..Point::new(1, 0), ""),
                (Point::new(3, 0)..Point::new(4, 0), ""),
            ],
            None,
            cx,
        );
    });
    buffer2.update(cx, |buffer, cx| {
        buffer.edit(
            [
                (Point::new(0, 0)..Point::new(1, 0), ""),
                (Point::new(3, 0)..Point::new(4, 0), ""),
            ],
            None,
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § spacer
            eee
            § <no file>
            § -----
            § spacer
            ggg
            hhh
            § spacer
            jjj"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee
            § <no file>
            § -----
            fff
            ggg
            hhh
            iii
            jjj"
        .unindent(),
        &mut cx,
    );

    let buffer1_snapshot = buffer1.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff1.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer1_snapshot, cx);
    });
    let buffer2_snapshot = buffer2.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff2.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer2_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § spacer
            eee
            § <no file>
            § -----
            § spacer
            ggg
            hhh
            § spacer
            jjj"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee
            § <no file>
            § -----
            fff
            ggg
            hhh
            iii
            jjj"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_deleting_added_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
        "
    .unindent();

    let current_text = "
            aaa
            NEW1
            NEW2
            ccc
            ddd
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            NEW1
            NEW2
            ccc
            ddd"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer
            ccc
            ddd"
        .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(2, 0)..Point::new(3, 0), "")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            NEW1
            ccc
            ddd"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            NEW1
            ccc
            ddd"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_inserting_consecutive_blank_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb





            ccc
            ddd
        "
    .unindent();
    let current_text = "
            aaa
            bbb





            CCC
            ddd
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(1, 3)..Point::new(1, 3), "\n")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb






            CCC
            ddd"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer





            ccc
            ddd"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb






            CCC
            ddd"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb





            ccc
            § spacer
            ddd"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_reverting_deletion_hunk(cx: &mut gpui::TestAppContext) {
    use git::Restore;
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
            eee
        "
    .unindent();
    let current_text = "
            aaa
            ddd
            eee
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            § spacer
            § spacer
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    let rhs_editor = editor.update(cx, |editor, _cx| editor.rhs_editor.clone());
    cx.update_window_entity(&rhs_editor, |editor, window, cx| {
        editor.change_selections(crate::SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(1, 0)..Point::new(1, 0)]);
        });
        editor.git_restore(&Restore, window, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_deleting_added_lines(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            old1
            old2
            old3
            old4
            zzz
        "
    .unindent();

    let current_text = "
            aaa
            new1
            new2
            new3
            new4
            zzz
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [
                (Point::new(2, 0)..Point::new(3, 0), ""),
                (Point::new(4, 0)..Point::new(5, 0), ""),
            ],
            None,
            cx,
        );
    });
    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            new1
            new3
            § spacer
            § spacer
            zzz"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            old1
            old2
            old3
            old4
            zzz"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            new1
            new3
            § spacer
            § spacer
            zzz"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            old1
            old2
            old3
            old4
            zzz"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_soft_wrap_at_end_of_excerpt(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let text = "aaaa bbbb cccc dddd eeee ffff";

    let (buffer1, diff1) = buffer_with_diff(text, text, &mut cx);
    let (buffer2, diff2) = buffer_with_diff(text, text, &mut cx);

    editor.update(cx, |editor, cx| {
        let end = Point::new(0, text.len() as u32);
        let path1 = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path1,
            buffer1.clone(),
            vec![Point::new(0, 0)..end],
            0,
            diff1.clone(),
            cx,
        );
        let path2 = PathKey::sorted(1);
        editor.update_excerpts_for_path(
            path2,
            buffer2.clone(),
            vec![Point::new(0, 0)..end],
            0,
            diff2.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(200.0),
        px(400.0),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_soft_wrap_before_modification_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaaa bbbb cccc dddd eeee ffff
            old line one
            old line two
        "
    .unindent();

    let current_text = "
            aaaa bbbb cccc dddd eeee ffff
            new line
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(200.0),
        px(400.0),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            new line
            § spacer"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            old line one
            old line two"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_soft_wrap_before_deletion_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaaa bbbb cccc dddd eeee ffff
            deleted line one
            deleted line two
            after
        "
    .unindent();

    let current_text = "
            aaaa bbbb cccc dddd eeee ffff
            after
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            § spacer
            § spacer
            § spacer
            § spacer
            after"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            deleted line\x20
            one
            deleted line\x20
            two
            after"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_soft_wrap_spacer_after_editing_second_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let text = "
            aaaa bbbb cccc dddd eeee ffff
            short
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&text, &text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            short"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            short"
            .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(1, 0)..Point::new(1, 5), "modified")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            modified"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            short"
            .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            modified"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            short"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_no_base_text(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let (buffer1, diff1) = buffer_with_diff("xxx\nyyy", "xxx\nyyy", &mut cx);

    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let buffer2 = cx.new(|cx| Buffer::local(current_text.to_string(), cx));
    let diff2 = cx.new(|cx| BufferDiff::new(&buffer2.read(cx).text_snapshot(), None, None, cx));

    editor.update(cx, |editor, cx| {
        let path1 = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path1,
            buffer1.clone(),
            vec![Point::new(0, 0)..buffer1.read(cx).max_point()],
            0,
            diff1.clone(),
            cx,
        );

        let path2 = PathKey::sorted(1);
        editor.update_excerpts_for_path(
            path2,
            buffer2.clone(),
            vec![Point::new(0, 0)..buffer2.read(cx).max_point()],
            1,
            diff2.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            xxx
            yyy
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            xxx
            yyy
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );

    buffer1.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(0, 3)..Point::new(0, 3), "z")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            xxxz
            yyy
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            xxx
            yyy
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_deleting_char_in_added_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let current_text = "
            NEW1
            NEW2
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            NEW1
            NEW2
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(1, 3)..Point::new(1, 4), "")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            NEW1
            NEW
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_soft_wrap_spacer_before_added_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "aaaa bbbb cccc dddd eeee ffff\n";

    let current_text = "
            aaaa bbbb cccc dddd eeee ffff
            added line
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            added line"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            § spacer"
            .unindent(),
        &mut cx,
    );

    assert_split_content_with_widths(
        &editor,
        px(200.0),
        px(400.0),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            added line"
            .unindent(),
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            § spacer
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
#[ignore]
async fn test_joining_added_line_with_unmodified_line(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
            eee
        "
    .unindent();

    let current_text = "
            aaa
            NEW
            eee
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            NEW
            § spacer
            § spacer
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(1, 3)..Point::new(2, 0), "")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            § spacer
            § spacer
            § spacer
            NEWeee"
            .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            NEWeee
            § spacer
            § spacer
            § spacer"
            .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_added_file_at_end(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "";
    let current_text = "
            aaaa bbbb cccc dddd eeee ffff
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaaa bbbb cccc dddd eeee ffff
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );

    assert_split_content_with_widths(
        &editor,
        px(200.0),
        px(200.0),
        "
            § <no file>
            § -----
            aaaa bbbb\x20
            cccc dddd\x20
            eeee ffff
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_adding_line_to_addition_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let current_text = "
            aaa
            bbb
            xxx
            yyy
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            xxx
            yyy
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer
            § spacer
            ccc"
        .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(3, 3)..Point::new(3, 3), "\nzzz")], None, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            xxx
            yyy
            zzz
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer
            § spacer
            § spacer
            ccc"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_scrolling(cx: &mut gpui::TestAppContext) {
    use crate::test::editor_content_with_blocks_and_size;
    use gpui::size;
    use rope::Point;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let long_line = "x".repeat(200);
    let mut lines: Vec<String> = (0..50).map(|i| format!("line {i}")).collect();
    lines[25] = long_line;
    let content = lines.join("\n");

    let (buffer, diff) = buffer_with_diff(&content, &content, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    let (rhs_editor, lhs_editor) = editor.update(cx, |editor, _cx| {
        let lhs = editor.lhs.as_ref().expect("should have lhs editor");
        (editor.rhs_editor.clone(), lhs.editor.clone())
    });

    rhs_editor.update_in(cx, |e, window, cx| {
        e.set_scroll_position(gpui::Point::new(0., 10.), window, cx);
    });

    let rhs_pos =
        rhs_editor.update_in(cx, |e, window, cx| e.snapshot(window, cx).scroll_position());
    let lhs_pos =
        lhs_editor.update_in(cx, |e, window, cx| e.snapshot(window, cx).scroll_position());
    assert_eq!(rhs_pos.y, 10., "RHS should be scrolled to row 10");
    assert_eq!(
        lhs_pos.y, rhs_pos.y,
        "LHS should have same scroll position as RHS after set_scroll_position"
    );

    let draw_size = size(px(300.), px(300.));

    rhs_editor.update_in(cx, |e, window, cx| {
        e.change_selections(Some(crate::Autoscroll::fit()).into(), window, cx, |s| {
            s.select_ranges([Point::new(25, 150)..Point::new(25, 150)]);
        });
    });

    let _ = editor_content_with_blocks_and_size(&rhs_editor, draw_size, &mut cx);
    cx.run_until_parked();
    let _ = editor_content_with_blocks_and_size(&lhs_editor, draw_size, &mut cx);
    cx.run_until_parked();

    let rhs_pos =
        rhs_editor.update_in(cx, |e, window, cx| e.snapshot(window, cx).scroll_position());
    let lhs_pos =
        lhs_editor.update_in(cx, |e, window, cx| e.snapshot(window, cx).scroll_position());

    assert!(
        rhs_pos.y > 0.,
        "RHS should have scrolled vertically to show cursor at row 25"
    );
    assert!(
        rhs_pos.x > 0.,
        "RHS should have scrolled horizontally to show cursor at column 150"
    );
    assert_eq!(
        lhs_pos.y, rhs_pos.y,
        "LHS should have same vertical scroll position as RHS after autoscroll"
    );
    assert_eq!(
        lhs_pos.x, rhs_pos.x,
        "LHS should have same horizontal scroll position as RHS after autoscroll"
    )
}

#[gpui::test]
async fn test_edit_line_before_soft_wrapped_line_preceding_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            first line
            aaaa bbbb cccc dddd eeee ffff
            original
        "
    .unindent();

    let current_text = "
            first line
            aaaa bbbb cccc dddd eeee ffff
            modified
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
                    § <no file>
                    § -----
                    first line
                    aaaa bbbb cccc dddd eeee ffff
                    § spacer
                    § spacer
                    modified"
            .unindent(),
        "
                    § <no file>
                    § -----
                    first line
                    aaaa bbbb\x20
                    cccc dddd\x20
                    eeee ffff
                    original"
            .unindent(),
        &mut cx,
    );

    buffer.update(cx, |buffer, cx| {
        buffer.edit(
            [(Point::new(0, 0)..Point::new(0, 10), "edited first")],
            None,
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
                    § <no file>
                    § -----
                    edited first
                    aaaa bbbb cccc dddd eeee ffff
                    § spacer
                    § spacer
                    modified"
            .unindent(),
        "
                    § <no file>
                    § -----
                    first line
                    aaaa bbbb\x20
                    cccc dddd\x20
                    eeee ffff
                    original"
            .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.text_snapshot());
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content_with_widths(
        &editor,
        px(400.0),
        px(200.0),
        "
                    § <no file>
                    § -----
                    edited first
                    aaaa bbbb cccc dddd eeee ffff
                    § spacer
                    § spacer
                    modified"
            .unindent(),
        "
                    § <no file>
                    § -----
                    first line
                    aaaa bbbb\x20
                    cccc dddd\x20
                    eeee ffff
                    original"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_sync_between_split_views(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            bbb
            ccc
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc"
        .unindent(),
        &mut cx,
    );

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_before(Point::new(2, 0));
            rhs_editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Above(anchor),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                }],
                None,
                cx,
            )
        })
    });

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());
    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, block_ids[0], cx, |_| {
            "custom block".to_string()
        });
    });

    let lhs_block_id = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[0]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id, cx, |_| {
            "custom block".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            § custom block
            ccc"
        .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter(block_ids), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_deletion_and_resplit_sync(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            bbb
            ccc
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc"
        .unindent(),
        &mut cx,
    );

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor1 = snapshot.anchor_before(Point::new(2, 0));
            let anchor2 = snapshot.anchor_before(Point::new(3, 0));
            rhs_editor.insert_blocks(
                [
                    BlockProperties {
                        placement: BlockPlacement::Above(anchor1),
                        height: Some(1),
                        style: BlockStyle::Fixed,
                        render: Arc::new(|_| div().into_any()),
                        priority: 0,
                    },
                    BlockProperties {
                        placement: BlockPlacement::Above(anchor2),
                        height: Some(1),
                        style: BlockStyle::Fixed,
                        render: Arc::new(|_| div().into_any()),
                        priority: 0,
                    },
                ],
                None,
                cx,
            )
        })
    });

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());
    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, block_ids[0], cx, |_| {
            "custom block 1".to_string()
        });
        set_block_content_for_tests(&rhs_editor, block_ids[1], cx, |_| {
            "custom block 2".to_string()
        });
    });

    let (lhs_block_id_1, lhs_block_id_2) = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        (
            *mapping.borrow().get(&block_ids[0]).unwrap(),
            *mapping.borrow().get(&block_ids[1]).unwrap(),
        )
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id_1, cx, |_| {
            "custom block 1".to_string()
        });
        set_block_content_for_tests(&lhs_editor, lhs_block_id_2, cx, |_| {
            "custom block 2".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block 1
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            § custom block 1
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter([block_ids[0]]), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.unsplit(window, cx);
    });

    cx.run_until_parked();

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.split(window, cx);
    });

    cx.run_until_parked();

    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    let lhs_block_id_2 = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[1]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id_2, cx, |_| {
            "custom block 2".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_sync_with_unsplit_start(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            bbb
            ccc
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.unsplit(window, cx);
    });

    cx.run_until_parked();

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor1 = snapshot.anchor_before(Point::new(2, 0));
            let anchor2 = snapshot.anchor_before(Point::new(3, 0));
            rhs_editor.insert_blocks(
                [
                    BlockProperties {
                        placement: BlockPlacement::Above(anchor1),
                        height: Some(1),
                        style: BlockStyle::Fixed,
                        render: Arc::new(|_| div().into_any()),
                        priority: 0,
                    },
                    BlockProperties {
                        placement: BlockPlacement::Above(anchor2),
                        height: Some(1),
                        style: BlockStyle::Fixed,
                        render: Arc::new(|_| div().into_any()),
                        priority: 0,
                    },
                ],
                None,
                cx,
            )
        })
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, block_ids[0], cx, |_| {
            "custom block 1".to_string()
        });
        set_block_content_for_tests(&rhs_editor, block_ids[1], cx, |_| {
            "custom block 2".to_string()
        });
    });

    cx.run_until_parked();

    let rhs_content = editor_content_with_blocks_and_width(&rhs_editor, px(3000.0), &mut cx);
    assert_eq!(
        rhs_content,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block 1
            ccc
            § custom block 2"
            .unindent(),
        "rhs content before split"
    );

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.split(window, cx);
    });

    cx.run_until_parked();

    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    let (lhs_block_id_1, lhs_block_id_2) = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        (
            *mapping.borrow().get(&block_ids[0]).unwrap(),
            *mapping.borrow().get(&block_ids[1]).unwrap(),
        )
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id_1, cx, |_| {
            "custom block 1".to_string()
        });
        set_block_content_for_tests(&lhs_editor, lhs_block_id_2, cx, |_| {
            "custom block 2".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block 1
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            § custom block 1
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter([block_ids[0]]), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.unsplit(window, cx);
    });

    cx.run_until_parked();

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.split(window, cx);
    });

    cx.run_until_parked();

    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    let lhs_block_id_2 = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[1]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id_2, cx, |_| {
            "custom block 2".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    let new_block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_before(Point::new(2, 0));
            rhs_editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Above(anchor),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                }],
                None,
                cx,
            )
        })
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, new_block_ids[0], cx, |_| {
            "custom block 3".to_string()
        });
    });

    let lhs_block_id_3 = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&new_block_ids[0]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id_3, cx, |_| {
            "custom block 3".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block 3
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            § custom block 3
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter([new_block_ids[0]]), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            § custom block 2"
            .unindent(),
        "
            § <no file>
            § -----
            § spacer
            bbb
            ccc
            § custom block 2"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_buffer_folding_sync(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Unified).await;

    let base_text1 = "
            aaa
            bbb
            ccc"
    .unindent();
    let current_text1 = "
            aaa
            bbb
            ccc"
    .unindent();

    let base_text2 = "
            ddd
            eee
            fff"
    .unindent();
    let current_text2 = "
            ddd
            eee
            fff"
    .unindent();

    let (buffer1, diff1) = buffer_with_diff(&base_text1, &current_text1, &mut cx);
    let (buffer2, diff2) = buffer_with_diff(&base_text2, &current_text2, &mut cx);

    let buffer1_id = buffer1.read_with(cx, |buffer, _| buffer.remote_id());
    let buffer2_id = buffer2.read_with(cx, |buffer, _| buffer.remote_id());

    editor.update(cx, |editor, cx| {
        editor.update_excerpts_for_path(
            PathKey::sorted(0),
            buffer1.clone(),
            vec![Point::new(0, 0)..buffer1.read(cx).max_point()],
            0,
            diff1.clone(),
            cx,
        );
        editor.update_excerpts_for_path(
            PathKey::sorted(1),
            buffer2.clone(),
            vec![Point::new(0, 0)..buffer2.read(cx).max_point()],
            1,
            diff2.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    editor.update(cx, |editor, cx| {
        editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.fold_buffer(buffer1_id, cx);
        });
    });

    cx.run_until_parked();

    let rhs_buffer1_folded = editor.read_with(cx, |editor, cx| {
        editor.rhs_editor.read(cx).is_buffer_folded(buffer1_id, cx)
    });
    assert!(
        rhs_buffer1_folded,
        "buffer1 should be folded in rhs before split"
    );

    editor.update_in(cx, |editor, window, cx| {
        editor.split(window, cx);
    });

    cx.run_until_parked();

    let (rhs_editor, lhs_editor) = editor.read_with(cx, |editor, _cx| {
        (
            editor.rhs_editor.clone(),
            editor.lhs.as_ref().unwrap().editor.clone(),
        )
    });

    let rhs_buffer1_folded =
        rhs_editor.read_with(cx, |editor, cx| editor.is_buffer_folded(buffer1_id, cx));
    assert!(
        rhs_buffer1_folded,
        "buffer1 should be folded in rhs after split"
    );

    let base_buffer1_id = diff1.read_with(cx, |diff, cx| diff.base_text(cx).remote_id());
    let lhs_buffer1_folded = lhs_editor.read_with(cx, |editor, cx| {
        editor.is_buffer_folded(base_buffer1_id, cx)
    });
    assert!(
        lhs_buffer1_folded,
        "buffer1 should be folded in lhs after split"
    );

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            § <no file>
            § -----
            ddd
            eee
            fff"
        .unindent(),
        "
            § <no file>
            § -----
            § <no file>
            § -----
            ddd
            eee
            fff"
        .unindent(),
        &mut cx,
    );

    editor.update(cx, |editor, cx| {
        editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.fold_buffer(buffer2_id, cx);
        });
    });

    cx.run_until_parked();

    let rhs_buffer2_folded =
        rhs_editor.read_with(cx, |editor, cx| editor.is_buffer_folded(buffer2_id, cx));
    assert!(rhs_buffer2_folded, "buffer2 should be folded in rhs");

    let base_buffer2_id = diff2.read_with(cx, |diff, cx| diff.base_text(cx).remote_id());
    let lhs_buffer2_folded = lhs_editor.read_with(cx, |editor, cx| {
        editor.is_buffer_folded(base_buffer2_id, cx)
    });
    assert!(lhs_buffer2_folded, "buffer2 should be folded in lhs");

    let rhs_buffer1_still_folded =
        rhs_editor.read_with(cx, |editor, cx| editor.is_buffer_folded(buffer1_id, cx));
    assert!(
        rhs_buffer1_still_folded,
        "buffer1 should still be folded in rhs"
    );

    let lhs_buffer1_still_folded = lhs_editor.read_with(cx, |editor, cx| {
        editor.is_buffer_folded(base_buffer1_id, cx)
    });
    assert!(
        lhs_buffer1_still_folded,
        "buffer1 should still be folded in lhs"
    );

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            § <no file>
            § -----"
            .unindent(),
        "
            § <no file>
            § -----
            § <no file>
            § -----"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_in_middle_of_added_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            ddd
            eee
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
            ddd
            eee
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_before(Point::new(2, 0));
            rhs_editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Above(anchor),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                }],
                None,
                cx,
            )
        })
    });

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());
    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, block_ids[0], cx, |_| {
            "custom block".to_string()
        });
    });

    let lhs_block_id = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[0]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id, cx, |_| {
            "custom block".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            § custom block
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter(block_ids), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            ddd
            eee"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_below_in_middle_of_added_hunk(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            ddd
            eee
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
            ddd
            eee
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_after(Point::new(1, 3));
            rhs_editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Below(anchor),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                }],
                None,
                cx,
            )
        })
    });

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());
    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    cx.update(|_, cx| {
        set_block_content_for_tests(&rhs_editor, block_ids[0], cx, |_| {
            "custom block".to_string()
        });
    });

    let lhs_block_id = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[0]).unwrap()
    });

    cx.update(|_, cx| {
        set_block_content_for_tests(&lhs_editor, lhs_block_id, cx, |_| {
            "custom block".to_string()
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            § custom block
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            § custom block
            ddd
            eee"
        .unindent(),
        &mut cx,
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.remove_blocks(HashSet::from_iter(block_ids), None, cx);
        });
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc
            ddd
            eee"
        .unindent(),
        "
            § <no file>
            § -----
            § spacer
            § spacer
            § spacer
            ddd
            eee"
        .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_custom_block_resize_syncs_balancing_block(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            bbb
            ccc
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    let block_ids = editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
            let anchor = snapshot.anchor_before(Point::new(2, 0));
            rhs_editor.insert_blocks(
                [BlockProperties {
                    placement: BlockPlacement::Above(anchor),
                    height: Some(1),
                    style: BlockStyle::Fixed,
                    render: Arc::new(|_| div().into_any()),
                    priority: 0,
                }],
                None,
                cx,
            )
        })
    });

    let rhs_editor = editor.read_with(cx, |editor, _| editor.rhs_editor.clone());
    let lhs_editor = editor.read_with(cx, |editor, _| editor.lhs.as_ref().unwrap().editor.clone());

    let lhs_block_id = lhs_editor.read_with(cx, |lhs_editor, cx| {
        let display_map = lhs_editor.display_map.read(cx);
        let companion = display_map.companion().unwrap().read(cx);
        let mapping =
            companion.custom_block_to_balancing_block(rhs_editor.read(cx).display_map.entity_id());
        *mapping.borrow().get(&block_ids[0]).unwrap()
    });

    cx.run_until_parked();

    let get_block_height = |editor: &Entity<crate::Editor>,
                            block_id: crate::CustomBlockId,
                            cx: &mut VisualTestContext| {
        editor.update_in(cx, |editor, window, cx| {
            let snapshot = editor.snapshot(window, cx);
            snapshot
                .block_for_id(crate::BlockId::Custom(block_id))
                .map(|block| block.height())
        })
    };

    assert_eq!(
        get_block_height(&rhs_editor, block_ids[0], &mut cx),
        Some(1)
    );
    assert_eq!(
        get_block_height(&lhs_editor, lhs_block_id, &mut cx),
        Some(1)
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let mut heights = HashMap::default();
            heights.insert(block_ids[0], 3);
            rhs_editor.resize_blocks(heights, None, cx);
        });
    });

    cx.run_until_parked();

    assert_eq!(
        get_block_height(&rhs_editor, block_ids[0], &mut cx),
        Some(3)
    );
    assert_eq!(
        get_block_height(&lhs_editor, lhs_block_id, &mut cx),
        Some(3)
    );

    editor.update(cx, |splittable_editor, cx| {
        splittable_editor.rhs_editor.update(cx, |rhs_editor, cx| {
            let mut heights = HashMap::default();
            heights.insert(block_ids[0], 5);
            rhs_editor.resize_blocks(heights, None, cx);
        });
    });

    cx.run_until_parked();

    assert_eq!(
        get_block_height(&rhs_editor, block_ids[0], &mut cx),
        Some(5)
    );
    assert_eq!(
        get_block_height(&lhs_editor, lhs_block_id, &mut cx),
        Some(5)
    );
}

#[gpui::test]
async fn test_edit_spanning_excerpt_boundaries_then_resplit(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
            eee
            fff
            ggg
            hhh
            iii
            jjj
            kkk
            lll
        "
    .unindent();
    let current_text = base_text.clone();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![
                Point::new(0, 0)..Point::new(3, 3),
                Point::new(5, 0)..Point::new(8, 3),
                Point::new(10, 0)..Point::new(11, 3),
            ],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(1, 0)..Point::new(10, 0), "")], None, cx);
    });

    cx.run_until_parked();

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.unsplit(window, cx);
    });

    cx.run_until_parked();

    editor.update_in(cx, |splittable_editor, window, cx| {
        splittable_editor.split(window, cx);
    });

    cx.run_until_parked();
}

#[gpui::test]
async fn test_range_folds_removed_on_split(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Unified).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
            eee"
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
            ddd
            eee"
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    editor.update_in(cx, |editor, window, cx| {
        editor.rhs_editor.update(cx, |rhs_editor, cx| {
            rhs_editor.fold_creases(
                vec![Crease::simple(
                    Point::new(1, 0)..Point::new(3, 0),
                    FoldPlaceholder::test(),
                )],
                false,
                window,
                cx,
            );
        });
    });

    cx.run_until_parked();

    editor.update_in(cx, |editor, window, cx| {
        editor.split(window, cx);
    });

    cx.run_until_parked();

    let (rhs_editor, lhs_editor) = editor.read_with(cx, |editor, _cx| {
        (
            editor.rhs_editor.clone(),
            editor.lhs.as_ref().unwrap().editor.clone(),
        )
    });

    let rhs_has_folds_after_split = rhs_editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        snapshot
            .folds_in_range(MultiBufferOffset(0)..snapshot.buffer_snapshot().len())
            .next()
            .is_some()
    });
    assert!(
        !rhs_has_folds_after_split,
        "rhs should not have range folds after split"
    );

    let lhs_has_folds = lhs_editor.update(cx, |editor, cx| {
        let snapshot = editor.display_snapshot(cx);
        snapshot
            .folds_in_range(MultiBufferOffset(0)..snapshot.buffer_snapshot().len())
            .next()
            .is_some()
    });
    assert!(!lhs_has_folds, "lhs should not have any range folds");
}

#[gpui::test]
async fn test_multiline_inlays_create_spacers(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
            ddd
        "
    .unindent();
    let current_text = base_text.clone();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..Point::new(3, 3)],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    let rhs_editor = editor.read_with(cx, |e, _| e.rhs_editor.clone());
    rhs_editor.update(cx, |rhs_editor, cx| {
        let snapshot = rhs_editor.buffer().read(cx).snapshot(cx);
        rhs_editor.splice_inlays(
            &[],
            vec![
                Inlay::mock_hint(0, snapshot.anchor_after(Point::new(0, 3)), "\nINLAY_WITHIN"),
                Inlay::mock_hint(
                    1,
                    snapshot.anchor_after(Point::new(1, 3)),
                    "\nINLAY_MID_1\nINLAY_MID_2",
                ),
                Inlay::mock_hint(
                    2,
                    snapshot.anchor_after(Point::new(3, 3)),
                    "\nINLAY_END_1\nINLAY_END_2",
                ),
            ],
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            INLAY_WITHIN
            bbb
            INLAY_MID_1
            INLAY_MID_2
            ccc
            ddd
            INLAY_END_1
            INLAY_END_2"
            .unindent(),
        "
            § <no file>
            § -----
            aaa
            § spacer
            bbb
            § spacer
            § spacer
            ccc
            ddd
            § spacer
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_split_after_removing_folded_buffer(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Unified).await;

    let base_text_a = "
            aaa
            bbb
            ccc
        "
    .unindent();
    let current_text_a = "
            aaa
            bbb modified
            ccc
        "
    .unindent();

    let base_text_b = "
            xxx
            yyy
            zzz
        "
    .unindent();
    let current_text_b = "
            xxx
            yyy modified
            zzz
        "
    .unindent();

    let (buffer_a, diff_a) = buffer_with_diff(&base_text_a, &current_text_a, &mut cx);
    let (buffer_b, diff_b) = buffer_with_diff(&base_text_b, &current_text_b, &mut cx);

    let path_a = PathKey::sorted(0);
    let path_b = PathKey::sorted(1);

    editor.update(cx, |editor, cx| {
        editor.update_excerpts_for_path(
            path_a.clone(),
            buffer_a.clone(),
            vec![Point::new(0, 0)..buffer_a.read(cx).max_point()],
            0,
            diff_a.clone(),
            cx,
        );
        editor.update_excerpts_for_path(
            path_b.clone(),
            buffer_b.clone(),
            vec![Point::new(0, 0)..buffer_b.read(cx).max_point()],
            0,
            diff_b.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    let buffer_a_id = buffer_a.read_with(cx, |buffer, _| buffer.remote_id());
    editor.update(cx, |editor, cx| {
        editor.rhs_editor().update(cx, |right_editor, cx| {
            right_editor.fold_buffer(buffer_a_id, cx)
        });
    });

    cx.run_until_parked();

    editor.update(cx, |editor, cx| {
        editor.remove_excerpts_for_path(path_a.clone(), cx);
    });
    cx.run_until_parked();

    editor.update_in(cx, |editor, window, cx| editor.split(window, cx));
    cx.run_until_parked();

    editor.update(cx, |editor, cx| {
        editor.update_excerpts_for_path(
            path_a.clone(),
            buffer_a.clone(),
            vec![Point::new(0, 0)..buffer_a.read(cx).max_point()],
            0,
            diff_a.clone(),
            cx,
        );
        assert!(
            !editor
                .lhs_editor()
                .unwrap()
                .read(cx)
                .is_buffer_folded(buffer_a_id, cx)
        );
        assert!(
            !editor
                .rhs_editor()
                .read(cx)
                .is_buffer_folded(buffer_a_id, cx)
        );
    });
}

#[gpui::test]
async fn test_two_path_keys_for_one_buffer(cx: &mut gpui::TestAppContext) {
    use multi_buffer::PathKey;
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
            ccc
        "
    .unindent();
    let current_text = "
            aaa
            bbb modified
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    let path_key_1 = PathKey {
        sort_prefix: Some(0),
        path: rel_path("file1.txt").into(),
    };
    let path_key_2 = PathKey {
        sort_prefix: Some(1),
        path: rel_path("file1.txt").into(),
    };

    editor.update(cx, |editor, cx| {
        editor.update_excerpts_for_path(
            path_key_1.clone(),
            buffer.clone(),
            vec![Point::new(0, 0)..Point::new(1, 0)],
            0,
            diff.clone(),
            cx,
        );
        editor.update_excerpts_for_path(
            path_key_2.clone(),
            buffer.clone(),
            vec![Point::new(1, 0)..buffer.read(cx).max_point()],
            1,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();
}

#[gpui::test]
async fn test_spacer_blocks_revert_after_temporary_edit(cx: &mut gpui::TestAppContext) {
    use rope::Point;
    use unindent::Unindent as _;

    let (editor, mut cx) = init_test(cx, SoftWrap::EditorWidth, DiffViewStyle::Split).await;

    let base_text = "
            aaa
            bbb
        "
    .unindent();
    let current_text = "
            aaa
            bbb
            ccc
        "
    .unindent();

    let (buffer, diff) = buffer_with_diff(&base_text, &current_text, &mut cx);

    editor.update(cx, |editor, cx| {
        let path = PathKey::sorted(0);
        editor.update_excerpts_for_path(
            path,
            buffer.clone(),
            vec![Point::new(0, 0)..buffer.read(cx).max_point()],
            0,
            diff.clone(),
            cx,
        );
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer"
            .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(0, 3)..Point::new(0, 3), "\n")], None, cx);
        buffer.text_snapshot()
    });
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa

            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            § spacer
            bbb
            § spacer"
            .unindent(),
        &mut cx,
    );

    let buffer_snapshot = buffer.update(cx, |buffer, cx| {
        buffer.edit([(Point::new(0, 3)..Point::new(1, 0), "")], None, cx);
        buffer.text_snapshot()
    });
    diff.update(cx, |diff, cx| {
        diff.recalculate_diff_sync(&buffer_snapshot, cx);
    });

    cx.run_until_parked();

    assert_split_content(
        &editor,
        "
            § <no file>
            § -----
            aaa
            bbb
            ccc"
        .unindent(),
        "
            § <no file>
            § -----
            aaa
            bbb
            § spacer"
            .unindent(),
        &mut cx,
    );
}

#[gpui::test]
async fn test_act_as_type(cx: &mut gpui::TestAppContext) {
    let (splittable_editor, cx) = init_test(cx, SoftWrap::None, DiffViewStyle::Split).await;
    let editor = splittable_editor.read_with(cx, |editor, cx| {
        editor.act_as_type(TypeId::of::<Editor>(), &splittable_editor, cx)
    });

    assert!(
        editor.is_some(),
        "SplittableEditor should be able to act as Editor"
    );
}
