use super::ChatView;
use crate::session::Entry;
use gpui::{App, AppContext as _, Context, Entity, Focusable as _, ListOffset, Task, Window};
use markdown::Markdown;
use project::search::SearchQuery;
use std::{ops::Range, sync::Arc};
use workspace::searchable::{Direction, SearchOptions, SearchToken, SearchableItem};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMatch {
    pub(crate) entry: usize,
    pub(crate) range: Range<usize>,
}

impl ChatMatch {
    fn key(&self) -> (usize, usize) {
        (self.entry, self.range.start)
    }
}

#[derive(Default)]
pub(super) struct SearchState {
    matches: Vec<ChatMatch>,
    active: Option<usize>,
    highlighted: Vec<Entity<Markdown>>,
    bar_visible: bool,
}

impl SearchState {
    pub(super) fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }
}

impl ChatView {
    fn message_markdown(&self, entry: usize, cx: &App) -> Option<Entity<Markdown>> {
        match self.entries(cx).get(entry) {
            Some(Entry::Assistant { markdown, .. }) => Some(markdown.clone()),
            Some(Entry::User { .. }) => self.user_markdown.get(&entry).cloned(),
            _ => None,
        }
    }

    fn message_markdowns(&self, entry: usize, cx: &App) -> Vec<Entity<Markdown>> {
        match self.entries(cx).get(entry) {
            Some(Entry::Assistant { markdown, .. }) => vec![markdown.clone()],
            Some(Entry::User { .. }) => self
                .user_markdown
                .get(&entry)
                .into_iter()
                .chain(self.user_previews.get(&entry))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// User messages get their text element on first render, after the search may have run.
    pub(super) fn highlight_new_message(
        &mut self,
        entry: usize,
        markdown: &Entity<Markdown>,
        cx: &mut App,
    ) {
        let Some(start) = self.search.matches.iter().position(|found| found.entry == entry) else {
            return;
        };
        let source_len = markdown.read(cx).source().len();
        let ranges: Vec<_> = self.search.matches[start..]
            .iter()
            .take_while(|found| found.entry == entry)
            .map(|found| found.range.clone())
            .filter(|range| range.end <= source_len)
            .collect();
        let active = self
            .search
            .active
            .and_then(|active| active.checked_sub(start))
            .filter(|active| *active < ranges.len());
        markdown.update(cx, |markdown, cx| markdown.set_search_highlights(ranges, active, cx));
        self.search.highlighted.push(markdown.clone());
    }

    pub(super) fn clear_search_highlights(&mut self, cx: &mut App) {
        for markdown in std::mem::take(&mut self.search.highlighted) {
            markdown.update(cx, |markdown, cx| markdown.clear_search_highlights(cx));
        }
    }

    pub(crate) fn reveal_search_match(
        &mut self,
        target: ChatMatch,
        query: Arc<SearchQuery>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        self.sync_transcript(cx);
        let text = match self.entries(cx).get(target.entry) {
            Some(Entry::User { text, .. }) => text.clone(),
            Some(Entry::Assistant { markdown, .. }) => markdown.read(cx).source().clone(),
            _ => return Task::ready(false),
        };
        if !query.search_str(&text).contains(&target.range) {
            return Task::ready(false);
        }
        let matches = self.find_matches(query, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let matches = matches.await;
            this.update_in(cx, |this, window, cx| {
                let Some(turn) = this.transcript.turn_for_entry(target.entry) else {
                    return false;
                };
                let index = matches
                    .iter()
                    .position(|found| *found == target)
                    .filter(|_| !this.search.bar_visible);
                if let Some(index) = index {
                    let token = SearchToken::default();
                    this.update_matches(&matches, Some(index), token, window, cx);
                    this.activate_match(index, &matches, token, window, cx);
                } else if let Some(row) = this.transcript.row_for_entry(target.entry) {
                    this.list.pause_following_tail();
                    this.list.scroll_to(ListOffset {
                        item_ix: row,
                        offset_in_item: gpui::px(0.),
                    });
                }
                this.flash_turn(turn, cx);
                true
            })
            .unwrap_or(false)
        })
    }

    pub(crate) fn clear_revealed_matches(&mut self, cx: &mut Context<Self>) {
        if self.search.bar_visible {
            return;
        }
        self.search.matches.clear();
        self.search.active = None;
        self.clear_search_highlights(cx);
        cx.notify();
    }

    fn top_visible_entry(&self) -> usize {
        let top = self
            .list
            .logical_scroll_top()
            .item_ix
            .min(self.transcript.rows.len().saturating_sub(1));
        self.transcript.entry_for_row(top).unwrap_or(0)
    }
}

impl SearchableItem for ChatView {
    type Match = ChatMatch;

