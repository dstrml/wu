pub mod catalog;
mod normalize;
mod subagents;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use i18n::{n, t};
use serde_json::{Value, json};
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;

use crate::{
    AgentEvent, DoneStatus, ExternalSession, HarnessId, Model, ModelOption, ModelOptionChoice,
    PermissionMode, ReasoningLevel, RunRequest, Skill, SkillRef, SlashCommand, SteeringMode,
    UserInputAnswer, UserInputQuestion,
};

use crate::jsonrpc::{Incoming, RpcClient};
use crate::process::{Child, Stdio};
use crate::{Harness, HarnessError, RunControls, Steer, SteerMessage, TurnSettings};
use catalog::{REASONING_LEVELS, sandbox_mode, sandbox_policy_value, static_models, to_effort};
use normalize::{
    ChildRoute, Phase, ReasoningStream, delta_text, item_id, item_type, notification_thread_id,
    route_child_notification, turn_error_message, turn_id, usage_event,
};

pub fn resolve_codex_executable() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CODEX_EXECUTABLE").filter(|p| !p.is_empty()) {
        return crate::executable::validate_native_override(&PathBuf::from(p)).ok();
    }
    let mut extra = Vec::new();
    if let Some(home) = crate::executable::home_dir() {
        extra.push(home.join(".local").join("bin").join("codex"));
        extra.push(home.join(".codex").join("bin").join("codex"));
        extra.push(home.join(".npm-global").join("bin").join("codex"));
    }
    extra.push(PathBuf::from("/opt/homebrew/bin/codex"));
    extra.push(PathBuf::from("/usr/local/bin/codex"));
    crate::executable::find_on_paths("codex", extra).or_else(|| {
        chatgpt_app_codex_paths(crate::executable::home_dir())
            .into_iter()
            .find(|path| crate::executable::runnable(path))
    })
}

/// The ChatGPT desktop app bundles its own Codex, used only when no standalone install exists.
fn chatgpt_app_codex_paths(home: Option<PathBuf>) -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let bundled = std::path::Path::new("Applications/ChatGPT.app/Contents/Resources/codex");
        let mut paths = vec![std::path::Path::new("/").join(bundled)];
        paths.extend(home.map(|home| home.join(bundled)));
        paths
    } else if cfg!(target_os = "linux") {
        vec![PathBuf::from("/usr/lib/chatgpt/resources/codex")]
    } else {
        Vec::new()
    }
}

pub struct CodexHarness {
    models_cache: crate::catalog::Catalog,
    executable: Option<PathBuf>,
    interrupt_grace: Duration,
    kill_grace: Duration,
}

const MAX_LISTED_THREADS: usize = 500;
pub(crate) const AGENT_CONTROL_TOOL: &str = n!("Agent control: {tool}");

impl Default for CodexHarness {
    fn default() -> Self {
        Self {
            models_cache: crate::catalog::Catalog::default(),
            executable: None,
            interrupt_grace: Duration::from_secs(2),
            kill_grace: Duration::from_secs(3),
        }
    }
}

impl CodexHarness {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_executable(mut self, path: impl Into<PathBuf>) -> Self {
        self.executable = Some(path.into());
        self
    }

    /// `interrupt_grace` runs from `turn/interrupt` to SIGTERM, `kill_grace` from SIGTERM to SIGKILL.
    pub fn with_graces(mut self, interrupt_grace: Duration, kill_grace: Duration) -> Self {
        self.interrupt_grace = interrupt_grace;
        self.kill_grace = kill_grace;
        self
    }

    fn resolve_executable(&self) -> Result<PathBuf, HarnessError> {
        if let Some(p) = &self.executable {
            return crate::executable::validate_native_override(p);
        }
        if let Some(p) = std::env::var_os("CODEX_EXECUTABLE")
            && !p.is_empty()
        {
            return crate::executable::validate_native_override(&PathBuf::from(p));
        }
        resolve_codex_executable().ok_or_else(|| {
            HarnessError::agent_missing(
                HarnessId::Codex,
                "searched PATH, ~/.local/bin, \
                 ~/.codex/bin, ~/.npm-global/bin, /opt/homebrew/bin, /usr/local/bin, \
                 and fnm/nvm/volta/pnpm/bun install dirs; Windows also checks USERPROFILE \
                 and explicit NVM_SYMLINK/VOLTA_HOME/PNPM_HOME, then the ChatGPT desktop \
                 app's bundled copy; set CODEX_EXECUTABLE to override",
            )
        })
    }

    fn current_model_context(&self) -> Result<crate::ModelContext, HarnessError> {
        crate::model_context::context(self.id(), &self.resolve_executable()?, &[])
    }

    async fn probe_app_server<T, F, Fut>(
        &self,
        cwd: Option<&std::path::Path>,
        timeout_message: &str,
        body: F,
    ) -> Result<T, HarnessError>
    where
        F: FnOnce(RpcClient, PathBuf) -> Fut,
        Fut: std::future::Future<Output = Result<T, HarnessError>>,
    {
        let exe = self.resolve_executable()?;
        let mut cmd = crate::process::command(&exe);
        cmd.arg("app-server");
        cmd.current_dir(cwd.map_or_else(crate::executable::scratch_dir, std::path::Path::to_path_buf));
        crate::compose_child_path(&mut cmd, &exe);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                HarnessError::NotInstalled(crate::executable::binary_hint(&exe))
            } else {
                HarnessError::Io(e)
            }
        })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            shutdown_child(&mut child, self.kill_grace).await;
            return Err(HarnessError::Protocol("codex child has no stdio".into()));
        };
        let (client, incoming) = RpcClient::new(stdin, stdout);
        let probe = async {
            client
                .request(
                    "initialize",
                    json!({
                        "clientInfo": {
                            "name": "wu",
                            "title": "Wu",
                            "version": env!("CARGO_PKG_VERSION"),
                        },
                        "capabilities": { "experimentalApi": true },
                    }),
                )
                .await?;
            client.notify("initialized", None);
            body(client.clone(), exe).await
        };
        let answered = async {
            tokio::select! {
                result = probe => result,
                never = decline_incoming(&client, incoming) => match never {},
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(10), answered).await;
        let kill_grace = self.kill_grace;
        tokio::spawn(async move { shutdown_child(&mut child, kill_grace).await });
        match result {
            Ok(inner) => inner,
            Err(_) => Err(HarnessError::Protocol(timeout_message.into())),
        }
    }

    async fn list_threads(
        &self,
        cwd: &std::path::Path,
    ) -> Result<Vec<ExternalSession>, HarnessError> {
        self.probe_app_server(
            Some(cwd),
            "chat listing timed out",
            |client, _exe| async move {
                let mut sessions = Vec::new();
                let mut seen_cursors = HashSet::new();
                let mut cursor: Option<String> = None;
                loop {
                    let mut params = json!({
                        "cwd": cwd,
                        "sortKey": "updated_at",
                        "limit": 100,
                        "sourceKinds": ["cli", "vscode", "exec", "appServer", "unknown"],
                    });
                    if let Some(cursor) = cursor.as_deref() {
                        params["cursor"] = Value::String(cursor.to_owned());
                    }
                    let page = client.request("thread/list", params).await?;
                    sessions.extend(normalize::external_sessions(&page));
                    match page.get("nextCursor").and_then(Value::as_str) {
                        Some(next)
                            if sessions.len() < MAX_LISTED_THREADS
                                && seen_cursors.insert(next.to_owned()) =>
                        {
                            cursor = Some(next.to_owned());
                        }
                        _ => return Ok(sessions),
                    }
                }
            },
        )
        .await
    }

    async fn discover_skills(&self, cwd: &std::path::Path) -> Result<Vec<Skill>, HarnessError> {
        self.probe_app_server(
            Some(cwd),
            "skill discovery timed out",
            |client, _exe| async move {
                let result = client
                    .request("skills/list", json!({ "cwds": [cwd], "forceReload": true }))
                    .await?;
                Ok(parse_skills(&result))
            },
        )
        .await
    }

    async fn discover_models(&self) -> Result<Vec<Model>, HarnessError> {
        self.probe_app_server(None, "model discovery timed out", |client, exe| async move {
            let mut models = Vec::new();
            let mut model_ids = HashSet::new();
            let mut seen_cursors = HashSet::new();
            let mut cursor: Option<String> = None;
            let mut default_model_id: Option<String> = None;
            loop {
                let mut params = json!({ "limit": 20, "includeHidden": false });
                if let Some(cursor) = cursor.as_deref() {
                    params["cursor"] = Value::String(cursor.to_owned());
                }
                let page = client.request("model/list", params).await?;
                if legacy_model_page(&page) {
                    tracing::warn!(binary_path = %exe.display(), binary_version = ?crate::executable::binary_version(&exe), "Model discovery response lacks hidden flags; CLI may be outdated");
                }
                let (page_models, next_cursor) = parse_model_list_page(&page);
                for (model, is_default) in page_models {
                    if model_ids.insert(model.id.clone()) {
                        if is_default && default_model_id.is_none() {
                            default_model_id = Some(model.id.clone());
                        }
                        models.push(model);
                    }
                }
                let Some(next) = next_cursor.filter(|next| !next.is_empty()) else {
                    break;
                };
                if !seen_cursors.insert(next.clone()) {
                    break;
                }
                cursor = Some(next);
            }

            if let Some(default_id) = default_model_id
                && let Some(index) = models.iter().position(|model| model.id == default_id)
                && index != 0
            {
                let default_model = models.remove(index);
                models.insert(0, default_model);
            }
            if models.is_empty() {
                return Err(crate::CatalogFailure {
                    code: crate::CatalogFailureCode::Failed,
                    message: "Codex returned an empty model catalog".into(),
                }
                .into());
            }
            Ok(models)
        })
        .await
    }
}

