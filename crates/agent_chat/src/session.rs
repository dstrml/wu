use agent_harness::{
    AcpHarness, AgentEvent, CancellationToken, ClaudeHarness, CodexHarness, DoneStatus,
    ExternalSession, Harness, HarnessId, Model, OpencodeHarness, PermissionMode, ReasoningLevel,
    RunControls, RunRequest, SkillRef, SlashCommand, Steer, SteerMessage, ToolCall, TurnSettings,
    UserInputAnswer, UserInputQuestion, usage::PlanUsage,
};
use anyhow::{Context as _, Result};
use collections::{HashMap, HashSet};
use futures::{FutureExt as _, StreamExt as _, future::Shared};
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global, SharedString, Task,
    WeakEntity,
};
use i18n::{n, t};
use language::LanguageRegistry;
use markdown::Markdown;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use settings::Settings as _;
use std::{
    ops::{ControlFlow, RangeInclusive},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use util::ResultExt as _;

use crate::{AgentChatSettings, AgentKind};

const FIRST_MESSAGE_TITLE_CHARS: usize = 20;
const AGENT_TITLE_CHARS: usize = 60;
const TOOL_OUTPUT_MAX_CHARS: usize = 200_000;
const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);
const STOP_IN_PLACE_TIMEOUT: Duration = Duration::from_secs(10);
const SAVE_INTERVAL_WHILE_WORKING: Duration = Duration::from_secs(5);
const RUN_INPUT_BATCH: usize = 128;
const IDLE_SESSION_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const IDLE_RECHECK_INTERVAL: Duration = Duration::from_secs(5 * 60);
const USAGE_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
const USAGE_FORCED_MIN_INTERVAL: Duration = Duration::from_secs(30);
const CATALOG_REFRESH_INTERVAL: Duration = Duration::from_secs(5 * 60);
const NEW_CHAT_TITLE: &str = n!("New chat");
const FORKED_NOTICE: &str = n!("Forked from \"{title}\"");
const SIDE_CHAT_NOTICE: &str = n!("Side chat of \"{title}\"");
const CONTINUED_NOTICE: &str = n!("Continued from a saved {source} chat");
const KEEPS_LIMITS_NOTICE: &str =
    n!("{agent} keeps its current limits until this turn ends, then uses the new permission mode.");

pub(crate) fn display_title(title: &str) -> SharedString {
    if title.is_empty() {
        i18n::translate(NEW_CHAT_TITLE)
    } else if title == agent_harness::opencode::UNTITLED_CHAT {
        i18n::translate(agent_harness::opencode::UNTITLED_CHAT)
    } else {
        SharedString::from(title.to_owned())
    }
}

pub(crate) fn translated_notice(text: &SharedString) -> SharedString {
    if let Some(translation) = i18n::lookup(text) {
        return translation;
    }
    for template in [FORKED_NOTICE, SIDE_CHAT_NOTICE] {
        for default_title in [NEW_CHAT_TITLE, agent_harness::opencode::UNTITLED_CHAT] {
            let filled = i18n::format(
                SharedString::new_static(template),
                &[("title", &default_title)],
            );
            if filled == *text {
                return i18n::format(
                    i18n::translate(template),
                    &[("title", &i18n::translate(default_title))],
                );
            }
        }
    }
    i18n::translate_filled(
        text,
        &[
            FORKED_NOTICE,
            SIDE_CHAT_NOTICE,
            CONTINUED_NOTICE,
            KEEPS_LIMITS_NOTICE,
        ],
    )
    .unwrap_or_else(|| text.clone())
}

fn metadata_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{id}.meta.json"))
}

fn entries_path(directory: &Path, id: &str) -> PathBuf {
    directory.join(format!("{id}.entries.json"))
}

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_atomically(path: &Path, contents: &[u8]) -> Result<()> {
    let _guard = FILE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let directory = path
        .parent()
        .context("session file has no parent directory")?;
    std::fs::create_dir_all(directory)?;
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, contents)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

pub(crate) fn diff_for_call(call: &ToolCall) -> Option<agent_harness::ToolDiff> {
    match call {
        ToolCall::EditFile {
            path,
            old_string,
            new_string: Some(new_string),
        } => Some(agent_harness::ToolDiff {
            path: path.clone(),
            old_text: Some(old_string.clone().unwrap_or_default()),
            new_text: new_string.clone(),
        }),
        ToolCall::WriteFile {
            path,
            content: Some(content),
        } => Some(agent_harness::ToolDiff {
            path: path.clone(),
            old_text: None,
            new_text: content.clone(),
        }),
        _ => None,
    }
}

