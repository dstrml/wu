use super::*;
use gpui::{
    Background, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, Modifiers,
    NoopTextSystem, PlatformTextSystem, RenderGlyphParams, RenderImage, ScrollDelta,
    ScrollWheelEvent, Size, TestAppContext, TestDispatcher, TextRenderingMode, TouchPhase,
    UpdateGlobal, VisualTestContext, size,
};
use language::{Language, LanguageConfig, LanguageMatcher, Rope};
use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

const WRAPPED_LINK_TABLE: &str = indoc::indoc! {r#"
        | # | Link |
        | --- | --- |
        | 1 | [https://zed.dev/docs/markdown/preview/tables/wrapped-link-hit-testing-and-selection](https://zed.dev/docs/markdown/preview/tables/wrapped-link-hit-testing-and-selection) |
        | 2 | [https://zed.dev/docs/editor/appearance/themes/configuring-editor-colors](https://zed.dev/docs/editor/appearance/themes/configuring-editor-colors) |
    "#};

fn wrapped_link_table_with_columns(
    column_count: usize,
    link_column: usize,
    alignment: &str,
) -> String {
    let mut headers = vec!["Value"; column_count];
    *headers
        .get_mut(link_column)
        .expect("link column should exist") = "Link";
    let mut source = format!(
        "Before\n\n| {} |\n| {} |\n",
        headers.join(" | "),
        vec![alignment; column_count].join(" | ")
    );
    for (number, url) in [
        (
            "1",
            "https://zed.dev/docs/markdown/preview/tables/wrapped-link-hit-testing-and-selection",
        ),
        (
            "2",
            "https://zed.dev/docs/editor/appearance/themes/configuring-editor-colors",
        ),
    ] {
        let mut cells = vec![number.to_string(); column_count];
        *cells
            .get_mut(link_column)
            .expect("link column should exist") = format!("[{url}]({url})");
        source.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    source.push_str("\nAfter");
    source
}

fn link_bounds_for_visual_rows(
    rendered: &RenderedText,
    link: &RenderedLink,
) -> Vec<Bounds<Pixels>> {
    let bounds = rendered.bounds_for_source_range(link.source_range.clone());
    assert!(!bounds.is_empty(), "link should have bounds: {link:?}");
    let mut row_tops = Vec::new();
    for line in rendered.lines.iter() {
        for (rendered_index, character) in line.layout.text().char_indices() {
            let source_index = line.source_index_for_rendered_index(rendered_index);
            if link.source_range.contains(&source_index) {
                // GPUI assigns wrap boundary indices to the preceding row, so use character ends.
                let position = line
                    .layout
                    .position_for_index(rendered_index + character.len_utf8())
                    .expect("link character should have a layout position");
                if row_tops.last() != Some(&position.y) {
                    row_tops.push(position.y);
                }
            }
        }
    }
    assert_eq!(bounds.len(), row_tops.len(), "missing link rows: {link:?}");
    for (bounds, row_top) in bounds.iter().zip(row_tops) {
        assert!(
            (bounds.top() - row_top).abs() < px(0.01),
            "bounds should cover every visual link row: {link:?}"
        );
    }
    bounds
}

fn assert_link_hit_testing(rendered: &RenderedText) {
    assert!(!rendered.links.is_empty(), "markdown should contain links");
    for link in rendered.links.iter() {
        for bounds in link_bounds_for_visual_rows(rendered, link) {
            let position = bounds.center();
            let source_index = rendered
                .source_index_for_position(position)
                .expect("position inside a link should hit text");
            assert_eq!(
                rendered.link_for_source_index(source_index),
                Some(link),
                "wrong link at {position:?}"
            );
        }
    }
}

fn assert_link_mouse_interactions(
    view: &Entity<LinkInteractionTestView>,
    rendered: &RenderedText,
    cx: &mut VisualTestContext,
) {
    assert!(!rendered.links.is_empty(), "markdown should contain links");
    let markdown = view.read_with(cx, |view, _| view.markdown.clone());
    let hovered_urls = view.read_with(cx, |view, _| view.hovered_urls.clone());
    let opened_urls = view.read_with(cx, |view, _| view.opened_urls.clone());
    let viewport =
        cx.update(|window, _| Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
    for link in rendered.links.iter() {
        for bounds in link_bounds_for_visual_rows(rendered, link) {
            let position = bounds.center();
            assert!(
                viewport.contains(&position),
                "link should be visible at {position:?}"
            );
            hovered_urls.borrow_mut().clear();
            opened_urls.borrow_mut().clear();
            markdown.read_with(cx, |markdown, _| assert!(markdown.pressed_link.is_none()));
            cx.simulate_mouse_move(position, None, Modifiers::default());
            assert_eq!(
                hovered_urls.borrow().as_slice(),
                &[Some(link.destination_url.clone())],
                "mouse move should report this link exactly once at {position:?}"
            );
            assert!(opened_urls.borrow().is_empty());
            cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
            assert!(opened_urls.borrow().is_empty());
            markdown.read_with(cx, |markdown, _| {
                assert_eq!(markdown.pressed_link.as_ref(), Some(link));
            });
            cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
            assert_eq!(
                opened_urls.borrow().as_slice(),
                std::slice::from_ref(&link.destination_url),
                "click should open this link exactly once at {position:?}"
            );
            markdown.read_with(cx, |markdown, _| assert!(markdown.pressed_link.is_none()));
        }
    }
}

fn assert_non_link_mouse_interactions(
    view: &Entity<LinkInteractionTestView>,
    rendered: &RenderedText,
    positions: impl IntoIterator<Item = Point<Pixels>>,
    cx: &mut VisualTestContext,
) {
    let hovered_urls = view.read_with(cx, |view, _| view.hovered_urls.clone());
    let opened_urls = view.read_with(cx, |view, _| view.opened_urls.clone());
    let viewport =
        cx.update(|window, _| Bounds::new(point(px(0.), px(0.)), window.viewport_size()));
    let mut checked_position_count = 0;
    for position in positions {
        checked_position_count += 1;
        assert!(
            viewport.contains(&position),
            "non-link position should be visible at {position:?}"
        );
        assert!(
            rendered
                .source_index_for_position(position)
                .ok()
                .and_then(|source_index| rendered.link_for_source_index(source_index))
                .is_none(),
            "position should not hit a link: {position:?}"
        );
        hovered_urls.borrow_mut().clear();
        opened_urls.borrow_mut().clear();
        cx.simulate_mouse_move(position, None, Modifiers::default());
        assert_eq!(hovered_urls.borrow().as_slice(), &[None]);
        assert!(opened_urls.borrow().is_empty());
        cx.simulate_click(position, Modifiers::default());
        assert!(opened_urls.borrow().is_empty());
    }
    assert!(
        checked_position_count > 0,
        "non-link positions should be tested"
    );
}

struct LinkInteractionTestView {
    markdown: Entity<Markdown>,
    rendered_text: Rc<RefCell<Option<RenderedText>>>,
    hovered_urls: Rc<RefCell<Vec<Option<SharedString>>>>,
    opened_urls: Rc<RefCell<Vec<SharedString>>>,
}

impl Render for LinkInteractionTestView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let hovered_urls = self.hovered_urls.clone();
        let opened_urls = self.opened_urls.clone();
        div().size_full().child(CapturingMarkdownElement {
            markdown_element: MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                .on_url_hover(move |url, _, _| hovered_urls.borrow_mut().push(url))
                .on_url_click(move |url, _, _| opened_urls.borrow_mut().push(url)),
            rendered_text: self.rendered_text.clone(),
        })
    }
}

fn open_link_interaction_test_window<'a>(
    source: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<LinkInteractionTestView>, &'a mut VisualTestContext) {
    ensure_theme_initialized(cx);
    let markdown = cx.new(|cx| Markdown::new(source.to_string().into(), None, None, cx));
    let (view, cx) = cx.add_window_view(move |_, _| LinkInteractionTestView {
        markdown,
        rendered_text: Rc::new(RefCell::new(None)),
        hovered_urls: Rc::new(RefCell::new(Vec::new())),
        opened_urls: Rc::new(RefCell::new(Vec::new())),
    });
    cx.simulate_resize(size(px(240.), px(1600.)));
    cx.run_until_parked();
    (view, cx)
}

struct TestWindow;

impl Render for TestWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct MarkdownTestView {
    markdown: Entity<Markdown>,
    style: MarkdownStyle,
    code_span_link: Option<CodeSpanLinkCallback>,
    rendered_text: Rc<RefCell<Option<RenderedText>>>,
}

impl Render for MarkdownTestView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut markdown_element = MarkdownElement::new(self.markdown.clone(), self.style.clone());
        if let Some(code_span_link) = self.code_span_link.clone() {
            markdown_element =
                markdown_element.on_code_span_link(move |text, cx| code_span_link(text, cx));
        }
        CapturingMarkdownElement {
            markdown_element: markdown_element.code_block_renderer(CodeBlockRenderer::Default {
                copy_button_visibility: CopyButtonVisibility::Hidden,
                wrap_button_visibility: WrapButtonVisibility::Hidden,
                border: false,
            }),
            rendered_text: self.rendered_text.clone(),
        }
    }
}

struct CapturingMarkdownElement {
    markdown_element: MarkdownElement,
    rendered_text: Rc<RefCell<Option<RenderedText>>>,
}

impl IntoElement for CapturingMarkdownElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CapturingMarkdownElement {
    type RequestLayoutState = RenderedMarkdown;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        self.markdown_element.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.markdown_element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.markdown_element
            .request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        rendered_markdown: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.markdown_element
            .prepaint(id, inspector_id, bounds, rendered_markdown, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        rendered_markdown: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.markdown_element.paint(
            id,
            inspector_id,
            bounds,
            rendered_markdown,
            hitbox,
            window,
            cx,
        );
        *self.rendered_text.borrow_mut() = Some(rendered_markdown.text.clone());
    }
}

fn ensure_theme_initialized(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
}

fn render_markdown_entity_in_view(
    markdown: Entity<Markdown>,
    style: MarkdownStyle,
    code_span_link: Option<CodeSpanLinkCallback>,
    width: Option<Pixels>,
    cx: &mut TestAppContext,
) -> RenderedText {
    let rendered_text = Rc::new(RefCell::new(None));
    let (_, cx) = cx.add_window_view({
        let rendered_text = rendered_text.clone();
        move |_, _| MarkdownTestView {
            markdown,
            style,
            code_span_link,
            rendered_text,
        }
    });
    if let Some(width) = width {
        cx.simulate_resize(size(width, px(600.)));
    }
    cx.run_until_parked();

    rendered_text
        .borrow()
        .clone()
        .expect("markdown should be rendered in the test view")
}

#[gpui::test]
fn test_code_block_controls_are_unique_across_markdown_entities(cx: &mut TestAppContext) {
    struct TestWindow;

    impl Render for TestWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct TestMarkdowns {
        first_markdown: Entity<Markdown>,
        second_markdown: Entity<Markdown>,
    }

    impl Render for TestMarkdowns {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(MarkdownElement::new(
                    self.first_markdown.clone(),
                    MarkdownStyle::default(),
                ))
                .child(MarkdownElement::new(
                    self.second_markdown.clone(),
                    MarkdownStyle::default(),
                ))
        }
    }

    ensure_theme_initialized(cx);

    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = "```sh\necho hello\n```";
    let first_markdown = cx.new(|cx| Markdown::new(markdown.into(), None, None, cx));
    let second_markdown = cx.new(|cx| Markdown::new(markdown.into(), None, None, cx));
    cx.run_until_parked();

    cx.draw(Default::default(), size(px(600.0), px(600.0)), |_, cx| {
        cx.new(|_| TestMarkdowns {
            first_markdown: first_markdown.clone(),
            second_markdown: second_markdown.clone(),
        })
        .into_any_element()
    });
}

#[gpui::test]
fn test_custom_code_block_renderer_frames_the_code(cx: &mut TestAppContext) {
    struct TestWindow;

    impl Render for TestWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct CustomMarkdown {
        markdown: Entity<Markdown>,
        seen: Arc<std::sync::Mutex<Vec<(String, String)>>>,
    }

    impl Render for CustomMarkdown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                .code_block_renderer(CodeBlockRenderer::Custom {
                    render: Arc::new(move |kind, parsed, _, metadata, _, _| {
                        let language = match kind {
                            CodeBlockKind::FencedLang(language) => language.to_string(),
                            _ => String::new(),
                        };
                        let code = parsed.source()[metadata.content_range].to_string();
                        seen.lock().expect("lock").push((language, code));
                        div().child("header")
                    }),
                    transform: None,
                    hide_body: None,
                })
        }
    }

    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx.new(|cx| Markdown::new("```rust\nfn main() {}\n```".into(), None, None, cx));
    cx.run_until_parked();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    cx.draw(Default::default(), size(px(600.0), px(600.0)), |_, cx| {
        cx.new(|_| CustomMarkdown {
            markdown: markdown.clone(),
            seen: seen.clone(),
        })
        .into_any_element()
    });
    assert_eq!(
        seen.lock().expect("lock").first(),
        Some(&("rust".to_string(), "fn main() {}\n".to_string()))
    );
}

#[gpui::test]
fn test_code_block_preview_draws_over_its_code_block(cx: &mut TestAppContext) {
    struct TestWindow;

    impl Render for TestWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct PreviewMarkdown {
        markdown: Entity<Markdown>,
        seen: Arc<std::sync::Mutex<Vec<String>>>,
        hide_code: bool,
        scrolls_sideways: bool,
    }

    impl Render for PreviewMarkdown {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.seen.clone();
            let hide_code = self.hide_code;
            let style = MarkdownStyle {
                code_block_overflow_x_scroll: self.scrolls_sideways,
                ..Default::default()
            };
            div()
                .debug_selector(|| "previewed-markdown".into())
                .child(
                    MarkdownElement::new(self.markdown.clone(), style).code_block_preview(
                        move |kind, code, _, _| {
                            seen.lock().expect("lock").push(code.to_string());
                            matches!(kind, CodeBlockKind::FencedLang(language) if language.as_ref() == "mermaid")
                                .then(|| CodeBlockPreview {
                                    element: div()
                                        .size(px(10.))
                                        .debug_selector(|| "code-block-preview".into())
                                        .into_any_element(),
                                    hide_code,
                                })
                        },
                    ),
                )
        }
    }

    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx.new(|cx| {
        Markdown::new(
            "```mermaid\nflowchart TD\n```\n\n    indented\n".into(),
            None,
            None,
            cx,
        )
    });
    cx.run_until_parked();
    for scrolls_sideways in [false, true] {
        let mut heights = Vec::new();
        for hide_code in [true, false] {
            let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
            cx.draw(Default::default(), size(px(600.0), px(600.0)), |_, cx| {
                cx.new(|_| PreviewMarkdown {
                    markdown: markdown.clone(),
                    seen: seen.clone(),
                    hide_code,
                    scrolls_sideways,
                })
                .into_any_element()
            });
            assert_eq!(*seen.lock().expect("lock"), ["flowchart TD\n"]);
            assert!(cx.debug_bounds("code-block-preview").is_some());
            let drawn = cx
                .debug_bounds("previewed-markdown")
                .expect("markdown is drawn");
            cx.simulate_click(drawn.center(), gpui::Modifiers::default());
            heights.push(drawn.size.height);
        }
        assert!(
            heights[0] < heights[1],
            "hidden code takes no room (sideways scrolling: {scrolls_sideways}): {heights:?}"
        );
    }
}

#[gpui::test]
fn test_mappings(cx: &mut TestAppContext) {
    // Formatting.
    assert_mappings(
        &render_markdown("He*l*lo", cx),
        vec![vec![(0, 0), (1, 1), (2, 3), (3, 5), (4, 6), (5, 7)]],
    );

    // Multiple lines.
    assert_mappings(
        &render_markdown("Hello\n\nWorld", cx),
        vec![
            vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)],
            vec![(0, 7), (1, 8), (2, 9), (3, 10), (4, 11), (5, 12)],
        ],
    );

    // Multi-byte characters.
    assert_mappings(
        &render_markdown("αβγ\n\nδεζ", cx),
        vec![
            vec![(0, 0), (2, 2), (4, 4), (6, 6)],
            vec![(0, 8), (2, 10), (4, 12), (6, 14)],
        ],
    );

    // Smart quotes.
    assert_mappings(&render_markdown("\"", cx), vec![vec![(0, 0), (3, 1)]]);
    assert_mappings(
        &render_markdown("\"hey\"", cx),
        vec![vec![(0, 0), (3, 1), (4, 2), (5, 3), (6, 4), (9, 5)]],
    );

    // HTML Comments are ignored
    assert_mappings(
        &render_markdown(
            "<!--\nrdoc-file=string.c\n- str.intern   -> symbol\n- str.to_sym   -> symbol\n-->\nReturns",
            cx,
        ),
        vec![vec![
            (0, 78),
            (1, 79),
            (2, 80),
            (3, 81),
            (4, 82),
            (5, 83),
            (6, 84),
        ]],
    );
}

