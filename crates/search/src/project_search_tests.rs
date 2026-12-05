use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{self, AtomicUsize},
    },
    time::Duration,
};

use super::*;
use editor::{DisplayPoint, ToPoint, display_map::DisplayRow};
use gpui::{Action, TestAppContext, VisualTestContext, WindowHandle};
use language::{FakeLspAdapter, Point as BufferPoint, rust_lang};
use pretty_assertions::assert_eq;
use project::{FakeFs, Fs};
use serde_json::json;
use settings::{
    InlayHintSettingsContent, SearchSettingsContent, SeedQuerySetting, SettingsStore, SplicingVec,
    ThemeColorsContent, ThemeStyleContent,
};
use util::{path, paths::PathStyle, rel_path::rel_path};
use util_macros::perf;
use workspace::{DeploySearch, MultiWorkspace, SaveIntent};

#[test]
fn test_split_glob_patterns() {
    assert_eq!(split_glob_patterns("a,b,c"), vec!["a", "b", "c"]);
    assert_eq!(split_glob_patterns("a, b, c"), vec!["a", " b", " c"]);
    assert_eq!(
        split_glob_patterns("src/{a,b}/**/*.rs"),
        vec!["src/{a,b}/**/*.rs"]
    );
    assert_eq!(
        split_glob_patterns("src/{a,b}/*.rs, tests/**/*.rs"),
        vec!["src/{a,b}/*.rs", " tests/**/*.rs"]
    );
    assert_eq!(split_glob_patterns("{a,b},{c,d}"), vec!["{a,b}", "{c,d}"]);
    assert_eq!(split_glob_patterns("{{a,b},{c,d}}"), vec!["{{a,b},{c,d}}"]);
    assert_eq!(split_glob_patterns(""), vec![""]);
    assert_eq!(split_glob_patterns("a"), vec!["a"]);
    // Escaped characters should not be treated as special
    assert_eq!(split_glob_patterns(r"a\,b,c"), vec![r"a\,b", "c"]);
    assert_eq!(split_glob_patterns(r"\{a,b\}"), vec![r"\{a", r"b\}"]);
    assert_eq!(split_glob_patterns(r"a\\,b"), vec![r"a\\", "b"]);
    assert_eq!(split_glob_patterns(r"a\\\,b"), vec![r"a\\\,b"]);
}

#[perf]
#[gpui::test]
async fn test_ignored_dot_git_directory_results_follow_include_ignored_option(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            ".gitignore": "log/\n",
            "app": {
                "a.txt": "hello",
            },
            "log": {
                ".git": {},
                "b.txt": "hello",
            },
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search, window, cx, None)
    });

    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        1
    );

    search_view
        .update(cx, |search_view, _, cx| {
            search_view.toggle_search_option(SearchOptions::INCLUDE_IGNORED, cx);
        })
        .unwrap();
    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        2
    );

    search_view
        .update(cx, |search_view, _, cx| {
            search_view.toggle_search_option(SearchOptions::INCLUDE_IGNORED, cx);
        })
        .unwrap();
    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        1
    );
}

#[perf]
#[gpui::test]
async fn test_unignored_dot_git_directory_results_are_included(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "app": {
                "a.txt": "hello",
            },
            "log": {
                ".git": {},
                "b.txt": "hello",
            },
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search, window, cx, None)
    });

    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        2
    );
}

#[perf]
#[gpui::test]
async fn test_nested_gitignore_results_follow_include_ignored_option(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "app": {
                "a.txt": "hello",
            },
            "log": {
                ".git": {},
                ".gitignore": "b.txt\n",
                "b.txt": "hello",
            },
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search, window, cx, None)
    });

    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        1
    );

    search_view
        .update(cx, |search_view, _, cx| {
            search_view.toggle_search_option(SearchOptions::INCLUDE_IGNORED, cx);
        })
        .unwrap();
    perform_search(search_view, "hello", cx);
    assert_eq!(
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.entity.read(cx).match_ranges.len()
            })
            .unwrap(),
        2
    );
}

#[perf]
#[gpui::test]
async fn test_project_search(cx: &mut TestAppContext) {
    fn dp(row: u32, col: u32) -> DisplayPoint {
        DisplayPoint::new(DisplayRow(row), col)
    }

    fn assert_active_match_index(
        search_view: &WindowHandle<ProjectSearchView>,
        cx: &mut TestAppContext,
        expected_index: usize,
    ) {
        search_view
            .update(cx, |search_view, _window, _cx| {
                assert_eq!(search_view.active_match_index, Some(expected_index));
            })
            .unwrap();
    }

    fn assert_selection_range(
        search_view: &WindowHandle<ProjectSearchView>,
        cx: &mut TestAppContext,
        expected_range: Range<DisplayPoint>,
    ) {
        search_view
            .update(cx, |search_view, _window, cx| {
                assert_eq!(
                    search_view.results_editor.update(cx, |editor, cx| editor
                        .selections
                        .display_ranges(&editor.display_snapshot(cx))),
                    [expected_range]
                );
            })
            .unwrap();
    }

    fn assert_highlights(
        search_view: &WindowHandle<ProjectSearchView>,
        cx: &mut TestAppContext,
        expected_highlights: Vec<(Range<DisplayPoint>, &str)>,
    ) {
        search_view
            .update(cx, |search_view, window, cx| {
                let match_bg = cx.theme().colors().search_match_background;
                let active_match_bg = cx.theme().colors().search_active_match_background;
                let selection_bg = cx
                    .theme()
                    .colors()
                    .editor_document_highlight_bracket_background;

                let highlights: Vec<_> = expected_highlights
                    .into_iter()
                    .map(|(range, color_type)| {
                        let color = match color_type {
                            "active" => active_match_bg,
                            "match" => match_bg,
                            "selection" => selection_bg,
                            _ => panic!("Unknown color type"),
                        };
                        (range, color)
                    })
                    .collect();

                assert_eq!(
                    search_view.results_editor.update(cx, |editor, cx| editor
                        .all_text_background_highlights(window, cx)),
                    highlights.as_slice()
                );
            })
            .unwrap();
    }

    fn select_match(
        search_view: &WindowHandle<ProjectSearchView>,
        cx: &mut TestAppContext,
        direction: Direction,
    ) {
        search_view
            .update(cx, |search_view, window, cx| {
                search_view.select_match(direction, window, cx);
            })
            .unwrap();
    }

    init_test(cx);

    // Override active search match color since the fallback theme uses the same color
    // for normal search match and active one, which can make this test less robust.
    cx.update(|cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.theme.experimental_theme_overrides = Some(ThemeStyleContent {
                    colors: ThemeColorsContent {
                        search_active_match_background: Some("#ff0000ff".into()),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "TWO", cx);
    cx.run_until_parked();

    search_view
        .update(cx, |search_view, _window, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nconst THREE: usize = one::ONE + two::TWO;\n\n\nconst TWO: usize = one::ONE + one::ONE;"
            );
        })
        .unwrap();

    assert_active_match_index(&search_view, cx, 0);
    assert_selection_range(&search_view, cx, dp(2, 32)..dp(2, 35));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "active"),
            (dp(2, 37)..dp(2, 40), "selection"),
            (dp(2, 37)..dp(2, 40), "match"),
            (dp(5, 6)..dp(5, 9), "selection"),
            (dp(5, 6)..dp(5, 9), "match"),
        ],
    );
    select_match(&search_view, cx, Direction::Next);
    cx.run_until_parked();

    assert_active_match_index(&search_view, cx, 1);
    assert_selection_range(&search_view, cx, dp(2, 37)..dp(2, 40));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "selection"),
            (dp(2, 32)..dp(2, 35), "match"),
            (dp(2, 37)..dp(2, 40), "active"),
            (dp(5, 6)..dp(5, 9), "selection"),
            (dp(5, 6)..dp(5, 9), "match"),
        ],
    );
    select_match(&search_view, cx, Direction::Next);
    cx.run_until_parked();

    assert_active_match_index(&search_view, cx, 2);
    assert_selection_range(&search_view, cx, dp(5, 6)..dp(5, 9));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "selection"),
            (dp(2, 32)..dp(2, 35), "match"),
            (dp(2, 37)..dp(2, 40), "selection"),
            (dp(2, 37)..dp(2, 40), "match"),
            (dp(5, 6)..dp(5, 9), "active"),
        ],
    );
    select_match(&search_view, cx, Direction::Next);
    cx.run_until_parked();

    assert_active_match_index(&search_view, cx, 0);
    assert_selection_range(&search_view, cx, dp(2, 32)..dp(2, 35));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "active"),
            (dp(2, 37)..dp(2, 40), "selection"),
            (dp(2, 37)..dp(2, 40), "match"),
            (dp(5, 6)..dp(5, 9), "selection"),
            (dp(5, 6)..dp(5, 9), "match"),
        ],
    );
    select_match(&search_view, cx, Direction::Prev);
    cx.run_until_parked();

    assert_active_match_index(&search_view, cx, 2);
    assert_selection_range(&search_view, cx, dp(5, 6)..dp(5, 9));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "selection"),
            (dp(2, 32)..dp(2, 35), "match"),
            (dp(2, 37)..dp(2, 40), "selection"),
            (dp(2, 37)..dp(2, 40), "match"),
            (dp(5, 6)..dp(5, 9), "active"),
        ],
    );
    select_match(&search_view, cx, Direction::Prev);
    cx.run_until_parked();

    assert_active_match_index(&search_view, cx, 1);
    assert_selection_range(&search_view, cx, dp(2, 37)..dp(2, 40));
    assert_highlights(
        &search_view,
        cx,
        vec![
            (dp(2, 32)..dp(2, 35), "selection"),
            (dp(2, 32)..dp(2, 35), "match"),
            (dp(2, 37)..dp(2, 40), "active"),
            (dp(5, 6)..dp(5, 9), "selection"),
            (dp(5, 6)..dp(5, 9), "match"),
        ],
    );
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.fold_all(&FoldAll, window, cx);
            })
        })
        .expect("Should fold fine");
    cx.run_until_parked();

    let results_collapsed = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("got results_collapsed");

    assert!(results_collapsed);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.unfold_all(&UnfoldAll, window, cx);
            })
        })
        .expect("Should unfold fine");
    cx.run_until_parked();

    let results_collapsed = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("got results_collapsed");

    assert!(!results_collapsed);
}

#[gpui::test]
async fn test_search_results_do_not_read_closed_untitled_buffer(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let untitled_buffer = project.update(cx, |project, cx| {
        project.create_local_buffer("const TWO: usize = one::ONE;\n", None, true, cx)
    });
    let editor = window
        .update(cx, |_, window, cx| {
            let multibuffer = MultiBuffer::build_from_buffer(untitled_buffer.clone(), cx);
            let editor = cx.new(|cx| {
                Editor::new(
                    editor::EditorMode::full(),
                    multibuffer,
                    Some(project.clone()),
                    window,
                    cx,
                )
            });
            workspace.update(cx, |workspace, cx| {
                workspace.add_item_to_center(Box::new(editor.clone()), window, cx);
            });
            editor
        })
        .unwrap();

    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "const", cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));

            assert_eq!(
                "\n\nconst TWO: usize = one::ONE;\n\n\n\nconst ONE: usize = 1;",
                results_text
            );
        })
        .unwrap();

    let pane = cx.read(|cx| workspace.read(cx).active_pane().clone());
    let close_task = window
        .update(cx, |_, window, cx| {
            pane.update(cx, |pane, cx| {
                pane.close_item_by_id(editor.entity_id(), SaveIntent::Skip, window, cx)
            })
        })
        .unwrap();
    close_task.await.unwrap();
    cx.run_until_parked();

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert_eq!("\n\nconst ONE: usize = 1;", results_text);
        })
        .unwrap();

    // Re-run the search and verify the closed untitled buffer stays gone
    perform_search(search_view, "const", cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert_eq!("\n\nconst ONE: usize = 1;", results_text);
        })
        .unwrap();
}

#[gpui::test]
async fn test_search_results_keep_peer_shared_untitled_buffers(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let untitled_buffer = project.update(cx, |project, cx| {
        project.create_local_buffer("const TWO: usize = one::ONE;\n", None, true, cx)
    });
    project.update(cx, |project, cx| {
        project.buffer_store().update(cx, |buffer_store, cx| {
            buffer_store
                .create_buffer_for_peer(&untitled_buffer, proto::PeerId { owner_id: 0, id: 1 }, cx)
                .detach_and_log_err(cx);
        });
    });

    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "const", cx);
    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert_eq!(
                "\n\nconst TWO: usize = one::ONE;\n\n\n\nconst ONE: usize = 1;",
                results_text
            );
        })
        .unwrap();

    search.update(cx, |search, cx| search.remove_closed_untitled_buffers(cx));
    cx.run_until_parked();

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert_eq!(
                "\n\nconst TWO: usize = one::ONE;\n\n\n\nconst ONE: usize = 1;",
                results_text
            );
        })
        .unwrap();

    perform_search(search_view, "const", cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert_eq!(
                "\n\nconst TWO: usize = one::ONE;\n\n\n\nconst ONE: usize = 1;",
                results_text
            );
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_collapse_state_syncs_after_manual_buffer_fold(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    // Search for "ONE" which appears in all 3 files
    perform_search(search_view, "ONE", cx);

    // Verify initial state: no folds
    let has_any_folded = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("should read state");
    assert!(!has_any_folded, "No buffers should be folded initially");

    // Fold all via fold_all
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.fold_all(&FoldAll, window, cx);
            })
        })
        .expect("Should fold fine");
    cx.run_until_parked();

    let has_any_folded = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("should read state");
    assert!(
        has_any_folded,
        "All buffers should be folded after fold_all"
    );

    // Manually unfold one buffer (simulating a chevron click)
    let first_buffer_id = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .buffer()
                .read(cx)
                .snapshot(cx)
                .excerpts()
                .next()
                .unwrap()
                .context
                .start
                .buffer_id
        })
        .expect("should read buffer ids");

    search_view
        .update(cx, |search_view, _window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.unfold_buffer(first_buffer_id, cx);
            })
        })
        .expect("Should unfold one buffer");

    let has_any_folded = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("should read state");
    assert!(
        has_any_folded,
        "Should still report folds when only one buffer is unfolded"
    );

    // Unfold all via unfold_all
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.unfold_all(&UnfoldAll, window, cx);
            })
        })
        .expect("Should unfold fine");
    cx.run_until_parked();

    let has_any_folded = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("should read state");
    assert!(!has_any_folded, "No folds should remain after unfold_all");

    // Manually fold one buffer back (simulating a chevron click)
    search_view
        .update(cx, |search_view, _window, cx| {
            search_view.results_editor.update(cx, |editor, cx| {
                editor.fold_buffer(first_buffer_id, cx);
            })
        })
        .expect("Should fold one buffer");

    let has_any_folded = search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .has_any_buffer_folded(cx)
        })
        .expect("should read state");
    assert!(
        has_any_folded,
        "Should report folds after manually folding one buffer"
    );
}