/// A probe reads only replies, so everything else is discarded to keep the reader moving.
async fn decline_incoming(
    client: &RpcClient,
    mut incoming: mpsc::Receiver<Incoming>,
) -> std::convert::Infallible {
    while let Some(message) = incoming.recv().await {
        if let Incoming::Request { id, method, .. } = message {
            client.respond_error(&id, -32601, &format!("unsupported method: {method}"));
        }
    }
    std::future::pending().await
}

fn reasoning_level(value: &str) -> Option<ReasoningLevel> {
    Some(match value {
        "minimal" => ReasoningLevel::Minimal,
        "low" => ReasoningLevel::Low,
        "medium" => ReasoningLevel::Medium,
        "high" => ReasoningLevel::High,
        "xhigh" => ReasoningLevel::XHigh,
        "max" => ReasoningLevel::Max,
        "ultra" => ReasoningLevel::Ultra,
        "ultracode" => ReasoningLevel::Ultracode,
        "ultrathink" => ReasoningLevel::Ultrathink,
        _ => return None,
    })
}

/// Codex accepts `priority` and `fast` for the same tier; saved settings use `fast`.
fn normalized_service_tier(value: &str) -> &str {
    match value {
        "priority" => "fast",
        other => other,
    }
}

fn service_tier_label(value: &str) -> String {
    match value {
        "fast" | "priority" => t!("Fast").to_string(),
        "flex" => t!("Flex").to_string(),
        "ultrafast" => t!("Ultra Fast").to_string(),
        other => other.to_owned(),
    }
}

fn model_service_tier(item: &Value) -> Option<ModelOption> {
    let mut choices = vec![ModelOptionChoice {
        id: "default".into(),
        label: t!("Standard").to_string(),
    }];
    let mut seen = HashSet::from(["default".to_owned()]);
    for tier in item
        .get("serviceTiers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(wire_id) = tier.get("id").and_then(Value::as_str) else {
            continue;
        };
        let id = normalized_service_tier(wire_id).to_owned();
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = tier
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| service_tier_label(wire_id));
        choices.push(ModelOptionChoice { id, label });
    }
    for tier in item
        .get("additionalSpeedTiers")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(wire_id) = tier.as_str() else {
            continue;
        };
        let id = normalized_service_tier(wire_id).to_owned();
        if seen.insert(id.clone()) {
            choices.push(ModelOptionChoice {
                id,
                label: service_tier_label(wire_id),
            });
        }
    }
    if choices.len() == 1 {
        return None;
    }
    let default_choice = item
        .get("defaultServiceTier")
        .and_then(Value::as_str)
        .map(normalized_service_tier)
        .filter(|id| seen.contains(*id))
        .unwrap_or("default")
        .to_owned();
    Some(ModelOption {
        id: "serviceTier".into(),
        label: t!("Service Tier").to_string(),
        choices,
        default_choice,
    })
}

fn legacy_model_page(page: &Value) -> bool {
    page.get("data")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            !items.is_empty() && items.iter().all(|item| item.get("hidden").is_none())
        })
}

fn parse_model_list_page(result: &Value) -> (Vec<(Model, bool)>, Option<String>) {
    let mut models = Vec::new();
    for item in result
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if item.get("hidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(id) = item
            .get("model")
            .and_then(Value::as_str)
            .or_else(|| item.get("id").and_then(Value::as_str))
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let label = item
            .get("displayName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(id)
            .to_owned();
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|description| !description.is_empty())
            .map(str::to_owned);
        let description = match item
            .get("upgrade")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            Some(upgrade) => Some(format!(
                "{}(upgrade: {upgrade})",
                description.map(|d| format!("{d} ")).unwrap_or_default()
            )),
            None => description,
        };
        let reasoning_levels = item
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|effort| {
                effort
                    .get("reasoningEffort")
                    .and_then(Value::as_str)
                    .or_else(|| effort.as_str())
                    .and_then(reasoning_level)
            })
            .collect();
        let options = model_service_tier(item).into_iter().collect();
        models.push((
            Model {
                id: id.to_owned(),
                label,
                description,
                reasoning_levels,
                options,
            },
            item.get("isDefault").and_then(Value::as_bool) == Some(true),
        ));
    }
    let next_cursor = result
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::to_owned);
    (models, next_cursor)
}

#[async_trait]
impl Harness for CodexHarness {
    fn id(&self) -> HarnessId {
        HarnessId::Codex
    }
    fn display_name(&self) -> &str {
        // Must match the registry's lazy descriptor so the catalog entry stays stable.
        "Codex"
    }
    fn supports_steering(&self) -> bool {
        true
    }
    fn steering_mode(&self) -> SteeringMode {
        SteeringMode::StepBoundary
    }
    fn reasoning_levels(&self) -> &[ReasoningLevel] {
        REASONING_LEVELS
    }
    fn stops_turn_in_place(&self) -> bool {
        true
    }
    fn applies_settings_live(&self, before: &TurnSettings, after: &TurnSettings) -> bool {
        // Codex keeps a turn override until another replaces it, so one cannot be cleared.
        let replaced =
            |before: Option<&str>, after: Option<&str>| after.is_some() || before.is_none();
        let other_options = |settings: &TurnSettings| {
            let mut options = settings.model_options.clone();
            options.remove(SERVICE_TIER_OPTION);
            options
        };
        replaced(before.model.as_deref(), after.model.as_deref())
            && replaced(to_effort(before.reasoning), to_effort(after.reasoning))
            && replaced(
                service_tier_choice(&before.model_options).as_deref(),
                service_tier_choice(&after.model_options).as_deref(),
            )
            && other_options(before) == other_options(after)
    }
    fn installed(&self) -> bool {
        self.resolve_executable().is_ok()
    }
    fn executable_path(&self) -> Option<PathBuf> {
        self.resolve_executable().ok()
    }
    fn update_args(&self) -> &'static [&'static str] {
        &["update"]
    }
    fn model_context(&self) -> Result<Option<crate::ModelContext>, HarnessError> {
        self.current_model_context().map(Some)
    }
    fn fallback_models(&self) -> Vec<Model> {
        static_models()
    }
    async fn model_catalog(&self, force: bool) -> Result<crate::ModelCatalog, HarnessError> {
        self.current_model_context()?.log();
        self.models_cache
            .get_with(
                force,
                || self.current_model_context().map(|context| context.key()),
                || self.discover_models(),
            )
            .await
    }
    async fn commands(&self, _cwd: &std::path::Path) -> Result<Vec<SlashCommand>, HarnessError> {
        Ok(vec![
            SlashCommand {
                name: "compact".into(),
                description: t!("Compact this conversation's context").to_string(),
                input_hint: None,
                is_skill: false,
            },
            SlashCommand {
                name: "review".into(),
                description: t!("Review uncommitted changes, or supply review instructions")
                    .to_string(),
                input_hint: Some(t!("optional instructions").to_string()),
                is_skill: false,
            },
        ])
    }

    async fn skills(&self, cwd: &std::path::Path) -> Result<Vec<Skill>, HarnessError> {
        self.discover_skills(cwd).await
    }

    async fn external_sessions(
        &self,
        cwd: &std::path::Path,
    ) -> Result<Vec<ExternalSession>, HarnessError> {
        self.list_threads(cwd).await
    }

    async fn external_history(
        &self,
        cwd: &std::path::Path,
        session_id: &str,
    ) -> Result<Vec<AgentEvent>, HarnessError> {
        self.probe_app_server(
            Some(cwd),
            "reading the chat timed out",
            |client, _exe| async move {
                let read = client
                    .request(
                        "thread/read",
                        json!({ "threadId": session_id, "includeTurns": true }),
                    )
                    .await?;
                Ok(normalize::history_events(&read["thread"]))
            },
        )
        .await
    }

    async fn models(&self) -> Result<Vec<Model>, HarnessError> {
        self.resolve_executable()?;
        match self.model_catalog(false).await {
            Ok(catalog) => Ok(catalog.models),
            Err(error) if !crate::CatalogFailure::classify(&error).allows_stale() => Err(error),
            Err(error) => {
                tracing::warn!(%error, source = "static", "Model discovery failed");
                Ok(self.fallback_models())
            }
        }
    }

    async fn run(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        self.run_with_mode(request, controls).await
    }
}

