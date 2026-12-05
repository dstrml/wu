use buffer_diff::BufferDiff;
use db::indoc;
use editor::{HiddenUnstagedDiffHunkRenderer, PathKey};
use futures::{FutureExt as _, StreamExt as _, future::poll_fn, task::Poll};
use gpui::{MouseUpEvent, TestAppContext, UpdateGlobal, VisualTestContext, WindowHandle};
use language::{self, FakeLspAdapter, markdown_lang, rust_lang};
use pretty_assertions::assert_eq;
use project::FakeFs;
use search::{
    buffer_search,
    project_search::{self, perform_project_search},
};
use serde_json::json;
use util::{path, rel_path::rel_path};
use workspace::{MultiWorkspace, OpenOptions, OpenVisible, ToolbarItemView};

use super::*;

const SELECTED_MARKER: &str = "  <==== selected";

#[gpui::test]
async fn test_outline_fetches_survive_unrelated_updates_but_not_deactivation(
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    let project = Project::test(fs, [], cx).await;
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let panel = outline_panel(&workspace, cx);
    let [requested_id, retained_id, unknown_id] =
        [1, 2, 3].map(|id| BufferId::new(id).expect("nonzero buffer ID"));
    let (requested_sender, requested_receiver) = futures::channel::oneshot::channel::<()>();
    let (retained_sender, retained_receiver) = futures::channel::oneshot::channel::<()>();
    let (refresh_sender, refresh_receiver) = futures::channel::oneshot::channel::<()>();
    panel.update(cx, |panel, cx| {
        panel.lsp_outline_refresh_task = cx.background_spawn(async move {
            refresh_receiver
                .await
                .expect("LSP refresh should be canceled before completion");
        });
        for buffer_id in [requested_id, retained_id] {
            panel.buffers.insert(
                buffer_id,
                BufferOutlines {
                    excerpts: Vec::new(),
                    outlines: OutlineState::Outlines(Vec::new()),
                },
            );
        }
        for (buffer_id, receiver) in [
            (requested_id, requested_receiver),
            (retained_id, retained_receiver),
        ] {
            panel.outline_fetch_tasks.insert(
                buffer_id,
                cx.background_spawn(async move {
                    receiver
                        .await
                        .expect("outline fetch should be canceled before completion");
                }),
            );
        }
        panel.invalidate_outlines(&[]);
        panel.invalidate_outlines(&[unknown_id]);
        assert_eq!(panel.outline_fetch_tasks.len(), 2);
        panel.invalidate_outlines(&[requested_id, requested_id, unknown_id]);
        assert_eq!(
            panel
                .outline_fetch_tasks
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            vec![retained_id]
        );
        assert!(matches!(
            panel.buffers[&requested_id].outlines,
            OutlineState::Invalidated(_)
        ));
        assert!(matches!(
            panel.buffers[&retained_id].outlines,
            OutlineState::Outlines(_)
        ));
    });
    cx.run_until_parked();
    assert!(requested_sender.is_canceled());
    assert!(!retained_sender.is_canceled());
    assert!(!refresh_sender.is_canceled());

    panel.update_in(cx, |panel, window, cx| {
        panel.active = true;
        panel.pinned = true;
        panel.set_active(false, window, cx);
    });
    cx.run_until_parked();
    assert!(retained_sender.is_canceled());
    assert!(refresh_sender.is_canceled());
    panel.read_with(cx, |panel, _| {
        assert!(!panel.active);
        assert!(panel.outline_fetch_tasks.is_empty());
        assert_eq!(panel.buffers.len(), 2);
    });
}

#[gpui::test(iterations = 10)]
async fn test_project_search_results_toggling(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let root = path!("/rust-analyzer");
    populate_with_test_ra_project(&fs, root).await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "param_names_for_lifetime_elision_hints";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    9
                );
            });
    });

    let all_matches = r#"rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs
          search: match config.«param_names_for_lifetime_elision_hints» {
          search: allocated_lifetimes.push(if config.«param_names_for_lifetime_elision_hints» {
          search: Some(it) if config.«param_names_for_lifetime_elision_hints» => {
          search: InlayHintsConfig { «param_names_for_lifetime_elision_hints»: true, ..TEST_CONFIG },
      inlay_hints.rs
        search: pub «param_names_for_lifetime_elision_hints»: bool,
        search: «param_names_for_lifetime_elision_hints»: self
      static_index.rs
        search: «param_names_for_lifetime_elision_hints»: false,
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#
        .to_string();

    let select_first_in_all_matches = |line_to_select: &str| {
        assert!(
            all_matches.contains(line_to_select),
            "`{line_to_select}` was not found in all matches `{all_matches}`"
        );
        all_matches.replacen(
            line_to_select,
            &format!("{line_to_select}{SELECTED_MARKER}"),
            1,
        )
    };

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches(
                "search: match config.«param_names_for_lifetime_elision_hints» {"
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_parent(&SelectParent, window, cx);
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches("fn_lifetime_fn.rs")
        );
    });
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs{SELECTED_MARKER}
      inlay_hints.rs
        search: pub «param_names_for_lifetime_elision_hints»: bool,
        search: «param_names_for_lifetime_elision_hints»: self
      static_index.rs
        search: «param_names_for_lifetime_elision_hints»: false,
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#,
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.expand_all_entries(&ExpandAllEntries, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_parent(&SelectParent, window, cx);
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches("inlay_hints/")
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_parent(&SelectParent, window, cx);
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches("ide/src/")
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"rust-analyzer/
  crates/
    ide/src/{SELECTED_MARKER}
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#,
            )
        );
    });
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches("ide/src/")
        );
    });
}

#[gpui::test(iterations = 10)]
async fn test_item_filtering(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let root = path!("/rust-analyzer");
    populate_with_test_ra_project(&fs, root).await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "param_names_for_lifetime_elision_hints";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    9
                );
            });
    });
    let all_matches = r#"rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs
          search: match config.«param_names_for_lifetime_elision_hints» {
          search: allocated_lifetimes.push(if config.«param_names_for_lifetime_elision_hints» {
          search: Some(it) if config.«param_names_for_lifetime_elision_hints» => {
          search: InlayHintsConfig { «param_names_for_lifetime_elision_hints»: true, ..TEST_CONFIG },
      inlay_hints.rs
        search: pub «param_names_for_lifetime_elision_hints»: bool,
        search: «param_names_for_lifetime_elision_hints»: self
      static_index.rs
        search: «param_names_for_lifetime_elision_hints»: false,
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#
        .to_string();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                None,
                cx,
            ),
            all_matches,
        );
    });

    let filter_text = "a";
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.filter_editor.update(cx, |filter_editor, cx| {
            filter_editor.set_text(filter_text, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                None,
                cx,
            ),
            all_matches
                .lines()
                .skip(1) // `/rust-analyzer/` is a root entry with path `` and it will be filtered out
                .filter(|item| item.contains(filter_text))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.filter_editor.update(cx, |filter_editor, cx| {
            filter_editor.set_text("", window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                None,
                cx,
            ),
            all_matches,
        );
    });
}

#[gpui::test(iterations = 10)]
async fn test_item_opening(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let root = path!("/rust-analyzer");
    populate_with_test_ra_project(&fs, root).await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "param_names_for_lifetime_elision_hints";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    9
                );
            });
    });
    let all_matches = r#"rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs
          search: match config.«param_names_for_lifetime_elision_hints» {
          search: allocated_lifetimes.push(if config.«param_names_for_lifetime_elision_hints» {
          search: Some(it) if config.«param_names_for_lifetime_elision_hints» => {
          search: InlayHintsConfig { «param_names_for_lifetime_elision_hints»: true, ..TEST_CONFIG },
      inlay_hints.rs
        search: pub «param_names_for_lifetime_elision_hints»: bool,
        search: «param_names_for_lifetime_elision_hints»: self
      static_index.rs
        search: «param_names_for_lifetime_elision_hints»: false,
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#
        .to_string();
    let select_first_in_all_matches = |line_to_select: &str| {
        assert!(
            all_matches.contains(line_to_select),
            "`{line_to_select}` was not found in all matches `{all_matches}`"
        );
        all_matches.replacen(
            line_to_select,
            &format!("{line_to_select}{SELECTED_MARKER}"),
            1,
        )
    };
    let clear_outline_metadata = |input: &str| {
        input
            .replace("search: ", "")
            .replace("«", "")
            .replace("»", "")
    };

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    let active_editor = outline_panel.read_with(cx, |outline_panel, _| {
        outline_panel
            .active_editor()
            .expect("should have an active editor open")
    });
    let initial_outline_selection =
        "search: match config.«param_names_for_lifetime_elision_hints» {";
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches(initial_outline_selection)
        );
        assert_eq!(
            selected_row_text(&active_editor, cx),
            clear_outline_metadata(initial_outline_selection),
            "Should place the initial editor selection on the corresponding search result"
        );

        outline_panel.select_next(&SelectNext, window, cx);
        outline_panel.select_next(&SelectNext, window, cx);
    });

    let navigated_outline_selection =
        "search: Some(it) if config.«param_names_for_lifetime_elision_hints» => {";
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches(navigated_outline_selection)
        );
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    outline_panel.update(cx, |_, cx| {
        assert_eq!(
            selected_row_text(&active_editor, cx),
            clear_outline_metadata(navigated_outline_selection),
            "Should still have the initial caret position after SelectNext calls"
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.open_selected_entry(&OpenSelectedEntry, window, cx);
    });
    outline_panel.update(cx, |_outline_panel, cx| {
        assert_eq!(
            selected_row_text(&active_editor, cx),
            clear_outline_metadata(navigated_outline_selection),
            "After opening, should move the caret to the opened outline entry's position"
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_next(&SelectNext, window, cx);
    });
    let next_navigated_outline_selection = "search: InlayHintsConfig { «param_names_for_lifetime_elision_hints»: true, ..TEST_CONFIG },";
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches(next_navigated_outline_selection)
        );
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    outline_panel.update(cx, |_outline_panel, cx| {
        assert_eq!(
            selected_row_text(&active_editor, cx),
            clear_outline_metadata(next_navigated_outline_selection),
            "Should again preserve the selection after another SelectNext call"
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.open_excerpts(&editor::actions::OpenExcerpts, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    let new_active_editor = outline_panel.read_with(cx, |outline_panel, _| {
        outline_panel
            .active_editor()
            .expect("should have an active editor open")
    });
    outline_panel.update(cx, |outline_panel, cx| {
        assert_ne!(
            active_editor, new_active_editor,
            "After opening an excerpt, new editor should be open"
        );
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            "outline: pub(super) fn hints
outline: fn hints_lifetimes_named  <==== selected"
        );
        assert_eq!(
            selected_row_text(&new_active_editor, cx),
            clear_outline_metadata(next_navigated_outline_selection),
            "When opening the excerpt, should navigate to the place corresponding the outline entry"
        );
    });
}

#[gpui::test]
async fn test_multiple_worktrees(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "one": {
                "a.txt": "aaa aaa"
            },
            "two": {
                "b.txt": "a aaa"
            }

        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root/one"))], cx).await;
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let items = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_paths(
                vec![PathBuf::from(path!("/root/two"))],
                OpenOptions {
                    visible: Some(OpenVisible::OnlyDirectories),
                    ..Default::default()
                },
                None,
                window,
                cx,
            )
        })
        .await;
    assert_eq!(items.len(), 1, "Were opening another worktree directory");
    assert!(
        items[0].is_none(),
        "Directory should be opened successfully"
    );

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "aaa";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    3
                );
            });
    });

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"one/
  a.txt
    search: «aaa» aaa  <==== selected
    search: aaa «aaa»
two/
  b.txt
    search: a «aaa»"#,
            ),
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_previous(&SelectPrevious, window, cx);
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"one/
  a.txt  <==== selected
two/
  b.txt
    search: a «aaa»"#,
            ),
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_next(&SelectNext, window, cx);
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"one/
  a.txt
two/  <==== selected"#,
            ),
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"one/
  a.txt
two/  <==== selected
  b.txt
    search: a «aaa»"#,
            )
        );
    });
}

#[gpui::test]
async fn test_file_order_matches_diff_multibuffer(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "crates": { "ide": {
                "asdsads": "new file",
                "src": {
                    "interpret.rs": "fn interpret() {}",
                    "join_lines.rs": "fn join_lines() {}"
                }
            } }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let added = open_buffer(&project, path!("/root/crates/ide/asdsads"), cx).await;
    let deleted = open_buffer(&project, path!("/root/crates/ide/src/join_lines.rs"), cx).await;
    let modified = open_buffer(&project, path!("/root/crates/ide/src/interpret.rs"), cx).await;
    fs.remove_file(
        Path::new(path!("/root/crates/ide/src/join_lines.rs")),
        project::RemoveOptions::default(),
    )
    .await
    .expect("file deletion should succeed");
    deleted.update(cx, |buffer, cx| {
        buffer.edit(
            [(language::Point::default()..buffer.max_point(), "")],
            None,
            cx,
        );
    });
    let editor = add_diff_editor(
        &workspace,
        &project,
        &[
            (&modified, "old interpret"),
            (&deleted, "fn join_lines() {}"),
            (&added, ""),
        ],
        cx,
    );
    set_buffer_order(&editor, &[&modified, &deleted, &added], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .focus_panel::<OutlinePanel>(window, cx)
            .expect("outline panel should be installed");
    });
    select_file(
        &outline_panel,
        modified.read_with(cx, |buffer, _| buffer.remote_id()),
        cx,
    );
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  crates/ide/
                    src/
                      interpret.rs  <==== selected
                      ~~join_lines.rs~~
                    asdsads"
        ),
        cx,
    );
    set_buffer_order(&editor, &[&added, &deleted, &modified], cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  crates/ide/
                    asdsads
                    src/
                      ~~join_lines.rs~~
                      interpret.rs  <==== selected"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_file_order_preserves_interleaved_directory_sections(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/one"),
        json!({ "é": { "子": { "first.txt": "first", "second.txt": "second" } } }),
    )
    .await;
    fs.insert_tree(path!("/two"), json!({ "other.txt": "other" }))
        .await;
    let project = Project::test(
        fs.clone(),
        [Path::new(path!("/one")), Path::new(path!("/two"))],
        cx,
    )
    .await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let first = open_buffer(&project, path!("/one/é/子/first.txt"), cx).await;
    let second = open_buffer(&project, path!("/one/é/子/second.txt"), cx).await;
    let other = open_buffer(&project, path!("/two/other.txt"), cx).await;
    let untitled = project.update(cx, |project, cx| {
        project.create_local_buffer("untitled", None, true, cx)
    });
    fs.remove_dir(
        Path::new(path!("/one/é")),
        project::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        },
    )
    .await
    .expect("ancestor deletion should succeed");
    fs.insert_file(path!("/one/é"), b"replacement".to_vec())
        .await;
    let replacement = open_buffer(&project, path!("/one/é"), cx).await;
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[
            (&first, Vec::new()),
            (&second, Vec::new()),
            (&other, Vec::new()),
            (&untitled, Vec::new()),
            (&replacement, Vec::new()),
        ],
        cx,
    );
    set_buffer_order(
        &editor,
        &[&second, &other, &untitled, &first, &replacement],
        cx,
    );
    select_file(
        &outline_panel,
        first.read_with(cx, |buffer, _| buffer.remote_id()),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_parent(&SelectParent, window, cx);
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/子/
                    ~~second.txt~~
                two/
                  other.txt
                external: untitled
                one/
                  é/子/  <==== selected
                    ~~first.txt~~
                  é"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/子/
                two/
                  other.txt
                external: untitled
                one/
                  é/子/  <==== selected
                  é"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/子/
                    ~~second.txt~~
                two/
                  other.txt
                external: untitled
                one/
                  é/子/  <==== selected
                    ~~first.txt~~
                  é"
        ),
        cx,
    );
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(false);
    });
    wait_for_outline_tasks(&outline_panel, cx).await;
    select_file(
        &outline_panel,
        first.read_with(cx, |buffer, _| buffer.remote_id()),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_parent(&SelectParent, window, cx);
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/
                    子/
                      ~~second.txt~~
                two/
                  other.txt
                external: untitled
                one/
                  é/
                    子/  <==== selected
                      ~~first.txt~~
                  é"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_directory_selection_survives_buffer_reordering(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({ "dir": { "sub": { "a.txt": "a", "b.txt": "b" } }, "z.txt": "z" }),
    )
    .await;
    let project = Project::test(fs, [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let buffer_a = open_buffer(&project, path!("/root/dir/sub/a.txt"), cx).await;
    let buffer_b = open_buffer(&project, path!("/root/dir/sub/b.txt"), cx).await;
    let buffer_z = open_buffer(&project, path!("/root/z.txt"), cx).await;
    let worktree_id = buffer_a.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[
            (&buffer_a, Vec::new()),
            (&buffer_b, Vec::new()),
            (&buffer_z, Vec::new()),
        ],
        cx,
    );
    set_buffer_order(&editor, &[&buffer_b, &buffer_a, &buffer_z], cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .focus_panel::<OutlinePanel>(window, cx)
            .expect("outline panel should be installed");
    });
    select_directory(&outline_panel, worktree_id, rel_path("dir/sub"), cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/sub/  <==== selected
                    b.txt
                    a.txt
                  z.txt"
        ),
        cx,
    );
    set_buffer_order(&editor, &[&buffer_a, &buffer_b, &buffer_z], cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/sub/  <==== selected
                    a.txt
                    b.txt
                  z.txt"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_next(&SelectNext, window, cx);
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/sub/
                    a.txt  <==== selected
                    b.txt
                  z.txt"
        ),
        cx,
    );
    select_directory(&outline_panel, worktree_id, rel_path("dir/sub"), cx);
    rename_buffer(&project, &buffer_a, rel_path("a.txt"), cx).await;
    set_buffer_order(&editor, &[&buffer_a, &buffer_b, &buffer_z], cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a.txt
                  dir/sub/  <==== selected
                    b.txt
                  z.txt"
        ),
        cx,
    );
    rename_buffer(&project, &buffer_a, rel_path("dir/sub/a.txt"), cx).await;
    set_buffer_order(&editor, &[&buffer_a, &buffer_b, &buffer_z], cx);
    let buffer_a_id = buffer_a.read_with(cx, |buffer, _| buffer.remote_id());
    editor.update(cx, |editor, cx| {
        editor.buffer().update(cx, |multibuffer, cx| {
            multibuffer.remove_excerpts_for_buffer(buffer_a_id, cx);
        });
    });
    set_buffer_order(&editor, &[&buffer_b, &buffer_z], cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/sub/  <==== selected
                    b.txt
                  z.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_selected_file_survives_rename_and_deletion(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/root"), json!({ "a.txt": "a", "z.txt": "z" }))
        .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let buffer_a = open_buffer(&project, path!("/root/a.txt"), cx).await;
    let buffer_z = open_buffer(&project, path!("/root/z.txt"), cx).await;
    let buffer_id = buffer_a.read_with(cx, |buffer, _| buffer.remote_id());
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_a, Vec::new()), (&buffer_z, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    workspace.update_in(cx, |workspace, window, cx| {
        workspace
            .focus_panel::<OutlinePanel>(window, cx)
            .expect("outline panel should be installed");
    });
    select_file(&outline_panel, buffer_id, cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a.txt  <==== selected
                  z.txt"
        ),
        cx,
    );

    fs.rename(
        Path::new(path!("/root/a.txt")),
        Path::new(path!("/root/b.txt")),
        project::RenameOptions::default(),
    )
    .await
    .expect("file rename should succeed");
    flush_outline_tasks(cx);
    buffer_a.read_with(cx, |buffer, _| {
        assert_eq!(
            File::from_dyn(buffer.file())
                .expect("buffer should retain its file")
                .path
                .as_ref(),
            rel_path("b.txt"),
        );
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  b.txt  <==== selected
                  z.txt"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        assert!(panel.focus_handle.is_focused(window));
        match &panel.selected_entry {
            SelectedEntry::Valid(PanelEntry::Fs(FsEntry::File(file)), _) => {
                assert_eq!(
                    (file.buffer_id, file.entry.path.as_ref()),
                    (buffer_id, rel_path("b.txt"))
                );
            }
            selected => {
                panic!("expected the renamed file to remain selected, got {selected:?}")
            }
        }
        panel.select_next(&SelectNext, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  b.txt
                  z.txt  <==== selected"
        ),
        cx,
    );

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_previous(&SelectPrevious, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  b.txt  <==== selected
                  z.txt"
        ),
        cx,
    );
    fs.remove_file(
        Path::new(path!("/root/b.txt")),
        project::RemoveOptions::default(),
    )
    .await
    .expect("renamed file deletion should succeed");
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  ~~b.txt~~  <==== selected
                  z.txt"
        ),
        cx,
    );
    outline_panel.read_with(cx, |panel, _| match &panel.selected_entry {
        SelectedEntry::Valid(PanelEntry::Fs(FsEntry::File(file)), _) => {
            assert_eq!(
                (file.buffer_id, file.entry.path.as_ref()),
                (buffer_id, rel_path("b.txt"))
            );
            assert!(file.is_deleted);
        }
        selected => panic!("expected the deleted file to remain selected, got {selected:?}"),
    });
}