#[perf]
#[gpui::test]
async fn test_deploy_project_search_focus(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/dir",
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/dir".as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    let active_item = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    });
    assert!(
        active_item.is_none(),
        "Expected no search panel to be active"
    );

    workspace.update_in(cx, move |workspace, window, cx| {
        assert_eq!(workspace.panes().len(), 1);
        workspace.panes()[0].update(cx, |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });

        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });

    let Some(search_view) = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    }) else {
        panic!("Search view expected to appear after new search event trigger")
    };

    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Empty search view should be focused after the toggle focus event: no results panel to focus on",
                );
            });
    }).unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let query_editor = &search_view.query_editor;
                assert!(
                    query_editor.focus_handle(cx).is_focused(window),
                    "Search view should be focused after the new search view is activated",
                );
                let query_text = query_editor.read(cx).text(cx);
                assert!(
                    query_text.is_empty(),
                    "New search query should be empty but got '{query_text}'",
                );
                let results_text = search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx));
                assert!(
                    results_text.is_empty(),
                    "Empty search view should have no results but got '{results_text}'"
                );
            });
        })
        .unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("sOMETHINGtHATsURELYdOESnOTeXIST", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let results_text = search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx));
                assert!(
                    results_text.is_empty(),
                    "Search view for mismatching query should have no results but got '{results_text}'"
                );
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Search view should be focused after mismatching query had been used in search",
                );
            });
        }).unwrap();

    cx.spawn(|mut cx| async move {
        window.update(&mut cx, |_, window, cx| {
            window.dispatch_action(ToggleFocus.boxed_clone(), cx)
        })
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
            assert!(
                search_view.query_editor.focus_handle(cx).is_focused(window),
                "Search view with mismatching query should be focused after the toggle focus event: still no results panel to focus on",
            );
        });
    }).unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nconst THREE: usize = one::ONE + two::TWO;\n\n\nconst TWO: usize = one::ONE + one::ONE;",
                "Search view results should match the query"
            );
            assert!(
                search_view.results_editor.focus_handle(cx).is_focused(window),
                "Search view with mismatching query should be focused after search results are available",
            );
        });
    }).unwrap();
    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
            assert!(
                search_view.results_editor.focus_handle(cx).is_focused(window),
                "Search view with matching query should still have its results editor focused after the toggle focus event",
            );
        });
    }).unwrap();

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
            assert_eq!(search_view.query_editor.read(cx).text(cx), "two", "Query should be updated to first search result after search view 2nd open in a row");
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nconst THREE: usize = one::ONE + two::TWO;\n\n\nconst TWO: usize = one::ONE + one::ONE;",
                "Results should be unchanged after search view 2nd open in a row"
            );
            assert!(
                search_view.query_editor.focus_handle(cx).is_focused(window),
                "Focus should be moved into query editor again after search view 2nd open in a row"
            );
        });
    }).unwrap();

    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
            assert!(
                search_view.results_editor.focus_handle(cx).is_focused(window),
                "Search view with matching query should switch focus to the results editor after the toggle focus event",
            );
        });
    }).unwrap();
}

#[perf]
#[gpui::test]
async fn test_filters_consider_toggle_state(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/dir",
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/dir".as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    workspace.update_in(cx, move |workspace, window, cx| {
        workspace.panes()[0].update(cx, |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });

        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });

    let Some(search_view) = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    }) else {
        panic!("Search view expected to appear after new search event trigger")
    };

    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("const FOUR", window, cx)
                });
                search_view.toggle_filters(cx);
                search_view
                    .excluded_files_editor
                    .update(cx, |exclude_editor, cx| {
                        exclude_editor.set_text("four.rs", window, cx)
                    });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                let results_text = search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx));
                assert!(
                    results_text.is_empty(),
                    "Search view for query with the only match in an excluded file should have no results but got '{results_text}'"
                );
            });
        }).unwrap();

    cx.spawn(|mut cx| async move {
        window.update(&mut cx, |_, window, cx| {
            window.dispatch_action(ToggleFocus.boxed_clone(), cx)
        })
    })
    .detach();
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.toggle_filters(cx);
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nconst FOUR: usize = one::ONE + three::THREE;",
                "Search view results should contain the queried result in the previously excluded file with filters toggled off"
            );
        });
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_new_project_search_focus(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    let active_item = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    });
    assert!(
        active_item.is_none(),
        "Expected no search panel to be active"
    );

    workspace.update_in(cx, move |workspace, window, cx| {
        assert_eq!(workspace.panes().len(), 1);
        workspace.panes()[0].update(cx, |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });

        ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
    });

    let Some(search_view) = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    }) else {
        panic!("Search view expected to appear after new search event trigger")
    };

    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();

    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Empty search view should be focused after the toggle focus event: no results panel to focus on",
                );
            });
    }).unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let query_editor = &search_view.query_editor;
                assert!(
                    query_editor.focus_handle(cx).is_focused(window),
                    "Search view should be focused after the new search view is activated",
                );
                let query_text = query_editor.read(cx).text(cx);
                assert!(
                    query_text.is_empty(),
                    "New search query should be empty but got '{query_text}'",
                );
                let results_text = search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx));
                assert!(
                    results_text.is_empty(),
                    "Empty search view should have no results but got '{results_text}'"
                );
            });
        })
        .unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("sOMETHINGtHATsURELYdOESnOTeXIST", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();

    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let results_text = search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx));
                assert!(
            results_text.is_empty(),
            "Search view for mismatching query should have no results but got '{results_text}'"
        );
                assert!(
            search_view.query_editor.focus_handle(cx).is_focused(window),
            "Search view should be focused after mismatching query had been used in search",
        );
            });
        })
        .unwrap();
    cx.spawn(|mut cx| async move {
        window.update(&mut cx, |_, window, cx| {
            window.dispatch_action(ToggleFocus.boxed_clone(), cx)
        })
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Search view with mismatching query should be focused after the toggle focus event: still no results panel to focus on",
                );
            });
    }).unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            })
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx|
    search_view.update(cx, |search_view, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nconst THREE: usize = one::ONE + two::TWO;\n\n\nconst TWO: usize = one::ONE + one::ONE;",
                "Search view results should match the query"
            );
            assert!(
                search_view.results_editor.focus_handle(cx).is_focused(window),
                "Search view with mismatching query should be focused after search results are available",
            );
        })).unwrap();
    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.results_editor.focus_handle(cx).is_focused(window),
                    "Search view with matching query should still have its results editor focused after the toggle focus event",
                );
            });
    }).unwrap();

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
    });
    cx.background_executor.run_until_parked();
    let Some(search_view_2) = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    }) else {
        panic!("Search view expected to appear after new search event trigger")
    };
    assert!(
        search_view_2 != search_view,
        "New search view should be open after `workspace::NewSearch` event"
    );

    window.update(cx, |_, window, cx| {
        search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO", "First search view should not have an updated query");
                assert_eq!(
                    search_view
                        .results_editor
                        .update(cx, |editor, cx| editor.display_text(cx)),
                    "\n\nconst THREE: usize = one::ONE + two::TWO;\n\n\nconst TWO: usize = one::ONE + one::ONE;",
                    "Results of the first search view should not update too"
                );
                assert!(
                    !search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Focus should be moved away from the first search view"
                );
            });
    }).unwrap();

    window.update(cx, |_, window, cx| {
        search_view_2.update(cx, |search_view_2, cx| {
                assert_eq!(
                    search_view_2.query_editor.read(cx).text(cx),
                    "two",
                    "New search view should get the query from the text cursor was at during the event spawn (first search view's first result)"
                );
                assert_eq!(
                    search_view_2
                        .results_editor
                        .update(cx, |editor, cx| editor.display_text(cx)),
                    "",
                    "No search results should be in the 2nd view yet, as we did not spawn a search for it"
                );
                assert!(
                    search_view_2.query_editor.focus_handle(cx).is_focused(window),
                    "Focus should be moved into query editor of the new window"
                );
            });
    }).unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view_2.update(cx, |search_view_2, cx| {
                search_view_2.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("FOUR", window, cx)
                });
                search_view_2.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();

    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view_2.update(cx, |search_view_2, cx| {
                assert_eq!(
                    search_view_2
                        .results_editor
                        .update(cx, |editor, cx| editor.display_text(cx)),
                    "\n\nconst FOUR: usize = one::ONE + three::THREE;",
                    "New search view with the updated query should have new search results"
                );
                assert!(
                    search_view_2.results_editor.focus_handle(cx).is_focused(window),
                    "Search view with mismatching query should be focused after search results are available",
                );
            });
    }).unwrap();

    cx.spawn(|mut cx| async move {
        window
            .update(&mut cx, |_, window, cx| {
                window.dispatch_action(ToggleFocus.boxed_clone(), cx)
            })
            .unwrap();
    })
    .detach();
    cx.background_executor.run_until_parked();
    window.update(cx, |_, window, cx| {
        search_view_2.update(cx, |search_view_2, cx| {
                assert!(
                    search_view_2.results_editor.focus_handle(cx).is_focused(window),
                    "Search view with matching query should switch focus to the results editor after the toggle focus event",
                );
            });}).unwrap();
}