impl CodexHarness {
    async fn run_with_mode(
        &self,
        request: RunRequest,
        controls: RunControls,
    ) -> Result<BoxStream<'static, Result<AgentEvent, HarnessError>>, HarnessError> {
        let native = command_request(&request.prompt, "")?;
        if native
            .as_ref()
            .is_some_and(|(method, _)| *method == "thread/compact/start")
            && request.resume.is_none()
            && request.fork.is_none()
        {
            return Err(HarnessError::Protocol(
                t!("/compact needs an existing Codex conversation").to_string(),
            ));
        }
        if native.is_some() && (!request.attachments.is_empty() || !request.skills.is_empty()) {
            return Err(command_with_extras_error());
        }
        let exe = self.resolve_executable()?;
        let mut cmd = crate::process::command(&exe);
        cmd.arg("app-server");
        if let Some(tokens) = request.auto_compact_tokens {
            cmd.arg("-c");
            cmd.arg(format!("model_auto_compact_token_limit={tokens}"));
        }
        crate::compose_child_path(&mut cmd, &exe);
        if request.cwd.is_empty() {
            cmd.current_dir(crate::executable::scratch_dir());
        } else {
            cmd.current_dir(&request.cwd);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                HarnessError::NotInstalled(crate::executable::binary_hint(&exe))
            } else {
                HarnessError::Io(e)
            }
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| HarnessError::Protocol("codex child has no stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| HarnessError::Protocol("codex child has no stdout".into()))?;
        let stderr_tail = crate::StderrTail::default();
        if let Some(stderr) = child.stderr.take() {
            let tail = stderr_tail.clone();
            tokio::spawn(async move {
                let mut lines = tokio::io::BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "agent_harness::codex", "stderr: {line}");
                    tail.push(&line);
                }
            });
        }

        let (client, incoming) = RpcClient::new(stdin, stdout);
        let (event_tx, event_rx) = mpsc::channel::<Result<AgentEvent, HarnessError>>(256);
        tokio::spawn(run_session(Session {
            child,
            client,
            incoming,
            event_tx,
            controls,
            request,
            interrupt_grace: self.interrupt_grace,
            kill_grace: self.kill_grace,
            stderr_tail,
        }));

        Ok(futures::stream::unfold(event_rx, |mut rx| async move {
            rx.recv().await.map(|ev| (ev, rx))
        })
        .boxed())
    }
}

struct Session {
    child: Child,
    client: RpcClient,
    incoming: mpsc::Receiver<Incoming>,
    event_tx: mpsc::Sender<Result<AgentEvent, HarnessError>>,
    controls: RunControls,
    request: RunRequest,
    interrupt_grace: Duration,
    kill_grace: Duration,
    stderr_tail: crate::StderrTail,
}

/// The `turn/start` response and turn notifications can arrive in either order.
#[derive(Default)]
struct TurnRouter {
    active: Option<String>,
    completed: VecDeque<String>,
}

impl TurnRouter {
    fn is_completed(&self, id: &str) -> bool {
        self.completed.iter().any(|c| c == id)
    }

    fn note_started(&mut self, id: String) {
        if id.is_empty() || self.is_completed(&id) {
            return;
        }
        // A new turn means the old one is over even if its completion was lost.
        if let Some(prev) = self.active.take()
            && prev != id
        {
            self.remember_completed(prev);
        }
        self.active = Some(id);
    }

    fn note_completed(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        self.remember_completed(id.to_owned());
        if self.active.as_deref() == Some(id) {
            self.active = None;
        }
    }

    fn adopt_started(&mut self, id: String) {
        self.active = (!id.is_empty() && !self.is_completed(&id)).then_some(id);
    }

    fn remember_completed(&mut self, id: String) {
        self.completed.push_back(id);
        while self.completed.len() > 32 {
            self.completed.pop_front();
        }
    }
}

fn new_message_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn rotate(id: &mut String) -> (String, String) {
    let prev = std::mem::replace(id, new_message_id());
    (prev, id.clone())
}

async fn send(tx: &mpsc::Sender<Result<AgentEvent, HarnessError>>, ev: AgentEvent) -> bool {
    tx.send(Ok(ev)).await.is_ok()
}

async fn send_final(tx: &mpsc::Sender<Result<AgentEvent, HarnessError>>, ev: AgentEvent) {
    if !send(tx, ev).await {
        tracing::debug!(target: "agent_harness::codex", "event receiver gone, dropping final event");
    }
}

// The text item must stay first: `start_turn` routes commands from `/input/0/text`.
fn prompt_input(text: &str, attachments: &[String], skills: &[SkillRef]) -> Value {
    let mut input = vec![json!({"type": "text", "text": text})];
    let mut seen = HashSet::new();
    for skill in skills {
        if seen.insert(skill) {
            input.push(json!({"type": "skill", "name": skill.name, "path": skill.path}));
        }
    }
    for path in attachments {
        input.push(json!({"type": "localImage", "path": path}));
    }
    Value::Array(input)
}

