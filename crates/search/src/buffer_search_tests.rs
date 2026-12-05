use std::{ops::Range, time::Duration};

use super::*;
use editor::{
    DisplayPoint, Editor, HighlightKey, MultiBuffer, PathKey, SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT,
    SearchSettings, SelectionEffects, SoftWrap, display_map::DisplayRow,
    test::editor_test_context::EditorTestContext,
};
use futures::stream::StreamExt as _;
use gpui::{FocusHandle, Hsla, TestAppContext, UpdateGlobal, VisualTestContext};
use language::{Buffer, Point};
#[cfg(target_os = "macos")]
use project::Project;
use settings::{SearchSettingsContent, SettingsStore};
use unindent::Unindent as _;
use util_macros::perf;
#[cfg(target_os = "macos")]
use workspace::{AppState, MultiWorkspace, Workspace};
use workspace::{item::Item, searchable::SearchableItem};

fn init_globals(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        editor::init(cx);

        theme_settings::init(theme::LoadThemes::JustBase, cx);
        crate::init(cx);
    });
}

fn init_multibuffer_test(
    cx: &mut TestAppContext,
) -> (
    Entity<Editor>,
    Entity<BufferSearchBar>,
    &mut VisualTestContext,
) {
    init_globals(cx);

    let buffer1 = cx.new(|cx| {
        Buffer::local(
                        r#"
                            A regular expression (shortened as regex or regexp;[1] also referred to as
                            rational expression[2][3]) is a sequence of characters that specifies a search
                            pattern in text. Usually such patterns are used by string-searching algorithms
                            for "find" or "find and replace" operations on strings, or for input validation.
                            "#
                        .unindent(),
                        cx,
                    )
    });

    let buffer2 = cx.new(|cx| {
        Buffer::local(
            r#"
                            Some Additional text with the term regular expression in it.
                            There two lines.
                            "#
            .unindent(),
            cx,
        )
    });

    let multibuffer = cx.new(|cx| {
        let mut buffer = MultiBuffer::new(language::Capability::ReadWrite);

        //[ExcerptRange::new(Point::new(0, 0)..Point::new(2, 0))]
        buffer.set_excerpts_for_path(
            PathKey::sorted(0),
            buffer1,
            [Point::new(0, 0)..Point::new(3, 0)],
            0,
            cx,
        );
        buffer.set_excerpts_for_path(
            PathKey::sorted(1),
            buffer2,
            [Point::new(0, 0)..Point::new(1, 0)],
            0,
            cx,
        );

        buffer
    });
    let mut editor = None;
    let window = cx.add_window(|window, cx| {
        let default_key_bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            "keymaps/default-macos.json",
            cx,
        )
        .unwrap();
        cx.bind_keys(default_key_bindings);
        editor = Some(cx.new(|cx| Editor::for_multibuffer(multibuffer.clone(), None, window, cx)));

        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor.clone().unwrap()), window, cx);
        search_bar.show(window, cx);
        search_bar
    });
    let search_bar = window.root(cx).unwrap();

    let cx = VisualTestContext::from_window(*window, cx).into_mut();

    (editor.unwrap(), search_bar, cx)
}

fn init_test(
    cx: &mut TestAppContext,
) -> (
    Entity<Editor>,
    Entity<BufferSearchBar>,
    &mut VisualTestContext,
) {
    init_globals(cx);
    let buffer = cx.new(|cx| {
        Buffer::local(
            r#"
                A regular expression (shortened as regex or regexp;[1] also referred to as
                rational expression[2][3]) is a sequence of characters that specifies a search
                pattern in text. Usually such patterns are used by string-searching algorithms
                for "find" or "find and replace" operations on strings, or for input validation.
                "#
            .unindent(),
            cx,
        )
    });
    let mut editor = None;
    let window = cx.add_window(|window, cx| {
        let default_key_bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            "keymaps/default-macos.json",
            cx,
        )
        .unwrap();
        cx.bind_keys(default_key_bindings);
        editor = Some(cx.new(|cx| Editor::for_buffer(buffer.clone(), None, window, cx)));
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor.clone().unwrap()), window, cx);
        search_bar.show(window, cx);
        search_bar
    });
    let search_bar = window.root(cx).unwrap();

    let cx = VisualTestContext::from_window(*window, cx).into_mut();

    (editor.unwrap(), search_bar, cx)
}

#[perf]
#[gpui::test]
async fn test_search_simple(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);
    let display_points_of = |background_highlights: Vec<(Range<DisplayPoint>, Hsla)>| {
        background_highlights
            .into_iter()
            .map(|(range, _)| range)
            .collect::<Vec<_>>()
    };
    // Search for a string that appears with different casing.
    // By default, search is case-insensitive.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("us", None, true, window, cx)
        })
        .await
        .unwrap();
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[
                DisplayPoint::new(DisplayRow(2), 17)..DisplayPoint::new(DisplayRow(2), 19),
                DisplayPoint::new(DisplayRow(2), 43)..DisplayPoint::new(DisplayRow(2), 45),
            ]
        );
    });

    // Switch to a case sensitive search.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_search_option(SearchOptions::CASE_SENSITIVE, window, cx);
    });
    let mut editor_notifications = cx.notifications(&editor);
    editor_notifications.next().await;
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[DisplayPoint::new(DisplayRow(2), 43)..DisplayPoint::new(DisplayRow(2), 45),]
        );
    });

    // Search for a string that appears both as a whole word and
    // within other words. By default, all results are found.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("or", None, true, window, cx)
        })
        .await
        .unwrap();
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[
                DisplayPoint::new(DisplayRow(0), 24)..DisplayPoint::new(DisplayRow(0), 26),
                DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43),
                DisplayPoint::new(DisplayRow(2), 71)..DisplayPoint::new(DisplayRow(2), 73),
                DisplayPoint::new(DisplayRow(3), 1)..DisplayPoint::new(DisplayRow(3), 3),
                DisplayPoint::new(DisplayRow(3), 11)..DisplayPoint::new(DisplayRow(3), 13),
                DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58),
                DisplayPoint::new(DisplayRow(3), 60)..DisplayPoint::new(DisplayRow(3), 62),
            ]
        );
    });

    // Switch to a whole word search.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_search_option(SearchOptions::WHOLE_WORD, window, cx);
    });
    let mut editor_notifications = cx.notifications(&editor);
    editor_notifications.next().await;
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[
                DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43),
                DisplayPoint::new(DisplayRow(3), 11)..DisplayPoint::new(DisplayRow(3), 13),
                DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58),
            ]
        );
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 0)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        assert_eq!(search_bar.active_match_index, Some(0));
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(0));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 11)..DisplayPoint::new(DisplayRow(3), 13)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(1));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(2));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(0));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(2));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 11)..DisplayPoint::new(DisplayRow(3), 13)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(1));
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(0));
    });

    // Park the cursor in between matches and ensure that going to the previous match
    // selects the closest match to the left of the cursor.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(1), 0)..DisplayPoint::new(DisplayRow(1), 0)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(0));
    });

    // Park the cursor in between matches and ensure that going to the next match
    // selects the closest match to the right of the cursor.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(1), 0)..DisplayPoint::new(DisplayRow(1), 0)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 11)..DisplayPoint::new(DisplayRow(3), 13)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(1));
    });

    // Park the cursor after the last match and ensure that going to the previous match
    // selects the last match.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(3), 60)..DisplayPoint::new(DisplayRow(3), 60)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(2));
    });

    // Park the cursor after the last match and ensure that going to the next match
    // wraps around and selects the first match.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(3), 60)..DisplayPoint::new(DisplayRow(3), 60)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(0), 41)..DisplayPoint::new(DisplayRow(0), 43)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(0));
    });

    // Park the cursor before the first match and ensure that going to the previous match
    // wraps around and selects the last match.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 0)
            ])
        });
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        assert_eq!(search_bar.active_match_index, Some(0));
        search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
        assert_eq!(
            editor.update(cx, |editor, cx| editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))),
            [DisplayPoint::new(DisplayRow(3), 56)..DisplayPoint::new(DisplayRow(3), 58)]
        );
    });
    search_bar.read_with(cx, |search_bar, _| {
        assert_eq!(search_bar.active_match_index, Some(2));
    });
}