#[perf]
#[gpui::test]
async fn test_new_project_search_in_directory(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "a": {
                "one.rs": "const ONE: usize = 1;",
                "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            },
            "b": {
                "three.rs": "const THREE: usize = one::ONE + two::TWO;",
                "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
            },
        }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/dir".as_ref()], cx).await;
    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    let active_item = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    });
    assert!(
        active_item.is_none(),
        "Expected no search panel to be active"
    );

    workspace.update_in(cx, move |workspace, window, cx| {
        assert_eq!(workspace.panes().len(), 1);
        workspace.panes()[0].update(cx, move |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });
    });

    let a_dir_entry = cx.update(|_, cx| {
        workspace
            .read(cx)
            .project()
            .read(cx)
            .entry_for_path(&(worktree_id, rel_path("a")).into(), cx)
            .expect("no entry for /a/ directory")
            .clone()
    });
    assert!(a_dir_entry.is_dir());
    let directory = cx.update(|_, cx| {
        a_dir_entry
            .path
            .display(workspace.read(cx).path_style(cx))
            .into_owned()
    });
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(
                Box::new(wu_actions::search::NewSearchInDirectory { directory }),
                cx,
            );
        })
        .unwrap();

    let Some(search_view) = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    }) else {
        panic!("Search view expected to appear after new search in directory event trigger")
    };
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "On new search in directory, focus should be moved into query editor"
                );
                search_view.excluded_files_editor.update(cx, |editor, cx| {
                    assert!(
                        editor.display_text(cx).is_empty(),
                        "New search in directory should not have any excluded files"
                    );
                });
                search_view.included_files_editor.update(cx, |editor, cx| {
                    assert_eq!(
                        editor.display_text(cx),
                        a_dir_entry.path.display(PathStyle::local()),
                        "New search in directory should have included dir entry path"
                    );
                });
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("const", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(
                    search_view
                        .results_editor
                        .update(cx, |editor, cx| editor.display_text(cx)),
                    "\n\nconst ONE: usize = 1;\n\n\nconst TWO: usize = one::ONE + one::ONE;",
                    "New search in directory should have a filter that matches a certain directory"
                );
            })
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_search_query_history(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    workspace.update_in(cx, {
        let search_bar = search_bar.clone();
        |workspace, window, cx| {
            assert_eq!(workspace.panes().len(), 1);
            workspace.panes()[0].update(cx, |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });

            ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
        }
    });

    let search_view = cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
            .expect("Search view expected to appear after new search event trigger")
    });

    // Add 3 search items into the history + another unsubmitted one.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.search_options = SearchOptions::CASE_SENSITIVE;
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();

    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("THREE", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            })
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("JUST_TEXT_INPUT", window, cx)
                });
            })
        })
        .unwrap();
    cx.background_executor.run_until_parked();

    // Ensure that the latest input with search settings is active.
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(
                    search_view.query_editor.read(cx).text(cx),
                    "JUST_TEXT_INPUT"
                );
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Next history query after the latest should preserve the current query.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            })
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(
                    search_view.query_editor.read(cx).text(cx),
                    "JUST_TEXT_INPUT"
                );
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            })
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(
                    search_view.query_editor.read(cx).text(cx),
                    "JUST_TEXT_INPUT"
                );
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Previous query should navigate backwards through history.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Further previous items should go over the history in reverse order.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "ONE");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Previous items should never go behind the first history item.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "ONE");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "ONE");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Next items should go over the history in the original order.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO_NEW", window, cx)
                });
                search_view.search(SearchMode::Manual, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO_NEW");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // New search input should add another entry to history and move the selection to the end of the history.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "THREE");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "THREE");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO_NEW");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO_NEW");
                assert_eq!(search_view.search_options, SearchOptions::CASE_SENSITIVE);
            });
        })
        .unwrap();

    // Typing text without running a search, then navigating history, should allow
    // restoring the draft when pressing next past the end.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("unsaved draft", window, cx)
                });
            })
        })
        .unwrap();
    cx.background_executor.run_until_parked();

    // Navigate up into history — the draft should be stashed.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "THREE");
            });
        })
        .unwrap();

    // Navigate forward through history.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "TWO_NEW");
            });
        })
        .unwrap();

    // Navigate past the end — the draft should be restored.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    window
        .update(cx, |_, _, cx| {
            search_view.update(cx, |search_view, cx| {
                assert_eq!(search_view.query_editor.read(cx).text(cx), "unsaved draft");
            });
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_search_query_history_with_multiple_views(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let worktree_id = project.update(cx, |this, cx| {
        this.worktrees(cx).next().unwrap().read(cx).id()
    });

    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    let panes: Vec<_> = workspace.update_in(cx, |this, _, _| this.panes().to_owned());

    let search_bar_1 = window.build_entity(cx, |_, _| ProjectSearchBar::new());
    let search_bar_2 = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    assert_eq!(panes.len(), 1);
    let first_pane = panes.first().cloned().unwrap();
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 0);
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path(
                (worktree_id, rel_path("one.rs")),
                Some(first_pane.downgrade()),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 1);

    // Add a project search item to the first pane
    workspace.update_in(cx, {
        let search_bar = search_bar_1.clone();
        |workspace, window, cx| {
            first_pane.update(cx, |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });

            ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
        }
    });
    let search_view_1 = cx.read(|cx| {
        workspace
            .read(cx)
            .active_item(cx)
            .and_then(|item| item.downcast::<ProjectSearchView>())
            .expect("Search view expected to appear after new search event trigger")
    });

    let second_pane = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.split_and_clone(
                first_pane.clone(),
                workspace::SplitDirection::Right,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    assert_eq!(cx.update(|_, cx| second_pane.read(cx).items_len()), 1);

    assert_eq!(cx.update(|_, cx| second_pane.read(cx).items_len()), 1);
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 2);

    // Add a project search item to the second pane
    workspace.update_in(cx, {
        let search_bar = search_bar_2.clone();
        let pane = second_pane.clone();
        move |workspace, window, cx| {
            assert_eq!(workspace.panes().len(), 2);
            pane.update(cx, |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });

            ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
        }
    });

    let search_view_2 = cx.read(|cx| {
        workspace
            .read(cx)
            .active_item(cx)
            .and_then(|item| item.downcast::<ProjectSearchView>())
            .expect("Search view expected to appear after new search event trigger")
    });

    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 2);
    assert_eq!(cx.update(|_, cx| second_pane.read(cx).items_len()), 2);

    let update_search_view =
        |search_view: &Entity<ProjectSearchView>, query: &str, cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    search_view.update(cx, |search_view, cx| {
                        search_view.query_editor.update(cx, |query_editor, cx| {
                            query_editor.set_text(query, window, cx)
                        });
                        search_view.search(SearchMode::Manual, cx);
                    });
                })
                .unwrap();
        };

    let active_query =
        |search_view: &Entity<ProjectSearchView>, cx: &mut TestAppContext| -> String {
            window
                .update(cx, |_, _, cx| {
                    search_view.update(cx, |search_view, cx| {
                        search_view.query_editor.read(cx).text(cx)
                    })
                })
                .unwrap()
        };

    let select_prev_history_item = |search_bar: &Entity<ProjectSearchBar>,
                                    cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                search_bar.update(cx, |search_bar, cx| {
                    search_bar.focus_search(window, cx);
                    search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
                })
            })
            .unwrap();
    };

    let select_next_history_item = |search_bar: &Entity<ProjectSearchBar>,
                                    cx: &mut TestAppContext| {
        window
            .update(cx, |_, window, cx| {
                search_bar.update(cx, |search_bar, cx| {
                    search_bar.focus_search(window, cx);
                    search_bar.next_history_query(&NextHistoryQuery, window, cx);
                })
            })
            .unwrap();
    };

    update_search_view(&search_view_1, "ONE", cx);
    cx.background_executor.run_until_parked();

    update_search_view(&search_view_2, "TWO", cx);
    cx.background_executor.run_until_parked();

    assert_eq!(active_query(&search_view_1, cx), "ONE");
    assert_eq!(active_query(&search_view_2, cx), "TWO");

    // Selecting previous history item should select the query from search view 1.
    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "ONE");

    // Selecting the previous history item should not change the query as it is already the first item.
    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "ONE");

    // Changing the query in search view 2 should not affect the history of search view 1.
    assert_eq!(active_query(&search_view_1, cx), "ONE");

    // Deploying a new search in search view 2
    update_search_view(&search_view_2, "THREE", cx);
    cx.background_executor.run_until_parked();

    select_next_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "THREE");

    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "TWO");

    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "ONE");

    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "ONE");

    select_prev_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "ONE");

    // Search view 1 should now see the query from search view 2.
    assert_eq!(active_query(&search_view_1, cx), "ONE");

    select_next_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "TWO");

    // Here is the new query from search view 2
    select_next_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "THREE");

    select_next_history_item(&search_bar_2, cx);
    assert_eq!(active_query(&search_view_2, cx), "THREE");

    select_next_history_item(&search_bar_1, cx);
    assert_eq!(active_query(&search_view_1, cx), "TWO");

    select_next_history_item(&search_bar_1, cx);
    assert_eq!(active_query(&search_view_1, cx), "THREE");

    select_next_history_item(&search_bar_1, cx);
    assert_eq!(active_query(&search_view_1, cx), "THREE");
}

#[perf]
#[gpui::test]
async fn test_deploy_search_with_multiple_panes(cx: &mut TestAppContext) {
    init_test(cx);

    // Setup 2 panes, both with a file open and one with a project search.
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let worktree_id = project.update(cx, |this, cx| {
        this.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let panes: Vec<_> = workspace.update_in(cx, |this, _, _| this.panes().to_owned());
    assert_eq!(panes.len(), 1);
    let first_pane = panes.first().cloned().unwrap();
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 0);
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_path(
                (worktree_id, rel_path("one.rs")),
                Some(first_pane.downgrade()),
                true,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 1);
    let second_pane = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.split_and_clone(
                first_pane.clone(),
                workspace::SplitDirection::Right,
                window,
                cx,
            )
        })
        .await
        .unwrap();
    assert_eq!(cx.update(|_, cx| second_pane.read(cx).items_len()), 1);
    assert!(
        window
            .update(cx, |_, window, cx| second_pane
                .focus_handle(cx)
                .contains_focused(window, cx))
            .unwrap()
    );
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());
    workspace.update_in(cx, {
        let search_bar = search_bar.clone();
        let pane = first_pane.clone();
        move |workspace, window, cx| {
            assert_eq!(workspace.panes().len(), 2);
            pane.update(cx, move |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });
        }
    });

    // Add a project search item to the second pane
    workspace.update_in(cx, {
        |workspace, window, cx| {
            assert_eq!(workspace.panes().len(), 2);
            second_pane.update(cx, |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });

            ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
        }
    });

    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| second_pane.read(cx).items_len()), 2);
    assert_eq!(cx.update(|_, cx| first_pane.read(cx).items_len()), 1);

    // Focus the first pane
    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(workspace.active_pane(), &second_pane);
        second_pane.update(cx, |this, cx| {
            assert_eq!(this.active_item_index(), 1);
            this.activate_previous_item(&Default::default(), window, cx);
            assert_eq!(this.active_item_index(), 0);
        });
        workspace.activate_pane_in_direction(workspace::SplitDirection::Left, window, cx);
    });
    workspace.update_in(cx, |workspace, _, cx| {
        assert_eq!(workspace.active_pane(), &first_pane);
        assert_eq!(first_pane.read(cx).items_len(), 1);
        assert_eq!(second_pane.read(cx).items_len(), 2);
    });

    // Deploy a new search
    cx.dispatch_action(DeploySearch::default());

    // Both panes should now have a project search in them
    workspace.update_in(cx, |workspace, window, cx| {
        assert_eq!(workspace.active_pane(), &first_pane);
        first_pane.read_with(cx, |this, _| {
            assert_eq!(this.active_item_index(), 1);
            assert_eq!(this.items_len(), 2);
        });
        second_pane.update(cx, |this, cx| {
            assert!(!cx.focus_handle().contains_focused(window, cx));
            assert_eq!(this.items_len(), 2);
        });
    });

    // Focus the second pane's non-search item
    window
        .update(cx, |_workspace, window, cx| {
            second_pane.update(cx, |pane, cx| {
                pane.activate_next_item(&Default::default(), window, cx)
            });
        })
        .unwrap();

    // Deploy a new search
    cx.dispatch_action(DeploySearch::default());

    // The project search view should now be focused in the second pane
    // And the number of items should be unchanged.
    window
        .update(cx, |_workspace, _, cx| {
            second_pane.update(cx, |pane, _cx| {
                assert!(
                    pane.active_item()
                        .unwrap()
                        .downcast::<ProjectSearchView>()
                        .is_some()
                );

                assert_eq!(pane.items_len(), 2);
            });
        })
        .unwrap();
}

#[perf]
#[gpui::test]
async fn test_scroll_search_results_to_top(cx: &mut TestAppContext) {
    init_test(cx);

    // We need many lines in the search results to be able to scroll the window
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "1.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "2.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "3.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "4.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "5.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "6.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "7.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "8.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "9.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "a.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "b.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "c.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "d.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "e.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "f.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "g.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "h.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "i.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "j.rs": "\n\n\n\n\n B \n\n\n\n\n",
            "k.rs": "\n\n\n\n\n B \n\n\n\n\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    // First search
    perform_search(search_view, "A", cx);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                // Results are correct and scrolled to the top
                assert_eq!(
                    results_editor.display_text(cx).match_indices(" A ").count(),
                    10
                );
                assert_eq!(results_editor.scroll_position(cx), Point::default());

                // Scroll results all the way down
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
            });
        })
        .expect("unable to update search view");

    // Second search
    perform_search(search_view, "B", cx);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                // Results are correct...
                assert_eq!(
                    results_editor.display_text(cx).match_indices(" B ").count(),
                    10
                );
                // ...and scrolled back to the top
                assert_eq!(results_editor.scroll_position(cx), Point::default());
            });
        })
        .expect("unable to update search view");
}

#[gpui::test]
async fn test_seeded_project_search_query_is_escaped_in_regex_mode(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.editor.seed_search_query_from_cursor = Some(SeedQuerySetting::Selection);
                settings.editor.search = Some(SearchSettingsContent {
                    regex: Some(true),
                    ..Default::default()
                });
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "z.d\nzed\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let worktree_id = project.update(cx, |project, cx| {
        project
            .worktrees(cx)
            .next()
            .expect("project should have a worktree")
            .read(cx)
            .id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .expect("window should contain a workspace");
    let mut cx = VisualTestContext::from_window(window.into(), cx);

    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path("one.rs")), None, true, window, cx)
        })
        .await
        .expect("should open test file")
        .downcast::<Editor>()
        .expect("opened item should be an editor");
    cx.run_until_parked();

    editor.update_in(&mut cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([BufferPoint::new(0, 0)..BufferPoint::new(0, 3)])
        });
    });

    workspace.update_in(&mut cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &DeploySearch::default(), window, cx)
    });
    cx.run_until_parked();

    let project_search_view = workspace
        .read_with(&cx, |workspace, cx| {
            workspace
                .active_pane()
                .read(cx)
                .active_item()
                .and_then(|item| item.downcast::<ProjectSearchView>())
        })
        .expect("should open a project search view");
    project_search_view.update(&mut cx, |search_view, cx| {
        assert_eq!(search_view.search_query_text(cx), r"z\.d");
        search_view.search(SearchMode::Manual, cx);
    });
    cx.run_until_parked();

    project_search_view.update(&mut cx, |search_view, cx| {
        assert_eq!(search_view.entity.read(cx).match_ranges.len(), 1);
    });

    workspace.update_in(&mut cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &DeploySearch {
                query: Some("z.d".into()),
                regex: Some(true),
                ..Default::default()
            },
            window,
            cx,
        )
    });
    project_search_view.update(&mut cx, |search_view, cx| {
        assert_eq!(search_view.search_query_text(cx), "z.d");
        search_view.search(SearchMode::Manual, cx);
    });
    cx.run_until_parked();

    project_search_view.update(&mut cx, |search_view, cx| {
        assert_eq!(search_view.entity.read(cx).match_ranges.len(), 2);
    });
}