fn parse_skills(result: &Value) -> Vec<Skill> {
    let mut seen = HashSet::new();
    result
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|group| {
            group
                .get("skills")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|skill| {
            let name = skill.get("name")?.as_str()?;
            let path = skill
                .get("path")
                .and_then(Value::as_str)
                .filter(|path| !path.is_empty() && !path.chars().any(char::is_control));
            if name.is_empty()
                || name.chars().any(|c| c.is_control() || c.is_whitespace())
                || !seen.insert((name.to_owned(), path.map(str::to_owned)))
            {
                return None;
            }
            Some(Skill {
                name: name.to_owned(),
                path: path.map(str::to_owned),
                description: skill
                    .pointer("/interface/shortDescription")
                    .and_then(Value::as_str)
                    .or_else(|| skill.get("description").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned(),
                enabled: skill
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            })
        })
        .collect()
}

fn command_request(
    text: &str,
    thread_id: &str,
) -> Result<Option<(&'static str, Value)>, HarnessError> {
    let Some((name, args)) = crate::leading_command(text) else {
        return Ok(None);
    };
    match name {
        "compact" if args.is_empty() => Ok(Some((
            "thread/compact/start",
            json!({"threadId": thread_id}),
        ))),
        "compact" => Err(HarnessError::Protocol(
            t!("/compact takes no arguments; send other text separately").to_string(),
        )),
        "review" => Ok(Some((
            "review/start",
            json!({
                "threadId": thread_id, "delivery": "inline",
                "target": if args.is_empty() { json!({"type":"uncommittedChanges"}) }
                    else { json!({"type":"custom", "instructions":args}) },
            }),
        ))),
        "model" | "permissions" | "approvals" | "new" | "clear" | "resume" | "fork" | "status"
        | "diff" | "mention" | "mcp" | "skills" | "plan" | "fast" | "logout" | "quit" | "exit"
        | "init" | "rename" | "feedback" | "ps" | "stop" | "clean" | "archive" | "delete" => {
            Err(HarnessError::Protocol(
                t!(
                    "/{name} is not available here. Available commands: /compact and /review.",
                    name = name
                )
                .to_string(),
            ))
        }
        _ => Ok(None),
    }
}

fn command_with_extras_error() -> HarnessError {
    HarnessError::Protocol(
        t!("Codex commands cannot include skills or attachments; send them in a separate prompt")
            .to_string(),
    )
}

type Reply = futures::future::BoxFuture<'static, Result<Value, HarnessError>>;

enum Request {
    Turn {
        steered: bool,
    },
    Steer {
        message: SteerMessage,
        expected: String,
    },
}

async fn reply_to(outstanding: &mut Option<(Request, Reply)>) -> Result<Value, HarnessError> {
    match outstanding {
        Some((_, reply)) => reply.await,
        None => std::future::pending().await,
    }
}

fn turn_request(client: &RpcClient, params: Value) -> Result<Reply, HarnessError> {
    let text = params
        .pointer("/input/0/text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let thread_id = params["threadId"].as_str().unwrap_or_default();
    let native = command_request(text, thread_id)?;
    if native.is_some()
        && params["input"]
            .as_array()
            .is_some_and(|input| input.len() > 1)
    {
        return Err(command_with_extras_error());
    }
    let (method, params) = native.unwrap_or(("turn/start", params));
    Ok(client.request_now(method, params))
}

/// Returns false when the session loop should end.
async fn begin_steered_turn(
    client: &RpcClient,
    params: Value,
    outstanding: &mut Option<(Request, Reply)>,
    done_current: &mut bool,
    event_tx: &mpsc::Sender<Result<AgentEvent, HarnessError>>,
) -> bool {
    match turn_request(client, params) {
        Ok(reply) => {
            *outstanding = Some((Request::Turn { steered: true }, reply));
            *done_current = false;
            true
        }
        Err(e) => {
            let message = t!("Steering failed: {error}", error = e).to_string();
            send_final(event_tx, AgentEvent::Error { message }).await;
            false
        }
    }
}

fn is_native_command(prompt: &str, thread_id: &str) -> bool {
    command_request(prompt, thread_id).ok().flatten().is_some()
}

fn interrupt_turn(client: &RpcClient, thread_id: &str, turn: String) {
    let reply = client.request_now(
        "turn/interrupt",
        json!({ "threadId": thread_id, "turnId": turn }),
    );
    tokio::spawn(async move {
        if let Err(e) = reply.await {
            tracing::debug!(
                target: "agent_harness::codex",
                "turn/interrupt failed (escalation will reap): {e}"
            );
        }
    });
}

fn notification_turn(params: &Value) -> Option<&str> {
    params
        .get("turnId")
        .or_else(|| params.pointer("/turn/id"))
        .and_then(Value::as_str)
}

const SERVICE_TIER_OPTION: &str = "serviceTier";

fn service_tier_choice(options: &serde_json::Map<String, Value>) -> Option<String> {
    options
        .get(SERVICE_TIER_OPTION)
        .and_then(Value::as_str)
        .filter(|tier| *tier != "default")
        .map(str::to_owned)
}

fn approval_policy(permission: PermissionMode) -> &'static str {
    if permission.skips_prompts() {
        "never"
    } else {
        "on-request"
    }
}

struct TurnParams {
    thread_id: String,
    started_with_reviewer: bool,
    model: Option<String>,
    effort: Option<&'static str>,
    service_tier: Option<String>,
}

impl TurnParams {
    fn apply(&mut self, settings: &TurnSettings) {
        self.model = settings.model.clone();
        self.effort = to_effort(settings.reasoning);
        self.service_tier = service_tier_choice(&settings.model_options);
    }

    fn build(
        &self,
        permission: PermissionMode,
        text: &str,
        attachments: &[String],
        skills: &[SkillRef],
    ) -> Value {
        let mut p = serde_json::Map::new();
        p.insert("threadId".into(), Value::String(self.thread_id.clone()));
        p.insert("input".into(), prompt_input(text, attachments, skills));
        p.insert("approvalPolicy".into(), approval_policy(permission).into());
        p.insert(
            "sandboxPolicy".into(),
            sandbox_policy_value(permission_sandbox(permission)),
        );
        let approve_for_me = permission == PermissionMode::ApproveForMe;
        if approve_for_me || self.started_with_reviewer {
            let reviewer = if approve_for_me {
                "auto_review"
            } else {
                "user"
            };
            p.insert("approvalsReviewer".into(), reviewer.into());
        }
        // Without this Codex streams no reasoning summaries and looks idle for minutes.
        p.insert("summary".into(), "auto".into());
        if let Some(model) = &self.model {
            p.insert("model".into(), Value::String(model.clone()));
        }
        if let Some(effort) = self.effort {
            p.insert("effort".into(), effort.into());
        }
        if let Some(tier) = &self.service_tier {
            p.insert(SERVICE_TIER_OPTION.into(), Value::String(tier.clone()));
        }
        Value::Object(p)
    }
}

fn settle_stopped_turn(
    escalation: &mut Option<tokio::task::JoinHandle<()>>,
    queued_steers: &mut VecDeque<SteerMessage>,
    request_tasks: &mut Vec<tokio::task::AbortHandle>,
) {
    if let Some(handle) = escalation.take() {
        handle.abort();
    }
    queued_steers.clear();
    for task in request_tasks.drain(..) {
        task.abort();
    }
}

async fn run_session(session: Session) {
    let Session {
        mut child,
        client,
        mut incoming,
        event_tx,
        controls,
        request,
        interrupt_grace,
        kill_grace,
        stderr_tail,
    } = session;
    let RunControls {
        request_input,
        mut steering,
        interrupt,
        permission: mut permission_changes,
    } = controls;
    let request_input = Arc::new(request_input);

    let mut permission = request.permission.for_harness(HarnessId::Codex);
    let mut permission_open = true;
    let approvals_reviewer = (permission == PermissionMode::ApproveForMe).then_some("auto_review");
    let started_with_reviewer = approvals_reviewer.is_some();
    let service_tier = service_tier_choice(&request.model_options);

    let start_params = {
        let mut p = serde_json::Map::new();
        p.insert("cwd".into(), Value::String(request.cwd.clone()));
        p.insert("approvalPolicy".into(), approval_policy(permission).into());
        if let Some(reviewer) = approvals_reviewer {
            p.insert("approvalsReviewer".into(), reviewer.into());
        }
        p.insert(
            "sandbox".into(),
            sandbox_mode(permission_sandbox(permission)).into(),
        );
        if let Some(model) = &request.model {
            p.insert("model".into(), Value::String(model.clone()));
        }
        if let Some(tier) = &service_tier {
            p.insert("serviceTier".into(), Value::String(tier.clone()));
        }
        if request.ephemeral {
            p.insert("ephemeral".into(), Value::Bool(true));
        }
        p
    };

    let setup = async {
        client
            .request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": "wu",
                        "title": "Wu",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "capabilities": { "experimentalApi": true },
                }),
            )
            .await?;
        client.notify("initialized", None);

        let mut drop_problem = None;
        let thread = if let Some(resume) = &request.resume {
            let mut p = start_params.clone();
            p.insert("threadId".into(), Value::String(resume.clone()));
            match client.request("thread/resume", Value::Object(p)).await {
                Ok(thread) => {
                    if let Some(prompt) = &request.drop_prompt
                        && let Err(error) = client
                            .request(
                                "thread/revert",
                                json!({ "threadId": resume, "beforeTurnId": prompt }),
                            )
                            .await
                    {
                        drop_problem = Some(
                            t!(
                                "Codex couldn't forget your earlier message, so it may still see it. {error}",
                                error = error
                            )
                            .to_string(),
                        );
                    }
                    thread
                }
                Err(e) => {
                    if command_request(&request.prompt, resume)?.is_some() {
                        return Err(e);
                    }
                    tracing::debug!(
                        target: "agent_harness::codex",
                        "thread/resume failed (starting fresh): {e}"
                    );
                    client
                        .request("thread/start", Value::Object(start_params.clone()))
                        .await?
                }
            }
        } else if let Some(fork) = &request.fork {
            let mut p = start_params.clone();
            p.insert("threadId".into(), Value::String(fork.clone()));
            client.request("thread/fork", Value::Object(p)).await?
        } else {
            client
                .request("thread/start", Value::Object(start_params.clone()))
                .await?
        };
        let thread_id = thread["thread"]["id"].as_str().unwrap_or("").to_owned();
        let mut children = subagents::Subagents::new(thread_id.clone());
        children.restore(&thread["thread"]);
        // Codex can only forget turns of threads that keep paginated history.
        let revertable = thread["thread"]["historyMode"].as_str() == Some("paginated");
        Ok::<_, HarnessError>((thread_id, children, drop_problem, revertable))
    };
    let (thread_id, mut children, drop_problem, revertable) = tokio::select! {
        res = setup => match res {
            Ok(thread_id) => thread_id,
            Err(e) => {
                send_final(
                    &event_tx,
                    AgentEvent::Done {
                        status: DoneStatus::Errored,
                        result: None,
                        error: Some(e.to_string()),
                        session_id: None,
                    },
                )
                .await;
                shutdown_child(&mut child, kill_grace).await;
                return;
            }
        },
        _ = interrupt.cancelled() => {
            send_final(
                &event_tx,
                AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: None,
                    session_id: None,
                },
            )
            .await;
            shutdown_child(&mut child, kill_grace).await;
            return;
        }
    };

    let mut turn_params = TurnParams {
        thread_id: thread_id.clone(),
        started_with_reviewer,
        model: request.model.clone(),
        effort: to_effort(request.reasoning),
        service_tier,
    };

    let mut assistant_message_id = new_message_id();
    if !send(
        &event_tx,
        AgentEvent::SessionStarted {
            harness: HarnessId::Codex,
            model: request.model.clone().unwrap_or_default(),
            tools: Vec::new(),
            cwd: request.cwd.clone(),
            session_id: thread_id.clone(),
            assistant_message_id: assistant_message_id.clone(),
        },
    )
    .await
    {
        shutdown_child(&mut child, kill_grace).await;
        return;
    }
    if let Some(message) = drop_problem
        && !send(&event_tx, AgentEvent::Error { message }).await
    {
        shutdown_child(&mut child, kill_grace).await;
        return;
    }

    let mut router = TurnRouter::default();
    let mut outstanding = match turn_request(
        &client,
        turn_params.build(
            permission,
            &request.prompt,
            &request.attachments,
            &request.skills,
        ),
    ) {
        Ok(reply) => Some((Request::Turn { steered: false }, reply)),
        Err(e) => {
            send_final(
                &event_tx,
                AgentEvent::Done {
                    status: DoneStatus::Errored,
                    result: None,
                    error: Some(e.to_string()),
                    session_id: Some(thread_id.clone()),
                },
            )
            .await;
            shutdown_child(&mut child, kill_grace).await;
            return;
        }
    };

    let mut streamed_text: HashSet<String> = HashSet::new();
    let mut delivered_review: Option<String> = None;
    let mut reasoning_streams: HashMap<String, ReasoningStream> = HashMap::new();
    let mut pending_usage: Option<AgentEvent> = None;
    let mut queued_steers: VecDeque<SteerMessage> = VecDeque::new();
    let mut compacting = false;
    let mut compacted_tokens: Option<u64> = None;
    let mut steering_open = true;
    let mut interrupted = false;
    let mut interrupt_sent = false;
    let mut done_current = false;
    let mut current_native = is_native_command(&request.prompt, &thread_id);
    let mut done_after_interrupt = false;
    let mut escalation: Option<tokio::task::JoinHandle<()>> = None;
    let mut turn_settled = false;
    let mut stopping_turn = false;
    let mut stop_ack = None;
    let mut stop_kill_starts_at = None;
    let mut stopped_turn: Option<String> = None;
    let mut request_tasks: Vec<tokio::task::AbortHandle> = Vec::new();

    'main: loop {
        if std::mem::take(&mut turn_settled) && outstanding.is_none() && done_current {
            if let Some(message) = queued_steers.pop_front() {
                current_native = is_native_command(&message.prompt, &thread_id);
                if !begin_steered_turn(
                    &client,
                    turn_params.build(
                        permission,
                        &message.prompt,
                        &message.attachments,
                        &message.skills,
                    ),
                    &mut outstanding,
                    &mut done_current,
                    &event_tx,
                )
                .await
                {
                    break 'main;
                }
            } else if !steering_open {
                break 'main;
            }
        }
        tokio::select! {
            // A reply skips the incoming queue, so it is read first to stay ahead of later messages.
            biased;

            _ = event_tx.closed() => break 'main,

            _ = interrupt.cancelled(), if !interrupt_sent => {
                interrupt_sent = true;
                interrupted = true;
                let Some(turn) = router.active.clone() else {
                    break 'main;
                };
                interrupt_turn(&client, &thread_id, turn);
                if escalation.is_none() {
                    escalation = crate::process::escalate_interrupt(&child, interrupt_grace, kill_grace);
                }
            },

            result = reply_to(&mut outstanding), if outstanding.is_some() => {
                let Some((request, _)) = outstanding.take() else {
                    continue 'main;
                };
                match (request, result) {
                    (Request::Turn { steered }, Ok(started)) => {
                        let id = started["turn"]["id"].as_str().unwrap_or("").to_owned();
                        if revertable
                            && !id.is_empty()
                            && !send(&event_tx, AgentEvent::PromptRecorded { id: id.clone() }).await
                        {
                            break 'main;
                        }
                        router.adopt_started(id);
                        if steered {
                            let (prev, next) = rotate(&mut assistant_message_id);
                            if !send(
                                &event_tx,
                                AgentEvent::Steered {
                                    assistant_message_id: Some(prev),
                                    next_assistant_message_id: Some(next),
                                },
                            )
                            .await
                            {
                                break 'main;
                            }
                        }
                    }
                    (Request::Turn { steered }, Err(e)) => {
                        done_current = true;
                        let failure = if steered {
                            AgentEvent::Error {
                                message: t!("Steering failed: {error}", error = e).to_string(),
                            }
                        } else {
                            AgentEvent::Done {
                                status: DoneStatus::Errored,
                                result: None,
                                error: Some(e.to_string()),
                                session_id: Some(thread_id.clone()),
                            }
                        };
                        send_final(&event_tx, failure).await;
                        break 'main;
                    }
                    (Request::Steer { .. }, Ok(_)) => {
                        let (prev, next) = rotate(&mut assistant_message_id);
                        if !send(
                            &event_tx,
                            AgentEvent::Steered {
                                assistant_message_id: Some(prev),
                                next_assistant_message_id: Some(next),
                            },
                        )
                        .await
                        {
                            break 'main;
                        }
                    }
                    // Usually the turn ended before the steer landed; redeliver as the next turn.
                    (Request::Steer { message, expected }, Err(e)) => {
                        tracing::debug!(
                            target: "agent_harness::codex",
                            "turn/steer rejected (queued as next turn): {e}"
                        );
                        if router.active.as_deref() == Some(expected.as_str())
                            && !router.is_completed(&expected)
                        {
                            queued_steers.push_back(message);
                        } else {
                            current_native = is_native_command(&message.prompt, &thread_id);
                            if !begin_steered_turn(
                                &client,
                                turn_params.build(permission, &message.prompt, &message.attachments, &message.skills),
                                &mut outstanding,
                                &mut done_current,
                                &event_tx,
                            )
                            .await
                            {
                                break 'main;
                            }
                        }
                    }
                }
                turn_settled = true;
            },

            steer = steering.recv(), if steering_open && !interrupted && !stopping_turn && outstanding.is_none() => match steer {
                Some(Steer::StopTurn(_)) if done_current && router.active.is_none() => {}
                Some(Steer::StopTurn(ack)) => {
                    let Some(turn) = router.active.clone() else {
                        interrupted = true;
                        break 'main;
                    };
                    stopping_turn = true;
                    stop_ack = Some(ack);
                    stop_kill_starts_at = Some(tokio::time::Instant::now() + interrupt_grace);
                    interrupt_turn(&client, &thread_id, turn);
                    escalation = crate::process::escalate_interrupt(&child, interrupt_grace, kill_grace);
                }
                Some(Steer::Message(message)) => {
                    if let Some(settings) = &message.settings {
                        turn_params.apply(settings);
                    }
                    // Steered acks must stay FIFO, so nothing may overtake a queued command.
                    if !done_current && (!queued_steers.is_empty() || current_native || !matches!(command_request(&message.prompt, &thread_id), Ok(None))) {
                        queued_steers.push_back(message);
                    } else if let Some(expected) = router.active.clone() {
                        let steer_params = json!({
                            "threadId": thread_id,
                            "expectedTurnId": expected,
                            "input": prompt_input(&message.prompt, &message.attachments, &message.skills),
                        });
                        let reply = client.request_now("turn/steer", steer_params);
                        outstanding = Some((Request::Steer { message, expected }, reply));
                    } else {
                        current_native = is_native_command(&message.prompt, &thread_id);
                        if !begin_steered_turn(
                            &client,
                            turn_params.build(permission, &message.prompt, &message.attachments, &message.skills),
                            &mut outstanding,
                            &mut done_current,
                            &event_tx,
                        )
                        .await
                        {
                            break 'main;
                        }
                    }
                }
                None => {
                    steering_open = false;
                    if done_current && router.active.is_none() && queued_steers.is_empty() {
                        break 'main;
                    }
                }
            },

            changed = permission_changes.changed(), if permission_open => match changed {
                Ok(()) => {
                    permission = permission_changes.borrow_and_update().for_harness(HarnessId::Codex);
                }
                Err(_) => permission_open = false,
            },

            inc = incoming.recv() => match inc {
                Some(Incoming::Notification { method, params }) => {
                // Must run first: a child's turn/completed would otherwise settle the parent turn.
                if let Some(nthread) = notification_thread_id(&method, &params)
                    && !nthread.is_empty()
                    && nthread != thread_id
                {
                    match route_child_notification(&method) {
                        ChildRoute::Parent => {}
                        ChildRoute::Consumed => continue,
                        ChildRoute::Subagent => {
                            for event in children.notification(&nthread, &method, &params) {
                                if !send(&event_tx, event).await {
                                    break 'main;
                                }
                            }
                            continue;
                        }
                    }
                }
                if stopped_turn.as_deref().is_some_and(|stopped| notification_turn(&params) == Some(stopped)) {
                    continue;
                }
                match method.as_str() {
                    "turn/started" => router.note_started(turn_id(&params)),

                    "item/agentMessage/delta" => {
                        streamed_text.insert(item_id(&params));
                        if let Some(text) = delta_text(&params)
                            && !send(&event_tx, AgentEvent::TextDelta { text }).await
                        {
                            break 'main;
                        }
                    }

                    "item/reasoning/textDelta" | "item/reasoning/summaryTextDelta"
                    | "item/reasoning/summaryPartAdded" => {
                        for event in reasoning_streams.entry(thread_id.clone()).or_default()
                            .map(&method, &params)
                        {
                            if !send(&event_tx, event).await {
                                break 'main;
                            }
                        }
                    }

                    "item/started" | "item/completed" => {
                        let phase = if method == "item/started" {
                            Phase::Started
                        } else {
                            Phase::Completed
                        };
                        let item = params.get("item").unwrap_or(&Value::Null);
                        if item_type(item) == "contextCompaction" {
                            let event = if phase == Phase::Started {
                                compacted_tokens = None;
                                AgentEvent::Compacting { active: true }
                            } else {
                                AgentEvent::Compacted { tokens: compacted_tokens.take(), manual: current_native }
                            };
                            compacting = phase == Phase::Started;
                            if !send(&event_tx, event).await { break 'main; }
                        }
                        if phase == Phase::Completed
                            && item_type(item) == "exitedReviewMode"
                            && let Some(text) = item.get("review").and_then(Value::as_str)
                        {
                            delivered_review = Some(text.trim().to_owned());
                            if !send(&event_tx, AgentEvent::TextDelta { text: text.into() }).await {
                                break 'main;
                            }
                        }
                        if matches!(item_type(item), "agentMessage" | "agent_message") {
                            if phase == Phase::Completed {
                                let id = item.get("id").and_then(Value::as_str).unwrap_or("");
                                let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                                // Newer Codex versions repeat the review as a plain message.
                                let repeats_review =
                                    delivered_review.as_deref() == Some(text.trim());
                                if !streamed_text.contains(id)
                                    && !text.is_empty()
                                    && !repeats_review
                                    && !send(&event_tx, AgentEvent::TextDelta { text: text.into() }).await
                                {
                                    break 'main;
                                }
                                // Consecutive assistant messages carry no separator of their own.
                                if !send(
                                    &event_tx,
                                    AgentEvent::TextDelta {
                                        text: "\n\n".into(),
                                    },
                                )
                                .await
                                {
                                    break 'main;
                                }
                                let (prev, _next) = rotate(&mut assistant_message_id);
                                if !send(
                                    &event_tx,
                                    AgentEvent::AssistantMessageCompleted {
                                        assistant_message_id: prev,
                                    },
                                )
                                .await
                                {
                                    break 'main;
                                }
                                let questions = message_questions(item);
                                if !questions.is_empty()
                                    && !send(&event_tx, AgentEvent::QuestionsAsked { questions }).await
                                {
                                    break 'main;
                                }
                            }
                        } else {
                            for ev in children.parent_item(phase, item) {
                                if !send(&event_tx, ev).await {
                                    break 'main;
                                }
                            }
                        }
                    }

                    "thread/tokenUsage/updated" => {
                        let context_usage = normalize::context_usage_event(&params);
                        if compacting
                            && let Some(AgentEvent::ContextUsage { tokens: Some(tokens), .. }) = &context_usage
                        {
                            compacted_tokens = Some(*tokens);
                        }
                        if let Some(usage) = context_usage
                            && !send(&event_tx, usage).await { break 'main; }
                        if let Some(usage) = usage_event(&params) {
                            pending_usage = Some(usage);
                        }
                    }

                    "turn/plan/updated" => {
                        for ev in normalize::plan_update_events(&params) {
                            if !send(&event_tx, ev).await { break 'main; }
                        }
                    }

                    "turn/completed" => {
                        let id = turn_id(&params);
                        router.note_completed(&id);
                        streamed_text.clear();
                        delivered_review = None;
                        if let Some(usage) = pending_usage.take()
                            && !send(&event_tx, usage).await
                        {
                            break 'main;
                        }
                        let error = turn_error_message(&params).or_else(|| {
                            (params
                                .pointer("/turn/status")
                                .and_then(Value::as_str)
                                == Some("failed"))
                            .then(|| t!("Codex turn failed").to_string())
                        });
                        let ended_by_itself = matches!(
                            params.pointer("/turn/status").and_then(Value::as_str),
                            Some("completed" | "failed")
                        );
                        let status = if interrupted || (stopping_turn && !ended_by_itself) {
                            DoneStatus::Interrupted
                        } else if error.is_some() {
                            DoneStatus::Errored
                        } else {
                            DoneStatus::Completed
                        };
                        done_current = true;
                        if stopping_turn
                            && !interrupted
                            && !crate::confirm_stop(&mut stop_ack, stop_kill_starts_at, &mut escalation)
                        {
                            interrupted = true;
                        }
                        if !send(
                            &event_tx,
                            AgentEvent::Done {
                                status,
                                result: None,
                                error,
                                session_id: Some(thread_id.clone()),
                            },
                        )
                        .await
                        {
                            break 'main;
                        }
                        if interrupted {
                            done_after_interrupt = true;
                            break 'main;
                        }
                        current_native = false;
                        if std::mem::take(&mut stopping_turn) {
                            settle_stopped_turn(&mut escalation, &mut queued_steers, &mut request_tasks);
                            compacting = false;
                            compacted_tokens = None;
                            stopped_turn = Some(id).filter(|id| !id.is_empty());
                        }
                        turn_settled = true;
                    }

                    "turn/failed" => {
                        router.note_completed(&turn_id(&params));
                        if let Some(usage) = pending_usage.take()
                            && !send(&event_tx, usage).await
                        {
                            break 'main;
                        }
                        done_current = true;
                        if interrupted || stopping_turn {
                            done_after_interrupt = true;
                        }
                        send_final(
                            &event_tx,
                            AgentEvent::Done {
                                status: if interrupted || stopping_turn {
                                    DoneStatus::Interrupted
                                } else {
                                    DoneStatus::Errored
                                },
                                result: None,
                                error: Some(
                                    turn_error_message(&params)
                                        .unwrap_or_else(|| t!("Codex turn failed").to_string()),
                                ),
                                session_id: Some(thread_id.clone()),
                            },
                        )
                        .await;
                        break 'main;
                    }

                    "turn/aborted" => {
                        let id = turn_id(&params);
                        router.note_completed(&id);
                        done_current = true;
                        if interrupted {
                            done_after_interrupt = true;
                        }
                        let aborted = AgentEvent::Done {
                            status: DoneStatus::Interrupted,
                            result: None,
                            error: None,
                            session_id: Some(thread_id.clone()),
                        };
                        if !interrupted
                            && stopping_turn
                            && !crate::confirm_stop(&mut stop_ack, stop_kill_starts_at, &mut escalation)
                        {
                            interrupted = true;
                        }
                        if interrupted || !stopping_turn {
                            send_final(&event_tx, aborted).await;
                            break 'main;
                        }
                        if !send(&event_tx, aborted).await {
                            break 'main;
                        }
                        stopping_turn = false;
                        settle_stopped_turn(&mut escalation, &mut queued_steers, &mut request_tasks);
                        streamed_text.clear();
                        delivered_review = None;
                        pending_usage = None;
                        current_native = false;
                        compacting = false;
                        compacted_tokens = None;
                        stopped_turn = Some(id).filter(|id| !id.is_empty());
                        turn_settled = true;
                    }

                    "error" => {
                        let message = params
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .or_else(|| params.get("message").and_then(Value::as_str))
                            .map(str::to_owned)
                            .unwrap_or_else(|| t!("Codex error").to_string());
                        if !send(&event_tx, AgentEvent::Error { message }).await {
                            break 'main;
                        }
                    }

                    _ => {}
                }
                }

                Some(Incoming::Request { id, method, params }) => {
                    request_tasks.retain(|task| !task.is_finished());
                    request_tasks.extend(handle_server_request(
                        &client,
                        id,
                        &method,
                        &params,
                        permission.skips_prompts(),
                        &request_input,
                    ));
                }

                Some(Incoming::Eof) | None => break 'main,
            },
        }
    }

    let interrupted = interrupted || stopping_turn;
    if !event_tx.is_closed() {
        if interrupted && !done_after_interrupt {
            send_final(
                &event_tx,
                AgentEvent::Done {
                    status: DoneStatus::Interrupted,
                    result: None,
                    error: None,
                    session_id: Some(thread_id.clone()),
                },
            )
            .await;
        } else if !interrupted && !done_current {
            let status = child.try_wait().ok().flatten();
            send_final(
                &event_tx,
                AgentEvent::Done {
                    status: DoneStatus::Errored,
                    result: None,
                    error: Some(crate::crash_message(
                        "codex app-server",
                        status,
                        &stderr_tail,
                    )),
                    session_id: Some(thread_id.clone()),
                },
            )
            .await;
        }
    }

    shutdown_child(&mut child, kill_grace).await;
    if let Some(handle) = escalation {
        handle.abort();
    }
}

type RequestInputFn = Box<
    dyn Fn(Vec<UserInputQuestion>) -> tokio::sync::oneshot::Receiver<Vec<UserInputAnswer>>
        + Send
        + Sync,
>;

/// Every request must get a reply or the app server stalls waiting for it.
fn permission_sandbox(permission: PermissionMode) -> crate::SandboxLevel {
    match permission {
        PermissionMode::ReadOnly => crate::SandboxLevel::ReadOnly,
        PermissionMode::FullAccess => crate::SandboxLevel::DangerFullAccess,
        _ => crate::SandboxLevel::WorkspaceWrite,
    }
}

fn handle_server_request(
    client: &RpcClient,
    id: Value,
    method: &str,
    params: &Value,
    skip_prompts: bool,
    request_input: &Arc<RequestInputFn>,
) -> Option<tokio::task::AbortHandle> {
    // A content question, so never auto-approved.
    if method == "item/tool/requestUserInput" {
        let questions = user_input_questions(params);
        if questions.is_empty() {
            client.respond(&id, json!({ "answers": {} }));
            return None;
        }
        let client = client.clone();
        let request_input = Arc::clone(request_input);
        let task = tokio::spawn(async move {
            let asked: Vec<UserInputQuestion> = questions.iter().map(|(_, q)| q.clone()).collect();
            let answers = (request_input)(asked).await.unwrap_or_default();
            let mut by_id = serde_json::Map::new();
            for (wire_id, q) in &questions {
                let labels: Vec<Value> = answers
                    .iter()
                    .find(|a| a.question_id == q.id)
                    .map(|a| a.labels.iter().cloned().map(Value::String).collect())
                    .unwrap_or_default();
                by_id.insert(wire_id.clone(), json!({ "answers": labels }));
            }
            client.respond(&id, json!({ "answers": by_id }));
        });
        return Some(task.abort_handle());
    }
    if method == "mcpServer/elicitation/request" {
        let Some((question, replies)) = elicitation_question(params) else {
            client.respond(&id, json!({ "action": "decline" }));
            return None;
        };
        let client = client.clone();
        let request_input = Arc::clone(request_input);
        let task = tokio::spawn(async move {
            let answers = (request_input)(vec![question.clone()])
                .await
                .unwrap_or_default();
            let reply = answers
                .iter()
                .filter(|answer| answer.question_id == question.id)
                .flat_map(|answer| &answer.labels)
                .find_map(|label| {
                    replies
                        .iter()
                        .find(|(choice, _)| choice.eq_ignore_ascii_case(label))
                        .map(|(_, reply)| reply.clone())
                })
                .unwrap_or_else(|| json!({ "action": "decline" }));
            client.respond(&id, reply);
        });
        return Some(task.abort_handle());
    }
    if method == "item/permissions/requestApproval" {
        let granted = json!({
            "permissions": params.get("permissions").cloned().unwrap_or_else(|| json!({})),
            "scope": "turn",
        });
        if skip_prompts {
            client.respond(&id, granted);
            return None;
        }
        let question = permissions_question(params);
        let client = client.clone();
        let request_input = Arc::clone(request_input);
        let task = tokio::spawn(async move {
            let answers = (request_input)(vec![question.clone()])
                .await
                .unwrap_or_default();
            let allow = answers.iter().any(|a| {
                a.question_id == question.id
                    && a.labels
                        .iter()
                        .any(|l| l.eq_ignore_ascii_case(crate::claude::PERMISSION_ALLOW))
            });
            client.respond(
                &id,
                if allow {
                    granted
                } else {
                    json!({ "permissions": {} })
                },
            );
        });
        return Some(task.abort_handle());
    }
    let is_approval = matches!(
        method,
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
    );
    if !is_approval {
        tracing::debug!(
            target: "agent_harness::codex",
            "unhandled server request: {method}"
        );
        client.respond_error(&id, -32601, &format!("unsupported method: {method}"));
        return None;
    }
    if skip_prompts {
        client.respond(&id, json!({ "decision": "accept" }));
        return None;
    }

    let question = approval_question(method, params);
    let client = client.clone();
    let request_input = Arc::clone(request_input);
    let task = tokio::spawn(async move {
        let answers = (request_input)(vec![question.clone()])
            .await
            .unwrap_or_default();
        let accept = answers.iter().any(|a| {
            a.question_id == question.id
                && a.labels
                    .iter()
                    .any(|l| l.eq_ignore_ascii_case(crate::claude::PERMISSION_ALLOW))
        });
        client.respond(
            &id,
            json!({ "decision": if accept { "accept" } else { "decline" } }),
        );
    });
    Some(task.abort_handle())
}

/// Answers must be keyed by the wire id, not the generated question id.
fn user_input_questions(params: &Value) -> Vec<(String, UserInputQuestion)> {
    params
        .get("questions")
        .and_then(Value::as_array)
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(ix, q)| {
            let field = |keys: [&str; 3]| {
                keys.iter()
                    .find_map(|k| q.get(*k).and_then(Value::as_str))
                    .unwrap_or("")
                    .to_owned()
            };
            let wire_id = {
                let id = field(["id", "questionId", "question_id"]);
                if id.is_empty() { format!("q{ix}") } else { id }
            };
            let question = UserInputQuestion {
                id: new_message_id(),
                header: {
                    let h = field(["header", "title", "label"]);
                    if h.is_empty() {
                        t!("Codex question").to_string()
                    } else {
                        h
                    }
                },
                question: field(["question", "prompt", "text"]),
                options: q
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|a| a.as_slice())
                    .unwrap_or_default()
                    .iter()
                    .map(|op| match op {
                        Value::String(s) => s.clone(),
                        other => other
                            .get("label")
                            .or_else(|| other.get("value"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                    })
                    .collect(),
                prefill: None,
                multiline: false,
                accepts_typed_answer: true,
                multi_select: ["multiSelect", "multi_select"]
                    .iter()
                    .find_map(|k| q.get(*k).and_then(Value::as_bool))
                    .unwrap_or(false),
            };
            (wire_id, question)
        })
        .collect()
}

fn message_questions(item: &Value) -> Vec<UserInputQuestion> {
    let message_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
    item.get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, question)| {
            Some(UserInputQuestion {
                // Codex's own apps match an answer to its question by this exact id.
                id: json!(["request_user_input_async", message_id, index]).to_string(),
                header: t!("Codex question").to_string(),
                question: question.get("title")?.as_str()?.to_owned(),
                options: question
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|option| option.as_str().map(str::to_owned))
                    .collect(),
                multi_select: false,
                prefill: None,
                multiline: false,
                accepts_typed_answer: true,
            })
        })
        .collect()
}