#[gpui::test]
async fn test_directory_state_prunes_paths_after_repeated_renames(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({ "d0": { "file.txt": "retained buffer" }, "z.txt": "z" }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let buffer = open_buffer(&project, path!("/root/d0/file.txt"), cx).await;
    let buffer_z = open_buffer(&project, path!("/root/z.txt"), cx).await;
    let (buffer_id, worktree_id) = buffer.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should have a file");
        (buffer.remote_id(), file.worktree.read(cx).id())
    });
    let buffer_z_id = buffer_z.read_with(cx, |buffer, _| buffer.remote_id());
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer, Vec::new()), (&buffer_z, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    select_file(&outline_panel, buffer_z_id, cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  d0/
                    file.txt
                  z.txt  <==== selected"
        ),
        cx,
    );
    assert_directory_paths(&outline_panel, worktree_id, &["", "d0"], &[], cx);

    for (previous, next) in [("d0", "d1"), ("d1", "d2"), ("d2", "d3"), ("d3", "d4")] {
        select_directory(&outline_panel, worktree_id, rel_path(previous), cx);
        outline_panel.update_in(cx, |panel, window, cx| {
            panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
        });
        flush_outline_tasks(cx);
        select_file(&outline_panel, buffer_z_id, cx);
        assert_tree(
            &outline_panel,
            &project,
            &format!(
                indoc!(
                    "
                        root/
                          {previous}/
                          z.txt  <==== selected"
                ),
                previous = previous,
            ),
            cx,
        );
        assert_directory_paths(
            &outline_panel,
            worktree_id,
            &["", previous],
            &[previous],
            cx,
        );

        let next_directory = Path::new(path!("/root")).join(next);
        fs.create_dir(&next_directory)
            .await
            .expect("destination directory should be created");
        let entry_id = buffer.read_with(cx, |buffer, _| {
            File::from_dyn(buffer.file())
                .and_then(|file| file.project_entry_id())
                .expect("file should have a worktree entry")
        });
        project
            .update(cx, |project, cx| {
                project.rename_entry(
                    entry_id,
                    ProjectPath {
                        worktree_id,
                        path: Arc::from(rel_path(&format!("{next}/file.txt"))),
                    },
                    cx,
                )
            })
            .await
            .expect("file rename should succeed");
        cx.run_until_parked();
        project
            .update(cx, |project, cx| project.git_scans_complete(cx))
            .await;
        flush_outline_tasks(cx);
        buffer.read_with(cx, |buffer, _| {
            let file = File::from_dyn(buffer.file()).expect("buffer should retain its file");
            assert_eq!(buffer.remote_id(), buffer_id);
            assert_eq!(file.path.as_ref(), rel_path(&format!("{next}/file.txt")));
        });
        assert_tree(
            &outline_panel,
            &project,
            &format!(
                indoc!(
                    "
                        root/
                          {next}/
                            file.txt
                          z.txt  <==== selected"
                ),
                next = next,
            ),
            cx,
        );
        assert_directory_paths(&outline_panel, worktree_id, &["", next], &[], cx);
    }
}

#[gpui::test]
async fn test_ignored_directory_expansion_does_not_scan_worktree(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            ".gitignore": "ignored\n",
            "ignored": {
                "a": { "deep": { "open.txt": "first\n" } },
                "b": { "open.txt": "second\n" },
                "c": { "unopened.txt": "unopened\n" }
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let buffer_a = open_buffer(&project, path!("/root/ignored/a/deep/open.txt"), cx).await;
    let buffer_b = open_buffer(&project, path!("/root/ignored/b/open.txt"), cx).await;
    let worktree = buffer_a.read_with(cx, |buffer, _| {
        File::from_dyn(buffer.file()).unwrap().worktree.clone()
    });
    let worktree_id = worktree.read_with(cx, |worktree, _| worktree.id());
    let buffer_a_id = buffer_a.read_with(cx, |buffer, _| buffer.remote_id());
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_a, Vec::new()), (&buffer_b, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;
    let scan_id = worktree.read_with(cx, |worktree, _| worktree.scan_id());
    let read_dir_calls = fs.read_dir_call_count();
    let metadata_calls = fs.metadata_call_count();

    for auto_fold_dirs in [false, true] {
        update_outline_panel_settings(cx, |settings| {
            settings.auto_fold_dirs = Some(auto_fold_dirs);
        });
        wait_for_outline_tasks(&outline_panel, cx).await;
        let expanded_tree = if auto_fold_dirs {
            indoc!(
                "
                    root/
                      ignored/
                        a/deep/  <==== selected
                          open.txt
                        b/
                          open.txt"
            )
        } else {
            indoc!(
                "
                    root/
                      ignored/
                        a/
                          deep/  <==== selected
                            open.txt
                        b/
                          open.txt"
            )
        };
        select_directory(&outline_panel, worktree_id, rel_path("ignored/a/deep"), cx);
        for keyboard in [true, false] {
            outline_panel.update_in(cx, |panel, window, cx| {
                if keyboard {
                    panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
                } else {
                    let entry = panel.selected_entry().unwrap().clone();
                    panel.toggle_expanded(&entry, window, cx);
                }
            });
            wait_for_outline_tasks(&outline_panel, cx).await;
            assert!(editor.read_with(cx, |editor, cx| editor.is_buffer_folded(buffer_a_id, cx)));
            outline_panel.update_in(cx, |panel, window, cx| {
                if keyboard {
                    panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
                } else {
                    let entry = panel.selected_entry().unwrap().clone();
                    panel.toggle_expanded(&entry, window, cx);
                }
            });
            wait_for_outline_tasks(&outline_panel, cx).await;
            assert!(!editor.read_with(cx, |editor, cx| editor.is_buffer_folded(buffer_a_id, cx)));
            assert_tree(&outline_panel, &project, expanded_tree, cx);
            assert_eq!(
                worktree.read_with(cx, |worktree, _| worktree.scan_id()),
                scan_id
            );
            assert_eq!(fs.read_dir_call_count(), read_dir_calls);
            assert_eq!(fs.metadata_call_count(), metadata_calls);
        }

        outline_panel.update_in(cx, |panel, window, cx| {
            panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
        });
        wait_for_outline_tasks(&outline_panel, cx).await;
        select_in_buffer(&editor, buffer_a_id, cx);
        wait_for_outline_tasks(&outline_panel, cx).await;
        let revealed_tree = if auto_fold_dirs {
            indoc!(
                "
                    root/
                      ignored/
                        a/deep/
                          open.txt  <==== selected
                        b/
                          open.txt"
            )
        } else {
            indoc!(
                "
                    root/
                      ignored/
                        a/
                          deep/
                            open.txt  <==== selected
                        b/
                          open.txt"
            )
        };
        assert_tree(&outline_panel, &project, revealed_tree, cx);
        assert_eq!(
            worktree.read_with(cx, |worktree, _| worktree.scan_id()),
            scan_id
        );
        assert_eq!(fs.read_dir_call_count(), read_dir_calls);
        assert_eq!(fs.metadata_call_count(), metadata_calls);
        worktree.read_with(cx, |worktree, _| {
            assert_eq!(
                worktree
                    .entry_for_path(rel_path("ignored/c"))
                    .map(|entry| entry.kind),
                Some(worktree::EntryKind::UnloadedDir),
            );
            assert_eq!(
                worktree.entry_for_path(rel_path("ignored/c/unopened.txt")),
                None
            );
        });
        outline_panel.read_with(cx, |panel, _| {
            assert_eq!(
                panel
                    .fs_entries
                    .iter()
                    .map(|entry| match entry {
                        FsEntry::Directory(directory) =>
                            (directory.entry.path.as_ref(), directory.entry.is_ignored),
                        FsEntry::File(file) => (file.entry.path.as_ref(), file.entry.is_ignored),
                        FsEntry::ExternalFile(_) =>
                            panic!("indexed ignored files should not be external"),
                    })
                    .collect::<Vec<_>>(),
                vec![
                    (rel_path(""), false),
                    (rel_path("ignored"), true),
                    (rel_path("ignored/a"), true),
                    (rel_path("ignored/a/deep"), true),
                    (rel_path("ignored/a/deep/open.txt"), true),
                    (rel_path("ignored/b"), true),
                    (rel_path("ignored/b/open.txt"), true),
                ],
            );
        });
    }
}

#[gpui::test]
async fn test_selected_folded_directory_survives_git_metadata_changes(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            ".git": {},
            "a": { "b": { "file.txt": "modified\n" } },
            "z.txt": "unchanged\n"
        }),
    )
    .await;
    let base_contents = [
        ("a/b/file.txt", "base\n".to_string()),
        ("z.txt", "unchanged\n".to_string()),
    ];
    let dot_git = Path::new(path!("/root/.git"));
    fs.set_head_for_repo(dot_git, &base_contents, "deadbeef");
    fs.set_index_for_repo(dot_git, &base_contents);
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
        settings.multi_buffer_hide_symbols = Some(true);
    });
    let buffer = open_buffer(&project, path!("/root/a/b/file.txt"), cx).await;
    let buffer_z = open_buffer(&project, path!("/root/z.txt"), cx).await;
    let worktree_id = buffer.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer, Vec::new()), (&buffer_z, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    select_directory(&outline_panel, worktree_id, rel_path("a/b"), cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/  <==== selected
                    file.txt
                  z.txt"
        ),
        cx,
    );
    let metadata_before = outline_panel.read_with(cx, |panel, _| {
        let Some(PanelEntry::FoldedDirs(group)) = panel.selected_entry() else {
            panic!("folded directory should be selected");
        };
        assert_eq!(
            group
                .entries
                .iter()
                .map(|entry| (
                    entry.path.as_ref(),
                    entry.git_summary.worktree.modified,
                    entry.is_ignored
                ))
                .collect::<Vec<_>>(),
            vec![(rel_path("a"), 1, false), (rel_path("a/b"), 1, false)],
        );
        group
            .entries
            .iter()
            .map(|entry| entry.git_summary)
            .collect::<Vec<_>>()
    });

    fs.remove_dir(
        Path::new(path!("/root/a")),
        project::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        },
    )
    .await
    .expect("ancestor deletion should succeed");
    cx.run_until_parked();
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    flush_outline_tasks(cx);
    buffer.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should retain its file");
        assert_eq!(file.disk_state, DiskState::Deleted);
        assert_eq!(
            file.worktree
                .read(cx)
                .entry_for_path(rel_path("a"))
                .map(|entry| entry.kind),
            None
        );
    });
    let metadata_after = outline_panel.read_with(cx, |panel, _| {
        let group = panel
            .cached_entries
            .iter()
            .find_map(|cached| match &cached.entry {
                PanelEntry::FoldedDirs(group)
                    if group.worktree_id == worktree_id
                        && group
                            .entries
                            .last()
                            .is_some_and(|entry| entry.path.as_ref() == rel_path("a/b")) =>
                {
                    Some(group)
                }
                _ => None,
            })
            .expect("folded directory should retain its row");
        assert_eq!(
            group
                .entries
                .iter()
                .map(|entry| entry.path.as_ref())
                .collect::<Vec<_>>(),
            vec![rel_path("a"), rel_path("a/b")],
        );
        group
            .entries
            .iter()
            .map(|entry| entry.git_summary)
            .collect::<Vec<_>>()
    });
    assert_ne!(metadata_before, metadata_after);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/  <==== selected
                    ~~file.txt~~
                  z.txt"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_next(&SelectNext, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/
                    ~~file.txt~~  <==== selected
                  z.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_deleted_file_nests_under_existing_parent(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "dir": {
                "a.txt": "hello world",
                "b.txt": "hello there",
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let buffer_a = open_buffer(&project, path!("/root/dir/a.txt"), cx).await;
    let buffer_b = open_buffer(&project, path!("/root/dir/b.txt"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_a, Vec::new()), (&buffer_b, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    a.txt
                    b.txt"
        ),
        cx,
    );

    fs.remove_file(Path::new(path!("/root/dir/a.txt")), Default::default())
        .await
        .unwrap();
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    ~~a.txt~~
                    b.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_directory_collapse_survives_ancestor_changes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "keep.txt": "hello there",
            "dir": { "sub": { "a.txt": "hello world" } }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(false);
    });

    let buffer_keep = open_buffer(&project, path!("/root/keep.txt"), cx).await;
    let buffer_a = open_buffer(&project, path!("/root/dir/sub/a.txt"), cx).await;
    let worktree_id = buffer_a.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_keep, Vec::new()), (&buffer_a, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    sub/
                      a.txt
                  keep.txt"
        ),
        cx,
    );

    fs.remove_file(
        Path::new(path!("/root/dir/sub/a.txt")),
        project::RemoveOptions::default(),
    )
    .await
    .expect("file deletion should succeed");
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    sub/
                      ~~a.txt~~
                  keep.txt"
        ),
        cx,
    );

    select_directory(&outline_panel, worktree_id, rel_path("dir"), cx);
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected
                  keep.txt"
        ),
        cx,
    );

    fs.remove_dir(
        Path::new(path!("/root/dir")),
        project::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        },
    )
    .await
    .expect("ancestor deletion should succeed");
    flush_outline_tasks(cx);
    buffer_a.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should retain its file");
        assert_eq!(file.disk_state, DiskState::Deleted);
        assert_eq!(
            file.worktree
                .read(cx)
                .entry_for_path(rel_path("dir"))
                .map(|entry| entry.kind),
            None,
        );
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected
                  keep.txt"
        ),
        cx,
    );

    fs.create_dir(Path::new(path!("/root/dir/sub")))
        .await
        .expect("ancestor recreation should succeed");
    flush_outline_tasks(cx);
    buffer_a.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should retain its file");
        assert_eq!(
            file.worktree
                .read(cx)
                .entry_for_path(rel_path("dir/sub"))
                .map(|entry| entry.is_dir()),
            Some(true),
        );
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected
                  keep.txt"
        ),
        cx,
    );

    fs.insert_file(path!("/root/dir/sub/a.txt"), b"hello world".to_vec())
        .await;
    flush_outline_tasks(cx);
    buffer_a.read_with(cx, |buffer, _| {
        let file = File::from_dyn(buffer.file()).expect("buffer should retain its file");
        assert!(matches!(file.disk_state, DiskState::Present { .. }));
    });
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected
                  keep.txt"
        ),
        cx,
    );

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected
                    sub/
                      a.txt
                  keep.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_only_deleted_files_in_multiple_worktrees(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "one": { "é": { "子": { "a.txt": "one" } } },
            "two": { "é": { "子": { "a.txt": "two" } } }
        }),
    )
    .await;
    let project = Project::test(
        fs.clone(),
        [Path::new(path!("/root/one")), Path::new(path!("/root/two"))],
        cx,
    )
    .await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(false);
    });

    let buffer_one = open_buffer(&project, path!("/root/one/é/子/a.txt"), cx).await;
    let buffer_two = open_buffer(&project, path!("/root/two/é/子/a.txt"), cx).await;
    let worktree_one = buffer_one.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_two, Vec::new()), (&buffer_one, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/
                    子/
                      a.txt
                two/
                  é/
                    子/
                      a.txt"
        ),
        cx,
    );

    for path in [path!("/root/one/é"), path!("/root/two/é")] {
        fs.remove_dir(
            Path::new(path),
            project::RemoveOptions {
                recursive: true,
                ignore_if_not_exists: false,
            },
        )
        .await
        .expect("directory deletion should succeed");
    }
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/
                    子/
                      ~~a.txt~~
                two/
                  é/
                    子/
                      ~~a.txt~~"
        ),
        cx,
    );

    select_directory(&outline_panel, worktree_one, rel_path("é"), cx);
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/  <==== selected
                two/
                  é/
                    子/
                      ~~a.txt~~"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                one/
                  é/  <==== selected
                    子/
                      ~~a.txt~~
                two/
                  é/
                    子/
                      ~~a.txt~~"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_untitled_buffer_still_external(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/root"), json!({ "existing.txt": "hello" }))
        .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let untitled_buffer = project.update(cx, |project, cx| {
        project.create_local_buffer("untitled content", None, true, cx)
    });
    add_multi_buffer_editor(&workspace, &project, &[(&untitled_buffer, Vec::new())], cx);
    flush_outline_tasks(cx);

    assert_tree(&outline_panel, &project, "external: untitled", cx);
}