#[perf]
#[gpui::test]
async fn test_buffer_search_query_reused(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let worktree_id = project.update(cx, |this, cx| {
        this.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);

    let editor = workspace
        .update_in(&mut cx, |workspace, window, cx| {
            workspace.open_path((worktree_id, rel_path("one.rs")), None, true, window, cx)
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();

    // Wait for the unstaged changes to be loaded
    cx.run_until_parked();

    let buffer_search_bar = cx.new_window_entity(|window, cx| {
        let mut search_bar =
            BufferSearchBar::new(Some(project.read(cx).languages().clone()), window, cx);
        search_bar.set_active_pane_item(Some(&editor), window, cx);
        search_bar.show(window, cx);
        search_bar
    });

    let panes: Vec<_> = workspace.update_in(&mut cx, |this, _, _| this.panes().to_owned());
    assert_eq!(panes.len(), 1);
    let pane = panes.first().cloned().unwrap();
    pane.update_in(&mut cx, |pane, window, cx| {
        pane.toolbar().update(cx, |toolbar, cx| {
            toolbar.add_item(buffer_search_bar.clone(), window, cx);
        })
    });

    let buffer_search_query = "search bar query";
    buffer_search_bar
        .update_in(&mut cx, |buffer_search_bar, window, cx| {
            buffer_search_bar.focus_handle(cx).focus(window, cx);
            buffer_search_bar.search(buffer_search_query, None, true, window, cx)
        })
        .await
        .unwrap();

    workspace.update_in(&mut cx, |workspace, window, cx| {
        ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx)
    });
    cx.run_until_parked();
    let project_search_view = pane
        .read_with(&cx, |pane, _| {
            pane.active_item()
                .and_then(|item| item.downcast::<ProjectSearchView>())
        })
        .expect("should open a project search view after spawning a new search");
    project_search_view.update(&mut cx, |search_view, cx| {
        assert_eq!(
            search_view.search_query_text(cx),
            buffer_search_query,
            "Project search should take the query from the buffer search bar since it got focused and had a query inside"
        );
    });
}

#[gpui::test]
async fn test_search_dismisses_modal(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    struct EmptyModalView {
        focus_handle: gpui::FocusHandle,
    }
    impl EventEmitter<gpui::DismissEvent> for EmptyModalView {}
    impl Render for EmptyModalView {
        fn render(&mut self, _: &mut Window, _: &mut Context<'_, Self>) -> impl IntoElement {
            div()
        }
    }
    impl Focusable for EmptyModalView {
        fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
            self.focus_handle.clone()
        }
    }
    impl workspace::ModalView for EmptyModalView {}

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.toggle_modal(window, cx, |_, cx| EmptyModalView {
            focus_handle: cx.focus_handle(),
        });
        assert!(workspace.has_active_modal(window, cx));
    });

    cx.dispatch_action(Deploy::find());

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.has_active_modal(window, cx));
        workspace.toggle_modal(window, cx, |_, cx| EmptyModalView {
            focus_handle: cx.focus_handle(),
        });
        assert!(workspace.has_active_modal(window, cx));
    });

    cx.dispatch_action(DeploySearch::default());

    workspace.update_in(cx, |workspace, window, cx| {
        assert!(!workspace.has_active_modal(window, cx));
    });
}

#[perf]
#[gpui::test]
async fn test_search_with_inlays(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.all_languages.defaults.inlay_hints =
                    Some(InlayHintSettingsContent {
                        enabled: Some(true),
                        ..InlayHintSettingsContent::default()
                    })
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        // `\n` , a trailing line on the end, is important for the test case
        json!({
            "main.rs": "fn main() { let a = 2; }\n",
        }),
    )
    .await;

    let requests_count = Arc::new(AtomicUsize::new(0));
    let closure_requests_count = requests_count.clone();
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let language_registry = project.read_with(cx, |project, _| project.languages().clone());
    let language = rust_lang();
    language_registry.add(language);
    let mut fake_servers = language_registry.register_fake_lsp(
        "Rust",
        FakeLspAdapter {
            capabilities: lsp::ServerCapabilities {
                inlay_hint_provider: Some(lsp::OneOf::Left(true)),
                ..lsp::ServerCapabilities::default()
            },
            initializer: Some(Box::new(move |fake_server| {
                let requests_count = closure_requests_count.clone();
                fake_server.set_request_handler::<lsp::request::InlayHintRequest, _, _>({
                    move |_, _| {
                        let requests_count = requests_count.clone();
                        async move {
                            requests_count.fetch_add(1, atomic::Ordering::Release);
                            Ok(Some(vec![lsp::InlayHint {
                                position: lsp::Position::new(0, 17),
                                label: lsp::InlayHintLabel::String(": i32".to_owned()),
                                kind: Some(lsp::InlayHintKind::TYPE),
                                text_edits: None,
                                tooltip: None,
                                padding_left: None,
                                padding_right: None,
                                data: None,
                            }]))
                        }
                    }
                });
            })),
            ..FakeLspAdapter::default()
        },
    );

    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "let ", cx);
    let fake_server = fake_servers.next().await.unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    search_view
        .update(cx, |search_view, _, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nfn main() { let a: i32 = 2; }\n"
            );
        })
        .unwrap();
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        1,
        "New hints should have been queried",
    );

    // Can do the 2nd search without any panics
    perform_search(search_view, "let ", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    search_view
        .update(cx, |search_view, _, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nfn main() { let a: i32 = 2; }\n"
            );
        })
        .unwrap();
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        1,
        "Re-searching the same query reuses the excerpts and their buffer, so the cached hints stay valid",
    );

    let singleton_editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from(path!("/dir/main.rs")),
                workspace::OpenOptions::default(),
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.executor().run_until_parked();
    singleton_editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.display_text(cx),
            "fn main() { let a: i32 = 2; }\n",
            "Newly opened editor should have the correct text with hints",
        );
    });
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        1,
        "Opening the same buffer again should reuse the cached hints",
    );

    window
        .update(cx, |_, window, cx| {
            singleton_editor.update(cx, |editor, cx| {
                editor.handle_input("test", window, cx);
            });
        })
        .unwrap();

    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    singleton_editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.display_text(cx),
            "testfn main() { l: i32et a = 2; }\n",
            "Newly opened editor should have the correct text with hints",
        );
    });
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        2,
        "We have edited the buffer and should send a new request",
    );

    window
        .update(cx, |_, window, cx| {
            singleton_editor.update(cx, |editor, cx| {
                editor.undo(&editor::actions::Undo, window, cx);
            });
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        3,
        "We have edited the buffer again and should send a new request again",
    );
    singleton_editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.display_text(cx),
            "fn main() { let a: i32 = 2; }\n",
            "Newly opened editor should have the correct text with hints",
        );
    });
    fake_server
        .request::<lsp::request::InlayHintRefreshRequest>((), lsp::DEFAULT_LSP_REQUEST_TIMEOUT)
        .await
        .into_response()
        .unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        4,
        "After a server refresh request, we should have sent another request",
    );

    perform_search(search_view, "let ", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.executor().run_until_parked();
    assert_eq!(
        requests_count.load(atomic::Ordering::Acquire),
        4,
        "New project search should reuse the cached hints",
    );
    search_view
        .update(cx, |search_view, _, cx| {
            assert_eq!(
                search_view
                    .results_editor
                    .update(cx, |editor, cx| editor.display_text(cx)),
                "\n\nfn main() { let a: i32 = 2; }\n"
            );
        })
        .unwrap();
}

#[gpui::test]
async fn test_deleted_file_removed_from_search_results(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "file_a.txt": "hello world",
            "file_b.txt": "hello universe",
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "hello", cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            let match_count = search_view.entity.read(cx).match_ranges.len();
            assert_eq!(match_count, 2, "Should have matches from both files");
        })
        .unwrap();

    // Delete file_b.txt
    fs.remove_file(
        path!("/dir/file_b.txt").as_ref(),
        fs::RemoveOptions::default(),
    )
    .await
    .unwrap();
    cx.run_until_parked();

    // Verify deleted file's results are removed proactively
    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert!(
                !results_text.contains("universe"),
                "Deleted file's content should be removed from results, got: {results_text}"
            );
            assert!(
                results_text.contains("world"),
                "Remaining file's content should still be present, got: {results_text}"
            );
        })
        .unwrap();

    // Re-run the search and verify deleted file stays gone
    perform_search(search_view, "hello", cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            let results_text = search_view
                .results_editor
                .update(cx, |editor, cx| editor.display_text(cx));
            assert!(
                !results_text.contains("universe"),
                "Deleted file should not reappear after re-search, got: {results_text}"
            );
            assert!(
                results_text.contains("world"),
                "Remaining file should still be found, got: {results_text}"
            );
            assert_eq!(
                search_view.entity.read(cx).match_ranges.len(),
                1,
                "Should only have match from the remaining file"
            );
        })
        .unwrap();
}

#[gpui::test]
async fn test_deploy_search_applies_and_resets_options(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.panes()[0].update(cx, |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });

        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                regex: Some(true),
                case_sensitive: Some(true),
                whole_word: Some(true),
                include_ignored: Some(true),
                query: Some("Test_Query".into()),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    let search_view = cx
        .read(|cx| {
            workspace
                .read(cx)
                .active_pane()
                .read(cx)
                .active_item()
                .and_then(|item| item.downcast::<ProjectSearchView>())
        })
        .expect("Search view should be active after deploy");

    search_view.update_in(cx, |search_view, _window, cx| {
        assert!(
            search_view.search_options.contains(SearchOptions::REGEX),
            "Regex option should be enabled"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::CASE_SENSITIVE),
            "Case sensitive option should be enabled"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::WHOLE_WORD),
            "Whole word option should be enabled"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::INCLUDE_IGNORED),
            "Include ignored option should be enabled"
        );
        let query_text = search_view.query_editor.read(cx).text(cx);
        assert_eq!(
            query_text, "Test_Query",
            "Query should be set from the action"
        );
    });

    // Redeploy with only regex - unspecified options should be preserved.
    cx.dispatch_action(menu::Cancel);
    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                regex: Some(true),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    search_view.update_in(cx, |search_view, _window, _cx| {
        assert!(
            search_view.search_options.contains(SearchOptions::REGEX),
            "Regex should still be enabled"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::CASE_SENSITIVE),
            "Case sensitive should be preserved from previous deploy"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::WHOLE_WORD),
            "Whole word should be preserved from previous deploy"
        );
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::INCLUDE_IGNORED),
            "Include ignored should be preserved from previous deploy"
        );
    });

    // Redeploy explicitly turning off options.
    cx.dispatch_action(menu::Cancel);
    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                regex: Some(true),
                case_sensitive: Some(false),
                whole_word: Some(false),
                include_ignored: Some(false),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    search_view.update_in(cx, |search_view, _window, _cx| {
        assert_eq!(
            search_view.search_options,
            SearchOptions::REGEX,
            "Explicit Some(false) should turn off options"
        );
    });

    // Redeploy with an empty query - should not overwrite the existing query.
    cx.dispatch_action(menu::Cancel);
    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                query: Some("".into()),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    search_view.update_in(cx, |search_view, _window, cx| {
        let query_text = search_view.query_editor.read(cx).text(cx);
        assert_eq!(
            query_text, "Test_Query",
            "Empty query string should not overwrite the existing query"
        );
    });
}

#[gpui::test]
async fn test_replace_all_with_shared_heading_prefix_does_not_loop(cx: &mut TestAppContext) {
    init_test(cx);

    let search_text = "## この日に作成したノート";
    let replacement_text = "## この日に関連するノート";

    let file_a_before = format!("{search_text}\n- a\n\n{search_text}\n- b\n");
    let file_b_before = format!("# Daily\n\n{search_text}\n- c\n");
    let file_a_after = format!("{replacement_text}\n- a\n\n{replacement_text}\n- b\n");
    let file_b_after = format!("# Daily\n\n{replacement_text}\n- c\n");

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "a.md": file_a_before,
            "b.md": file_b_before,
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let worktree_id = project.update(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, search_text, cx);

    search_view
        .update(cx, |search_view, _window, cx| {
            assert_eq!(search_view.entity.read(cx).match_ranges.len(), 3);
        })
        .unwrap();

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.replacement_editor.update(cx, |editor, cx| {
                editor.set_text(replacement_text, window, cx);
            });
            search_view.replace_all(&ReplaceAll, window, cx);
        })
        .unwrap();

    cx.run_until_parked();

    let buffer_a = project
        .update(cx, |project, cx| {
            project.open_buffer((worktree_id, rel_path("a.md")), cx)
        })
        .await
        .unwrap();
    let buffer_b = project
        .update(cx, |project, cx| {
            project.open_buffer((worktree_id, rel_path("b.md")), cx)
        })
        .await
        .unwrap();

    assert_eq!(
        buffer_a.read_with(cx, |buffer, _| buffer.text()),
        file_a_after
    );
    assert_eq!(
        buffer_b.read_with(cx, |buffer, _| buffer.text()),
        file_b_after
    );
}

