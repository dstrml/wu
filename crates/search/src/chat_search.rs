use crate::search_panel::MatchLine;
use gpui::{App, Context, Entity, Global, SharedString, Task, Window};
use project::{Project, search::SearchQuery};
use std::{ops::Range, sync::Arc};
use ui::IconName;
use workspace::Workspace;

/// Lets the agent chat crate, which depends on this one, add its chats to the search panel.
pub struct ChatSearchProvider {
    pub is_available: fn(&Entity<Project>, &App) -> bool,
    pub search: fn(&Entity<Project>, Arc<SearchQuery>, &mut App) -> Task<ChatSearchResults>,
    pub open: fn(
        &mut Workspace,
        ChatLocation,
        Arc<SearchQuery>,
        &mut Window,
        &mut Context<Workspace>,
    ) -> Task<anyhow::Result<ClearHighlights>>,
}

impl Global for ChatSearchProvider {}

pub type ClearHighlights = Box<dyn FnOnce(&mut App)>;

#[derive(Default)]
pub struct ChatSearchResults {
    pub chats: Vec<ChatResult>,
    pub limit_reached: bool,
}

pub struct ChatResult {
    pub id: SharedString,
    pub title: SharedString,
    pub icon: IconName,
    pub matches: Vec<ChatMatch>,
}

pub struct ChatMatch {
    pub entry: usize,
    pub range: Range<usize>,
    pub line: MatchLine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatLocation {
    pub chat_id: SharedString,
    pub entry: usize,
    pub range: Range<usize>,
}