#[gpui::test]
async fn test_auto_reveal_expands_ancestor_of_deleted_file(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "dir": {
                "a.rs": indoc!(
                    "
                        pub fn foo() {
                            let x = 1;
                        }
                        "
                ),
                "b.rs": "pub fn bar() {}\n",
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let buffer_a = open_buffer(&project, path!("/root/dir/a.rs"), cx).await;
    let buffer_b = open_buffer(&project, path!("/root/dir/b.rs"), cx).await;
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_a, Vec::new()), (&buffer_b, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);

    fs.remove_file(
        Path::new(path!("/root/dir/a.rs")),
        project::RemoveOptions::default(),
    )
    .await
    .unwrap();
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    ~~a.rs~~
                        outline: pub fn foo  <==== selected
                    b.rs
                        outline: pub fn bar"
        ),
        cx,
    );

    let buffer_a_id = buffer_a.read_with(cx, |buffer, _cx| buffer.remote_id());
    let buffer_b_id = buffer_b.read_with(cx, |buffer, _cx| buffer.remote_id());
    select_in_buffer(&editor, buffer_b_id, cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    ~~a.rs~~
                        outline: pub fn foo
                    b.rs
                        outline: pub fn bar  <==== selected"
        ),
        cx,
    );

    let worktree_id = buffer_a.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    select_directory(&outline_panel, worktree_id, rel_path("dir"), cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/  <==== selected"
        ),
        cx,
    );

    select_in_buffer(&editor, buffer_a_id, cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    ~~a.rs~~  <==== selected
                    b.rs"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_open_deleted_file_entry_navigates_editor(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "dir": {
                "a.txt": "hello world",
                "b.txt": "hello there",
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let buffer_a = open_buffer(&project, path!("/root/dir/a.txt"), cx).await;
    let buffer_b = open_buffer(&project, path!("/root/dir/b.txt"), cx).await;
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_a, Vec::new()), (&buffer_b, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);

    let buffer_b_id = buffer_b.read_with(cx, |buffer, _cx| buffer.remote_id());
    select_in_buffer(&editor, buffer_b_id, cx);

    fs.remove_file(Path::new(path!("/root/dir/a.txt")), Default::default())
        .await
        .unwrap();
    flush_outline_tasks(cx);

    let deleted_row = outline_panel.read_with(cx, |outline_panel, _cx| {
        outline_panel
            .cached_entries
            .iter()
            .find_map(|cached_entry| match &cached_entry.entry {
                PanelEntry::Fs(FsEntry::File(file))
                    if file.entry.path.as_ref() == rel_path("dir/a.txt") =>
                {
                    Some(cached_entry.entry.clone())
                }
                _ => None,
            })
            .expect("the deleted file should have a row")
    });
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_entry(deleted_row, true, window, cx);
    });
    editor.update_in(cx, |editor, window, cx| {
        assert!(
            !editor.focus_handle(cx).is_focused(window),
            "sanity check: selecting a row focuses the panel, not the editor"
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.open_selected_entry(&OpenSelectedEntry, window, cx);
    });
    cx.run_until_parked();

    let buffer_a_id = buffer_a.read_with(cx, |buffer, _cx| buffer.remote_id());
    editor.update_in(cx, |editor, window, cx| {
        assert_eq!(
            editor
                .scroll_manager
                .shared_scroll_anchor(cx)
                .scroll_anchor
                .anchor
                .buffer_id(),
            Some(buffer_a_id),
            "opening the deleted file's row should scroll the editor to its excerpt"
        );
        assert!(editor.focus_handle(cx).is_focused(window));
    });

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  dir/
                    ~~a.txt~~  <==== selected
                    b.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_buffer_for_nonexistent_path_not_treated_as_deleted(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(path!("/root"), json!({ "existing.txt": "hello" }))
        .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let new_buffer = project
        .update(cx, |project, cx| {
            let path = project
                .find_project_path(path!("/root/missing_dir/new.txt"), cx)
                .expect("path inside the worktree should resolve");
            project.open_buffer(path, cx)
        })
        .await
        .unwrap();
    new_buffer.read_with(cx, |buffer, _cx| {
        assert_eq!(
            buffer.file().map(|file| file.disk_state()),
            Some(language::DiskState::New),
            "sanity check: a buffer opened on a nonexistent path should be DiskState::New"
        );
    });
    add_multi_buffer_editor(&workspace, &project, &[(&new_buffer, Vec::new())], cx);
    flush_outline_tasks(cx);

    assert_tree(&outline_panel, &project, "external: new.txt", cx);
}

#[gpui::test]
async fn test_deleted_file_ancestor_replaced_by_file(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "éx": "hello there",
            "é": {
                "a.rs": indoc!(
                    "
                        pub fn foo() {
                            let x = 1;
                        }
                        "
                )
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(false);
    });

    let buffer_keep = open_buffer(&project, path!("/root/éx"), cx).await;
    let buffer_a = open_buffer(&project, path!("/root/é/a.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_keep, Vec::new()), (&buffer_a, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);

    fs.remove_dir(
        Path::new(path!("/root/é")),
        project::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        },
    )
    .await
    .unwrap();
    fs.insert_file(path!("/root/é"), b"not a directory anymore".to_vec())
        .await;
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  é/
                    ~~a.rs~~
                        outline: pub fn foo  <==== selected
                  éx"
        ),
        cx,
    );

    let buffer_replacement = open_buffer(&project, path!("/root/é"), cx).await;
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[
            (&buffer_keep, Vec::new()),
            (&buffer_a, Vec::new()),
            (&buffer_replacement, Vec::new()),
        ],
        cx,
    );
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  é
                  é/
                    ~~a.rs~~
                        outline: pub fn foo
                  éx"
        ),
        cx,
    );

    let worktree_id = buffer_a.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    select_directory(&outline_panel, worktree_id, rel_path("é"), cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  é
                  é/  <==== selected
                  éx"
        ),
        cx,
    );

    let buffer_a_id = buffer_a.read_with(cx, |buffer, _cx| buffer.remote_id());
    select_in_buffer(&editor, buffer_a_id, cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  é
                  é/
                    ~~a.rs~~  <==== selected
                  éx"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_folded_directories_survive_ancestor_changes(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "keep.txt": "hello there",
            "a": {
                "b": {
                    "c": {
                        "d": {
                            "gone.txt": "hello world"
                        }
                    }
                }
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(true);
    });

    let buffer_keep = open_buffer(&project, path!("/root/keep.txt"), cx).await;
    let buffer_gone = open_buffer(&project, path!("/root/a/b/c/d/gone.txt"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_keep, Vec::new()), (&buffer_gone, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/c/d/
                    gone.txt
                  keep.txt"
        ),
        cx,
    );

    fs.remove_dir(
        Path::new(path!("/root/a/b/c")),
        project::RemoveOptions {
            recursive: true,
            ignore_if_not_exists: false,
        },
    )
    .await
    .unwrap();
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/c/d/
                    ~~gone.txt~~
                  keep.txt"
        ),
        cx,
    );
    fs.create_dir(Path::new(path!("/root/a/b/c/d")))
        .await
        .expect("ancestor recreation should succeed");
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/c/d/
                    ~~gone.txt~~
                  keep.txt"
        ),
        cx,
    );

    let deleted_file_row = outline_panel.read_with(cx, |outline_panel, _cx| {
        outline_panel
            .cached_entries
            .iter()
            .find_map(|cached_entry| match &cached_entry.entry {
                PanelEntry::Fs(FsEntry::File(file))
                    if file.entry.path.as_ref() == rel_path("a/b/c/d/gone.txt") =>
                {
                    Some(cached_entry.entry.clone())
                }
                _ => None,
            })
            .expect("the deleted file should have a row")
    });
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.select_entry(deleted_file_row, true, window, cx);
    });

    for expected in [
        indoc!(
            "
                root/
                  a/b/c/d/  <==== selected
                    ~~gone.txt~~
                  keep.txt"
        ),
        indoc!(
            "
                root/  <==== selected
                  a/b/c/d/
                    ~~gone.txt~~
                  keep.txt"
        ),
    ] {
        outline_panel.update_in(cx, |outline_panel, window, cx| {
            outline_panel.select_parent(&SelectParent, window, cx);
        });
        assert_tree(&outline_panel, &project, expected, cx);
    }

    let worktree_id = buffer_gone.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    select_directory(&outline_panel, worktree_id, rel_path("a/b/c/d"), cx);
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/c/d/  <==== selected
                  keep.txt"
        ),
        cx,
    );
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  a/b/c/d/  <==== selected
                    ~~gone.txt~~
                  keep.txt"
        ),
        cx,
    );
    for expected in [
        indoc!(
            "
                root/
                  a/b/c/d/  <==== selected
                  keep.txt"
        ),
        indoc!(
            "
                root/
                  a/b/c/d/  <==== selected
                    ~~gone.txt~~
                  keep.txt"
        ),
    ] {
        outline_panel.update_in(cx, |panel, window, cx| {
            let entry = panel
                .selected_entry()
                .expect("folded directory should be selected")
                .clone();
            panel.toggle_expanded(&entry, window, cx);
        });
        flush_outline_tasks(cx);
        assert_tree(&outline_panel, &project, expected, cx);
    }
}

#[gpui::test]
async fn test_scan_excluded_modified_file_stays_external(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.worktree.file_scan_exclusions =
                    Some(settings::SplicingVec::from(vec![
                        "**/excluded.txt".to_string(),
                    ]));
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            ".git": {},
            "keep.txt": "hello there",
            "excluded.txt": "new",
        }),
    )
    .await;
    let dot_git = Path::new(path!("/root/.git"));
    fs.set_head_for_repo(
        dot_git,
        &[
            ("keep.txt", "hello there".into()),
            ("excluded.txt", "old".into()),
        ],
        "deadbeef",
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let buffer_keep = open_buffer(&project, path!("/root/keep.txt"), cx).await;
    let buffer_excluded = open_buffer(&project, path!("/root/excluded.txt"), cx).await;
    buffer_excluded.read_with(cx, |buffer, _cx| {
        let file = File::from_dyn(buffer.file()).expect("excluded buffer should have a file");
        assert_eq!(
            file.project_entry_id(),
            None,
            "sanity check: a scan-excluded file has no worktree entry"
        );
        assert!(
            matches!(file.disk_state, language::DiskState::Present { .. }),
            "sanity check: a scan-excluded file is present on disk, got {:?}",
            file.disk_state
        );
    });

    add_diff_editor(
        &workspace,
        &project,
        &[
            (&buffer_keep, "previous contents\n"),
            (&buffer_excluded, "old\n"),
        ],
        cx,
    );
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                external: excluded.txt
                root/
                  keep.txt"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_diff_deletions_group_under_scanned_and_excluded_parents(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.worktree.file_scan_exclusions =
                    Some(settings::SplicingVec::from(vec![
                        "**/excluded".to_string(),
                        "**/missing".to_string(),
                    ]));
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            ".git": {},
            "scanned": { "keep.txt": "still here" },
            "excluded": { "keep.txt": "still here" }
        }),
    )
    .await;
    let dot_git = Path::new(path!("/root/.git"));
    fs.set_branch_name(dot_git, Some("feature"));
    fs.insert_branches(dot_git, &["main"]);
    fs.set_head_for_repo(
        dot_git,
        &[
            ("scanned/keep.txt", "still here".to_string()),
            ("excluded/keep.txt", "still here".to_string()),
        ],
        "deadbeef",
    );

    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    update_outline_panel_settings(cx, |settings| {
        settings.auto_fold_dirs = Some(false);
    });

    let buffer_scanned = open_buffer(&project, path!("/root/scanned/gone.txt"), cx).await;
    let buffer_excluded = open_buffer(&project, path!("/root/excluded/gone.txt"), cx).await;
    let buffer_missing = open_buffer(&project, path!("/root/missing/gone.txt"), cx).await;
    for buffer in [&buffer_scanned, &buffer_excluded, &buffer_missing] {
        buffer.read_with(cx, |buffer, cx| {
            let file = File::from_dyn(buffer.file()).expect("buffer should have a file");
            assert_eq!(file.disk_state, DiskState::New);
            assert_eq!(file.project_entry_id(), None);
            assert_eq!(
                project
                    .read(cx)
                    .git_store()
                    .read(cx)
                    .display_status_for_buffer_id(buffer.remote_id(), cx),
                None,
            );
        });
    }
    buffer_excluded.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should have a file");
        let worktree = file.worktree.read(cx);
        assert_eq!(
            worktree
                .entry_for_path(rel_path("excluded"))
                .map(|entry| entry.kind),
            None
        );
        assert_eq!(
            worktree
                .entry_for_path(rel_path("missing"))
                .map(|entry| entry.kind),
            None
        );
        assert_eq!(
            worktree
                .entry_for_path(rel_path("scanned"))
                .map(|entry| entry.is_dir()),
            Some(true),
        );
    });
    assert_eq!(
        fs.metadata(Path::new(path!("/root/excluded")))
            .await
            .expect("metadata should be readable")
            .map(|metadata| metadata.is_dir),
        Some(true),
    );
    assert_eq!(
        fs.metadata(Path::new(path!("/root/missing")))
            .await
            .expect("metadata should be readable")
            .map(|metadata| metadata.is_dir),
        None,
    );
    add_diff_editor(
        &workspace,
        &project,
        &[
            (&buffer_scanned, "scanned base\n"),
            (&buffer_excluded, "excluded base\n"),
            (&buffer_missing, "missing base\n"),
        ],
        cx,
    );
    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                root/
                  excluded/
                    ~~gone.txt~~
                  missing/
                    ~~gone.txt~~
                  scanned/
                    ~~gone.txt~~"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_auto_reveal_ignores_external_file_on_nonexistent_path(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/root"),
        json!({
            "dir": {
                "real.rs": "pub fn real() {}\n",
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(path!("/root"))], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (workspace, outline_panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;

    let buffer_real = open_buffer(&project, path!("/root/dir/real.rs"), cx).await;
    let buffer_new = open_buffer(&project, path!("/root/dir/never_existed.rs"), cx).await;
    buffer_new.update(cx, |buffer, cx| {
        buffer.edit(
            [(
                0..0,
                indoc!(
                    "
                    pub fn phantom() {
                        let x = 1;
                    }
                    "
                ),
            )],
            None,
            cx,
        );
    });
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_real, Vec::new()), (&buffer_new, Vec::new())],
        cx,
    );
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                external: never_existed.rs
                    outline: pub fn phantom  <==== selected
                root/
                  dir/
                    real.rs
                        outline: pub fn real"
        ),
        cx,
    );

    let worktree_id = buffer_real.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("buffer should have a file")
            .worktree
            .read(cx)
            .id()
    });
    select_directory(&outline_panel, worktree_id, rel_path("dir"), cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    flush_outline_tasks(cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                external: never_existed.rs
                    outline: pub fn phantom
                root/
                  dir/  <==== selected"
        ),
        cx,
    );

    let buffer_new_id = buffer_new.read_with(cx, |buffer, _cx| buffer.remote_id());
    select_in_buffer(&editor, buffer_new_id, cx);

    assert_tree(
        &outline_panel,
        &project,
        indoc!(
            "
                external: never_existed.rs
                    outline: pub fn phantom  <==== selected
                root/
                  dir/"
        ),
        cx,
    );
}