#[gpui::test]
async fn test_smartcase_overrides_explicit_case_sensitive(cx: &mut TestAppContext) {
    init_test(cx);

    cx.update(|cx| {
        cx.update_global::<SettingsStore, _>(|store, cx| {
            store.update_default_settings(cx, |settings| {
                settings.editor.use_smartcase_search = Some(true);
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(cx, |_, _| ProjectSearchBar::new());

    workspace.update_in(cx, |workspace, window, cx| {
        workspace.panes()[0].update(cx, |pane, cx| {
            pane.toolbar()
                .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
        });

        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                case_sensitive: Some(true),
                query: Some("lowercase_query".into()),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    let search_view = cx
        .read(|cx| {
            workspace
                .read(cx)
                .active_pane()
                .read(cx)
                .active_item()
                .and_then(|item| item.downcast::<ProjectSearchView>())
        })
        .expect("Search view should be active after deploy");

    // Smartcase should override the explicit case_sensitive flag
    // because the query is all lowercase.
    search_view.update_in(cx, |search_view, _window, cx| {
        assert!(
            !search_view
                .search_options
                .contains(SearchOptions::CASE_SENSITIVE),
            "Smartcase should disable case sensitivity for a lowercase query, \
                 even when case_sensitive was explicitly set in the action"
        );
        let query_text = search_view.query_editor.read(cx).text(cx);
        assert_eq!(query_text, "lowercase_query");
    });

    // Now deploy with an uppercase query - smartcase should enable case sensitivity.
    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &workspace::DeploySearch {
                query: Some("Uppercase_Query".into()),
                ..Default::default()
            },
            window,
            cx,
        )
    });

    search_view.update_in(cx, |search_view, _window, cx| {
        assert!(
            search_view
                .search_options
                .contains(SearchOptions::CASE_SENSITIVE),
            "Smartcase should enable case sensitivity for a query containing uppercase"
        );
        let query_text = search_view.query_editor.read(cx).text(cx);
        assert_eq!(query_text, "Uppercase_Query");
    });
}

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);

        theme_settings::init(theme::LoadThemes::JustBase, cx);

        editor::init(cx);
        crate::init(cx);

        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .editor
                    .search
                    .get_or_insert_default()
                    .search_on_type = Some(false);
            });
        });
    });
}

fn perform_search(
    search_view: WindowHandle<ProjectSearchView>,
    text: impl Into<Arc<str>>,
    cx: &mut TestAppContext,
) {
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text(text, window, cx)
            });
            search_view.search(SearchMode::Manual, cx);
        })
        .unwrap();
    // Ensure editor highlights appear after the search is done
    cx.executor()
        .advance_clock(editor::SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT + Duration::from_millis(100));
    cx.background_executor.run_until_parked();
}

#[gpui::test]
async fn test_incremental_search_narrows_and_widens(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;\nconst ONEROUS: usize = 2;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
            "four.rs": "const FOUR: usize = one::ONE + three::THREE;",
            "only_one.rs": "const ONLY_ONE: usize = 1;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });
    let expected_one_matches = vec![
        "one", "ONE", "ONE", "ONE", "ONE", "one", "ONE", "one", "ONE", "one", "ONE",
    ];

    // Initial non-incremental search for "ONE" — inserts one excerpt per file.
    perform_search(search_view, "ONE", cx);
    assert_eq!(match_texts(&search, cx), expected_one_matches);
    assert_all_highlights_match_query(&search, "ONE", cx);

    // Narrowing: "ONE" -> "ONER". Only one.rs has ONEROUS.
    perform_incremental_search(search_view, "ONER", cx);
    assert_eq!(match_texts(&search, cx), vec!["ONER"]);
    assert_all_highlights_match_query(&search, "ONER", cx);

    // Continue narrowing: "ONER" -> "ONEROUS". Still one.rs only.
    perform_incremental_search(search_view, "ONEROUS", cx);
    assert_eq!(match_texts(&search, cx), vec!["ONEROUS"]);
    assert_all_highlights_match_query(&search, "ONEROUS", cx);

    // Backspace to "ONER" — still one.rs only.
    perform_incremental_search(search_view, "ONER", cx);
    assert_eq!(match_texts(&search, cx), vec!["ONER"]);

    // Backspace to "ONE" — all files re-appear.
    perform_incremental_search(search_view, "ONE", cx);
    assert_eq!(match_texts(&search, cx), expected_one_matches);
    assert_all_highlights_match_query(&search, "ONE", cx);

    // Narrow to "ONLY_ONE" — single match in only_one.rs.
    perform_incremental_search(search_view, "ONLY_ONE", cx);
    assert_eq!(match_texts(&search, cx), vec!["ONLY_ONE"]);
    assert_all_highlights_match_query(&search, "ONLY_ONE", cx);

    // Widen back to "ONE" — all files re-appear.
    perform_incremental_search(search_view, "ONE", cx);
    assert_eq!(match_texts(&search, cx), expected_one_matches);
    assert_all_highlights_match_query(&search, "ONE", cx);
}

#[gpui::test]
async fn test_incremental_search_gutter_width_never_shrinks(cx: &mut TestAppContext) {
    init_test(cx);

    let big_file = (1..=12000)
        .map(|i| {
            if i == 11000 {
                format!("line {i}: needle_in_big")
            } else {
                format!("line {i}: filler")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "small.rs": "fn needle_small() {}",
            "big.txt": big_file,
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "needle_in_big", cx);
    assert_eq!(match_count(&search, cx), 1);
    assert_eq!(reserved_gutter_digits(search_view, cx), 5);

    perform_incremental_search(search_view, "needle_small", cx);
    assert_eq!(match_count(&search, cx), 1);
    assert_eq!(reserved_gutter_digits(search_view, cx), 5);

    perform_search(search_view, "needle_small", cx);
    assert_eq!(reserved_gutter_digits(search_view, cx), 1);
}

#[gpui::test]
async fn test_search_on_type_keeps_focus_confirm_shifts_it(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
            "three.rs": "const THREE: usize = one::ONE + two::TWO;",
        }),
        cx,
    )
    .await;

    // Typing triggers a debounced incremental search but must not steal focus
    // from the query editor.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx);
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    !search_view.entity.read(cx).match_ranges.is_empty(),
                    "Incremental search should have found matches",
                );
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Query editor should remain focused while typing with search_on_type",
                );
                assert!(
                    !search_view
                        .results_editor
                        .focus_handle(cx)
                        .is_focused(window),
                    "Results editor should not be focused while typing",
                );
            });
        })
        .unwrap();

    // Confirming the search shifts focus to the results editor.
    cx.dispatch_action(Confirm);
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view
                        .results_editor
                        .focus_handle(cx)
                        .is_focused(window),
                    "Results editor should be focused after confirming",
                );
                assert_eq!(search_view.active_match_index, Some(0));
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_confirm_while_reusing_search_pending_defers_focus(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
        }),
        cx,
    )
    .await;

    // Run an initial on-type search for "ONE" to completion.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx);
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();

    // Change the query but confirm before the debounce fires: `confirm` starts a reusing
    // search that is still pending, so `match_ranges` still holds "ONE" results.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx);
                });
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view.entity.read(cx).pending_search.is_some(),
                    "Confirming a stale query starts a reusing search that is still pending",
                );
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "Focus must stay on the query editor until the pending search resolves \
                         so we never select against the previous query's stale matches",
                );
            });
        })
        .unwrap();

    // Once the confirmed search resolves, focus shifts to the fresh results.
    cx.background_executor.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view
                        .results_editor
                        .focus_handle(cx)
                        .is_focused(window),
                    "Results editor should be focused after the confirmed search completes",
                );
                assert_eq!(search_view.active_match_index, Some(0));
                let model = search_view.entity.read(cx);
                let snapshot = model.excerpts.read(cx).snapshot(cx);
                let match_texts = model
                    .match_ranges
                    .iter()
                    .map(|range| snapshot.text_for_range(range.clone()).collect::<String>())
                    .collect::<Vec<_>>();
                assert!(
                    match_texts.iter().all(|text| text == "TWO"),
                    "Selection and results should reflect the confirmed query, got {match_texts:?}",
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_incremental_search_reuses_unchanged_excerpts(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "aaa.rs": "fn needle() {}",
            "bbb.rs": "fn needle_stable() {}",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "needle", cx);
    assert_eq!(match_texts(&search, cx), vec!["needle", "needle"]);

    let excerpts = search.read_with(cx, |search, _| search.excerpts.clone());
    let (stale_buffer_id, stable_buffer_id) = cx.read(|cx| {
        let buffer_id_for_path = |path: &util::rel_path::RelPath| {
            excerpts.read(cx).all_buffers_iter().find_map(|buffer| {
                let buffer = buffer.read(cx);
                (buffer.file()?.path().as_ref() == path).then(|| buffer.remote_id())
            })
        };
        (
            buffer_id_for_path(rel_path("aaa.rs")).expect("aaa.rs buffer expected"),
            buffer_id_for_path(rel_path("bbb.rs")).expect("bbb.rs buffer expected"),
        )
    });
    let excerpts_for_buffer = |buffer_id, cx: &mut TestAppContext| {
        cx.read(|cx| {
            excerpts
                .read(cx)
                .snapshot(cx)
                .excerpts_for_buffer(buffer_id)
                .collect::<Vec<_>>()
        })
    };
    let stale_excerpts_before = excerpts_for_buffer(stale_buffer_id, cx);
    let stable_excerpts_before = excerpts_for_buffer(stable_buffer_id, cx);

    let updated_paths = Rc::new(RefCell::new(Vec::new()));
    let removed_buffers = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        cx.subscribe(&excerpts, {
            let updated_paths = updated_paths.clone();
            let removed_buffers = removed_buffers.clone();
            move |_, event: &multi_buffer::Event, _| match event {
                multi_buffer::Event::BufferRangesUpdated { path_key, .. } => {
                    updated_paths.borrow_mut().push(path_key.clone());
                }
                multi_buffer::Event::BuffersRemoved { removed_buffer_ids } => {
                    removed_buffers
                        .borrow_mut()
                        .extend(removed_buffer_ids.iter().copied());
                }
                _ => {}
            }
        })
    });

    // Re-running the same query incrementally must reuse every excerpt as is,
    // without editing the multibuffer at all.
    perform_incremental_search(search_view, "needle", cx);
    assert_eq!(match_texts(&search, cx), vec!["needle", "needle"]);
    assert_eq!(
        excerpts_for_buffer(stale_buffer_id, cx),
        stale_excerpts_before
    );
    assert_eq!(
        excerpts_for_buffer(stable_buffer_id, cx),
        stable_excerpts_before
    );
    assert_eq!(*updated_paths.borrow(), Vec::<PathKey>::new());
    assert_eq!(*removed_buffers.borrow(), Vec::<language::BufferId>::new());

    // Narrowing incremental search: bbb.rs keeps matching on the same line, so its
    // excerpt keeps its context range, while aaa.rs gets pruned as stale.
    perform_incremental_search(search_view, "needle_stable", cx);
    assert_eq!(match_texts(&search, cx), vec!["needle_stable"]);
    assert_eq!(*removed_buffers.borrow(), vec![stale_buffer_id]);
    assert_eq!(excerpts_for_buffer(stale_buffer_id, cx), Vec::new());
    assert_eq!(
        excerpts_for_buffer(stable_buffer_id, cx)
            .into_iter()
            .map(|range| range.context)
            .collect::<Vec<_>>(),
        stable_excerpts_before
            .into_iter()
            .map(|range| range.context)
            .collect::<Vec<_>>()
    );
}

#[gpui::test]
async fn test_search_on_type_history_navigation(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        project,
        window,
        search_bar,
        search_view,
        cx,
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
        }),
        cx,
    )
    .await;

    let read_query_history = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            project
                .read(cx)
                .search_history(SearchInputKind::Query)
                .iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
    };
    let read_query_text = |cx: &mut VisualTestContext| {
        cx.read(|cx| search_view.read(cx).query_editor.read(cx).text(cx))
    };

    // Typing runs debounced incremental searches that must not touch the history.
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(read_query_history(cx), Vec::<String>::new());

    // Confirming records the query into the history.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(read_query_history(cx), vec!["ONE".to_string()]);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(read_query_history(cx), vec!["ONE".to_string()]);

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_query_history(cx),
        vec!["TWO".to_string(), "ONE".to_string()]
    );

    // Up walks back through the confirmed entries.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    assert_eq!(read_query_text(cx), "ONE");

    // There is nothing before the first entry.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    assert_eq!(read_query_text(cx), "ONE");

    // Down walks forward again.
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.next_history_query(&NextHistoryQuery, window, cx);
            });
        })
        .unwrap();
    assert_eq!(read_query_text(cx), "TWO");

    // Let the debounced searches triggered by history navigation run: they must
    // not add new history entries or reset the cursor.
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_query_history(cx),
        vec!["TWO".to_string(), "ONE".to_string()]
    );
    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.focus_search(window, cx);
                search_bar.previous_history_query(&PreviousHistoryQuery, window, cx);
            });
        })
        .unwrap();
    assert_eq!(read_query_text(cx), "ONE");
}

#[gpui::test]
async fn test_select_next_match_during_pending_incremental_search(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "ONE", cx);
    assert_eq!(match_count(&search, cx), 5);

    search_view
        .update(cx, |search_view, _window, cx| {
            search_view.search(SearchMode::OnType, cx);
        })
        .unwrap();
    search_view
        .update(cx, |search_view, window, cx| {
            assert_eq!(
                search_view.entity.read(cx).match_ranges.len(),
                5,
                "previous matches stay in place until the pending incremental search completes"
            );
            assert_eq!(search_view.active_match_index, Some(0));
            search_view.select_match(Direction::Next, window, cx);
            search_view.select_match(Direction::Prev, window, cx);
            assert_eq!(
                search_view.active_match_index,
                Some(0),
                "navigation works against the preserved matches instead of an empty list"
            );
        })
        .unwrap();

    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 5);
}