    fn supported_options(&self) -> SearchOptions {
        SearchOptions {
            case: true,
            word: true,
            regex: true,
            replacement: false,
            selection: false,
            select_all: false,
            find_in_results: false,
        }
    }

    fn get_matches(&self, _: &mut Window, _: &mut App) -> (Vec<Self::Match>, SearchToken) {
        (self.search.matches.clone(), SearchToken::default())
    }

    fn clear_matches(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.search.matches.clear();
        self.search.active = None;
        self.clear_search_highlights(cx);
        cx.notify();
    }

    fn search_bar_visibility_changed(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search.bar_visible = visible;
        if !visible {
            self.clear_matches(window, cx);
        }
    }

    fn update_matches(
        &mut self,
        matches: &[Self::Match],
        active_match_index: Option<usize>,
        _: SearchToken,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search.matches = matches.to_vec();
        self.search.active = active_match_index;
        self.clear_search_highlights(cx);
        let mut entries: Vec<usize> = matches.iter().map(|found| found.entry).collect();
        entries.dedup();
        for entry in entries {
            for markdown in self.message_markdowns(entry, cx) {
                self.highlight_new_message(entry, &markdown, cx);
            }
        }
        cx.notify();
    }

    fn query_suggestion(
        &mut self,
        _: Option<settings::SeedQuerySetting>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        self.entries(cx)
            .iter()
            .filter_map(|entry| match entry {
                Entry::Assistant { markdown, .. } => Some(markdown),
                _ => None,
            })
            .chain(self.user_markdown.values())
            .chain(self.user_previews.values())
            .find(|markdown| markdown.focus_handle(cx).is_focused(window))
            .and_then(|markdown| markdown.read(cx).selected_source().map(str::to_owned))
            .filter(|selected| !selected.contains('\n'))
            .unwrap_or_default()
    }

    fn activate_match(
        &mut self,
        index: usize,
        matches: &[Self::Match],
        _: SearchToken,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = matches.get(index) else {
            return;
        };
        self.search.active = Some(index);
        self.list.pause_following_tail();
        let Some(row_index) = self.transcript.row_for_entry(found.entry) else {
            return;
        };
        let visible = self.container_bounds.get().is_some_and(|viewport| {
            self.transcript.rows.get(row_index).is_some_and(|row| {
                self.painted_rows
                    .borrow()
                    .get(&row.identity())
                    .is_some_and(|bounds| bounds.intersects(&viewport))
            })
        });
        if !visible {
            self.list.scroll_to(ListOffset {
                item_ix: row_index,
                offset_in_item: gpui::px(0.),
            });
        }
        if matches!(self.entries(cx).get(found.entry), Some(Entry::User { .. })) {
            self.expanded_users.insert(found.entry);
        }
        if let Some(markdown) = self.message_markdown(found.entry, cx) {
            let local = matches[..index]
                .iter()
                .rev()
                .take_while(|earlier| earlier.entry == found.entry)
                .count();
            let start = found.range.start;
            markdown.update(cx, |markdown, cx| {
                markdown.set_active_search_highlight(Some(local), cx);
                markdown.request_autoscroll_to_source_index(start, cx);
            });
        }
        cx.notify();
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
        query: Arc<SearchQuery>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<Vec<Self::Match>> {
        let sources: Vec<(usize, String, Vec<Range<usize>>)> = self
            .entries(cx)
            .iter()
            .enumerate()
            .filter_map(|(entry, item)| match item {
                Entry::User { text, .. } => Some((entry, text.to_string(), Vec::new())),
                Entry::Assistant { markdown, .. } => {
                    let markdown = markdown.read(cx);
                    let source = markdown.source();
                    let mut hidden = markdown.non_rendered_source_ranges();
                    hidden.extend(self.drawn_diagram_ranges(source, cx));
                    Some((entry, source.to_string(), merge_ranges(hidden)))
                }
                _ => None,
            })
            .collect();
        cx.background_spawn(async move {
            let mut found = Vec::new();
            for (entry, text, hidden) in sources {
                let mut ranges = query.search_str(&text);
                ranges.sort_by_key(|range| range.start);
                found.extend(
                    ranges
                        .into_iter()
                        .filter(|range| {
                            let candidate =
                                hidden.partition_point(|hidden| hidden.end <= range.start);
                            !hidden
                                .get(candidate)
                                .is_some_and(|hidden| hidden.start < range.end)
                        })
                        .map(|range| ChatMatch { entry, range }),
                );
            }
            found
        })
    }

    fn active_match_index(
        &mut self,
        direction: Direction,
        matches: &[Self::Match],
        _: SearchToken,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if matches.is_empty() {
            return None;
        }
        let anchor = self
            .search
            .active
            .and_then(|active| self.search.matches.get(active))
            .map(ChatMatch::key)
            .unwrap_or((self.top_visible_entry(), 0));
        match direction {
            Direction::Next => matches
                .iter()
                .position(|found| found.key() >= anchor)
                .or(Some(0)),
            Direction::Prev => matches
                .iter()
                .rposition(|found| found.key() <= anchor)
                .or(Some(matches.len() - 1)),
        }
    }
}

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentKind,
        session::tests::{feed_events, feed_user, new_store},
    };
    use agent_harness::AgentEvent;
    use gpui::{TestAppContext, VisualTestContext, WeakEntity};
    use project::FakeFs;
    use util::paths::PathMatcher;

