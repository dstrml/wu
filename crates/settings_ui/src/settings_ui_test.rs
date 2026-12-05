use super::*;

impl SettingsWindow {
    fn navbar_entry(&self) -> usize {
        self.navbar_entry
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_bar = cx.new(|cx| Editor::single_line(window, cx));
        let dummy_page = SettingsPage {
            title: "Test",
            items: Box::new([]),
        };
        Self {
            title_bar: None,
            original_window: None,
            worktree_root_dirs: HashMap::default(),
            files: Vec::default(),
            current_file: SettingsUiFile::User,
            project_setting_file_buffers: HashMap::default(),
            pages: vec![dummy_page],
            search_bar,
            navbar_entry: 0,
            navbar_entries: Vec::default(),
            navbar_scroll_handle: UniformListScrollHandle::default(),
            navbar_focus_subscriptions: Vec::default(),
            filter_table: Vec::default(),
            pages_with_feature_off: Vec::new(),
            has_query: false,
            content_handles: Vec::default(),
            search_task: None,
            sub_page_stack: Vec::default(),
            opening_link: false,
            focus_handle: cx.focus_handle(),
            navbar_focus_handle: NonFocusableHandle::new(
                NAVBAR_CONTAINER_TAB_INDEX,
                false,
                window,
                cx,
            ),
            content_focus_handle: NonFocusableHandle::new(
                CONTENT_CONTAINER_TAB_INDEX,
                false,
                window,
                cx,
            ),
            files_focus_handle: cx.focus_handle(),
            search_index: None,
            list_state: ListState::new(0, gpui::ListAlignment::Top, px(0.0)),
            bottom_spacer_height: px(0.),
            regex_validation_error: None,
            last_copied_link_path: None,
        }
    }
}

impl PartialEq for NavBarEntry {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
            && self.is_root == other.is_root
            && self.expanded == other.expanded
            && self.page_index == other.page_index
            && self.item_index == other.item_index
        // ignoring focus_handle
    }
}

pub fn register_settings(cx: &mut App) {
    settings::init(cx);
    theme_settings::init(theme::LoadThemes::JustBase, cx);
    editor::init(cx);
    menu::init();
}

fn parse(input: &'static str, window: &mut Window, cx: &mut App) -> SettingsWindow {
    struct PageBuilder {
        title: &'static str,
        items: Vec<SettingsPageItem>,
    }
    let mut page_builders: Vec<PageBuilder> = Vec::new();
    let mut expanded_pages = Vec::new();
    let mut selected_idx = None;
    let mut index = 0;
    let mut in_expanded_section = false;

    for mut line in input
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
    {
        if let Some(pre) = line.strip_suffix('*') {
            assert!(selected_idx.is_none(), "Only one selected entry allowed");
            selected_idx = Some(index);
            line = pre;
        }
        let (kind, title) = line.split_once(" ").unwrap();
        assert_eq!(kind.len(), 1);
        let kind = kind.chars().next().unwrap();
        if kind == 'v' {
            let page_idx = page_builders.len();
            expanded_pages.push(page_idx);
            page_builders.push(PageBuilder {
                title,
                items: vec![],
            });
            index += 1;
            in_expanded_section = true;
        } else if kind == '>' {
            page_builders.push(PageBuilder {
                title,
                items: vec![],
            });
            index += 1;
            in_expanded_section = false;
        } else if kind == '-' {
            page_builders
                .last_mut()
                .unwrap()
                .items
                .push(SettingsPageItem::SectionHeader(title));
            if selected_idx == Some(index) && !in_expanded_section {
                panic!("Items in unexpanded sections cannot be selected");
            }
            index += 1;
        } else {
            panic!(
                "Entries must start with one of 'v', '>', or '-'\n line: {}",
                line
            );
        }
    }

    let pages: Vec<SettingsPage> = page_builders
        .into_iter()
        .map(|builder| SettingsPage {
            title: builder.title,
            items: builder.items.into_boxed_slice(),
        })
        .collect();

    let mut settings_window = SettingsWindow {
        title_bar: None,
        original_window: None,
        worktree_root_dirs: HashMap::default(),
        files: Vec::default(),
        current_file: crate::SettingsUiFile::User,
        project_setting_file_buffers: HashMap::default(),
        pages,
        search_bar: cx.new(|cx| Editor::single_line(window, cx)),
        navbar_entry: selected_idx.expect("Must have a selected navbar entry"),
        navbar_entries: Vec::default(),
        navbar_scroll_handle: UniformListScrollHandle::default(),
        navbar_focus_subscriptions: vec![],
        filter_table: vec![],
        pages_with_feature_off: Vec::new(),
        sub_page_stack: vec![],
        opening_link: false,
        has_query: false,
        content_handles: vec![],
        search_task: None,
        focus_handle: cx.focus_handle(),
        navbar_focus_handle: NonFocusableHandle::new(NAVBAR_CONTAINER_TAB_INDEX, false, window, cx),
        content_focus_handle: NonFocusableHandle::new(
            CONTENT_CONTAINER_TAB_INDEX,
            false,
            window,
            cx,
        ),
        files_focus_handle: cx.focus_handle(),
        search_index: None,
        list_state: ListState::new(0, gpui::ListAlignment::Top, px(0.0)),
        bottom_spacer_height: px(0.),
        regex_validation_error: None,
        last_copied_link_path: None,
    };

    settings_window.build_filter_table();
    settings_window.build_navbar(cx);
    for expanded_page_index in expanded_pages {
        for entry in &mut settings_window.navbar_entries {
            if entry.page_index == expanded_page_index && entry.is_root {
                entry.expanded = true;
            }
        }
    }
    settings_window
}