#[gpui::test]
async fn test_navigating_in_singleton(cx: &mut TestAppContext) {
    init_test(cx);

    let root = path!("/root");
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        root,
        json!({
            "src": {
                "lib.rs": indoc!("
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct OutlineEntryExcerpt {
    id: ExcerptId,
    buffer_id: BufferId,
    range: ExcerptRange<language::Anchor>,
}"),
            }
        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.set_active(true, window, cx)
        });
    });

    let _editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from(path!("/root/src/lib.rs")),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .expect("Failed to open Rust source file")
        .downcast::<Editor>()
        .expect("Should open an editor for Rust source file");

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_next(&SelectNext, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt  <==== selected
  outline: id
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_next(&SelectNext, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id  <==== selected
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_next(&SelectNext, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id  <==== selected
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_next(&SelectNext, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id
  outline: range  <==== selected"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_next(&SelectNext, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt  <==== selected
  outline: id
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_previous(&SelectPrevious, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id
  outline: range  <==== selected"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_previous(&SelectPrevious, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id  <==== selected
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_previous(&SelectPrevious, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id  <==== selected
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_previous(&SelectPrevious, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt  <==== selected
  outline: id
  outline: buffer_id
  outline: range"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_previous(&SelectPrevious, window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct OutlineEntryExcerpt
  outline: id
  outline: buffer_id
  outline: range  <==== selected"
            )
        );
    });
}

#[gpui::test(iterations = 10)]
async fn test_frontend_repo_structure(cx: &mut TestAppContext) {
    init_test(cx);

    let root = path!("/frontend-project");
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        root,
        json!({
            "public": {
                "lottie": {
                    "syntax-tree.json": r#"{ "something": "static" }"#
                }
            },
            "src": {
                "app": {
                    "(site)": {
                        "(about)": {
                            "jobs": {
                                "[slug]": {
                                    "page.tsx": r#"static"#
                                }
                            }
                        },
                        "(blog)": {
                            "post": {
                                "[slug]": {
                                    "page.tsx": r#"static"#
                                }
                            }
                        },
                    }
                },
                "components": {
                    "ErrorBoundary.tsx": r#"static"#,
                }
            }

        }),
    )
    .await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "static";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    4
                );
            });
    });

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}  <==== selected
  src/
    app/(site)/
      (about)/jobs/[slug]/
        page.tsx
          search: «static»
      (blog)/post/[slug]/
        page.tsx
          search: «static»
    components/
      ErrorBoundary.tsx
        search: «static»"#
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        // Move to 5th element in the list, 3 items down.
        for _ in 0..2 {
            outline_panel.select_next(&SelectNext, window, cx);
        }
        outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}
  src/
    app/(site)/  <==== selected
    components/
      ErrorBoundary.tsx
        search: «static»"#
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        // Move to the next visible non-FS entry
        for _ in 0..3 {
            outline_panel.select_next(&SelectNext, window, cx);
        }
    });
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}
  src/
    app/(site)/
    components/
      ErrorBoundary.tsx
        search: «static»  <==== selected"#
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel
            .active_editor()
            .expect("Should have an active editor")
            .update(cx, |editor, cx| {
                editor.toggle_fold(&editor::actions::ToggleFold, window, cx)
            });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}
  src/
    app/(site)/
    components/
      ErrorBoundary.tsx  <==== selected"#
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel
            .active_editor()
            .expect("Should have an active editor")
            .update(cx, |editor, cx| {
                editor.toggle_fold(&editor::actions::ToggleFold, window, cx)
            });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}
  src/
    app/(site)/
    components/
      ErrorBoundary.tsx  <==== selected
        search: «static»"#
            )
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.collapse_all_entries(&CollapseAllEntries, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(r#"frontend-project/"#)
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.expand_all_entries(&ExpandAllEntries, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            format!(
                r#"frontend-project/
  public/lottie/
    syntax-tree.json
      search: {{ "something": "«static»" }}
  src/
    app/(site)/
      (about)/jobs/[slug]/
        page.tsx
          search: «static»
      (blog)/post/[slug]/
        page.tsx
          search: «static»
    components/
      ErrorBoundary.tsx  <==== selected
        search: «static»"#
            )
        );
    });
}

async fn add_outline_panel(
    project: &Entity<Project>,
    cx: &mut TestAppContext,
) -> (WindowHandle<MultiWorkspace>, Entity<Workspace>) {
    let window = cx.add_window(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
    let workspace = window
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let workspace_weak = workspace.downgrade();
    let outline_panel = window
        .update(cx, |_, window, cx| {
            cx.spawn_in(window, async move |_this, cx| {
                OutlinePanel::load(workspace_weak, cx.clone()).await
            })
        })
        .unwrap()
        .await
        .expect("Failed to load outline panel");

    window
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                workspace.add_panel(outline_panel, window, cx);
            });
        })
        .unwrap();
    (window, workspace)
}

fn outline_panel(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Entity<OutlinePanel> {
    workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .panel::<OutlinePanel>(cx)
            .expect("no outline panel")
    })
}

async fn open_buffer(
    project: &Entity<Project>,
    abs_path: &str,
    cx: &mut VisualTestContext,
) -> Entity<language::Buffer> {
    project
        .update(cx, |project, cx| {
            let path = project.find_project_path(abs_path, cx).unwrap();
            project.open_buffer(path, cx)
        })
        .await
        .unwrap()
}

async fn rename_buffer(
    project: &Entity<Project>,
    buffer: &Entity<language::Buffer>,
    path: &RelPath,
    cx: &mut VisualTestContext,
) {
    let (entry_id, worktree_id) = buffer.read_with(cx, |buffer, cx| {
        let file = File::from_dyn(buffer.file()).expect("buffer should have a file");
        (
            file.project_entry_id()
                .expect("file should have a worktree entry"),
            file.worktree.read(cx).id(),
        )
    });
    project
        .update(cx, |project, cx| {
            project.rename_entry(
                entry_id,
                ProjectPath {
                    worktree_id,
                    path: Arc::from(path),
                },
                cx,
            )
        })
        .await
        .expect("file rename should succeed");
    cx.run_until_parked();
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
}

fn add_multi_buffer_editor(
    workspace: &Entity<Workspace>,
    project: &Entity<Project>,
    excerpts: &[(&Entity<language::Buffer>, Vec<Range<language::Point>>)],
    cx: &mut VisualTestContext,
) -> Entity<Editor> {
    workspace.update_in(cx, |workspace, window, cx| {
        let multibuffer = cx.new(|cx| {
            let mut multibuffer = editor::MultiBuffer::new(language::Capability::ReadWrite);
            for (buffer, ranges) in excerpts {
                let ranges = if ranges.is_empty() {
                    vec![language::Point::default()..buffer.read(cx).max_point()]
                } else {
                    ranges.clone()
                };
                multibuffer.set_excerpts_for_buffer((*buffer).clone(), ranges, 0, cx);
            }
            multibuffer
        });
        let editor =
            cx.new(|cx| Editor::for_multibuffer(multibuffer, Some(project.clone()), window, cx));
        workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
        editor.update(cx, |editor, cx| {
            window.focus(&editor.focus_handle(cx), cx);
        });
        editor
    })
}

fn set_buffer_order(
    editor: &Entity<Editor>,
    buffers: &[&Entity<language::Buffer>],
    cx: &mut VisualTestContext,
) {
    editor.update_in(cx, |editor, window, cx| {
        editor.buffer().update(cx, |multibuffer, cx| {
            for (index, buffer) in buffers.iter().enumerate() {
                let mut path = PathKey::for_buffer(buffer, cx);
                path.sort_prefix = Some(index as u64);
                let range = language::Point::default()..buffer.read(cx).max_point();
                multibuffer.set_excerpts_for_path(path, (*buffer).clone(), [range], 0, cx);
            }
            assert_eq!(
                multibuffer
                    .snapshot(cx)
                    .excerpts()
                    .map(|excerpt| excerpt.context.start.buffer_id)
                    .collect::<Vec<_>>(),
                buffers
                    .iter()
                    .map(|buffer| buffer.read(cx).remote_id())
                    .collect::<Vec<_>>(),
            );
        });
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([language::Point::default()..language::Point::default()]);
        });
    });
    flush_outline_tasks(cx);
}

fn select_in_buffer(editor: &Entity<Editor>, buffer_id: BufferId, cx: &mut VisualTestContext) {
    let anchor = editor.read_with(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let excerpt = snapshot
            .excerpts_for_buffer(buffer_id)
            .next()
            .expect("buffer should have an excerpt in the multi-buffer");
        snapshot
            .anchor_in_excerpt(excerpt.context.start)
            .expect("the excerpt's start should resolve")
    });
    cx.update(|window, cx| {
        window.focus(&editor.focus_handle(cx), cx);
        editor.update(cx, |editor, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                selections.select_ranges(Some(anchor..anchor))
            });
        });
    });
    flush_outline_tasks(cx);
}

async fn wait_for_outline_tasks(outline_panel: &Entity<OutlinePanel>, cx: &mut VisualTestContext) {
    cx.run_until_parked();
    poll_fn(|task_context| {
        outline_panel.update(cx, |panel, _| {
            for task in [
                &mut panel.fs_entries_update_task,
                &mut panel.lsp_outline_refresh_task,
                &mut panel.cached_entries_update_task,
            ]
            .into_iter()
            .chain(panel.outline_fetch_tasks.values_mut())
            {
                if !task.is_ready() {
                    futures::ready!(task.poll_unpin(task_context));
                }
            }
            if !panel.reveal_selection_task.is_ready() {
                futures::ready!(panel.reveal_selection_task.poll_unpin(task_context))
                    .expect("selection reveal should complete");
            }
            Poll::Ready(())
        })
    })
    .await;
}

fn update_outline_panel_settings(
    cx: &mut VisualTestContext,
    update: impl FnOnce(&mut settings::OutlinePanelSettingsContent),
) {
    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                update(settings.outline_panel.get_or_insert_default());
            });
        });
    });
}

fn assert_tree(
    outline_panel: &Entity<OutlinePanel>,
    project: &Entity<Project>,
    expected: &str,
    cx: &mut VisualTestContext,
) {
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            expected
        );
    });
}

fn mark_deleted(name: String, is_deleted: bool) -> String {
    if is_deleted {
        format!("~~{name}~~")
    } else {
        name
    }
}

fn display_entries(
    project: &Entity<Project>,
    multi_buffer_snapshot: &MultiBufferSnapshot,
    cached_entries: &[CachedEntry],
    selected_entry: Option<&PanelEntry>,
    cx: &mut App,
) -> String {
    let project = project.read(cx);
    let mut display_string = String::new();
    for entry in cached_entries {
        if matches!(entry.entry, PanelEntry::Outline(OutlineEntry::Excerpt(_))) {
            continue;
        }
        if !display_string.is_empty() {
            display_string += "\n";
        }
        for _ in 0..entry.depth {
            display_string += "  ";
        }
        display_string += &match &entry.entry {
            PanelEntry::Fs(entry) => match entry {
                FsEntry::ExternalFile(external_file) => {
                    let name = multi_buffer_snapshot
                        .buffer_for_id(external_file.buffer_id)
                        .and_then(|buffer| buffer.file())
                        .map(|file| file.file_name(cx).to_string())
                        .unwrap_or_else(|| "untitled".to_string());
                    format!("external: {name}")
                }
                FsEntry::Directory(directory) => {
                    let path = if let Some(worktree) = project
                        .worktree_for_id(directory.worktree_id, cx)
                        .filter(|_| directory.entry.path.is_empty())
                    {
                        worktree
                            .read(cx)
                            .root_name()
                            .join(&directory.entry.path)
                            .as_unix_str()
                            .to_string()
                    } else {
                        directory
                            .entry
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string()
                    };
                    format!("{path}/")
                }
                FsEntry::File(file) => mark_deleted(
                    file.entry
                        .path
                        .file_name()
                        .map(|name| name.to_string())
                        .unwrap_or_default(),
                    file.is_deleted,
                ),
            },
            PanelEntry::FoldedDirs(folded_dirs) => folded_dirs
                .entries
                .iter()
                .filter_map(|dir| dir.path.file_name())
                .map(|name| name.to_string() + "/")
                .collect(),
            PanelEntry::Outline(outline_entry) => match outline_entry {
                OutlineEntry::Excerpt(_) => continue,
                OutlineEntry::Outline(outline_entry) => {
                    format!("outline: {}", outline_entry.text)
                }
            },
            PanelEntry::Search(search_entry) => {
                let search_data = search_entry.render_data.get_or_init(|| {
                    SearchData::new(&search_entry.match_range, multi_buffer_snapshot)
                });
                let mut search_result = String::new();
                let mut last_end = 0;
                for range in &search_data.search_match_indices {
                    search_result.push_str(&search_data.context_text[last_end..range.start]);
                    search_result.push('«');
                    search_result.push_str(&search_data.context_text[range.start..range.end]);
                    search_result.push('»');
                    last_end = range.end;
                }
                search_result.push_str(&search_data.context_text[last_end..]);

                format!("search: {search_result}")
            }
        };

        if Some(&entry.entry) == selected_entry {
            display_string += SELECTED_MARKER;
        }
    }
    display_string
}

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings = SettingsStore::test(cx);
        cx.set_global(settings);

        theme_settings::init(theme::LoadThemes::JustBase, cx);

        editor::init(cx);
        project_search::init(cx);
        buffer_search::init(cx);
        super::init(cx);

        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.worktree.file_scan_depth = Some(0);
            });
        });
    });
}

// Based on https://github.com/rust-lang/rust-analyzer/
async fn populate_with_test_ra_project(fs: &FakeFs, root: &str) {
    fs.insert_tree(
        root,
        json!({
                "crates": {
                    "ide": {
                        "src": {
                            "inlay_hints": {
                                "fn_lifetime_fn.rs": r##"
        pub(super) fn hints(
            acc: &mut Vec<InlayHint>,
            config: &InlayHintsConfig,
            func: ast::Fn,
        ) -> Option<()> {
            // ... snip

            let mut used_names: FxHashMap<SmolStr, usize> =
                match config.param_names_for_lifetime_elision_hints {
                    true => generic_param_list
                        .iter()
                        .flat_map(|gpl| gpl.lifetime_params())
                        .filter_map(|param| param.lifetime())
                        .filter_map(|lt| Some((SmolStr::from(lt.text().as_str().get(1..)?), 0)))
                        .collect(),
                    false => Default::default(),
                };
            {
                let mut potential_lt_refs = potential_lt_refs.iter().filter(|&&(.., is_elided)| is_elided);
                if self_param.is_some() && potential_lt_refs.next().is_some() {
                    allocated_lifetimes.push(if config.param_names_for_lifetime_elision_hints {
                        // self can't be used as a lifetime, so no need to check for collisions
                        "'self".into()
                    } else {
                        gen_idx_name()
                    });
                }
                potential_lt_refs.for_each(|(name, ..)| {
                    let name = match name {
                        Some(it) if config.param_names_for_lifetime_elision_hints => {
                            if let Some(c) = used_names.get_mut(it.text().as_str()) {
                                *c += 1;
                                SmolStr::from(format!("'{text}{c}", text = it.text().as_str()))
                            } else {
                                used_names.insert(it.text().as_str().into(), 0);
                                SmolStr::from_iter(["\'", it.text().as_str()])
                            }
                        }
                        _ => gen_idx_name(),
                    };
                    allocated_lifetimes.push(name);
                });
            }

            // ... snip
        }

        // ... snip

            #[test]
            fn hints_lifetimes_named() {
                check_with_config(
                    InlayHintsConfig { param_names_for_lifetime_elision_hints: true, ..TEST_CONFIG },
                    r#"
        fn nested_in<'named>(named: &        &X<      &()>) {}
        //          ^'named1, 'named2, 'named3, $
                                  //^'named1 ^'named2 ^'named3
        "#,
                );
            }

        // ... snip
        "##,
                            },
                    "inlay_hints.rs": r#"
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct InlayHintsConfig {
        // ... snip
        pub param_names_for_lifetime_elision_hints: bool,
        pub max_length: Option<usize>,
        // ... snip
    }

    impl Config {
        pub fn inlay_hints(&self) -> InlayHintsConfig {
            InlayHintsConfig {
                // ... snip
                param_names_for_lifetime_elision_hints: self
                    .inlayHints_lifetimeElisionHints_useParameterNames()
                    .to_owned(),
                max_length: self.inlayHints_maxLength().to_owned(),
                // ... snip
            }
        }
    }
    "#,
                    "static_index.rs": r#"
// ... snip
        fn add_file(&mut self, file_id: FileId) {
            let current_crate = crates_for(self.db, file_id).pop().map(Into::into);
            let folds = self.analysis.folding_ranges(file_id).unwrap();
            let inlay_hints = self
                .analysis
                .inlay_hints(
                    &InlayHintsConfig {
                        // ... snip
                        closure_style: hir::ClosureStyle::ImplFn,
                        param_names_for_lifetime_elision_hints: false,
                        binding_mode_hints: false,
                        max_length: Some(25),
                        closure_capture_hints: false,
                        // ... snip
                    },
                    file_id,
                    None,
                )
                .unwrap();
            // ... snip
    }
// ... snip
    "#
                        }
                    },
                    "rust-analyzer": {
                        "src": {
                            "cli": {
                                "analysis_stats.rs": r#"
        // ... snip
                for &file_id in &file_ids {
                    _ = analysis.inlay_hints(
                        &InlayHintsConfig {
                            // ... snip
                            implicit_drop_hints: true,
                            lifetime_elision_hints: ide::LifetimeElisionHints::Always,
                            param_names_for_lifetime_elision_hints: true,
                            hide_named_constructor_hints: false,
                            hide_closure_initialization_hints: false,
                            closure_style: hir::ClosureStyle::ImplFn,
                            max_length: Some(25),
                            closing_brace_hints_min_lines: Some(20),
                            fields_to_resolve: InlayFieldsToResolve::empty(),
                            range_exclusive_hints: true,
                        },
                        file_id.into(),
                        None,
                    );
                }
        // ... snip
                                    "#,
                            },
                            "config.rs": r#"
                config_data! {
                    /// Configs that only make sense when they are set by a client. As such they can only be defined
                    /// by setting them using client's settings (e.g `settings.json` on VS Code).
                    client: struct ClientDefaultConfigData <- ClientConfigInput -> {
                        // ... snip
                        /// Maximum length for inlay hints. Set to null to have an unlimited length.
                        inlayHints_maxLength: Option<usize>                        = Some(25),
                        // ... snip
                        /// Whether to prefer using parameter names as the name for elided lifetime hints if possible.
                        inlayHints_lifetimeElisionHints_useParameterNames: bool    = false,
                        // ... snip
                    }
                }

                impl Config {
                    // ... snip
                    pub fn inlay_hints(&self) -> InlayHintsConfig {
                        InlayHintsConfig {
                            // ... snip
                            param_names_for_lifetime_elision_hints: self
                                .inlayHints_lifetimeElisionHints_useParameterNames()
                                .to_owned(),
                            max_length: self.inlayHints_maxLength().to_owned(),
                            // ... snip
                        }
                    }
                    // ... snip
                }
                "#
                            }
                    }
                }
        }),
    )
    .await;
}