fn render_markdown(markdown: &str, cx: &mut TestAppContext) -> RenderedText {
    render_markdown_with_language_registry(markdown, None, cx)
}

#[gpui::test]
fn test_deferred_markdown_parses_when_first_drawn(cx: &mut TestAppContext) {
    struct TestWindow;

    impl Render for TestWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx.new(|cx| Markdown::new_deferred("**bold**".into(), None, None, cx));
    cx.run_until_parked();
    markdown.read_with(cx, |markdown, _| {
        assert!(markdown.is_parsing());
        assert!(markdown.parsed_markdown().source().is_empty());
    });

    cx.draw(Default::default(), size(px(600.0), px(600.0)), |_, _| {
        MarkdownElement::new(markdown.clone(), MarkdownStyle::default()).into_any_element()
    });
    cx.run_until_parked();
    markdown.read_with(cx, |markdown, _| {
        assert!(!markdown.is_parsing());
        assert_eq!(markdown.parsed_markdown().source().as_ref(), "**bold**");
    });
}

#[gpui::test]
fn test_active_search_highlight_uses_match_index(cx: &mut TestAppContext) {
    let markdown = cx.new(|cx| Markdown::new("zero one two".into(), None, None, cx));

    markdown.update(cx, |markdown, cx| {
        markdown.set_search_highlights(vec![0..4, 5..8, 9..12], Some(0), cx);
        assert_eq!(markdown.search_highlights(), &[0..4, 5..8, 9..12]);
        assert_eq!(markdown.active_search_highlight(), Some(0));

        markdown.set_active_search_highlight(Some(1), cx);
        assert_eq!(markdown.active_search_highlight(), Some(1));

        markdown.set_active_search_highlight(Some(2), cx);
        assert_eq!(markdown.active_search_highlight(), Some(2));

        markdown.set_active_search_highlight(Some(3), cx);
        assert_eq!(markdown.active_search_highlight(), None);
    });
}

#[gpui::test]
fn test_non_rendered_source_ranges(cx: &mut TestAppContext) {
    let source = "[@octocat](https://github.com/octocat) https://github.com/octocat";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    cx.run_until_parked();

    assert_eq!(
        markdown.read_with(cx, |markdown, _| markdown.non_rendered_source_ranges()),
        vec![0..1, 9..38]
    );
}

#[gpui::test]
fn test_non_rendered_source_ranges_for_reference_definitions(cx: &mut TestAppContext) {
    let source = "[@octocat][octocat]\n\n[octocat]: https://github.com/octocat";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    cx.run_until_parked();

    assert_eq!(
        markdown.read_with(cx, |markdown, _| markdown.non_rendered_source_ranges()),
        vec![0..1, 9..19, 21..58]
    );
}

#[gpui::test]
fn test_non_rendered_source_ranges_for_images(cx: &mut TestAppContext) {
    let source = "![alt](https://example.com/img.png \"title\")";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    cx.run_until_parked();

    assert_eq!(
        markdown.read_with(cx, |markdown, _| markdown.non_rendered_source_ranges()),
        vec![0..source.len()]
    );
}

#[gpui::test]
fn test_non_rendered_source_ranges_for_linked_images(cx: &mut TestAppContext) {
    let source = "[![alt](https://example.com/img.png)](https://example.com/dest)";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    cx.run_until_parked();

    assert_eq!(
        markdown.read_with(cx, |markdown, _| markdown.non_rendered_source_ranges()),
        vec![0..source.len()]
    );
}

#[gpui::test]
fn test_non_rendered_source_ranges_for_image_between_link_text(cx: &mut TestAppContext) {
    let source = "[before ![alt](https://example.com/img.png) after](https://example.com/dest)";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    cx.run_until_parked();

    let ranges = markdown.read_with(cx, |markdown, _| markdown.non_rendered_source_ranges());
    assert_eq!(ranges, vec![0..1, 8..43, 49..source.len()]);
    assert_eq!(&source[1..8], "before ");
    assert_eq!(&source[43..49], " after");
}

#[gpui::test]
fn test_non_rendered_source_ranges_are_empty_while_parsing(cx: &mut TestAppContext) {
    let markdown = cx.new(|cx| Markdown::new("[a](https://example.com)".into(), None, None, cx));
    cx.run_until_parked();

    markdown.update(cx, |markdown, cx| {
        markdown.reset("[bb](https://example.com)".into(), cx);
        assert!(markdown.is_parsing());
        assert_eq!(
            markdown.non_rendered_source_ranges(),
            Vec::<Range<usize>>::new()
        );
    });

    cx.run_until_parked();
    markdown.update(cx, |markdown, _| {
        assert!(!markdown.is_parsing());
        assert_eq!(markdown.non_rendered_source_ranges(), vec![0..1, 3..25]);
    });
}

#[gpui::test]
fn test_wrapped_code_block_has_no_scroll_handle(cx: &mut TestAppContext) {
    let markdown =
        cx.new(|cx| Markdown::new("```rust\nlet value = 1;\n```".into(), None, None, cx));

    markdown.update(cx, |markdown, _| {
        assert!(markdown.code_block_scroll_handle(0).is_some());

        markdown.toggle_code_block_wrap(0);
        assert!(markdown.code_block_scroll_handle(0).is_none());

        markdown.toggle_code_block_wrap(0);
        assert!(markdown.code_block_scroll_handle(0).is_some());
    });
}

#[gpui::test]
fn test_code_block_highlights_cached_at_parse_time(cx: &mut TestAppContext) {
    let source = "```rust\nfn main() {}\n```";
    let (language, markdown) = markdown_with_rust_language(source, cx);

    let code_text = "fn main() {}\n";
    let code_start = source.find(code_text).unwrap();
    let cached = cached_code_block_highlights(&markdown, code_start, cx);
    let expected = language
        .highlight_text(&Rope::from(code_text), 0..code_text.len())
        .collect::<Vec<_>>();
    assert_eq!(
        cached.runs.to_vec(),
        expected,
        "highlights cached at parse time must match direct highlighting"
    );
    assert!(!expected.is_empty(), "rust code must produce highlights");
    assert!(cached.is_current());

    language.set_theme(&rust_test_theme());
    let stale = cached_code_block_highlights(&markdown, code_start, cx);
    assert!(
        !stale.is_current(),
        "a theme change must make parse-time highlights stale so rendering re-resolves them"
    );
}

#[gpui::test]
fn test_code_block_highlights_with_partial_tabs(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    for (source, expected) in [
        (" ```rust\n\tfn main() {}\n ```\n", "   fn main() {}"),
        ("  ```rust\n\tfn café() {}\n  ```\n", "  fn café() {}"),
        ("   ```rust\r\n\tfn 界() {}\r\n   ```\r\n", " fn 界() {}"),
        ("- ```rust\n\tfn main() {}\n  ```\n", "  fn main() {}"),
        (" ```rust\n\tfn main() {}", "   fn main() {}"),
    ] {
        let (language, markdown) = markdown_with_rust_language(source, cx);
        for stale in [false, true] {
            if stale {
                language.set_theme(&rust_test_theme());
            }
            let rendered = render_markdown_entity_in_view(
                markdown.clone(),
                MarkdownStyle {
                    syntax: Arc::new(rust_test_theme()),
                    ..MarkdownStyle::default()
                },
                None,
                None,
                cx,
            );
            assert_eq!(
                rendered
                    .lines
                    .iter()
                    .map(|line| line.layout.text())
                    .collect::<Vec<_>>(),
                vec![expected.to_owned()],
                "source: {source:?}, stale: {stale}"
            );
        }
    }
}

#[gpui::test]
fn test_code_block_language_uses_first_word_of_info_string(cx: &mut TestAppContext) {
    let source = "```rust import.meta.vitest\nfn main() {}\n```";
    let (_, markdown) = markdown_with_rust_language(source, cx);

    let code_start = source.find("fn main").unwrap();
    let cached = cached_code_block_highlights(&markdown, code_start, cx);
    assert!(!cached.runs.is_empty());
}

#[gpui::test]
fn test_code_block_language_prefers_full_info_string(cx: &mut TestAppContext) {
    let language_registry = Arc::new(LanguageRegistry::test(cx.executor()));
    for name in ["Go", "Go Mod"] {
        language_registry.add(Arc::new(Language::new(
            LanguageConfig {
                name: name.into(),
                ..LanguageConfig::default()
            },
            None,
        )));
    }

    let source = "```Go Mod\nmodule example\n```\n\n```Go extra\npackage main\n```";
    let markdown = cx.new(|cx| Markdown::new(source.into(), Some(language_registry), None, cx));
    cx.run_until_parked();

    markdown.read_with(cx, |markdown, _| {
        let languages_by_name = &markdown.parsed_markdown().languages_by_name;
        let resolved_name = |info: &str| {
            languages_by_name
                .get(&SharedString::from(info.to_string()))
                .map(|language| language.name())
        };
        assert_eq!(resolved_name("Go Mod"), Some("Go Mod".into()));
        assert_eq!(resolved_name("Go extra"), Some("Go".into()));
    });
}

#[gpui::test]
fn test_code_block_highlights_reused_when_streaming(cx: &mut TestAppContext) {
    let source = "```rust\nfn main() {}\n```\n\nSome trailing text";
    let (language, markdown) = markdown_with_rust_language(source, cx);

    let code_start = source.find("fn main").unwrap();
    let first_parse_highlights = cached_code_block_highlights(&markdown, code_start, cx);

    markdown.update(cx, |markdown, cx| {
        markdown.append(" that keeps streaming in\n\n```rust\nlet x = 1;\n```", cx)
    });
    cx.run_until_parked();

    let second_parse_highlights = cached_code_block_highlights(&markdown, code_start, cx);
    assert!(
        Arc::ptr_eq(&first_parse_highlights.runs, &second_parse_highlights.runs),
        "highlights of an unchanged code block must be reused across parses"
    );

    markdown.update(cx, |markdown, cx| {
        markdown.replace("```rust\nfn main() { panic!() }\n```", cx)
    });
    cx.run_until_parked();

    let changed_highlights = cached_code_block_highlights(&markdown, code_start, cx);
    let changed_code = "fn main() { panic!() }\n";
    assert_eq!(
        changed_highlights.runs.as_ref(),
        language
            .highlight_text_resolved(&Rope::from(changed_code), 0..changed_code.len())
            .runs
            .as_ref(),
        "highlights of a changed code block must be recomputed"
    );
}