#[track_caller]
fn check_navbar_toggle(
    before: &'static str,
    toggle_page: &'static str,
    after: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let mut settings_window = parse(before, window, cx);
    let toggle_page_idx = settings_window
        .pages
        .iter()
        .position(|page| page.title == toggle_page)
        .expect("page not found");
    let toggle_idx = settings_window
        .navbar_entries
        .iter()
        .position(|entry| entry.page_index == toggle_page_idx)
        .expect("page not found");
    settings_window.toggle_navbar_entry(toggle_idx);

    let expected_settings_window = parse(after, window, cx);

    pretty_assertions::assert_eq!(
        settings_window
            .visible_navbar_entries()
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>(),
        expected_settings_window
            .visible_navbar_entries()
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>(),
    );
    pretty_assertions::assert_eq!(
        settings_window.navbar_entries[settings_window.navbar_entry()],
        expected_settings_window.navbar_entries[expected_settings_window.navbar_entry()],
    );
}

macro_rules! check_navbar_toggle {
    ($name:ident, before: $before:expr, toggle_page: $toggle_page:expr, after: $after:expr) => {
        #[gpui::test]
        fn $name(cx: &mut gpui::TestAppContext) {
            let window = cx.add_empty_window();
            window.update(|window, cx| {
                register_settings(cx);
                check_navbar_toggle($before, $toggle_page, $after, window, cx);
            });
        }
    };
}

#[gpui::test]
fn scroll_selection_requires_a_visible_header(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let settings_window = cx.update(|window, cx| {
        register_settings(cx);
        cx.new(|cx| {
            let mut settings_window = parse("v Test\n- First*\n- Last", window, cx);
            settings_window.build_content_handles(window, cx);
            settings_window.list_state =
                ListState::new(0, gpui::ListAlignment::Top, px(0.)).measure_all();
            settings_window.reset_list_state();
            settings_window
        })
    });
    let list_state =
        settings_window.read_with(cx, |settings_window, _| settings_window.list_state.clone());
    let view = cx.update(|_, cx| cx.new(|_| TestSettingsPage(settings_window.clone())));
    draw_settings_page(&view, px(400.), px(400.), cx);
    let first_header_height = list_state.bounds_for_item(1).unwrap().size.height;
    for (height, header_top, expected_entry) in [
        (px(0.), px(22.), 1),
        (px(20.), px(22.), 1),
        (px(22.), px(22.), 1),
        (px(23.), px(22.), 2),
        (px(40.), px(24.), 2),
        (px(40.), px(25.), 1),
    ] {
        list_state.scroll_to(gpui::ListOffset {
            item_ix: 1,
            offset_in_item: first_header_height - header_top,
        });
        draw_settings_page(&view, px(400.), height, cx);
        let viewport = list_state.viewport_bounds();
        let last_header = list_state.bounds_for_item(2).unwrap();
        assert_eq!(viewport.size.height, height);
        assert_eq!(last_header.top() - viewport.top(), header_top);
        settings_window.read_with(cx, |settings_window, _| {
            assert_eq!(settings_window.navbar_entry, expected_entry);
        });
    }
}