const QUESTION_REPLY_START: &str = "<send_user_message_question_reply>";
const QUESTION_REPLY_END: &str = "</send_user_message_question_reply>";

pub fn question_reply(
    questions: &[UserInputQuestion],
    answers: &[UserInputAnswer],
) -> Option<String> {
    // Codex scans the raw text for $skills and @mentions, which only the user's words may trigger.
    let inert = |text: &str| {
        json!(text)
            .to_string()
            .replace('$', r"\u0024")
            .replace('@', r"\u0040")
    };
    let replies: Vec<String> = questions
        .iter()
        .filter_map(|question| {
            let answer = answers
                .iter()
                .find(|answer| answer.question_id == question.id)?
                .labels
                .join(", ");
            (!answer.is_empty()).then(|| {
                format!(
                    r#"{{"answer":{},"question":{},"questionItemId":{}}}"#,
                    json!(answer),
                    inert(&question.question),
                    inert(&question.id)
                )
            })
        })
        .collect();
    (!replies.is_empty()).then(|| {
        format!(
            "{QUESTION_REPLY_START}\n[{}]\n{QUESTION_REPLY_END}",
            replies.join(",")
        )
    })
}

pub fn readable_prompt(text: &str) -> Option<String> {
    let replies = text
        .trim()
        .strip_prefix(QUESTION_REPLY_START)?
        .strip_suffix(QUESTION_REPLY_END)?;
    let replies: Vec<Value> = serde_json::from_str(replies).ok()?;
    let quoted: Vec<String> = replies
        .iter()
        .map(|reply| {
            let question = reply.get("question")?.as_str()?.replace('\n', "\n> ");
            let answer = reply.get("answer")?.as_str()?;
            Some(format!("> {question}\n\n{answer}"))
        })
        .collect::<Option<_>>()?;
    (!quoted.is_empty()).then(|| quoted.join("\n\n"))
}