#[gpui::test]
fn test_fallback_language_highlights_untagged_code_blocks(cx: &mut TestAppContext) {
    let language = language::rust_lang();
    language.set_theme(&rust_test_theme());
    let language_registry = Arc::new(LanguageRegistry::test(cx.executor()));
    language_registry.add(language.clone());

    let source = indoc::indoc! {"
            ```
            fn main() {}
            ```
        "};
    let markdown = cx.new(|cx| {
        Markdown::new(
            source.into(),
            Some(language_registry),
            Some(language.name()),
            cx,
        )
    });
    cx.run_until_parked();

    markdown.read_with(cx, |markdown, _| {
        let parsed = markdown.parsed_markdown();
        let fallback = parsed
            .fallback_code_block_language
            .as_ref()
            .expect("the fallback language must be resolved for untagged code blocks");
        assert_eq!(fallback.name(), language.name());
    });

    let code_start = source.find("fn main").unwrap();
    let cached = cached_code_block_highlights(&markdown, code_start, cx);
    assert!(!cached.runs.is_empty());
}

#[gpui::test]
fn test_no_fallback_language_without_untagged_code_blocks(cx: &mut TestAppContext) {
    let language = language::rust_lang();
    let language_registry = Arc::new(LanguageRegistry::test(cx.executor()));
    language_registry.add(language.clone());

    let source = indoc::indoc! {"
            ```rust
            fn main() {}
            ```
        "};
    let markdown = cx.new(|cx| {
        Markdown::new(
            source.into(),
            Some(language_registry),
            Some(language.name()),
            cx,
        )
    });
    cx.run_until_parked();

    markdown.read_with(cx, |markdown, _| {
        assert_eq!(
            markdown
                .parsed_markdown()
                .fallback_code_block_language
                .as_ref()
                .map(|language| language.name()),
            None,
            "The fallback language must not be loaded when no code block needs it"
        );
    });
}

#[gpui::test]
fn test_frontmatter_renders_without_delimiters(cx: &mut TestAppContext) {
    let rendered = render_markdown_with_options(
        "---\ntitle: Post\n---\nBody",
        None,
        MarkdownOptions {
            render_metadata_blocks: true,
            ..Default::default()
        },
        cx,
    );
    assert_eq!(rendered.text_for_range(0..24), "title\nPost\nBody");
}

#[gpui::test]
fn test_frontmatter_falls_back_to_code_block_for_nested_yaml(cx: &mut TestAppContext) {
    let rendered = render_markdown_with_options(
        "---\ntags:\n  - zed\n---\nBody",
        None,
        MarkdownOptions {
            render_metadata_blocks: true,
            ..Default::default()
        },
        cx,
    );
    assert_eq!(rendered.text_for_range(0..26), "tags:\n  - zed\nBody");
}

fn render_markdown_with_code_span_link(
    markdown: &str,
    callback: impl Fn(&str, &App) -> Option<SharedString> + 'static,
    cx: &mut TestAppContext,
) -> RenderedText {
    render_markdown_with_code_span_link_style(markdown, MarkdownStyle::default(), callback, cx)
}

fn render_markdown_with_code_span_link_style(
    markdown: &str,
    style: MarkdownStyle,
    callback: impl Fn(&str, &App) -> Option<SharedString> + 'static,
    cx: &mut TestAppContext,
) -> RenderedText {
    ensure_theme_initialized(cx);

    let markdown = cx.new(|cx| Markdown::new(markdown.to_string().into(), None, None, cx));
    cx.run_until_parked();
    render_markdown_entity_in_view(markdown, style, Some(Arc::new(callback)), None, cx)
}

fn render_markdown_with_language_registry(
    markdown: &str,
    language_registry: Option<Arc<LanguageRegistry>>,
    cx: &mut TestAppContext,
) -> RenderedText {
    render_markdown_with_options(markdown, language_registry, MarkdownOptions::default(), cx)
}

fn render_markdown_at_width(
    markdown: &str,
    width: Pixels,
    cx: &mut TestAppContext,
) -> RenderedText {
    ensure_theme_initialized(cx);

    let markdown = cx.new(|cx| Markdown::new(markdown.to_string().into(), None, None, cx));
    cx.run_until_parked();
    render_markdown_entity_in_view(markdown, MarkdownStyle::default(), None, Some(width), cx)
}

fn render_markdown_with_options(
    markdown: &str,
    language_registry: Option<Arc<LanguageRegistry>>,
    options: MarkdownOptions,
    cx: &mut TestAppContext,
) -> RenderedText {
    ensure_theme_initialized(cx);

    let markdown = cx.new(|cx| {
        Markdown::new_with_options(
            markdown.to_string().into(),
            language_registry,
            None,
            options,
            cx,
        )
    });
    cx.run_until_parked();
    render_markdown_entity_in_view(markdown, MarkdownStyle::default(), None, None, cx)
}

fn rendered_code_chips(
    markdown: &str,
    style: MarkdownStyle,
    cx: &mut TestAppContext,
) -> Vec<(String, Hsla)> {
    ensure_theme_initialized(cx);
    let markdown = cx.new(|cx| Markdown::new(markdown.to_string().into(), None, None, cx));
    cx.run_until_parked();
    let rendered = render_markdown_entity_in_view(markdown, style, None, None, cx);
    rendered
        .lines
        .iter()
        .flat_map(|line| {
            let text = line.layout.text();
            line.code_chips
                .iter()
                .map(|(range, color)| (text[range.clone()].to_string(), *color))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[gpui::test]
fn test_inline_code_chips_cover_exactly_the_code_span_glyphs(cx: &mut TestAppContext) {
    let chip_background = gpui::red();
    let style_with_chips = || MarkdownStyle {
        inline_code: TextStyleRefinement {
            background_color: Some(chip_background),
            ..Default::default()
        },
        ..Default::default()
    };

    // Chip ranges are rendered indices, so each chip must cover the code
    // span's glyphs exactly, unaffected by the unrendered backticks.
    assert_eq!(
        rendered_code_chips("one `two` three `four`", style_with_chips(), cx),
        vec![
            ("two".to_string(), chip_background),
            ("four".to_string(), chip_background)
        ]
    );
}

fn render_markdown_with_image_resolver(
    markdown: &str,
    options: MarkdownOptions,
    resolver: impl Fn(&str, &App) -> Option<ImageSource> + 'static,
    cx: &mut TestAppContext,
) -> RenderedText {
    ensure_theme_initialized(cx);

    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx
        .new(|cx| Markdown::new_with_options(markdown.to_string().into(), None, None, options, cx));
    cx.run_until_parked();
    let (rendered, _) = cx.draw(
        Default::default(),
        size(px(600.0), px(600.0)),
        |_window, _cx| {
            MarkdownElement::new(markdown, MarkdownStyle::default())
                .image_resolver(resolver)
                .code_block_renderer(CodeBlockRenderer::Default {
                    copy_button_visibility: CopyButtonVisibility::Hidden,
                    wrap_button_visibility: WrapButtonVisibility::Hidden,
                    border: false,
                })
        },
    );
    rendered.text
}

fn test_image(cx: &mut TestAppContext) -> Arc<RenderImage> {
    cx.update(|cx| {
        cx.svg_renderer()
            .render_single_frame(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"></svg>"#,
                1.0,
            )
            .expect("test svg should render")
    })
}

#[gpui::test]
fn test_soft_break_keeps_space_in_paragraph_with_image(cx: &mut TestAppContext) {
    let image = test_image(cx);
    let rendered = render_markdown_with_image_resolver(
        "Here is an image ![alt](https://example.com/a.png) and more text\nthat continues",
        MarkdownOptions::default(),
        move |_, _| Some(ImageSource::Render(image.clone())),
        cx,
    );
    let text: String = rendered
        .lines
        .iter()
        .map(|line| line.layout.wrapped_text())
        .collect();
    assert!(
        text.contains("more text that continues"),
        "soft break in an image paragraph should still separate words with a space; got: {text:?}"
    );
    assert!(
        !text.contains("textthat"),
        "soft break between words must not be dropped; got: {text:?}"
    );
}

#[gpui::test]
fn test_soft_break_after_image_does_not_insert_leading_space(cx: &mut TestAppContext) {
    let image = test_image(cx);
    let rendered = render_markdown_with_image_resolver(
        "![alt](https://example.com/a.png)\ncaption",
        MarkdownOptions::default(),
        move |_, _| Some(ImageSource::Render(image.clone())),
        cx,
    );
    let text: String = rendered
        .lines
        .iter()
        .map(|line| line.layout.wrapped_text())
        .collect();
    assert_eq!(
        text, "caption",
        "a soft break after an image should not insert leading whitespace before caption text; got: {text:?}"
    );
}

#[gpui::test]
fn test_break_between_images_does_not_inject_leading_space(cx: &mut TestAppContext) {
    let image = test_image(cx);
    let rendered = render_markdown_with_image_resolver(
        "![Image 3](https://example.com/3.png)\n<br>\n![Image 4](https://example.com/4.png)",
        MarkdownOptions {
            parse_html: true,
            ..Default::default()
        },
        move |_, _| Some(ImageSource::Render(image.clone())),
        cx,
    );
    let stray_whitespace_line = rendered.lines.iter().find_map(|line| {
        let text = line.layout.wrapped_text();
        (!text.is_empty() && text.trim().is_empty()).then_some(text)
    });
    assert!(
        stray_whitespace_line.is_none(),
        "soft break after a <br> between images must not render a stray space \
             before the wrapped image; got whitespace-only line: {stray_whitespace_line:?}"
    );
}

#[gpui::test]
fn test_break_in_tight_list_item_after_image_item_is_newline(cx: &mut TestAppContext) {
    let image = test_image(cx);
    let rendered = render_markdown_with_image_resolver(
        "- ![alt](https://example.com/a.png)\n- first<br>second",
        MarkdownOptions {
            parse_html: true,
            ..Default::default()
        },
        move |_, _| Some(ImageSource::Render(image.clone())),
        cx,
    );
    let text: String = rendered
        .lines
        .iter()
        .map(|line| line.layout.wrapped_text())
        .collect();
    assert!(
        text.contains("first\nsecond"),
        "break in a text-only tight list item should render as a newline; got: {text:?}"
    );
}

#[gpui::test]
fn test_hard_style_soft_break_after_image_moves_caption_to_next_row(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    let image = test_image(cx);
    let markdown_source = "![alt](https://example.com/a.png)\ncaption";
    let caption_range = markdown_source.len() - "caption".len()..markdown_source.len();

    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx.new(|cx| {
        Markdown::new_with_options(
            markdown_source.to_string().into(),
            None,
            None,
            MarkdownOptions::default(),
            cx,
        )
    });
    cx.run_until_parked();

    let mut caption_top = |soft_break_as_hard_break: bool| {
        let mut style = MarkdownStyle::default();
        style.soft_break_as_hard_break = soft_break_as_hard_break;
        let image = image.clone();
        let (rendered, _) = cx.draw(
            Default::default(),
            size(px(600.0), px(600.0)),
            |_window, _cx| {
                MarkdownElement::new(markdown.clone(), style)
                    .image_resolver(move |_, _| Some(ImageSource::Render(image.clone())))
                    .code_block_renderer(CodeBlockRenderer::Default {
                        copy_button_visibility: CopyButtonVisibility::Hidden,
                        wrap_button_visibility: WrapButtonVisibility::Hidden,
                        border: false,
                    })
            },
        );
        rendered
            .text
            .bounds_for_source_range(caption_range.clone())
            .into_iter()
            .next()
            .expect("caption should have text bounds")
            .top()
    };

    let caption_top_with_break = caption_top(true);
    let caption_top_without_break = caption_top(false);

    assert!(
        caption_top_with_break > caption_top_without_break,
        "caption should render below the image for hard-style soft breaks; \
             top with break: {caption_top_with_break:?}, top without break: {caption_top_without_break:?}"
    );
}

#[gpui::test]
fn test_surrounding_word_range(cx: &mut TestAppContext) {
    let rendered = render_markdown("Hello world tesεζ", cx);

    // Test word selection for "Hello"
    let word_range = rendered.surrounding_word_range(2); // Simulate click on 'l' in "Hello"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "Hello");

    // Test word selection for "world"
    let word_range = rendered.surrounding_word_range(7); // Simulate click on 'o' in "world"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "world");

    // Test word selection for "tesεζ"
    let word_range = rendered.surrounding_word_range(14); // Simulate click on 's' in "tesεζ"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "tesεζ");

    // Test word selection at word boundary (space)
    let word_range = rendered.surrounding_word_range(5); // Simulate click on space between "Hello" and "world", expect highlighting word to the left
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "Hello");
}

#[gpui::test]
fn test_surrounding_line_range(cx: &mut TestAppContext) {
    let rendered = render_markdown("First line\n\nSecond line\n\nThird lineεζ", cx);

    // Test getting line range for first line
    let line_range = rendered.surrounding_line_range(5); // Simulate click somewhere in first line
    let selected_text = rendered.text_for_range(line_range);
    assert_eq!(selected_text, "First line");

    // Test getting line range for second line
    let line_range = rendered.surrounding_line_range(13); // Simulate click at beginning in second line
    let selected_text = rendered.text_for_range(line_range);
    assert_eq!(selected_text, "Second line");

    // Test getting line range for third line
    let line_range = rendered.surrounding_line_range(37); // Simulate click at end of third line with multi-byte chars
    let selected_text = rendered.text_for_range(line_range);
    assert_eq!(selected_text, "Third lineεζ");
}

#[gpui::test]
fn test_selection_head_movement(cx: &mut TestAppContext) {
    let rendered = render_markdown("Hello world test", cx);

    let mut selection = Selection {
        start: 5,
        end: 5,
        reversed: false,
        pending: false,
        mode: SelectMode::Character,
    };

    // Test forward selection
    selection.set_head(10, &rendered);
    assert_eq!(selection.start, 5);
    assert_eq!(selection.end, 10);
    assert!(!selection.reversed);
    assert_eq!(selection.tail(), 5);

    // Test backward selection
    selection.set_head(2, &rendered);
    assert_eq!(selection.start, 2);
    assert_eq!(selection.end, 5);
    assert!(selection.reversed);
    assert_eq!(selection.tail(), 5);

    // Test forward selection again from reversed state
    selection.set_head(15, &rendered);
    assert_eq!(selection.start, 5);
    assert_eq!(selection.end, 15);
    assert!(!selection.reversed);
    assert_eq!(selection.tail(), 5);
}

#[gpui::test]
fn test_word_selection_drag(cx: &mut TestAppContext) {
    let rendered = render_markdown("Hello world test", cx);

    // Start with a simulated double-click on "world" (index 6-10)
    let word_range = rendered.surrounding_word_range(7); // Click on 'o' in "world"
    let mut selection = Selection {
        start: word_range.start,
        end: word_range.end,
        reversed: false,
        pending: true,
        mode: SelectMode::Word(word_range),
    };

    // Drag forward to "test" - should expand selection to include "test"
    selection.set_head(13, &rendered); // Index in "test"
    assert_eq!(selection.start, 6); // Start of "world"
    assert_eq!(selection.end, 16); // End of "test"
    assert!(!selection.reversed);
    let selected_text = rendered.text_for_range(selection.start..selection.end);
    assert_eq!(selected_text, "world test");

    // Drag backward to "Hello" - should expand selection to include "Hello"
    selection.set_head(2, &rendered); // Index in "Hello"
    assert_eq!(selection.start, 0); // Start of "Hello"
    assert_eq!(selection.end, 11); // End of "world" (original selection)
    assert!(selection.reversed);
    let selected_text = rendered.text_for_range(selection.start..selection.end);
    assert_eq!(selected_text, "Hello world");

    // Drag back within original word - should revert to original selection
    selection.set_head(8, &rendered); // Back within "world"
    assert_eq!(selection.start, 6); // Start of "world"
    assert_eq!(selection.end, 11); // End of "world"
    assert!(!selection.reversed);
    let selected_text = rendered.text_for_range(selection.start..selection.end);
    assert_eq!(selected_text, "world");
}

#[gpui::test]
fn test_selection_with_markdown_formatting(cx: &mut TestAppContext) {
    let rendered = render_markdown(
        "This is **bold** text, this is *italic* text, use `code` here",
        cx,
    );
    let word_range = rendered.surrounding_word_range(10); // Inside "bold"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "bold");

    let word_range = rendered.surrounding_word_range(32); // Inside "italic"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "italic");

    let word_range = rendered.surrounding_word_range(51); // Inside "code"
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "code");
}

#[gpui::test]
fn test_table_column_selection(cx: &mut TestAppContext) {
    let rendered = render_markdown("| a | b |\n|---|---|\n| c | d |", cx);

    assert!(rendered.lines.len() >= 2);
    let first_bounds = rendered.lines[0].layout.bounds();
    let second_bounds = rendered.lines[1].layout.bounds();

    let first_index = match rendered.source_index_for_position(first_bounds.center()) {
        Ok(index) | Err(index) => index,
    };
    let second_index = match rendered.source_index_for_position(second_bounds.center()) {
        Ok(index) | Err(index) => index,
    };

    let first_word = rendered.text_for_range(rendered.surrounding_word_range(first_index));
    let second_word = rendered.text_for_range(rendered.surrounding_word_range(second_index));

    assert_eq!(first_word, "a");
    assert_eq!(second_word, "b");
}

const REVIEW_TABLE: &str = concat!(
    "| ID | Sev | File | Line | Summary |\n",
    "|---|---|---|---|---|\n",
    "| R1 | High | src/main.rs | 42 | Unwrap on user input can panic |\n",
    "| R2 | Low | src/lib.rs | 7 | Prefer iterators over index loops |\n",
);

#[gpui::test]
fn test_wrapped_table_links_hit_testing(cx: &mut TestAppContext) {
    for width in [240., 360., 1200.] {
        let rendered = render_markdown_at_width(WRAPPED_LINK_TABLE, px(width), cx);
        assert_eq!(rendered.links.len(), 2);

        let first_link = rendered.links.first().expect("table should contain links");
        let link_bounds = rendered.bounds_for_source_range(first_link.source_range.clone());
        if width < 1200. {
            assert!(link_bounds.len() > 1, "link should wrap at {width}px");
            let number_bounds = rendered
                .lines
                .iter()
                .find(|line| line.layout.text().as_str() == "1")
                .expect("first row should contain a number")
                .layout
                .bounds();
            assert!(
                link_bounds.first().expect("link should have bounds").top() < number_bounds.top(),
                "wrapped link should start above the centered number"
            );
        } else {
            assert_eq!(link_bounds.len(), 1);
        }
        assert_link_hit_testing(&rendered);
    }
}

#[gpui::test]
fn test_wrapped_table_link_column_positions_and_alignment(cx: &mut TestAppContext) {
    for alignment in ["---", ":---", ":---:", "---:"] {
        for column_count in 1..=3 {
            for link_column in 0..column_count {
                let source = wrapped_link_table_with_columns(column_count, link_column, alignment);
                let rendered = render_markdown_at_width(&source, px(240.), cx);
                assert_eq!(rendered.links.len(), 2);
                for link in rendered.links.iter() {
                    assert!(
                        rendered
                            .bounds_for_source_range(link.source_range.clone())
                            .len()
                            > 1,
                        "link should wrap: alignment={alignment}, source={source}"
                    );
                }
                assert_link_hit_testing(&rendered);
            }
        }
    }
}

#[gpui::test]
fn test_wrapped_table_link_unicode_and_surrounding_text(cx: &mut TestAppContext) {
    for alignment in ["---", ":---", ":---:", "---:"] {
        for (cell, surrounding_words) in [
            (
                "[https://zed.dev/docs/über/条件/🙂/markdown/preview/tables/wrapped-links](https://zed.dev/docs/markdown/unicode)",
                None,
            ),
            (
                "before [https://zed.dev/docs/markdown/preview/tables/wrapped-link-hit-testing-and-selection](https://zed.dev/docs/markdown/links) after",
                Some(["before", "after"]),
            ),
        ] {
            let source = format!("| # | Link |\n| --- | {alignment} |\n| 1 | {cell} |\n");
            let (view, cx) = open_link_interaction_test_window(&source, cx);
            let rendered = view
                .read_with(cx, |view, _| view.rendered_text.borrow().clone())
                .expect("table should be rendered");
            assert_eq!(rendered.links.len(), 1);
            let link = rendered.links.first().expect("cell should contain a link");
            assert!(
                rendered
                    .bounds_for_source_range(link.source_range.clone())
                    .len()
                    > 1,
                "link should wrap: alignment={alignment}, source={source}"
            );
            assert_link_hit_testing(&rendered);
            assert_link_mouse_interactions(&view, &rendered, cx);

            if let Some(surrounding_words) = surrounding_words {
                let positions = surrounding_words.map(|word| {
                    let start = source.find(word).expect("cell should contain plain text");
                    rendered
                        .bounds_for_source_range(start..start + word.len())
                        .into_iter()
                        .next()
                        .expect("plain text should have bounds")
                        .center()
                });
                assert_non_link_mouse_interactions(&view, &rendered, positions, cx);
            }
        }
    }
}

#[gpui::test]
fn test_wrapped_table_link_hover_click_and_resize(cx: &mut TestAppContext) {
    let source = format!("Before\n\n{WRAPPED_LINK_TABLE}\nAfter");
    let (view, cx) = open_link_interaction_test_window(&source, cx);
    let rendered_text = view.read_with(cx, |view, _| view.rendered_text.clone());

    for width in [1200., 240., 360., 1200.] {
        *rendered_text.borrow_mut() = None;
        cx.simulate_resize(size(px(width), px(1600.)));
        cx.run_until_parked();
        let rendered = rendered_text
            .borrow()
            .clone()
            .expect("markdown should be rendered again after resizing");
        assert_eq!(rendered.links.len(), 2);
        let first_link = rendered.links.first().expect("table should contain links");
        let row_count = rendered
            .bounds_for_source_range(first_link.source_range.clone())
            .len();
        if width < 1200. {
            assert!(row_count > 1);
        } else {
            assert_eq!(row_count, 1);
        }
        assert_link_mouse_interactions(&view, &rendered, cx);

        let before_bounds = rendered
            .bounds_for_source_range(0.."Before".len())
            .into_iter()
            .next()
            .expect("paragraph should have bounds");
        let number_start = source.find("| 1 |").expect("table should contain row 1") + 2;
        let number_bounds = rendered
            .bounds_for_source_range(number_start..number_start + 1)
            .into_iter()
            .next()
            .expect("number should have bounds");
        let header_bounds = rendered
            .lines
            .iter()
            .find(|line| line.layout.text().as_str() == "#")
            .expect("table should have a header")
            .layout
            .bounds();
        assert!(before_bounds.bottom() < header_bounds.top());
        let gap_position = point(
            before_bounds.center().x,
            (before_bounds.bottom() + header_bounds.top()) / 2.,
        );
        assert_non_link_mouse_interactions(
            &view,
            &rendered,
            [before_bounds.center(), number_bounds.center(), gap_position],
            cx,
        );
    }
}

#[gpui::test]
fn test_hit_testing_outside_text_preserves_source_indices(cx: &mut TestAppContext) {
    let empty = render_markdown("", cx);
    assert_eq!(
        empty.source_index_for_position(point(px(0.), px(0.))),
        Err(0)
    );

    let rendered = render_markdown("First\n\nSecond", cx);
    let mut lines = rendered.lines.iter();
    let first = lines.next().expect("first paragraph should be rendered");
    let second = lines.next().expect("second paragraph should be rendered");
    let first_bounds = first.layout.bounds();
    let second_bounds = second.layout.bounds();
    assert!(first_bounds.bottom() < second_bounds.top());
    for (position, source_index) in [
        (
            point(first_bounds.center().x, first_bounds.top() - px(1.)),
            0,
        ),
        (
            point(first_bounds.left() - px(1.), first_bounds.center().y),
            0,
        ),
        (
            point(first_bounds.right() + px(1.), first_bounds.center().y),
            5,
        ),
        (
            point(
                first_bounds.center().x,
                (first_bounds.bottom() + second_bounds.top()) / 2.,
            ),
            5,
        ),
        (
            point(second_bounds.center().x, second_bounds.bottom() + px(1.)),
            13,
        ),
    ] {
        assert_eq!(
            rendered.source_index_for_position(position),
            Err(source_index)
        );
    }
}

#[gpui::test]
fn test_table_columns_are_sized_to_their_content(cx: &mut TestAppContext) {
    fn cells(row: &str) -> impl Iterator<Item = &str> {
        row.trim().trim_matches('|').split('|')
    }

    fn table_cell_widths(rendered: &RenderedText, column_count: usize) -> Vec<Pixels> {
        rendered.lines[..column_count]
            .iter()
            .map(|line| line.layout.bounds().size.width)
            .collect()
    }

    let header = REVIEW_TABLE.lines().next().unwrap();
    let column_count = cells(header).count();

    let expected: Vec<Pixels> = (0..column_count)
        .map(|column| {
            let source: String = REVIEW_TABLE
                .lines()
                .map(|row| format!("|{}|\n", cells(row).nth(column).unwrap()))
                .collect();
            *table_cell_widths(&render_markdown_at_width(&source, px(800.), cx), 1)
                .first()
                .unwrap()
        })
        .collect();

    let widths = table_cell_widths(
        &render_markdown_at_width(REVIEW_TABLE, px(800.), cx),
        column_count,
    );
    for (index, (width, expected)) in widths.iter().zip(&expected).enumerate() {
        assert_eq!(
            width, expected,
            "column {index} width does not match expected width"
        );
    }
}

#[gpui::test]
fn test_table_never_renders_past_its_available_width(cx: &mut TestAppContext) {
    for width in [800., 600., 500., 400., 300., 200.] {
        let rendered = render_markdown_at_width(REVIEW_TABLE, px(width), cx);
        for (index, line) in rendered.lines.iter().enumerate() {
            let bounds = line.layout.bounds();
            assert!(
                bounds.right() <= px(width),
                "cell {index} ends at {:?} which is past the available width of {width}px",
                bounds.right()
            );
        }
    }
}

#[gpui::test]
fn test_table_border_hugs_its_columns(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    struct TableView {
        markdown: Entity<Markdown>,
    }

    impl Render for TableView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(MarkdownElement::new(
                self.markdown.clone(),
                MarkdownStyle::default(),
            ))
        }
    }

    let table_width = |width: f32, cx: &mut TestAppContext| {
        let window = cx.open_window(size(px(width), px(600.)), |_, cx| {
            let markdown = cx.new(|cx| Markdown::new(REVIEW_TABLE.into(), None, None, cx));
            TableView { markdown }
        });
        cx.run_until_parked();
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("markdown_table")
            .expect("table should have been rendered")
            .size
            .width
    };

    assert!(
        table_width(800., cx) < px(800.),
        "the table should hug its columns instead of filling the window"
    );
    assert_eq!(
        table_width(800., cx),
        table_width(1200., cx),
        "the table should keep its width when there is more room available"
    );
    assert_eq!(
        table_width(400., cx),
        px(400.),
        "the table should shrink to the available width"
    );
}

#[gpui::test]
fn test_table_actions_get_the_table_source_and_keep_its_layout(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    struct TableView {
        markdown: Entity<Markdown>,
        sources: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Render for TableView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let sources = self.sources.clone();
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                    .table_actions(Arc::new(move |table, _, _, _| {
                        sources.lock().unwrap().push(table.to_string());
                        div().absolute().into_any_element()
                    })),
            )
        }
    }

    let source = format!("Intro\n\n{REVIEW_TABLE}\nOutro");
    let sources = Arc::new(std::sync::Mutex::new(Vec::new()));
    let table_width = |width: f32, cx: &mut TestAppContext| {
        let window = cx.open_window(size(px(width), px(600.)), |_, cx| {
            let markdown = cx.new(|cx| Markdown::new(source.clone().into(), None, None, cx));
            TableView {
                markdown,
                sources: sources.clone(),
            }
        });
        cx.run_until_parked();
        gpui::VisualTestContext::from_window(window.into(), cx)
            .debug_bounds("markdown_table")
            .expect("table should have been rendered")
            .size
            .width
    };

    assert!(table_width(800., cx) < px(800.));
    assert_eq!(table_width(400., cx), px(400.));
    assert_eq!(
        sources.lock().unwrap().last().map(String::as_str),
        Some(REVIEW_TABLE.trim_end())
    );
}