fn display_points_of(
    background_highlights: Vec<(Range<DisplayPoint>, Hsla)>,
) -> Vec<Range<DisplayPoint>> {
    background_highlights
        .into_iter()
        .map(|(range, _)| range)
        .collect::<Vec<_>>()
}

#[perf]
#[gpui::test]
async fn test_search_option_handling(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    // show with options should make current search case sensitive
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.show(window, cx);
            search_bar.search("us", Some(SearchOptions::CASE_SENSITIVE), true, window, cx)
        })
        .await
        .unwrap();
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[DisplayPoint::new(DisplayRow(2), 43)..DisplayPoint::new(DisplayRow(2), 45),]
        );
    });

    // search_suggested should restore default options
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.search_suggested(None, window, cx);
        assert_eq!(search_bar.search_options, SearchOptions::NONE)
    });

    // toggling a search option should update the defaults
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(
                "regex",
                Some(SearchOptions::CASE_SENSITIVE),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_search_option(SearchOptions::WHOLE_WORD, window, cx)
    });
    let mut editor_notifications = cx.notifications(&editor);
    editor_notifications.next().await;
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            display_points_of(editor.all_text_background_highlights(window, cx)),
            &[DisplayPoint::new(DisplayRow(0), 35)..DisplayPoint::new(DisplayRow(0), 40),]
        );
    });

    // defaults should still include whole word
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.search_suggested(None, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::CASE_SENSITIVE | SearchOptions::WHOLE_WORD
        )
    });
}

#[perf]
#[gpui::test]
async fn test_search_select_all_matches(cx: &mut TestAppContext) {
    init_globals(cx);
    let buffer_text = r#"
        A regular expression (shortened as regex or regexp;[1] also referred to as
        rational expression[2][3]) is a sequence of characters that specifies a search
        pattern in text. Usually such patterns are used by string-searching algorithms
        for "find" or "find and replace" operations on strings, or for input validation.
        "#
    .unindent();
    let expected_query_matches_count = buffer_text
        .chars()
        .filter(|c| c.eq_ignore_ascii_case(&'a'))
        .count();
    assert!(
        expected_query_matches_count > 1,
        "Should pick a query with multiple results"
    );
    let buffer = cx.new(|cx| Buffer::local(buffer_text, cx));
    let window = cx.add_window(|_, _| gpui::Empty);

    let editor = window.build_entity(cx, |window, cx| {
        Editor::for_buffer(buffer.clone(), None, window, cx)
    });

    let search_bar = window.build_entity(cx, |window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.search("a", None, true, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap();
    let initial_selections = window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                let handle = search_bar.query_editor.focus_handle(cx);
                window.focus(&handle, cx);
                search_bar.activate_current_match(window, cx);
            });
            assert!(
                !editor.read(cx).is_focused(window),
                "Initially, the editor should not be focused"
            );
            let initial_selections = editor.update(cx, |editor, cx| {
                let initial_selections = editor.selections.display_ranges(&editor.display_snapshot(cx));
                assert_eq!(
                    initial_selections.len(), 1,
                    "Expected to have only one selection before adding carets to all matches, but got: {initial_selections:?}",
                );
                initial_selections
            });
            search_bar.update(cx, |search_bar, cx| {
                assert_eq!(search_bar.active_match_index, Some(0));
                let handle = search_bar.query_editor.focus_handle(cx);
                window.focus(&handle, cx);
                search_bar.select_all_matches(&SelectAllMatches, window, cx);
            });
            assert!(
                editor.read(cx).is_focused(window),
                "Should focus editor after successful SelectAllMatches"
            );
            search_bar.update(cx, |search_bar, cx| {
                let all_selections =
                    editor.update(cx, |editor, cx| editor.selections.display_ranges(&editor.display_snapshot(cx)));
                assert_eq!(
                    all_selections.len(),
                    expected_query_matches_count,
                    "Should select all `a` characters in the buffer, but got: {all_selections:?}"
                );
                assert_eq!(
                    search_bar.active_match_index,
                    Some(0),
                    "Match index should not change after selecting all matches"
                );
            });

            search_bar.update(cx, |this, cx| this.select_next_match(&SelectNextMatch, window, cx));
            initial_selections
        }).unwrap();

    window
        .update(cx, |_, window, cx| {
            assert!(
                editor.read(cx).is_focused(window),
                "Should still have editor focused after SelectNextMatch"
            );
            search_bar.update(cx, |search_bar, cx| {
                let all_selections = editor.update(cx, |editor, cx| {
                    editor
                        .selections
                        .display_ranges(&editor.display_snapshot(cx))
                });
                assert_eq!(
                    all_selections.len(),
                    1,
                    "On next match, should deselect items and select the next match"
                );
                assert_ne!(
                    all_selections, initial_selections,
                    "Next match should be different from the first selection"
                );
                assert_eq!(
                    search_bar.active_match_index,
                    Some(1),
                    "Match index should be updated to the next one"
                );
                let handle = search_bar.query_editor.focus_handle(cx);
                window.focus(&handle, cx);
                search_bar.select_all_matches(&SelectAllMatches, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            assert!(
                editor.read(cx).is_focused(window),
                "Should focus editor after successful SelectAllMatches"
            );
            search_bar.update(cx, |search_bar, cx| {
                let all_selections = editor.update(cx, |editor, cx| {
                    editor
                        .selections
                        .display_ranges(&editor.display_snapshot(cx))
                });
                assert_eq!(
                    all_selections.len(),
                    expected_query_matches_count,
                    "Should select all `a` characters in the buffer, but got: {all_selections:?}"
                );
                assert_eq!(
                    search_bar.active_match_index,
                    Some(1),
                    "Match index should not change after selecting all matches"
                );
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.select_prev_match(&SelectPreviousMatch, window, cx);
            });
        })
        .unwrap();
    let last_match_selections = window
        .update(cx, |_, window, cx| {
            assert!(
                editor.read(cx).is_focused(window),
                "Should still have editor focused after SelectPreviousMatch"
            );

            search_bar.update(cx, |search_bar, cx| {
                let all_selections = editor.update(cx, |editor, cx| {
                    editor
                        .selections
                        .display_ranges(&editor.display_snapshot(cx))
                });
                assert_eq!(
                    all_selections.len(),
                    1,
                    "On previous match, should deselect items and select the previous item"
                );
                assert_eq!(
                    all_selections, initial_selections,
                    "Previous match should be the same as the first selection"
                );
                assert_eq!(
                    search_bar.active_match_index,
                    Some(0),
                    "Match index should be updated to the previous one"
                );
                all_selections
            })
        })
        .unwrap();

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                let handle = search_bar.query_editor.focus_handle(cx);
                window.focus(&handle, cx);
                search_bar.search("abas_nonexistent_match", None, true, window, cx)
            })
        })
        .unwrap()
        .await
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.select_all_matches(&SelectAllMatches, window, cx);
            });
            assert!(
                editor.update(cx, |this, _cx| !this.is_focused(window)),
                "Should not switch focus to editor if SelectAllMatches does not find any matches"
            );
            search_bar.update(cx, |search_bar, cx| {
                let all_selections = editor.update(cx, |editor, cx| {
                    editor
                        .selections
                        .display_ranges(&editor.display_snapshot(cx))
                });
                assert_eq!(
                    all_selections, last_match_selections,
                    "Should not select anything new if there are no matches"
                );
                assert!(
                    search_bar.active_match_index.is_none(),
                    "For no matches, there should be no active match index"
                );
            });
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_search_query_with_match_whole_word(cx: &mut TestAppContext) {
    init_globals(cx);
    let buffer_text = r#"
        self.buffer.update(cx, |buffer, cx| {
            buffer.edit(
                edits,
                Some(AutoindentMode::Block {
                    original_indent_columns,
                }),
                cx,
            )
        });

        this.buffer.update(cx, |buffer, cx| {
            buffer.edit([(end_of_line..start_of_next_line, replace)], None, cx)
        });
        "#
    .unindent();
    let buffer = cx.new(|cx| Buffer::local(buffer_text, cx));
    let cx = cx.add_empty_window();

    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(
                "edit\\(",
                Some(SearchOptions::WHOLE_WORD | SearchOptions::REGEX),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_all_matches(&SelectAllMatches, window, cx);
    });
    search_bar.update(cx, |_, cx| {
        let all_selections = editor.update(cx, |editor, cx| {
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))
        });
        assert_eq!(
            all_selections.len(),
            2,
            "Should select all `edit(` in the buffer, but got: {all_selections:?}"
        );
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(
                "edit(",
                Some(SearchOptions::WHOLE_WORD | SearchOptions::CASE_SENSITIVE),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_all_matches(&SelectAllMatches, window, cx);
    });
    search_bar.update(cx, |_, cx| {
        let all_selections = editor.update(cx, |editor, cx| {
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx))
        });
        assert_eq!(
            all_selections.len(),
            2,
            "Should select all `edit(` in the buffer, but got: {all_selections:?}"
        );
    });
}