#[gpui::test]
async fn test_incremental_search_preserves_scroll_position(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "1.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "2.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "3.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "4.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "5.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "6.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "7.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "8.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "9.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "a.rs": "\n\n\n\n\n A \n\n\n\n\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "A", cx);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.scroll_position(cx),
                    Point::default(),
                    "a confirmed search scrolls to the top"
                );
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
            });
        })
        .unwrap();

    perform_incremental_search(search_view, "A", cx);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "search-on-type should not scroll the results back to the top"
                );
            });
        })
        .unwrap();

    perform_search(search_view, "A", cx);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.scroll_position(cx),
                    Point::default(),
                    "confirming the query scrolls back to the top"
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_search_on_type_resets_scroll_after_empty_results(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "1.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "2.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "3.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "4.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "5.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "6.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "7.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "8.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "9.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "a.rs": "\n\n\n\n\n A \n\n\n\n\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    let type_query = |query: &str, cx: &mut TestAppContext| {
        search_view
            .update(cx, |search_view, window, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text(query, window, cx)
                });
            })
            .unwrap();
        cx.executor()
            .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
        cx.background_executor.run_until_parked();
    };

    type_query("A", cx);
    assert_eq!(match_count(&search, cx), 10);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "results should be long enough to scroll down"
                );
            });
        })
        .unwrap();

    type_query("", cx);
    assert_eq!(match_count(&search, cx), 0);

    type_query("A", cx);
    assert_eq!(match_count(&search, cx), 10);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.scroll_position(cx),
                    Point::default(),
                    "erasing the query fully must reset the scroll, \
                         a retyped query starts at the top"
                );
            });
        })
        .unwrap();

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
            });
        })
        .unwrap();

    type_query("NOTHINGmATCHEStHIS", cx);
    assert_eq!(match_count(&search, cx), 0);

    type_query("A", cx);
    assert_eq!(match_count(&search, cx), 10);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.scroll_position(cx),
                    Point::default(),
                    "a query with no hits destroys all excerpts and with them the scroll \
                         anchor, so widening the query back must start at the top instead of \
                         leaving the user stranded past the last result"
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_search_on_type_surfaces_query_errors(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), json!({ "one.rs": "const ONE: usize = 1;" }))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.search_options.insert(SearchOptions::REGEX);
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("(unclosed", window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
            assert!(
                search_view
                    .panels_with_errors
                    .contains_key(&InputPanel::Query),
                "an invalid regex must surface an error even without confirming, otherwise \
                     search-on-type results silently stop updating"
            );
        })
        .unwrap();

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("closed", window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
            assert_eq!(
                search_view.panels_with_errors.get(&InputPanel::Query),
                None,
                "fixing the query clears the error again"
            );
        })
        .unwrap();

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("(unclosed", window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
        })
        .unwrap();
    search_view
        .update(cx, |search_view, window, cx| {
            search_view
                .query_editor
                .update(cx, |query_editor, cx| query_editor.set_text("", window, cx));
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    search_view
        .update(cx, |search_view, _, cx| {
            assert_eq!(
                search_view.panels_with_errors.get(&InputPanel::Query),
                None,
                "erasing the query must clear its stale error, \
                     an empty input has nothing to be invalid"
            );
            assert_eq!(search_view.entity.read(cx).match_ranges.len(), 0);
        })
        .unwrap();
}

#[gpui::test]
async fn test_no_results_verdict_lifecycle(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), json!({ "one.rs": "const ONE: usize = 1;" }))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    let no_results_so_far = |cx: &mut TestAppContext| {
        search.read_with(cx, |search, _| search.search_state.no_results_so_far())
    };

    assert!(!no_results_so_far(cx), "an idle search has no verdict yet");

    perform_search(search_view, "sOMETHINGtHATsURELYdOESnOTeXIST", cx);
    assert_eq!(match_count(&search, cx), 0);
    assert!(no_results_so_far(cx));

    search_view
        .update(cx, |search_view, _, cx| {
            search_view.search(SearchMode::OnType, cx);
            assert!(
                search_view.entity.read(cx).pending_search.is_some(),
                "the re-search should be pending"
            );
        })
        .unwrap();
    assert!(
        no_results_so_far(cx),
        "a pending re-search must hold the previous no-results verdict instead of \
             flickering through an indeterminate state"
    );
    cx.background_executor.run_until_parked();
    assert!(no_results_so_far(cx));

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("sOMETHINGtHATsURELYdOESnOTeXISTeITHER", window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
        })
        .unwrap();
    assert!(
        !no_results_so_far(cx),
        "typing a different query must drop the stale no-results verdict: the new query \
             may well have matches, so asserting 'No Results' for it would be a lie"
    );
    cx.background_executor.run_until_parked();
    assert!(
        no_results_so_far(cx),
        "the new query has no matches either, so the verdict returns once the search settles"
    );

    perform_incremental_search(search_view, "ONE", cx);
    assert!(!no_results_so_far(cx));
    assert!(match_count(&search, cx) > 0);
}

#[gpui::test]
async fn test_search_on_type_confirm_after_filter_change_researches(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const ONE_IN_TWO: usize = 1;",
        }),
        cx,
    )
    .await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 2);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.toggle_filters(cx);
                search_view
                    .excluded_files_editor
                    .update(cx, |editor, cx| editor.set_text("one.rs", window, cx));
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);
    assert_eq!(matched_file_names(&search, cx), vec!["two.rs"]);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view
                    .excluded_files_editor
                    .update(cx, |editor, cx| editor.set_text("", window, cx));
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 2);
    assert_eq!(matched_file_names(&search, cx), vec!["one.rs", "two.rs"]);
}

#[gpui::test]
async fn test_search_on_type_confirm_after_erasing_query_researches(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = 2;",
        }),
        cx,
    )
    .await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    let type_query = |query: &str, cx: &mut VisualTestContext| {
        window
            .update(cx, |_, window, cx| {
                search_view.update(cx, |search_view, cx| {
                    search_view.query_editor.update(cx, |query_editor, cx| {
                        query_editor.set_text(query, window, cx)
                    });
                });
            })
            .unwrap();
        cx.background_executor
            .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
        cx.background_executor.run_until_parked();
    };

    type_query("ONE", cx);
    assert_eq!(match_count(&search, cx), 1);

    type_query("", cx);
    assert_eq!(match_count(&search, cx), 0);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);
    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view
                        .results_editor
                        .focus_handle(cx)
                        .is_focused(window),
                    "Confirming a retyped query must behave like any confirmed search",
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_toggle_option_cancels_pending_debounced_search(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = 2;",
        }),
        cx,
    )
    .await;

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    let initial_search_id = cx.read(|cx| search_view.read(cx).entity.read(cx).search_id);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("TWO", window, cx)
                });
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.toggle_search_option(SearchOptions::CASE_SENSITIVE, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    let search_id_after_toggle = cx.read(|cx| search_view.read(cx).entity.read(cx).search_id);
    assert_eq!(search_id_after_toggle, initial_search_id + 1);

    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE * 2);
    cx.background_executor.run_until_parked();
    assert_eq!(
        cx.read(|cx| search_view.read(cx).entity.read(cx).search_id),
        search_id_after_toggle,
    );
}

#[gpui::test]
async fn test_option_toggle_keeps_confirmed_phase_and_defers_replace_all(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        project,
        window,
        search_bar,
        search_view,
        cx,
    } = &mut setup_search_bar_test(json!({ "one.rs": "one ONE" }), cx).await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    let read_query_history = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            project
                .read(cx)
                .search_history(SearchInputKind::Query)
                .iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
    };

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("one", window, cx)
                });
                search_view
                    .replacement_editor
                    .update(cx, |editor, cx| editor.set_text("x", window, cx));
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 2);
    assert_eq!(read_query_history(cx), vec!["one".to_string()]);

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.toggle_search_option(SearchOptions::CASE_SENSITIVE, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);
    assert_eq!(
        search.read_with(cx, |search, _| search.phase),
        SearchPhase::Confirmed,
        "an option toggle refreshes the confirmed search without demoting it to a typing one"
    );
    assert_eq!(
        read_query_history(cx),
        vec!["one".to_string()],
        "refreshing on an option toggle must not duplicate the history entry"
    );

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.search(SearchMode::Refresh, cx);
                assert!(search_view.entity.read(cx).pending_search.is_some());
                assert_eq!(search_view.entity.read(cx).phase, SearchPhase::Confirmed);
                search_view.replace_all(&ReplaceAll, window, cx);
                assert!(
                    search_view.pending_replace_all,
                    "a replacement during a pending refresh of a confirmed search must be \
                         deferred, not dropped"
                );
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    let buffer_text = search.read_with(cx, |search, cx| {
        search
            .excerpts
            .read(cx)
            .all_buffers_iter()
            .next()
            .map(|buffer| buffer.read(cx).text())
    });
    assert_eq!(
        buffer_text,
        Some("x ONE".to_string()),
        "the deferred replacement runs against the refreshed results once they settle"
    );
}

#[gpui::test]
async fn test_opened_only_search_is_ordered_and_reuses_excerpts(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "aaa.rs": "fn needle_first() {}",
            "bbb.rs": "fn needle_second() {}",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let buffer_bbb = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/bbb.rs"), cx)
        })
        .await
        .unwrap();
    let buffer_aaa = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/aaa.rs"), cx)
        })
        .await
        .unwrap();
    let buffer_untitled = project.update(cx, |project, cx| {
        project.create_local_buffer("fn needle_untitled() {}", None, true, cx)
    });
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), WeakEntity::new_invalid(), cx));
    let build_query = || {
        SearchOptions::NONE
            .build_query(
                "needle",
                PathMatcher::default(),
                PathMatcher::default(),
                false,
                Some(vec![
                    buffer_bbb.clone(),
                    buffer_untitled.clone(),
                    buffer_aaa.clone(),
                ]),
            )
            .unwrap()
    };

    search.update(cx, |search, cx| {
        search.search(build_query(), SearchMode::Manual, false, cx);
    });
    cx.run_until_parked();
    let text = search.read_with(cx, |search, cx| {
        search.excerpts.read(cx).snapshot(cx).text()
    });
    assert_eq!(
        text,
        "fn needle_untitled() {}\nfn needle_first() {}\nfn needle_second() {}"
    );
    assert_eq!(match_count(&search, cx), 3);

    let removed_buffers = Rc::new(RefCell::new(Vec::new()));
    let excerpts = search.read_with(cx, |search, _| search.excerpts.clone());
    let _subscription = cx.update(|cx| {
        cx.subscribe(&excerpts, {
            let removed_buffers = removed_buffers.clone();
            move |_, event: &multi_buffer::Event, _| {
                if let multi_buffer::Event::BuffersRemoved { removed_buffer_ids } = event {
                    removed_buffers
                        .borrow_mut()
                        .extend(removed_buffer_ids.iter().copied());
                }
            }
        })
    });

    search.update(cx, |search, cx| {
        search.search(build_query(), SearchMode::OnType, true, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        search.read_with(cx, |search, cx| search
            .excerpts
            .read(cx)
            .snapshot(cx)
            .text()),
        text,
    );
    assert_eq!(match_count(&search, cx), 3);
    assert_eq!(*removed_buffers.borrow(), Vec::<language::BufferId>::new());
}

#[gpui::test]
async fn test_opened_only_search_deduplicates_buffers(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), json!({ "one.rs": "fn needle() {}" }))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/one.rs"), cx)
        })
        .await
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), WeakEntity::new_invalid(), cx));

    let query = SearchOptions::NONE
        .build_query(
            "needle",
            PathMatcher::default(),
            PathMatcher::default(),
            false,
            Some(vec![buffer.clone(), buffer.clone(), buffer]),
        )
        .unwrap();
    search.update(cx, |search, cx| {
        search.search(query, SearchMode::Manual, false, cx);
    });
    cx.run_until_parked();

    assert_eq!(
        match_count(&search, cx),
        1,
        "a buffer open in multiple panes must be searched once, not once per pane"
    );
    assert_eq!(match_texts(&search, cx), vec!["needle"]);
}

#[gpui::test]
async fn test_pruning_stale_excerpts_keeps_scroll_at_seam(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "a.txt": "\n\n\n\n\nAA\n\n\n\n\n",
            "b.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "c.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "d.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "e.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "f.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "g.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "h.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "i.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "j.txt": "\n\n\n\n\n A \n\n\n\n\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "A", cx);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "results should be long enough to scroll down"
                );
            });
        })
        .unwrap();

    perform_incremental_search(search_view, "AA", cx);
    assert_eq!(match_count(&search, cx), 1);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "pruning the excerpt under the scroll anchor must not reset the scroll \
                         to the top"
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_erase_and_retype_within_debounce_keeps_results(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "1.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "2.txt": "\n\n\n\n\n A \n\n\n\n\n",
            "3.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "4.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "5.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "6.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "7.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "8.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "9.rs": "\n\n\n\n\n A \n\n\n\n\n",
            "a.rs": "\n\n\n\n\n A \n\n\n\n\n",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("A", window, cx)
            });
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 10);
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.scroll(Point::new(0., f64::MAX), window, cx);
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "results should be long enough to scroll down"
                );
            });
        })
        .unwrap();

    search_view
        .update(cx, |search_view, window, cx| {
            search_view
                .query_editor
                .update(cx, |query_editor, cx| query_editor.set_text("", window, cx));
        })
        .unwrap();
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("A", window, cx)
            });
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();

    assert_eq!(match_count(&search, cx), 10);
    search_view
        .update(cx, |search_view, _, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                assert!(
                    results_editor.scroll_position(cx).y > 0.,
                    "erasing and retyping the query within the debounce must not clear the \
                         results pane in between, so the scroll position survives"
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_confirm_from_filter_editor_keeps_focus_there(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
        }),
        cx,
    )
    .await;

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.toggle_filters(cx);
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert!(cx.read(|cx| !search_view.read(cx).entity.read(cx).match_ranges.is_empty()));

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let filter_handle = search_view.included_files_editor.focus_handle(cx);
                window.focus(&filter_handle, cx);
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                assert!(
                    search_view
                        .included_files_editor
                        .focus_handle(cx)
                        .is_focused(window),
                    "confirming from a filter editor must not yank focus to the results"
                );
                assert!(
                    !search_view
                        .results_editor
                        .focus_handle(cx)
                        .is_focused(window),
                );
            });
        })
        .unwrap();
}