#[gpui::test]
fn scroll_selection_tracks_reflow_without_spacer_changes(cx: &mut gpui::TestAppContext) {
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let setting = || {
            test_action_link(
                "Setting",
                Some("A setting with a long description. ".repeat(100)),
            )
        };
        settings_window_with_items(
            vec![
                SettingsPageItem::SectionHeader("First"),
                setting(),
                SettingsPageItem::SectionHeader("Last"),
                setting(),
            ],
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(900.), px(500.)));
    cx.run_until_parked();
    let list_state =
        settings_window.read_with(cx, |settings_window, _| settings_window.list_state.clone());
    let first_setting_height = list_state.bounds_for_item(2).unwrap().size.height;
    assert!(first_setting_height > list_state.viewport_bounds().size.height);
    settings_window.update(cx, |settings_window, cx| {
        assert_eq!(settings_window.bottom_spacer_height, px(0.));
        list_state.scroll_to(gpui::ListOffset {
            item_ix: 2,
            offset_in_item: first_setting_height - px(22.),
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(
        list_state.bounds_for_item(3).unwrap().top() - list_state.viewport_bounds().top(),
        px(22.)
    );
    settings_window.read_with(cx, |settings_window, _| {
        assert_eq!(settings_window.navbar_entry, 2);
    });

    for (width, expected_entry) in [(px(600.), 1), (px(900.), 2)] {
        cx.simulate_resize(gpui::size(width, px(500.)));
        cx.run_until_parked();
        let header_bounds = list_state.bounds_for_item(3).unwrap();
        let viewport = list_state.viewport_bounds();
        if width == px(600.) {
            assert!(header_bounds.top() > viewport.bottom());
        } else {
            assert_eq!(header_bounds.top() - viewport.top(), px(22.));
        }
        settings_window.read_with(cx, |settings_window, _| {
            assert_eq!(settings_window.bottom_spacer_height, px(0.));
            assert_eq!(settings_window.navbar_entry, expected_entry);
        });
    }

    let last_height = list_state.bounds_for_item(4).unwrap().size.height;
    settings_window.update(cx, |_, cx| {
        list_state.scroll_to(gpui::ListOffset {
            item_ix: 4,
            offset_in_item: last_height / 4.,
        });
        cx.notify();
    });
    assert_eq!(
        list_state.logical_scroll_top().offset_in_item,
        last_height / 4.
    );
    settings_window.update(cx, |settings_window, cx| {
        settings_window.pages[0].items[3] = test_action_link(
            "Setting",
            Some("A setting with a long description. ".repeat(200)),
        );
        list_state.remeasure();
        cx.notify();
    });
    let resized_height = list_state.bounds_for_item(4).unwrap().size.height;
    assert!(resized_height > last_height);
    assert_eq!(list_state.logical_scroll_top().item_ix, 4);
    assert_eq!(
        list_state.logical_scroll_top().offset_in_item,
        resized_height / 4.
    );
}

#[gpui::test]
fn tab_in_last_setting_keeps_focused_control_visible(cx: &mut gpui::TestAppContext) {
    let control_handles = Rc::new(RefCell::new(HashMap::<&'static str, FocusHandle>::new()));
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let app_state = AppState::test(cx);
        AppState::set_global(app_state, cx);
        cx.default_global::<SettingFieldRenderer>()
            .add_basic_renderer::<bool>({
                let control_handles = control_handles.clone();
                move |field, file, metadata, title, description, window, cx| {
                    // Titles are translated, and other tests switch the global language.
                    let key = field.json_path.unwrap_or_default();
                    let focus_handle = control_handles
                        .borrow_mut()
                        .entry(key)
                        .or_insert_with(|| cx.focus_handle())
                        .clone();
                    div()
                        .id("test-switch-bounds")
                        .track_focus(&focus_handle)
                        .debug_selector(move || key.to_string())
                        .child(render_toggle_button(
                            field,
                            file,
                            metadata,
                            title,
                            description,
                            window,
                            cx,
                        ))
                        .into_any_element()
                }
            });
        let git_integration = page_data::settings_data(cx)
            .into_iter()
            .flat_map(|page| Vec::from(page.items))
            .find(|item| match item {
                SettingsPageItem::DynamicItem(item) => {
                    item.discriminant.title == "Disable Git Integration"
                }
                _ => false,
            })
            .unwrap();
        let mut settings_window = settings_window_with_items(
            vec![
                SettingsPageItem::SectionHeader("First"),
                test_action_link(
                    "Preceding setting",
                    Some("A setting with a long description. ".repeat(100)),
                ),
                SettingsPageItem::SectionHeader("Last"),
                git_integration,
                SettingsPageItem::SectionHeader("Hidden"),
            ],
            window,
            cx,
        );
        settings_window.filter_table[0][4] = false;
        settings_window.reset_list_state();
        settings_window.setup_navbar_focus_subscriptions(window, cx);
        window.activate_window();
        settings_window
    });
    let list_state = settings_window.read_with(cx, |settings_window, _| {
        assert_eq!(settings_window.visible_page_items().count(), 4);
        assert_eq!(settings_window.list_state.item_count(), 6);
        settings_window.list_state.clone()
    });
    for (height, clipped) in [(500., false), (500., true), (260., true)] {
        cx.simulate_resize(gpui::size(px(900.), px(height)));
        cx.run_until_parked();
        settings_window.update(cx, |_, cx| {
            list_state.scroll_to_reveal_item(4);
            cx.notify();
        });
        cx.run_until_parked();
        let viewport = list_state.viewport_bounds();
        if clipped {
            let status_bounds = cx.debug_bounds("git.enable_status").unwrap();
            settings_window.update(cx, |_, cx| {
                list_state.scroll_by(status_bounds.bottom() - viewport.bottom() + px(1.));
                cx.notify();
            });
            cx.run_until_parked();
        }
        let status_handle = control_handles.borrow()["git.enable_status"].clone();
        let diff_handle = control_handles.borrow()["git.enable_diff"].clone();
        cx.update(|window, cx| {
            status_handle.focus(window, cx);
            window.focus_next(cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| assert!(status_handle.contains_focused(window, cx)));
        let status_bounds = cx.debug_bounds("git.enable_status").unwrap();
        let initial_row_bounds = list_state.bounds_for_item(4).unwrap();
        let initial_offset = list_state.scroll_px_offset_for_scrollbar();
        assert!(status_bounds.top() >= viewport.top());
        assert!(status_bounds.bottom() <= viewport.bottom());
        if clipped {
            assert_eq!(status_bounds.bottom(), viewport.bottom() - px(1.));
            assert!(cx.debug_bounds("git.enable_diff").unwrap().top() > viewport.bottom());
        } else {
            assert!(initial_row_bounds.top() >= viewport.top());
            assert_eq!(initial_row_bounds.bottom(), viewport.bottom());
        }
        if height == 260. {
            assert!(initial_row_bounds.size.height > viewport.size.height);
        }

        cx.dispatch_action(menu::SelectNext);
        if !clipped {
            assert_eq!(list_state.scroll_px_offset_for_scrollbar(), initial_offset);
        }
        for _ in 0..2 {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
            });
            cx.run_until_parked();
        }
        cx.update(|window, cx| assert!(diff_handle.contains_focused(window, cx)));
        let diff_bounds = cx.debug_bounds("git.enable_diff").unwrap();
        assert_eq!(
            list_state.bounds_for_item(4).unwrap().bottom(),
            viewport.bottom()
        );
        assert!(diff_bounds.top() >= viewport.top());
        assert!(diff_bounds.bottom() <= viewport.bottom());
        if !clipped {
            assert_eq!(list_state.scroll_px_offset_for_scrollbar(), initial_offset);
        }
    }
}

#[gpui::test]
fn last_setting_preserves_focused_input_across_reflow(cx: &mut gpui::TestAppContext) {
    let editors = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update(|cx| {
        cx.observe_new({
            let editors = editors.clone();
            move |_: &mut Editor, _, cx| editors.borrow_mut().push(cx.weak_entity())
        })
    });
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let app_state = AppState::test(cx);
        AppState::set_global(app_state, cx);
        cx.default_global::<SettingFieldRenderer>()
            .add_basic_renderer::<String>(render_text_field);
        let setting = page_data::settings_data(cx)
            .into_iter()
            .flat_map(|page| Vec::from(page.items))
            .find(|item| match item {
                SettingsPageItem::SettingItem(item) => item.title == "Fallback Branch Name",
                _ => false,
            })
            .unwrap();
        window.activate_window();
        settings_window_with_items(
            vec![SettingsPageItem::SectionHeader("Last"), setting],
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(900.), px(500.)));
    let search_bar =
        settings_window.read_with(cx, |settings_window, _| settings_window.search_bar.clone());
    let editor = editors
        .borrow()
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|editor| editor != &search_bar)
        .unwrap();

    editor.update_in(cx, |editor, window, cx| {
        editor.focus_handle(cx).focus(window, cx);
        editor.set_text("unsaved-branch-name", window, cx);
    });
    for (width, height) in [(600., 300.), (900., 600.), (600., 500.)] {
        cx.simulate_resize(gpui::size(px(width), px(height)));
        settings_window.update(cx, |settings_window, cx| {
            settings_window.list_state.remeasure();
            cx.notify();
        });
        cx.run_until_parked();
        assert_eq!(editors.borrow().len(), 2);
        editor.update_in(cx, |editor, window, cx| {
            assert!(editor.is_focused(window));
            assert_eq!(editor.text(cx), "unsaved-branch-name");
        });
    }
}

#[gpui::test]
fn search_navigation_reaches_last_section(cx: &mut gpui::TestAppContext) {
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let mut settings_window = parse("v First*\n- One\nv Second\n- First\n- Last", window, cx);
        let setting = |title, repetitions| {
            test_action_link(
                title,
                Some("Tall content for the preceding section. ".repeat(repetitions)),
            )
        };
        settings_window.pages[0].items = vec![
            SettingsPageItem::SectionHeader("One"),
            setting("Initial setting", 100),
        ]
        .into_boxed_slice();
        settings_window.pages[1].items = vec![
            SettingsPageItem::SectionHeader("First"),
            setting("Last setting", 30),
            SettingsPageItem::SectionHeader("Last"),
            setting("Last setting", 0),
        ]
        .into_boxed_slice();
        settings_window.build_filter_table();
        settings_window.build_navbar(cx);
        settings_window.navbar_entries[2].expanded = true;
        settings_window.build_content_handles(window, cx);
        settings_window.build_search_index();
        settings_window.list_state =
            ListState::new(0, gpui::ListAlignment::Top, px(0.)).measure_all();
        settings_window.reset_list_state();
        settings_window
    });
    cx.simulate_resize(gpui::size(px(900.), px(500.)));
    cx.run_until_parked();
    settings_window.update_in(cx, |settings_window, window, cx| {
        settings_window
            .search_bar
            .update(cx, |editor, cx| editor.set_text("last", window, cx));
        settings_window.update_matches(cx);
    });
    cx.run_until_parked();
    settings_window.read_with(cx, |settings_window, _| {
        assert_eq!(settings_window.navbar_entry, 4);
        let header = settings_window.list_state.bounds_for_item(3).unwrap();
        assert_eq!(
            header.top(),
            settings_window.list_state.viewport_bounds().top()
        );
    });
}