    #[gpui::test]
    async fn search_finds_messages_and_replies_and_jumps_to_matches(cx: &mut TestAppContext) {
        cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary directory");
        let store = new_store(directory.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
        let session = store.update(cx, |store, cx| {
            store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
        });
        for turn in 0..60 {
            let question = if turn == 50 {
                "where is the needle".to_string()
            } else {
                format!("question {turn}")
            };
            feed_user(&session, &question, cx);
            let reply = if turn == 2 {
                "The **needle** is here.\n\nSecond paragraph.".to_string()
            } else {
                format!("Answer {turn}.\n\nSecond paragraph.\n\nThird paragraph.")
            };
            feed_events(&session, vec![AgentEvent::TextDelta { text: reply }], cx);
        }
        let (chat, cx) = cx.add_window_view(|window, cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project,
                WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let draw = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| {
                let _ = window.draw(cx);
            });
        };
        draw(cx);

        let query = SearchQuery::text(
            "needle",
            false,
            false,
            false,
            PathMatcher::default(),
            PathMatcher::default(),
            false,
            None,
        )
        .expect("valid query");
        let found = chat
            .update_in(cx, |chat, window, cx| {
                chat.find_matches(Arc::new(query.clone()), window, cx)
            })
            .await;
        assert_eq!(
            found.len(),
            2,
            "one reply match and one message match: {found:?}"
        );
        let reply_entry = found[0].entry;
        let message_entry = found[1].entry;
        let reply_markdown = chat
            .read_with(cx, |chat, cx| chat.message_markdown(reply_entry, cx))
            .expect("first match is in a reply");
        assert_eq!(
            reply_markdown.read_with(cx, |markdown, _| markdown.source()[found[0].range.clone()]
                .to_string()),
            "needle"
        );
        assert!(chat.read_with(cx, |chat, cx| matches!(
            chat.entries(cx).get(message_entry),
            Some(Entry::User { .. })
        )));

        chat.update_in(cx, |chat, window, cx| {
            chat.update_matches(&found, Some(0), SearchToken::default(), window, cx);
            chat.activate_match(1, &found, SearchToken::default(), window, cx);
        });
        draw(cx);
        draw(cx);
        let is_painted = |entry: usize, cx: &mut VisualTestContext| {
            chat.read_with(cx, |chat, _| {
                let row = chat
                    .transcript
                    .row_for_entry(entry)
                    .and_then(|row| chat.transcript.rows.get(row).copied());
                row.is_some_and(|row| chat.painted_rows.borrow().contains_key(&row.identity()))
            })
        };
        assert!(
            is_painted(message_entry, cx),
            "the list scrolled to the message match"
        );
        assert_eq!(
            reply_markdown.read_with(cx, |markdown, _| markdown.search_highlights().len()),
            1
        );
        let message_markdown = chat
            .read_with(cx, |chat, cx| chat.message_markdown(message_entry, cx))
            .expect("a drawn message has selectable text");
        assert_eq!(
            message_markdown.read_with(cx, |markdown, _| (
                markdown.search_highlights().len(),
                markdown.active_search_highlight()
            )),
            (1, Some(0)),
            "a message drawn after the search still shows its match"
        );

        chat.update_in(cx, |chat, window, cx| {
            chat.activate_match(0, &found, SearchToken::default(), window, cx)
        });
        draw(cx);
        draw(cx);
        assert!(is_painted(reply_entry, cx));
        assert_eq!(
            reply_markdown.read_with(cx, |markdown, _| markdown.active_search_highlight()),
            Some(0)
        );

        assert!(
            !chat.read_with(cx, |chat, _| chat.list.is_following_tail()),
            "jumping to a match stops following new output"
        );

        let query = Arc::new(query);
        let reveal = |target: ChatMatch, cx: &mut VisualTestContext| {
            chat.update_in(cx, |chat, window, cx| {
                chat.reveal_search_match(target, query.clone(), window, cx)
            })
        };
        chat.update_in(cx, |chat, window, cx| chat.clear_matches(window, cx));
        assert!(reveal(found[1].clone(), cx).await);
        draw(cx);
        draw(cx);
        assert!(is_painted(message_entry, cx));
        assert_eq!(chat.read_with(cx, |chat, _| chat.search.active), Some(1));
        let changed = ChatMatch {
            entry: message_entry,
            range: 0..6,
        };
        assert!(!reveal(changed, cx).await, "the match is gone");

        chat.update_in(cx, |chat, window, cx| {
            chat.search_bar_visibility_changed(true, window, cx);
            chat.update_matches(&found[..1], Some(0), SearchToken::default(), window, cx);
        });
        assert!(reveal(found[1].clone(), cx).await);
        chat.update(cx, |chat, cx| chat.clear_revealed_matches(cx));
        assert_eq!(
            chat.read_with(cx, |chat, _| chat.search.matches.clone()),
            found[..1],
            "an open find bar keeps its matches"
        );

        chat.update_in(cx, |chat, window, cx| {
            chat.search_bar_visibility_changed(false, window, cx)
        });
        assert!(
            reply_markdown.read_with(cx, |markdown, _| markdown.search_highlights().is_empty())
        );
        assert!(chat.read_with(cx, |chat, _| chat.search.is_empty()));

        chat.update_in(cx, |chat, window, cx| {
            chat.update_matches(&found, Some(0), SearchToken::default(), window, cx)
        });
        assert_eq!(
            reply_markdown.read_with(cx, |markdown, _| markdown.search_highlights().len()),
            1
        );
        drop(chat);
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        assert!(
            reply_markdown.read_with(cx, |markdown, _| markdown.search_highlights().is_empty()),
            "closing the chat clears its highlights"
        );
    }