#[perf]
#[gpui::test]
async fn test_search_query_history(cx: &mut TestAppContext) {
    let (_editor, search_bar, cx) = init_test(cx);

    // Add 3 search items into the history.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("a", None, true, window, cx)
        })
        .await
        .unwrap();
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("b", None, true, window, cx)
        })
        .await
        .unwrap();
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("c", Some(SearchOptions::CASE_SENSITIVE), true, window, cx)
        })
        .await
        .unwrap();
    // Ensure that the latest search is active.
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "c");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    // Next history query after the latest should preserve the current query.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "c");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "c");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    // Previous query should navigate backwards through history.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "b");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    // Further previous items should go over the history in reverse order.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "a");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    // Previous items should never go behind the first history item.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "a");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "a");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    // Next items should go over the history in the original order.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "b");
        assert_eq!(search_bar.search_options, SearchOptions::CASE_SENSITIVE);
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("ba", None, true, window, cx)
        })
        .await
        .unwrap();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "ba");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });

    // New search input should add another entry to history and move the selection to the end of the history.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "c");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "b");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "c");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "ba");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.next_history_query(&NextHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "ba");
        assert_eq!(search_bar.search_options, SearchOptions::NONE);
    });
}

#[perf]
#[gpui::test]
async fn test_search_query_history_autoscroll(cx: &mut TestAppContext) {
    let (_editor, search_bar, cx) = init_test(cx);

    // Add a long multi-line query that exceeds the editor's max
    // visible height (4 lines), then a short query.
    let long_query = "line1\nline2\nline3\nline4\nline5\nline6";
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(long_query, None, true, window, cx)
        })
        .await
        .unwrap();
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("short", None, true, window, cx)
        })
        .await
        .unwrap();

    // Navigate back to the long entry. Since "short" is single-line,
    // the history navigation is allowed.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
    });
    cx.background_executor.run_until_parked();
    search_bar.update(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), long_query);
    });

    // The cursor should be scrolled into view despite the content
    // exceeding the editor's max visible height.
    search_bar.update_in(cx, |search_bar, window, cx| {
        let snapshot = search_bar
            .query_editor
            .update(cx, |editor, cx| editor.snapshot(window, cx));
        let cursor_row = search_bar
            .query_editor
            .read(cx)
            .selections
            .newest_display(&snapshot)
            .head()
            .row();
        let scroll_top = search_bar
            .query_editor
            .update(cx, |editor, cx| editor.scroll_position(cx).y);
        let visible_lines = search_bar
            .query_editor
            .read(cx)
            .visible_line_count()
            .unwrap_or(0.0);
        let scroll_bottom = scroll_top + visible_lines;
        assert!(
            (cursor_row.0 as f64) < scroll_bottom,
            "cursor row {cursor_row:?} should be visible (scroll range {scroll_top}..{scroll_bottom})"
        );
    });
}

#[perf]
#[gpui::test]
async fn test_replace_simple(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("expression", None, true, window, cx)
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            // We use $1 here as initially we should be in Text mode, where `$1` should be treated literally.
            editor.set_text("expr$1", window, cx);
        });
        search_bar.replace_all(&ReplaceAll, window, cx)
    });
    assert_eq!(
        editor.read_with(cx, |this, cx| { this.text(cx) }),
        r#"
        A regular expr$1 (shortened as regex or regexp;[1] also referred to as
        rational expr$1[2][3]) is a sequence of characters that specifies a search
        pattern in text. Usually such patterns are used by string-searching algorithms
        for "find" or "find and replace" operations on strings, or for input validation.
        "#
        .unindent()
    );

    // Search for word boundaries and replace just a single one.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("or", Some(SearchOptions::WHOLE_WORD), true, window, cx)
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            editor.set_text("banana", window, cx);
        });
        search_bar.replace_next(&ReplaceNext, window, cx)
    });
    // Notice how the first or in the text (shORtened) is not replaced. Neither are the remaining hits of `or` in the text.
    assert_eq!(
        editor.read_with(cx, |this, cx| { this.text(cx) }),
        r#"
        A regular expr$1 (shortened as regex banana regexp;[1] also referred to as
        rational expr$1[2][3]) is a sequence of characters that specifies a search
        pattern in text. Usually such patterns are used by string-searching algorithms
        for "find" or "find and replace" operations on strings, or for input validation.
        "#
        .unindent()
    );
    // Let's turn on regex mode.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(
                "\\[([^\\]]+)\\]",
                Some(SearchOptions::REGEX),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            editor.set_text("${1}number", window, cx);
        });
        search_bar.replace_all(&ReplaceAll, window, cx)
    });
    assert_eq!(
        editor.read_with(cx, |this, cx| { this.text(cx) }),
        r#"
        A regular expr$1 (shortened as regex banana regexp;1number also referred to as
        rational expr$12number3number) is a sequence of characters that specifies a search
        pattern in text. Usually such patterns are used by string-searching algorithms
        for "find" or "find and replace" operations on strings, or for input validation.
        "#
        .unindent()
    );
    // Now with a whole-word twist.
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search(
                "a\\w+s",
                Some(SearchOptions::REGEX | SearchOptions::WHOLE_WORD),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            editor.set_text("things", window, cx);
        });
        search_bar.replace_all(&ReplaceAll, window, cx)
    });
    // The only word affected by this edit should be `algorithms`, even though there's a bunch
    // of words in this text that would match this regex if not for WHOLE_WORD.
    assert_eq!(
        editor.read_with(cx, |this, cx| { this.text(cx) }),
        r#"
        A regular expr$1 (shortened as regex banana regexp;1number also referred to as
        rational expr$12number3number) is a sequence of characters that specifies a search
        pattern in text. Usually such patterns are used by string-searching things
        for "find" or "find and replace" operations on strings, or for input validation.
        "#
        .unindent()
    );
}