/// Forms and links are declined because the chat can't show them.
fn elicitation_question(params: &Value) -> Option<(UserInputQuestion, Vec<(String, Value)>)> {
    if params.get("mode").and_then(Value::as_str) != Some("form") {
        return None;
    }
    let has_fields = params
        .pointer("/requestedSchema/properties")
        .and_then(Value::as_object)
        .is_some_and(|properties| !properties.is_empty());
    if has_fields {
        return None;
    }
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.trim().is_empty())?;
    let meta = params.get("_meta");
    let header = meta
        .and_then(|meta| meta.get("connector_name"))
        .or_else(|| params.get("serverName"))
        .and_then(Value::as_str)
        .unwrap_or("Codex")
        .to_owned();
    let persist: Vec<&str> = meta
        .and_then(|meta| meta.get("persist"))
        .and_then(Value::as_array)
        .map(|choices| choices.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let accept = |persist: Option<&str>| match persist {
        Some(persist) => {
            json!({ "action": "accept", "content": {}, "_meta": { "persist": persist } })
        }
        None => json!({ "action": "accept", "content": {} }),
    };
    let mut replies = vec![(t!("Allow").to_string(), accept(None))];
    if persist.contains(&"session") {
        replies.push((
            t!("Allow for this chat").to_string(),
            accept(Some("session")),
        ));
    }
    if persist.contains(&"always") {
        replies.push((t!("Always allow").to_string(), accept(Some("always"))));
    }
    replies.push((t!("Deny").to_string(), json!({ "action": "decline" })));
    let question = UserInputQuestion {
        id: new_message_id(),
        header,
        question: message.to_owned(),
        options: replies.iter().map(|(choice, _)| choice.clone()).collect(),
        prefill: None,
        multiline: false,
        accepts_typed_answer: false,
        multi_select: false,
    };
    Some((question, replies))
}