#[test]
fn test_table_markdown_drops_the_enclosing_block_markers() {
    let plain = "| a | b |\n|---|---|\n| 1 | 2 |\n";
    assert_eq!(table_markdown(plain, 0..plain.len()), plain.trim_end());

    let listed = "- item\n\n  | a | b |\n  |---|---|\n  | 1 | 2 |\n";
    let start = listed.find('|').unwrap();
    assert_eq!(
        table_markdown(listed, start..listed.len()),
        "| a | b |\n|---|---|\n| 1 | 2 |"
    );

    let quoted = "> | a | b |\n> |---|---|\n> | 1 | 2 |\n";
    let start = quoted.find('|').unwrap();
    assert_eq!(
        table_markdown(quoted, start..quoted.len()),
        "| a | b |\n|---|---|\n| 1 | 2 |"
    );
}

#[test]
fn test_table_state_current_cell_alignment_centers_headers() {
    let mut table = TableState::default();
    table.start(
        vec![Alignment::Left, Alignment::Right, Alignment::None],
        0..0,
    );

    table.start_head();
    for _ in 0..3 {
        assert_eq!(table.current_cell_alignment(), Some(Alignment::Center));
        table.end_cell();
    }

    table.end_head();
    table.start_row();
    assert_eq!(table.current_cell_alignment(), Some(Alignment::Left));
    table.end_cell();
    assert_eq!(table.current_cell_alignment(), Some(Alignment::Right));
    table.end_cell();
    assert_eq!(table.current_cell_alignment(), Some(Alignment::None));
    table.end_cell();
    table.end_row();

    table.end();
    assert_eq!(table.current_cell_alignment(), None);
}

#[test]
fn test_table_state_current_cell_alignment_outside_table() {
    let table = TableState::default();
    assert_eq!(table.current_cell_alignment(), None);
}

#[test]
fn test_table_state_tracks_whether_inside_a_cell() {
    let mut table = TableState::default();
    assert!(!table.in_cell);

    table.start(vec![Alignment::Left], 0..0);
    assert!(!table.in_cell);
    table.start_head();
    table.start_cell();
    assert!(table.in_cell);
    table.end_cell();
    assert!(!table.in_cell);
    table.end_head();

    table.start_row();
    table.start_cell();
    assert!(table.in_cell);
    table.end();
    assert!(!table.in_cell);
}

struct ImageLayoutView {
    markdown: Entity<Markdown>,
    icon: Arc<RenderImage>,
    tall_image: Arc<RenderImage>,
    wide_image: Arc<RenderImage>,
}

impl Render for ImageLayoutView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let icon = self.icon.clone();
        let tall_image = self.tall_image.clone();
        let wide_image = self.wide_image.clone();
        div().size_full().child(
            MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default()).image_resolver(
                move |dest_url, _| {
                    let image = match dest_url {
                        "tall.png" => tall_image.clone(),
                        "wide.png" => wide_image.clone(),
                        _ => icon.clone(),
                    };
                    Some(ImageSource::Render(image))
                },
            ),
        )
    }
}

fn render_image_layout(source: &'static str, cx: &mut TestAppContext) -> VisualTestContext {
    ensure_theme_initialized(cx);
    let render_svg = |svg: &'static [u8], cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.svg_renderer()
                .render_single_frame(svg, 1.0)
                .expect("test svg should render")
        })
    };
    let icon = render_svg(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#,
        cx,
    );
    let tall_image = render_svg(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="80"></svg>"#,
        cx,
    );
    let wide_image = render_svg(
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="10"></svg>"#,
        cx,
    );
    let window = cx.open_window(size(px(800.), px(600.)), |_, cx| {
        let markdown = cx.new(|cx| {
            Markdown::new_with_options(
                source.into(),
                None,
                None,
                MarkdownOptions {
                    parse_html: true,
                    ..Default::default()
                },
                cx,
            )
        });
        ImageLayoutView {
            markdown,
            icon,
            tall_image,
            wide_image,
        }
    });
    cx.run_until_parked();
    VisualTestContext::from_window(window.into(), cx)
}

fn image_selectors(source: &str) -> Vec<&'static str> {
    source
        .match_indices("![")
        .map(|(offset, _)| &*format!("markdown_image_{offset}").leak())
        .collect()
}

#[gpui::test]
fn test_images_in_table_cells_follow_column_alignment(cx: &mut TestAppContext) {
    let source = "| Left column | Center column | Right column | Tall |\n\
                      |:---|:---:|---:|:---|\n\
                      | ![](icon.png) | ![](icon.png) | ![](icon.png) | ![](tall.png) |";
    let mut cx = render_image_layout(source, cx);
    let selectors = image_selectors(source);
    let [left_image, center_image, right_image, _] = selectors.as_slice() else {
        panic!("expected four images, found {}", selectors.len());
    };

    let mut gaps = |image: &'static str, cell: &'static str| {
        let image = cx.debug_bounds(image).expect("image should be rendered");
        let cell = cx.debug_bounds(cell).expect("cell should be rendered");
        (
            image.left() - cell.left(),
            cell.right() - image.right(),
            image.top() - cell.top(),
            cell.bottom() - image.bottom(),
            cell.size.height,
        )
    };
    let left = gaps(left_image, "markdown_table_cell_0_0");
    let center = gaps(center_image, "markdown_table_cell_0_1");
    let right = gaps(right_image, "markdown_table_cell_0_2");

    assert!(
        left.0 < px(8.) && left.1 > px(20.),
        "image in a left-aligned column should sit at the left edge: {left:?}"
    );
    assert!(
        (center.0 - center.1).abs() <= px(1.5) && center.0 > px(8.),
        "image in a center-aligned column should be horizontally centered: {center:?}"
    );
    assert!(
        right.1 < px(8.) && right.0 > px(20.),
        "image in a right-aligned column should sit at the right edge: {right:?}"
    );

    for (column, gaps) in [("left", left), ("center", center), ("right", right)] {
        assert!(
            gaps.4 > px(60.),
            "the tall image should make the row taller than the icon: {gaps:?}"
        );
        assert!(
            (gaps.2 - gaps.3).abs() <= px(1.5),
            "image in the {column} column should be vertically centered in a tall row: {gaps:?}"
        );
    }
}

#[gpui::test]
fn test_images_outside_tables_keep_top_alignment(cx: &mut TestAppContext) {
    let source = "![](icon.png)![](tall.png)";
    let mut cx = render_image_layout(source, cx);
    let selectors = image_selectors(source);
    let [icon, tall_image] = selectors.as_slice() else {
        panic!("expected two images, found {}", selectors.len());
    };

    let icon = cx.debug_bounds(icon).expect("icon should be rendered");
    let tall_image = cx
        .debug_bounds(tall_image)
        .expect("tall image should be rendered");
    assert_eq!(
        icon.top(),
        tall_image.top(),
        "images in a paragraph should stay top-aligned"
    );
    assert!(icon.left() < tall_image.left());
}

fn leading_image_and_container_bounds(
    source: &'static str,
    cx: &mut TestAppContext,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let mut cx = render_image_layout(source, cx);
    let image = cx
        .debug_bounds("markdown_image_0")
        .expect("image should be rendered");
    let container = cx
        .debug_bounds("inner")
        .expect("markdown container should be rendered");
    (image, container)
}