#[gpui::test]
fn navbar_selection_follows_content_scroll(cx: &mut gpui::TestAppContext) {
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        register_settings(cx);
        let mut settings_window = parse(
            r"
                > General
                - General
                v Window & Layout*
                - Status Bar
                - Title Bar
                - Tab Bar
                ",
            window,
            cx,
        );
        let setting = || test_action_link("Setting", None);
        settings_window.pages[1].items = vec![
            SettingsPageItem::SectionHeader("Status Bar"),
            setting(),
            SettingsPageItem::SectionHeader("Title Bar"),
            setting(),
            SettingsPageItem::SectionHeader("Tab Bar"),
            setting(),
        ]
        .into_boxed_slice();
        settings_window.build_filter_table();
        settings_window.build_navbar(cx);
        settings_window.navbar_entries[2].expanded = true;
        settings_window.reset_list_state();

        for (list_index, expected_entry) in [(0, 3), (2, 3), (3, 4), (4, 4), (6, 5), (1, 3)] {
            settings_window.list_state.scroll_to(gpui::ListOffset {
                item_ix: list_index,
                offset_in_item: px(0.),
            });
            settings_window.update_navbar_entry_from_scroll_position(window);
            assert_eq!(settings_window.navbar_entry, expected_entry);
        }

        settings_window.filter_table[1][..2].fill(false);
        settings_window.reset_list_state();
        settings_window.update_navbar_entry_from_scroll_position(window);
        assert_eq!(settings_window.navbar_entry, 4);

        settings_window.navbar_entries[2].expanded = false;
        settings_window.update_navbar_entry_from_scroll_position(window);
        assert_eq!(settings_window.navbar_entry, 2);

        settings_window.has_query = true;
        settings_window.update_navbar_entry_from_scroll_position(window);
        assert_eq!(settings_window.navbar_entry, 4);

        settings_window.sub_page_stack.push(SubPage::new(
            SubPageLink {
                title: "Details".into(),
                r#type: SubPageType::Other,
                description: None,
                search_aliases: &[],
                json_path: None,
                in_json: false,
                files: USER,
                render: |_, _, _, _| gpui::Empty.into_any_element(),
            },
            "Title Bar".into(),
        ));
        settings_window.list_state.scroll_to(gpui::ListOffset {
            item_ix: 3,
            offset_in_item: px(0.),
        });
        settings_window.update_navbar_entry_from_scroll_position(window);
        assert_eq!(settings_window.navbar_entry, 4);
        settings_window.sub_page_stack.clear();

        settings_window.filter_table[1].fill(false);
        settings_window.reset_list_state();
        settings_window.update_navbar_entry_from_scroll_position(window);
        assert_eq!(settings_window.navbar_entry, 2);
    });
}