fn snapshot(outline_panel: &OutlinePanel, cx: &App) -> MultiBufferSnapshot {
    outline_panel
        .active_editor()
        .unwrap()
        .read(cx)
        .buffer()
        .read(cx)
        .snapshot(cx)
}

fn selected_row_text(editor: &Entity<Editor>, cx: &mut App) -> String {
    editor.update(cx, |editor, cx| {
        let selections = editor
            .selections
            .all::<language::Point>(&editor.display_snapshot(cx));
        assert_eq!(
            selections.len(),
            1,
            "Active editor should have exactly one selection after any outline panel interactions"
        );
        let selection = selections.first().unwrap();
        let multi_buffer_snapshot = editor.buffer().read(cx).snapshot(cx);
        let line_start = language::Point::new(selection.start.row, 0);
        let line_end = multi_buffer_snapshot.clip_point(
            language::Point::new(selection.end.row, u32::MAX),
            language::Bias::Right,
        );
        multi_buffer_snapshot
            .text_for_range(line_start..line_end)
            .collect::<String>()
            .trim()
            .to_owned()
    })
}

async fn active_outline_panel(
    project: &Entity<Project>,
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, Entity<OutlinePanel>, VisualTestContext) {
    let (window, workspace) = add_outline_panel(project, cx).await;
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    let panel = outline_panel(&workspace, &mut cx);
    panel.update_in(&mut cx, |panel, window, cx| {
        panel.set_active(true, window, cx);
    });
    (workspace, panel, cx)
}

fn add_diff_editor(
    workspace: &Entity<Workspace>,
    project: &Entity<Project>,
    entries: &[(&Entity<language::Buffer>, &str)],
    cx: &mut VisualTestContext,
) -> Entity<Editor> {
    let (editor, diffs) = workspace.update_in(cx, |workspace, window, cx| {
        let mut diffs = Vec::new();
        let multibuffer = cx.new(|cx| {
            let mut multibuffer = editor::MultiBuffer::new(language::Capability::ReadWrite);
            for (buffer, base_text) in entries {
                let diff = cx.new(|cx| {
                    BufferDiff::new_with_base_text(base_text, &buffer.read(cx).text_snapshot(), cx)
                });
                let buffer_snapshot = buffer.read(cx).snapshot();
                let ranges = diff
                    .read(cx)
                    .snapshot(cx)
                    .hunks(&buffer_snapshot)
                    .map(|hunk| hunk.buffer_range.to_point(&buffer_snapshot))
                    .collect::<Vec<_>>();
                assert!(
                    !ranges.is_empty(),
                    "diff fixture must have at least one hunk"
                );
                multibuffer.set_excerpts_for_buffer((*buffer).clone(), ranges, 0, cx);
                multibuffer.add_diff(diff.clone(), cx);
                diffs.push(diff);
            }
            multibuffer
        });
        let editor = cx.new(|cx| {
            let mut editor =
                Editor::for_multibuffer(multibuffer, Some(project.clone()), window, cx);
            editor.set_diff_hunk_renderer(Some(Arc::new(HiddenUnstagedDiffHunkRenderer)), cx);
            editor.set_expand_all_diff_hunks(cx);
            editor
        });
        workspace.add_item_to_active_pane(Box::new(editor.clone()), None, true, window, cx);
        (editor, diffs)
    });
    flush_outline_tasks(cx);
    editor.read_with(cx, |editor, cx| {
        let multibuffer = editor.buffer().read(cx);
        let snapshot = multibuffer.snapshot(cx);
        for ((buffer, base_text), diff) in entries.iter().zip(&diffs) {
            let buffer_id = buffer.read(cx).remote_id();
            assert_eq!(
                multibuffer.diff_for(buffer_id).map(|diff| diff.entity_id()),
                Some(diff.entity_id()),
            );
            let diff = snapshot
                .diff_for_buffer_id(buffer_id)
                .expect("fixture diff should remain attached");
            assert!(diff.base_text_exists());
            assert_eq!(diff.base_text().text(), *base_text);
        }
    });
    editor
}

fn flush_outline_tasks(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(UPDATE_DEBOUNCE * 3);
    cx.run_until_parked();
}

fn select_directory(
    panel: &Entity<OutlinePanel>,
    worktree_id: WorktreeId,
    path: &RelPath,
    cx: &mut VisualTestContext,
) {
    panel.update_in(cx, |panel, window, cx| {
        let mut entries = panel
            .cached_entries
            .iter()
            .filter(|cached| match &cached.entry {
                PanelEntry::Fs(FsEntry::Directory(directory)) => {
                    directory.worktree_id == worktree_id && directory.entry.path.as_ref() == path
                }
                PanelEntry::FoldedDirs(directories) => {
                    directories.worktree_id == worktree_id
                        && directories
                            .entries
                            .last()
                            .is_some_and(|entry| entry.path.as_ref() == path)
                }
                _ => false,
            });
        let entry = entries
            .next()
            .expect("directory should have a row")
            .entry
            .clone();
        assert!(
            entries.next().is_none(),
            "directory should have exactly one row"
        );
        panel.select_entry(entry, true, window, cx);
    });
}

fn select_file(panel: &Entity<OutlinePanel>, buffer_id: BufferId, cx: &mut VisualTestContext) {
    panel.update_in(cx, |panel, window, cx| {
        let mut entries = panel.cached_entries.iter().filter(|cached| {
            matches!(&cached.entry, PanelEntry::Fs(FsEntry::File(file)) if file.buffer_id == buffer_id)
        });
        let entry = entries.next().expect("file should have a row").entry.clone();
        assert_eq!(entries.count(), 0, "file should have exactly one row");
        panel.select_entry(entry, true, window, cx);
    });
}

fn assert_directory_paths(
    panel: &Entity<OutlinePanel>,
    worktree_id: WorktreeId,
    expected_unfolded: &[&str],
    expected_collapsed: &[&str],
    cx: &mut VisualTestContext,
) {
    panel.read_with(cx, |panel, _| {
        assert_eq!(
            panel.unfolded_dirs,
            HashMap::from_iter([(
                worktree_id,
                expected_unfolded
                    .iter()
                    .map(|path| Arc::<RelPath>::from(rel_path(path)))
                    .collect::<BTreeSet<_>>(),
            )]),
        );
        assert_eq!(
            panel
                .collapsed_entries
                .iter()
                .filter_map(|entry| match entry {
                    CollapsedEntry::Dir(worktree_id, path) => Some((*worktree_id, path.clone())),
                    _ => None,
                })
                .collect::<HashSet<_>>(),
            expected_collapsed
                .iter()
                .map(|path| (worktree_id, Arc::<RelPath>::from(rel_path(path))))
                .collect::<HashSet<_>>(),
        );
    });
}

#[gpui::test]
async fn test_outline_keyboard_expand_collapse(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "src": {
                "lib.rs": indoc!("
                            mod outer {
                                pub struct OuterStruct {
                                    field: String,
                                }
                                impl OuterStruct {
                                    pub fn new() -> Self {
                                        Self { field: String::new() }
                                    }
                                    pub fn method(&self) {
                                        println!(\"{}\", self.field);
                                    }
                                }
                                mod inner {
                                    pub fn inner_function() {
                                        let x = 42;
                                        println!(\"{}\", x);
                                    }
                                    pub struct InnerStruct {
                                        value: i32,
                                    }
                                }
                            }
                            fn main() {
                                let s = outer::OuterStruct::new();
                                s.method();
                            }
                        "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/src/lib.rs"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    // Force another update cycle to ensure outlines are fetched
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.update_non_fs_items(window, cx);
        panel.update_cached_entries(Some(UPDATE_DEBOUNCE), window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer  <==== selected
  outline: pub struct OuterStruct
    outline: field
  outline: impl OuterStruct
    outline: pub fn new
    outline: pub fn method
  outline: mod inner
    outline: pub fn inner_function
    outline: pub struct InnerStruct
      outline: value
outline: fn main"
            )
        );
    });

    let parent_outline = outline_panel
        .read_with(cx, |panel, _cx| {
            panel
                .cached_entries
                .iter()
                .find_map(|entry| match &entry.entry {
                    PanelEntry::Outline(OutlineEntry::Outline(outline))
                        if panel
                            .outline_children_cache
                            .get(&outline.range.start.buffer_id)
                            .and_then(|children_map| {
                                let key = (outline.range.clone(), outline.depth);
                                children_map.get(&key)
                            })
                            .copied()
                            .unwrap_or(false) =>
                    {
                        Some(entry.entry.clone())
                    }
                    _ => None,
                })
        })
        .expect("Should find an outline with children");

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_entry(parent_outline.clone(), true, window, cx);
        panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer  <==== selected
outline: fn main"
            )
        );
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer  <==== selected
  outline: pub struct OuterStruct
    outline: field
  outline: impl OuterStruct
    outline: pub fn new
    outline: pub fn method
  outline: mod inner
    outline: pub fn inner_function
    outline: pub struct InnerStruct
      outline: value
outline: fn main"
            )
        );
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapsed_entries.clear();
        panel.update_cached_entries(None, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update_in(cx, |panel, window, cx| {
        let outlines_with_children: Vec<_> = panel
            .cached_entries
            .iter()
            .filter_map(|entry| match &entry.entry {
                PanelEntry::Outline(OutlineEntry::Outline(outline))
                    if panel
                        .outline_children_cache
                        .get(&outline.range.start.buffer_id)
                        .and_then(|children_map| {
                            let key = (outline.range.clone(), outline.depth);
                            children_map.get(&key)
                        })
                        .copied()
                        .unwrap_or(false) =>
                {
                    Some(entry.entry.clone())
                }
                _ => None,
            })
            .collect();

        for outline in outlines_with_children {
            panel.select_entry(outline, false, window, cx);
            panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
        }
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer
outline: fn main"
            )
        );
    });

    let collapsed_entries_count =
        outline_panel.read_with(cx, |panel, _| panel.collapsed_entries.len());
    assert!(
        collapsed_entries_count > 0,
        "Should have collapsed entries tracked"
    );
}

#[gpui::test]
async fn test_rendered_outline_click_navigation(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({"main.rs": "\nmod parent {\n    fn leaf() {}\n}\n"}),
    )
    .await;
    let project = Project::test(fs, [Path::new(path!("/test"))], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (workspace, panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from(path!("/test/main.rs")),
                OpenOptions::default(),
                window,
                cx,
            )
        })
        .await
        .expect("open singleton editor");
    wait_for_outline_tasks(&panel, cx).await;
    let (editor, parent, leaf) = panel.read_with(cx, |panel, _| {
        assert_eq!(panel.cached_entries.len(), 2);
        (
            panel.active_editor().expect("active editor"),
            panel.cached_entries[0].entry.clone(),
            panel.cached_entries[1].entry.clone(),
        )
    });
    let PanelEntry::Outline(OutlineEntry::Outline(outline)) = &parent else {
        panic!("parent symbol");
    };
    let buffer_id = outline.range.start.buffer_id;
    let collapsed = CollapsedEntry::Outline(outline.range.clone());
    for (entry, click_arrow, count, caret, is_collapsed) in [
        (&parent, false, 1, language::Point::new(1, 0), false),
        (&leaf, true, 1, language::Point::new(2, 4), false),
        (&parent, true, 1, language::Point::new(2, 4), true),
        (&parent, false, 1, language::Point::new(1, 0), true),
        (&parent, false, 2, language::Point::new(1, 0), true),
        (&parent, true, 1, language::Point::new(1, 0), false),
        (&leaf, false, 2, language::Point::new(2, 4), false),
    ] {
        click_outline_row(&panel, entry, click_arrow, count, cx);
        wait_for_outline_tasks(&panel, cx).await;
        assert_eq!(click_test_selection(&editor, cx), (buffer_id, caret..caret));
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.selected_entry(), Some(entry));
            assert_eq!(
                panel.collapsed_entries,
                if is_collapsed {
                    HashSet::from_iter([collapsed.clone()])
                } else {
                    HashSet::default()
                }
            );
        });
        cx.update(|window, cx| {
            let focus = if count == 2 {
                editor.focus_handle(cx)
            } else {
                panel.focus_handle(cx)
            };
            assert_eq!(window.focused(cx), Some(focus));
        });
    }

    let buffer = open_buffer(&project, path!("/test/main.rs"), cx).await;
    buffer.update(cx, |buffer, cx| {
        buffer.set_text("plain text", cx);
    });
    wait_for_outline_tasks(&panel, cx).await;
    let entry = panel.update(cx, |panel, _| {
        assert_eq!(panel.cached_entries.len(), 1);
        panel.selected_entry = SelectedEntry::None;
        panel.cached_entries[0].entry.clone()
    });
    assert!(matches!(entry, PanelEntry::Fs(FsEntry::File(_))));
    click_outline_row(&panel, &entry, true, 1, cx);
    wait_for_outline_tasks(&panel, cx).await;
    panel.read_with(cx, |panel, _| {
        assert_eq!(panel.selected_entry(), Some(&entry));
        assert_eq!(panel.collapsed_entries, HashSet::default());
    });
}