#[gpui::test]
async fn test_replace_focus(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("What a bad day!", window, cx)
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("bad", None, true, window, cx)
        })
        .await
        .unwrap();

    // Calling `toggle_replace` in the search bar ensures that the "Replace
    // *" buttons are rendered, so we can then simulate clicking the
    // buttons.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_replace(&ToggleReplace, window, cx)
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            editor.set_text("great", window, cx);
        });
    });

    // Focus on the editor instead of the search bar, as we want to ensure
    // that pressing the "Replace Next Match" button will work, even if the
    // search bar is not focused.
    cx.focus(&editor);

    // We'll not simulate clicking the "Replace Next Match " button, asserting that
    // the replacement was done.
    let button_bounds = cx
        .debug_bounds("ICON-ReplaceNext")
        .expect("'Replace Next Match' button should be visible");
    cx.simulate_click(button_bounds.center(), gpui::Modifiers::none());

    assert_eq!(
        editor.read_with(cx, |editor, cx| editor.text(cx)),
        "What a great day!"
    );
}

struct ReplacementTestParams<'a> {
    editor: &'a Entity<Editor>,
    search_bar: &'a Entity<BufferSearchBar>,
    cx: &'a mut VisualTestContext,
    search_text: &'static str,
    search_options: Option<SearchOptions>,
    replacement_text: &'static str,
    replace_all: bool,
    expected_text: String,
}

async fn run_replacement_test(options: ReplacementTestParams<'_>) {
    options
        .search_bar
        .update_in(options.cx, |search_bar, window, cx| {
            if let Some(options) = options.search_options {
                search_bar.set_search_options(options, cx);
            }
            search_bar.search(
                options.search_text,
                options.search_options,
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();

    options
        .search_bar
        .update_in(options.cx, |search_bar, window, cx| {
            search_bar.replacement_editor.update(cx, |editor, cx| {
                editor.set_text(options.replacement_text, window, cx);
            });

            if options.replace_all {
                search_bar.replace_all(&ReplaceAll, window, cx)
            } else {
                search_bar.replace_next(&ReplaceNext, window, cx)
            }
        });

    assert_eq!(
        options
            .editor
            .read_with(options.cx, |this, cx| { this.text(cx) }),
        options.expected_text
    );
}

#[perf]
#[gpui::test]
async fn test_replace_special_characters(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: "expression",
        search_options: None,
        replacement_text: r"\n",
        replace_all: true,
        expected_text: r#"
            A regular \n (shortened as regex or regexp;[1] also referred to as
            rational \n[2][3]) is a sequence of characters that specifies a search
            pattern in text. Usually such patterns are used by string-searching algorithms
            for "find" or "find and replace" operations on strings, or for input validation.
            "#
        .unindent(),
    })
    .await;

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: "or",
        search_options: Some(SearchOptions::WHOLE_WORD | SearchOptions::REGEX),
        replacement_text: r"\\\n\\\\",
        replace_all: false,
        expected_text: r#"
            A regular \n (shortened as regex \
            \\ regexp;[1] also referred to as
            rational \n[2][3]) is a sequence of characters that specifies a search
            pattern in text. Usually such patterns are used by string-searching algorithms
            for "find" or "find and replace" operations on strings, or for input validation.
            "#
        .unindent(),
    })
    .await;

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: r"(that|used) ",
        search_options: Some(SearchOptions::REGEX),
        replacement_text: r"$1\n",
        replace_all: true,
        expected_text: r#"
            A regular \n (shortened as regex \
            \\ regexp;[1] also referred to as
            rational \n[2][3]) is a sequence of characters that
            specifies a search
            pattern in text. Usually such patterns are used
            by string-searching algorithms
            for "find" or "find and replace" operations on strings, or for input validation.
            "#
        .unindent(),
    })
    .await;
}

#[gpui::test]
async fn test_replace_with_lookaround(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("316227766016837933199\n", window, cx)
    });

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: r"(\d)(?=(\d{4})+$)",
        search_options: Some(SearchOptions::REGEX),
        replacement_text: "$1,",
        replace_all: true,
        expected_text: "3,1622,7766,0168,3793,3199\n".to_string(),
    })
    .await;

    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("Xfoo\nbar\n", window, cx)
    });

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: r"foo\n(?<=Xfoo\n)bar",
        search_options: Some(SearchOptions::REGEX),
        replacement_text: "BAZ",
        replace_all: true,
        expected_text: "Xfoo\nbar\n".to_string(),
    })
    .await;

    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("food: bar\nfoo: bar\n", window, cx)
    });

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: r"(?<=foo: )bar",
        search_options: Some(SearchOptions::REGEX),
        replacement_text: "BAZ",
        replace_all: false,
        expected_text: "food: bar\nfoo: BAZ\n".to_string(),
    })
    .await;
}

#[gpui::test]
async fn test_replace_with_lookaround_in_multibuffer(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_multibuffer_test(cx);

    run_replacement_test(ReplacementTestParams {
        editor: &editor,
        search_bar: &search_bar,
        cx,
        search_text: r"\w+(?= expression)",
        search_options: Some(SearchOptions::REGEX),
        replacement_text: "SOME",
        replace_all: true,
        expected_text: r#"
            A SOME expression (shortened as regex or regexp;[1] also referred to as
            SOME expression[2][3]) is a sequence of characters that specifies a search
            pattern in text. Usually such patterns are used by string-searching algorithms
            for "find" or "find and replace" operations on strings, or for input validation.
            Some Additional text with the term SOME expression in it.
            There two lines."#
            .unindent(),
    })
    .await;
}

#[gpui::test]
async fn test_deploy_replace_focuses_replacement_editor(cx: &mut TestAppContext) {
    init_globals(cx);
    let (editor, search_bar, cx) = init_test(cx);

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 8)..DisplayPoint::new(DisplayRow(0), 16)
            ])
        });
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.deploy(
            &Deploy {
                focus: true,
                replace_enabled: true,
                selection_search_enabled: false,
            },
            None,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    search_bar.update_in(cx, |search_bar, window, cx| {
        assert!(
            search_bar
                .replacement_editor
                .focus_handle(cx)
                .is_focused(window),
            "replacement editor should be focused when deploying replace with a selection",
        );
        assert!(
            !search_bar.query_editor.focus_handle(cx).is_focused(window),
            "search editor should not be focused when replacement editor is focused",
        );
    });
}