fn attachment_paths(attachments: &[PathBuf]) -> Vec<String> {
    attachments
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

fn turn_settings(settings: &RunSettings) -> TurnSettings {
    TurnSettings {
        model: settings.model.clone(),
        reasoning: settings.reasoning,
        model_options: settings.options.clone(),
    }
}

fn title_from(text: &str) -> String {
    shortened_title(text, FIRST_MESSAGE_TITLE_CHARS)
}

fn agent_title(text: &str) -> String {
    shortened_title(text, AGENT_TITLE_CHARS)
}

fn shortened_title(text: &str, max_chars: usize) -> String {
    let line = agent_harness::view::single_line(text);
    if line.chars().count() <= max_chars {
        return line;
    }
    let mut title: String = line.chars().take(max_chars - 1).collect();
    title.push('…');
    title
}

fn truncate_output(text: String) -> String {
    if text.chars().count() <= TOOL_OUTPUT_MAX_CHARS {
        return text;
    }
    let mut truncated: String = text.chars().take(TOOL_OUTPUT_MAX_CHARS).collect();
    truncated.push('…');
    truncated
}

impl AgentKind {
    pub(crate) fn harness_id(self) -> HarnessId {
        match self {
            AgentKind::Claude => HarnessId::ClaudeCode,
            AgentKind::Codex => HarnessId::Codex,
            AgentKind::Opencode => HarnessId::Opencode,
            AgentKind::Antigravity => HarnessId::Antigravity,
        }
    }

    fn new_harness(self) -> Arc<dyn Harness> {
        match self {
            AgentKind::Claude => Arc::new(ClaudeHarness::new()),
            AgentKind::Codex => Arc::new(CodexHarness::new()),
            AgentKind::Opencode => Arc::new(OpencodeHarness::new()),
            AgentKind::Antigravity => {
                Arc::new(AcpHarness::new(&agent_harness::antigravity::ANTIGRAVITY))
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunSettings {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<ReasoningLevel>,
    #[serde(default)]
    pub options: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub permission: PermissionMode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSnapshot {
    pub tokens: Option<u64>,
    pub window: Option<u64>,
}

impl ContextSnapshot {
    pub fn fraction(self) -> Option<f64> {
        Some(self.tokens? as f64 / self.window.filter(|window| *window > 0)? as f64)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionMetadata {
    pub id: String,
    pub kind: AgentKind,
    pub title: String,
    pub cwd: PathBuf,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub native_session_id: Option<String>,
    #[serde(default)]
    pub settings: RunSettings,
    #[serde(default)]
    pub context: Option<ContextSnapshot>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub side_chat: bool,
    #[serde(default)]
    pub fork_context: Option<String>,
    /// The parent's agent session, copied by the agent itself on the fork's first run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_source: Option<String>,
    #[serde(default)]
    pub outcome: Option<ChatOutcome>,
    #[serde(default)]
    pub unseen: bool,
    #[serde(default)]
    pub project_root: Option<PathBuf>,
    #[serde(default)]
    pub branch: Option<String>,
    /// The agent's id for a message taken back to edit, forgotten by the agent on the next run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_prompt: Option<String>,
}

impl SessionMetadata {
    fn new(kind: AgentKind, cwd: PathBuf, settings: RunSettings) -> Self {
        let created_at = now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            title: String::new(),
            cwd,
            created_at,
            updated_at: created_at,
            native_session_id: None,
            settings,
            context: None,
            pinned: false,
            parent_id: None,
            side_chat: false,
            fork_context: None,
            fork_source: None,
            outcome: None,
            unseen: false,
            project_root: None,
            branch: None,
            dropped_prompt: None,
        }
    }

    pub fn project_root(&self) -> &Path {
        self.project_root.as_deref().unwrap_or(&self.cwd)
    }

    fn is_in(&self, roots: &[PathBuf]) -> bool {
        roots.iter().any(|root| root == self.project_root())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatOutcome {
    Completed,
    Errored,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub text: String,
    pub attachments: Vec<PathBuf>,
    pub skills: Vec<SkillRef>,
}

impl Prompt {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.attachments.is_empty()
    }

    pub fn merge(&mut self, other: Prompt) {
        if !other.text.trim().is_empty() {
            if !self.text.trim().is_empty() {
                self.text.push_str("\n\n");
            }
            self.text.push_str(&other.text);
        }
        self.attachments.extend(other.attachments);
        self.skills.extend(other.skills);
    }
}

impl From<String> for Prompt {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

impl From<&str> for Prompt {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

pub struct QueuedMessage {
    pub id: u64,
    pub prompt: Prompt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Completed,
    Failed,
    Canceled,
}

pub struct ToolEntry {
    pub id: String,
    pub call: ToolCall,
    pub status: ToolStatus,
    pub output: Option<SharedString>,
    pub diff: Option<agent_harness::ToolDiff>,
}

pub enum Entry {
    User {
        text: SharedString,
        at: i64,
        attachments: Vec<PathBuf>,
        skills: Vec<SkillRef>,
        undelivered: bool,
    },
    Assistant { markdown: Entity<Markdown>, at: i64 },
    Thinking(Entity<Markdown>),
    Tool(ToolEntry),
    Notice { text: SharedString, is_error: bool },
    Image { path: PathBuf },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SerializedEntry {
    User {
        text: String,
        #[serde(default)]
        at: i64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<PathBuf>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skills: Vec<SkillRef>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        undelivered: bool,
    },
    Assistant {
        text: String,
        #[serde(default)]
        at: i64,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        call: ToolCall,
        status: ToolStatus,
        #[serde(default)]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<agent_harness::ToolDiff>,
    },
    Notice {
        text: String,
        is_error: bool,
    },
    Image {
        path: PathBuf,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SavedTranscript {
    EntriesOnly(Vec<SerializedEntry>),
    Current {
        entries: Vec<SerializedEntry>,
        #[serde(default)]
        subagents: Vec<SavedSubagent>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        queue: Vec<SavedPrompt>,
    },
}

#[derive(Serialize, Deserialize)]
struct SavedPrompt {
    text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skills: Vec<SkillRef>,
}

impl From<SavedPrompt> for Prompt {
    fn from(saved: SavedPrompt) -> Self {
        Self {
            text: saved.text,
            attachments: saved.attachments,
            skills: saved.skills,
        }
    }
}

impl From<&Prompt> for SavedPrompt {
    fn from(prompt: &Prompt) -> Self {
        Self {
            text: prompt.text.clone(),
            attachments: prompt.attachments.clone(),
            skills: prompt.skills.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SavedSubagent {
    id: String,
    entries: Vec<SerializedEntry>,
    #[serde(default)]
    status: Option<DoneStatus>,
}

type TextIdentity = (usize, usize);

fn text_identity(text: &str) -> TextIdentity {
    (text.as_ptr() as usize, text.len())
}

#[derive(Clone, Copy, PartialEq)]
enum EntryFingerprint {
    User {
        text: TextIdentity,
        at: i64,
        attachments: usize,
        skills: usize,
        undelivered: bool,
    },
    Assistant {
        markdown: EntityId,
        source: TextIdentity,
        at: i64,
    },
    Thinking {
        markdown: EntityId,
        source: TextIdentity,
    },
    Tool {
        status: ToolStatus,
        output: Option<TextIdentity>,
        diff: Option<(TextIdentity, Option<TextIdentity>, TextIdentity)>,
    },
    Notice {
        text: TextIdentity,
        is_error: bool,
    },
    Image {
        path: TextIdentity,
    },
}

impl EntryFingerprint {
    fn of(entry: &Entry, cx: &App) -> Self {
        match entry {
            Entry::User {
                text,
                at,
                attachments,
                skills,
                undelivered,
            } => Self::User {
                text: text_identity(text),
                at: *at,
                attachments: attachments.len(),
                skills: skills.len(),
                undelivered: *undelivered,
            },
            Entry::Assistant { markdown, at } => Self::Assistant {
                markdown: markdown.entity_id(),
                source: text_identity(markdown.read(cx).source()),
                at: *at,
            },
            Entry::Thinking(markdown) => Self::Thinking {
                markdown: markdown.entity_id(),
                source: text_identity(markdown.read(cx).source()),
            },
            Entry::Tool(tool) => Self::Tool {
                status: tool.status,
                output: tool.output.as_ref().map(|output| text_identity(output)),
                diff: tool.diff.as_ref().map(|diff| {
                    (
                        text_identity(&diff.path),
                        diff.old_text.as_deref().map(text_identity),
                        text_identity(&diff.new_text),
                    )
                }),
            },
            Entry::Notice { text, is_error } => Self::Notice {
                text: text_identity(text),
                is_error: *is_error,
            },
            Entry::Image { path } => {
                let bytes = path.as_os_str().as_encoded_bytes();
                Self::Image {
                    path: (bytes.as_ptr() as usize, bytes.len()),
                }
            }
        }
    }
}

#[derive(Clone)]
struct EncodedEntry {
    /// `None` after a change the fingerprint cannot see, so the entry is encoded again.
    fingerprint: Option<EntryFingerprint>,
    json: Arc<RawValue>,
}

struct EncodedEntries(Arc<Vec<EncodedEntry>>);

impl Serialize for EncodedEntries {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|entry| &*entry.json))
    }
}

/// Writes the same document as `SavedTranscript::Current`.
#[derive(Serialize)]
struct EncodedTranscript {
    entries: EncodedEntries,
    subagents: Vec<EncodedSubagent>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    queue: Vec<SavedPrompt>,
}

#[derive(Serialize)]
struct EncodedSubagent {
    id: String,
    entries: EncodedEntries,
    status: Option<DoneStatus>,
}

#[derive(Default)]
struct Transcript {
    entries: Vec<Entry>,
    text_block_open: bool,
    encoded: Arc<Vec<EncodedEntry>>,
    unchanged_prefix: usize,
}

impl Transcript {
    fn load(entries: Vec<SerializedEntry>, languages: &Arc<LanguageRegistry>, cx: &mut App) -> Self {
        Self {
            entries: entries
                .into_iter()
                .filter(|entry| {
                    !matches!(entry, SerializedEntry::Thinking { text } if text.trim().is_empty())
                })
                .map(|entry| deserialize_entry(entry, languages, cx))
                .collect(),
            ..Self::default()
        }
    }

    fn changed(&mut self, index: usize) {
        self.unchanged_prefix = self.unchanged_prefix.min(index);
    }

    fn encode_again(&mut self, index: usize) {
        self.changed(index);
        if index < self.encoded.len()
            && let Some(encoded) = Arc::make_mut(&mut self.encoded).get_mut(index)
        {
            encoded.fingerprint = None;
        }
    }

    fn forget_encoded_from(&mut self, index: usize) {
        self.changed(index);
        if index < self.encoded.len() {
            Arc::make_mut(&mut self.encoded).truncate(index);
        }
    }

    fn truncate(&mut self, index: usize) {
        self.entries.truncate(index);
        self.forget_encoded_from(index);
        self.text_block_open = false;
    }

    fn remove(&mut self, range: RangeInclusive<usize>) {
        self.forget_encoded_from(*range.start());
        self.entries.drain(range);
    }

    fn mark_last_message_undelivered(&mut self) {
        if let Some(Entry::User { undelivered, .. }) = self.entries.last_mut() {
            *undelivered = true;
            self.changed(self.entries.len().saturating_sub(1));
        }
    }

    fn encode(&mut self, cx: &App) -> Result<Arc<Vec<EncodedEntry>>> {
        let start = self.unchanged_prefix.min(self.encoded.len());
        if start < self.entries.len() || self.entries.len() < self.encoded.len() {
            let encoded = Arc::make_mut(&mut self.encoded);
            encoded.truncate(self.entries.len());
            for (index, entry) in self.entries.iter().enumerate().skip(start) {
                let fingerprint = Some(EntryFingerprint::of(entry, cx));
                if encoded
                    .get(index)
                    .is_some_and(|known| known.fingerprint == fingerprint)
                {
                    continue;
                }
                let fresh = EncodedEntry {
                    fingerprint,
                    json: serde_json::value::to_raw_value(&serialized_entry(entry, cx))?.into(),
                };
                match encoded.get_mut(index) {
                    Some(known) => *known = fresh,
                    None => encoded.push(fresh),
                }
            }
        }
        self.unchanged_prefix = self.entries.len();
        Ok(self.encoded.clone())
    }

    fn append_text(
        &mut self,
        text: &str,
        thinking: bool,
        languages: &Arc<LanguageRegistry>,
        cx: &mut App,
    ) {
        if text.is_empty() {
            return;
        }
        let extends_last = self.text_block_open
            && matches!(
                (self.entries.last(), thinking),
                (Some(Entry::Assistant { .. }), false) | (Some(Entry::Thinking(_)), true)
            );
        if extends_last {
            self.changed(self.entries.len().saturating_sub(1));
            match self.entries.last_mut() {
                Some(Entry::Assistant { markdown, at }) => {
                    *at = now();
                    markdown.update(cx, |markdown, cx| markdown.append(text, cx));
                }
                Some(Entry::Thinking(markdown)) => {
                    markdown.update(cx, |markdown, cx| markdown.append(text, cx));
                }
                _ => {}
            }
        } else {
            let markdown = new_markdown(text.to_string(), languages, cx);
            self.entries.push(if thinking {
                Entry::Thinking(markdown)
            } else {
                Entry::Assistant {
                    markdown,
                    at: now(),
                }
            });
            self.text_block_open = true;
        }
    }

    fn push_user(&mut self, text: String, attachments: Vec<PathBuf>, skills: Vec<SkillRef>) {
        self.text_block_open = false;
        self.entries.push(Entry::User {
            text: text.into(),
            at: now(),
            attachments,
            skills,
            undelivered: false,
        });
    }

    fn push_notice(&mut self, text: String, is_error: bool) {
        self.text_block_open = false;
        self.entries.push(Entry::Notice {
            text: text.into(),
            is_error,
        });
    }

    fn tool_mut(&mut self, id: &str) -> Option<&mut ToolEntry> {
        let index = self
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::Tool(tool) if tool.id == id))?;
        self.encode_again(index);
        match self.entries.get_mut(index) {
            Some(Entry::Tool(tool)) => Some(tool),
            _ => None,
        }
    }

    fn tool(&self, id: &str) -> Option<&ToolEntry> {
        self.entries.iter().rev().find_map(|entry| match entry {
            Entry::Tool(tool) if tool.id == id => Some(tool),
            _ => None,
        })
    }

    fn start_tool(&mut self, id: String, call: ToolCall) {
        self.text_block_open = false;
        let diff = diff_for_call(&call);
        if let Some(tool) = self.tool_mut(&id) {
            tool.call = call;
            if diff.is_some() {
                tool.diff = diff;
            }
        } else {
            self.entries.push(Entry::Tool(ToolEntry {
                id,
                call,
                status: ToolStatus::Running,
                output: None,
                diff,
            }));
        }
    }

    fn finish_tool(
        &mut self,
        id: &str,
        is_error: bool,
        output: Option<String>,
        diff: Option<agent_harness::ToolDiff>,
    ) {
        if let Some(tool) = self.tool_mut(id) {
            tool.status = if is_error {
                ToolStatus::Failed
            } else {
                ToolStatus::Completed
            };
            tool.output = output.map(|output| truncate_output(output).into());
            if diff.is_some() {
                tool.diff = diff;
            }
        }
    }

    fn cancel_running_tools(&mut self) {
        let mut first_canceled = None;
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if let Entry::Tool(tool) = entry
                && tool.status == ToolStatus::Running
            {
                tool.status = ToolStatus::Canceled;
                first_canceled.get_or_insert(index);
            }
        }
        if let Some(index) = first_canceled {
            self.changed(index);
        }
    }

    fn serialize(&self, cx: &App) -> Vec<SerializedEntry> {
        self.entries
            .iter()
            .map(|entry| serialized_entry(entry, cx))
            .collect()
    }
}

fn serialized_entry(entry: &Entry, cx: &App) -> SerializedEntry {
    match entry {
        Entry::User {
            text,
            at,
            attachments,
            skills,
            undelivered,
        } => SerializedEntry::User {
            text: text.to_string(),
            at: *at,
            attachments: attachments.clone(),
            skills: skills.clone(),
            undelivered: *undelivered,
        },
        Entry::Assistant { markdown, at } => SerializedEntry::Assistant {
            text: markdown.read(cx).source().to_string(),
            at: *at,
        },
        Entry::Thinking(markdown) => SerializedEntry::Thinking {
            text: markdown.read(cx).source().to_string(),
        },
        Entry::Tool(tool) => SerializedEntry::Tool {
            id: tool.id.clone(),
            call: tool.call.clone(),
            status: tool.status,
            output: tool.output.as_ref().map(|output| output.to_string()),
            diff: tool
                .diff
                .as_ref()
                .filter(|diff| diff_for_call(&tool.call).as_ref() != Some(*diff))
                .cloned(),
        },
        Entry::Notice { text, is_error } => SerializedEntry::Notice {
            text: text.to_string(),
            is_error: *is_error,
        },
        Entry::Image { path } => SerializedEntry::Image { path: path.clone() },
    }
}

fn changes_nothing(call: &ToolCall) -> bool {
    matches!(
        call,
        ToolCall::ReadFile { .. }
            | ToolCall::Search { .. }
            | ToolCall::Glob { .. }
            | ToolCall::WebFetch { .. }
            | ToolCall::WebSearch { .. }
            | ToolCall::Todo { .. }
    )
}

fn new_markdown(text: String, languages: &Arc<LanguageRegistry>, cx: &mut App) -> Entity<Markdown> {
    let languages = languages.clone();
    cx.new(|cx| Markdown::new(text.into(), Some(languages), None, cx))
}

fn saved_markdown(
    text: String,
    languages: &Arc<LanguageRegistry>,
    cx: &mut App,
) -> Entity<Markdown> {
    let languages = languages.clone();
    cx.new(|cx| Markdown::new_deferred(text.into(), Some(languages), None, cx))
}

fn deserialize_entry(
    entry: SerializedEntry,
    languages: &Arc<LanguageRegistry>,
    cx: &mut App,
) -> Entry {
    match entry {
        SerializedEntry::User {
            text,
            at,
            attachments,
            skills,
            undelivered,
        } => Entry::User {
            text: text.into(),
            at,
            attachments,
            skills,
            undelivered,
        },
        SerializedEntry::Assistant { text, at } => Entry::Assistant {
            markdown: saved_markdown(text, languages, cx),
            at,
        },
        SerializedEntry::Thinking { text } => Entry::Thinking(saved_markdown(text, languages, cx)),
        SerializedEntry::Tool {
            id,
            call,
            status,
            output,
            diff,
        } => Entry::Tool(ToolEntry {
            diff: diff.or_else(|| diff_for_call(&call)),
            id,
            call,
            status: if status == ToolStatus::Running {
                ToolStatus::Canceled
            } else {
                status
            },
            output: output.map(Into::into),
        }),
        SerializedEntry::Notice { text, is_error } => Entry::Notice {
            text: text.into(),
            is_error,
        },
        SerializedEntry::Image { path } => Entry::Image { path },
    }
}

pub struct Subagent {
    transcript: Transcript,
    status: Option<DoneStatus>,
    started_at: Instant,
}

impl Subagent {
    fn new() -> Self {
        Self {
            transcript: Transcript::default(),
            status: None,
            started_at: Instant::now(),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.transcript.entries
    }

    pub fn status(&self) -> Option<DoneStatus> {
        self.status
    }

    pub fn started_at(&self) -> Instant {
        self.started_at
    }
}

#[derive(Clone)]
pub struct BackgroundTask {
    pub task_id: String,
    pub tool_use_id: Option<String>,
    pub kind: agent_harness::BackgroundTaskKind,
    pub description: String,
    pub started_at: Instant,
}

pub struct PendingQuestion {
    pub questions: Vec<UserInputQuestion>,
    responder: Option<tokio::sync::oneshot::Sender<Vec<UserInputAnswer>>>,
}

impl PendingQuestion {
    pub fn id(&self) -> &str {
        self.questions
            .first()
            .map(|question| question.id.as_str())
            .unwrap_or_default()
    }

    /// A tool permission request from the harness, not an agent question that happens to look like one.
    fn is_tool_permission(&self) -> bool {
        self.is_permission()
            && self.questions.iter().all(|question| {
                question.options
                    == [
                        agent_harness::claude::PERMISSION_ALLOW,
                        agent_harness::claude::PERMISSION_DENY,
                    ]
            })
    }

    pub fn is_permission(&self) -> bool {
        !self.questions.is_empty()
            && self
                .questions
                .iter()
            .all(|question| question.header == agent_harness::claude::PERMISSION_HEADER)
    }
}

async fn agent_stopped_waiting(
    mut agent: tokio::sync::oneshot::Sender<Vec<UserInputAnswer>>,
    chat: tokio::sync::oneshot::Receiver<Vec<UserInputAnswer>>,
) -> bool {
    let answered = {
        let withdrawn = std::pin::pin!(agent.closed());
        match futures::future::select(chat, withdrawn).await {
            futures::future::Either::Left((answer, _)) => Some(answer),
            futures::future::Either::Right(_) => None,
        }
    };
    match answered {
        Some(Ok(answers)) => {
            if agent.send(answers).is_err() {
                log::debug!("agent stopped waiting for an answer");
            }
            false
        }
        Some(Err(_)) => false,
        None => true,
    }
}

enum RunInput {
    Event(Result<AgentEvent, agent_harness::HarnessError>),
    Question {
        questions: Vec<UserInputQuestion>,
        responder: tokio::sync::oneshot::Sender<Vec<UserInputAnswer>>,
    },
    Ended,
}

struct PendingSave {
    due: Instant,
    _timer: Task<()>,
}

enum IdleCheck {
    Busy,
    Wait(Duration),
    Unneeded,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ListedState {
    working: bool,
    needs_input: bool,
    deleted: bool,
}

struct ActiveRun {
    steering: tokio::sync::mpsc::Sender<Steer>,
    interrupt: CancellationToken,
    stopping_turn: bool,
    stop_acknowledged: Option<tokio::sync::oneshot::Receiver<()>>,
    stop_timeout: Option<Task<()>>,
    permission: tokio::sync::watch::Sender<PermissionMode>,
    _events: Task<()>,
}

impl ActiveRun {
    fn stopping(&self) -> bool {
        self.stopping_turn || self.interrupt.is_cancelled()
    }

    /// Whether a requested stop left the agent running. An agent that didn't say so is ending.
    fn settle_stop(&mut self) -> bool {
        if !std::mem::take(&mut self.stopping_turn) {
            return false;
        }
        self.stop_timeout = None;
        let acknowledged = self
            .stop_acknowledged
            .take()
            .is_some_and(|mut acknowledged| acknowledged.try_recv().is_ok());
        let in_place = acknowledged && !self.interrupt.is_cancelled();
        if !in_place {
            self.interrupt.cancel();
        }
        in_place
    }
}

pub enum SessionEvent {
    MetadataChanged,
    SettingsChanged,
    Finished { errored: bool },
    NeedsInput,
    CommandsReported(Vec<SlashCommand>),
}

pub struct AgentSession {
    directory: Arc<Path>,
    working_since: Option<Instant>,
    run_failed: bool,
    harness: Arc<dyn Harness>,
    restart_on_next_send: bool,
    unsent_settings: bool,
    runs_started: u64,
    native_fork_prompt: Option<Prompt>,
    native_fork_failed: bool,
    native_fork_errors: Vec<String>,
    metadata: SessionMetadata,
    transcript: Transcript,
    subagents: HashMap<String, Subagent>,
    working: bool,
    compacting: bool,
    background_tasks: Vec<BackgroundTask>,
    known_tasks: HashMap<String, BackgroundTask>,
    run: Option<ActiveRun>,
    prompt_after_stop: Option<Prompt>,
    user_stopped: bool,
    turn_prompts: usize,
    turn_prompt_id: Option<String>,
    editable_prompt: Option<String>,
    queue: Vec<QueuedMessage>,
    next_queue_id: u64,
    editing_queued: Option<u64>,
    deleted: bool,
    pending_questions: Vec<PendingQuestion>,
    noticed_auto_unavailable: bool,
    languages: Arc<LanguageRegistry>,
    save_metadata_task: Task<()>,
    save_entries_task: Task<()>,
    pending_entries_save: Option<PendingSave>,
    unfinished_writes: Arc<()>,
    active_at: Instant,
}

impl EventEmitter<SessionEvent> for AgentSession {}

impl AgentSession {
    fn new(
        directory: Arc<Path>,
        harness: Arc<dyn Harness>,
        metadata: SessionMetadata,
        saved: SavedTranscript,
        languages: Arc<LanguageRegistry>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (entries, saved_subagents, saved_queue) = match saved {
            SavedTranscript::Current {
                entries,
                subagents,
                queue,
            } => (entries, subagents, queue),
            SavedTranscript::EntriesOnly(entries) => (entries, Vec::new(), Vec::new()),
        };
        let transcript = Transcript::load(entries, &languages, cx);
        let subagents = saved_subagents
            .into_iter()
            .map(|saved| {
                let subagent = Subagent {
                    transcript: Transcript::load(saved.entries, &languages, cx),
                    status: Some(saved.status.unwrap_or(DoneStatus::Interrupted)),
                    started_at: Instant::now(),
                };
                (saved.id, subagent)
            })
            .collect();
        Self {
            directory,
            working_since: None,
            run_failed: false,
            harness,
            restart_on_next_send: false,
            unsent_settings: false,
            runs_started: 0,
            native_fork_prompt: None,
            native_fork_failed: false,
            native_fork_errors: Vec::new(),
            metadata,
            transcript,
            subagents,
            working: false,
            compacting: false,
            background_tasks: Vec::new(),
            known_tasks: HashMap::default(),
            run: None,
            prompt_after_stop: None,
            user_stopped: false,
            turn_prompts: 0,
            turn_prompt_id: None,
            editable_prompt: None,
            queue: saved_queue
                .into_iter()
                .enumerate()
                .map(|(index, prompt)| QueuedMessage {
                    id: index as u64,
                    prompt: prompt.into(),
                })
                .collect(),
            next_queue_id: u64::MAX / 2,
            editing_queued: None,
            deleted: false,
            pending_questions: Vec::new(),
            noticed_auto_unavailable: false,
            languages,
            save_metadata_task: Task::ready(()),
            save_entries_task: Task::ready(()),
            pending_entries_save: None,
            unfinished_writes: Arc::new(()),
            active_at: Instant::now(),
        }
    }

    pub fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    pub fn kind(&self) -> AgentKind {
        self.metadata.kind
    }

    pub fn entries(&self) -> &[Entry] {
        &self.transcript.entries
    }

    pub fn subagent(&self, id: &str) -> Option<&Subagent> {
        self.subagents.get(id)
    }

    pub fn subagent_running(&self, id: &str) -> bool {
        let Some(subagent) = self.subagents.get(id) else {
            return false;
        };
        let spawn_running = std::iter::once(&self.transcript)
            .chain(self.subagents.values().map(|subagent| &subagent.transcript))
            .find_map(|transcript| transcript.tool(id))
            .is_some_and(|tool| tool.status == ToolStatus::Running);
        let backgrounded = self
            .background_tasks
            .iter()
            .chain(self.known_tasks.values())
            .any(|task| task.tool_use_id.as_deref() == Some(id));
        subagent.status.is_none()
            && self.run.is_some()
            && (spawn_running || backgrounded || self.working)
    }

    pub fn mark_seen(&mut self, cx: &mut Context<Self>) {
        if self.metadata.unseen {
            self.metadata.unseen = false;
            self.save_metadata(cx);
            cx.dismiss_system_notification(&self.metadata.id);
        }
    }

    pub fn update_metadata(&mut self, change: impl FnOnce(&mut SessionMetadata), cx: &mut Context<Self>) {
        change(&mut self.metadata);
        self.save_metadata(cx);
        cx.notify();
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted
    }

    pub fn is_working(&self) -> bool {
        self.working
    }

    fn listed_state(&self) -> ListedState {
        ListedState {
            working: self.working,
            needs_input: !self.pending_questions.is_empty(),
            deleted: self.deleted,
        }
    }

    fn has_unsaved_changes(&self) -> bool {
        self.pending_entries_save.is_some() || Arc::strong_count(&self.unfinished_writes) > 1
    }

    fn must_stay_loaded(&self) -> bool {
        self.run.is_some() || self.working || self.has_unsaved_changes()
    }

    fn run_is_quiet(&self) -> bool {
        self.run.as_ref().is_some_and(|run| !run.stopping())
            && !self.working
            && self.pending_questions.is_empty()
            && self.background_tasks.is_empty()
            && self.known_tasks.is_empty()
            && self.queue.is_empty()
            && self.prompt_after_stop.is_none()
            && self.metadata.native_session_id.is_some()
    }

    fn release_when_idle(&mut self, idle_for: Duration, cx: &mut Context<Self>) -> IdleCheck {
        if self.working {
            return IdleCheck::Busy;
        }
        let remaining = idle_for.saturating_sub(self.active_at.elapsed());
        if !remaining.is_zero() {
            return IdleCheck::Wait(remaining);
        }
        if self.run_is_quiet() {
            self.run = None;
            cx.notify();
        }
        if self.must_stay_loaded() {
            IdleCheck::Wait(IDLE_RECHECK_INTERVAL)
        } else {
            IdleCheck::Unneeded
        }
    }

    fn agent_activity(&self) -> Option<workspace::AgentActivity> {
        if self.deleted {
            None
        } else if !self.pending_questions.is_empty() {
            Some(workspace::AgentActivity::NeedsInput)
        } else if self.working {
            Some(workspace::AgentActivity::Working)
        } else {
            None
        }
    }

    fn auto_compact_tokens(&self, cx: &App) -> Option<u64> {
        let limit = AgentChatSettings::get_global(cx).auto_compact_tokens?;
        let window = self.metadata.context.and_then(|context| context.window);
        Some(match (self.metadata.kind, window) {
            // Codex may not cap the limit at its context window, and would then never compact.
            (AgentKind::Codex, Some(window)) if window > 0 => limit.min(window * 9 / 10),
            _ => limit,
        })
    }

    pub fn background_tasks(&self) -> &[BackgroundTask] {
        &self.background_tasks
    }

    pub fn tool_entry(&self, id: &str) -> Option<&ToolEntry> {
        std::iter::once(&self.transcript)
            .chain(self.subagents.values().map(|subagent| &subagent.transcript))
            .find_map(|transcript| transcript.tool(id))
    }

    pub fn is_compacting(&self) -> bool {
        self.working && self.compacting
    }

    pub fn can_steer(&self, prompt: &Prompt) -> bool {
        // Claude reads a slash command sent into a running turn as plain text.
        self.working
            && !(self.metadata.kind == AgentKind::Claude
                && agent_harness::leading_command(&prompt.text).is_some())
    }

    pub fn working_since(&self) -> Option<Instant> {
        self.working.then_some(self.working_since).flatten()
    }

    pub fn run_failed(&self) -> bool {
        self.run_failed
    }

    pub fn pending_questions(&self) -> &[PendingQuestion] {
        &self.pending_questions
    }

    pub fn settings(&self) -> &RunSettings {
        &self.metadata.settings
    }

    pub fn context(&self) -> Option<ContextSnapshot> {
        self.metadata.context
    }

    /// Model and effort are launch flags: a change takes effect by resuming in a new process.
    pub fn update_settings(
        &mut self,
        change: impl FnOnce(&mut RunSettings),
        cx: &mut Context<Self>,
    ) {
        if self.change_settings(change, cx) {
            cx.emit(SessionEvent::SettingsChanged);
        }
    }

    /// Like `update_settings`, but not remembered as the default for new chats.
    pub fn pin_settings(&mut self, change: impl FnOnce(&mut RunSettings), cx: &mut Context<Self>) {
        let (restart_on_next_send, unsent_settings) =
            (self.restart_on_next_send, self.unsent_settings);
        self.change_settings(change, cx);
        self.restart_on_next_send = restart_on_next_send;
        self.unsent_settings = unsent_settings;
    }

    fn change_settings(
        &mut self,
        change: impl FnOnce(&mut RunSettings),
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.metadata.settings.clone();
        change(&mut self.metadata.settings);
        if self.metadata.settings == before {
            return false;
        }
        let permission = self.metadata.settings.permission;
        if permission != before.permission {
            self.apply_permission_now(permission, cx);
        }
        let (old, new) = (
            turn_settings(&before),
            turn_settings(&self.metadata.settings),
        );
        // Codex gets its compaction limit, which is sized to the model, only at launch.
        let compaction_limit_is_stale = self.metadata.kind == AgentKind::Codex
            && old.model != new.model
            && AgentChatSettings::get_global(cx)
                .auto_compact_tokens
                .is_some();
        if self.run.is_none() {
            self.restart_on_next_send = false;
            self.unsent_settings = false;
        } else if old != new
            && permission == before.permission
            && !compaction_limit_is_stale
            && self.harness.applies_settings_live(&old, &new)
        {
            self.unsent_settings = true;
        } else {
            self.restart_on_next_send = true;
        }
        self.save_metadata(cx);
        cx.notify();
        true
    }

    pub fn queue(&self) -> &[QueuedMessage] {
        &self.queue
    }

    pub fn send_message(&mut self, prompt: impl Into<Prompt>, cx: &mut Context<Self>) {
        let mut prompt = prompt.into();
        prompt.text = prompt.text.trim().to_string();
        if prompt.is_empty() || self.deleted {
            return;
        }
        let stopping = self.run.as_ref().is_some_and(ActiveRun::stopping);
        if self.working && self.run.is_some() && !stopping {
            if AgentChatSettings::get_global(cx).steer_while_working {
                self.deliver(prompt, cx);
            } else {
                self.enqueue(prompt, cx);
            }
            return;
        }
        if !stopping && self.has_sendable_queued() {
            self.enqueue(prompt, cx);
            if let Some(next) = self.take_next_queued() {
                self.deliver(next.prompt, cx);
            }
            return;
        }
        self.deliver(prompt, cx);
    }

    fn has_sendable_queued(&self) -> bool {
        self.queue
            .iter()
            .any(|queued| Some(queued.id) != self.editing_queued)
    }

    fn take_next_queued(&mut self) -> Option<QueuedMessage> {
        let index = self
            .queue
            .iter()
            .position(|queued| Some(queued.id) != self.editing_queued)?;
        Some(self.queue.remove(index))
    }

    fn enqueue(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        self.next_queue_id += 1;
        self.queue.push(QueuedMessage {
            id: self.next_queue_id,
            prompt,
        });
        self.save_entries_soon(cx);
        cx.notify();
    }

    fn take_queued(&mut self, id: u64) -> Option<(usize, Prompt)> {
        let index = self.queue.iter().position(|queued| queued.id == id)?;
        if self.editing_queued == Some(id) {
            self.editing_queued = None;
        }
        Some((index, self.queue.remove(index).prompt))
    }

    pub fn steer_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some((_, prompt)) = self.take_queued(id) {
            self.deliver(prompt, cx);
        }
    }

    pub fn send_queued_now(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((_, prompt)) = self.take_queued(id) else {
            return;
        };
        if self.working {
            self.interrupt_run(cx);
        }
        self.deliver(prompt, cx);
    }

    pub fn remove_queued(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.take_queued(id).is_some() {
            self.save_entries_soon(cx);
            cx.notify();
        }
    }

    pub fn move_queued(&mut self, id: u64, to_index: usize, cx: &mut Context<Self>) {
        let Some(from) = self.queue.iter().position(|queued| queued.id == id) else {
            return;
        };
        let queued = self.queue.remove(from);
        let to_index = to_index.min(self.queue.len());
        self.queue.insert(to_index, queued);
        self.save_entries_soon(cx);
        cx.notify();
    }

    pub fn editing_queued(&self) -> Option<u64> {
        self.editing_queued
    }

    pub fn begin_queued_edit(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Prompt> {
        let queued = self.queue.iter().find(|queued| queued.id == id)?;
        let prompt = queued.prompt.clone();
        self.editing_queued = Some(id);
        cx.notify();
        Some(prompt)
    }

    pub fn finish_queued_edit(
        &mut self,
        id: u64,
        edited: Option<Prompt>,
        cx: &mut Context<Self>,
    ) {
        if self.editing_queued == Some(id) {
            self.editing_queued = None;
        }
        if let Some(prompt) = edited.filter(|prompt| !prompt.is_empty()) {
            match self.queue.iter_mut().find(|queued| queued.id == id) {
                Some(queued) => queued.prompt = prompt,
                None => self.enqueue(prompt, cx),
            }
            self.save_entries_soon(cx);
        }
        cx.notify();
    }

    /// The last message, once the user stops its turn before the agent changed anything.
    pub fn editable_message(&self) -> Option<usize> {
        if self.editable_prompt.is_none() || self.working {
            return None;
        }
        let index = self.last_user_index()?;
        self.transcript.entries[index + 1..]
            .iter()
            .all(|entry| match entry {
                Entry::Tool(tool) => changes_nothing(&tool.call),
                _ => true,
            })
            .then_some(index)
    }

    pub fn edit_last_message(&mut self, cx: &mut Context<Self>) -> Option<Prompt> {
        let index = self.editable_message()?;
        let Some(Entry::User {
            text,
            attachments,
            skills,
            ..
        }) = self.transcript.entries.get(index)
        else {
            return None;
        };
        let prompt = Prompt {
            text: text.to_string(),
            attachments: attachments.clone(),
            skills: skills.clone(),
        };
        self.transcript.truncate(index);
        self.metadata.dropped_prompt = self.editable_prompt.take();
        if self.last_user_index().is_none() && self.metadata.title == title_from(&prompt.text) {
            self.metadata.title.clear();
        }
        self.save_metadata(cx);
        self.save_entries_soon(cx);
        cx.notify();
        Some(prompt)
    }

    fn last_user_index(&self) -> Option<usize> {
        self.transcript
            .entries
            .iter()
            .rposition(|entry| matches!(entry, Entry::User { .. }))
    }

    pub fn retry_undelivered(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Entry::User {
            text,
            attachments,
            skills,
            undelivered: true,
            ..
        }) = self.transcript.entries.get(index)
        else {
            return;
        };
        let prompt = Prompt {
            text: text.to_string(),
            attachments: attachments.clone(),
            skills: skills.clone(),
        };
        let notices = self.transcript.entries[index + 1..]
            .iter()
            .take_while(|entry| matches!(entry, Entry::Notice { is_error: true, .. }))
            .count();
        self.transcript.remove(index..=index + notices);
        self.send_message(prompt, cx);
    }

    fn deliver(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        let stopping = self.run.as_ref().is_some_and(ActiveRun::stopping);
        let is_command = |prompt: &Prompt| agent_harness::leading_command(&prompt.text).is_some();
        let steering_command = self.run.is_some() && !stopping && !self.can_steer(&prompt);
        // Merging would turn the other message into the command's arguments.
        let merging_command = stopping
            && self
                .prompt_after_stop
                .as_ref()
                .is_some_and(|pending| is_command(pending) || is_command(&prompt));
        if self.working && (steering_command || merging_command) {
            self.next_queue_id += 1;
            self.queue.insert(
                0,
                QueuedMessage {
                    id: self.next_queue_id,
                    prompt,
                },
            );
            self.save_entries(cx);
            cx.notify();
            return;
        }
        self.user_stopped = false;
        self.editable_prompt = None;
        let new_turn = !self.working;
        if self.metadata.title.is_empty() {
            self.metadata.title = title_from(&prompt.text);
        }
        self.transcript.push_user(
            prompt.text.clone(),
            prompt.attachments.clone(),
            prompt.skills.clone(),
        );
        if !self.working {
            self.working_since = Some(Instant::now());
        }
        self.working = true;
        self.run_failed = false;
        self.metadata.outcome = None;
        self.touch(cx);

        if self.run.as_ref().is_some_and(ActiveRun::stopping) {
            match &mut self.prompt_after_stop {
                Some(pending) => pending.merge(prompt),
                None => self.prompt_after_stop = Some(prompt),
            }
            cx.notify();
            return;
        }
        self.hand_to_agent(prompt, new_turn, cx);
    }

    fn hand_to_agent(&mut self, prompt: Prompt, new_turn: bool, cx: &mut Context<Self>) {
        if new_turn && (self.restart_on_next_send || self.metadata.dropped_prompt.is_some()) {
            self.run = None;
            self.restart_on_next_send = false;
        }
        if let Some(run) = &self.run {
            let steer = SteerMessage {
                prompt: prompt.text.clone(),
                message_id: None,
                attachments: attachment_paths(&prompt.attachments),
                skills: prompt.skills.clone(),
                settings: self
                    .unsent_settings
                    .then(|| turn_settings(&self.metadata.settings)),
            };
            if run.steering.try_send(Steer::Message(steer)).is_ok() {
                self.unsent_settings = false;
                if new_turn {
                    self.turn_prompts = 1;
                    self.turn_prompt_id = None;
                } else {
                    self.turn_prompts += 1;
                }
                cx.notify();
                return;
            }
            self.run = None;
        }
        self.start_run(prompt, cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.prompt_after_stop = None;
        self.user_stopped = true;
        if self.run.is_some() {
            self.interrupt_run(cx);
        } else {
            self.working = false;
            cx.notify();
        }
    }

    /// A second stop, or a stop with steered messages or background work in play, ends the whole run.
    fn interrupt_run(&mut self, cx: &mut Context<Self>) {
        let subagent_working = self.subagents.iter().any(|(id, subagent)| {
            subagent.status.is_none()
                && self
                    .tool_entry(id)
                    .is_some_and(|spawn| spawn.status == ToolStatus::Running)
        });
        let in_place = self.working
            && self.harness.stops_turn_in_place()
            && !self.compacting
            && self.turn_prompts <= 1
            && self.background_tasks.is_empty()
            && self.known_tasks.is_empty()
            && !subagent_working;
        let Some(run) = &mut self.run else {
            return;
        };
        let (acknowledge, acknowledged) = tokio::sync::oneshot::channel();
        if in_place
            && !run.stopping()
            && run.steering.try_send(Steer::StopTurn(acknowledge)).is_ok()
        {
            run.stopping_turn = true;
            run.stop_acknowledged = Some(acknowledged);
            let interrupt = run.interrupt.clone();
            run.stop_timeout = Some(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(STOP_IN_PLACE_TIMEOUT).await;
                interrupt.cancel();
            }));
        } else {
            run.interrupt.cancel();
        }
    }

    fn turn_stopped_in_place(&mut self, status: DoneStatus, cx: &mut Context<Self>) {
        self.pending_questions.clear();
        match self.prompt_after_stop.take() {
            Some(prompt) if !self.deleted => {
                self.working = true;
                self.working_since = Some(Instant::now());
                self.hand_to_agent(prompt, true, cx);
            }
            _ => {
                self.working = false;
                if status != DoneStatus::Interrupted || !self.user_stopped {
                    self.send_next_queued(cx);
                }
            }
        }
    }

    pub fn answer(&mut self, id: &str, answers: Vec<UserInputAnswer>, cx: &mut Context<Self>) {
        let Some(index) = self
            .pending_questions
            .iter()
            .position(|pending| pending.id() == id)
        else {
            return;
        };
        let mut pending = self.pending_questions.remove(index);
        cx.dismiss_system_notification(&self.metadata.id);
        if let Some(responder) = pending.responder.take()
            && responder.send(answers).is_err()
        {
            log::debug!("agent stopped waiting for an answer");
        }
        cx.notify();
    }

    fn drop_withdrawn_questions(&mut self, cx: &mut Context<Self>) {
        let before = self.pending_questions.len();
        self.pending_questions.retain(|pending| {
            !pending
                .responder
                .as_ref()
                .is_some_and(tokio::sync::oneshot::Sender::is_closed)
        });
        if self.pending_questions.len() == before {
            return;
        }
        if self.pending_questions.is_empty() {
            cx.dismiss_system_notification(&self.metadata.id);
        }
        cx.notify();
    }

    fn apply_permission_now(&mut self, permission: PermissionMode, cx: &mut Context<Self>) {
        if let Some(run) = &self.run {
            run.permission.send_replace(permission);
        }
        if self.skips_prompts() {
            let waiting: Vec<String> = self
                .pending_questions
                .iter()
                .filter(|pending| pending.is_tool_permission())
                .map(|pending| pending.id().to_string())
                .collect();
            for id in waiting {
                self.answer_permission(&id, true, cx);
            }
        } else if self.working && !matches!(self.kind(), AgentKind::Claude | AgentKind::Antigravity)
        {
            let notice = i18n::format(
                SharedString::new_static(KEEPS_LIMITS_NOTICE),
                &[("agent", &self.kind().label())],
            );
            self.push_notice(notice.to_string(), false, cx);
        }
    }

    fn skips_prompts(&self) -> bool {
        self.metadata
            .settings
            .permission
            .for_harness(self.kind().harness_id())
            .skips_prompts()
    }

    pub fn answer_permission(&mut self, id: &str, allow: bool, cx: &mut Context<Self>) {
        let Some(pending) = self
            .pending_questions
            .iter()
            .find(|pending| pending.id() == id)
        else {
            return;
        };
        let label = if allow {
            agent_harness::claude::PERMISSION_ALLOW
        } else {
            agent_harness::claude::PERMISSION_DENY
        };
        let answers = pending
            .questions
            .iter()
            .map(|question| UserInputAnswer {
                question_id: question.id.clone(),
                labels: vec![label.to_string()],
            })
            .collect();
        self.answer(id, answers, cx);
    }

    fn start_run(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        self.restart_on_next_send = false;
        self.unsent_settings = false;
        self.runs_started += 1;
        let run_number = self.runs_started;
        self.turn_prompts = 1;
        self.turn_prompt_id = None;
        let drop_prompt = self.metadata.dropped_prompt.take();
        if drop_prompt.is_some() {
            self.save_metadata(cx);
        }
        let harness = self.harness.clone();
        if self.metadata.native_session_id.is_none() {
            self.metadata.context = None;
        }
        let fork = self
            .metadata
            .native_session_id
            .is_none()
            .then(|| self.metadata.fork_source.clone())
            .flatten();
        self.native_fork_prompt = fork.is_some().then(|| prompt.clone());
        self.native_fork_errors.clear();
        let text = match self.metadata.fork_context.take() {
            context if fork.is_some() => {
                self.metadata.fork_context = context;
                prompt.text.clone()
            }
            Some(context) if agent_harness::leading_command(&prompt.text).is_none() => {
                self.save_metadata(cx);
                format!(
                    "Continue this conversation using the following prior conversation as context.\n<conversation>\n{context}\n</conversation>\n\n{}",
                    prompt.text
                )
            }
            context => {
                self.metadata.fork_context = context;
                prompt.text.clone()
            }
        };
        let settings = self.metadata.settings.clone();
        let request = RunRequest {
            prompt: text,
            attachments: attachment_paths(&prompt.attachments),
            skills: prompt.skills.clone(),
            model: settings.model,
            reasoning: settings.reasoning,
            model_options: settings.options,
            cwd: self.metadata.cwd.to_string_lossy().into_owned(),
            permission: settings.permission,
            resume: self.metadata.native_session_id.clone(),
            fork,
            auto_compact_tokens: self.auto_compact_tokens(cx),
            chrome: AgentChatSettings::get_global(cx).claude_in_chrome,
            drop_prompt,
            ephemeral: false,
        };
        let (steering_tx, steering_rx) = tokio::sync::mpsc::channel(32);
        let interrupt = CancellationToken::new();
        let (permission_tx, permission_rx) = tokio::sync::watch::channel(settings.permission);
        let (question_tx, question_rx) = futures::channel::mpsc::unbounded::<(
            Vec<UserInputQuestion>,
            tokio::sync::oneshot::Sender<Vec<UserInputAnswer>>,
        )>();
        let controls = RunControls {
            request_input: Box::new(move |questions| {
                let (answer_tx, answer_rx) = tokio::sync::oneshot::channel();
                if question_tx.unbounded_send((questions, answer_tx)).is_err() {
                    log::debug!("agent asked a question after its chat closed");
                }
                answer_rx
            }),
            steering: steering_rx,
            interrupt: interrupt.clone(),
            permission: permission_rx,
        };

        let run = spawn_agent_work(cx, async move { harness.run(request, controls).await });
        let events = cx.spawn(async move |this, cx| {
            let stream = match run.await {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => {
                    this.update(cx, |this, cx| this.fail_run(error.to_string(), cx))
                        .log_err();
                    return;
                }
                Err(error) => {
                    this.update(cx, |this, cx| this.fail_run(error.to_string(), cx))
                        .log_err();
                    return;
                }
            };
            let events = stream
                .map(RunInput::Event)
                .chain(futures::stream::iter([RunInput::Ended]));
            let questions = question_rx.map(|(questions, responder)| RunInput::Question {
                questions,
                responder,
            });
            let mut inputs =
                futures::stream::select(events, questions).ready_chunks(RUN_INPUT_BATCH);
            while let Some(batch) = inputs.next().await {
                let Ok(stream) = this.update(cx, |this, cx| this.apply_run_inputs(batch, cx))
                else {
                    return;
                };
                if stream.is_break() {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                // A queued message can already have started the next run from this one's last events.
                if this.runs_started == run_number {
                    this.run_ended(cx);
                }
            })
            .log_err();
        });
        self.run = Some(ActiveRun {
            steering: steering_tx,
            interrupt,
            stopping_turn: false,
            stop_acknowledged: None,
            stop_timeout: None,
            permission: permission_tx,
            _events: events,
        });
        cx.notify();
    }

    fn apply_run_inputs(
        &mut self,
        inputs: Vec<RunInput>,
        cx: &mut Context<Self>,
    ) -> ControlFlow<()> {
        for input in inputs {
            match input {
                RunInput::Event(Ok(event)) => self.apply_event(event, cx),
                RunInput::Event(Err(error)) => self.push_notice(error.to_string(), true, cx),
                RunInput::Question {
                    questions,
                    responder,
                } => {
                    let (relay_tx, relay_rx) = tokio::sync::oneshot::channel();
                    cx.spawn(async move |this, cx| {
                        if agent_stopped_waiting(responder, relay_rx).await {
                            this.update(cx, |this, cx| this.drop_withdrawn_questions(cx))
                                .log_err();
                        }
                    })
                    .detach();
                    self.push_question(questions, relay_tx, cx);
                }
                RunInput::Ended => return ControlFlow::Break(()),
            }
        }
        ControlFlow::Continue(())
    }

    fn fail_run(&mut self, message: String, cx: &mut Context<Self>) {
        if self.native_fork_pending() {
            log::warn!(
                "native fork failed, sending the conversation as context instead: {message}"
            );
            self.native_fork_failed = true;
            self.run_ended(cx);
            return;
        }
        self.run_failed = true;
        self.transcript.mark_last_message_undelivered();
        self.push_notice(message, true, cx);
        self.run_ended(cx);
    }

    fn native_fork_pending(&self) -> bool {
        self.native_fork_prompt.is_some() && self.metadata.native_session_id.is_none()
    }

    fn run_ended(&mut self, cx: &mut Context<Self>) {
        self.run = None;
        self.background_tasks.clear();
        self.known_tasks.clear();
        self.pending_questions.clear();
        self.cancel_running_tools();
        for subagent in self.subagents.values_mut() {
            subagent.transcript.cancel_running_tools();
            subagent.status.get_or_insert(DoneStatus::Interrupted);
        }
        self.save_entries_soon(cx);
        if std::mem::take(&mut self.native_fork_failed)
            && let Some(prompt) = self.native_fork_prompt.take()
            && !self.deleted
        {
            self.native_fork_errors.clear();
            self.metadata.fork_source = None;
            self.save_metadata(cx);
            self.working = true;
            self.start_run(prompt, cx);
            cx.notify();
            return;
        }
        match self.prompt_after_stop.take() {
            Some(prompt) if !self.deleted => {
                self.working = true;
                self.working_since = Some(Instant::now());
                self.start_run(prompt, cx);
            }
            _ => {
                self.working = false;
                if !self.user_stopped {
                    self.send_next_queued(cx);
                }
            }
        }
        cx.notify();
    }

    fn send_next_queued(&mut self, cx: &mut Context<Self>) {
        if self.working || self.deleted {
            return;
        }
        if let Some(next) = self.take_next_queued() {
            self.deliver(next.prompt, cx);
        }
    }

    fn close_for_deletion(&mut self, cx: &mut Context<Self>) -> Vec<Task<()>> {
        self.deleted = true;
        self.run = None;
        self.pending_entries_save = None;
        self.prompt_after_stop = None;
        self.pending_questions.clear();
        self.working = false;
        cx.notify();
        vec![
            std::mem::replace(&mut self.save_metadata_task, Task::ready(())),
            std::mem::replace(&mut self.save_entries_task, Task::ready(())),
        ]
    }

    fn push_question(
        &mut self,
        questions: Vec<UserInputQuestion>,
        responder: tokio::sync::oneshot::Sender<Vec<UserInputAnswer>>,
        cx: &mut Context<Self>,
    ) {
        if questions.is_empty() {
            if responder.send(Vec::new()).is_err() {
                log::debug!("agent stopped waiting for an answer");
            }
            return;
        }
        let pending = PendingQuestion {
            questions,
            responder: Some(responder),
        };
        // The harness may have asked just before the switch to a mode that skips prompts.
        let approve = pending.is_tool_permission() && self.skips_prompts();
        let id = pending.id().to_string();
        self.pending_questions.push(pending);
        if approve {
            self.answer_permission(&id, true, cx);
            return;
        }
        cx.emit(SessionEvent::NeedsInput);
        cx.notify();
    }

    fn apply_event(&mut self, event: AgentEvent, cx: &mut Context<Self>) {
        self.active_at = Instant::now();
        match event {
            AgentEvent::SessionStarted { session_id, .. } => {
                if !session_id.is_empty() {
                    self.set_native_session_id(session_id, cx);
                }
            }
            AgentEvent::PermissionModeReported { mode } => {
                let asked_for_auto = self.metadata.kind == AgentKind::Claude
                    && self.metadata.settings.permission == PermissionMode::Auto;
                if asked_for_auto && mode != "auto" && !self.noticed_auto_unavailable {
                    self.noticed_auto_unavailable = true;
                    self.push_notice(
                        n!(
                            "Auto mode isn't available here, so Claude will ask before acting. It's off with fast mode, and on some plans and models."
                        )
                        .into(),
                        false,
                        cx,
                    );
                }
            }
            AgentEvent::TextDelta { text } => {
                self.resume_working();
                self.append_text(&text, false, cx)
            }
            AgentEvent::ReasoningDelta { text } => {
                self.resume_working();
                self.append_text(&text, true, cx)
            }
            AgentEvent::AssistantMessageCompleted { .. } => self.transcript.text_block_open = false,
            AgentEvent::Steered { .. } => {
                self.transcript.text_block_open = false;
                self.resume_working();
            }
            AgentEvent::ToolCall { id, call } => {
                self.resume_working();
                if call.is_subagent_spawn() {
                    self.subagents.entry(id.clone()).or_insert_with(Subagent::new);
                }
                self.transcript.start_tool(id, call);
                self.save_entries(cx);
            }
            AgentEvent::ToolResult {
                id,
                is_error,
                output,
                diff,
            } => {
                self.transcript.finish_tool(&id, is_error, output, diff);
                self.save_entries(cx);
            }
            AgentEvent::Error { message } if self.native_fork_pending() => {
                self.native_fork_errors.push(message);
            }
            AgentEvent::Error { message } => self.push_notice(message, true, cx),
            AgentEvent::Done {
                status: DoneStatus::Errored,
                error,
                ..
            } if self.native_fork_pending() => {
                log::warn!(
                    "native fork failed, sending the conversation as context instead: {error:?} {:?}",
                    self.native_fork_errors
                );
                self.native_fork_failed = true;
            }
            AgentEvent::Done {
                status,
                error,
                session_id,
                ..
            } => {
                if let Some(session_id) = session_id.filter(|id| !id.is_empty()) {
                    self.set_native_session_id(session_id, cx);
                }
                self.working = self.prompt_after_stop.is_some();
                self.compacting = false;
                self.transcript.text_block_open = false;
                self.cancel_running_tools();
                match status {
                    DoneStatus::Completed => {
                        self.metadata.outcome = Some(ChatOutcome::Completed);
                        self.metadata.unseen = true;
                        cx.emit(SessionEvent::Finished { errored: false });
                    }
                    DoneStatus::Interrupted => {
                        if self.user_stopped && self.turn_prompts == 1 {
                            self.editable_prompt = self.turn_prompt_id.clone();
                        }
                    }
                    DoneStatus::Errored => {
                        self.run_failed = true;
                        self.metadata.outcome = Some(ChatOutcome::Errored);
                        self.metadata.unseen = true;
                        cx.emit(SessionEvent::Finished { errored: true });
                        self.push_notice(
                            error.unwrap_or_else(|| n!("The agent stopped with an error.").into()),
                            true,
                            cx,
                        )
                    }
                }
                self.touch(cx);
                let stopped_in_place = self.run.as_mut().is_some_and(ActiveRun::settle_stop);
                if stopped_in_place {
                    self.turn_stopped_in_place(status, cx);
                } else if status != DoneStatus::Interrupted {
                    self.send_next_queued(cx);
                }
            }
            AgentEvent::PromptRecorded { id } => {
                self.turn_prompt_id.get_or_insert(id);
            }
            AgentEvent::TitleChanged { title } => self.adopt_agent_title(&title, cx),
            AgentEvent::GeneratedImage { path, .. } => {
                self.transcript.text_block_open = false;
                self.transcript.entries.push(Entry::Image { path: path.into() });
                self.save_entries(cx);
            }
            AgentEvent::Compacting { active } => {
                if active {
                    self.resume_working();
                }
                self.compacting = active;
            }
            AgentEvent::TaskStarted {
                task_id,
                tool_use_id,
                kind,
                description,
            } => {
                let started_at = self
                    .known_tasks
                    .get(&task_id)
                    .or_else(|| {
                        self.background_tasks
                            .iter()
                            .find(|task| task.task_id == task_id)
                    })
                    .map_or_else(Instant::now, |task| task.started_at);
                if let Some(live) = self
                    .background_tasks
                    .iter_mut()
                    .find(|task| task.task_id == task_id)
                {
                    if live.tool_use_id.is_none() {
                        live.tool_use_id = tool_use_id.clone();
                    }
                    if live.description.trim().is_empty() {
                        live.description = description.clone();
                    }
                }
                self.known_tasks.insert(
                    task_id.clone(),
                    BackgroundTask {
                        task_id,
                        tool_use_id,
                        kind,
                        description,
                        started_at,
                    },
                );
            }
            AgentEvent::TaskFinished { task_id, .. } => {
                self.known_tasks.remove(&task_id);
                self.background_tasks.retain(|task| task.task_id != task_id);
            }
            AgentEvent::BackgroundTasksChanged { tasks } => {
                let previous = std::mem::take(&mut self.background_tasks);
                self.background_tasks = tasks
                    .into_iter()
                    .map(|info| {
                        let known = self
                            .known_tasks
                            .get(&info.task_id)
                            .or_else(|| previous.iter().find(|task| task.task_id == info.task_id));
                        BackgroundTask {
                            tool_use_id: known.and_then(|task| task.tool_use_id.clone()),
                            started_at: known.map_or_else(Instant::now, |task| task.started_at),
                            description: if info.description.trim().is_empty() {
                                known.map(|task| task.description.clone()).unwrap_or_default()
                            } else {
                                info.description
                            },
                            kind: info.kind,
                            task_id: info.task_id,
                        }
                    })
                    .collect();
            }
            AgentEvent::Compacted { tokens, manual } => {
                self.compacting = false;
                // After /compact the Claude process keeps the old history in memory; a resume loads the new one.
                if manual && self.metadata.kind == AgentKind::Claude {
                    self.restart_on_next_send = true;
                }
                let mut context = self.metadata.context.unwrap_or_default();
                if context.tokens != tokens {
                    context.tokens = tokens;
                    self.metadata.context = Some(context);
                    self.save_metadata(cx);
                }
                self.push_notice(n!("Context compacted.").into(), false, cx);
            }
            AgentEvent::ContextUsage { tokens, window } => {
                let mut context = self.metadata.context.unwrap_or_default();
                if tokens.is_some() {
                    context.tokens = tokens;
                }
                if let Some(window) = window.filter(|window| *window > 0) {
                    context.window = Some(window);
                }
                if self.metadata.context != Some(context) {
                    self.metadata.context = Some(context);
                    self.save_metadata(cx);
                }
            }
            AgentEvent::AvailableCommands { commands } => {
                cx.emit(SessionEvent::CommandsReported(commands));
            }
            AgentEvent::Usage { .. }
            | AgentEvent::InputRequested { .. }
            | AgentEvent::InputResolved { .. }
            | AgentEvent::UserMessage { .. } => {}
            AgentEvent::Subagent {
                parent_tool_use_id,
                event,
            } => self.apply_subagent_event(parent_tool_use_id, *event, cx),
        }
        cx.notify();
    }

    /// The agent can start a turn on its own after a background command or subagent finishes.
    fn resume_working(&mut self) {
        if !self.working {
            self.editable_prompt = None;
            self.working = true;
            self.working_since = Some(Instant::now());
        }
    }

    fn apply_subagent_event(&mut self, parent: String, event: AgentEvent, cx: &mut Context<Self>) {
        let languages = self.languages.clone();
        let subagent = self.subagents.entry(parent).or_insert_with(Subagent::new);
        let transcript = &mut subagent.transcript;
        match event {
            AgentEvent::UserMessage { text } => transcript.push_user(text, Vec::new(), Vec::new()),
            AgentEvent::TextDelta { text } => transcript.append_text(&text, false, &languages, cx),
            AgentEvent::ReasoningDelta { text } => {
                transcript.append_text(&text, true, &languages, cx)
            }
            AgentEvent::AssistantMessageCompleted { .. } | AgentEvent::Steered { .. } => {
                transcript.text_block_open = false
            }
            AgentEvent::ToolCall { id, call } => transcript.start_tool(id, call),
            AgentEvent::ToolResult {
                id,
                is_error,
                output,
                diff,
            } => transcript.finish_tool(&id, is_error, output, diff),
            AgentEvent::Error { message } => transcript.push_notice(message, true),
            AgentEvent::Done { status, error, .. } => {
                transcript.cancel_running_tools();
                transcript.text_block_open = false;
                if let Some(error) = error.filter(|_| status == DoneStatus::Errored) {
                    transcript.push_notice(error, true);
                }
                subagent.status = Some(status);
            }
            AgentEvent::Subagent {
                parent_tool_use_id,
                event,
            } => return self.apply_subagent_event(parent_tool_use_id, *event, cx),
            _ => return,
        }
        self.save_entries(cx);
    }

    fn load_external_history(
        &mut self,
        events: Vec<AgentEvent>,
        source: String,
        cx: &mut Context<Self>,
    ) {
        let languages = self.languages.clone();
        for event in events {
            let transcript = &mut self.transcript;
            match event {
                AgentEvent::UserMessage { text } => {
                    transcript.push_user(text, Vec::new(), Vec::new())
                }
                AgentEvent::TextDelta { text } => {
                    transcript.append_text(&text, false, &languages, cx)
                }
                AgentEvent::ReasoningDelta { text } => {
                    transcript.append_text(&text, true, &languages, cx)
                }
                AgentEvent::AssistantMessageCompleted { .. } => transcript.text_block_open = false,
                AgentEvent::ToolCall { id, call } => transcript.start_tool(id, call),
                AgentEvent::ToolResult {
                    id,
                    is_error,
                    output,
                    diff,
                } => transcript.finish_tool(&id, is_error, output, diff),
                AgentEvent::Error { message } => transcript.push_notice(message, true),
                AgentEvent::Subagent {
                    parent_tool_use_id,
                    event,
                } => self.apply_subagent_event(parent_tool_use_id, *event, cx),
                _ => {}
            }
        }
        self.cancel_running_tools();
        for subagent in self.subagents.values_mut() {
            subagent.transcript.cancel_running_tools();
            subagent.status.get_or_insert(DoneStatus::Completed);
        }
        self.metadata.fork_context = fork_context(&self.transcript.serialize(cx));
        let notice = i18n::format(
            SharedString::new_static(CONTINUED_NOTICE),
            &[("source", &source)],
        );
        self.transcript.push_notice(notice.to_string(), false);
        self.save_metadata(cx);
        self.save_entries(cx);
        cx.notify();
    }

    fn append_text(&mut self, text: &str, thinking: bool, cx: &mut Context<Self>) {
        let languages = self.languages.clone();
        self.transcript.append_text(text, thinking, &languages, cx);
        self.save_entries(cx);
    }

    fn push_notice(&mut self, text: String, is_error: bool, cx: &mut Context<Self>) {
        self.transcript.push_notice(text, is_error);
        self.save_entries(cx);
        cx.notify();
    }

    fn cancel_running_tools(&mut self) {
        self.transcript.cancel_running_tools();
    }

    /// Replaces the title taken from the first message, but never one the user typed.
    fn adopt_agent_title(&mut self, title: &str, cx: &mut Context<Self>) {
        let first_prompt = self
            .transcript
            .entries
            .iter()
            .find_map(|entry| match entry {
                Entry::User { text, .. } => Some(text),
                _ => None,
            });
        if !first_prompt.is_some_and(|text| self.metadata.title == title_from(text)) {
            return;
        }
        let title = agent_title(title);
        if title.is_empty() || title == self.metadata.title {
            return;
        }
        self.metadata.title = title;
        self.save_metadata(cx);
    }

    fn set_native_session_id(&mut self, session_id: String, cx: &mut Context<Self>) {
        if self.metadata.native_session_id.as_deref() != Some(session_id.as_str()) {
            self.metadata.native_session_id = Some(session_id);
            if self.native_fork_prompt.take().is_some() {
                self.metadata.fork_source = None;
                self.metadata.fork_context = None;
                for message in std::mem::take(&mut self.native_fork_errors) {
                    self.push_notice(message, true, cx);
                }
            }
            self.save_metadata(cx);
        }
    }

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.metadata.updated_at = now();
        self.active_at = Instant::now();
        self.save_metadata(cx);
        self.save_entries_soon(cx);
    }

    fn encoded_transcript(&mut self, cx: &App) -> Result<EncodedTranscript> {
        let mut subagents = self
            .subagents
            .iter_mut()
            .map(|(id, subagent)| {
                Ok(EncodedSubagent {
                    id: id.clone(),
                    entries: EncodedEntries(subagent.transcript.encode(cx)?),
                    status: subagent.status,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        subagents.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(EncodedTranscript {
            entries: EncodedEntries(self.transcript.encode(cx)?),
            subagents,
            queue: self
                .queue
                .iter()
                .map(|queued| (&queued.prompt).into())
                .collect(),
        })
    }

    #[cfg(test)]
    fn saved_transcript(&self, cx: &App) -> SavedTranscript {
        let mut subagents: Vec<SavedSubagent> = self
            .subagents
            .iter()
            .map(|(id, subagent)| SavedSubagent {
                id: id.clone(),
                entries: subagent.transcript.serialize(cx),
                status: subagent.status,
            })
            .collect();
        subagents.sort_by(|left, right| left.id.cmp(&right.id));
        SavedTranscript::Current {
            entries: self.transcript.serialize(cx),
            subagents,
            queue: self.queue.iter().map(|queued| (&queued.prompt).into()).collect(),
        }
    }

    fn save_metadata(&mut self, cx: &mut Context<Self>) {
        if self.deleted {
            return;
        }
        cx.emit(SessionEvent::MetadataChanged);
        let metadata = self.metadata.clone();
        let directory = self.directory.clone();
        let previous_save = std::mem::replace(&mut self.save_metadata_task, Task::ready(()));
        let unfinished_write = self.unfinished_writes.clone();
        self.save_metadata_task = cx.background_spawn(async move {
            let _unfinished_write = unfinished_write;
            previous_save.await;
            let path = metadata_path(&directory, &metadata.id);
            serde_json::to_vec_pretty(&metadata)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
    }

    fn save_entries(&mut self, cx: &mut Context<Self>) {
        let delay = if self.working || self.run.is_some() {
            SAVE_INTERVAL_WHILE_WORKING
        } else {
            SAVE_DEBOUNCE
        };
        self.schedule_entries_save(delay, cx);
    }

    fn save_entries_soon(&mut self, cx: &mut Context<Self>) {
        self.schedule_entries_save(SAVE_DEBOUNCE, cx);
    }

    fn schedule_entries_save(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.deleted {
            return;
        }
        let due = Instant::now() + delay;
        if self
            .pending_entries_save
            .as_ref()
            .is_some_and(|pending| pending.due <= due)
        {
            return;
        }
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| this.write_entries(cx)).log_err();
        });
        self.pending_entries_save = Some(PendingSave { due, _timer: timer });
    }

    fn write_entries(&mut self, cx: &mut Context<Self>) {
        if self.pending_entries_save.take().is_none() || self.deleted {
            return;
        }
        let Some(transcript) = self
            .encoded_transcript(cx)
            .context("failed to encode the chat transcript")
            .log_err()
        else {
            return;
        };
        #[cfg(test)]
        assert_eq!(
            serde_json::to_string(&transcript).ok(),
            serde_json::to_string(&self.saved_transcript(cx)).ok(),
            "an incremental save must write what a full one would"
        );
        let path = entries_path(&self.directory, &self.metadata.id);
        let previous_write = std::mem::replace(&mut self.save_entries_task, Task::ready(()));
        let unfinished_write = self.unfinished_writes.clone();
        self.save_entries_task = cx.background_spawn(async move {
            let _unfinished_write = unfinished_write;
            previous_write.await;
            serde_json::to_vec(&transcript)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
    }

    fn finish_saving(&mut self, cx: &mut Context<Self>) -> Vec<Task<()>> {
        self.write_entries(cx);
        vec![
            std::mem::replace(&mut self.save_metadata_task, Task::ready(())),
            std::mem::replace(&mut self.save_entries_task, Task::ready(())),
        ]
    }
}

#[derive(Clone)]
pub struct SessionSummary {
    pub id: String,
    pub kind: AgentKind,
    pub title: SharedString,
    pub created_at: i64,
    pub updated_at: i64,
    pub working: bool,
    pub needs_input: bool,
    pub pinned: bool,
    pub parent_id: Option<String>,
    pub side_chat: bool,
    pub outcome: Option<ChatOutcome>,
    pub unseen: bool,
    pub project_root: PathBuf,
    pub branch: Option<String>,
    pub native_session_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatSort {
    #[default]
    Updated,
    Created,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatListPrefs {
    pub all_projects: bool,
    pub group_by_project: bool,
    pub sort: ChatSort,
    pub compact_rows: bool,
    pub collapsed_sections: Vec<String>,
    pub favorite_models: Vec<String>,
    pub dictation_device: Option<String>,
    /// 1.1.11 kept saved messages here; they now live in their own file.
    #[serde(rename = "saved_messages", skip_serializing)]
    pub(crate) legacy_saved_messages: Vec<SavedMessage>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedMessage {
    pub chat_id: String,
    /// Where the message was in its chat; checked against `text` because chats can drop messages.
    pub entry: usize,
    pub text: String,
    pub from_agent: bool,
    pub saved_at: i64,
}

impl ChatListPrefs {
    pub fn favorite_key(kind: AgentKind, model_id: &str) -> String {
        format!("{}:{model_id}", kind.label())
    }

    pub fn is_favorite(&self, kind: AgentKind, model_id: &str) -> bool {
        self.favorite_models
            .contains(&Self::favorite_key(kind, model_id))
    }
}

pub enum StoreEvent {
    SessionFinished { id: String, errored: bool },
    SessionNeedsInput { id: String },
}

fn chat_list_path(directory: &Path) -> PathBuf {
    directory.join("chat_list.json")
}

fn saved_messages_path(directory: &Path) -> PathBuf {
    directory.join("saved_messages.json")
}

fn fork_title(parent_title: &str, sessions: &[SessionMetadata]) -> String {
    if parent_title.is_empty() {
        return String::new();
    }
    let base = parent_title
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(_, number)| number.parse::<u32>().is_ok_and(|number| number >= 2))
        .map_or(parent_title, |(base, _)| base);
    (2..)
        .map(|number| format!("{base} ({number})"))
        .find(|title| !sessions.iter().any(|session| session.title == *title))
        .unwrap_or_default()
}

fn fork_context(entries: &[SerializedEntry]) -> Option<String> {
    let history: Vec<serde_json::Value> = entries
        .iter()
        .filter_map(|entry| match entry {
            SerializedEntry::User { text, .. } => Some(("user", text.clone())),
            SerializedEntry::Assistant { text, .. } => Some(("assistant", text.clone())),
            SerializedEntry::Tool { call, output, .. } => Some((
                "assistant",
                format!(
                    "Tool: {}\n{}",
                    serde_json::to_string(call).unwrap_or_default(),
                    output.clone().unwrap_or_default()
                ),
            )),
            SerializedEntry::Thinking { .. }
            | SerializedEntry::Notice { .. }
            | SerializedEntry::Image { .. } => None,
        })
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(role, text)| serde_json::json!({ "role": role, "text": text }))
        .collect();
    (!history.is_empty()).then(|| serde_json::Value::Array(history).to_string())
}

pub(crate) struct ShellEnvLoaded(
    pub futures::future::Shared<futures::channel::oneshot::Receiver<()>>,
);

impl Global for ShellEnvLoaded {}

pub(crate) fn shell_env_loaded(cx: &App) -> impl std::future::Future<Output = ()> + Send + 'static {
    let loaded = cx.try_global::<ShellEnvLoaded>().map(|loaded| loaded.0.clone());
    async move {
        if let Some(loaded) = loaded {
            loaded.await.ok();
        }
    }
}

/// Agent CLIs and their config folders come from the login shell's environment, which loads after startup.
fn spawn_agent_work<T: 'static, F, R>(
    cx: &Context<T>,
    work: F,
) -> Task<std::result::Result<R, gpui_tokio::JoinError>>
where
    F: std::future::Future<Output = R> + Send + 'static,
    R: Send + 'static,
{
    let env_loaded = shell_env_loaded(cx);
    gpui_tokio::Tokio::spawn(cx, async move {
        env_loaded.await;
        work.await
    })
}

fn shell_env_is_loaded(cx: &App) -> bool {
    cx.try_global::<ShellEnvLoaded>()
        .is_none_or(|loaded| loaded.0.peek().is_some())
}

struct GlobalAgentStore(Entity<AgentStore>);

impl Global for GlobalAgentStore {}

impl EventEmitter<StoreEvent> for AgentStore {}

/// Keeps chats with an agent or unsaved changes alive, so an agent keeps running after its tab is closed.
pub struct AgentStore {
    directory: Arc<Path>,
    sessions: Vec<SessionMetadata>,
    live: HashMap<String, Entity<AgentSession>>,
    released: HashMap<String, WeakEntity<AgentSession>>,
    idle_watch: Option<Task<()>>,
    languages: Arc<LanguageRegistry>,
    harnesses: HashMap<AgentKind, Arc<dyn Harness>>,
    catalogs: HashMap<AgentKind, ModelCatalog>,
    unlisted_models: HashMap<AgentKind, Vec<String>>,
    defaults: HashMap<AgentKind, RunSettings>,
    plan_usage: HashMap<AgentKind, PlanUsageState>,
    commands: HashMap<(AgentKind, PathBuf), CommandCatalog>,
    skills: HashMap<(AgentKind, PathBuf), SkillCatalog>,
    accounts: HashMap<AgentKind, AccountsState>,
    list_prefs: ChatListPrefs,
    save_list_prefs_task: Task<()>,
    saved_messages: Vec<SavedMessage>,
    save_saved_messages_task: Task<()>,
    metadata_writes: HashMap<String, Task<()>>,
    save_defaults_task: Task<()>,
    load_task: Option<Shared<Task<()>>>,
    agent_updates: HashMap<AgentKind, AgentUpdate>,
    idle_sleep_guard: Option<Task<()>>,
}

#[derive(Clone)]
pub enum AgentUpdateStatus {
    Updating,
    Finished(SharedString),
    Failed {
        message: SharedString,
        reason: SharedString,
    },
}

struct AgentUpdate {
    status: Option<AgentUpdateStatus>,
    checked_at: Instant,
    _task: Task<()>,
}

#[derive(Default)]
struct ModelCatalog {
    models: Vec<Model>,
    fallback: Vec<Model>,
    loaded: bool,
    _task: Option<Task<()>>,
}

#[derive(Default)]
pub struct AccountsState {
    pub accounts: Vec<agent_harness::accounts::Account>,
    pub usage: HashMap<String, std::result::Result<PlanUsage, String>>,
    pub error: Option<SharedString>,
    pub loading: bool,
    pub switching: Option<String>,
    _listing: Option<Task<()>>,
    _activation: Option<Task<()>>,
}

fn accounts_dir() -> PathBuf {
    paths::data_dir().clone()
}

#[derive(Default)]
pub struct SkillCatalog {
    pub skills: Vec<agent_harness::Skill>,
    pub loaded: bool,
    fetched_at: Option<Instant>,
    _task: Option<Task<()>>,
}

#[derive(Default)]
pub struct CommandCatalog {
    pub commands: Vec<SlashCommand>,
    pub loaded: bool,
    pub error: Option<SharedString>,
    fetched_at: Option<Instant>,
    _task: Option<Task<()>>,
}

impl CommandCatalog {
    pub fn is_loading(&self) -> bool {
        self._task.is_some()
    }
}

#[derive(Default)]
pub struct PlanUsageState {
    pub usage: Option<PlanUsage>,
    pub error: Option<SharedString>,
    pub loading: bool,
    fetched_at: Option<Instant>,
    _task: Option<Task<()>>,
}

fn defaults_path(directory: &Path) -> PathBuf {
    directory.join("defaults.json")
}

const AGENT_UPDATE_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
const AGENT_UPDATE_STATUS_SHOWN_FOR: Duration = Duration::from_secs(10);

fn agent_updates_path(directory: &Path) -> PathBuf {
    directory.join("agent_updates.json")
}

/// Recorded before updating, so an update that never finishes isn't retried on every new chat.
fn claim_update_attempt(path: &Path, kind: AgentKind) -> bool {
    static ATTEMPTS_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _locked = ATTEMPTS_FILE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut attempts: HashMap<AgentKind, u64> = std::fs::read(path)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).log_err())
        .unwrap_or_default();
    if attempts
        .get(&kind)
        .is_some_and(|last| now.saturating_sub(*last) < AGENT_UPDATE_INTERVAL.as_secs())
    {
        return false;
    }
    attempts.insert(kind, now);
    let saved = serde_json::to_vec(&attempts)
        .map_err(anyhow::Error::from)
        .and_then(|json| {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory)?;
            }
            Ok(std::fs::write(path, json)?)
        });
    if let Err(error) = saved {
        log::warn!("couldn't record the agent update attempt: {error}");
    }
    true
}

/// The effort to switch to when the model doesn't offer the chat's, so what's sent matches the picker.
pub(crate) fn reasoning_for_model(
    settings: &RunSettings,
    models: &[Model],
) -> Option<Option<ReasoningLevel>> {
    let level = settings.reasoning?;
    let model = agent_harness::view::selected_catalog_model(models, settings.model.as_deref())?;
    if model.reasoning_levels.contains(&level) {
        return None;
    }
    Some(agent_harness::view::clamp_reasoning(
        Some(level),
        &model.reasoning_levels,
    ))
}

pub(crate) fn working_agent_count(cx: &App) -> usize {
    cx.try_global::<GlobalAgentStore>()
        .map_or(0, |store| store.0.read(cx).working_count(cx))
}

pub(crate) fn load_saved_chats(cx: &mut App) {
    if let Some(store) = cx
        .try_global::<GlobalAgentStore>()
        .map(|store| store.0.clone())
    {
        store.update(cx, |store, cx| store.load_saved_chats(cx));
    }
}

pub(crate) fn stop_all_agents(cx: &mut App) {
    let Some(store) = cx
        .try_global::<GlobalAgentStore>()
        .map(|store| store.0.clone())
    else {
        return;
    };
    let sessions: Vec<Entity<AgentSession>> = store.read(cx).live.values().cloned().collect();
    for session in sessions {
        session.update(cx, |session, cx| {
            if session.is_working() {
                session.stop(cx);
            }
        });
    }
}

fn announce_activity_changes(store: &Entity<AgentStore>, cx: &mut App) {
    let Some(changes) = workspace::agent_activity_changes(cx) else {
        return;
    };
    let mut last_seen = Vec::new();
    cx.observe(store, move |store, cx| {
        let activities = store.read(cx).agent_activities(cx);
        if activities != last_seen {
            last_seen = activities;
            changes.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

pub(crate) fn project_agent_activity(
    roots: &[PathBuf],
    cx: &App,
) -> Option<workspace::AgentActivity> {
    cx.try_global::<GlobalAgentStore>()?
        .0
        .read(cx)
        .agent_activity_in(roots, cx)
}

pub(crate) fn quit_warning(cx: &App) -> Option<String> {
    let settings = AgentChatSettings::get_global(cx);
    if !settings.enabled || !settings.confirm_quit_while_working {
        return None;
    }
    match working_agent_count(cx) {
        0 => None,
        1 => Some(t!("An agent is still working.").to_string()),
        count => Some(t!("{count} agents are still working.", count = count).to_string()),
    }
}

impl AgentStore {
    fn agent_activity_in(&self, roots: &[PathBuf], cx: &App) -> Option<workspace::AgentActivity> {
        self.live
            .values()
            .map(|session| session.read(cx))
            .filter(|session| session.metadata.is_in(roots))
            .filter_map(|session| session.agent_activity())
            .max_by_key(|activity| *activity == workspace::AgentActivity::NeedsInput)
    }

    fn agent_activities(&self, cx: &App) -> Vec<(String, workspace::AgentActivity)> {
        let mut activities: Vec<_> = self
            .live
            .iter()
            .filter_map(|(id, session)| Some((id.clone(), session.read(cx).agent_activity()?)))
            .collect();
        activities.sort_by(|a, b| a.0.cmp(&b.0));
        activities
    }

    fn working_count(&self, cx: &App) -> usize {
        self.live
            .values()
            .filter(|session| {
                let session = session.read(cx);
                session.is_working() && !session.is_deleted()
            })
            .count()
    }

    pub fn global(languages: Arc<LanguageRegistry>, cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<GlobalAgentStore>() {
            return store.0.clone();
        }
        let directory = paths::data_dir().join("agent_sessions");
        let store = cx.new(|cx| Self::new(directory.into(), languages, cx));
        cx.set_global(GlobalAgentStore(store.clone()));
        crate::notifications::watch(&store, cx);
        announce_activity_changes(&store, cx);
        store
    }

    fn new(directory: Arc<Path>, languages: Arc<LanguageRegistry>, cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            directory,
            sessions: Vec::new(),
            live: HashMap::default(),
            released: HashMap::default(),
            idle_watch: None,
            languages,
            harnesses: HashMap::default(),
            catalogs: HashMap::default(),
            unlisted_models: HashMap::default(),
            defaults: HashMap::default(),
            plan_usage: HashMap::default(),
            commands: HashMap::default(),
            skills: HashMap::default(),
            accounts: HashMap::default(),
            list_prefs: ChatListPrefs::default(),
            save_list_prefs_task: Task::ready(()),
            saved_messages: Vec::new(),
            save_saved_messages_task: Task::ready(()),
            metadata_writes: HashMap::default(),
            save_defaults_task: Task::ready(()),
            load_task: None,
            agent_updates: HashMap::default(),
            idle_sleep_guard: None,
        };
        cx.observe_self(|store, cx| store.update_idle_sleep_guard(cx)).detach();
        cx.on_app_quit(|store, cx| {
            for harness in store.harnesses.values() {
                harness.app_quitting();
            }
            store.finish_saving(cx)
        })
        .detach();
        cx.observe_global::<settings::SettingsStore>(|store, cx| {
            store.update_idle_sleep_guard(cx)
        })
        .detach();
        if AgentChatSettings::get_global(cx).enabled {
            store.load_saved_chats(cx);
        }
        store
    }

    fn loaded_session(&self, id: &str) -> Option<Entity<AgentSession>> {
        self.live
            .get(id)
            .cloned()
            .or_else(|| self.released.get(id)?.upgrade())
    }

    fn finish_saving(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let sessions: Vec<Entity<AgentSession>> = self
            .live
            .values()
            .cloned()
            .chain(self.released.values().filter_map(WeakEntity::upgrade))
            .collect();
        let writes: Vec<Task<()>> = sessions
            .into_iter()
            .flat_map(|session| session.update(cx, |session, cx| session.finish_saving(cx)))
            .collect();
        cx.background_spawn(async move {
            futures::future::join_all(writes).await;
        })
    }

    fn keep_loaded_while_needed(&mut self, session: &Entity<AgentSession>, cx: &mut Context<Self>) {
        let state = session.read(cx);
        if state.deleted {
            return;
        }
        let (working, must_stay_loaded) = (state.working, state.must_stay_loaded());
        if self.live.contains_key(&state.metadata.id) {
            if !working {
                self.watch_idle_sessions(cx);
            }
        } else if must_stay_loaded {
            let id = state.metadata.id.clone();
            self.released.remove(&id);
            self.live.insert(id, session.clone());
            self.watch_idle_sessions(cx);
        }
    }

    fn watch_idle_sessions(&mut self, cx: &mut Context<Self>) {
        if self.idle_watch.is_some() {
            return;
        }
        self.idle_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                let next_check = this.update(cx, |this, cx| {
                    let next_check = this.release_idle_sessions(IDLE_SESSION_TIMEOUT, cx);
                    if next_check.is_none() {
                        this.idle_watch = None;
                    }
                    next_check
                });
                let Ok(Some(wait)) = next_check else {
                    return;
                };
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    fn release_idle_sessions(
        &mut self,
        idle_for: Duration,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        self.released
            .retain(|_, session| session.upgrade().is_some());
        let sessions: Vec<Entity<AgentSession>> = self.live.values().cloned().collect();
        let mut next_check: Option<Duration> = None;
        for session in sessions {
            match session.update(cx, |session, cx| session.release_when_idle(idle_for, cx)) {
                IdleCheck::Busy => {}
                IdleCheck::Wait(wait) => {
                    next_check = Some(next_check.map_or(wait, |known| known.min(wait)));
                }
                IdleCheck::Unneeded => {
                    let id = session.read(cx).metadata.id.clone();
                    self.live.remove(&id);
                    self.released.insert(id, session.downgrade());
                }
            }
        }
        next_check
    }

    fn has_agent_working_unattended(&self, cx: &App) -> bool {
        self.live.values().any(|session| {
            session.read(cx).agent_activity() == Some(workspace::AgentActivity::Working)
        })
    }

    fn update_idle_sleep_guard(&mut self, cx: &mut Context<Self>) {
        let keep_awake = AgentChatSettings::get_global(cx).prevent_idle_sleep
            && self.has_agent_working_unattended(cx);
        if keep_awake == self.idle_sleep_guard.is_some() {
            return;
        }
        self.idle_sleep_guard = keep_awake.then(|| {
            let guard = cx.prevent_idle_sleep(&t!("An agent is working"));
            cx.spawn(async move |_, _| match guard.await {
                Ok(_guard) => futures::future::pending::<()>().await,
                Err(error) => log::warn!("Failed to keep the computer awake: {error:#}"),
            })
        });
    }

    fn load_saved_chats(&mut self, cx: &mut Context<Self>) {
        if self.load_task.is_some() {
            return;
        }
        let load = cx.spawn({
            let directory = self.directory.clone();
            async move |this, cx| {
                let defaults_file = defaults_path(&directory);
                let list_file = chat_list_path(&directory);
                let saved_file = saved_messages_path(&directory);
                let (sessions, defaults, list_prefs, saved_messages) = cx
                    .background_spawn(async move {
                        let defaults = std::fs::read(&defaults_file).ok().and_then(|json| {
                            serde_json::from_slice::<HashMap<AgentKind, RunSettings>>(&json)
                                .log_err()
                        });
                        let list_prefs = std::fs::read(&list_file).ok().and_then(|json| {
                            serde_json::from_slice::<ChatListPrefs>(&json).log_err()
                        });
                        let saved_messages = std::fs::read(&saved_file).ok().and_then(|json| {
                            serde_json::from_slice::<Vec<SavedMessage>>(&json).log_err()
                        });
                        (
                            load_all_metadata(&directory),
                            defaults,
                            list_prefs,
                            saved_messages,
                        )
                    })
                    .await;
                let sessions = sessions.log_err().unwrap_or_default();
                this.update(cx, |this, cx| {
                    if let Some(defaults) = defaults {
                        this.defaults = defaults;
                    }
                    if let Some(mut list_prefs) = list_prefs {
                        let legacy = std::mem::take(&mut list_prefs.legacy_saved_messages);
                        this.list_prefs = list_prefs;
                        if saved_messages.is_none() && !legacy.is_empty() {
                            this.update_saved_messages(|saved| *saved = legacy, cx);
                            this.update_list_prefs(|_| {}, cx);
                        }
                    }
                    if let Some(saved_messages) = saved_messages {
                        this.saved_messages = saved_messages;
                    }
                    for metadata in sessions {
                        if !this.sessions.iter().any(|known| known.id == metadata.id) {
                            this.sessions.push(metadata);
                        }
                    }
                    this.sort();
                    cx.notify();
                })
                .log_err();
            }
        });
        self.load_task = Some(load.shared());
    }

    /// Waits for the saved chat list, which may still be loading at startup.
    pub fn open_saved_session(
        &mut self,
        id: SharedString,
        cx: &mut Context<Self>,
    ) -> Task<Result<Entity<AgentSession>>> {
        let loaded = self.load_task.clone();
        cx.spawn(async move |this, cx| {
            if let Some(loaded) = loaded {
                loaded.await;
            }
            this.update(cx, |this, cx| this.open_session(&id, cx))?
                .await
        })
    }

    pub(crate) fn harness(&mut self, kind: AgentKind) -> Arc<dyn Harness> {
        self.harnesses
            .entry(kind)
            .or_insert_with(|| kind.new_harness())
            .clone()
    }

    pub fn languages(&self) -> &Arc<LanguageRegistry> {
        &self.languages
    }

    pub fn models(&self, kind: AgentKind) -> &[Model] {
        match self.catalogs.get(&kind) {
            Some(catalog) if !catalog.models.is_empty() => &catalog.models,
            Some(catalog) => &catalog.fallback,
            None => &[],
        }
    }

    /// The catalog plus models chats used that it doesn't list, so a switch away can be undone.
    pub fn picker_models(&self, kind: AgentKind, selected: Option<&str>) -> Vec<Model> {
        let mut models = self.models(kind).to_vec();
        let remembered = self.unlisted_models.get(&kind).into_iter().flatten();
        for id in selected.into_iter().chain(remembered.map(String::as_str)) {
            if agent_harness::view::selected_catalog_model(&models, Some(id)).is_none() {
                models.push(Model {
                    id: id.to_owned(),
                    label: id.to_owned(),
                    description: None,
                    reasoning_levels: Vec::new(),
                    options: Vec::new(),
                });
            }
        }
        models
    }

    pub fn remember_unlisted_model(&mut self, kind: AgentKind, id: &str) {
        if agent_harness::view::selected_catalog_model(self.models(kind), Some(id)).is_some() {
            return;
        }
        let remembered = self.unlisted_models.entry(kind).or_default();
        if !remembered.iter().any(|remembered| remembered == id) {
            remembered.push(id.to_owned());
        }
    }

    pub(crate) fn discovered_models(&self, kind: AgentKind) -> Option<&[Model]> {
        self.catalogs
            .get(&kind)
            .filter(|catalog| catalog.loaded)
            .map(|catalog| catalog.models.as_slice())
    }

    pub fn ensure_models(&mut self, kind: AgentKind, cx: &mut Context<Self>) {
        let harness = self.harness(kind);
        let env_loaded = shell_env_is_loaded(cx);
        let catalog = self.catalogs.entry(kind).or_default();
        if catalog.fallback.is_empty() && env_loaded {
            catalog.fallback = harness.fallback_models();
        }
        if catalog.loaded || catalog._task.is_some() {
            return;
        }
        let discovery = spawn_agent_work(cx, async move { harness.models().await });
        let task = cx.spawn(async move |this, cx| {
            let models = match discovery.await {
                Ok(Ok(models)) => {
                    log::info!(
                        "{} model discovery found {} models, starting with {:?}",
                        kind.label(),
                        models.len(),
                        models.first().map(|model| &model.id)
                    );
                    models
                }
                Ok(Err(error)) => {
                    log::info!("{} model discovery failed: {error}", kind.label());
                    Vec::new()
                }
                Err(error) => {
                    log::error!("{} model discovery stopped: {error}", kind.label());
                    Vec::new()
                }
            };
            this.update(cx, |this, cx| {
                let fallback = this.harness(kind).fallback_models();
                let catalog = this.catalogs.entry(kind).or_default();
                catalog.fallback = fallback;
                catalog.loaded = !models.is_empty();
                catalog.models = models;
                catalog._task = None;
                cx.notify();
            })
            .log_err();
        });
        if let Some(catalog) = self.catalogs.get_mut(&kind) {
            catalog._task = Some(task);
        }
    }

    pub fn skills(&self, kind: AgentKind, cwd: &Path) -> Option<&SkillCatalog> {
        self.skills.get(&(kind, cwd.to_path_buf()))
    }

    pub fn refresh_skills(&mut self, kind: AgentKind, cwd: PathBuf, cx: &mut Context<Self>) {
        let key = (kind, cwd.clone());
        if self.skills.get(&key).is_some_and(|catalog| {
            catalog._task.is_some()
                || catalog
                    .fetched_at
                    .is_some_and(|fetched_at| fetched_at.elapsed() < CATALOG_REFRESH_INTERVAL)
        }) {
            return;
        }
        let harness = self.harness(kind);
        let discovery = spawn_agent_work(cx, async move { harness.skills(&cwd).await });
        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let skills = match discovery.await {
                    Ok(Ok(skills)) => skills,
                    Ok(Err(error)) => {
                        log::info!("{} skill discovery failed: {error}", kind.label());
                        Vec::new()
                    }
                    Err(error) => {
                        log::error!("{} skill discovery stopped: {error}", kind.label());
                        Vec::new()
                    }
                };
                this.update(cx, |this, cx| {
                    let catalog = this.skills.entry(key).or_default();
                    catalog._task = None;
                    catalog.loaded = true;
                    catalog.fetched_at = Some(Instant::now());
                    catalog.skills = skills;
                    cx.notify();
                })
                .log_err();
            }
        });
        self.skills.entry(key).or_default()._task = Some(task);
    }

    pub fn commands(&self, kind: AgentKind, cwd: &Path) -> Option<&CommandCatalog> {
        self.commands.get(&(kind, cwd.to_path_buf()))
    }

    pub fn refresh_commands(&mut self, kind: AgentKind, cwd: PathBuf, cx: &mut Context<Self>) {
        let key = (kind, cwd.clone());
        if self.commands.get(&key).is_some_and(|catalog| {
            catalog.is_loading()
                || catalog
                    .fetched_at
                    .is_some_and(|fetched_at| fetched_at.elapsed() < CATALOG_REFRESH_INTERVAL)
        }) {
            return;
        }
        let harness = self.harness(kind);
        let discovery = spawn_agent_work(cx, async move { harness.commands(&cwd).await });
        let task = cx.spawn({
            let key = key.clone();
            async move |this, cx| {
                let result = match discovery.await {
                    Ok(result) => result.map_err(|error| error.to_string()),
                    Err(error) => Err(error.to_string()),
                };
                this.update(cx, |this, cx| {
                    let catalog = this.commands.entry(key).or_default();
                    catalog._task = None;
                    catalog.loaded = true;
                    catalog.fetched_at = Some(Instant::now());
                    match result {
                        Ok(commands) => {
                            catalog.commands = commands;
                            catalog.error = None;
                        }
                        Err(error) => {
                            log::info!("{} command discovery failed: {error}", kind.label());
                            catalog.error = Some(error.into());
                        }
                    }
                    cx.notify();
                })
                .log_err();
            }
        });
        self.commands.entry(key).or_default()._task = Some(task);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn skip_plan_usage(&mut self) {
        for kind in AgentKind::ALL {
            self.plan_usage.entry(kind).or_default().loading = true;
        }
    }

    pub fn accounts(&self, kind: AgentKind) -> Option<&AccountsState> {
        self.accounts.get(&kind)
    }

    pub fn refresh_accounts(&mut self, kind: AgentKind, cx: &mut Context<Self>) {
        if !kind.has_plan_usage() {
            return;
        }
        let state = self.accounts.entry(kind).or_default();
        if state.loading {
            return;
        }
        state.loading = true;
        let harness_id = kind.harness_id();
        let listing = spawn_agent_work(cx, async move {
            agent_harness::accounts::list(harness_id, &accounts_dir()).await
        });
        let http = cx.http_client();
        let task = cx.spawn(async move |this, cx| {
            let accounts = match listing.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let others: Vec<String> = accounts
                .as_ref()
                .map(|accounts| {
                    accounts
                        .iter()
                        .filter(|account| !account.active)
                        .map(|account| account.id.clone())
                        .collect()
                })
                .unwrap_or_default();
            this.update(cx, |this, cx| {
                let state = this.accounts.entry(kind).or_default();
                state.loading = false;
                match accounts {
                    Ok(accounts) => {
                        state.accounts = accounts;
                        state.error = None;
                    }
                    Err(error) => state.error = Some(error.into()),
                }
                cx.notify();
            })
            .log_err();
            for account_id in others {
                let request = {
                    let account_id = account_id.clone();
                    let Ok(request) = this.update(cx, |_, cx| {
                        spawn_agent_work(cx, async move {
                            agent_harness::accounts::usage_request(
                                harness_id,
                                &account_id,
                                &accounts_dir(),
                            )
                            .await
                        })
                    }) else {
                        return;
                    };
                    request
                };
                let usage = fetch_plan_usage(harness_id, request, http.clone()).await;
                this.update(cx, |this, cx| {
                    this.accounts
                        .entry(kind)
                        .or_default()
                        .usage
                        .insert(account_id, usage);
                    cx.notify();
                })
                .log_err();
            }
        });
        if let Some(state) = self.accounts.get_mut(&kind) {
            state._listing = Some(task);
        }
        cx.notify();
    }

    pub fn activate_account(&mut self, kind: AgentKind, account_id: String, cx: &mut Context<Self>) {
        let state = self.accounts.entry(kind).or_default();
        if state.switching.is_some() {
            return;
        }
        state.switching = Some(account_id.clone());
        let harness_id = kind.harness_id();
        let activation = spawn_agent_work(cx, async move {
            agent_harness::accounts::activate(harness_id, &account_id, &accounts_dir()).await
        });
        let task = cx.spawn(async move |this, cx| {
            let result = match activation.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            this.update(cx, |this, cx| {
                let state = this.accounts.entry(kind).or_default();
                state.switching = None;
                if let Err(error) = result {
                    state.error = Some(error.into());
                }
                if let Some(usage) = this.plan_usage.get_mut(&kind) {
                    usage.fetched_at = None;
                }
                if let Some(catalog) = this.catalogs.get_mut(&kind) {
                    catalog.loaded = false;
                }
                this.refresh_plan_usage(kind, true, cx);
                this.ensure_models(kind, cx);
                this.refresh_accounts(kind, cx);
            })
            .log_err();
        });
        if let Some(state) = self.accounts.get_mut(&kind) {
            state._activation = Some(task);
        }
        cx.notify();
    }

    pub fn agent_update(&self, kind: AgentKind) -> Option<&AgentUpdateStatus> {
        self.agent_updates.get(&kind)?.status.as_ref()
    }

    pub fn update_agent_if_due(&mut self, kind: AgentKind, cx: &mut Context<Self>) {
        if self
            .agent_updates
            .get(&kind)
            .is_some_and(|update| update.checked_at.elapsed() < AGENT_UPDATE_INTERVAL)
        {
            return;
        }
        let harness = self.harness(kind);
        let attempts = agent_updates_path(&self.directory);
        let claim = spawn_agent_work(cx, {
            let harness = harness.clone();
            async move {
                let args = harness.update_args();
                let executable = harness.executable_path().filter(|_| !args.is_empty())?;
                claim_update_attempt(&attempts, kind).then_some((executable, args))
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let Ok(Some((executable, args))) = claim.await else {
                return;
            };
            let Some(run) = this
                .update(cx, |this, cx| {
                    this.set_agent_update(kind, Some(AgentUpdateStatus::Updating), cx);
                    spawn_agent_work(
                        cx,
                        agent_harness::update::update_cli(executable, args, move || {
                            harness.executable_path()
                        }),
                    )
                })
                .log_err()
            else {
                return;
            };
            let label = kind.label();
            let failed = |reason: String| AgentUpdateStatus::Failed {
                message: t!("Couldn't update {agent}", agent = label),
                reason: reason.into(),
            };
            let status = match run.await {
                Ok(Ok(agent_harness::update::UpdateOutcome::Updated(Some(version)))) => {
                    AgentUpdateStatus::Finished(t!(
                        "{agent} updated to {version}",
                        agent = label,
                        version = version
                    ))
                }
                Ok(Ok(agent_harness::update::UpdateOutcome::Updated(None))) => {
                    AgentUpdateStatus::Finished(t!("{agent} updated", agent = label))
                }
                Ok(Ok(agent_harness::update::UpdateOutcome::UpToDate)) => {
                    AgentUpdateStatus::Finished(t!("{agent} is up to date", agent = label))
                }
                Ok(Err(error)) => failed(error.0),
                Err(error) => failed(error.to_string()),
            };
            this.update(cx, |this, cx| this.set_agent_update(kind, Some(status), cx))
                .log_err();
            cx.background_executor()
                .timer(AGENT_UPDATE_STATUS_SHOWN_FOR)
                .await;
            this.update(cx, |this, cx| this.set_agent_update(kind, None, cx))
                .log_err();
        });
        self.agent_updates.insert(
            kind,
            AgentUpdate {
                status: None,
                checked_at: Instant::now(),
                _task: task,
            },
        );
    }

    fn set_agent_update(
        &mut self,
        kind: AgentKind,
        status: Option<AgentUpdateStatus>,
        cx: &mut Context<Self>,
    ) {
        if let Some(update) = self.agent_updates.get_mut(&kind) {
            update.status = status;
            cx.notify();
        }
    }

    pub fn plan_usage(&self, kind: AgentKind) -> Option<&PlanUsageState> {
        self.plan_usage.get(&kind)
    }

    pub fn refresh_plan_usage(&mut self, kind: AgentKind, force: bool, cx: &mut Context<Self>) {
        if !kind.has_plan_usage() {
            return;
        }
        let state = self.plan_usage.entry(kind).or_default();
        let min_age = if force {
            USAGE_FORCED_MIN_INTERVAL
        } else {
            USAGE_REFRESH_INTERVAL
        };
        if state.loading
            || state
                .fetched_at
                .is_some_and(|fetched_at| fetched_at.elapsed() < min_age)
        {
            return;
        }
        state.loading = true;
        let harness_id = kind.harness_id();
        let request = spawn_agent_work(cx, async move {
            agent_harness::usage::usage_request(harness_id).await
        });
        let http = cx.http_client();
        let task = cx.spawn(async move |this, cx| {
            let result = fetch_plan_usage(harness_id, request, http).await;
            this.update(cx, |this, cx| {
                let state = this.plan_usage.entry(kind).or_default();
                state.loading = false;
                state.fetched_at = Some(Instant::now());
                state._task = None;
                match result {
                    Ok(usage) => {
                        state.usage = Some(usage);
                        state.error = None;
                    }
                    Err(error) => state.error = Some(error.into()),
                }
                cx.notify();
            })
            .log_err();
        });
        if let Some(state) = self.plan_usage.get_mut(&kind) {
            state._task = Some(task);
        }
    }

    fn new_chat_settings(&self, kind: AgentKind, cx: &App) -> RunSettings {
        let mut settings = self.defaults.get(&kind).cloned().unwrap_or_default();
        let chat_settings = AgentChatSettings::get_global(cx);
        if let Some(effort) = chat_settings.default_effort {
            settings.reasoning = Some(effort);
            if let Some(reasoning) = self
                .models_discovered(kind)
                .and_then(|models| reasoning_for_model(&settings, models))
            {
                settings.reasoning = reasoning;
            }
        }
        settings.permission = chat_settings.default_permission(kind);
        settings
    }

    fn remember_settings(
        &mut self,
        kind: AgentKind,
        settings: RunSettings,
        cx: &mut Context<Self>,
    ) {
        if self.defaults.get(&kind) == Some(&settings) {
            return;
        }
        self.defaults.insert(kind, settings);
        let defaults = self.defaults.clone();
        let path = defaults_path(&self.directory);
        let previous_save = std::mem::replace(&mut self.save_defaults_task, Task::ready(()));
        self.save_defaults_task = cx.background_spawn(async move {
            previous_save.await;
            serde_json::to_vec_pretty(&defaults)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
    }

    pub fn sessions_in(&self, roots: &[PathBuf], cx: &App) -> Vec<SessionSummary> {
        let all_projects = self.list_prefs.all_projects;
        let mut summaries: Vec<SessionSummary> = self
            .sessions
            .iter()
            .filter(|metadata| all_projects || metadata.is_in(roots))
            .map(|metadata| {
                let live = self.live.get(&metadata.id).map(|session| session.read(cx));
                SessionSummary {
                    id: metadata.id.clone(),
                    kind: metadata.kind,
                    title: display_title(&metadata.title),
                    created_at: metadata.created_at,
                    updated_at: metadata.updated_at,
                    working: live.is_some_and(|session| session.is_working()),
                    needs_input: live.is_some_and(|session| !session.pending_questions.is_empty()),
                    pinned: metadata.pinned,
                    parent_id: metadata.parent_id.clone(),
                    side_chat: metadata.side_chat,
                    outcome: metadata.outcome,
                    unseen: metadata.unseen,
                    project_root: metadata.project_root().to_path_buf(),
                    branch: metadata.branch.clone(),
                    native_session_id: metadata.native_session_id.clone(),
                }
            })
            .collect();
        if self.list_prefs.sort == ChatSort::Created {
            summaries.sort_by_key(|summary| std::cmp::Reverse(summary.created_at));
        }
        summaries
    }

    pub fn sessions_metadata(&self) -> impl Iterator<Item = &SessionMetadata> {
        self.sessions.iter()
    }

    pub fn list_prefs(&self) -> &ChatListPrefs {
        &self.list_prefs
    }

    pub fn update_list_prefs(&mut self, change: impl FnOnce(&mut ChatListPrefs), cx: &mut Context<Self>) {
        change(&mut self.list_prefs);
        let prefs = self.list_prefs.clone();
        let path = chat_list_path(&self.directory);
        let previous_save = std::mem::replace(&mut self.save_list_prefs_task, Task::ready(()));
        self.save_list_prefs_task = cx.background_spawn(async move {
            previous_save.await;
            serde_json::to_vec_pretty(&prefs)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
        cx.notify();
    }

    pub fn saved_messages(&self) -> &[SavedMessage] {
        &self.saved_messages
    }

    pub fn saved_text(&self, chat_id: &str, entry: usize) -> Option<&str> {
        self.saved_messages
            .iter()
            .find(|saved| saved.chat_id == chat_id && saved.entry == entry)
            .map(|saved| saved.text.as_str())
    }

    fn update_saved_messages(
        &mut self,
        change: impl FnOnce(&mut Vec<SavedMessage>),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.saved_messages);
        let saved = self.saved_messages.clone();
        let path = saved_messages_path(&self.directory);
        let previous_save = std::mem::replace(&mut self.save_saved_messages_task, Task::ready(()));
        self.save_saved_messages_task = cx.background_spawn(async move {
            previous_save.await;
            serde_json::to_vec_pretty(&saved)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
        cx.notify();
    }

    pub fn toggle_saved_message(
        &mut self,
        chat_id: &str,
        entry: usize,
        text: String,
        from_agent: bool,
        cx: &mut Context<Self>,
    ) {
        let saved = self.saved_text(chat_id, entry) == Some(text.as_str());
        self.update_saved_messages(
            |saved_messages| {
                saved_messages
                    .retain(|message| !(message.chat_id == chat_id && message.entry == entry));
                if !saved {
                    saved_messages.push(SavedMessage {
                        chat_id: chat_id.to_string(),
                        entry,
                        text,
                        from_agent,
                        saved_at: now(),
                    });
                }
            },
            cx,
        );
    }

    pub fn update_session_metadata(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut SessionMetadata),
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = self.loaded_session(id) {
            session.update(cx, |session, cx| session.update_metadata(change, cx));
            return;
        }
        let Some(metadata) = self.sessions.iter_mut().find(|metadata| metadata.id == id) else {
            return;
        };
        change(metadata);
        let metadata = metadata.clone();
        let path = metadata_path(&self.directory, &metadata.id);
        let previous_write = self
            .metadata_writes
            .remove(&metadata.id)
            .unwrap_or_else(|| Task::ready(()));
        let write = cx.background_spawn(async move {
            previous_write.await;
            serde_json::to_vec_pretty(&metadata)
                .map_err(anyhow::Error::from)
                .and_then(|json| write_atomically(&path, &json))
                .log_err();
        });
        self.metadata_writes.insert(id.to_string(), write);
        self.sort();
        cx.notify();
    }

    pub fn rename_session(&mut self, id: &str, title: String, cx: &mut Context<Self>) {
        let title = title.trim().to_string();
        if title.is_empty() {
            return;
        }
        self.update_session_metadata(id, |metadata| metadata.title = title, cx);
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        self.update_session_metadata(id, |metadata| metadata.pinned = pinned, cx);
    }

    pub fn fork_session(
        &mut self,
        id: &str,
        side_chat: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<Entity<AgentSession>>> {
        let opening = self.open_session(id, cx);
        cx.spawn(async move |this, cx| {
            let parent = opening.await?;
            this.update(cx, |this, cx| {
                let (parent_metadata, mut entries, parent_working) =
                    parent.read_with(cx, |parent, cx| {
                        let mut entries = parent.transcript.serialize(cx);
                        if parent.is_working()
                            && let Some(last_user) = entries
                                .iter()
                                .rposition(|entry| matches!(entry, SerializedEntry::User { .. }))
                        {
                            entries.truncate(last_user);
                        }
                        (parent.metadata.clone(), entries, parent.is_working())
                    });
                let mut metadata = SessionMetadata::new(
                    parent_metadata.kind,
                    parent_metadata.cwd.clone(),
                    parent_metadata.settings.clone(),
                );
                metadata.parent_id = Some(parent_metadata.id.clone());
                metadata.settings.permission = parent_metadata.settings.permission;
                metadata.side_chat = side_chat;
                metadata.project_root = parent_metadata.project_root.clone();
                metadata.branch = parent_metadata.branch.clone();
                metadata.fork_context = fork_context(&entries);
                if !parent_working {
                    metadata.fork_source = parent_metadata.native_session_id.clone();
                }
                let parent_title = if parent_metadata.title.is_empty() {
                    NEW_CHAT_TITLE.to_string()
                } else {
                    parent_metadata.title.clone()
                };
                let template = if side_chat {
                    entries.clear();
                    SIDE_CHAT_NOTICE
                } else {
                    metadata.title = fork_title(&parent_metadata.title, &this.sessions);
                    FORKED_NOTICE
                };
                let notice = i18n::format(
                    SharedString::new_static(template),
                    &[("title", &parent_title)],
                );
                entries.push(SerializedEntry::Notice {
                    text: notice.to_string(),
                    is_error: false,
                });
                Ok(this.insert_session(metadata, SavedTranscript::EntriesOnly(entries), cx))
            })?
        })
    }

    fn insert_session(
        &mut self,
        metadata: SessionMetadata,
        saved: SavedTranscript,
        cx: &mut Context<Self>,
    ) -> Entity<AgentSession> {
        let languages = self.languages.clone();
        let directory = self.directory.clone();
        let harness = self.harness(metadata.kind);
        let session = cx.new(|cx| {
            let mut session =
                AgentSession::new(directory, harness, metadata.clone(), saved, languages, cx);
            session.touch(cx);
            session
        });
        self.sessions.push(metadata);
        self.sort();
        self.track(session.clone(), cx);
        session
    }

    /// Chats the agent's own app saved for `cwd`, minus the ones Wu runs itself.
    pub fn external_sessions(
        &mut self,
        kind: AgentKind,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) -> Task<Result<Vec<ExternalSession>>> {
        let harness = self.harness(kind);
        let listing = spawn_agent_work(cx, async move { harness.external_sessions(&cwd).await });
        cx.spawn(async move |this, cx| {
            let sessions = listing.await??;
            this.read_with(cx, |this, _| {
                let own: HashSet<&str> = this
                    .sessions
                    .iter()
                    .filter_map(|metadata| metadata.native_session_id.as_deref())
                    .collect();
                sessions
                    .into_iter()
                    .filter(|session| !own.contains(session.id.as_str()))
                    .collect()
            })
        })
    }

    /// The agent copies the saved chat on the first message, so the original stays as it was.
    pub fn continue_external(
        &mut self,
        kind: AgentKind,
        cwd: PathBuf,
        external: ExternalSession,
        cx: &mut Context<Self>,
    ) -> Task<Result<Entity<AgentSession>>> {
        let harness = self.harness(kind);
        let history = spawn_agent_work(cx, {
            let cwd = cwd.clone();
            let id = external.id.clone();
            async move { harness.external_history(&cwd, &id).await }
        });
        cx.spawn(async move |this, cx| {
            let events = history.await??;
            this.update(cx, |this, cx| {
                let mut metadata =
                    SessionMetadata::new(kind, cwd, this.new_chat_settings(kind, cx));
                metadata.title = agent_title(&external.title);
                metadata.fork_source = Some(external.id);
                let session =
                    this.insert_session(metadata, SavedTranscript::EntriesOnly(Vec::new()), cx);
                session.update(cx, |session, cx| {
                    session.load_external_history(events, kind.label().to_owned(), cx)
                });
                session
            })
        })
    }

    pub fn create_session(
        &mut self,
        kind: AgentKind,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) -> Entity<AgentSession> {
        self.create_session_in(kind, cwd, None, None, cx)
    }

    pub fn create_session_in(
        &mut self,
        kind: AgentKind,
        cwd: PathBuf,
        project_root: Option<PathBuf>,
        branch: Option<String>,
        cx: &mut Context<Self>,
    ) -> Entity<AgentSession> {
        let mut metadata = SessionMetadata::new(kind, cwd, self.new_chat_settings(kind, cx));
        metadata.project_root = project_root.filter(|root| *root != metadata.cwd);
        metadata.branch = branch;
        let languages = self.languages.clone();
        let directory = self.directory.clone();
        let harness = self.harness(kind);
        let session = cx.new(|cx| {
            AgentSession::new(
                directory,
                harness,
                metadata.clone(),
                SavedTranscript::EntriesOnly(Vec::new()),
                languages,
                cx,
            )
        });
        self.sessions.push(metadata);
        self.sort();
        self.track(session.clone(), cx);
        session
    }

    pub fn open_session(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<Entity<AgentSession>>> {
        if let Some(session) = self.loaded_session(id) {
            return Task::ready(Ok(session));
        }
        let Some(metadata) = self
            .sessions
            .iter()
            .find(|metadata| metadata.id == id)
            .cloned()
        else {
            return Task::ready(Err(anyhow::anyhow!("chat {id} not found")));
        };
        let directory = self.directory.clone();
        cx.spawn(async move |this, cx| {
            let path = entries_path(&directory, &metadata.id);
            let entries = cx
                .background_spawn(async move {
                    match std::fs::read(&path) {
                        Ok(json) => serde_json::from_slice::<SavedTranscript>(&json)
                            .context("failed to parse the chat transcript"),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                            Ok(SavedTranscript::EntriesOnly(Vec::new()))
                        }
                        Err(error) => Err(error).context("failed to read the chat transcript"),
                    }
                })
                .await?;
            this.update(cx, |this, cx| {
                if let Some(session) = this.loaded_session(&metadata.id) {
                    return Ok(session);
                }
                if !this.sessions.iter().any(|known| known.id == metadata.id) {
                    anyhow::bail!("chat {} was deleted", metadata.id);
                }
                let languages = this.languages.clone();
                let harness = this.harness(metadata.kind);
                let pending_write = this.metadata_writes.remove(&metadata.id);
                let session = cx.new(|cx| {
                    let mut session =
                        AgentSession::new(directory, harness, metadata, entries, languages, cx);
                    if let Some(pending_write) = pending_write {
                        session.save_metadata_task = pending_write;
                    }
                    session
                });
                this.track(session.clone(), cx);
                Ok(session)
            })?
        })
    }

    pub fn delete_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let session = self
            .live
            .remove(id)
            .or_else(|| self.released.remove(id)?.upgrade());
        let mut pending_writes = session
            .map(|session| session.update(cx, |session, cx| session.close_for_deletion(cx)))
            .unwrap_or_default();
        pending_writes.extend(self.metadata_writes.remove(id));
        self.sessions.retain(|metadata| metadata.id != id);
        if self
            .saved_messages
            .iter()
            .any(|message| message.chat_id == id)
        {
            self.update_saved_messages(|saved| saved.retain(|message| message.chat_id != id), cx);
        }
        let id = id.to_string();
        let directory = self.directory.clone();
        cx.background_spawn(async move {
            futures::future::join_all(pending_writes).await;
            let _guard = FILE_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for path in [
                metadata_path(&directory, &id),
                entries_path(&directory, &id),
            ] {
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => log::error!("failed to delete {}: {error}", path.display()),
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub fn models_discovered(&self, kind: AgentKind) -> Option<&[Model]> {
        self.catalogs
            .get(&kind)
            .filter(|catalog| catalog.loaded && !catalog.models.is_empty())
            .map(|catalog| catalog.models.as_slice())
    }

    fn track(&mut self, session: Entity<AgentSession>, cx: &mut Context<Self>) {
        let id = session.read(cx).metadata.id.clone();
        let mut listed = session.read(cx).listed_state();
        cx.observe(&session, move |this, session, cx| {
            this.keep_loaded_while_needed(&session, cx);
            let now_listed = session.read(cx).listed_state();
            if now_listed != listed {
                listed = now_listed;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&session, |this, session, event, cx| match event {
            SessionEvent::MetadataChanged => {
                this.keep_loaded_while_needed(&session, cx);
                let metadata = session.read(cx).metadata.clone();
                // A native fork copies the parent as it is at the fork's first run, so it must not have moved on.
                let stale_forks: Vec<String> = this
                    .sessions
                    .iter()
                    .filter(|fork| {
                        fork.parent_id.as_deref() == Some(metadata.id.as_str())
                            && fork.fork_source.is_some()
                            && fork.native_session_id.is_none()
                            && metadata.updated_at >= fork.created_at
                    })
                    .map(|fork| fork.id.clone())
                    .collect();
                if let Some(known) = this
                    .sessions
                    .iter_mut()
                    .find(|known| known.id == metadata.id)
                {
                    *known = metadata;
                }
                for fork in stale_forks {
                    this.update_session_metadata(&fork, |fork| fork.fork_source = None, cx);
                }
                this.sort();
                cx.notify();
            }
            SessionEvent::SettingsChanged => {
                let session = session.read(cx);
                let (kind, settings) = (session.kind(), session.settings().clone());
                this.remember_settings(kind, settings, cx);
            }
            SessionEvent::Finished { errored } => {
                let id = session.read(cx).metadata.id.clone();
                cx.emit(StoreEvent::SessionFinished {
                    id,
                    errored: *errored,
                });
            }
            SessionEvent::NeedsInput => {
                let id = session.read(cx).metadata.id.clone();
                cx.emit(StoreEvent::SessionNeedsInput { id });
            }
            SessionEvent::CommandsReported(commands) => {
                let session = session.read(cx);
                let key = (session.kind(), session.metadata.cwd.clone());
                let catalog = this.commands.entry(key).or_default();
                catalog.commands = commands.clone();
                catalog.error = None;
                catalog.loaded = true;
                catalog.fetched_at = Some(Instant::now());
                cx.notify();
            }
        })
        .detach();
        self.released.remove(&id);
        self.live.insert(id, session);
        self.watch_idle_sessions(cx);
        cx.notify();
    }

    fn sort(&mut self) {
        self.sessions
            .sort_by_key(|metadata| std::cmp::Reverse(metadata.updated_at));
    }
}

async fn fetch_plan_usage(
    harness_id: HarnessId,
    request: Task<
        std::result::Result<
            std::result::Result<agent_harness::usage::UsageRequest, String>,
            gpui_tokio::JoinError,
        >,
    >,
    http: Arc<dyn http_client::HttpClient>,
) -> std::result::Result<PlanUsage, String> {
    use futures::AsyncReadExt as _;
    let request = request.await.map_err(|error| error.to_string())??;
    let mut builder = http_client::Request::builder()
        .method(http_client::Method::GET)
        .uri(request.url);
    for (name, value) in &request.headers {
        builder = builder.header(*name, value);
    }
    let unavailable =
        |error: anyhow::Error| t!("Usage unavailable: {error}", error = error).to_string();
    let http_request = builder
        .body(http_client::AsyncBody::empty())
        .map_err(|error| unavailable(error.into()))?;
    let mut response = http.send(http_request).await.map_err(unavailable)?;
    if !response.status().is_success() {
        return Err(agent_harness::usage::status_message(
            response.status().as_u16(),
        ));
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .read_to_end(&mut body)
        .await
        .map_err(|error| unavailable(error.into()))?;
    let json: serde_json::Value =
        serde_json::from_slice(&body).map_err(|error| unavailable(error.into()))?;
    request
        .parse(harness_id, &json)
        .ok_or_else(|| t!("Usage unavailable: unexpected response").to_string())
}

fn load_all_metadata(directory: &Path) -> Result<Vec<SessionMetadata>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).context("failed to list saved chats"),
    };
    let mut sessions = Vec::new();
    for entry in entries {
        let path = entry?.path();
        let is_metadata = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".meta.json"));
        if !is_metadata {
            continue;
        }
        let parsed = std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(|json| Ok(serde_json::from_slice::<SessionMetadata>(&json)?))
            .with_context(|| format!("failed to load {}", path.display()));
        if let Some(metadata) = parsed.log_err() {
            sessions.push(metadata);
        }
    }
    Ok(sessions)
}

#[cfg(test)]
#[path = "session_tests.rs"]
pub(crate) mod tests;