#[gpui::test]
fn test_images_in_html_blocks_follow_text_align(cx: &mut TestAppContext) {
    for (source, expected_alignment) in [
        (r#"<p><img src="icon.png"></p>"#, TextAlign::Left),
        (
            r#"<p align="center"><img src="icon.png"></p>"#,
            TextAlign::Center,
        ),
        (
            r#"<p align="right"><img src="icon.png"></p>"#,
            TextAlign::Right,
        ),
        (
            r#"<p style="text-align: center"><a href="https://zed.dev"><img src="icon.png"></a></p>"#,
            TextAlign::Center,
        ),
    ] {
        let (image, container) = leading_image_and_container_bounds(source, cx);
        let left_gap = image.left() - container.left();
        let right_gap = container.right() - image.right();
        let aligned = match expected_alignment {
            TextAlign::Left => left_gap < px(1.) && right_gap > px(100.),
            TextAlign::Center => (left_gap - right_gap).abs() <= px(1.5) && left_gap > px(100.),
            TextAlign::Right => right_gap < px(1.) && left_gap > px(100.),
        };
        assert!(
            aligned,
            "image in {source:?} should be {expected_alignment:?} aligned: \
                 left gap {left_gap:?}, right gap {right_gap:?}"
        );
    }
}

#[gpui::test]
fn test_wide_images_shrink_to_fit_container(cx: &mut TestAppContext) {
    for source in [
        "![](wide.png)",
        r#"<p align="center"><img src="wide.png"></p>"#,
    ] {
        let (image, container) = leading_image_and_container_bounds(source, cx);
        assert!(
            image.left() >= container.left() && image.right() <= container.right(),
            "image in {source:?} should not overflow its container: \
                 image {image:?}, container {container:?}"
        );
        // The wrapper is clamped even when the image overflows, so check the image height too.
        assert!(
            image.size.height < px(10.),
            "image in {source:?} should scale down proportionally: image {image:?}"
        );
    }
}

#[test]
fn test_collect_image_alt_text() {
    let alt_text = |markdown: &str| {
        let events = parse_markdown_with_options(markdown, false, false, false).events;
        let image_start = events
            .iter()
            .position(|(_, event)| matches!(event, MarkdownEvent::Start(MarkdownTag::Image { .. })))
            .expect("markdown should contain an image");
        collect_image_alt_text(&events[image_start..], markdown)
    };

    assert_eq!(alt_text("![Zed logo](logo.png)"), Some("Zed logo".into()));
    assert_eq!(alt_text("![Zed *logo*](logo.png)"), Some("Zed logo".into()));
    assert_eq!(
        alt_text("![logo](logo.png) trailing text"),
        Some("logo".into())
    );
    assert_eq!(alt_text("![](logo.png) trailing text"), None);
}

#[test]
fn test_task_list_marker_for_item() {
    // Small helper that takes the Markdown contents and returns a vector of
    // all task list marker strings as well as whether they are checked or
    // not.
    let task_marker_states = |markdown: &str| -> Vec<(String, bool)> {
        let events = parse_markdown_with_options(markdown, false, false, false).events;

        events
            .iter()
            .enumerate()
            .filter_map(|(index, (_, event))| {
                matches!(event, MarkdownEvent::Start(MarkdownTag::Item))
                    .then(|| task_list_marker_for_item(&events, index))
                    .flatten()
            })
            .map(|(range, checked)| (markdown[range].to_string(), checked))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        task_marker_states("- [ ] task"),
        vec![("[ ]".to_string(), false)]
    );
    assert_eq!(
        task_marker_states("- [x] first\n\n- [ ] second"),
        vec![("[x]".to_string(), true), ("[ ]".to_string(), false)]
    );
    assert_eq!(
        task_marker_states("- [ ] top task\n\n- [x] done task\n\n  - [x] nested done\n"),
        vec![
            ("[ ]".to_string(), false),
            ("[x]".to_string(), true),
            ("[x]".to_string(), true)
        ]
    );
    assert_eq!(task_marker_states("- ordinary item"), vec![]);
}

#[test]
fn test_table_checkbox_detection() {
    let md = "| Done |\n|------|\n| [x] |\n| [ ] |";
    let events = parse_markdown_with_options(md, false, false, false).events;

    let mut in_table = false;
    let mut cell_texts: Vec<String> = Vec::new();
    let mut current_cell = String::new();

    for (range, event) in &events {
        match event {
            MarkdownEvent::Start(MarkdownTag::Table(_)) => in_table = true,
            MarkdownEvent::End(MarkdownTagEnd::Table) => in_table = false,
            MarkdownEvent::Start(MarkdownTag::TableCell) => current_cell.clear(),
            MarkdownEvent::End(MarkdownTagEnd::TableCell) => {
                if in_table {
                    cell_texts.push(current_cell.clone());
                }
            }
            MarkdownEvent::Text if in_table => {
                current_cell.push_str(&md[range.clone()]);
            }
            _ => {}
        }
    }

    let checkbox_cells: Vec<&String> = cell_texts
        .iter()
        .filter(|t| {
            let trimmed = t.trim();
            trimmed == "[x]" || trimmed == "[X]" || trimmed == "[ ]"
        })
        .collect();
    assert_eq!(
        checkbox_cells.len(),
        2,
        "Expected 2 checkbox cells, got: {cell_texts:?}"
    );
    assert_eq!(checkbox_cells[0].trim(), "[x]");
    assert_eq!(checkbox_cells[1].trim(), "[ ]");
}

#[test]
fn test_table_checkbox_marker_source_range() {
    let md = "| Done |\n|------|\n|  [x]  |\n| [ ] |";
    let events = parse_markdown_with_options(md, false, false, false).events;

    let mut in_cell = false;
    let mut pending_text = String::new();
    let mut mappings: Vec<SourceMapping> = Vec::new();
    let mut cell_ranges: Vec<Range<usize>> = Vec::new();

    for (range, event) in &events {
        match event {
            MarkdownEvent::Start(MarkdownTag::TableCell) => {
                in_cell = true;
                pending_text.clear();
                mappings.clear();
            }
            MarkdownEvent::End(MarkdownTagEnd::TableCell) => {
                if in_cell {
                    let trimmed = pending_text.trim();
                    if trimmed == "[x]" || trimmed == "[X]" || trimmed == "[ ]" {
                        let leading = pending_text.len() - pending_text.trim_start().len();
                        let rendered = leading..leading + trimmed.len();
                        let marker_source = source_range_for_rendered(&mappings, &rendered)
                            .expect("marker source range");
                        cell_ranges.push(marker_source);
                    }
                }
                in_cell = false;
            }
            MarkdownEvent::Text if in_cell => {
                mappings.push(SourceMapping {
                    rendered_index: pending_text.len(),
                    source_index: range.start,
                });
                pending_text.push_str(&md[range.clone()]);
            }
            _ => {}
        }
    }

    assert_eq!(cell_ranges.len(), 2);
    for marker_range in &cell_ranges {
        let slice = &md[marker_range.clone()];
        assert!(
            slice == "[x]" || slice == "[X]" || slice == "[ ]",
            "expected `[x]`/`[X]`/`[ ]`, got {slice:?} at {marker_range:?}"
        );
    }
}

#[gpui::test]
fn test_escaped_pipes_in_inline_code_inside_tables(cx: &mut TestAppContext) {
    let markdown = "\
| Pattern | What it does |
| --- | --- |
| `^echo(\\s\\|$)` | command pattern |
| `a\\|b` | alternation |
| `(a\\|b)` | grouped alternation |
| `a\\|\\|b` | empty middle alternative |";
    let rendered = render_markdown(markdown, cx);
    let text = rendered.text_for_range(0..markdown.len());

    assert_eq!(
        text,
        "Pattern\n\
             What it does\n\
             ^echo(\\s|$)\n\
             command pattern\n\
             a|b\n\
             alternation\n\
             (a|b)\n\
             grouped alternation\n\
             a||b\n\
             empty middle alternative"
    );
}

#[test]
fn test_source_range_for_rendered_handles_split_chunks() {
    let mappings = vec![
        SourceMapping {
            rendered_index: 0,
            source_index: 20,
        },
        SourceMapping {
            rendered_index: 1,
            source_index: 21,
        },
        SourceMapping {
            rendered_index: 2,
            source_index: 22,
        },
    ];

    let range = source_range_for_rendered(&mappings, &(0..3)).unwrap();
    assert_eq!(range, 20..23);

    let range = source_range_for_rendered(&mappings, &(1..2)).unwrap();
    assert_eq!(range, 21..22);

    assert_eq!(source_range_for_rendered(&mappings, &(2..2)), None);
}

#[gpui::test]
fn test_inline_code_word_selection_excludes_backticks(cx: &mut TestAppContext) {
    // Test that double-clicking on inline code selects just the code content,
    // not the backticks. This verifies the fix for the bug where selecting
    // inline code would include the trailing backtick.
    let rendered = render_markdown("use `blah` here", cx);

    // Source layout: "use `blah` here"
    //                 0123456789...
    // The inline code "blah" is at source positions 5-8 (content range 5..9)

    // Click inside "blah" - should select just "blah", not "blah`"
    let word_range = rendered.surrounding_word_range(6); // 'l' in "blah"

    // text_for_range extracts from the rendered text (without backticks), so it
    // would return "blah" even with a wrong source range. We check it anyway.
    let selected_text = rendered.text_for_range(word_range.clone());
    assert_eq!(selected_text, "blah");

    // The source range is what matters for copy_as_markdown and selected_text,
    // which extract directly from the source. With the bug, this would be 5..10
    // which includes the closing backtick at position 9.
    assert_eq!(word_range, 5..9);
}

#[gpui::test]
fn test_surrounding_word_range_respects_word_characters(cx: &mut TestAppContext) {
    let rendered = render_markdown("foo.bar() baz", cx);

    // Double clicking on 'f' in "foo" - should select just "foo"
    let word_range = rendered.surrounding_word_range(0);
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "foo");

    // Double clicking on 'b' in "bar" - should select just "bar"
    let word_range = rendered.surrounding_word_range(4);
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "bar");

    // Double clicking on 'b' in "baz" - should select "baz"
    let word_range = rendered.surrounding_word_range(10);
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "baz");

    // Double clicking selects word characters in code blocks
    let javascript_language = Arc::new(Language::new(
        LanguageConfig {
            name: "JavaScript".into(),
            matcher: (LanguageMatcher {
                path_suffixes: vec!["js".to_string()],
                ..Default::default()
            })
            .into(),
            word_characters: ['$', '#'].into_iter().collect(),
            ..Default::default()
        },
        None,
    ));

    let language_registry = Arc::new(LanguageRegistry::test(cx.executor()));
    language_registry.add(javascript_language);

    let rendered = render_markdown_with_language_registry(
        "```javascript\n$foo #bar\n```",
        Some(language_registry),
        cx,
    );

    let word_range = rendered.surrounding_word_range(14);
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "$foo");

    let word_range = rendered.surrounding_word_range(19);
    let selected_text = rendered.text_for_range(word_range);
    assert_eq!(selected_text, "#bar");
}

#[gpui::test]
fn test_all_selection(cx: &mut TestAppContext) {
    let rendered = render_markdown("Hello world\n\nThis is a test\n\nwith multiple lines", cx);

    let total_length = rendered
        .lines
        .last()
        .map(|line| line.source_end)
        .unwrap_or(0);

    let mut selection = Selection {
        start: 0,
        end: total_length,
        reversed: false,
        pending: true,
        mode: SelectMode::All,
    };

    selection.set_head(5, &rendered); // Try to set head in middle
    assert_eq!(selection.start, 0);
    assert_eq!(selection.end, total_length);
    assert!(!selection.reversed);

    selection.set_head(25, &rendered); // Try to set head near end
    assert_eq!(selection.start, 0);
    assert_eq!(selection.end, total_length);
    assert!(!selection.reversed);

    let selected_text = rendered.text_for_range(selection.start..selection.end);
    assert_eq!(
        selected_text,
        "Hello world\nThis is a test\nwith multiple lines"
    );
}

fn nbsp(n: usize) -> String {
    "\u{00A0}".repeat(n)
}

#[test]
fn test_escape_plain_text() {
    assert_eq!(Markdown::escape("hello world"), "hello world");
    assert_eq!(Markdown::escape(""), "");
    assert_eq!(Markdown::escape("café ☕ naïve"), "café ☕ naïve");
}

#[test]
fn test_escape_punctuation() {
    assert_eq!(Markdown::escape("hello `world`"), r"hello \`world\`");
    assert_eq!(Markdown::escape("a|b"), r"a\|b");
}

#[test]
fn test_escape_leading_spaces() {
    assert_eq!(Markdown::escape("    hello"), [&nbsp(4), "hello"].concat());
    assert_eq!(
        Markdown::escape("    | { a: string }"),
        [&nbsp(4), r"\| \{ a\: string \}"].concat()
    );
    assert_eq!(
        Markdown::escape("  first\n  second"),
        [&nbsp(2), "first\n\n", &nbsp(2), "second"].concat()
    );
    assert_eq!(Markdown::escape("hello   world"), "hello   world");
}

#[test]
fn test_escape_leading_tabs() {
    assert_eq!(Markdown::escape("\thello"), [&nbsp(4), "hello"].concat());
    assert_eq!(
        Markdown::escape("hello\n\t\tindented"),
        ["hello\n\n", &nbsp(8), "indented"].concat()
    );
    assert_eq!(
        Markdown::escape(" \t hello"),
        [&nbsp(1 + 4 + 1), "hello"].concat()
    );
    assert_eq!(Markdown::escape("hello\tworld"), "hello\tworld");
}

#[test]
fn test_escape_newlines() {
    assert_eq!(Markdown::escape("a\nb"), "a\n\nb");
    assert_eq!(Markdown::escape("a\n\nb"), "a\n\n\n\nb");
    assert_eq!(Markdown::escape("\nhello"), "\n\nhello");
}

#[test]
fn test_escape_multiline_diagnostic() {
    assert_eq!(
        Markdown::escape("    | { a: string }\n    | { b: number }"),
        [
            &nbsp(4),
            r"\| \{ a\: string \}",
            "\n\n",
            &nbsp(4),
            r"\| \{ b\: number \}",
        ]
        .concat()
    );
}

#[test]
fn test_escape_non_ascii() {
    // Cyrillic characters should not have backslashes added before them,
    // but ASCII punctuation should still be escaped.
    assert_eq!(Markdown::escape("Привет, мир"), r"Привет\, мир");
    // Test with markdown special characters mixed in
    assert_eq!(Markdown::escape("Привет, *мир*"), r"Привет\, \*мир\*");
    // Test with the exact example from the issue (single quotes are also ASCII punctuation)
    assert_eq!(
        Markdown::escape("Отсутствует пробел справа от ','"),
        r"Отсутствует пробел справа от \'\,\'"
    );
    // Test more non-ASCII scripts
    assert_eq!(
        Markdown::escape("こんにちは *world*"),
        r"こんにちは \*world\*"
    );
    assert_eq!(Markdown::escape("العربيّة [link]"), r"العربيّة \[link\]");
    assert_eq!(Markdown::escape("Ελληνικά _text_"), r"Ελληνικά \_text\_");
    assert_eq!(Markdown::escape("עברית `code`"), r"עברית \`code\`");
    // Non-ASCII followed by ASCII punctuation
    assert_eq!(Markdown::escape("Test: тест"), r"Test\: тест");
}

fn has_code_block(markdown: &str) -> bool {
    let parsed_data = parse_markdown_with_options(markdown, false, false, false);
    parsed_data
        .events
        .iter()
        .any(|(_, event)| matches!(event, MarkdownEvent::Start(MarkdownTag::CodeBlock { .. })))
}

#[test]
fn test_escape_output_len_matches_precomputed() {
    let cases = [
        "",
        "hello world",
        "hello `world`",
        "    hello",
        "    | { a: string }",
        "\thello",
        "hello\n\t\tindented",
        " \t hello",
        "hello\tworld",
        "a\nb",
        "a\n\nb",
        "\nhello",
        "    | { a: string }\n    | { b: number }",
        "café ☕ naïve",
    ];
    for input in cases {
        let mut escaper = MarkdownEscaper::new();
        let precomputed: usize = input.chars().map(|c| escaper.next(c).output_len(c)).sum();

        let mut escaper = MarkdownEscaper::new();
        let mut output = String::new();
        for c in input.chars() {
            escaper.next(c).write_to(c, &mut output);
        }

        assert_eq!(precomputed, output.len(), "length mismatch for {:?}", input);
    }
}

#[gpui::test]
fn test_inline_br_renders_as_line_break(cx: &mut TestAppContext) {
    let options = MarkdownOptions {
        parse_html: true,
        ..Default::default()
    };

    for br in ["<br>", "<br/>", "<br />"] {
        let md = format!("first{br}second");
        let rendered = render_markdown_with_options(&md, None, options, cx);
        let text: String = rendered
            .lines
            .iter()
            .map(|line| line.layout.wrapped_text())
            .collect();
        assert!(
            !text.contains(br),
            "{br} should not appear as literal text; got: {text:?}"
        );
        assert!(
            text.contains("first\nsecond"),
            "{br} should produce a newline between 'first' and 'second'; got: {text:?}"
        );
    }
}

#[gpui::test]
fn test_hard_break_in_text_paragraph_after_paragraph(cx: &mut TestAppContext) {
    let options = MarkdownOptions {
        parse_html: true,
        ..Default::default()
    };
    let rendered = render_markdown_with_options("para one\n\nfirst<br>second", None, options, cx);
    let all_text: String = rendered
        .lines
        .iter()
        .map(|line| line.layout.wrapped_text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("first") && all_text.contains("second"),
        "both sides of <br> should be present; got: {all_text:?}"
    );
    assert!(
        !all_text.contains("<br>"),
        "<br> should not appear as literal text; got: {all_text:?}"
    );
}

#[test]
fn test_escape_prevents_code_block() {
    let diagnostic = "    | { a: string }";
    assert!(has_code_block(diagnostic));
    assert!(!has_code_block(&Markdown::escape(diagnostic)));
}

#[gpui::test]
fn test_link_detected_for_source_index(cx: &mut TestAppContext) {
    let rendered = render_markdown("[Click here](https://example.com)", cx);

    assert_eq!(rendered.links.len(), 1);
    assert_eq!(rendered.links[0].destination_url, "https://example.com");

    // Source index 1 ('C' in "Click") is inside the link's source range
    let link = rendered.link_for_source_index(1);
    assert!(link.is_some());
    assert_eq!(link.unwrap().destination_url, "https://example.com");

    // A source index past the end of the link range returns None
    let past_end = rendered.links[0].source_range.end;
    assert!(rendered.link_for_source_index(past_end).is_none());
}

#[gpui::test]
fn test_link_for_source_index_ignores_plain_text(cx: &mut TestAppContext) {
    let rendered = render_markdown("Hello world", cx);

    assert!(rendered.links.is_empty());
    assert!(rendered.link_for_source_index(0).is_none());
    assert!(rendered.link_for_source_index(5).is_none());
}

#[gpui::test]
fn test_code_span_link_detected_for_source_index(cx: &mut TestAppContext) {
    let source = "see `foo.rs` for details";
    let rendered = render_markdown_with_code_span_link(
        source,
        |text, _cx| (text == "foo.rs").then(|| "file:///tmp/foo.rs".into()),
        cx,
    );

    assert_eq!(rendered.links.len(), 1);
    assert_eq!(rendered.links[0].destination_url, "file:///tmp/foo.rs");

    let code_index = source.find("foo.rs").unwrap();
    let link = rendered.link_for_source_index(code_index);
    assert!(link.is_some());
    assert_eq!(link.unwrap().destination_url, "file:///tmp/foo.rs");

    assert!(
        rendered
            .link_for_source_index(source.find("see").unwrap())
            .is_none()
    );
}

#[gpui::test]
fn test_code_span_link_receives_decoded_inline_code(cx: &mut TestAppContext) {
    let source = r"| Pattern |
| --- |
| `a\|b` |";
    let rendered = render_markdown_with_code_span_link(
        source,
        |text, _cx| (text == "a|b").then(|| "file:///tmp/a-or-b".into()),
        cx,
    );

    assert_eq!(rendered.links.len(), 1);
    assert_eq!(rendered.links[0].destination_url, "file:///tmp/a-or-b");
}

#[gpui::test]
fn test_code_span_link_ignores_code_when_mouse_interaction_is_prevented(cx: &mut TestAppContext) {
    let callback_count = Arc::new(AtomicUsize::new(0));
    let rendered = render_markdown_with_code_span_link_style(
        "see `foo.rs` for details",
        MarkdownStyle {
            prevent_mouse_interaction: true,
            ..MarkdownStyle::default()
        },
        {
            let callback_count = callback_count.clone();
            move |text, _cx| {
                callback_count.fetch_add(1, Ordering::Relaxed);
                (text == "foo.rs").then(|| "file:///tmp/foo.rs".into())
            }
        },
        cx,
    );

    assert!(rendered.links.is_empty());
    assert_eq!(callback_count.load(Ordering::Relaxed), 0);
}