#[gpui::test]
async fn test_rendered_multibuffer_click_navigation(cx: &mut TestAppContext) {
    init_test(cx);
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "dir": {"sub": {"a.rs": "fn alpha() {}\n", "c.rs": "fn charlie() {}\n"}},
            "other": {"b.rs": "fn bravo() {}\n"}
        }),
    )
    .await;
    let project = Project::test(fs, [Path::new(path!("/test"))], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (workspace, panel, mut cx) = active_outline_panel(&project, cx).await;
    let cx = &mut cx;
    let first = open_buffer(&project, path!("/test/dir/sub/a.rs"), cx).await;
    let middle = open_buffer(&project, path!("/test/other/b.rs"), cx).await;
    let last = open_buffer(&project, path!("/test/dir/sub/c.rs"), cx).await;
    let editor = add_multi_buffer_editor(
        &workspace,
        &project,
        &[
            (&first, Vec::new()),
            (&middle, Vec::new()),
            (&last, Vec::new()),
        ],
        cx,
    );
    set_buffer_order(&editor, &[&last, &middle, &first], cx);
    let [first_id, middle_id, last_id] =
        [&first, &middle, &last].map(|buffer| buffer.read_with(cx, |buffer, _| buffer.remote_id()));
    editor.update_in(cx, |editor, window, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let buffer = middle.read(cx);
        let start = snapshot
            .anchor_in_excerpt(buffer.anchor_before(3))
            .expect("selection start");
        let end = snapshot
            .anchor_in_excerpt(buffer.anchor_before(7))
            .expect("selection end");
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([start..end])
        });
    });
    let worktree_id = first.read_with(cx, |buffer, cx| {
        File::from_dyn(buffer.file())
            .expect("file")
            .worktree
            .read(cx)
            .id()
    });
    let expected_selection = (
        middle_id,
        language::Point::new(0, 3)..language::Point::new(0, 7),
    );
    for hidden in [false, true] {
        for compact in [false, true] {
            update_outline_panel_settings(cx, |settings| {
                settings.multi_buffer_hide_symbols = Some(hidden);
                settings.auto_fold_dirs = Some(compact);
            });
            wait_for_outline_tasks(&panel, cx).await;
            let rows = panel.read_with(cx, |panel, _| {
                panel
                    .cached_entries
                    .iter()
                    .map(|entry| &entry.entry)
                    .filter(|entry| match entry {
                        PanelEntry::Fs(FsEntry::File(file)) => file.buffer_id != middle_id,
                        PanelEntry::Fs(FsEntry::Directory(directory)) => {
                            !compact && directory.entry.path.as_ref() == rel_path("dir/sub")
                        }
                        PanelEntry::FoldedDirs(directories) => {
                            compact
                                && directories
                                    .entries
                                    .iter()
                                    .map(|entry| entry.path.as_ref())
                                    .collect::<Vec<_>>()
                                    == vec![rel_path("dir"), rel_path("dir/sub")]
                        }
                        PanelEntry::Outline(OutlineEntry::Excerpt(excerpt)) => {
                            excerpt.context.start.buffer_id != middle_id
                        }
                        _ => false,
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            });
            assert_eq!(rows.len(), if hidden { 4 } else { 6 });
            for (iteration, folded) in [false, true, false].into_iter().enumerate() {
                if iteration > 0 {
                    for file in rows
                        .iter()
                        .filter(|entry| matches!(entry, PanelEntry::Fs(FsEntry::File(_))))
                    {
                        let scroll = editor.update_in(cx, |editor, window, cx| {
                            let snapshot = editor.buffer().read(cx).snapshot(cx);
                            let anchor = snapshot
                                .anchor_in_excerpt(middle.read(cx).anchor_before(0))
                                .expect("middle buffer scroll target");
                            editor.set_scroll_anchor(
                                ScrollAnchor {
                                    anchor,
                                    offset: point(0., -2.),
                                },
                                window,
                                cx,
                            );
                            editor.scroll_manager.shared_scroll_anchor(cx).scroll_anchor
                        });
                        assert_eq!(scroll.anchor.buffer_id(), Some(middle_id));
                        if hidden && let PanelEntry::Fs(FsEntry::File(file)) = file {
                            editor.update(cx, |editor, cx| {
                                if folded {
                                    editor.fold_buffer(file.buffer_id, cx);
                                } else {
                                    editor.unfold_buffer(file.buffer_id, cx);
                                }
                            });
                        } else {
                            click_outline_row(&panel, file, true, 1, cx);
                        }
                        wait_for_outline_tasks(&panel, cx).await;
                        editor.read_with(cx, |editor, cx| {
                            assert_eq!(
                                editor.scroll_manager.shared_scroll_anchor(cx).scroll_anchor,
                                scroll
                            );
                        });
                        assert_eq!(click_test_selection(&editor, cx), expected_selection);
                    }
                }
                let collapsed = if folded {
                    [last_id, first_id]
                        .map(|id| CollapsedEntry::File(worktree_id, id))
                        .into_iter()
                        .collect::<HashSet<_>>()
                } else {
                    HashSet::default()
                };
                for (section, buffer_id) in rows
                    .chunks(if hidden { 2 } else { 3 })
                    .zip([last_id, first_id])
                {
                    for entry in section {
                        let is_file = matches!(entry, PanelEntry::Fs(FsEntry::File(_)));
                        let is_excerpt =
                            matches!(entry, PanelEntry::Outline(OutlineEntry::Excerpt(_)));
                        if folded && is_excerpt {
                            continue;
                        }
                        for (click_arrow, count) in [(false, 1), (false, 2)]
                            .into_iter()
                            .chain((hidden && is_file).then_some((true, 1)))
                        {
                            click_outline_row(&panel, entry, click_arrow, count, cx);
                            assert_eq!(click_test_selection(&editor, cx), expected_selection);
                            panel.read_with(cx, |panel, _| {
                                assert_eq!(panel.selected_entry(), Some(entry));
                                assert_eq!(panel.collapsed_entries, collapsed);
                            });
                            cx.update(|window, cx| {
                                let editor = editor.read(cx);
                                let scroll =
                                    editor.scroll_manager.shared_scroll_anchor(cx).scroll_anchor;
                                assert_eq!(
                                    (scroll.anchor.buffer_id(), scroll.offset),
                                    (
                                        Some(buffer_id),
                                        point(0., if folded || is_excerpt { 0. } else { -2. })
                                    )
                                );
                                assert_eq!(editor.is_buffer_folded(buffer_id, cx), folded);
                                let focus = if is_file && count == 2 {
                                    editor.focus_handle(cx)
                                } else {
                                    panel.focus_handle(cx)
                                };
                                assert_eq!(window.focused(cx), Some(focus));
                            });
                        }
                    }
                }
            }

            for (indicator, file_icons, icon_offset) in [
                (FolderIndicator::Icon, false, 15.),
                (FolderIndicator::Icon, true, 33.),
                (FolderIndicator::Both, false, 33.),
                (FolderIndicator::Both, true, 33.),
            ] {
                update_outline_panel_settings(cx, |settings| {
                    settings.folder_indicator = Some(indicator);
                    settings.file_icons = Some(file_icons);
                });
                wait_for_outline_tasks(&panel, cx).await;
                click_outline_row(&panel, &rows[0], false, 1, cx);
                let directory = &rows[rows.len() / 2];
                let bounds = render_outline_row(&panel, directory, cx);
                cx.simulate_click(
                    point(bounds.left() + px(icon_offset), bounds.center().y),
                    gpui::Modifiers::default(),
                );
                wait_for_outline_tasks(&panel, cx).await;
                assert_eq!(click_test_selection(&editor, cx), expected_selection);
                panel.read_with(cx, |panel, _| {
                    assert_eq!(panel.selected_entry(), Some(directory));
                    assert_eq!(panel.collapsed_entries, HashSet::default());
                });
                cx.update(|window, cx| {
                    let scroll = editor
                        .read(cx)
                        .scroll_manager
                        .shared_scroll_anchor(cx)
                        .scroll_anchor;
                    assert_eq!(
                        (scroll.anchor.buffer_id(), scroll.offset),
                        (Some(first_id), point(0., -2.))
                    );
                    assert_eq!(window.focused(cx), Some(panel.focus_handle(cx)));
                });
                if indicator == FolderIndicator::Icon {
                    continue;
                }

                click_outline_row(&panel, &rows[0], true, 1, cx);
                wait_for_outline_tasks(&panel, cx).await;
                let collapsed = HashSet::from_iter([
                    CollapsedEntry::Dir(
                        worktree_id,
                        Arc::from(rel_path(if compact { "dir" } else { "dir/sub" })),
                    ),
                    CollapsedEntry::File(worktree_id, last_id),
                    CollapsedEntry::File(worktree_id, first_id),
                ]);
                let second_directory = panel.read_with(cx, |panel, _| {
                    assert_eq!(panel.collapsed_entries, collapsed);
                    panel
                        .cached_entries
                        .iter()
                        .find(|entry| entry.entry == rows[rows.len() / 2])
                        .expect("second collapsed directory occurrence")
                        .entry
                        .clone()
                });
                for count in [1, 2] {
                    click_outline_row(&panel, &second_directory, false, count, cx);
                    wait_for_outline_tasks(&panel, cx).await;
                    assert_eq!(click_test_selection(&editor, cx), expected_selection);
                    panel.read_with(cx, |panel, _| {
                        assert_eq!(panel.selected_entry(), Some(&second_directory));
                        assert_eq!(panel.collapsed_entries, collapsed);
                    });
                    cx.update(|window, cx| {
                        let scroll = editor
                            .read(cx)
                            .scroll_manager
                            .shared_scroll_anchor(cx)
                            .scroll_anchor;
                        assert_eq!(
                            (scroll.anchor.buffer_id(), scroll.offset),
                            (Some(first_id), point(0., 0.))
                        );
                        assert_eq!(window.focused(cx), Some(panel.focus_handle(cx)));
                    });
                }
                click_outline_row(&panel, &second_directory, true, 1, cx);
                wait_for_outline_tasks(&panel, cx).await;
                panel.read_with(cx, |panel, _| {
                    assert_eq!(panel.collapsed_entries, HashSet::default());
                });
            }
        }
    }
}

#[gpui::test]
async fn test_outline_click_toggle_behavior(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "src": {
                "main.rs": indoc!("
                            struct Config {
                                name: String,
                                value: i32,
                            }
                            impl Config {
                                fn new(name: String) -> Self {
                                    Self { name, value: 0 }
                                }
                                fn get_value(&self) -> i32 {
                                    self.value
                                }
                            }
                            enum Status {
                                Active,
                                Inactive,
                            }
                            fn process_config(config: Config) -> Status {
                                if config.get_value() > 0 {
                                    Status::Active
                                } else {
                                    Status::Inactive
                                }
                            }
                            fn main() {
                                let config = Config::new(\"test\".to_string());
                                let status = process_config(config);
                            }
                        "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));

    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let _editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/src/main.rs"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, _cx| {
        outline_panel.selected_entry = SelectedEntry::None;
    });

    // Check initial state - all entries should be expanded by default
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Config
  outline: name
  outline: value
outline: impl Config
  outline: fn new
  outline: fn get_value
outline: enum Status
  outline: Active
  outline: Inactive
outline: fn process_config
outline: fn main"
            )
        );
    });

    outline_panel.update(cx, |outline_panel, _cx| {
        outline_panel.selected_entry = SelectedEntry::None;
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.select_first(&SelectFirst, window, cx);
        });
    });

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Config  <==== selected
  outline: name
  outline: value
outline: impl Config
  outline: fn new
  outline: fn get_value
outline: enum Status
  outline: Active
  outline: Inactive
outline: fn process_config
outline: fn main"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.collapse_selected_entry(&CollapseSelectedEntry, window, cx);
        });
    });

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Config  <==== selected
outline: impl Config
  outline: fn new
  outline: fn get_value
outline: enum Status
  outline: Active
  outline: Inactive
outline: fn process_config
outline: fn main"
            )
        );
    });

    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.expand_selected_entry(&ExpandSelectedEntry, window, cx);
        });
    });

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Config  <==== selected
  outline: name
  outline: value
outline: impl Config
  outline: fn new
  outline: fn get_value
outline: enum Status
  outline: Active
  outline: Inactive
outline: fn process_config
outline: fn main"
            )
        );
    });
}

#[gpui::test]
async fn test_outline_expand_collapse_all(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "src": {
                "lib.rs": indoc!("
                            mod outer {
                                pub struct OuterStruct {
                                    field: String,
                                }
                                impl OuterStruct {
                                    pub fn new() -> Self {
                                        Self { field: String::new() }
                                    }
                                    pub fn method(&self) {
                                        println!(\"{}\", self.field);
                                    }
                                }
                                mod inner {
                                    pub fn inner_function() {
                                        let x = 42;
                                        println!(\"{}\", x);
                                    }
                                    pub struct InnerStruct {
                                        value: i32,
                                    }
                                }
                            }
                            fn main() {
                                let s = outer::OuterStruct::new();
                                s.method();
                            }
                        "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/src/lib.rs"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    // Force another update cycle to ensure outlines are fetched
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.update_non_fs_items(window, cx);
        panel.update_cached_entries(Some(UPDATE_DEBOUNCE), window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer  <==== selected
  outline: pub struct OuterStruct
    outline: field
  outline: impl OuterStruct
    outline: pub fn new
    outline: pub fn method
  outline: mod inner
    outline: pub fn inner_function
    outline: pub struct InnerStruct
      outline: value
outline: fn main"
            )
        );
    });

    let _parent_outline = outline_panel
        .read_with(cx, |panel, _cx| {
            panel
                .cached_entries
                .iter()
                .find_map(|entry| match &entry.entry {
                    PanelEntry::Outline(OutlineEntry::Outline(outline))
                        if panel
                            .outline_children_cache
                            .get(&outline.range.start.buffer_id)
                            .and_then(|children_map| {
                                let key = (outline.range.clone(), outline.depth);
                                children_map.get(&key)
                            })
                            .copied()
                            .unwrap_or(false) =>
                    {
                        Some(entry.entry.clone())
                    }
                    _ => None,
                })
        })
        .expect("Should find an outline with children");

    // Collapse all entries
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.collapse_all_entries(&CollapseAllEntries, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    let expected_collapsed_output = indoc!(
        "
        outline: mod outer  <==== selected
        outline: fn main"
    );

    outline_panel.update(cx, |panel, cx| {
        assert_eq! {
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                panel.selected_entry(),
                cx,
            ),
            expected_collapsed_output
        };
    });

    // Expand all entries
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.expand_all_entries(&ExpandAllEntries, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    let expected_expanded_output = indoc!(
        "
        outline: mod outer  <==== selected
          outline: pub struct OuterStruct
            outline: field
          outline: impl OuterStruct
            outline: pub fn new
            outline: pub fn method
          outline: mod inner
            outline: pub fn inner_function
            outline: pub struct InnerStruct
              outline: value
        outline: fn main"
    );

    outline_panel.update(cx, |panel, cx| {
        assert_eq! {
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                panel.selected_entry(),
                cx,
            ),
            expected_expanded_output
        };
    });
}

#[gpui::test]
async fn test_buffer_search(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "foo.txt": r#"<_constitution>

</_constitution>



## 📊 Output

| Field          | Meaning                |
"#
        }),
    )
    .await;

    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/foo.txt"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..OpenOptions::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();

    let search_bar = workspace.update_in(cx, |_, window, cx| {
        cx.new(|cx| {
            let mut search_bar = BufferSearchBar::new(None, window, cx);
            search_bar.set_active_pane_item(Some(&editor), window, cx);
            search_bar.show(window, cx);
            search_bar
        })
    });

    let outline_panel = outline_panel(&workspace, cx);

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("  ", None, true, window, cx)
        })
        .await
        .unwrap();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            "search: | Field«  »        | Meaning                |  <==== selected
search: | Field  «  »      | Meaning                |
search: | Field    «  »    | Meaning                |
search: | Field      «  »  | Meaning                |
search: | Field        «  »| Meaning                |
search: | Field          | Meaning«  »              |
search: | Field          | Meaning  «  »            |
search: | Field          | Meaning    «  »          |
search: | Field          | Meaning      «  »        |
search: | Field          | Meaning        «  »      |
search: | Field          | Meaning          «  »    |
search: | Field          | Meaning            «  »  |
search: | Field          | Meaning              «  »|"
        );
    });

    let entries_capacity = outline_panel.update_in(cx, |panel, window, cx| {
        panel
            .cached_entries
            .reserve(panel.cached_entries.capacity() + 1);
        let entry = panel
            .cached_entries
            .get(1)
            .expect("second search result")
            .entry
            .clone();
        panel.toggle_expanded(&entry, window, cx);
        panel.scroll_editor_to_entry(&entry, true, false, window, cx);
        panel.cached_entries.capacity()
    });
    wait_for_outline_tasks(&outline_panel, cx).await;
    outline_panel.read_with(cx, |panel, _| {
        assert_eq!(panel.cached_entries.capacity(), entries_capacity);
        assert_eq!(
            panel.selected_entry(),
            panel.cached_entries.get(1).map(|cached| &cached.entry)
        );
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("Field", None, true, window, cx)
        })
        .await
        .expect("search should complete");
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.update_cached_entries(None, window, cx);
    });
    wait_for_outline_tasks(&outline_panel, cx).await;
    outline_panel.update(cx, |panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                panel.selected_entry(),
                cx
            ),
            "search: | «Field»          | Meaning                |  <==== selected"
        );
    });
}