#[gpui::test]
fn settings_content_keeps_a_visible_viewport(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let settings_window = cx.update(|window, cx| {
        register_settings(cx);
        cx.new(|cx| {
            settings_window_with_items(
                vec![
                    SettingsPageItem::SectionHeader("First"),
                    SettingsPageItem::SectionHeader("Last"),
                    test_action_link(
                        "Last setting",
                        Some(
                            "A long setting description that wraps as the window narrows. "
                                .repeat(8),
                        ),
                    ),
                ],
                window,
                cx,
            )
        })
    });
    let list_state =
        settings_window.read_with(cx, |settings_window, _| settings_window.list_state.clone());
    let view = cx.update(|_, cx| cx.new(|_| TestSettingsPage(settings_window.clone())));
    draw_settings_page(&view, px(400.), px(700.), cx);
    let last_height = list_state.bounds_for_item(3).unwrap().size.height;
    draw_settings_page(&view, px(400.), px(600.) + last_height * 2., cx);
    list_state.scroll_to(gpui::ListOffset {
        item_ix: 3,
        offset_in_item: px(0.),
    });
    draw_settings_page(&view, px(400.), px(600.) + last_height * 2., cx);
    draw_settings_page(&view, px(400.), px(600.) + last_height, cx);
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: point(px(200.), px(100.)),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -last_height)),
        ..gpui::ScrollWheelEvent::default()
    });
    draw_settings_page(&view, px(400.), px(600.), cx);
    let viewport = list_state.viewport_bounds();
    let last_item = list_state.bounds_for_item(3).unwrap();
    assert_eq!(last_item.top(), viewport.top());
    assert_eq!(last_item.size.height, last_height);
    assert_eq!(
        list_state.bounds_for_item(4).unwrap().bottom(),
        viewport.bottom()
    );
    list_state.scroll_to(gpui::ListOffset::default());

    for (width, height) in [
        (px(400.), px(400.)),
        (px(400.), px(250.)),
        (px(400.), px(600.)),
        (px(200.), px(250.)),
        (px(900.), px(600.)),
    ] {
        draw_settings_page(&view, width, height, cx);
        let viewport = list_state.viewport_bounds();
        assert_eq!(viewport.top(), px(40.));
        assert_eq!(viewport.size.height, height);
        let count = list_state.item_count();
        let last_item = list_state.bounds_for_item(count - 2).unwrap();
        let spacer = list_state.bounds_for_item(count - 1).unwrap();
        assert_eq!(
            spacer.size.height,
            (viewport.size.height - last_item.size.height).max(px(0.))
        );
        if width == px(200.) {
            assert_eq!(spacer.size.height, px(0.));
        } else if width == px(900.) {
            assert!(spacer.size.height > px(0.));
        }
        list_state.scroll_to(gpui::ListOffset {
            item_ix: count - 1,
            offset_in_item: px(0.),
        });
        draw_settings_page(&view, width, height, cx);
        assert_eq!(
            list_state.bounds_for_item(count - 2).unwrap().bottom() + spacer.size.height,
            viewport.bottom(),
        );
        list_state.scroll_to(gpui::ListOffset::default());
    }

    draw_settings_page(&view, px(400.), px(1.), cx);
    let last_item = list_state.bounds_for_item(3).unwrap();
    assert!(last_item.top() > list_state.viewport_bounds().bottom());
    settings_window.update(cx, |settings_window, _| {
        settings_window.pages[0].items[2] = test_action_link(
            "Last setting",
            Some("A long setting description that wraps as the window narrows. ".repeat(16)),
        );
    });
    draw_settings_page(&view, px(400.), px(1.), cx);
    assert!(list_state.bounds_for_item(3).unwrap().size.height > last_item.size.height);
}