#[gpui::test]
fn test_code_span_link_ignores_code_without_callback(cx: &mut TestAppContext) {
    let rendered = render_markdown("see `foo.rs` for details", cx);

    assert!(rendered.links.is_empty());
}

#[gpui::test]
fn test_code_span_link_ignores_code_inside_markdown_link(cx: &mut TestAppContext) {
    let source = "see [`foo.rs`](https://example.com) for details";
    let rendered = render_markdown_with_code_span_link(
        source,
        |text, _cx| (text == "foo.rs").then(|| "file:///tmp/foo.rs".into()),
        cx,
    );

    assert_eq!(rendered.links.len(), 1);
    assert_eq!(rendered.links[0].destination_url, "https://example.com");
}

#[gpui::test]
fn test_context_menu_link_initial_state(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown =
        cx.new(|cx| Markdown::new("Hello [world](https://example.com)".into(), None, None, cx));
    cx.run_until_parked();

    cx.update(|_window, cx| {
        assert!(markdown.read(cx).context_menu_link().is_none());
    });
}

#[gpui::test]
fn test_url_hover_callback(cx: &mut TestAppContext) {
    struct HoverTestView {
        markdown: Entity<Markdown>,
        hovered_urls: Rc<RefCell<Vec<Option<SharedString>>>>,
    }

    impl Render for HoverTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let hovered_urls = self.hovered_urls.clone();
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default()).on_url_hover(
                    move |url, _, _| {
                        hovered_urls.borrow_mut().push(url);
                    },
                ),
            )
        }
    }

    ensure_theme_initialized(cx);
    let hovered_urls = Rc::new(RefCell::new(Vec::new()));
    let (_, cx) = cx.add_window_view({
        let hovered_urls = hovered_urls.clone();
        move |_, cx| HoverTestView {
            markdown: cx
                .new(|cx| Markdown::new("[link](https://example.com)".into(), None, None, cx)),
            hovered_urls,
        }
    });
    cx.run_until_parked();

    cx.simulate_mouse_move(point(px(8.), px(8.)), None, gpui::Modifiers::default());
    assert_eq!(
        hovered_urls.borrow().last().cloned().flatten().as_deref(),
        Some("https://example.com")
    );

    cx.simulate_mouse_move(point(px(500.), px(500.)), None, gpui::Modifiers::default());
    assert_eq!(hovered_urls.borrow().last(), Some(&None));
}

#[gpui::test]
fn test_url_hover_callback_for_linked_image(cx: &mut TestAppContext) {
    struct HoverTestView {
        markdown: Entity<Markdown>,
        hovered_urls: Rc<RefCell<Vec<Option<SharedString>>>>,
    }

    impl Render for HoverTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let hovered_urls = self.hovered_urls.clone();
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                    .image_resolver(|_, _| Some(loaded_image_source()))
                    .on_url_hover(move |url, _, _| {
                        hovered_urls.borrow_mut().push(url);
                    }),
            )
        }
    }

    ensure_theme_initialized(cx);
    let hovered_urls = Rc::new(RefCell::new(Vec::new()));
    let (_, cx) = cx.add_window_view({
        let hovered_urls = hovered_urls.clone();
        move |_, cx| HoverTestView {
            markdown: cx.new(|cx| {
                Markdown::new(
                    "[![badge](https://example.com/badge.png)](https://example.com)".into(),
                    None,
                    None,
                    cx,
                )
            }),
            hovered_urls,
        }
    });
    cx.run_until_parked();

    cx.simulate_mouse_move(point(px(4.), px(4.)), None, gpui::Modifiers::default());
    assert_eq!(
        hovered_urls.borrow().last().cloned().flatten().as_deref(),
        Some("https://example.com")
    );

    cx.simulate_mouse_move(point(px(8.), px(8.)), None, gpui::Modifiers::default());
    assert_eq!(
        hovered_urls.borrow().last().cloned().flatten().as_deref(),
        Some("https://example.com")
    );

    cx.simulate_mouse_move(point(px(500.), px(500.)), None, gpui::Modifiers::default());
    assert_eq!(hovered_urls.borrow().last(), Some(&None));
}

#[gpui::test]
fn test_capture_for_context_menu(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    let markdown = cx.new(|cx| Markdown::new("some text".into(), None, None, cx));
    cx.run_until_parked();

    // Simulates right-clicking on a link, with "text" selected
    let url: SharedString = "https://example.com".into();
    markdown.update(cx, |md, _cx| {
        md.selection.start = 5;
        md.selection.end = 9;
        md.capture_for_context_menu(Some(url.clone()), None);
    });
    cx.update(|_window, cx| {
        let markdown = markdown.read(cx);
        assert_eq!(
            markdown.context_menu_link().map(SharedString::as_ref),
            Some("https://example.com")
        );
        assert_eq!(
            markdown
                .context_menu_selected_markdown()
                .map(SharedString::as_ref),
            Some("text")
        );
        assert_eq!(
            markdown
                .context_menu_selected_text()
                .map(SharedString::as_ref),
            Some("text")
        );
    });

    // Simulates right-clicking on plain text with no selection — everything is cleared
    markdown.update(cx, |md, _cx| {
        md.selection.start = 0;
        md.selection.end = 0;
        md.capture_for_context_menu(None, None);
    });
    cx.update(|_window, cx| {
        let markdown = markdown.read(cx);
        assert!(markdown.context_menu_link().is_none());
        assert!(markdown.context_menu_selected_markdown().is_none());
        assert!(markdown.context_menu_selected_text().is_none());
    });
}

#[gpui::test]
fn test_preview_body_font_size_is_rem_based(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    cx.update(|window, cx| {
        let style = MarkdownStyle::themed(MarkdownFont::Preview, window, cx);
        assert!(
            matches!(style.base_text_style.font_size, AbsoluteLength::Rems(_)),
            "preview body font size must be rem-based, got {:?}",
            style.base_text_style.font_size
        );
        assert!(
            matches!(
                style.container_style.text.font_size,
                Some(AbsoluteLength::Rems(_))
            ),
            "preview container font size must be rem-based, got {:?}",
            style.container_style.text.font_size
        );
    });
}

fn failing_image_source() -> ImageSource {
    ImageSource::Custom(Arc::new(|_, _| {
        Some(Err(gpui::ImageCacheError::Asset(
            "failed to load image".into(),
        )))
    }))
}

fn loaded_image_source() -> ImageSource {
    let buffer = image::ImageBuffer::from_pixel(16, 16, image::Rgba([0, 0, 0, 255]));
    ImageSource::Render(Arc::new(gpui::RenderImage::new(SmallVec::from_elem(
        image::Frame::new(buffer),
        1,
    ))))
}

fn open_markdown_image_test_window<'a>(
    source: &str,
    image_source: ImageSource,
    cx: &'a mut TestAppContext,
) -> &'a mut gpui::VisualTestContext {
    struct ImageTestView {
        markdown: Entity<Markdown>,
        image_source: ImageSource,
    }

    impl Render for ImageTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let image_source = self.image_source.clone();
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                    .image_resolver(move |_, _| Some(image_source.clone())),
            )
        }
    }

    ensure_theme_initialized(cx);

    let source = source.to_string();
    let (_, cx) = cx.add_window_view(|_, cx| ImageTestView {
        markdown: cx.new(|cx| Markdown::new(source.into(), None, None, cx)),
        image_source,
    });
    cx.run_until_parked();
    cx
}

#[gpui::test]
fn test_clicking_image_fallback_opens_image_url(cx: &mut TestAppContext) {
    let cx = open_markdown_image_test_window(
        "![alt text](https://example.com/image.png)",
        failing_image_source(),
        cx,
    );

    cx.simulate_click(point(px(8.), px(8.)), gpui::Modifiers::default());
    assert_eq!(
        cx.opened_url(),
        Some("https://example.com/image.png".to_string())
    );
}

#[gpui::test]
fn test_clicking_image_fallback_inside_link_opens_link_url(cx: &mut TestAppContext) {
    let cx = open_markdown_image_test_window(
        "[![alt text](https://example.com/image.png)](https://example.com/link)",
        failing_image_source(),
        cx,
    );

    cx.simulate_click(point(px(8.), px(8.)), gpui::Modifiers::default());
    assert_eq!(
        cx.opened_url(),
        Some("https://example.com/link".to_string())
    );
}

#[gpui::test]
fn test_clicking_loaded_image_inside_link_opens_link_url(cx: &mut TestAppContext) {
    let cx = open_markdown_image_test_window(
        "[![alt text](https://example.com/image.png)](https://example.com/link)",
        loaded_image_source(),
        cx,
    );

    cx.simulate_click(point(px(8.), px(8.)), gpui::Modifiers::default());
    assert_eq!(
        cx.opened_url(),
        Some("https://example.com/link".to_string())
    );
}

#[track_caller]
fn assert_mappings(rendered: &RenderedText, expected: Vec<Vec<(usize, usize)>>) {
    assert_eq!(rendered.lines.len(), expected.len(), "line count mismatch");
    for (line_ix, line_mappings) in expected.into_iter().enumerate() {
        let line = &rendered.lines[line_ix];

        assert!(
            line.source_mappings.windows(2).all(|mappings| {
                mappings[0].source_index < mappings[1].source_index
                    && mappings[0].rendered_index < mappings[1].rendered_index
            }),
            "line {} has duplicate mappings: {:?}",
            line_ix,
            line.source_mappings
        );

        for (rendered_ix, source_ix) in line_mappings {
            assert_eq!(
                line.source_index_for_rendered_index(rendered_ix),
                source_ix,
                "line {}, rendered_ix {}",
                line_ix,
                rendered_ix
            );

            assert_eq!(
                line.rendered_index_for_source_index(source_ix),
                rendered_ix,
                "line {}, source_ix {}",
                line_ix,
                source_ix
            );
        }
    }
}

#[gpui::test]
fn test_bounds_for_source_range_skips_gaps_between_rendered_lines(cx: &mut TestAppContext) {
    let source = "First\n\nSecond";
    let rendered = render_markdown(source, cx);
    let highlight_bounds = rendered.bounds_for_source_range(0..source.len());
    assert_eq!(highlight_bounds.len(), rendered.lines.len());

    for (line, highlight_bounds) in rendered.lines.iter().zip(highlight_bounds.iter()) {
        let line_bounds = line.layout.bounds();
        assert_eq!(highlight_bounds.top(), line_bounds.top());
        assert_eq!(
            highlight_bounds.bottom(),
            line_bounds.top() + line.layout.line_height()
        );
    }
}

#[gpui::test]
fn test_bounds_for_source_range_returns_one_bound_per_soft_wrap_row(cx: &mut TestAppContext) {
    let sentence = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, \
            sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.";
    let source = [sentence, sentence, sentence, sentence].join(" ");
    let rendered = render_markdown(&source, cx);
    let line = &rendered.lines[0];
    let line_bounds = line.layout.bounds();
    let line_height = line.layout.line_height();
    let wrapped_line = line.layout.line_layout_for_index(0).unwrap();
    let visual_row_count = wrapped_line.wrap_boundaries().len() + 1;

    let highlight_bounds = rendered.bounds_for_source_range(0..source.len());
    assert_eq!(highlight_bounds.len(), visual_row_count);

    let mut row_top = line_bounds.top();
    for (row_index, row_bounds) in highlight_bounds.iter().enumerate() {
        assert_eq!(row_bounds.top(), row_top);
        assert_eq!(row_bounds.bottom(), row_top + line_height);
        assert!(
            row_bounds.size.width > Pixels::ZERO,
            "row {row_index} should have a non-empty highlight"
        );
        row_top += line_height;
    }
}

#[gpui::test]
fn test_heading_font_sizes_are_distinct(cx: &mut TestAppContext) {
    let rendered = render_markdown("# H1\n\n## H2\n\n### H3\n\nBody text", cx);

    assert!(
        rendered.lines.len() >= 4,
        "expected at least 4 rendered lines, got {}",
        rendered.lines.len()
    );

    let h1_line_height = rendered.lines[0].layout.line_height();
    let h2_line_height = rendered.lines[1].layout.line_height();
    let h3_line_height = rendered.lines[2].layout.line_height();
    let body_line_height = rendered.lines[3].layout.line_height();

    assert!(
        h1_line_height > h2_line_height,
        "H1 line height ({h1_line_height:?}) should be greater than H2 ({h2_line_height:?})"
    );
    assert!(
        h2_line_height > h3_line_height,
        "H2 line height ({h2_line_height:?}) should be greater than H3 ({h3_line_height:?})"
    );
    assert!(
        h3_line_height > body_line_height,
        "H3 line height ({h3_line_height:?}) should be greater than body text ({body_line_height:?})"
    );
}

fn preview_heading_weights(cx: &mut TestAppContext, font: MarkdownFont) -> [FontWeight; 6] {
    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    cx.update(|window, cx| {
        let style = MarkdownStyle::themed(font, window, cx);
        let levels = style
            .heading_level_styles
            .expect("preview markdown should define per-level heading styles");
        [
            levels.h1, levels.h2, levels.h3, levels.h4, levels.h5, levels.h6,
        ]
        .map(|level| {
            level
                .and_then(|level| level.font_weight)
                .expect("every preview heading level should set a font weight")
        })
    })
}

#[gpui::test]
fn test_markdown_preview_heading_font_weight_defaults_to_semibold(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    assert_eq!(
        preview_heading_weights(cx, MarkdownFont::Preview),
        [FontWeight::SEMIBOLD; 6]
    );
}

#[gpui::test]
fn test_markdown_preview_heading_font_weight_follows_setting(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings
                    .markdown_preview
                    .get_or_insert_default()
                    .heading_font_weight = Some(400.0.into());
            });
        });
    });
    cx.run_until_parked();

    assert_eq!(
        preview_heading_weights(cx, MarkdownFont::Preview),
        [FontWeight::NORMAL; 6]
    );

    let (_, cx) = cx.add_window_view(|_, _| TestWindow);
    cx.update(|window, cx| {
        let editor_style = MarkdownStyle::themed(MarkdownFont::Editor, window, cx);
        assert!(
            editor_style.heading_level_styles.is_none(),
            "the preview heading weight must not leak into editor markdown"
        );
    });
}

#[gpui::test]
fn test_ui_zoom_does_not_affect_markdown_preview(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.ui_font_size = Some(16.0.into());
                settings.markdown_preview.get_or_insert_default().font_size = None;
            });
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let before = ThemeSettings::get_global(cx).markdown_preview_font_size(cx);
        assert_eq!(before, px(16.0));

        theme_settings::adjust_ui_font_size(cx, |size| size + px(3.0));

        assert_eq!(ThemeSettings::get_global(cx).ui_font_size(cx), px(19.0));
        assert_eq!(
            ThemeSettings::get_global(cx).markdown_preview_font_size(cx),
            before
        );
    });
}

#[gpui::test]
fn test_markdown_preview_follows_ui_font_size_setting_when_unset(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.ui_font_size = Some(20.0.into());
                settings.markdown_preview.get_or_insert_default().font_size = None;
            });
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            ThemeSettings::get_global(cx).markdown_preview_font_size(cx),
            px(20.0)
        );
    });

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.theme.ui_font_size = Some(24.0.into());
            });
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(
            ThemeSettings::get_global(cx).markdown_preview_font_size(cx),
            px(24.0)
        );
    });
}

#[gpui::test]
fn test_code_block_line_height_follows_buffer_line_height_setting(cx: &mut TestAppContext) {
    let font_size = 14.0;
    let (tight_prose, tight_code) = rendered_prose_and_code_line_heights(cx, font_size, 1.2);
    let (loose_prose, loose_code) = rendered_prose_and_code_line_heights(cx, font_size, 1.8);

    // Left unset, code blocks fall back to the ambient default of ~1.618
    // regardless of this setting.
    assert!(
        (tight_code - px(font_size * 1.2)).abs() <= px(0.5),
        "code block line height ({tight_code:?}) should be ~{} at buffer_line_height 1.2",
        font_size * 1.2
    );
    assert!(
        (loose_code - px(font_size * 1.8)).abs() <= px(0.5),
        "code block line height ({loose_code:?}) should be ~{} at buffer_line_height 1.8",
        font_size * 1.8
    );

    // Prose leading is set per element as `rems(1.3)` and is a typographic
    // choice independent of the buffer's line height, so it must not move.
    assert_eq!(
        tight_prose, loose_prose,
        "prose line height should not follow buffer_line_height"
    );
}