#[gpui::test]
async fn test_toggling_filters_panel_researches_on_type(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const ONE_IN_TWO: usize = 1;",
        }),
        cx,
    )
    .await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.toggle_filters(cx);
                search_view
                    .excluded_files_editor
                    .update(cx, |editor, cx| editor.set_text("one.rs", window, cx));
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);
    assert_eq!(matched_file_names(&search, cx), vec!["two.rs"]);

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.toggle_filters(window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        match_count(&search, cx),
        2,
        "disabling the filters panel must re-run the search without the exclusions, \
             without waiting for Enter"
    );
    assert_eq!(matched_file_names(&search, cx), vec!["one.rs", "two.rs"]);
}

#[gpui::test]
async fn test_focusing_results_records_history(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        project,
        window,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(json!({ "one.rs": "const ONE: usize = 1;" }), cx).await;

    let read_query_history = |cx: &mut VisualTestContext| {
        cx.read(|cx| {
            project
                .read(cx)
                .search_history(SearchInputKind::Query)
                .iter()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
    };

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(read_query_history(cx), Vec::<String>::new());

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.search(SearchMode::OnType, cx);
                assert!(
                    search_view.entity.read(cx).pending_search.is_some(),
                    "the re-search should be pending"
                );
                let results_handle = search_view.results_editor.focus_handle(cx);
                window.focus(&results_handle, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_query_history(cx),
        vec!["ONE".to_string()],
        "engaging with the results while the search is still pending must record it in \
             the history"
    );
    cx.read(|cx| {
        let search_view = search_view.read(cx);
        let model = search_view.entity.read(cx);
        assert_eq!(
            search_view.search_id, model.search_id,
            "confirming by focus must sync the search id so the settled search does not \
                 yank the selection away from where the user clicked"
        );
        assert_eq!(model.phase, SearchPhase::Confirmed);
    });

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let query_handle = search_view.query_editor.focus_handle(cx);
                window.focus(&query_handle, cx);
                let results_handle = search_view.results_editor.focus_handle(cx);
                window.focus(&results_handle, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_query_history(cx),
        vec!["ONE".to_string()],
        "re-focusing the results must not duplicate the history entry"
    );
}

#[gpui::test]
async fn test_confirm_ignores_filter_text_while_filters_are_disabled(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(json!({ "one.rs": "const ONE: usize = 1;" }), cx).await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    let search_id_after_typing = cx.read(|cx| search_view.read(cx).entity.read(cx).search_id);

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view
                    .excluded_files_editor
                    .update(cx, |editor, cx| editor.set_text("one.rs", window, cx));
            });
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        cx.read(|cx| search_view.read(cx).entity.read(cx).search_id),
        search_id_after_typing + 1,
        "confirming re-runs the search so it can pick up changed files"
    );
    assert_eq!(
        match_count(&search, cx),
        1,
        "filter text edited while the filters panel is disabled must not be applied"
    );
    assert_eq!(matched_file_names(&search, cx), vec!["one.rs"]);
}

#[gpui::test]
async fn test_confirm_researches_the_same_query(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        project,
        window,
        search_bar,
        search_view,
        cx,
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = 2;",
        }),
        cx,
    )
    .await;
    let search = cx.read(|cx| search_view.read(cx).entity.clone());

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text("ONE", window, cx)
                });
            });
        })
        .unwrap();
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);

    let buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/two.rs"), cx)
        })
        .await
        .unwrap();
    buffer.update(cx, |buffer, cx| {
        buffer.edit([(0..0, "const ONE_MORE: usize = 1;\n")], None, cx)
    });

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        match_count(&search, cx),
        2,
        "confirming an unchanged query must re-run the search and pick up new matches"
    );
    assert_eq!(matched_file_names(&search, cx), vec!["one.rs", "two.rs"]);
}

#[gpui::test]
async fn test_debounced_search_skips_unchanged_query(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        window,
        search_bar,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(json!({ "one.rs": "const ONE: usize = 1;" }), cx).await;

    let type_query = |query: &str, cx: &mut VisualTestContext| {
        window
            .update(cx, |_, window, cx| {
                search_view.update(cx, |search_view, cx| {
                    search_view.query_editor.update(cx, |query_editor, cx| {
                        query_editor.set_text(query, window, cx)
                    });
                });
            })
            .unwrap();
    };
    let read_search_id =
        |cx: &mut VisualTestContext| cx.read(|cx| search_view.read(cx).entity.read(cx).search_id);

    type_query("ONE", cx);
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    let search_id_after_typing = read_search_id(cx);

    type_query("ON", cx);
    type_query("ONE", cx);
    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_search_id(cx),
        search_id_after_typing,
        "a debounced search whose inputs ended up unchanged must be skipped, \
             the results on screen are already correct"
    );

    window
        .update(cx, |_, window, cx| {
            search_bar.update(cx, |search_bar, cx| {
                search_bar.confirm(&Confirm, window, cx);
            });
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        read_search_id(cx),
        search_id_after_typing + 1,
        "Enter stays a forced refresh even for an unchanged query"
    );
}

#[gpui::test]
async fn test_replace_next_defers_while_search_is_pending(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const ONE_TWO: usize = 2;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "ONE", cx);
    assert_eq!(match_count(&search, cx), 2);

    let buffer_text = |cx: &mut TestAppContext| {
        search.read_with(cx, |search, cx| {
            search
                .excerpts
                .read(cx)
                .all_buffers_iter()
                .find_map(|buffer| {
                    let buffer = buffer.read(cx);
                    (buffer.file()?.path().as_ref() == rel_path("one.rs")).then(|| buffer.text())
                })
        })
    };

    search_view
        .update(cx, |search_view, window, cx| {
            search_view
                .replacement_editor
                .update(cx, |editor, cx| editor.set_text("NEW", window, cx));
            search_view.search(SearchMode::OnType, cx);
            search_view.replace_next(&ReplaceNext, window, cx);
            assert!(
                !search_view.pending_replace_next,
                "a replacement during an unconfirmed on-type search must be dropped, not \
                     deferred, so it cannot fire against results the user never confirmed"
            );
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        buffer_text(cx),
        Some("const ONE: usize = 1;".to_string()),
        "no replacement must run for the dropped request"
    );

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.search(SearchMode::Manual, cx);
            search_view.replace_next(&ReplaceNext, window, cx);
            assert!(search_view.pending_replace_next);
        })
        .unwrap();
    assert_eq!(
        buffer_text(cx),
        Some("const ONE: usize = 1;".to_string()),
        "the replacement must wait for the pending search instead of silently doing nothing"
    );

    cx.background_executor.run_until_parked();
    assert_eq!(
        buffer_text(cx),
        Some("const NEW: usize = 1;".to_string()),
        "the deferred replacement runs once the confirmed search settles"
    );
}

#[gpui::test]
async fn test_search_on_type_pauses_while_results_are_dirty(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = 2;",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    let type_query = |query: &str, cx: &mut TestAppContext| {
        search_view
            .update(cx, |search_view, window, cx| {
                search_view.query_editor.update(cx, |query_editor, cx| {
                    query_editor.set_text(query, window, cx)
                });
            })
            .unwrap();
        cx.executor()
            .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
        cx.background_executor.run_until_parked();
    };

    type_query("ONE", cx);
    assert_eq!(match_count(&search, cx), 1);
    let search_id_after_typing = search.read_with(cx, |search, _| search.search_id);

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.insert("edited", window, cx);
            });
            assert!(search_view.is_dirty(cx));
        })
        .unwrap();

    type_query("TWO", cx);
    assert_eq!(
        search.read_with(cx, |search, _| search.search_id),
        search_id_after_typing,
        "search-on-type must pause while the results hold unsaved edits, otherwise it \
             silently replaces the dirty excerpts without any save prompt"
    );
    assert_eq!(match_count(&search, cx), 1);

    type_query("", cx);
    assert_eq!(
        match_count(&search, cx),
        1,
        "erasing the query must not clear dirty results either"
    );

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.undo(&editor::actions::Undo, window, cx);
            });
            assert!(!search_view.is_dirty(cx));
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("TWO", window, cx)
            });
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(
        match_texts(&search, cx),
        vec!["TWO"],
        "once the results are clean again, search-on-type resumes"
    );
}

#[gpui::test]
async fn test_dirtying_results_within_erase_debounce_keeps_them(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), json!({ "one.rs": "const ONE: usize = 1;" }))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("ONE", window, cx)
            });
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(match_count(&search, cx), 1);

    search_view
        .update(cx, |search_view, window, cx| {
            search_view
                .query_editor
                .update(cx, |query_editor, cx| query_editor.set_text("", window, cx));
        })
        .unwrap();
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.results_editor.update(cx, |results_editor, cx| {
                results_editor.insert("edited", window, cx);
            });
            assert!(search_view.is_dirty(cx));
        })
        .unwrap();
    cx.executor()
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();
    assert_eq!(
        match_count(&search, cx),
        1,
        "results made dirty after the erase was scheduled but before the debounce fired \
             must survive, the clear task has to re-check for unsaved edits when it runs"
    );
    assert!(
        search.read_with(cx, |search, _| search.active_query.is_some()),
        "the model must not be cleared while it shows dirty excerpts"
    );
}

#[gpui::test]
async fn test_incremental_search_merges_chunks_larger_than_a_foreground_batch(
    cx: &mut TestAppContext,
) {
    init_test(cx);

    let mut files = serde_json::Map::new();
    for index in 0..70 {
        files.insert(
            format!("file_{index:03}.txt"),
            json!(format!("needle {index:03}")),
        );
    }
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), serde_json::Value::Object(files))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project, workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "needle", cx);
    assert_eq!(match_count(&search, cx), 70);

    perform_incremental_search(search_view, "needle", cx);
    assert_eq!(
        match_count(&search, cx),
        70,
        "a reused chunk larger than one foreground batch must merge fully"
    );
    assert_eq!(
        matched_file_names(&search, cx).len(),
        70,
        "every file must keep its excerpt across the batched reuse"
    );

    perform_incremental_search(search_view, "needle 000", cx);
    assert_eq!(
        matched_file_names(&search, cx),
        vec!["file_000.txt"],
        "narrowing must prune the stale files across all foreground batches"
    );
}

#[gpui::test]
async fn test_scroll_range_held_while_search_is_pending(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), json!({ "one.rs": "const ONE: usize = 1;" }))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    let scroll_range_held = |cx: &mut TestAppContext| {
        search_view
            .read_with(cx, |search_view, cx| {
                search_view
                    .results_editor
                    .read(cx)
                    .search_results_hold()
                    .map(|hold| hold.status.pending)
            })
            .unwrap()
    };

    assert_eq!(
        scroll_range_held(cx),
        Some(false),
        "the results editor opts into scroll range holds on creation and settles while idle"
    );

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("ONE", window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
        })
        .unwrap();
    assert_eq!(
        scroll_range_held(cx),
        Some(true),
        "the scroll range must be held for the whole pending search, so the \
             scrollbars cannot blink while excerpts churn"
    );

    cx.background_executor.run_until_parked();
    assert_eq!(
        scroll_range_held(cx),
        Some(false),
        "the scroll range settles again once the search completes"
    );
}

#[gpui::test]
async fn test_incremental_search_prunes_excerpts_without_recorded_matches(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "aaa.rs": "fn needle() {}",
            "zzz.rs": "fn unrelated() {}",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    perform_search(search_view, "needle", cx);
    assert_eq!(matched_file_names(&search, cx), vec!["aaa.rs"]);

    let orphan_buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/zzz.rs"), cx)
        })
        .await
        .unwrap();
    search.update(cx, |search, cx| {
        search.excerpts.update(cx, |excerpts, cx| {
            excerpts.set_excerpts_for_path(
                PathKey::for_buffer(&orphan_buffer, cx),
                orphan_buffer.clone(),
                vec![text::Point::new(0, 0)..text::Point::new(0, 1)],
                2,
                cx,
            );
        });
    });
    assert_eq!(matched_file_names(&search, cx), vec!["aaa.rs", "zzz.rs"]);

    perform_incremental_search(search_view, "needle", cx);
    assert_eq!(
        matched_file_names(&search, cx),
        vec!["aaa.rs"],
        "an excerpt present in the multibuffer but absent from the recorded matches, as \
             left behind by a cancelled search, must be pruned by the next reusing search"
    );
    assert_eq!(match_texts(&search, cx), vec!["needle"]);
}