#[gpui::test]
async fn test_toggle_soft_wrap_relays_to_searched_editor(cx: &mut TestAppContext) {
    init_globals(cx);
    let (editor, search_bar, cx) = init_test(cx);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.deploy(
            &Deploy {
                focus: true,
                replace_enabled: false,
                selection_search_enabled: false,
            },
            None,
            window,
            cx,
        );
    });
    cx.run_until_parked();

    search_bar.update_in(cx, |search_bar, window, cx| {
        assert!(
            search_bar.query_editor.focus_handle(cx).is_focused(window),
            "query editor should be focused after deploying the search bar",
        );
    });
    editor.update_in(cx, |editor, _, cx| {
        assert!(
            matches!(editor.soft_wrap_mode(cx), SoftWrap::None),
            "soft wrap should be disabled initially",
        );
    });

    cx.dispatch_action(ToggleSoftWrap);
    cx.run_until_parked();

    editor.update_in(cx, |editor, _, cx| {
        assert!(
            matches!(editor.soft_wrap_mode(cx), SoftWrap::EditorWidth),
            "toggling soft wrap while the search bar is focused should affect the searched editor",
        );
    });
    search_bar.update_in(cx, |search_bar, window, cx| {
        assert!(
            search_bar.query_editor.focus_handle(cx).is_focused(window),
            "focus should stay in the search bar",
        );
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
async fn test_cmd_e_then_cmd_g_uses_selection_for_find(cx: &mut TestAppContext) {
    init_globals(cx);
    let app_state = cx.update(AppState::test);
    let project = Project::test(app_state.fs.clone(), [], cx).await;
    let buffer = cx.new(|cx| {
        Buffer::local(
            r#"
                dad
                cat
                mom
                dog
                dog
                cat
                dad
                mom
                "#
            .unindent(),
            cx,
        )
    });
    let multibuffer = cx.update(|cx| MultiBuffer::build_from_buffer(buffer, cx));
    let mut editor = None;
    let mut search_bar = None;

    let window = cx.add_window(|window, cx| {
        let default_key_bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            "keymaps/default-macos.json",
            cx,
        )
        .unwrap();
        cx.bind_keys(default_key_bindings);
        let workspace = cx.new(|cx| Workspace::test_new(project.clone(), window, cx));
        let multi_workspace = MultiWorkspace::new(workspace.clone(), window, cx);
        let buffer_search_bar = cx.new(|cx| BufferSearchBar::new(None, window, cx));
        workspace.update(cx, |workspace, cx| {
            workspace.active_pane().update(cx, |pane, cx| {
                pane.toolbar().update(cx, |toolbar, cx| {
                    toolbar.add_item(buffer_search_bar.clone(), window, cx);
                });
            });
        });
        let editor_handle = cx.new(|cx| {
            Editor::new(
                editor::EditorMode::full(),
                multibuffer.clone(),
                Some(project.clone()),
                window,
                cx,
            )
        });
        workspace.update(cx, |workspace, cx| {
            workspace.add_item_to_center(Box::new(editor_handle.clone()), window, cx);
        });
        window.focus(&editor_handle.focus_handle(cx), cx);
        search_bar = Some(buffer_search_bar);
        editor = Some(editor_handle);
        multi_workspace
    });
    let cx = VisualTestContext::from_window(*window, cx).into_mut();
    let editor = editor.unwrap();
    let search_bar = search_bar.unwrap();

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(3), 1)..DisplayPoint::new(DisplayRow(3), 1)
            ]);
        });
    });

    cx.simulate_keystrokes("cmd-e");

    search_bar.read_with(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "dog");
        assert_eq!(search_bar.active_match_index, Some(0));
    });
    cx.read(|cx| {
        assert_eq!(
            cx.read_from_find_pasteboard().and_then(|item| item.text()),
            Some("dog".to_string())
        );
    });

    cx.simulate_keystrokes("cmd-g");
    assert_eq!(
        editor.update(cx, |editor, cx| editor
            .selections
            .display_ranges(&editor.display_snapshot(cx))),
        [DisplayPoint::new(DisplayRow(4), 0)..DisplayPoint::new(DisplayRow(4), 3)]
    );

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(1), 1)..DisplayPoint::new(DisplayRow(1), 1)
            ]);
        });
    });

    cx.simulate_keystrokes("cmd-e");

    search_bar.read_with(cx, |search_bar, cx| {
        assert_eq!(search_bar.query(cx), "cat");
        assert_eq!(search_bar.active_match_index, Some(0));
    });
    cx.read(|cx| {
        assert_eq!(
            cx.read_from_find_pasteboard().and_then(|item| item.text()),
            Some("cat".to_string())
        );
    });

    cx.simulate_keystrokes("cmd-g");
    assert_eq!(
        editor.update(cx, |editor, cx| editor
            .selections
            .display_ranges(&editor.display_snapshot(cx))),
        [DisplayPoint::new(DisplayRow(5), 0)..DisplayPoint::new(DisplayRow(5), 3)]
    );
}

#[perf]
#[gpui::test]
async fn test_find_matches_in_selections_singleton_buffer_multiple_selections(
    cx: &mut TestAppContext,
) {
    init_globals(cx);
    let buffer = cx.new(|cx| {
        Buffer::local(
            r#"
                aaa bbb aaa ccc
                aaa bbb aaa ccc
                aaa bbb aaa ccc
                aaa bbb aaa ccc
                aaa bbb aaa ccc
                aaa bbb aaa ccc
                "#
            .unindent(),
            cx,
        )
    });
    let cx = cx.add_empty_window();
    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges(vec![Point::new(1, 0)..Point::new(2, 4)])
        })
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        let deploy = Deploy {
            focus: true,
            replace_enabled: false,
            selection_search_enabled: true,
        };
        search_bar.deploy(&deploy, None, window, cx);
    });

    cx.run_until_parked();

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("aaa", None, true, window, cx)
        })
        .await
        .unwrap();

    editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.search_background_highlights(cx),
            &[
                Point::new(1, 0)..Point::new(1, 3),
                Point::new(1, 8)..Point::new(1, 11),
                Point::new(2, 0)..Point::new(2, 3),
            ]
        );
    });
}

#[perf]
#[gpui::test]
async fn test_find_matches_in_selections_multiple_excerpts_buffer_multiple_selections(
    cx: &mut TestAppContext,
) {
    init_globals(cx);
    let text = r#"
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc

            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            aaa bbb aaa ccc
            "#
    .unindent();

    let cx = cx.add_empty_window();
    let editor = cx.new_window_entity(|window, cx| {
        let multibuffer = MultiBuffer::build_multi(
            [
                (
                    &text,
                    vec![
                        Point::new(0, 0)..Point::new(2, 0),
                        Point::new(4, 0)..Point::new(5, 0),
                    ],
                ),
                (&text, vec![Point::new(9, 0)..Point::new(11, 0)]),
            ],
            cx,
        );
        Editor::for_multibuffer(multibuffer, None, window, cx)
    });

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges(vec![
                Point::new(1, 0)..Point::new(1, 4),
                Point::new(5, 3)..Point::new(6, 4),
            ])
        })
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        let deploy = Deploy {
            focus: true,
            replace_enabled: false,
            selection_search_enabled: true,
        };
        search_bar.deploy(&deploy, None, window, cx);
    });

    cx.run_until_parked();

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("aaa", None, true, window, cx)
        })
        .await
        .unwrap();

    editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.search_background_highlights(cx),
            &[
                Point::new(1, 0)..Point::new(1, 3),
                Point::new(5, 8)..Point::new(5, 11),
                Point::new(6, 0)..Point::new(6, 3),
            ]
        );
    });
}

#[perf]
#[gpui::test]
async fn test_hides_and_uses_secondary_when_in_singleton_buffer(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    let initial_location = search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor), window, cx)
    });

    assert_eq!(initial_location, ToolbarItemLocation::Secondary);

    let mut events = cx.events::<ToolbarItemEvent, BufferSearchBar>(&search_bar);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.dismiss(&Dismiss, window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::Hidden))
    );

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.show(window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::Secondary))
    );
}