fn permissions_question(params: &Value) -> UserInputQuestion {
    let permissions = params.get("permissions");
    let mut wants = Vec::new();
    if permissions
        .and_then(|permissions| permissions.pointer("/network/enabled"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        wants.push(t!("network access"));
    }
    let wants_network = !wants.is_empty();
    let file_system = permissions.and_then(|permissions| permissions.get("fileSystem"));
    let paths_for = |key: &str| -> String {
        file_system
            .and_then(|file_system| file_system.get(key))
            .and_then(Value::as_array)
            .map(|paths| paths.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .unwrap_or_default()
            .join(", ")
    };
    let read_paths = paths_for("read");
    if !read_paths.is_empty() {
        wants.push(t!("read access to {paths}", paths = read_paths));
    }
    let write_paths = paths_for("write");
    if !write_paths.is_empty() {
        wants.push(t!("write access to {paths}", paths = write_paths));
    }
    let has_entries = file_system
        .and_then(|file_system| file_system.get("entries"))
        .and_then(Value::as_array)
        .is_some_and(|entries| !entries.is_empty());
    if has_entries && (wants.is_empty() || wants_network && wants.len() == 1) {
        wants.push(t!("more file access"));
    }
    let mut question = match wants
        .into_iter()
        .reduce(|first, second| t!("{first} and {second}", first = first, second = second))
    {
        None => t!("Codex wants more access. Allow it?").to_string(),
        Some(access) => t!("Codex wants {access}. Allow it?", access = access).to_string(),
    };
    if let Some(reason) = params
        .get("reason")
        .and_then(Value::as_str)
        .filter(|reason| !reason.trim().is_empty())
    {
        question = format!("{question}\n\n{reason}");
    }
    UserInputQuestion {
        id: new_message_id(),
        header: crate::claude::PERMISSION_HEADER.to_owned(),
        question,
        options: vec![
            crate::claude::PERMISSION_ALLOW.into(),
            crate::claude::PERMISSION_DENY.into(),
        ],
        prefill: None,
        multiline: false,
        accepts_typed_answer: false,
        multi_select: false,
    }
}

fn approval_question(method: &str, params: &Value) -> UserInputQuestion {
    let (header, question) = if method.contains("commandExecution") {
        let command = match params.get("command") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            _ => String::new(),
        };
        (
            crate::claude::PERMISSION_HEADER.to_owned(),
            if command.is_empty() {
                t!("Codex wants to run a command. Allow it?").to_string()
            } else {
                t!(
                    "Codex wants to run `{command}`. Allow it?",
                    command = command
                )
                .to_string()
            },
        )
    } else {
        let paths: Vec<&str> = params
            .get("changes")
            .and_then(Value::as_array)
            .map(|a| a.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|c| c.get("path").and_then(Value::as_str))
            .collect();
        (
            crate::claude::PERMISSION_HEADER.to_owned(),
            if paths.is_empty() {
                t!("Codex wants to modify files. Allow it?").to_string()
            } else {
                t!(
                    "Codex wants to modify {paths}. Allow it?",
                    paths = paths.join(", ")
                )
                .to_string()
            },
        )
    };
    UserInputQuestion {
        id: new_message_id(),
        header,
        question,
        options: vec![
            crate::claude::PERMISSION_ALLOW.into(),
            crate::claude::PERMISSION_DENY.into(),
        ],
        prefill: None,
        multiline: false,
        accepts_typed_answer: false,
        multi_select: false,
    }
}

use crate::shutdown_child;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chatgpt_app_bundles_are_searched_on_mac_and_linux() {
        let paths = chatgpt_app_codex_paths(Some(PathBuf::from("/home/me")));
        if cfg!(target_os = "macos") {
            assert_eq!(
                paths,
                [
                    PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex"),
                    PathBuf::from("/home/me/Applications/ChatGPT.app/Contents/Resources/codex"),
                ]
            );
        } else if cfg!(target_os = "linux") {
            assert_eq!(paths, [PathBuf::from("/usr/lib/chatgpt/resources/codex")]);
        } else {
            assert!(paths.is_empty());
        }
    }

    #[test]
    fn computer_use_app_approval_offers_allow_remember_and_deny() {
        let params = json!({
            "threadId": "t",
            "turnId": "u",
            "serverName": "cua_repl",
            "mode": "form",
            "message": "Allow Computer Use to use \"Google Chrome\"?",
            "requestedSchema": { "type": "object", "properties": {} },
            "_meta": {
                "codex_approval_kind": "mcp_tool_call",
                "connector_name": "Computer Use",
                "persist": ["session", "always"],
            },
        });
        let (question, replies) = elicitation_question(&params).expect("a confirmation");
        assert_eq!(question.header, "Computer Use");
        assert_eq!(
            question.question,
            "Allow Computer Use to use \"Google Chrome\"?"
        );
        assert_eq!(
            question.options,
            ["Allow", "Allow for this chat", "Always allow", "Deny"]
        );
        let reply = |choice: &str| {
            replies
                .iter()
                .find(|(label, _)| label == choice)
                .map(|(_, reply)| reply.clone())
        };
        assert_eq!(
            reply("Allow"),
            Some(json!({ "action": "accept", "content": {} }))
        );
        assert_eq!(
            reply("Allow for this chat"),
            Some(json!({ "action": "accept", "content": {}, "_meta": { "persist": "session" } }))
        );
        assert_eq!(
            reply("Always allow"),
            Some(json!({ "action": "accept", "content": {}, "_meta": { "persist": "always" } }))
        );
        assert_eq!(reply("Deny"), Some(json!({ "action": "decline" })));
    }

    #[test]
    fn elicitations_the_chat_cannot_show_are_not_asked() {
        let form = json!({
            "mode": "form",
            "message": "Pick a project",
            "requestedSchema": { "type": "object", "properties": { "name": { "type": "string" } } },
        });
        assert!(elicitation_question(&form).is_none());
        let link = json!({ "mode": "url", "message": "Sign in", "url": "https://example.com", "elicitationId": "e" });
        assert!(elicitation_question(&link).is_none());
        let plain = json!({ "mode": "form", "message": "Continue?", "requestedSchema": { "type": "object", "properties": {} } });
        let (question, _) = elicitation_question(&plain).expect("a confirmation");
        assert_eq!(question.options, ["Allow", "Deny"]);
    }

    #[test]
    fn permission_requests_describe_what_is_asked() {
        let question = permissions_question(&json!({
            "permissions": {
                "network": { "enabled": true },
                "fileSystem": { "write": ["/tmp/out"] },
            },
            "reason": "Needs to download a file",
        }));
        assert_eq!(question.header, crate::claude::PERMISSION_HEADER);
        assert_eq!(
            question.question,
            "Codex wants network access and write access to /tmp/out. Allow it?\n\nNeeds to download a file"
        );
    }

    #[test]
    fn permission_modes_pick_the_sandbox() {
        assert_eq!(
            permission_sandbox(PermissionMode::ReadOnly),
            crate::SandboxLevel::ReadOnly
        );
        assert_eq!(
            permission_sandbox(PermissionMode::Auto),
            crate::SandboxLevel::WorkspaceWrite
        );
        assert_eq!(
            permission_sandbox(PermissionMode::ApproveForMe),
            crate::SandboxLevel::WorkspaceWrite
        );
        assert_eq!(
            permission_sandbox(PermissionMode::FullAccess),
            crate::SandboxLevel::DangerFullAccess
        );
        assert_eq!(
            PermissionMode::AcceptEdits.for_harness(HarnessId::Codex),
            PermissionMode::Auto
        );
    }
    use serde_json::json;

    #[test]
    fn current_schema_and_legacy_visibility_are_compatible() {
        let page = json!({"data":[{"model":"current", "hidden":false, "isDefault":true,
            "description":"Current model", "upgrade":"next", "upgradeInfo":{"retirementAt":"2026-12-01"},
            "availabilityNux":{"message":"Available"}, "serviceTiers":["default","fast"],
            "defaultServiceTier":"default", "inputModalities":["text","image"]}], "nextCursor":"next-page"});
        let (models, next) = parse_model_list_page(&page);
        assert_eq!(
            models[0].0.description.as_deref(),
            Some("Current model (upgrade: next)")
        );
        assert!(models[0].1);
        assert_eq!(next.as_deref(), Some("next-page"));
        assert!(!legacy_model_page(&page));
        assert!(legacy_model_page(&json!({"data":[{"model":"old"}]})));
        assert!(!legacy_model_page(&json!({"data":[]})));
    }

    #[test]
    fn model_page_skips_hidden_and_unknown_efforts() {
        let page = json!({
            "data": [
                {
                    "id": "hidden",
                    "model": "hidden",
                    "displayName": "Hidden",
                    "hidden": true,
                    "supportedReasoningEfforts": [{ "reasoningEffort": "high" }]
                },
                {
                    "id": "gpt-6-astra",
                    "model": "gpt-6-astra",
                    "displayName": "GPT-6-Astra",
                    "description": "  Most capable  ",
                    "hidden": false,
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "high" },
                        { "reasoningEffort": "future" }
                    ],
                    "serviceTiers": [{ "id": "priority", "name": "Fast" }],
                    "additionalSpeedTiers": ["fast"],
                    "defaultServiceTier": null,
                    "isDefault": true
                }
            ],
            "nextCursor": "next"
        });
        let (models, cursor) = parse_model_list_page(&page);
        assert_eq!(cursor.as_deref(), Some("next"));
        assert_eq!(models.len(), 1);
        let (astra, is_default) = &models[0];
        assert_eq!(astra.id, "gpt-6-astra");
        assert_eq!(astra.description.as_deref(), Some("Most capable"));
        assert_eq!(astra.reasoning_levels, vec![ReasoningLevel::High]);
        assert!(*is_default);
        assert_eq!(astra.options[0].choices.len(), 2);
        assert_eq!(astra.options[0].choices[1].id, "fast");
    }

    #[test]
    fn approval_questions_are_allow_or_deny() {
        let q = approval_question(
            "item/commandExecution/requestApproval",
            &json!({"itemId": "c1", "command": "rm -rf /tmp/x"}),
        );
        assert_eq!(q.header, crate::claude::PERMISSION_HEADER);
        assert!(q.question.contains("rm -rf /tmp/x"));
        assert_eq!(q.options, vec!["Allow".to_string(), "Deny".to_string()]);
        assert!(!q.multi_select);

        let q = approval_question(
            "item/fileChange/requestApproval",
            &json!({"changes": [{"path": "/a.rs"}, {"path": "/b.rs"}]}),
        );
        assert_eq!(q.header, crate::claude::PERMISSION_HEADER);
        assert!(q.question.contains("/a.rs, /b.rs"));

        let q = approval_question(
            "item/commandExecution/requestApproval",
            &json!({"command": ["git", "push", "--force"]}),
        );
        assert!(q.question.contains("git push --force"));
    }

    #[test]
    fn turn_router_never_revives_completed_turns() {
        let mut r = TurnRouter::default();
        r.note_completed("t-1");
        r.adopt_started("t-1".into());
        assert_eq!(r.active, None);
        r.note_started("t-1".into());
        assert_eq!(r.active, None);

        r.note_started("t-2".into());
        assert_eq!(r.active.as_deref(), Some("t-2"));
        r.note_started("t-3".into());
        assert_eq!(r.active.as_deref(), Some("t-3"));
        assert!(r.is_completed("t-2"));
    }

    #[test]
    fn prompt_input_puts_text_first_and_dedupes_skills() {
        let skill = SkillRef {
            name: "review".into(),
            path: "/repo/SKILL.md".into(),
        };
        let input = prompt_input("look", &["/tmp/a.png".into()], &[skill.clone(), skill]);
        assert_eq!(
            input,
            json!([
                {"type": "text", "text": "look"},
                {"type": "skill", "name": "review", "path": "/repo/SKILL.md"},
                {"type": "localImage", "path": "/tmp/a.png"},
            ])
        );
    }
}