#[gpui::test]
async fn test_search_with_open_excluded_file_stays_path_key_sorted(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.worktree.file_scan_exclusions =
                    Some(SplicingVec::from(vec!["**/mmm.rs".to_string()]));
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "aaa.rs": "fn needle_aa() {}",
            "mmm.rs": "fn needle_mm() {}",
            "zzz.rs": "fn needle_zz() {}",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let _excluded_buffer = project
        .update(cx, |project, cx| {
            project.open_local_buffer(path!("/dir/mmm.rs"), cx)
        })
        .await
        .unwrap();
    project.read_with(cx, |project, cx| {
        let worktree = project.worktrees(cx).next().expect("worktree expected");
        assert_eq!(
            worktree
                .read(cx)
                .entry_for_path(rel_path("mmm.rs"))
                .map(|entry| entry.id),
            None,
            "mmm.rs must have no worktree entry for this test to be meaningful"
        );
    });

    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });
    search_view
        .update(cx, |search_view, _, _| {
            search_view.search_options.insert(SearchOptions::REGEX);
        })
        .unwrap();

    perform_search(search_view, "needle_[a-z]+", cx);
    assert_eq!(
        match_texts(&search, cx),
        vec!["needle_aa", "needle_mm", "needle_zz"],
        "the match for the open excluded file must land between the scanned files, in \
             PathKey order"
    );

    let updated_paths = Rc::new(RefCell::new(Vec::new()));
    let removed_buffers = Rc::new(RefCell::new(Vec::new()));
    let excerpts = search.read_with(cx, |search, _| search.excerpts.clone());
    let _subscription = cx.update(|cx| {
        cx.subscribe(&excerpts, {
            let updated_paths = updated_paths.clone();
            let removed_buffers = removed_buffers.clone();
            move |_, event: &multi_buffer::Event, _| match event {
                multi_buffer::Event::BufferRangesUpdated { path_key, .. } => {
                    updated_paths.borrow_mut().push(path_key.clone());
                }
                multi_buffer::Event::BuffersRemoved { removed_buffer_ids } => {
                    removed_buffers
                        .borrow_mut()
                        .extend(removed_buffer_ids.iter().copied());
                }
                _ => {}
            }
        })
    });

    perform_incremental_search(search_view, "needle_[a-z]+", cx);
    assert_eq!(
        match_texts(&search, cx),
        vec!["needle_aa", "needle_mm", "needle_zz"]
    );
    assert_eq!(
        *removed_buffers.borrow(),
        Vec::<language::BufferId>::new(),
        "results arriving in PathKey order must reuse every excerpt instead of pruning \
             files ahead of the excluded file's early result"
    );
    assert_eq!(*updated_paths.borrow(), Vec::<PathKey>::new());
}

#[gpui::test]
async fn test_reusing_search_tolerates_out_of_order_results(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/dir"),
        json!({
            "aaa.rs": "fn needle_aa() {}",
            "zzz.rs": "fn needle_zz() {}",
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), WeakEntity::new_invalid(), cx));
    let query = SearchOptions::REGEX
        .build_query(
            "needle_[a-z]+",
            PathMatcher::default(),
            PathMatcher::default(),
            false,
            None,
        )
        .unwrap();
    search.update(cx, |search, cx| {
        search.search(query, SearchMode::Manual, false, cx);
    });
    cx.run_until_parked();
    assert_eq!(match_texts(&search, cx), vec!["needle_aa", "needle_zz"]);

    let buffer_for = |name: &str, cx: &mut TestAppContext| {
        search
            .read_with(cx, |search, cx| {
                search.excerpts.read(cx).all_buffers_iter().find(|buffer| {
                    buffer
                        .read(cx)
                        .file()
                        .is_some_and(|file| file.path().as_ref() == rel_path(name))
                })
            })
            .expect("buffer expected for a matched file")
    };
    let buffer_aaa = buffer_for("aaa.rs", cx);
    let buffer_zzz = buffer_for("zzz.rs", cx);
    let match_range = |buffer: &Entity<Buffer>, cx: &mut TestAppContext| {
        buffer.read_with(cx, |buffer, _| {
            buffer.snapshot().anchor_before(3)..buffer.snapshot().anchor_after(12)
        })
    };
    let range_aaa = match_range(&buffer_aaa, cx);
    let range_zzz = match_range(&buffer_zzz, cx);

    let mut reused_results = search.read_with(cx, |search, cx| ReusedResults::new(search, cx));
    let weak_search = search.downgrade();
    let mut async_cx = cx.to_async();
    apply_reused_chunk(
        &weak_search,
        vec![(buffer_zzz.clone(), vec![range_zzz.clone()])],
        &mut reused_results,
        &mut async_cx,
    )
    .await
    .expect("the search entity is alive");
    apply_reused_chunk(
        &weak_search,
        vec![(buffer_aaa, vec![range_aaa])],
        &mut reused_results,
        &mut async_cx,
    )
    .await
    .expect("the search entity is alive");
    apply_reused_chunk(
        &weak_search,
        vec![(buffer_zzz, vec![range_zzz])],
        &mut reused_results,
        &mut async_cx,
    )
    .await
    .expect("the search entity is alive");
    search.update(cx, |search, cx| reused_results.finish(search, cx));

    assert_eq!(matched_file_names(&search, cx), vec!["aaa.rs", "zzz.rs"]);
    assert_eq!(
        match_texts(&search, cx),
        vec!["needle_aa", "needle_zz"],
        "a result that arrives out of PathKey order must be spliced into its sorted \
             position instead of corrupting the match order, and a duplicate result for an \
             already confirmed buffer must replace its ranges instead of doubling them"
    );
}

#[gpui::test]
async fn test_deploy_search_with_query_searches_on_type(cx: &mut TestAppContext) {
    init_test(cx);
    enable_search_on_type(cx);

    let SearchBarTest {
        project,
        window,
        search_view,
        cx,
        ..
    } = &mut setup_search_bar_test(
        json!({
            "one.rs": "const ONE: usize = 1;",
            "two.rs": "const TWO: usize = one::ONE + one::ONE;",
        }),
        cx,
    )
    .await;
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(
            workspace,
            &DeploySearch {
                query: Some("ONE".to_string()),
                ..Default::default()
            },
            window,
            cx,
        );
    });
    cx.read(|cx| {
        let model = search_view.read(cx).entity.read(cx);
        assert!(
            model.pending_search.is_none(),
            "deploying with a query must only schedule the debounced search"
        );
        assert_eq!(model.match_ranges.len(), 0);
    });

    cx.background_executor
        .advance_clock(SEARCH_ON_TYPE_DEBOUNCE + Duration::from_millis(50));
    cx.background_executor.run_until_parked();

    window
        .update(cx, |_, window, cx| {
            search_view.update(cx, |search_view, cx| {
                let model = search_view.entity.read(cx);
                assert!(
                    !model.match_ranges.is_empty(),
                    "the seeded query must search on type after the debounce"
                );
                assert_eq!(
                    model.phase,
                    SearchPhase::Typing,
                    "a deploy-seeded search stays unconfirmed until the user engages with it"
                );
                assert!(
                    search_view.query_editor.focus_handle(cx).is_focused(window),
                    "deploying must keep the focus in the query editor"
                );
            });
        })
        .unwrap();

    let query_history = cx.read(|cx| {
        project
            .read(cx)
            .search_history(SearchInputKind::Query)
            .iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
    });
    assert_eq!(
        query_history,
        Vec::<String>::new(),
        "an unconfirmed deploy-seeded search must not enter the history"
    );
}

#[gpui::test]
async fn test_on_type_search_keeps_selection_on_first_match(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let mut files = serde_json::Map::new();
    for ix in 0..50 {
        files.insert(
            format!("file_{ix:03}.txt"),
            json!(format!("line with needle {ix}\nmore needle text {ix}")),
        );
    }
    fs.insert_tree(path!("/dir"), serde_json::Value::Object(files))
        .await;
    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let search = cx.new(|cx| ProjectSearch::new(project.clone(), workspace.downgrade(), cx));
    let search_view = cx.add_window(|window, cx| {
        ProjectSearchView::new(workspace.downgrade(), search.clone(), window, cx, None)
    });

    let selection_head = |cx: &mut TestAppContext| {
        search_view
            .update(cx, |search_view, _, cx| {
                search_view.results_editor.update(cx, |editor, cx| {
                    let snapshot = editor.display_snapshot(cx);
                    editor.selections.newest::<BufferPoint>(&snapshot).head()
                })
            })
            .unwrap()
    };
    let first_match_head = |cx: &mut TestAppContext| {
        search_view
            .update(cx, |search_view, _, cx| {
                let first_match = search_view
                    .entity
                    .read(cx)
                    .match_ranges
                    .first()
                    .expect("the query matches the fixture")
                    .clone();
                search_view.results_editor.update(cx, |editor, cx| {
                    let snapshot = editor.display_snapshot(cx);
                    editor
                        .range_for_match(&first_match)
                        .end
                        .to_point(snapshot.buffer_snapshot())
                })
            })
            .unwrap()
    };

    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text("needle", window, cx)
            });
            search_view.search(SearchMode::Manual, cx);
        })
        .unwrap();
    cx.background_executor.run_until_parked();
    assert_eq!(
        selection_head(cx),
        first_match_head(cx),
        "a confirmed search selects the first match"
    );

    perform_incremental_search(search_view, "needle 4", cx);
    cx.background_executor.run_until_parked();
    assert_eq!(
        selection_head(cx),
        first_match_head(cx),
        "an on-type search must keep the selection on the first match too: a stale \
             anchor resolves to an arbitrary position, and relative line numbers measured \
             against it renumber unchanged excerpts on every keystroke"
    );
    assert_ne!(
        selection_head(cx),
        BufferPoint::zero(),
        "the fixture is arranged so the first match does not sit at the buffer start, \
             otherwise this test cannot tell a real selection from a collapsed stale anchor"
    );

    perform_incremental_search(search_view, "needle 41", cx);
    cx.background_executor.run_until_parked();
    assert_eq!(
        selection_head(cx),
        first_match_head(cx),
        "narrowing again keeps following the first match"
    );
}

fn perform_incremental_search(
    search_view: WindowHandle<ProjectSearchView>,
    text: impl Into<Arc<str>>,
    cx: &mut TestAppContext,
) {
    search_view
        .update(cx, |search_view, window, cx| {
            search_view.query_editor.update(cx, |query_editor, cx| {
                query_editor.set_text(text, window, cx)
            });
            search_view.search(SearchMode::OnType, cx);
        })
        .unwrap();
    cx.executor()
        .advance_clock(editor::SELECTION_HIGHLIGHT_DEBOUNCE_TIMEOUT + Duration::from_millis(100));
    cx.background_executor.run_until_parked();
}

fn match_count(search: &Entity<ProjectSearch>, cx: &mut TestAppContext) -> usize {
    search.read_with(cx, |search, _| search.match_ranges.len())
}

fn match_texts(search: &Entity<ProjectSearch>, cx: &mut TestAppContext) -> Vec<String> {
    search.read_with(cx, |search, cx| {
        let snapshot = search.excerpts.read(cx).snapshot(cx);
        search
            .match_ranges
            .iter()
            .map(|range| snapshot.text_for_range(range.clone()).collect::<String>())
            .collect()
    })
}

fn matched_file_names(search: &Entity<ProjectSearch>, cx: &mut TestAppContext) -> Vec<String> {
    let mut file_names = search.read_with(cx, |search, cx| {
        search
            .excerpts
            .read(cx)
            .all_buffers_iter()
            .filter_map(|buffer| Some(buffer.read(cx).file()?.path().file_name()?.to_string()))
            .collect::<Vec<_>>()
    });
    file_names.sort();
    file_names
}

fn assert_all_highlights_match_query(
    search: &Entity<ProjectSearch>,
    query: &str,
    cx: &mut TestAppContext,
) {
    let match_texts = match_texts(search, cx);
    assert_eq!(
        match_texts.len(),
        match_count(search, cx),
        "match texts count should equal match_ranges count for query {query:?}"
    );
    for text in &match_texts {
        assert_eq!(
            text.to_uppercase(),
            query.to_uppercase(),
            "every highlighted range should match the query {query:?}"
        );
    }
}

fn reserved_gutter_digits(
    search_view: WindowHandle<ProjectSearchView>,
    cx: &mut TestAppContext,
) -> usize {
    search_view
        .read_with(cx, |search_view, cx| {
            search_view
                .results_editor
                .read(cx)
                .search_results_hold()
                .map_or(0, |hold| hold.min_line_number_digits)
        })
        .unwrap()
}

fn enable_search_on_type(cx: &mut TestAppContext) {
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .editor
                    .search
                    .get_or_insert_default()
                    .search_on_type = Some(true);
            });
        });
    });
}

fn active_search_view(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<ProjectSearchView> {
    cx.read(|cx| {
        workspace
            .read(cx)
            .active_pane()
            .read(cx)
            .active_item()
            .and_then(|item| item.downcast::<ProjectSearchView>())
    })
    .expect("Search view expected to appear after new search event trigger")
}

struct SearchBarTest {
    project: Entity<Project>,
    window: WindowHandle<MultiWorkspace>,
    search_bar: Entity<ProjectSearchBar>,
    search_view: Entity<ProjectSearchView>,
    cx: VisualTestContext,
}

async fn setup_search_bar_test(files: serde_json::Value, cx: &mut TestAppContext) -> SearchBarTest {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/dir"), files).await;
    let project = Project::test(fs, [path!("/dir").as_ref()], cx).await;
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let search_bar = window.build_entity(&mut cx, |_, _| ProjectSearchBar::new());
    workspace.update_in(&mut cx, {
        let search_bar = search_bar.clone();
        |workspace, window, cx| {
            workspace.panes()[0].update(cx, |pane, cx| {
                pane.toolbar()
                    .update(cx, |toolbar, cx| toolbar.add_item(search_bar, window, cx))
            });
            ProjectSearchView::new_search(workspace, &workspace::NewSearch, window, cx);
        }
    });
    let search_view = active_search_view(&workspace, &mut cx);
    SearchBarTest {
        project,
        window,
        search_bar,
        search_view,
        cx,
    }
}