#[gpui::test]
fn navbar_navigation_reaches_last_section(cx: &mut gpui::TestAppContext) {
    enum ScrollInput {
        Wheel,
        Scrollbar,
        Keyboard,
    }

    let cx = cx.add_empty_window();
    let settings_window = cx.update(|window, cx| {
        register_settings(cx);
        cx.new(|cx| {
            let mut settings_window =
                parse("v First*\n- One\nv Second\n- First\n- Last", window, cx);
            settings_window.build_content_handles(window, cx);
            settings_window.list_state =
                ListState::new(0, gpui::ListAlignment::Top, px(0.)).measure_all();
            settings_window.reset_list_state();
            settings_window
        })
    });
    let list_state =
        settings_window.read_with(cx, |settings_window, _| settings_window.list_state.clone());
    let view = cx.update(|_, cx| cx.new(|_| TestSettingsPage(settings_window.clone())));
    for target in [4, 1, 4] {
        settings_window.update_in(cx, |settings_window, window, cx| {
            settings_window.open_and_scroll_to_navbar_entry(target, None, false, window, cx);
        });
        draw_settings_page(&view, px(400.), px(400.), cx);
        settings_window.read_with(cx, |settings_window, _| {
            assert_eq!(settings_window.navbar_entry, target);
            if target == 4 {
                let header = list_state.bounds_for_item(2).unwrap();
                assert_eq!(header.top(), list_state.viewport_bounds().top());
            }
        });
    }
    for input in [
        ScrollInput::Wheel,
        ScrollInput::Scrollbar,
        ScrollInput::Keyboard,
    ] {
        list_state.scroll_to(gpui::ListOffset::default());
        draw_settings_page(&view, px(400.), px(400.), cx);
        settings_window.update_in(cx, |settings_window, window, cx| {
            settings_window.scroll_to_content_item(1, window, cx);
        });
        let expected_offset = match input {
            ScrollInput::Wheel => {
                cx.simulate_event(gpui::ScrollWheelEvent {
                    position: point(px(200.), px(100.)),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-32.))),
                    ..gpui::ScrollWheelEvent::default()
                });
                px(-32.)
            }
            ScrollInput::Scrollbar => {
                list_state.set_offset_from_scrollbar(point(px(0.), px(-32.)));
                px(-32.)
            }
            ScrollInput::Keyboard => {
                list_state.scroll_to_reveal_item(0);
                px(0.)
            }
        };
        assert_eq!(
            list_state.scroll_px_offset_for_scrollbar().y,
            expected_offset
        );
        draw_settings_page(&view, px(400.), px(500.), cx);
        assert_eq!(
            list_state.scroll_px_offset_for_scrollbar().y,
            expected_offset
        );
    }
    settings_window.read_with(cx, |settings_window, _| {
        assert_eq!(settings_window.navbar_entry, 3)
    });
}
#[gpui::test]
fn navbar_focus_navigation_reaches_last_section(cx: &mut gpui::TestAppContext) {
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let mut this = parse("v First*\n- One\nv Second\n- First\n- Last", window, cx);
        this.pages[0].items = vec![
            SettingsPageItem::SectionHeader("One"),
            test_action_link(
                "Tall final row",
                Some("A setting with a long description. ".repeat(8)),
            ),
        ]
        .into_boxed_slice();
        this.build_filter_table();
        this.build_content_handles(window, cx);
        this.list_state = ListState::new(0, gpui::ListAlignment::Top, px(0.)).measure_all();
        this.reset_list_state();
        this.setup_navbar_focus_subscriptions(window, cx);
        window.activate_window();
        this
    });
    cx.simulate_resize(gpui::size(px(900.), px(500.)));
    cx.run_until_parked();
    for target in [4, 1, 4] {
        settings_window.update_in(cx, |settings_window, window, cx| {
            settings_window.navbar_entries[target]
                .focus_handle
                .focus(window, cx);
        });
        for _ in 0..2 {
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
            });
            cx.run_until_parked();
        }
        settings_window.read_with(cx, |settings_window, _| {
            assert_eq!(settings_window.navbar_entry, target);
            if target == 4 {
                let header = settings_window.list_state.bounds_for_item(2).unwrap();
                assert_eq!(
                    header.top(),
                    settings_window.list_state.viewport_bounds().top()
                );
            }
        });
    }
}

check_navbar_toggle!(
    navbar_basic_open,
    before: r"
        v General
        - General
        - Privacy*
        v Project
        - Project Settings
        ",
    toggle_page: "General",
    after: r"
        > General*
        v Project
        - Project Settings
        "
);

check_navbar_toggle!(
    navbar_basic_close,
    before: r"
        > General*
        - General
        - Privacy
        v Project
        - Project Settings
        ",
    toggle_page: "General",
    after: r"
        v General*
        - General
        - Privacy
        v Project
        - Project Settings
        "
);

check_navbar_toggle!(
    navbar_basic_second_root_entry_close,
    before: r"
        > General
        - General
        - Privacy
        v Project
        - Project Settings*
        ",
    toggle_page: "Project",
    after: r"
        > General
        > Project*
        "
);

check_navbar_toggle!(
    navbar_toggle_subroot,
    before: r"
        v General Page
        - General
        - Privacy
        v Project
        - Worktree Settings Content*
        v AI
        - General
        > Appearance & Behavior
        ",
    toggle_page: "Project",
    after: r"
        v General Page
        - General
        - Privacy
        > Project*
        v AI
        - General
        > Appearance & Behavior
        "
);

check_navbar_toggle!(
    navbar_toggle_close_propagates_selected_index,
    before: r"
        v General Page
        - General
        - Privacy
        v Project
        - Worktree Settings Content
        v AI
        - General*
        > Appearance & Behavior
        ",
    toggle_page: "General Page",
    after: r"
        > General Page*
        v Project
        - Worktree Settings Content
        v AI
        - General
        > Appearance & Behavior
        "
);

check_navbar_toggle!(
    navbar_toggle_expand_propagates_selected_index,
    before: r"
        > General Page
        - General
        - Privacy
        v Project
        - Worktree Settings Content
        v AI
        - General*
        > Appearance & Behavior
        ",
    toggle_page: "General Page",
    after: r"
        v General Page*
        - General
        - Privacy
        v Project
        - Worktree Settings Content
        v AI
        - General
        > Appearance & Behavior
        "
);