#[gpui::test]
async fn test_outline_panel_lsp_document_symbols(cx: &mut TestAppContext) {
    init_test(cx);

    let root = path!("/root");
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        root,
        json!({
            "src": {
                "lib.rs": indoc!(
                    "
                        struct Foo {
                            bar: u32,
                            baz: String,
                        }
                        "
                ),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    let language_registry = project.read_with(cx, |project, _| {
        project.languages().add(rust_lang());
        project.languages().clone()
    });

    let mut fake_language_servers = language_registry.register_fake_lsp(
        "Rust",
        FakeLspAdapter {
            capabilities: lsp::ServerCapabilities {
                document_symbol_provider: Some(lsp::OneOf::Left(true)),
                ..lsp::ServerCapabilities::default()
            },
            initializer: Some(Box::new(|fake_language_server| {
                fake_language_server
                    .set_request_handler::<lsp::request::DocumentSymbolRequest, _, _>(
                        move |_, _| async move {
                            #[allow(deprecated)]
                            Ok(Some(lsp::DocumentSymbolResponse::Nested(vec![
                                lsp::DocumentSymbol {
                                    name: "Foo".to_string(),
                                    detail: None,
                                    kind: lsp::SymbolKind::STRUCT,
                                    tags: None,
                                    deprecated: None,
                                    range: lsp::Range::new(
                                        lsp::Position::new(0, 0),
                                        lsp::Position::new(3, 1),
                                    ),
                                    selection_range: lsp::Range::new(
                                        lsp::Position::new(0, 7),
                                        lsp::Position::new(0, 10),
                                    ),
                                    children: Some(vec![
                                        lsp::DocumentSymbol {
                                            name: "bar".to_string(),
                                            detail: None,
                                            kind: lsp::SymbolKind::FIELD,
                                            tags: None,
                                            deprecated: None,
                                            range: lsp::Range::new(
                                                lsp::Position::new(1, 4),
                                                lsp::Position::new(1, 13),
                                            ),
                                            selection_range: lsp::Range::new(
                                                lsp::Position::new(1, 4),
                                                lsp::Position::new(1, 7),
                                            ),
                                            children: None,
                                        },
                                        lsp::DocumentSymbol {
                                            name: "lsp_only_field".to_string(),
                                            detail: None,
                                            kind: lsp::SymbolKind::FIELD,
                                            tags: None,
                                            deprecated: None,
                                            range: lsp::Range::new(
                                                lsp::Position::new(2, 4),
                                                lsp::Position::new(2, 15),
                                            ),
                                            selection_range: lsp::Range::new(
                                                lsp::Position::new(2, 4),
                                                lsp::Position::new(2, 7),
                                            ),
                                            children: None,
                                        },
                                    ]),
                                },
                            ])))
                        },
                    );
            })),
            ..FakeLspAdapter::default()
        },
    );

    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    cx.update(|window, cx| {
        outline_panel.update(cx, |outline_panel, cx| {
            outline_panel.set_active(true, window, cx)
        });
    });

    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from(path!("/root/src/lib.rs")),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..OpenOptions::default()
                },
                window,
                cx,
            )
        })
        .await
        .expect("Failed to open Rust source file")
        .downcast::<Editor>()
        .expect("Should open an editor for Rust source file");
    let _fake_language_server = fake_language_servers.next().await.unwrap();
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    // Step 1: tree-sitter outlines by default
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Foo  <==== selected
  outline: bar
  outline: baz"
            ),
            "Step 1: tree-sitter outlines should be displayed by default"
        );
    });

    // Step 2: Switch to LSP document symbols
    cx.update(|_, cx| {
        settings::SettingsStore::update_global(cx, |store: &mut settings::SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.all_languages.defaults.document_symbols =
                    Some(settings::DocumentSymbols::On);
            });
        });
    });
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Foo  <==== selected
  outline: bar
  outline: lsp_only_field"
            ),
            "Step 2: After switching to LSP, should see LSP-provided symbols"
        );
    });

    for _ in 0..2 {
        outline_panel.update(cx, |panel, _| panel.outline_fetch_tasks.clear());
        editor.update(cx, |_, cx| cx.emit(EditorEvent::OutlineSymbolsChanged));
        cx.run_until_parked();
        cx.executor()
            .advance_clock(UPDATE_DEBOUNCE - Duration::from_millis(1));
        editor.update(cx, |_, cx| {
            for _ in 0..8 {
                cx.emit(EditorEvent::OutlineSymbolsChanged);
            }
        });
        cx.run_until_parked();
        outline_panel.read_with(cx, |panel, _| {
            assert!(panel.outline_fetch_tasks.is_empty());
            assert!(
                panel
                    .buffers
                    .values()
                    .all(|buffer| { matches!(buffer.outlines, OutlineState::Outlines(_)) })
            );
        });
        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        outline_panel.read_with(cx, |panel, _| {
            assert_eq!(panel.outline_fetch_tasks.len(), 1);
            assert!(panel.outline_fetch_tasks.values().all(Task::is_ready));
            assert!(
                panel
                    .buffers
                    .values()
                    .all(|buffer| { matches!(buffer.outlines, OutlineState::Outlines(_)) })
            );
        });
    }

    let entries_capacity = outline_panel.update(cx, |panel, _| {
        panel
            .cached_entries
            .reserve(panel.cached_entries.capacity() + 1);
        panel.cached_entries.capacity()
    });
    for (row, expected_symbol) in [(1, "bar"), (2, "lsp_only_field"), (0, "struct Foo")] {
        editor.update_in(cx, |editor, window, cx| {
            editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
                let point = language::Point::new(row, 4);
                selections.select_ranges([point..point]);
            });
        });
        wait_for_outline_tasks(&outline_panel, cx).await;
        outline_panel.read_with(cx, |panel, _| {
            assert_eq!(panel.cached_entries.capacity(), entries_capacity);
            let selected_symbol = panel.selected_entry().and_then(|entry| match entry {
                PanelEntry::Outline(OutlineEntry::Outline(outline)) => Some(outline.text.as_ref()),
                _ => None,
            });
            assert_eq!(selected_symbol, Some(expected_symbol));
        });
    }

    // Step 3: Switch back to tree-sitter
    cx.update(|_, cx| {
        settings::SettingsStore::update_global(cx, |store: &mut settings::SettingsStore, cx| {
            store.update_user_settings(cx, |settings| {
                settings.project.all_languages.defaults.document_symbols =
                    Some(settings::DocumentSymbols::Off);
            });
        });
    });
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: struct Foo  <==== selected
  outline: bar
  outline: baz"
            ),
            "Step 3: tree-sitter outlines should be restored"
        );
    });

    editor.update(cx, |_, cx| cx.emit(EditorEvent::OutlineSymbolsChanged));
    cx.run_until_parked();
    outline_panel.update_in(cx, |panel, window, cx| {
        assert!(!panel.lsp_outline_refresh_task.is_ready());
        panel.clear_previous(window, cx);
        assert!(panel.lsp_outline_refresh_task.is_ready());
    });
}

#[gpui::test]
async fn test_markdown_outline_selection_at_heading_boundaries(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "doc.md": indoc!("
                    # Section A

                    ## Sub Section A

                    ## Sub Section B

                    # Section B

                ")
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [Path::new("/test")], cx).await;
    project.read_with(cx, |project, _| project.languages().add(markdown_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/doc.md"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();

    wait_for_outline_tasks(&outline_panel, cx).await;

    let entries_capacity = outline_panel.update(cx, |panel, _| {
        panel
            .cached_entries
            .reserve(panel.cached_entries.capacity() + 1);
        panel.cached_entries.capacity()
    });

    // Helper function to move the cursor to the first column of a given row
    // and return the selected outline entry's text.
    let move_cursor_and_get_selection = async |row: u32,
                                               cx: &mut VisualTestContext|
           -> Option<SharedString> {
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.change_selections(SelectionEffects::no_scroll(), window, cx, |s| {
                    s.select_ranges(Some(
                        language::Point::new(row, 0)..language::Point::new(row, 0),
                    ))
                });
            });
        });

        wait_for_outline_tasks(&outline_panel, cx).await;

        outline_panel.read_with(cx, |panel, _cx| {
            assert_eq!(panel.cached_entries.capacity(), entries_capacity);
            panel.selected_entry().and_then(|entry| match entry {
                PanelEntry::Outline(OutlineEntry::Outline(outline)) => Some(outline.text.clone()),
                _ => None,
            })
        })
    };

    assert_eq!(
        move_cursor_and_get_selection(0, cx).await.as_deref(),
        Some("# Section A"),
        "Cursor at row 0 should select '# Section A'"
    );

    assert_eq!(
        move_cursor_and_get_selection(2, cx).await.as_deref(),
        Some("## Sub Section A"),
        "Cursor at row 2 should select '## Sub Section A'"
    );

    assert_eq!(
        move_cursor_and_get_selection(4, cx).await.as_deref(),
        Some("## Sub Section B"),
        "Cursor at row 4 should select '## Sub Section B'"
    );

    assert_eq!(
        move_cursor_and_get_selection(6, cx).await.as_deref(),
        Some("# Section B"),
        "Cursor at row 6 should select '# Section B'"
    );

    cx.update(|_, cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .outline_panel
                    .get_or_insert_default()
                    .auto_reveal_entries = Some(false);
            });
        });
    });
    wait_for_outline_tasks(&outline_panel, cx).await;
    let mut notifications = cx.notifications(&outline_panel);
    editor.update_in(cx, |editor, window, cx| {
        editor.change_selections(SelectionEffects::no_scroll(), window, cx, |selections| {
            selections.select_ranges([language::Point::new(0, 0)..language::Point::new(0, 0)]);
        });
    });
    wait_for_outline_tasks(&outline_panel, cx).await;
    assert_eq!(notifications.next().now_or_never(), None);
}

#[gpui::test]
async fn test_hide_symbols_in_multibuffer(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        pub fn one() {
                            let x = 1;
                        }
                    "),
                "two.rs": indoc!("
                        pub struct Two {
                            field: i32,
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_one, Vec::new()), (&buffer_two, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .any(|entry| matches!(entry.entry, PanelEntry::Outline(OutlineEntry::Outline(_)))),
            "expected outline rows in the multibuffer before enabling hide-symbols mode"
        );
    });

    let collapsed_entries_snapshot =
        outline_panel.read_with(cx, |panel, _cx| panel.collapsed_entries.clone());

    let struct_two_outline = outline_panel.read_with(cx, |panel, _cx| {
        panel
            .cached_entries
            .iter()
            .find_map(|entry| match &entry.entry {
                PanelEntry::Outline(OutlineEntry::Outline(outline))
                    if outline.text == "pub struct Two" =>
                {
                    Some(entry.entry.clone())
                }
                _ => None,
            })
            .expect("expected an outline row for `pub struct Two`")
    });
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_entry(struct_two_outline, true, window, cx);
    });

    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(true);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "hide-symbols mode should only show fs entries, got {:#?}",
            panel.cached_entries
        );
        assert_eq!(
            panel.collapsed_entries, collapsed_entries_snapshot,
            "hide-symbols mode should not mutate collapsed_entries"
        );
    });

    outline_panel.update(cx, |panel, cx| {
        let buffer_two_id = buffer_two.read(cx).remote_id();
        match panel.selected_entry() {
            Some(PanelEntry::Fs(FsEntry::File(file))) => assert_eq!(
                file.buffer_id, buffer_two_id,
                "hiding symbols should remap the selected outline to its containing file"
            ),
            other => panic!("expected the file row of two.rs to be selected, got {other:?}"),
        }
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.toggle_symbols(&ToggleSymbols, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .any(|entry| matches!(entry.entry, PanelEntry::Outline(OutlineEntry::Outline(_)))),
            "toggling hide-symbols off should re-fetch and show outline rows again"
        );
        assert_eq!(
            panel.collapsed_entries, collapsed_entries_snapshot,
            "toggling hide-symbols should not mutate collapsed_entries"
        );
        let buffer_two_id = buffer_two.read(cx).remote_id();
        match panel.selected_entry() {
            Some(PanelEntry::Fs(FsEntry::File(file))) => assert_eq!(
                file.buffer_id, buffer_two_id,
                "re-showing symbols should keep the remapped file row selected"
            ),
            other => panic!("expected the file row of two.rs to stay selected, got {other:?}"),
        }
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.toggle_symbols(&ToggleSymbols, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "toggling hide-symbols back on should hide outline rows again"
        );
        assert_eq!(
            panel.collapsed_entries, collapsed_entries_snapshot,
            "hide-symbols mode should not mutate collapsed_entries"
        );
    });

    // `hide_symbols_override` is `Some(true)` here while the setting is still `true` too,
    // so flipping the setting to `false` makes the override disagree with the incoming
    // settings change, exercising the settings-observer's override reset.
    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(false);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .any(|entry| matches!(entry.entry, PanelEntry::Outline(OutlineEntry::Outline(_)))),
            "settings change should clear a stale hide-symbols override and re-show outline rows"
        );
        assert_eq!(
            panel.collapsed_entries, collapsed_entries_snapshot,
            "settings-driven override reset should not mutate collapsed_entries"
        );
    });

    // Regression test: dispatch through the workspace-registered handler (not by calling
    // `toggle_symbols` directly) while the editor, not the panel, is focused. This is the
    // path that used to double-lease the `Workspace` entity and panic.
    outline_panel.update_in(cx, |panel, window, cx| {
        assert!(
            !panel.focus_handle(cx).contains_focused(window, cx),
            "the editor, not the outline panel, should be focused before dispatching"
        );
    });

    cx.dispatch_action(ToggleSymbols);
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "dispatching ToggleSymbols via the workspace handler while unfocused should \
                 enable hide-symbols mode without panicking, got {:#?}",
            panel.cached_entries
        );
    });
}

#[gpui::test]
async fn test_hide_symbols_exempts_singleton(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .outline_panel
                    .get_or_insert_default()
                    .multi_buffer_hide_symbols = Some(true);
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({
            "src": {
                "lib.rs": indoc!("
                            mod outer {
                                pub struct OuterStruct {
                                    field: String,
                                }
                                impl OuterStruct {
                                    pub fn new() -> Self {
                                        Self { field: String::new() }
                                    }
                                    pub fn method(&self) {
                                        println!(\"{}\", self.field);
                                    }
                                }
                                mod inner {
                                    pub fn inner_function() {
                                        let x = 42;
                                        println!(\"{}\", x);
                                    }
                                    pub struct InnerStruct {
                                        value: i32,
                                    }
                                }
                            }
                            fn main() {
                                let s = outer::OuterStruct::new();
                                s.method();
                            }
                        "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/src/lib.rs"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..Default::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap();

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    // Force another update cycle to ensure outlines are fetched
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.update_non_fs_items(window, cx);
        panel.update_cached_entries(Some(UPDATE_DEBOUNCE), window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
outline: mod outer  <==== selected
  outline: pub struct OuterStruct
    outline: field
  outline: impl OuterStruct
    outline: pub fn new
    outline: pub fn method
  outline: mod inner
    outline: pub fn inner_function
    outline: pub struct InnerStruct
      outline: value
outline: fn main"
            ),
            "singleton editors should be exempt from hide-symbols mode"
        );
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.toggle_symbols(&ToggleSymbols, window, cx);
        assert_eq!(
            panel.hide_symbols_override, None,
            "toggling symbols in a singleton view should be a no-op and not arm the override"
        );
    });
}

#[gpui::test]
async fn test_project_search_matches_parse_only_when_shown(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let root = path!("/rust-analyzer");
    populate_with_test_ra_project(&fs, root).await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, cx| {
        project.languages().set_theme(cx.theme().clone());
        project.languages().add(rust_lang());
    });
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });
    perform_project_search(&search_view, "param_names_for_lifetime_elision_hints", cx);
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    let unparsed_buffers = search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .read(cx)
            .buffer()
            .read(cx)
            .all_buffers()
            .into_iter()
            .filter(|buffer| buffer.read(cx).is_parsing_deferred())
            .count()
    });
    assert!(
        unparsed_buffers > 0,
        "search mode should not parse files that nothing displays"
    );

    cx.draw(Default::default(), size(px(1000.), px(2000.)), |_, _| {
        div().size_full().child(outline_panel.clone())
    });
    cx.run_until_parked();
    outline_panel.read_with(cx, |outline_panel, _| {
        let rows_without_text = outline_panel
            .cached_entries
            .iter()
            .filter(|cached_entry| match &cached_entry.entry {
                PanelEntry::Search(search_entry) => search_entry.render_data.get().is_none(),
                _ => false,
            })
            .count();
        assert_eq!(
            rows_without_text, 0,
            "match text should not wait for parsing"
        );
    });

    for _ in 0..3 {
        cx.executor()
            .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
        cx.run_until_parked();
        cx.draw(Default::default(), size(px(1000.), px(2000.)), |_, _| {
            div().size_full().child(outline_panel.clone())
        });
    }
    cx.run_until_parked();

    outline_panel.read_with(cx, |outline_panel, _| {
        let highlight_counts = outline_panel
            .cached_entries
            .iter()
            .filter_map(|cached_entry| match &cached_entry.entry {
                PanelEntry::Search(search_entry) => Some(
                    search_entry
                        .render_data
                        .get()
                        .and_then(|search_data| search_data.highlights_data.get())
                        .map_or(0, |highlights| highlights.len()),
                ),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(highlight_counts.len(), 9);
        assert!(
            highlight_counts.iter().all(|count| *count > 0),
            "every search match should be syntax highlighted: {highlight_counts:?}"
        );
    });
}

#[gpui::test]
async fn test_outlines_are_fetched_when_search_mode_ends(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        "/test",
        json!({ "main.rs": "fn main() {\n    let value = 1;\n}\n" }),
    )
    .await;
    let project = Project::test(fs.clone(), ["/test".as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);

    let editor = workspace
        .update_in(cx, |workspace, window, cx| {
            workspace.open_abs_path(
                PathBuf::from("/test/main.rs"),
                OpenOptions {
                    visible: Some(OpenVisible::All),
                    ..OpenOptions::default()
                },
                window,
                cx,
            )
        })
        .await
        .unwrap()
        .downcast::<Editor>()
        .unwrap();
    let search_bar = workspace.update_in(cx, |_, window, cx| {
        cx.new(|cx| {
            let mut search_bar = BufferSearchBar::new(None, window, cx);
            search_bar.set_active_pane_item(Some(&editor), window, cx);
            search_bar.show(window, cx);
            search_bar
        })
    });
    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("value", None, true, window, cx)
        })
        .await
        .unwrap();
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();
    let buffer_id = editor.read_with(cx, |editor, cx| {
        editor
            .buffer()
            .read(cx)
            .as_singleton()
            .expect("single file editor")
            .read(cx)
            .remote_id()
    });
    outline_panel.update(cx, |outline_panel, _| {
        assert!(matches!(outline_panel.mode, ItemsDisplayMode::Search(_)));
        assert!(matches!(
            outline_panel
                .buffers
                .get(&buffer_id)
                .map(|buffer| &buffer.outlines),
            Some(OutlineState::NotFetched)
        ));
    });

    search_bar
        .update_in(cx, |search_bar, window, cx| {
            search_bar.search("no_such_text", None, true, window, cx)
        })
        .await
        .unwrap();
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert!(matches!(outline_panel.mode, ItemsDisplayMode::Outline));
        let entries = display_entries(
            &project,
            &snapshot(outline_panel, cx),
            &outline_panel.cached_entries,
            outline_panel.selected_entry(),
            cx,
        );
        assert!(entries.contains("outline: fn main"), "{entries}");
    });
}