#[perf]
#[gpui::test]
async fn test_uses_primary_left_when_in_multi_buffer(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_multibuffer_test(cx);

    let initial_location = search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor), window, cx)
    });

    assert_eq!(initial_location, ToolbarItemLocation::PrimaryLeft);

    let mut events = cx.events::<ToolbarItemEvent, BufferSearchBar>(&search_bar);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.dismiss(&Dismiss, window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::PrimaryLeft))
    );

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.show(window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::PrimaryLeft))
    );
}

#[perf]
#[gpui::test]
async fn test_no_expand_collapse_option_when_item_is_not_buffer_backed(cx: &mut TestAppContext) {
    // Items that are backed by neither a singleton buffer nor a
    // multibuffer, for example, the LSP log view, report
    // `ItemBufferKind::None` and must not show the expand/collapse all
    // files button.

    // A searchable item that reports `ItemBufferKind::None`, like the LSP
    // log view.
    struct NonBufferSearchableItem {
        focus_handle: FocusHandle,
    }

    impl EventEmitter<()> for NonBufferSearchableItem {}
    impl EventEmitter<SearchEvent> for NonBufferSearchableItem {}

    impl Focusable for NonBufferSearchableItem {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus_handle.clone()
        }
    }

    impl Render for NonBufferSearchableItem {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    impl Item for NonBufferSearchableItem {
        type Event = ();

        fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
            "Non-buffer item".into()
        }

        fn as_searchable(
            &self,
            handle: &Entity<Self>,
            _: &App,
        ) -> Option<Box<dyn SearchableItemHandle>> {
            Some(Box::new(handle.clone()))
        }

        fn buffer_kind(&self, _: &App) -> ItemBufferKind {
            ItemBufferKind::None
        }
    }

    impl SearchableItem for NonBufferSearchableItem {
        type Match = ();

        fn clear_matches(&mut self, _: &mut Window, _: &mut Context<Self>) {}
        fn update_matches(
            &mut self,
            _: &[Self::Match],
            _: Option<usize>,
            _: SearchToken,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
        }
        fn query_suggestion(
            &mut self,
            _: Option<SeedQuerySetting>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> String {
            String::new()
        }
        fn activate_match(
            &mut self,
            _: usize,
            _: &[Self::Match],
            _: SearchToken,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
        }
        fn select_matches(
            &mut self,
            _: &[Self::Match],
            _: SearchToken,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
        }
        fn replace(
            &mut self,
            _: &Self::Match,
            _: &SearchQuery,
            _: SearchToken,
            _: &mut Window,
            _: &mut Context<Self>,
        ) {
        }
        fn find_matches(
            &mut self,
            _: Arc<SearchQuery>,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Task<Vec<Self::Match>> {
            Task::ready(Vec::new())
        }
        fn active_match_index(
            &mut self,
            _: Direction,
            _: &[Self::Match],
            _: SearchToken,
            _: &mut Window,
            _: &mut Context<Self>,
        ) -> Option<usize> {
            None
        }
    }

    init_globals(cx);
    let window = cx.add_window(|window, cx| {
        let item = cx.new(|cx| NonBufferSearchableItem {
            focus_handle: cx.focus_handle(),
        });
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&item), window, cx);
        search_bar
    });
    let search_bar = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(*window, cx).into_mut();

    search_bar.read_with(cx, |search_bar, cx| {
        assert!(
            !search_bar.needs_expand_collapse_option(cx),
            "Items reporting ItemBufferKind::None must not get the expand/collapse button"
        );
    });
}

#[perf]
#[gpui::test]
async fn test_hides_and_uses_secondary_when_part_of_project_search(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_multibuffer_test(cx);

    editor.update(cx, |editor, _| {
        editor.set_in_project_search(true);
    });

    let initial_location = search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor), window, cx)
    });

    assert_eq!(initial_location, ToolbarItemLocation::Hidden);

    let mut events = cx.events::<ToolbarItemEvent, BufferSearchBar>(&search_bar);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.dismiss(&Dismiss, window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::Hidden))
    );

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.show(window, cx);
    });

    assert_eq!(
        events.try_recv().unwrap(),
        (ToolbarItemEvent::ChangeLocation(ToolbarItemLocation::Secondary))
    );
}

#[perf]
#[gpui::test]
async fn test_sets_collapsed_when_editor_fold_events_emitted(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_multibuffer_test(cx);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor), window, cx);
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.fold_all(&FoldAll, window, cx);
    });
    cx.run_until_parked();

    let is_collapsed = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(is_collapsed);

    editor.update_in(cx, |editor, window, cx| {
        editor.unfold_all(&UnfoldAll, window, cx);
    });
    cx.run_until_parked();

    let is_collapsed = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(!is_collapsed);
}

#[perf]
#[gpui::test]
async fn test_collapse_state_syncs_after_manual_buffer_fold(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_multibuffer_test(cx);

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor), window, cx);
    });

    // Fold all buffers via fold_all
    editor.update_in(cx, |editor, window, cx| {
        editor.fold_all(&FoldAll, window, cx);
    });
    cx.run_until_parked();

    let has_any_folded = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(
        has_any_folded,
        "All buffers should be folded after fold_all"
    );

    // Manually unfold one buffer (simulating a chevron click)
    let first_buffer_id = editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .snapshot(cx)
            .excerpts()
            .nth(0)
            .unwrap()
            .context
            .start
            .buffer_id
    });
    editor.update_in(cx, |editor, _window, cx| {
        editor.unfold_buffer(first_buffer_id, cx);
    });

    let has_any_folded = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(
        has_any_folded,
        "Should still report folds when only one buffer is unfolded"
    );

    // Manually unfold the second buffer too
    let second_buffer_id = editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .snapshot(cx)
            .excerpts()
            .nth(1)
            .unwrap()
            .context
            .start
            .buffer_id
    });
    editor.update_in(cx, |editor, _window, cx| {
        editor.unfold_buffer(second_buffer_id, cx);
    });

    let has_any_folded = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(
        !has_any_folded,
        "No folds should remain after unfolding all buffers individually"
    );

    // Manually fold one buffer back
    editor.update_in(cx, |editor, _window, cx| {
        editor.fold_buffer(first_buffer_id, cx);
    });

    let has_any_folded = editor.read_with(cx, |editor, cx| editor.has_any_buffer_folded(cx));
    assert!(
        has_any_folded,
        "Should report folds after manually folding one buffer"
    );
}