#[gpui::test]
fn navbar_double_click_toggle(cx: &mut gpui::TestAppContext) {
    let (settings_window, cx) = cx.add_window_view(|window, cx| {
        register_settings(cx);
        let mut settings_window = parse(
            r"
                > General*
                - General
                - Privacy
                v Project
                - Project Settings
                ",
            window,
            cx,
        );
        settings_window.build_content_handles(window, cx);
        settings_window
    });

    settings_window.update_in(cx, |settings_window, window, cx| {
        let general_idx = settings_window
            .navbar_entries
            .iter()
            .position(|entry| entry.title == "General" && entry.is_root)
            .expect("General root entry should exist");
        let privacy_idx = settings_window
            .navbar_entries
            .iter()
            .position(|entry| entry.title == "Privacy" && !entry.is_root)
            .expect("Privacy nested entry should exist");

        let click_event = |click_count| {
            gpui::ClickEvent::Mouse(gpui::MouseClickEvent {
                down: gpui::MouseDownEvent {
                    button: gpui::MouseButton::Left,
                    click_count,
                    ..Default::default()
                },
                up: gpui::MouseUpEvent {
                    button: gpui::MouseButton::Left,
                    click_count,
                    ..Default::default()
                },
            })
        };

        assert!(
            !settings_window.toggle_navbar_entry_on_double_click(
                general_idx,
                &click_event(1),
                window,
                cx,
            ),
            "single-clicks should use the normal navigation path"
        );
        assert!(!settings_window.navbar_entries[general_idx].expanded);

        assert!(settings_window.toggle_navbar_entry_on_double_click(
            general_idx,
            &click_event(2),
            window,
            cx,
        ));
        assert!(settings_window.navbar_entries[general_idx].expanded);

        assert!(
            !settings_window.toggle_navbar_entry_on_double_click(
                general_idx,
                &click_event(3),
                window,
                cx,
            ),
            "triple-clicks should not toggle the entry again"
        );
        assert!(settings_window.navbar_entries[general_idx].expanded);

        assert!(!settings_window.toggle_navbar_entry_on_double_click(
            privacy_idx,
            &click_event(2),
            window,
            cx,
        ));
    });
}

#[gpui::test]
async fn test_settings_window_shows_worktrees_from_multiple_workspaces(
    cx: &mut gpui::TestAppContext,
) {
    use project::Project;
    use serde_json::json;

    cx.update(|cx| {
        register_settings(cx);
    });

    let app_state = cx.update(|cx| {
        let app_state = AppState::test(cx);
        AppState::set_global(app_state.clone(), cx);
        app_state
    });

    let fake_fs = app_state.fs.as_fake();

    fake_fs
        .insert_tree(
            "/workspace1",
            json!({
                "worktree_a": {
                    "file1.rs": "fn main() {}"
                },
                "worktree_b": {
                    "file2.rs": "fn test() {}"
                }
            }),
        )
        .await;

    fake_fs
        .insert_tree(
            "/workspace2",
            json!({
                "worktree_c": {
                    "file3.rs": "fn foo() {}"
                }
            }),
        )
        .await;

    let project1 = cx.update(|cx| {
        Project::local(
            app_state.client.clone(),
            app_state.node_runtime.clone(),
            app_state.user_store.clone(),
            app_state.languages.clone(),
            app_state.fs.clone(),
            None,
            project::LocalProjectFlags::default(),
            cx,
        )
    });

    project1
        .update(cx, |project, cx| {
            project.find_or_create_worktree("/workspace1/worktree_a", true, cx)
        })
        .await
        .expect("Failed to create worktree_a");
    project1
        .update(cx, |project, cx| {
            project.find_or_create_worktree("/workspace1/worktree_b", true, cx)
        })
        .await
        .expect("Failed to create worktree_b");

    let project2 = cx.update(|cx| {
        Project::local(
            app_state.client.clone(),
            app_state.node_runtime.clone(),
            app_state.user_store.clone(),
            app_state.languages.clone(),
            app_state.fs.clone(),
            None,
            project::LocalProjectFlags::default(),
            cx,
        )
    });

    project2
        .update(cx, |project, cx| {
            project.find_or_create_worktree("/workspace2/worktree_c", true, cx)
        })
        .await
        .expect("Failed to create worktree_c");

    let (_multi_workspace1, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            Workspace::new(
                Default::default(),
                project1.clone(),
                app_state.clone(),
                window,
                cx,
            )
        });
        MultiWorkspace::new(workspace, window, cx)
    });

    let (_multi_workspace2, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            Workspace::new(
                Default::default(),
                project2.clone(),
                app_state.clone(),
                window,
                cx,
            )
        });
        MultiWorkspace::new(workspace, window, cx)
    });

    let workspace2_handle = cx.window_handle().downcast::<MultiWorkspace>().unwrap();

    cx.run_until_parked();

    let (settings_window, cx) =
        cx.add_window_view(|window, cx| SettingsWindow::new(Some(workspace2_handle), window, cx));

    cx.run_until_parked();

    settings_window.read_with(cx, |settings_window, _| {
        let worktree_names: Vec<_> = settings_window
            .worktree_root_dirs
            .values()
            .cloned()
            .collect();

        assert!(
            worktree_names.iter().any(|name| name == "worktree_a"),
            "Should contain worktree_a from workspace1, but found: {:?}",
            worktree_names
        );
        assert!(
            worktree_names.iter().any(|name| name == "worktree_b"),
            "Should contain worktree_b from workspace1, but found: {:?}",
            worktree_names
        );
        assert!(
            worktree_names.iter().any(|name| name == "worktree_c"),
            "Should contain worktree_c from workspace2, but found: {:?}",
            worktree_names
        );

        assert_eq!(
            worktree_names.len(),
            3,
            "Should have exactly 3 worktrees from both workspaces, but found: {:?}",
            worktree_names
        );

        let project_files: Vec<_> = settings_window
            .files
            .iter()
            .filter_map(|(f, _)| match f {
                SettingsUiFile::Project((worktree_id, _)) => Some(*worktree_id),
                _ => None,
            })
            .collect();

        let unique_project_files: std::collections::HashSet<_> = project_files.iter().collect();
        assert_eq!(
            project_files.len(),
            unique_project_files.len(),
            "Should have no duplicate project files, but found duplicates. All files: {:?}",
            project_files
        );
    });
}