#[gpui::test(iterations = 10)]
async fn test_hide_symbols_hides_search_matches(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    let root = path!("/rust-analyzer");
    populate_with_test_ra_project(&fs, root).await;
    let project = Project::test(fs.clone(), [Path::new(root)], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    workspace.update_in(cx, |workspace, window, cx| {
        ProjectSearchView::deploy_search(workspace, &workspace::DeploySearch::default(), window, cx)
    });
    let search_view = workspace.update_in(cx, |workspace, _window, cx| {
        workspace
            .active_pane()
            .read(cx)
            .items()
            .find_map(|item| item.downcast::<ProjectSearchView>())
            .expect("Project search view expected to appear after new search event trigger")
    });

    let query = "param_names_for_lifetime_elision_hints";
    perform_project_search(&search_view, query, cx);
    search_view.update(cx, |search_view, cx| {
        search_view
            .results_editor()
            .update(cx, |results_editor, cx| {
                assert_eq!(
                    results_editor.display_text(cx).match_indices(query).count(),
                    9
                );
            });
    });

    let all_matches = r#"rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs
          search: match config.«param_names_for_lifetime_elision_hints» {
          search: allocated_lifetimes.push(if config.«param_names_for_lifetime_elision_hints» {
          search: Some(it) if config.«param_names_for_lifetime_elision_hints» => {
          search: InlayHintsConfig { «param_names_for_lifetime_elision_hints»: true, ..TEST_CONFIG },
      inlay_hints.rs
        search: pub «param_names_for_lifetime_elision_hints»: bool,
        search: «param_names_for_lifetime_elision_hints»: self
      static_index.rs
        search: «param_names_for_lifetime_elision_hints»: false,
    rust-analyzer/src/
      cli/
        analysis_stats.rs
          search: «param_names_for_lifetime_elision_hints»: true,
      config.rs
        search: «param_names_for_lifetime_elision_hints»: self"#
        .to_string();

    let select_first_in_all_matches = |line_to_select: &str| {
        assert!(
            all_matches.contains(line_to_select),
            "`{line_to_select}` was not found in all matches `{all_matches}`"
        );
        all_matches.replacen(
            line_to_select,
            &format!("{line_to_select}{SELECTED_MARKER}"),
            1,
        )
    };

    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();
    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            select_first_in_all_matches(
                "search: match config.«param_names_for_lifetime_elision_hints» {"
            )
        );
    });

    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(true);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert!(
            outline_panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "hide-symbols mode should hide search match rows, got {:#?}",
            outline_panel.cached_entries
        );
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
rust-analyzer/
  crates/
    ide/src/
      inlay_hints/
        fn_lifetime_fn.rs  <==== selected
      inlay_hints.rs
      static_index.rs
    rust-analyzer/src/
      cli/
        analysis_stats.rs
      config.rs"
            ),
            "directories and files should still render in hide-symbols mode, \
                 with the previously selected search match remapped to its file"
        );
    });

    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.toggle_symbols(&ToggleSymbols, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |outline_panel, cx| {
        assert!(
            outline_panel
                .cached_entries
                .iter()
                .any(|entry| matches!(entry.entry, PanelEntry::Search(_))),
            "toggling hide-symbols off should bring search match rows back"
        );
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                outline_panel.selected_entry(),
                cx,
            ),
            all_matches.replacen(
                "fn_lifetime_fn.rs",
                &format!("fn_lifetime_fn.rs{SELECTED_MARKER}"),
                1,
            ),
            "re-showing search matches should keep the remapped file row selected"
        );
    });
}

#[gpui::test]
async fn test_excerpt_outlines_scoped_to_excerpt_range(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        fn alpha() {
                            let one = 1;
                        }

                        fn beta() {
                            let two = 2;
                        }
                    "),
                "two.rs": indoc!("
                        struct Gamma {
                            field: i32,
                        }

                        fn delta() {}
                    "),
                "three.rs": indoc!("
                        mod epsilon {
                            fn zeta() {
                                let three = 3;
                            }
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    let buffer_three = open_buffer(&project, path!("/test/src/three.rs"), cx).await;

    add_multi_buffer_editor(
        &workspace,
        &project,
        &[
            (
                &buffer_one,
                vec![
                    language::Point::new(0, 0)..language::Point::new(2, 1),
                    language::Point::new(4, 0)..language::Point::new(6, 1),
                ],
            ),
            (
                &buffer_two,
                vec![language::Point::new(0, 0)..language::Point::new(2, 1)],
            ),
            (
                &buffer_three,
                vec![language::Point::new(2, 0)..language::Point::new(2, 22)],
            ),
        ],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |outline_panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(outline_panel, cx),
                &outline_panel.cached_entries,
                None,
                cx,
            ),
            indoc!(
                "
test/
  src/
    one.rs
        outline: fn alpha
        outline: fn beta
    three.rs
        outline: mod epsilon
          outline: fn zeta
    two.rs
        outline: struct Gamma
          outline: field"
            ),
            "each excerpt should only show outlines intersecting its range, \
                 without duplicating outlines from other excerpts of the same buffer \
                 and without outlines that lie outside every excerpt"
        );
    });

    let count = 256_u32;
    let text = (0..count)
        .map(|index| format!("fn needle_{index:04}() {{}}\n\n\n\n\n\n\n\n"))
        .collect::<String>();
    buffer_one.update(cx, |buffer, cx| {
        buffer.edit([(0..buffer.len(), text)], None, cx);
    });
    let excerpts = (0..count)
        .step_by(2)
        .map(|index| language::Point::new(index * 8, 0)..language::Point::new(index * 8 + 1, 0))
        .collect::<Vec<_>>();
    let editor = add_multi_buffer_editor(&workspace, &project, &[(&buffer_one, excerpts)], cx);
    wait_for_outline_tasks(&outline_panel, cx).await;
    outline_panel.read_with(cx, |panel, _| {
        assert_eq!(
            panel
                .cached_entries
                .iter()
                .filter_map(|cached| match &cached.entry {
                    PanelEntry::Outline(OutlineEntry::Outline(outline)) =>
                        Some(outline.text.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            (0..count)
                .step_by(2)
                .map(|index| format!("fn needle_{index:04}"))
                .collect::<Vec<_>>(),
        );
    });
    let search_bar = cx.update(|window, cx| {
        cx.new(|cx| {
            let mut search_bar = BufferSearchBar::new(None, window, cx);
            search_bar.set_active_pane_item(Some(&editor), window, cx);
            search_bar.show(window, cx);
            search_bar
        })
    });
    for dense in [false, true] {
        if dense {
            editor.update(cx, |editor, cx| {
                editor.buffer().update(cx, |multibuffer, cx| {
                    multibuffer.set_excerpts_for_buffer(
                        buffer_one.clone(),
                        [language::Point::default()..buffer_one.read(cx).max_point()],
                        0,
                        cx,
                    );
                });
            });
        }
        search_bar
            .update_in(cx, |search_bar, window, cx| {
                search_bar.search("needle", None, true, window, cx)
            })
            .await
            .unwrap();
        wait_for_outline_tasks(&outline_panel, cx).await;
        outline_panel.update(cx, |panel, cx| {
            let snapshot = snapshot(panel, cx);
            assert_eq!(
                snapshot.excerpts().count(),
                if dense { 1 } else { count as usize / 2 }
            );
            let mut expected = indoc!(
                "
                    test/
                      src/
                        one.rs"
            )
            .to_string();
            for index in (0..count).step_by(if dense { 1 } else { 2 }) {
                expected.push_str(&format!("\n      search: fn «needle»_{index:04}() {{}}"));
            }
            assert_eq!(
                display_entries(&project, &snapshot, &panel.cached_entries, None, cx),
                expected
            );
        });
    }
}

#[gpui::test]
async fn test_simultaneous_hide_symbols_and_depth_settings_change(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        pub fn one() {
                            let x = 1;
                        }
                    "),
                "two.rs": indoc!("
                        pub struct Two {
                            field: i32,
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_one, Vec::new()), (&buffer_two, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .any(|entry| matches!(entry.entry, PanelEntry::Outline(OutlineEntry::Outline(_)))),
            "expected outline rows before the settings change"
        );
        assert_eq!(
            panel
                .collapsed_entries
                .iter()
                .filter(|entry| matches!(entry, CollapsedEntry::Outline(..)))
                .count(),
            0,
            "no outline should be collapsed at the default expansion depth"
        );
    });

    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(true);
        settings.expand_outlines_with_depth = Some(0);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "hide-symbols mode should only show fs entries, got {:#?}",
            panel.cached_entries
        );
        assert_eq!(
            panel
                .collapsed_entries
                .iter()
                .filter(|entry| matches!(entry, CollapsedEntry::Outline(..)))
                .count(),
            1,
            "a depth change arriving together with a hide-symbols change should still \
                 collapse the only outline with children (struct Two)"
        );
    });

    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(false);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(500));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                None,
                cx
            ),
            indoc!(
                "
test/
  src/
    one.rs
        outline: pub fn one
    two.rs
        outline: pub struct Two"
            ),
            "after re-showing symbols, the depth applied during the combined settings \
                 change should keep struct Two collapsed, hiding its field"
        );
    });
}

#[gpui::test]
async fn test_filtered_symbol_selection_survives_hide_symbols(cx: &mut TestAppContext) {
    init_test(cx);

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        fn alpha() {
                            let one = 1;
                        }
                    "),
                "two.rs": indoc!("
                        pub struct Two {
                            field: i32,
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_one, Vec::new()), (&buffer_two, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.filter_editor.update(cx, |filter_editor, cx| {
            filter_editor.set_text("alpha", window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    let alpha_outline = outline_panel.read_with(cx, |panel, _cx| {
        panel
            .cached_entries
            .iter()
            .find_map(|entry| match &entry.entry {
                PanelEntry::Outline(OutlineEntry::Outline(outline))
                    if outline.text == "fn alpha" =>
                {
                    Some(entry.entry.clone())
                }
                _ => None,
            })
            .expect("expected the filtered view to contain the `fn alpha` outline")
    });
    outline_panel.update_in(cx, |panel, window, cx| {
        panel.select_entry(alpha_outline, true, window, cx);
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.toggle_symbols(&ToggleSymbols, window, cx);
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update_in(cx, |panel, window, cx| {
        assert_eq!(
            panel.cached_entries.len(),
            0,
            "hiding symbols with a symbol-only filter should show an empty list, got {:#?}",
            panel.cached_entries
        );
        let buffer_one_id = buffer_one.read(cx).remote_id();
        match panel.selected_entry() {
            Some(PanelEntry::Fs(FsEntry::File(file))) => assert_eq!(
                file.buffer_id, buffer_one_id,
                "the filtered outline selection should remap to its containing file"
            ),
            other => panic!("expected the file row of one.rs to be selected, got {other:?}"),
        }
        panel.select_next(&SelectNext, window, cx);
        panel.select_previous(&SelectPrevious, window, cx);
    });

    outline_panel.update_in(cx, |panel, window, cx| {
        panel.filter_editor.update(cx, |filter_editor, cx| {
            filter_editor.set_text("", window, cx);
        });
    });
    cx.executor()
        .advance_clock(UPDATE_DEBOUNCE + Duration::from_millis(100));
    cx.run_until_parked();

    outline_panel.update(cx, |panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                panel.selected_entry(),
                cx,
            ),
            indoc!(
                "
test/
  src/
    one.rs  <==== selected
    two.rs"
            ),
            "clearing the filter should reveal the remapped file row still selected"
        );
    });
}

#[gpui::test]
async fn test_default_depth_applies_to_all_buffers(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .outline_panel
                    .get_or_insert_default()
                    .expand_outlines_with_depth = Some(0);
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        mod alpha {
                            fn a() {}
                        }
                    "),
                "two.rs": indoc!("
                        pub struct Two {
                            field: i32,
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_one, Vec::new()), (&buffer_two, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |panel, cx| {
        assert_eq!(
            panel
                .collapsed_entries
                .iter()
                .filter(|entry| matches!(entry, CollapsedEntry::Outline(..)))
                .count(),
            2,
            "the default expansion depth should collapse parent outlines in every \
                 buffer of the multi-buffer, not just the first fetched one"
        );
        assert_eq!(
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                None,
                cx
            ),
            indoc!(
                "
test/
  src/
    one.rs
        outline: mod alpha
    two.rs
        outline: pub struct Two"
            ),
            "both files should render only their collapsed parent outlines"
        );
    });
}

#[gpui::test]
async fn test_depth_change_while_symbols_hidden_applies_on_reveal(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .outline_panel
                    .get_or_insert_default()
                    .multi_buffer_hide_symbols = Some(true);
            });
        });
    });

    let fs = FakeFs::new(cx.background_executor.clone());
    fs.insert_tree(
        path!("/test"),
        json!({
            "src": {
                "one.rs": indoc!("
                        mod alpha {
                            fn a() {}
                        }
                    "),
                "two.rs": indoc!("
                        pub struct Two {
                            field: i32,
                        }
                    "),
            }
        }),
    )
    .await;

    let project = Project::test(fs.clone(), [path!("/test").as_ref()], cx).await;
    project.read_with(cx, |project, _| project.languages().add(rust_lang()));
    let (window, workspace) = add_outline_panel(&project, cx).await;
    let cx = &mut VisualTestContext::from_window(window.into(), cx);
    let outline_panel = outline_panel(&workspace, cx);
    outline_panel.update_in(cx, |outline_panel, window, cx| {
        outline_panel.set_active(true, window, cx)
    });

    let buffer_one = open_buffer(&project, path!("/test/src/one.rs"), cx).await;
    let buffer_two = open_buffer(&project, path!("/test/src/two.rs"), cx).await;
    add_multi_buffer_editor(
        &workspace,
        &project,
        &[(&buffer_one, Vec::new()), (&buffer_two, Vec::new())],
        cx,
    );
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |panel, _cx| {
        assert!(
            panel
                .cached_entries
                .iter()
                .all(|entry| matches!(entry.entry, PanelEntry::Fs(_) | PanelEntry::FoldedDirs(_))),
            "symbols should be hidden and outlines unfetched before the settings change"
        );
    });

    update_outline_panel_settings(cx, |settings| {
        settings.multi_buffer_hide_symbols = Some(false);
        settings.expand_outlines_with_depth = Some(0);
    });
    wait_for_outline_tasks(&outline_panel, cx).await;

    outline_panel.update(cx, |panel, cx| {
        assert_eq!(
            display_entries(
                &project,
                &snapshot(panel, cx),
                &panel.cached_entries,
                None,
                cx
            ),
            indoc!(
                "
test/
  src/
    one.rs
        outline: mod alpha
    two.rs
        outline: pub struct Two"
            ),
            "a depth change while symbols were hidden should apply to outlines \
                 fetched after the symbols are shown again"
        );
    });
}

struct ClickTestRow(Entity<OutlinePanel>, PanelEntry);

impl Render for ClickTestRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.update(cx, |panel, cx| {
            let editor_focus = panel
                .active_editor()
                .expect("active editor")
                .focus_handle(cx);
            let row = match &self.1 {
                PanelEntry::Fs(entry) => panel.render_entry(entry, 0, None, window, cx),
                PanelEntry::FoldedDirs(entry) => {
                    panel.render_folded_dirs(entry, 0, None, window, cx)
                }
                PanelEntry::Outline(OutlineEntry::Outline(entry)) => {
                    panel.render_outline(entry, 0, None, window, cx)
                }
                PanelEntry::Outline(OutlineEntry::Excerpt(entry)) => panel
                    .render_excerpt(entry, 0, window, cx)
                    .expect("excerpt row"),
                PanelEntry::Search(_) => panic!("unexpected search row"),
            }
            .w(px(400.))
            .track_focus(&panel.focus_handle)
            .debug_selector(|| "click-test-row".to_owned());
            div()
                .child(row)
                .child(div().id("editor-focus").track_focus(&editor_focus))
        })
    }
}

fn render_outline_row(
    panel: &Entity<OutlinePanel>,
    entry: &PanelEntry,
    cx: &mut VisualTestContext,
) -> Bounds<Pixels> {
    cx.update(|window, cx| {
        window.replace_root(cx, |_, _| ClickTestRow(panel.clone(), entry.clone()));
        panel.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    cx.debug_bounds("click-test-row").expect("rendered row")
}

fn click_outline_row(
    panel: &Entity<OutlinePanel>,
    entry: &PanelEntry,
    click_arrow: bool,
    click_count: usize,
    cx: &mut VisualTestContext,
) {
    let bounds = render_outline_row(panel, entry, cx);
    let position = point(
        if click_arrow {
            bounds.left() + px(15.)
        } else {
            bounds.center().x
        },
        bounds.center().y,
    );
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count,
        ..MouseDownEvent::default()
    });
    cx.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count,
        ..MouseUpEvent::default()
    });
}

fn click_test_selection(
    editor: &Entity<Editor>,
    cx: &mut VisualTestContext,
) -> (BufferId, Range<language::Point>) {
    editor.read_with(cx, |editor, cx| {
        let snapshot = editor.buffer().read(cx).snapshot(cx);
        let [selection] = editor.selections.disjoint_anchors() else {
            panic!("one selection");
        };
        let (start, buffer) = snapshot
            .anchor_to_buffer_anchor(selection.start)
            .expect("selection start");
        let (end, _) = snapshot
            .anchor_to_buffer_anchor(selection.end)
            .expect("selection end");
        assert_eq!(start.buffer_id, end.buffer_id);
        assert_eq!(selection.head(), selection.end);
        (start.buffer_id, (start..end).to_point(buffer))
    })
}