#[gpui::test]
fn test_code_block_line_height_tracks_overridden_code_font_size(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.markdown_preview.get_or_insert_default().font_size = Some(14.0.into());
                settings.theme.buffer_line_height = Some(settings::BufferLineHeight::Custom(1.5));
            });
        });
    });
    cx.run_until_parked();

    let mut style = {
        let window = cx.add_empty_window();
        window.update(|window, cx| MarkdownStyle::themed(MarkdownFont::Preview, window, cx))
    };

    let overridden_font_size = 28.0;
    style.code_block.text.font_size = Some(px(overridden_font_size).into());

    let markdown =
        cx.new(|cx| Markdown::new("Body text\n\n```\nfoo\nbar\n```\n".into(), None, None, cx));
    let rendered = render_markdown_entity_in_view(markdown, style, None, None, cx);
    let [_, code] = &rendered.lines[..] else {
        panic!(
            "expected a prose line and a code block line, got {} lines",
            rendered.lines.len()
        )
    };

    let code_line_height = code.layout.line_height();
    assert!(
        (code_line_height - px(overridden_font_size * 1.5)).abs() <= px(0.5),
        "code block line height ({code_line_height:?}) should follow the overridden \
             font size, expected ~{}",
        overridden_font_size * 1.5
    );
}

#[gpui::test]
fn test_wide_table_scrolls_horizontally(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let source = indoc::indoc! {r#"
            | left | right |
            | --- | --- |
            | value | far_right_cell_content_that_is_much_wider_than_the_viewport |
        "#};
    let left_cell_start = source.find("left").expect("left cell should be present");
    let left_cell_range = left_cell_start..left_cell_start + "left".len();
    let right_cell = "far_right_cell_content_that_is_much_wider_than_the_viewport";
    let right_cell_start = source
        .find(right_cell)
        .expect("right cell should be present");
    let right_cell_range = right_cell_start..right_cell_start + right_cell.len();

    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    let rendered_text = Rc::new(RefCell::new(None));
    let (_, cx) = cx.add_window_view({
        let rendered_text = rendered_text.clone();
        move |_, _| MarkdownTestView {
            markdown,
            style: MarkdownStyle {
                table_columns_min_size: true,
                ..MarkdownStyle::default()
            },
            code_span_link: None,
            rendered_text,
        }
    });
    cx.simulate_resize(size(px(300.), px(200.)));
    cx.run_until_parked();

    let (event_position, right_cell_before_scroll) = {
        let rendered_text = rendered_text.borrow();
        let rendered_text = rendered_text
            .as_ref()
            .expect("markdown should be rendered before scrolling");
        let event_position = rendered_text
            .bounds_for_source_range(left_cell_range)
            .into_iter()
            .next()
            .expect("left cell should have bounds")
            .center();
        let right_cell_bounds = rendered_text
            .bounds_for_source_range(right_cell_range.clone())
            .into_iter()
            .next()
            .expect("right cell should have bounds");
        (event_position, right_cell_bounds)
    };

    cx.simulate_event(ScrollWheelEvent {
        position: event_position,
        delta: ScrollDelta::Pixels(point(px(-100.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    cx.run_until_parked();

    let right_cell_after_scroll = rendered_text
        .borrow()
        .as_ref()
        .expect("markdown should be rendered after scrolling")
        .bounds_for_source_range(right_cell_range)
        .into_iter()
        .next()
        .expect("right cell should have bounds after scrolling");

    assert!(right_cell_after_scroll.left() < right_cell_before_scroll.left());
    assert_eq!(
        right_cell_after_scroll.top(),
        right_cell_before_scroll.top()
    );
}

#[gpui::test]
fn test_highlights_are_clipped_to_scrollable_code_block(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let source = indoc::indoc! {r#"
            ```txt
            one_extremely_long_code_line_that_overflows_the_viewport_and_keeps_going_and_going
            ```
        "#};
    let code_line =
        "one_extremely_long_code_line_that_overflows_the_viewport_and_keeps_going_and_going";
    let code_start = source.find(code_line).expect("code line should be present");
    let code_range = code_start..code_start + code_line.len();

    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    markdown.update(cx, |markdown, cx| {
        markdown.set_search_highlights(vec![code_range.clone()], None, cx);
    });
    let (_, cx) = cx.add_window_view(move |_, _| MarkdownTestView {
        markdown,
        style: MarkdownStyle {
            code_block_overflow_x_scroll: true,
            ..MarkdownStyle::default()
        },
        code_span_link: None,
        rendered_text: Rc::new(RefCell::new(None)),
    });
    let window_width = px(300.);
    cx.simulate_resize(size(window_width, px(200.)));
    cx.run_until_parked();

    let highlight_color = cx.update(|_, cx| cx.theme().colors().search_match_background);

    /// Returns the unclipped bounds and the content mask of the sole
    /// highlight quad in the last painted frame, in logical pixels.
    fn painted_highlight(
        cx: &mut VisualTestContext,
        highlight_color: Hsla,
    ) -> (Bounds<Pixels>, Bounds<Pixels>) {
        cx.update(|window, _| {
            let scale_factor = window.scale_factor();
            let unscale = |bounds: Bounds<gpui::ScaledPixels>| {
                Bounds::new(
                    point(
                        px(bounds.origin.x.as_f32() / scale_factor),
                        px(bounds.origin.y.as_f32() / scale_factor),
                    ),
                    size(
                        px(bounds.size.width.as_f32() / scale_factor),
                        px(bounds.size.height.as_f32() / scale_factor),
                    ),
                )
            };
            let quads = window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.background == highlight_color.into())
                .collect::<Vec<_>>();
            assert_eq!(quads.len(), 1, "expected exactly one highlight quad");
            (
                unscale(quads[0].bounds),
                unscale(quads[0].content_mask.bounds),
            )
        })
    }

    let (quad_bounds, content_mask) = painted_highlight(cx, highlight_color);
    let visible_bounds = quad_bounds.intersect(&content_mask);
    assert!(quad_bounds.right() > window_width);
    assert!(visible_bounds.right() <= window_width);
    assert_eq!(visible_bounds.left(), quad_bounds.left());
    let event_position = visible_bounds.center();

    cx.simulate_event(ScrollWheelEvent {
        position: event_position,
        delta: ScrollDelta::Pixels(point(px(-100.), px(0.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
    });
    cx.run_until_parked();

    let (quad_bounds, content_mask) = painted_highlight(cx, highlight_color);
    let visible_bounds = quad_bounds.intersect(&content_mask);
    assert!(quad_bounds.left() < px(0.));
    assert!(visible_bounds.left() >= px(0.));
    assert!(visible_bounds.right() <= window_width);
}

#[gpui::test]
fn test_search_and_selection_below_aligned_inline_code(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    for alignment in ["---", ":---:", "---:"] {
        for text in ["xx", "é中🙂"] {
            let source =
                format!("| WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW |\n| {alignment} |\n| ~~`{text}`~~ |\n");
            let start = source.find(text).expect("inline code is present");
            let range = start..start + text.len();
            let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
            markdown.update(cx, |markdown, cx| {
                markdown.selection.start = range.start;
                markdown.selection.end = range.end;
                markdown.set_search_highlights(vec![range], None, cx);
            });
            let (_, cx) = cx.add_window_view(move |_, _| MarkdownTestView {
                markdown,
                style: MarkdownStyle {
                    inline_code: TextStyleRefinement {
                        background_color: Some(gpui::green()),
                        ..TextStyleRefinement::default()
                    },
                    selection_background_color: gpui::red(),
                    ..MarkdownStyle::default()
                },
                code_span_link: None,
                rendered_text: Rc::new(RefCell::new(None)),
            });
            cx.run_until_parked();
            cx.update(|window, cx| {
                let quads = window.painted_quads();
                let selection_bounds = quads
                    .iter()
                    .find(|quad| quad.background == Background::from(gpui::red()))
                    .expect("selection is painted")
                    .bounds;
                let order_for_color = |color| {
                    let orders = quads
                        .iter()
                        .filter(|quad| {
                            quad.background == Background::from(color)
                                && quad.bounds.intersects(&selection_bounds)
                        })
                        .map(|quad| quad.order)
                        .collect::<Vec<_>>();
                    assert_eq!(orders.len(), 1);
                    orders[0]
                };
                let chip_order = order_for_color(gpui::green());
                let search_order = order_for_color(cx.theme().colors().search_match_background);
                let selection_order = order_for_color(gpui::red());
                let text_order = window
                    .painted_underlines()
                    .iter()
                    .map(|underline| underline.order)
                    .min()
                    .expect("strikethrough is painted");
                assert!(chip_order < search_order);
                assert!(search_order < selection_order);
                assert!(
                    selection_order < text_order,
                    "alignment={alignment}, text={text}, selection={selection_order}, glyphs={text_order}",
                );
            });
        }
    }
}

#[gpui::test]
fn test_search_highlights_are_painted_between_text_backgrounds_and_glyphs(cx: &mut TestAppContext) {
    ensure_theme_initialized(cx);
    let source = "~~[struck](https://zed.dev) through~~";
    let highlight_start = source
        .find("struck")
        .expect("highlighted text should be present");
    let highlight_range = highlight_start..highlight_start + "struck".len();
    let run_background_color = gpui::red();

    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    markdown.update(cx, |markdown, cx| {
        markdown.set_search_highlights(vec![highlight_range], None, cx);
    });
    let (_, cx) = cx.add_window_view(move |_, _| MarkdownTestView {
        markdown,
        style: MarkdownStyle {
            link: TextStyleRefinement {
                background_color: Some(run_background_color),
                ..Default::default()
            },
            ..MarkdownStyle::default()
        },
        code_span_link: None,
        rendered_text: Rc::new(RefCell::new(None)),
    });
    cx.run_until_parked();

    let highlight_color = cx.update(|_, cx| cx.theme().colors().search_match_background);
    cx.update(|window, _| {
        let quads = window.painted_quads();
        let order_of_quad_with = |color: Hsla| {
            quads
                .iter()
                .find(|quad| quad.background == color.into())
                .map(|quad| quad.order)
        };
        let run_background_order =
            order_of_quad_with(run_background_color).expect("link background should be painted");
        let highlight_order =
            order_of_quad_with(highlight_color).expect("search highlight should be painted");
        let text_order = window
            .painted_underlines()
            .iter()
            .map(|underline| underline.order)
            .min()
            .expect("strikethrough should be painted");
        assert!(
            run_background_order < highlight_order,
            "text run backgrounds must not cover search highlights"
        );
        assert!(
            highlight_order < text_order,
            "search highlight must be drawn below the text, otherwise opaque theme colors hide it"
        );
    });
}

struct FontRunRecordingTextSystem {
    text_system: NoopTextSystem,
    shaped_lines: Mutex<Vec<(String, Vec<usize>)>>,
}

impl PlatformTextSystem for FontRunRecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> anyhow::Result<()> {
        self.text_system.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        self.text_system.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> anyhow::Result<FontId> {
        self.text_system.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.text_system.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: FontId,
        glyph_id: GlyphId,
    ) -> anyhow::Result<Bounds<f32>> {
        self.text_system.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> anyhow::Result<Size<f32>> {
        self.text_system.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.text_system.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> anyhow::Result<Bounds<DevicePixels>> {
        self.text_system.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.text_system.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.shaped_lines
            .lock()
            .expect("shaped lines lock should not be poisoned")
            .push((text.to_string(), runs.iter().map(|run| run.len).collect()));
        self.text_system.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.text_system
            .recommended_rendering_mode(font_id, font_size)
    }
}

#[test]
fn test_runs_differing_only_in_background_are_shaped_separately() {
    let text_system = Arc::new(FontRunRecordingTextSystem {
        text_system: NoopTextSystem,
        shaped_lines: Mutex::default(),
    });
    let mut cx =
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system.clone());
    ensure_theme_initialized(&mut cx);
    let source = "a[f](https://zed.dev)i b";
    let markdown = cx.new(|cx| Markdown::new(source.into(), None, None, cx));
    let (_, cx) = cx.add_window_view(move |_, _| MarkdownTestView {
        markdown,
        style: MarkdownStyle {
            link: TextStyleRefinement {
                background_color: Some(gpui::red()),
                ..Default::default()
            },
            ..MarkdownStyle::default()
        },
        code_span_link: None,
        rendered_text: Rc::new(RefCell::new(None)),
    });
    cx.run_until_parked();

    let shaped_lines = text_system
        .shaped_lines
        .lock()
        .expect("shaped lines lock should not be poisoned");
    let (_, font_run_lengths) = shaped_lines
        .iter()
        .rev()
        .find(|(text, _)| text == "afi b")
        .expect("paragraph should be shaped");
    assert_eq!(font_run_lengths, &[1, 1, 3]);
}

/// Renders a paragraph followed by a fenced code block at the given
/// `buffer_line_height`, returning the rendered line heights of the
/// paragraph and of the first code block row.
///
/// Note that this does not reproduce the `WithRemSize` wrapper the real
/// preview renders inside, so rem-derived lengths (such as the `rems(1.3)`
/// prose leading) resolve against the default rem size rather than
/// `markdown_preview.font_size`. Code block metrics are unaffected, since
/// the code font size is set as absolute pixels.
fn rendered_prose_and_code_line_heights(
    cx: &mut TestAppContext,
    font_size: f32,
    buffer_line_height: f32,
) -> (Pixels, Pixels) {
    ensure_theme_initialized(cx);
    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.markdown_preview.get_or_insert_default().font_size =
                    Some(font_size.into());
                settings.theme.buffer_line_height =
                    Some(settings::BufferLineHeight::Custom(buffer_line_height));
            });
        });
    });
    cx.run_until_parked();

    let style = {
        let window = cx.add_empty_window();
        window.update(|window, cx| MarkdownStyle::themed(MarkdownFont::Preview, window, cx))
    };

    let markdown =
        cx.new(|cx| Markdown::new("Body text\n\n```\nfoo\nbar\n```\n".into(), None, None, cx));
    let rendered = render_markdown_entity_in_view(markdown, style, None, None, cx);

    let [prose, code] = &rendered.lines[..] else {
        panic!(
            "expected a prose line and a code block line, got {} lines",
            rendered.lines.len()
        )
    };
    (prose.layout.line_height(), code.layout.line_height())
}

fn rust_test_theme() -> SyntaxTheme {
    SyntaxTheme::new(
        [
            ("keyword", gpui::red()),
            ("function", gpui::blue()),
            ("type", gpui::green()),
        ]
        .into_iter()
        .map(|(name, color)| {
            (
                name.to_owned(),
                gpui::HighlightStyle {
                    color: Some(color),
                    ..gpui::HighlightStyle::default()
                },
            )
        }),
    )
}

fn markdown_with_rust_language(
    source: &str,
    cx: &mut TestAppContext,
) -> (Arc<Language>, Entity<Markdown>) {
    let language = language::rust_lang();
    language.set_theme(&rust_test_theme());
    let language_registry = Arc::new(LanguageRegistry::test(cx.executor()));
    language_registry.add(language.clone());
    let source = SharedString::from(source.to_owned());
    let markdown = cx.new(|cx| Markdown::new(source, Some(language_registry), None, cx));
    cx.run_until_parked();
    (language, markdown)
}

fn cached_code_block_highlights(
    markdown: &Entity<Markdown>,
    code_start: usize,
    cx: &mut TestAppContext,
) -> ResolvedHighlights {
    markdown.read_with(cx, |markdown, _| {
        let parsed = markdown.parsed_markdown();
        let event_index = parsed
            .events
            .iter()
            .position(|(range, event)| {
                range.start == code_start
                    && matches!(
                        event,
                        MarkdownEvent::Text | MarkdownEvent::SubstitutedText(_)
                    )
            })
            .map(MarkdownEventIndex)
            .expect("code block text event must exist");
        parsed
            .code_block_highlights
            .get(&event_index)
            .expect("code block highlights must be computed during parse")
            .clone()
    })
}

const WRAPPING_ROW_TABLE: &str = concat!(
    "| File | Summary |\n",
    "|---|---|\n",
    "| main.rs | [Unwrap](https://example.com/unwrap) on user input can panic when the input is empty or has odd characters in it |\n",
);

fn open_table_window<'a>(
    source: &str,
    width: Pixels,
    cx: &'a mut TestAppContext,
) -> (RenderedText, &'a mut gpui::VisualTestContext) {
    ensure_theme_initialized(cx);
    let markdown = cx.new(|cx| Markdown::new(source.to_string().into(), None, None, cx));
    cx.run_until_parked();
    let rendered_text = Rc::new(RefCell::new(None));
    let (_, cx) = cx.add_window_view({
        let rendered_text = rendered_text.clone();
        move |_, _| MarkdownTestView {
            markdown,
            style: MarkdownStyle {
                table_cell_padding: point(px(12.), px(12.)),
                ..MarkdownStyle::default()
            },
            code_span_link: None,
            rendered_text,
        }
    });
    cx.simulate_resize(size(width, px(600.)));
    cx.run_until_parked();
    let rendered = rendered_text
        .borrow()
        .clone()
        .expect("markdown should be rendered in the test view");
    (rendered, cx)
}

fn line_with_text<'a>(rendered: &'a RenderedText, text: &str) -> &'a RenderedLine {
    rendered
        .lines
        .iter()
        .find(|line| line.layout.text().starts_with(text))
        .expect("line should be rendered")
}

#[gpui::test]
fn test_link_on_the_first_row_of_a_wrapped_table_cell_is_clickable(cx: &mut TestAppContext) {
    let (rendered, cx) = open_table_window(WRAPPING_ROW_TABLE, px(400.), cx);
    let summary = line_with_text(&rendered, "Unwrap").layout.bounds();
    let file = line_with_text(&rendered, "main.rs").layout.bounds();
    assert!(
        summary.top() < file.top(),
        "the summary cell should wrap above its shorter neighbor"
    );

    cx.simulate_click(
        point(summary.left() + px(4.), summary.top() + px(4.)),
        Modifiers::default(),
    );
    assert_eq!(
        cx.opened_url(),
        Some("https://example.com/unwrap".to_string())
    );
}

#[gpui::test]
fn test_table_cell_padding_maps_to_its_own_cell(cx: &mut TestAppContext) {
    let source = "| a | b |\n|---|---|\n| one | two |\n| three | four |\n";
    let (rendered, _) = open_table_window(source, px(800.), cx);
    let two_start = source.find("two").expect("cell text");
    let four_start = source.find("four").expect("cell text");

    let two = line_with_text(&rendered, "two").layout.bounds();
    let above_two = point(two.left() + px(2.), two.top() - px(6.));
    let index = match rendered.source_index_for_position(above_two) {
        Ok(index) | Err(index) => index,
    };
    assert_eq!(index, two_start);

    let four = line_with_text(&rendered, "four").layout.bounds();
    let below_four = point(four.right() - px(2.), four.bottom() + px(6.));
    let index = match rendered.source_index_for_position(below_four) {
        Ok(index) | Err(index) => index,
    };
    assert_eq!(index, four_start + "four".len());
}

#[gpui::test]
fn test_copy_code_block_uses_parsed_text(cx: &mut TestAppContext) {
    for (source, expected) in [
        (
            "> ```bash\n> echo \"Zed is awesome!\"\n> ```",
            "echo \"Zed is awesome!\"\n",
        ),
        (
            "> Level 1\n> > Level 2\n> > ```bash\n> > echo \"Zed is awesome!\"\n> > ```",
            "echo \"Zed is awesome!\"\n",
        ),
        (
            "> [!NOTE]\n> This is a note containing code:\n> ```bash\n> echo \"Zed is awesome!\"\n> ```",
            "echo \"Zed is awesome!\"\n",
        ),
        (
            "> * Indentation plus quote:\n>   ```bash\n>   echo \"Zed is awesome!\"\n>   ```",
            "echo \"Zed is awesome!\"\n",
        ),
        (
            "* Here is a list item:\n  ```bash\n  echo \"Zed is awesome!\"\n  ```",
            "echo \"Zed is awesome!\"\n",
        ),
        ("> ~~~text\n> > comparison\n> ~~~", "> comparison\n"),
        (
            "> ```bash\n> echo \"Zed is awesome!\"\n",
            "echo \"Zed is awesome!\"\n",
        ),
        ("> ```text\n>\n> value\n>\n> ```", "\nvalue\n\n"),
    ] {
        assert_code_block_copy(source, expected, cx);
    }
}

#[gpui::test]
fn test_copy_button_copies_commonmark_code_block_content(cx: &mut TestAppContext) {
    struct CopyButtonTestView {
        markdown: Entity<Markdown>,
    }

    impl Render for CopyButtonTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                    .code_block_renderer(CodeBlockRenderer::Default {
                        copy_button_visibility: CopyButtonVisibility::AlwaysVisible,
                        wrap_button_visibility: WrapButtonVisibility::Hidden,
                        border: false,
                    }),
            )
        }
    }

    ensure_theme_initialized(cx);

    const NOT_COPIED: &str = "<copy button did not write to the clipboard>";

    let mut failures = Vec::new();
    for (example, source, expected_blocks) in COMMONMARK_CODE_BLOCK_EXAMPLES {
        let markdown = cx.new(|cx| Markdown::new(source.to_string().into(), None, None, cx));
        let (_, window_cx) = cx.add_window_view(|_, _| CopyButtonTestView {
            markdown: markdown.clone(),
        });
        window_cx.run_until_parked();

        let code_block_ends = markdown.read_with(window_cx, |markdown, _| {
            markdown
                .parsed_markdown()
                .events()
                .iter()
                .filter(|(_, event)| matches!(event, MarkdownEvent::End(MarkdownTagEnd::CodeBlock)))
                .map(|(range, _)| range.end)
                .collect::<Vec<_>>()
        });

        if code_block_ends.len() != expected_blocks.len() {
            failures.push(format!(
                "example {example}: rendered {} code blocks, expected {}\n  markdown: {source:?}",
                code_block_ends.len(),
                expected_blocks.len()
            ));
            continue;
        }

        for (block_index, (code_block_end, expected)) in code_block_ends
            .iter()
            .zip(expected_blocks.iter())
            .enumerate()
        {
            let block_number = block_index + 1;
            let selector: &'static str =
                format!("markdown_code_block_buttons_{code_block_end}").leak();
            let Some(copy_button) = window_cx.debug_bounds(selector) else {
                failures.push(format!(
                    "example {example}, code block {block_number}: no copy button rendered\n  markdown: {source:?}"
                ));
                continue;
            };

            window_cx.write_to_clipboard(ClipboardItem::new_string(NOT_COPIED.to_string()));
            window_cx.simulate_click(copy_button.center(), gpui::Modifiers::default());

            let copied = window_cx.read_from_clipboard().and_then(|clipboard_item| {
                match clipboard_item.entries() {
                    [gpui::ClipboardEntry::String(clipboard_string)] => {
                        Some(clipboard_string.text().clone())
                    }
                    _ => None,
                }
            });

            if copied.as_deref() != Some(*expected) {
                failures.push(format!(
                    "example {example}, code block {block_number}: https://spec.commonmark.org/0.31.2/#example-{example}\n  markdown: {source:?}\n  expected: {expected:?}\n  copied:   {copied:?}"
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "{} code blocks copied the wrong text across {} CommonMark examples:\n\n{}",
        failures.len(),
        COMMONMARK_CODE_BLOCK_EXAMPLES.len(),
        failures.join("\n\n")
    );
}

fn assert_code_block_copy(source: &str, expected: &str, cx: &mut TestAppContext) {
    struct CodeBlockCopyTestView {
        markdown: Entity<Markdown>,
    }

    impl Render for CodeBlockCopyTestView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                MarkdownElement::new(self.markdown.clone(), MarkdownStyle::default())
                    .code_block_renderer(CodeBlockRenderer::Default {
                        copy_button_visibility: CopyButtonVisibility::AlwaysVisible,
                        wrap_button_visibility: WrapButtonVisibility::Hidden,
                        border: false,
                    }),
            )
        }
    }

    ensure_theme_initialized(cx);

    let source = source.to_string();
    let (_, cx) = cx.add_window_view(|_, cx| CodeBlockCopyTestView {
        markdown: cx.new(|cx| Markdown::new(source.into(), None, None, cx)),
    });
    cx.run_until_parked();

    let copy_button_bounds = cx
        .debug_bounds("ICON-Copy")
        .expect("copy code button should be rendered");
    cx.write_to_clipboard(ClipboardItem::new_string(
        "<copy button did not write to the clipboard>".to_string(),
    ));
    cx.simulate_click(copy_button_bounds.center(), Modifiers::default());

    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()),
        Some(expected.to_string())
    );

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
}

