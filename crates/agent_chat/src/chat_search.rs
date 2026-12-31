use crate::{
    AgentChatSettings,
    agent_panel::{chat_roots, chat_view_for, open_chat, show_missing_message, store_for},
    chat_view::search::ChatMatch as ViewMatch,
    model_picker::agent_icon_name,
    session::{AgentStore, SearchableChat},
};
use anyhow::Result;
use gpui::{App, AppContext as _, Context, Entity, Task, Window};
use project::{Project, search::SearchQuery};
use search::{
    chat_search::{
        ChatLocation, ChatMatch, ChatResult, ChatSearchProvider, ChatSearchResults, ClearHighlights,
    },
    search_panel::MatchLine,
};
use settings::Settings as _;
use std::{path::PathBuf, sync::Arc};
use util::ResultExt as _;
use workspace::Workspace;

const MAX_MATCHES: usize = 2_000;

pub(crate) fn init(cx: &mut App) {
    cx.set_global(ChatSearchProvider {
        is_available: |project, cx| {
            AgentChatSettings::get_global(cx).enabled && !project.read(cx).is_via_remote_server()
        },
        search: search_project_chats,
        open: open_match,
    });
}

fn search_project_chats(
    project: &Entity<Project>,
    query: Arc<SearchQuery>,
    cx: &mut App,
) -> Task<ChatSearchResults> {
    let store = AgentStore::global(project.read(cx).languages().clone(), cx);
    search_chats(&store, chat_roots(project, cx), query, cx)
}

fn search_chats(
    store: &Entity<AgentStore>,
    roots: Vec<PathBuf>,
    query: Arc<SearchQuery>,
    cx: &mut App,
) -> Task<ChatSearchResults> {
    let chats = store.update(cx, |store, cx| store.searchable_chats(roots, cx));
    cx.background_spawn(async move { collect_matches(chats.await, &query).await })
}

async fn collect_matches(chats: Vec<SearchableChat>, query: &SearchQuery) -> ChatSearchResults {
    let mut results = ChatSearchResults::default();
    let mut remaining = MAX_MATCHES;
    for chat in chats {
        // Lets a newer search cancel this one between files.
        smol::future::yield_now().await;
        let Some(mut result) = search_chat(chat, query).log_err() else {
            continue;
        };
        if result.matches.is_empty() {
            continue;
        }
        results.limit_reached = result.matches.len() > remaining;
        result.matches.truncate(remaining);
        remaining -= result.matches.len();
        if !result.matches.is_empty() {
            results.chats.push(result);
        }
        if results.limit_reached {
            break;
        }
    }
    results
}

fn search_chat(chat: SearchableChat, query: &SearchQuery) -> Result<ChatResult> {
    let mut matches = Vec::new();
    for (entry, text) in chat.messages.load()? {
        let found = query.search_str(&text);
        matches.extend(
            found
                .into_iter()
                .filter(|range| !range.is_empty())
                .map(|range| ChatMatch {
                    entry,
                    line: MatchLine::in_text(&text, range.clone()),
                    range,
                }),
        );
    }
    Ok(ChatResult {
        id: chat.id,
        title: chat.title,
        icon: agent_icon_name(chat.kind),
        matches,
    })
}

fn open_match(
    workspace: &mut Workspace,
    location: ChatLocation,
    query: Arc<SearchQuery>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Task<Result<ClearHighlights>> {
    let session =
        store_for(workspace, cx).update(cx, |store, cx| store.open_session(&location.chat_id, cx));
    cx.spawn_in(window, async move |workspace, cx| {
        let session = session.await?;
        let view = workspace.update_in(cx, |workspace, window, cx| {
            open_chat(workspace, session.clone(), window, cx);
            chat_view_for(workspace, &session, cx)
        })?;
        let nothing_to_clear = Box::new(|_: &mut App| {});
        let Some(view) = view else {
            return Ok(nothing_to_clear as ClearHighlights);
        };
        let target = ViewMatch {
            entry: location.entry,
            range: location.range,
        };
        let found = view
            .update_in(cx, |view, window, cx| {
                view.reveal_search_match(target, query, window, cx)
            })?
            .await;
        if !found {
            workspace.update(cx, show_missing_message)?;
            return Ok(nothing_to_clear);
        }
        let view = view.downgrade();
        Ok(Box::new(move |cx: &mut App| {
            view.update(cx, |view, cx| view.clear_revealed_matches(cx))
                .ok();
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentKind,
        session::tests::{feed_events, feed_stopped_turn, new_store},
    };
    use agent_harness::{AgentEvent, ToolCall};
    use gpui::TestAppContext;
    use util::paths::PathMatcher;

    fn query(text: &str) -> Arc<SearchQuery> {
        let files = PathMatcher::default();
        let query = SearchQuery::text(text, false, false, false, files.clone(), files, false, None);
        Arc::new(query.expect("valid query"))
    }

    #[gpui::test]
    async fn search_covers_the_messages_of_this_projects_chats(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let store = new_store(directory.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        let project = PathBuf::from("/project");
        for root in [project.clone(), PathBuf::from("/other")] {
            let session = store.update(cx, |store, cx| {
                store.create_session(AgentKind::Claude, root, cx)
            });
            let call = ToolCall::Exec {
                command: "grep needle".into(),
            };
            feed_stopped_turn(&session, "find the needle", 1, call, cx);
            let text = "Looking.\n\n  A needle in **needle** stack\nlast".into();
            feed_events(&session, vec![AgentEvent::TextDelta { text }], cx);
        }

        let results = cx
            .update(|cx| search_chats(&store, vec![project], query("needle"), cx))
            .await;
        assert!(!results.limit_reached);
        let [chat] = results.chats.as_slice() else {
            panic!("only the chat of this project matches");
        };
        let entries: Vec<usize> = chat.matches.iter().map(|found| found.entry).collect();
        assert_eq!(entries.len(), 3, "tool calls are not searched: {entries:?}");
        assert_eq!(entries[0], 0);
        assert_eq!(entries[1], entries[2]);
        assert_eq!(chat.matches[1].range, 14..20);
    }

    #[test]
    fn matches_stop_at_the_limit() {
        let chat = |id: &str| SearchableChat {
            id: id.to_string().into(),
            title: id.to_string().into(),
            kind: AgentKind::Codex,
            messages: crate::session::ChatMessages::Loaded(vec![(
                0,
                "x ".repeat(MAX_MATCHES).into(),
            )]),
        };
        let query = query("x");
        let results = smol::block_on(collect_matches(vec![chat("a"), chat("b")], &query));
        assert!(results.limit_reached);
        assert_eq!(results.chats.len(), 1);
        assert_eq!(results.chats[0].matches.len(), MAX_MATCHES);
    }
}