#[perf]
#[gpui::test]
async fn test_search_options_changes(cx: &mut TestAppContext) {
    let (_editor, search_bar, cx) = init_test(cx);
    update_search_settings(
        SearchSettings {
            whole_word: false,
            case_sensitive: false,
            include_ignored: false,
            regex: false,
            center_on_match: false,
            search_on_type: false,
        },
        cx,
    );

    let deploy = Deploy {
        focus: true,
        replace_enabled: false,
        selection_search_enabled: true,
    };

    search_bar.update_in(cx, |search_bar, window, cx| {
        assert_eq!(
            search_bar.search_options,
            SearchOptions::NONE,
            "Should have no search options enabled by default"
        );
        search_bar.toggle_search_option(SearchOptions::WHOLE_WORD, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::WHOLE_WORD,
            "Should enable the option toggled"
        );
        assert!(
            !search_bar.dismissed,
            "Search bar should be present and visible"
        );
        search_bar.deploy(&deploy, None, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::WHOLE_WORD,
            "After (re)deploying, the option should still be enabled"
        );

        search_bar.dismiss(&Dismiss, window, cx);
        search_bar.deploy(&deploy, None, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::WHOLE_WORD,
            "After hiding and showing the search bar, search options should be preserved"
        );

        search_bar.toggle_search_option(SearchOptions::REGEX, window, cx);
        search_bar.toggle_search_option(SearchOptions::WHOLE_WORD, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::REGEX,
            "Should enable the options toggled"
        );
        assert!(
            !search_bar.dismissed,
            "Search bar should be present and visible"
        );
        search_bar.toggle_search_option(SearchOptions::WHOLE_WORD, window, cx);
    });

    update_search_settings(
        SearchSettings {
            whole_word: false,
            case_sensitive: true,
            include_ignored: false,
            regex: false,
            center_on_match: false,
            search_on_type: false,
        },
        cx,
    );
    search_bar.update_in(cx, |search_bar, window, cx| {
        assert_eq!(
            search_bar.search_options,
            SearchOptions::REGEX | SearchOptions::WHOLE_WORD,
            "Should have no search options enabled by default"
        );

        search_bar.deploy(&deploy, None, window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::REGEX | SearchOptions::WHOLE_WORD,
            "Toggling a non-dismissed search bar with custom options should not change the default options"
        );
        search_bar.dismiss(&Dismiss, window, cx);
        search_bar.deploy(&deploy, None, window, cx);
        assert_eq!(
            search_bar.configured_options,
            SearchOptions::CASE_SENSITIVE,
            "After a settings update and toggling the search bar, configured options should be updated"
        );
        assert_eq!(
            search_bar.search_options,
            SearchOptions::CASE_SENSITIVE,
            "After a settings update and toggling the search bar, configured options should be used"
        );
    });

    update_search_settings(
        SearchSettings {
            whole_word: true,
            case_sensitive: true,
            include_ignored: false,
            regex: false,
            center_on_match: false,
            search_on_type: false,
        },
        cx,
    );

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.deploy(&deploy, None, window, cx);
        search_bar.dismiss(&Dismiss, window, cx);
        search_bar.show(window, cx);
        assert_eq!(
            search_bar.search_options,
            SearchOptions::CASE_SENSITIVE | SearchOptions::WHOLE_WORD,
            "Calling deploy on an already deployed search bar should not prevent settings updates from being detected"
        );
    });
}

#[gpui::test]
async fn test_select_occurrence_case_sensitivity(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);
    let mut editor_cx = EditorTestContext::for_editor_in(editor, cx).await;

    // Start with case sensitive search settings.
    let mut search_settings = SearchSettings::default();
    search_settings.case_sensitive = true;
    update_search_settings(search_settings, cx);
    search_bar.update(cx, |search_bar, cx| {
        let mut search_options = search_bar.search_options;
        search_options.insert(SearchOptions::CASE_SENSITIVE);
        search_bar.set_search_options(search_options, cx);
    });

    editor_cx.set_state("«ˇfoo»\nFOO\nFoo\nfoo");
    editor_cx.update_editor(|e, window, cx| {
        e.select_next(&Default::default(), window, cx).unwrap();
    });
    editor_cx.assert_editor_state("«ˇfoo»\nFOO\nFoo\n«ˇfoo»");

    // Update the search bar's case sensitivite toggle, so we can later
    // confirm that `select_next` will now be case-insensitive.
    editor_cx.set_state("«ˇfoo»\nFOO\nFoo\nfoo");
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_case_sensitive(&Default::default(), window, cx);
    });
    editor_cx.update_editor(|e, window, cx| {
        e.select_next(&Default::default(), window, cx).unwrap();
    });
    editor_cx.assert_editor_state("«ˇfoo»\n«ˇFOO»\nFoo\nfoo");

    // Confirm that, after dismissing the search bar, only the editor's
    // search settings actually affect the behavior of `select_next`.
    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.dismiss(&Default::default(), window, cx);
    });
    editor_cx.set_state("«ˇfoo»\nFOO\nFoo\nfoo");
    editor_cx.update_editor(|e, window, cx| {
        e.select_next(&Default::default(), window, cx).unwrap();
    });
    editor_cx.assert_editor_state("«ˇfoo»\nFOO\nFoo\n«ˇfoo»");

    // Update the editor's search settings, disabling case sensitivity, to
    // check that the value is respected.
    let mut search_settings = SearchSettings::default();
    search_settings.case_sensitive = false;
    update_search_settings(search_settings, cx);
    editor_cx.set_state("«ˇfoo»\nFOO\nFoo\nfoo");
    editor_cx.update_editor(|e, window, cx| {
        e.select_next(&Default::default(), window, cx).unwrap();
    });
    editor_cx.assert_editor_state("«ˇfoo»\n«ˇFOO»\nFoo\nfoo");
}

#[gpui::test]
async fn test_regex_search_does_not_highlight_non_matching_occurrences(cx: &mut TestAppContext) {
    init_globals(cx);
    let buffer = cx.new(|cx| {
        Buffer::local(
            "something is at the top\nsomething is behind something\nsomething is at the bottom\n",
            cx,
        )
    });
    let cx = cx.add_empty_window();
    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));
    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_search_option(SearchOptions::REGEX, window, cx);
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("^something", None, true, window, cx)
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.select_next_match(&SelectNextMatch, window, cx);
    });

    // Advance past the debounce so the selection occurrence highlight would
    // have fired if it were not suppressed by the active buffer search.
    cx.executor()
        .advance_clock(SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT + Duration::from_millis(1));
    cx.run_until_parked();

    editor.update(cx, |editor, cx| {
        assert!(
            !editor.has_background_highlights(HighlightKey::SelectedTextHighlight),
            "selection occurrence highlights must be suppressed during buffer search"
        );
        assert_eq!(
            editor.search_background_highlights(cx).len(),
            3,
            "expected exactly 3 search highlights (one per line start)"
        );
    });

    // Manually select "something" — this should restore occurrence highlights
    // because it clears the search-navigation flag.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(0, 0)..Point::new(0, 9)])
        });
    });

    cx.executor()
        .advance_clock(SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT + Duration::from_millis(1));
    cx.run_until_parked();

    editor.update(cx, |editor, _cx| {
        assert!(
            editor.has_background_highlights(HighlightKey::SelectedTextHighlight),
            "selection occurrence highlights must be restored after a manual selection"
        );
    });
}

#[gpui::test]
async fn test_replace_with_non_ascii_characters(cx: &mut TestAppContext) {
    let (editor, search_bar, cx) = init_test(cx);

    editor.update_in(cx, |editor, window, cx| {
        editor.set_text("￥100 ￥200 ￥100", window, cx)
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("￥", None, true, window, cx)
        })
        .await
        .unwrap();

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.replacement_editor.update(cx, |editor, cx| {
            editor.set_text("\\n", window, cx);
        });
        search_bar.replace_all(&ReplaceAll, window, cx)
    });

    assert_eq!(
        editor.read_with(cx, |this, cx| this.text(cx)),
        "\\n100 \\n200 \\n100"
    );
}

#[gpui::test]
async fn test_seeded_query_is_escaped_in_regex_mode(cx: &mut TestAppContext) {
    init_globals(cx);
    let buffer = cx.new(|cx| Buffer::local("z.d\nzed\n", cx));
    let cx = cx.add_empty_window();
    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));
    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    // Select "z.d" on the first line.
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
            s.select_ranges([Point::new(0, 0)..Point::new(0, 3)])
        });
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_search_option(SearchOptions::REGEX, window, cx);
        search_bar.search_suggested(Some(SeedQuerySetting::Selection), window, cx);
    });
    cx.run_until_parked();

    search_bar.read_with(cx, |search_bar, cx| {
        assert_eq!(
            search_bar.query(cx),
            r"z\.d",
            "seeded regex query must be escaped"
        );
    });

    editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.search_background_highlights(cx).len(),
            1,
            "only the literal 'z.d' should match, not 'zed'"
        );
    });
}