/// CommonMark 0.31.2 examples that render code blocks, with each block's copied text.
const COMMONMARK_CODE_BLOCK_EXAMPLES: &[(u32, &str, &[&str])] = &[
    (1, "\tfoo\tbaz\t\tbim\n", &["foo\tbaz\t\tbim\n"]),
    (2, "  \tfoo\tbaz\t\tbim\n", &["foo\tbaz\t\tbim\n"]),
    (3, "    a\ta\n    ὐ\ta\n", &["a\ta\nὐ\ta\n"]),
    (5, "- foo\n\n\t\tbar\n", &["  bar\n"]),
    (6, ">\t\tfoo\n", &["  foo\n"]),
    (7, "-\t\tfoo\n", &["  foo\n"]),
    (8, "    foo\n\tbar\n", &["foo\nbar\n"]),
    (18, "    \\[\\]\n", &["\\[\\]\n"]),
    (19, "~~~\n\\[\\]\n~~~\n", &["\\[\\]\n"]),
    (24, "``` foo\\+bar\nfoo\n```\n", &["foo\n"]),
    (34, "``` f&ouml;&ouml;\nfoo\n```\n", &["foo\n"]),
    (36, "    f&ouml;f&ouml;\n", &["f&ouml;f&ouml;\n"]),
    (48, "    ***\n", &["***\n"]),
    (69, "    # foo\n", &["# foo\n"]),
    (
        85,
        "    Foo\n    ---\n\n    Foo\n---\n",
        &["Foo\n---\n\nFoo\n"],
    ),
    (100, "    foo\n---\n", &["foo\n"]),
    (
        107,
        "    a simple\n      indented code block\n",
        &["a simple\n  indented code block\n"],
    ),
    (
        110,
        "    <a/>\n    *hi*\n\n    - one\n",
        &["<a/>\n*hi*\n\n- one\n"],
    ),
    (
        111,
        "    chunk1\n\n    chunk2\n  \n \n \n    chunk3\n",
        &["chunk1\n\nchunk2\n\n\n\nchunk3\n"],
    ),
    (
        112,
        "    chunk1\n      \n      chunk2\n",
        &["chunk1\n  \n  chunk2\n"],
    ),
    (114, "    foo\nbar\n", &["foo\n"]),
    (
        115,
        "# Heading\n    foo\nHeading\n------\n    foo\n----\n",
        &["foo\n", "foo\n"],
    ),
    (116, "        foo\n    bar\n", &["    foo\nbar\n"]),
    (117, "\n    \n    foo\n    \n\n", &["foo\n"]),
    (118, "    foo  \n", &["foo  \n"]),
    (119, "```\n<\n >\n```\n", &["<\n >\n"]),
    (120, "~~~\n<\n >\n~~~\n", &["<\n >\n"]),
    (122, "```\naaa\n~~~\n```\n", &["aaa\n~~~\n"]),
    (123, "~~~\naaa\n```\n~~~\n", &["aaa\n```\n"]),
    (124, "````\naaa\n```\n``````\n", &["aaa\n```\n"]),
    (125, "~~~~\naaa\n~~~\n~~~~\n", &["aaa\n~~~\n"]),
    (126, "```\n", &[""]),
    (127, "`````\n\n```\naaa\n", &["\n```\naaa\n"]),
    (128, "> ```\n> aaa\n\nbbb\n", &["aaa\n"]),
    (129, "```\n\n  \n```\n", &["\n  \n"]),
    (130, "```\n```\n", &[""]),
    (131, " ```\n aaa\naaa\n```\n", &["aaa\naaa\n"]),
    (132, "  ```\naaa\n  aaa\naaa\n  ```\n", &["aaa\naaa\naaa\n"]),
    (
        133,
        "   ```\n   aaa\n    aaa\n  aaa\n   ```\n",
        &["aaa\n aaa\naaa\n"],
    ),
    (134, "    ```\n    aaa\n    ```\n", &["```\naaa\n```\n"]),
    (135, "```\naaa\n  ```\n", &["aaa\n"]),
    (136, "   ```\naaa\n  ```\n", &["aaa\n"]),
    (137, "```\naaa\n    ```\n", &["aaa\n    ```\n"]),
    (139, "~~~~~~\naaa\n~~~ ~~\n", &["aaa\n~~~ ~~\n"]),
    (140, "foo\n```\nbar\n```\nbaz\n", &["bar\n"]),
    (141, "foo\n---\n~~~\nbar\n~~~\n# baz\n", &["bar\n"]),
    (
        142,
        "```ruby\ndef foo(x)\n  return 3\nend\n```\n",
        &["def foo(x)\n  return 3\nend\n"],
    ),
    (
        143,
        "~~~~    ruby startline=3 $%@#$\ndef foo(x)\n  return 3\nend\n~~~~~~~\n",
        &["def foo(x)\n  return 3\nend\n"],
    ),
    (144, "````;\n````\n", &[""]),
    (146, "~~~ aa ``` ~~~\nfoo\n~~~\n", &["foo\n"]),
    (147, "```\n``` aaa\n```\n", &["``` aaa\n"]),
    (
        183,
        "  <!-- foo -->\n\n    <!-- foo -->\n",
        &["<!-- foo -->\n"],
    ),
    (184, "  <div>\n\n    <div>\n", &["<div>\n"]),
    (
        191,
        "<table>\n\n  <tr>\n\n    <td>\n      Hi\n    </td>\n\n  </tr>\n\n</table>\n",
        &["<td>\n  Hi\n</td>\n"],
    ),
    (
        211,
        "    [foo]: /url \"title\"\n\n[foo]\n",
        &["[foo]: /url \"title\"\n"],
    ),
    (212, "```\n[foo]: /url\n```\n\n[foo]\n", &["[foo]: /url\n"]),
    (225, "    aaa\nbbb\n", &["aaa\n"]),
    (
        231,
        "    > # Foo\n    > bar\n    > baz\n",
        &["> # Foo\n> bar\n> baz\n"],
    ),
    (236, ">     foo\n    bar\n", &["foo\n", "bar\n"]),
    (237, "> ```\nfoo\n```\n", &["", ""]),
    (252, ">     code\n\n>    not code\n", &["code\n"]),
    (
        253,
        "A paragraph\nwith two lines.\n\n    indented code\n\n> A block quote.\n",
        &["indented code\n"],
    ),
    (
        254,
        "1.  A paragraph\n    with two lines.\n\n        indented code\n\n    > A block quote.\n",
        &["indented code\n"],
    ),
    (257, " -    one\n\n     two\n", &[" two\n"]),
    (
        263,
        "1.  foo\n\n    ```\n    bar\n    ```\n\n    baz\n\n    > bam\n",
        &["bar\n"],
    ),
    (
        264,
        "- Foo\n\n      bar\n\n\n      baz\n",
        &["bar\n\n\nbaz\n"],
    ),
    (270, "- foo\n\n      bar\n", &["bar\n"]),
    (271, "  10.  foo\n\n           bar\n", &["bar\n"]),
    (
        272,
        "    indented code\n\nparagraph\n\n    more code\n",
        &["indented code\n", "more code\n"],
    ),
    (
        273,
        "1.     indented code\n\n   paragraph\n\n       more code\n",
        &["indented code\n", "more code\n"],
    ),
    (
        274,
        "1.      indented code\n\n   paragraph\n\n       more code\n",
        &[" indented code\n", "more code\n"],
    ),
    (
        278,
        "-\n  foo\n-\n  ```\n  bar\n  ```\n-\n      baz\n",
        &["bar\n", "baz\n"],
    ),
    (
        286,
        " 1.  A paragraph\n     with two lines.\n\n         indented code\n\n     > A block quote.\n",
        &["indented code\n"],
    ),
    (
        287,
        "  1.  A paragraph\n      with two lines.\n\n          indented code\n\n      > A block quote.\n",
        &["indented code\n"],
    ),
    (
        288,
        "   1.  A paragraph\n       with two lines.\n\n           indented code\n\n       > A block quote.\n",
        &["indented code\n"],
    ),
    (
        289,
        "    1.  A paragraph\n        with two lines.\n\n            indented code\n\n        > A block quote.\n",
        &[
            "1.  A paragraph\n    with two lines.\n\n        indented code\n\n    > A block quote.\n",
        ],
    ),
    (
        290,
        "  1.  A paragraph\nwith two lines.\n\n          indented code\n\n      > A block quote.\n",
        &["indented code\n"],
    ),
    (
        309,
        "-   foo\n\n    notcode\n\n-   foo\n\n<!-- -->\n\n    code\n",
        &["code\n"],
    ),
    (313, "1. a\n\n  2. b\n\n    3. c\n", &["3. c\n"]),
    (318, "- a\n- ```\n  b\n\n\n  ```\n- c\n", &["b\n\n\n"]),
    (321, "- a\n  > b\n  ```\n  c\n  ```\n- d\n", &["c\n"]),
    (324, "1. ```\n   foo\n   ```\n\n   bar\n", &["foo\n"]),
];