#[gpui::test]
async fn test_settings_window_updates_when_new_workspace_created(cx: &mut gpui::TestAppContext) {
    use project::Project;
    use serde_json::json;

    cx.update(|cx| {
        register_settings(cx);
    });

    let app_state = cx.update(|cx| {
        let app_state = AppState::test(cx);
        AppState::set_global(app_state.clone(), cx);
        app_state
    });

    let fake_fs = app_state.fs.as_fake();

    fake_fs
        .insert_tree(
            "/workspace1",
            json!({
                "worktree_a": {
                    "file1.rs": "fn main() {}"
                }
            }),
        )
        .await;

    fake_fs
        .insert_tree(
            "/workspace2",
            json!({
                "worktree_b": {
                    "file2.rs": "fn test() {}"
                }
            }),
        )
        .await;

    let project1 = cx.update(|cx| {
        Project::local(
            app_state.client.clone(),
            app_state.node_runtime.clone(),
            app_state.user_store.clone(),
            app_state.languages.clone(),
            app_state.fs.clone(),
            None,
            project::LocalProjectFlags::default(),
            cx,
        )
    });

    project1
        .update(cx, |project, cx| {
            project.find_or_create_worktree("/workspace1/worktree_a", true, cx)
        })
        .await
        .expect("Failed to create worktree_a");

    let (_multi_workspace1, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            Workspace::new(
                Default::default(),
                project1.clone(),
                app_state.clone(),
                window,
                cx,
            )
        });
        MultiWorkspace::new(workspace, window, cx)
    });

    let workspace1_handle = cx.window_handle().downcast::<MultiWorkspace>().unwrap();

    cx.run_until_parked();

    let (settings_window, cx) =
        cx.add_window_view(|window, cx| SettingsWindow::new(Some(workspace1_handle), window, cx));

    cx.run_until_parked();

    settings_window.read_with(cx, |settings_window, _| {
        assert_eq!(
            settings_window.worktree_root_dirs.len(),
            1,
            "Should have 1 worktree initially"
        );
    });

    let project2 = cx.update(|_, cx| {
        Project::local(
            app_state.client.clone(),
            app_state.node_runtime.clone(),
            app_state.user_store.clone(),
            app_state.languages.clone(),
            app_state.fs.clone(),
            None,
            project::LocalProjectFlags::default(),
            cx,
        )
    });

    project2
        .update(&mut cx.cx, |project, cx| {
            project.find_or_create_worktree("/workspace2/worktree_b", true, cx)
        })
        .await
        .expect("Failed to create worktree_b");

    let (_multi_workspace2, cx) = cx.add_window_view(|window, cx| {
        let workspace = cx.new(|cx| {
            Workspace::new(
                Default::default(),
                project2.clone(),
                app_state.clone(),
                window,
                cx,
            )
        });
        MultiWorkspace::new(workspace, window, cx)
    });

    cx.run_until_parked();

    settings_window.read_with(cx, |settings_window, _| {
        let worktree_names: Vec<_> = settings_window
            .worktree_root_dirs
            .values()
            .cloned()
            .collect();

        assert!(
            worktree_names.iter().any(|name| name == "worktree_a"),
            "Should contain worktree_a, but found: {:?}",
            worktree_names
        );
        assert!(
            worktree_names.iter().any(|name| name == "worktree_b"),
            "Should contain worktree_b from newly created workspace, but found: {:?}",
            worktree_names
        );

        assert_eq!(
            worktree_names.len(),
            2,
            "Should have 2 worktrees after new workspace created, but found: {:?}",
            worktree_names
        );

        let project_files: Vec<_> = settings_window
            .files
            .iter()
            .filter_map(|(f, _)| match f {
                SettingsUiFile::Project((worktree_id, _)) => Some(*worktree_id),
                _ => None,
            })
            .collect();

        let unique_project_files: std::collections::HashSet<_> = project_files.iter().collect();
        assert_eq!(
            project_files.len(),
            unique_project_files.len(),
            "Should have no duplicate project files, but found duplicates. All files: {:?}",
            project_files
        );
    });
}

fn settings_window_with_items(
    items: Vec<SettingsPageItem>,
    window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) -> SettingsWindow {
    let mut settings_window = SettingsWindow::test(window, cx);
    settings_window.pages[0].items = items.into_boxed_slice();
    settings_window.build_filter_table();
    settings_window.build_navbar(cx);
    settings_window.navbar_entries[0].expanded = true;
    settings_window.build_content_handles(window, cx);
    settings_window.list_state = ListState::new(0, gpui::ListAlignment::Top, px(0.)).measure_all();
    settings_window.reset_list_state();
    settings_window
}

fn test_action_link(title: &'static str, description: Option<String>) -> SettingsPageItem {
    SettingsPageItem::ActionLink(ActionLink {
        title,
        description: description.map(|description| &*description.leak()),
        button_text: "Change",
        on_click: Arc::new(|_, _, _| {}),
        files: USER,
    })
}

fn draw_settings_page(
    view: &Entity<TestSettingsPage>,
    width: Pixels,
    content_height: Pixels,
    cx: &mut gpui::VisualTestContext,
) {
    cx.draw(
        point(px(0.), px(0.)),
        gpui::size(width, content_height + px(40.)),
        |_, _| view.clone().into_any_element(),
    );
}

struct TestSettingsPage(Entity<SettingsWindow>);

impl Render for TestSettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .child(div().h(px(40.)).flex_shrink_0())
            .child(div().flex_1().min_h_0().size_full().child(self.0.update(
                cx,
                |settings_window, cx| {
                    settings_window
                        .render_current_page_items(window, cx)
                        .into_any_element()
                },
            )))
    }
}