#[gpui::test]
async fn test_set_active_pane_item_syncs_select_search_options(cx: &mut TestAppContext) {
    init_globals(cx);

    let cx = cx.add_empty_window();
    let buffer_a = cx.new(|cx| Buffer::local("zed\nZED\n", cx));
    let buffer_b = cx.new(|cx| Buffer::local("zed\nZED\n", cx));
    let editor_a =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer_a.clone(), None, window, cx));
    let editor_b =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer_b.clone(), None, window, cx));

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor_a), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    search_bar.update(cx, |search_bar, cx| {
        search_bar.set_search_options(SearchOptions::CASE_SENSITIVE, cx)
    });

    editor_a.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)
            ]);
        });

        editor
            .select_next(&Default::default(), window, cx)
            .expect("selecting next should succeed, even if selections are not changed");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)]
        );
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_active_pane_item(Some(&editor_b), window, cx)
    });

    editor_b.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)
            ]);
        });

        editor
            .select_next(&Default::default(), window, cx)
            .expect("selecting next should succeed, even if selections are not changed");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)]
        );
    });

    editor_a.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)
            ]);
        });

        editor
            .select_next(&Default::default(), window, cx)
            .expect("selecting next should succeed, even if selections are not changed");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3),
                DisplayPoint::new(DisplayRow(1), 0)..DisplayPoint::new(DisplayRow(1), 3)
            ]
        );
    });
}

#[gpui::test]
async fn test_search_option_change_during_selections(cx: &mut TestAppContext) {
    init_globals(cx);

    let cx = cx.add_empty_window();
    let buffer = cx.new(|cx| Buffer::local("abc\ndefabc\nghiabc\nabc", cx));
    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)
            ]);
        });

        editor
            .select_next(&Default::default(), window, cx)
            .expect("should be able to select next");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3),
                DisplayPoint::new(DisplayRow(1), 3)..DisplayPoint::new(DisplayRow(1), 6)
            ]
        );
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.toggle_whole_word(&Default::default(), window, cx)
    });

    editor.update_in(cx, |editor, window, cx| {
        editor
            .select_next(&Default::default(), window, cx)
            .expect("should be able to select next");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3),
                DisplayPoint::new(DisplayRow(1), 3)..DisplayPoint::new(DisplayRow(1), 6),
                DisplayPoint::new(DisplayRow(3), 0)..DisplayPoint::new(DisplayRow(3), 3)
            ]
        );
    });
}

#[gpui::test]
async fn test_show_syncs_select_search_options(cx: &mut TestAppContext) {
    init_globals(cx);

    let cx = cx.add_empty_window();
    let buffer = cx.new(|cx| Buffer::local("zed\nzedfoo\nzed", cx));
    let editor =
        cx.new_window_entity(|window, cx| Editor::for_buffer(buffer.clone(), None, window, cx));

    let search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    search_bar.update_in(cx, |search_bar, window, cx| {
        search_bar.set_search_options(SearchOptions::WHOLE_WORD, cx);

        search_bar.dismiss(&Default::default(), window, cx);
        search_bar.show(window, cx)
    });

    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_display_ranges([
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3)
            ]);
        });

        editor
            .select_next(&Default::default(), window, cx)
            .expect("should be able to select next");

        assert_eq!(
            editor
                .selections
                .display_ranges(&editor.display_snapshot(cx)),
            vec![
                DisplayPoint::new(DisplayRow(0), 0)..DisplayPoint::new(DisplayRow(0), 3),
                DisplayPoint::new(DisplayRow(2), 0)..DisplayPoint::new(DisplayRow(2), 3)
            ]
        );
    });
}

#[gpui::test]
async fn test_shift_enter_selects_previous_match_with_jetbrains_keymap(cx: &mut TestAppContext) {
    init_globals(cx);
    let buffer = cx.new(|cx| Buffer::local("zed\nzed\nzed\n", cx));
    let mut editor = None;
    let window = cx.add_window(|window, cx| {
        let mut default_bindings = settings::KeymapFile::load_asset_allow_partial_failure(
            settings::DEFAULT_KEYMAP_PATH,
            cx,
        )
        .unwrap();
        for binding in &mut default_bindings {
            binding.set_meta(settings::KeybindSource::Default.meta());
        }
        cx.bind_keys(default_bindings);

        let jetbrains_keymap_path = settings::BaseKeymap::JetBrains
            .asset_path()
            .expect("JetBrains base keymap should have an asset path");
        let mut jetbrains_bindings =
            settings::KeymapFile::load_asset_allow_partial_failure(jetbrains_keymap_path, cx)
                .unwrap();
        for binding in &mut jetbrains_bindings {
            binding.set_meta(settings::KeybindSource::Base.meta());
        }
        cx.bind_keys(jetbrains_bindings);

        editor = Some(cx.new(|cx| Editor::for_buffer(buffer.clone(), None, window, cx)));
        let mut search_bar = BufferSearchBar::new(None, window, cx);
        search_bar.set_active_pane_item(Some(&editor.clone().unwrap()), window, cx);
        search_bar.show(window, cx);
        search_bar
    });
    let search_bar = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(*window, cx).into_mut();

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("zed", None, true, window, cx)
        })
        .await
        .unwrap();

    let match_count = search_bar
        .read_with(cx, |search_bar, _| {
            search_bar
                .searchable_items_with_matches
                .values()
                .next()
                .map(|(matches, _)| matches.len())
        })
        .expect("search should have populated matches");
    assert!(
        match_count >= 2,
        "test precondition: need at least 2 matches, got {match_count}"
    );
    assert_eq!(
        search_bar.read_with(cx, |search_bar, _| search_bar.active_match_index),
        Some(0),
        "the first match should be active after searching"
    );

    let query_focus = search_bar.read_with(cx, |search_bar, cx| {
        search_bar.query_editor.focus_handle(cx)
    });
    cx.update(|window, cx| window.focus(&query_focus, cx));
    cx.update(|window, cx| {
        assert!(
            query_focus.contains_focused(window, cx),
            "query editor must be focused before simulating shift-enter"
        );
    });

    cx.simulate_keystrokes("shift-enter");
    cx.run_until_parked();

    let query_text = search_bar.read_with(cx, |search_bar, cx| {
        search_bar.query_editor.read(cx).text(cx)
    });
    assert!(
        !query_text.contains('\n'),
        "shift-enter must not insert a newline into the query; got {query_text:?}"
    );
    assert_eq!(
        search_bar.read_with(cx, |search_bar, _| search_bar.active_match_index),
        Some(match_count - 1),
        "shift-enter should wrap from the first to the last match"
    );
}

fn update_search_settings(search_settings: SearchSettings, cx: &mut TestAppContext) {
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.search = Some(SearchSettingsContent {
                    whole_word: Some(search_settings.whole_word),
                    case_sensitive: Some(search_settings.case_sensitive),
                    include_ignored: Some(search_settings.include_ignored),
                    regex: Some(search_settings.regex),
                    center_on_match: Some(search_settings.center_on_match),
                    search_on_type: Some(search_settings.search_on_type),
                });
            });
        });
    });
}