    #[gpui::test]
    async fn streaming_refreshes_matches_once_per_delay(cx: &mut TestAppContext) {
        cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary directory");
        let store = new_store(directory.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        let project = project::Project::test(FakeFs::new(cx.executor()), [], cx).await;
        let session = store.update(cx, |store, cx| {
            store.create_session(AgentKind::Claude, directory.path().to_path_buf(), cx)
        });
        let reply = |text: &str| vec![AgentEvent::TextDelta { text: text.into() }];
        feed_user(&session, "find it", cx);
        feed_events(&session, reply("needle"), cx);
        let (chat, cx) = cx.add_window_view(|window, cx| {
            ChatView::new(
                session.clone(),
                store.clone(),
                project,
                WeakEntity::new_invalid(),
                window,
                cx,
            )
        });
        let refreshes = std::rc::Rc::new(std::cell::Cell::new(0));
        cx.update(|_, cx| {
            cx.subscribe(&chat, {
                let refreshes = refreshes.clone();
                move |_, event: &workspace::searchable::SearchEvent, _| {
                    if matches!(
                        event,
                        workspace::searchable::SearchEvent::MatchesInvalidated
                    ) {
                        refreshes.set(refreshes.get() + 1);
                    }
                }
            })
            .detach()
        });
        chat.update_in(cx, |chat, window, cx| {
            let found = [ChatMatch {
                entry: 1,
                range: 0..6,
            }];
            chat.update_matches(&found, Some(0), SearchToken::default(), window, cx)
        });
        for _ in 0..5 {
            feed_events(&session, reply(" hay"), cx);
            session.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
        }
        assert_eq!(refreshes.get(), 0, "tokens alone do not rerun the search");

        cx.executor()
            .advance_clock(super::super::SEARCH_REFRESH_DELAY);
        cx.run_until_parked();
        assert_eq!(refreshes.get(), 1);
    }

    #[test]
    fn hidden_ranges_merge_into_sorted_disjoint_spans() {
        assert_eq!(merge_ranges(vec![8..12, 0..3, 2..5, 12..14]), vec![0..5, 8..14]);
        assert_eq!(merge_ranges(Vec::new()), Vec::<Range<usize>>::new());
    }
}
