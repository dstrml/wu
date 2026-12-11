use agent_harness::{PermissionMode, ReasoningLevel};
use gpui::{App, Pixels, SharedString};
use settings::{
    AgentChatAgent, AgentChatDefaultEffort, AgentChatWhileWorking, AntigravityPermissionDefault,
    ClaudeCodePermissionDefault, CodexPermissionDefault, ContextTokens, DockSide, IntoGpui as _,
    OpencodePermissionDefault, RegisterSetting, Settings,
};
pub use settings::{AgentChatModelPickerLayout, AgentChatSendKey};
use theme_settings::ThemeSettings;

use crate::AgentKind;

#[derive(Clone, Debug, RegisterSetting)]
pub struct AgentChatSettings {
    pub enabled: bool,
    pub dock: DockSide,
    pub chat_panel_dock: DockSide,
    pub send_with: AgentChatSendKey,
    pub compact_transcript: bool,
    pub model_picker: AgentChatModelPickerLayout,
    pub font_family: Option<SharedString>,
    pub font_size: Option<Pixels>,
    pub dictation: bool,
    pub sound_when_done: bool,
    pub sound_when_needs_input: bool,
    pub sound_on_error: bool,
    pub notifications: bool,
    pub notify_only_in_background: bool,
    pub auto_compact_tokens: Option<u64>,
    pub default_effort: Option<ReasoningLevel>,
    default_permissions: [(AgentKind, PermissionMode); 4],
    agents: Vec<AgentKind>,
    pub steer_while_working: bool,
    pub confirm_quit_while_working: bool,
    pub prevent_idle_sleep: bool,
    pub claude_in_chrome: bool,
    pub commit_message: CommitMessageSettings,
}

#[derive(Clone, Debug, Default)]
pub struct CommitMessageSettings {
    pub agent: Option<AgentKind>,
    pub model: Option<String>,
    pub instructions: Option<String>,
}

impl AgentChatSettings {
    pub fn default_permission(&self, kind: AgentKind) -> PermissionMode {
        self.default_permissions
            .iter()
            .find(|(agent, _)| *agent == kind)
            .map_or(PermissionMode::Auto, |(_, mode)| *mode)
    }

    pub fn agents(&self) -> &[AgentKind] {
        &self.agents
    }

    pub(crate) fn font_scale(&self, cx: &App) -> f32 {
        // Measured against the UI font size setting, not the zoomed one, because a chat with its
        // own font size doesn't follow UI zoom.
        self.font_size.map_or(1., |font_size| {
            font_size / ThemeSettings::get_global(cx).ui_font_size_settings()
        })
    }
}

impl Settings for AgentChatSettings {
    fn from_settings(content: &settings::SettingsContent) -> Self {
        let content = content.agent_chat.clone().unwrap_or_default();
        let permission = content.default_permission.clone().unwrap_or_default();
        let shown = content.agents.clone().unwrap_or_default();
        let mut agents: Vec<AgentKind> = [
            (AgentKind::Claude, shown.claude_code),
            (AgentKind::Codex, shown.codex),
            (AgentKind::Opencode, shown.opencode),
            (AgentKind::Antigravity, shown.antigravity),
        ]
        .into_iter()
        .filter(|(_, shown)| shown.unwrap_or(true))
        .map(|(kind, _)| kind)
        .collect();
        if agents.is_empty() {
            agents = AgentKind::ALL.to_vec();
        }
        Self {
            enabled: content.enabled.unwrap_or(true),
            dock: content.dock.unwrap_or(DockSide::Left),
            chat_panel_dock: content.chat_panel_dock.unwrap_or(DockSide::Right),
            send_with: content.send_with.unwrap_or_default(),
            compact_transcript: content.compact_transcript.unwrap_or(false),
            model_picker: content.model_picker.unwrap_or_default(),
            font_family: content
                .font_family
                .filter(|family| !family.0.trim().is_empty())
                .map(|family| family.into_gpui()),
            font_size: content
                .font_size
                .map(|size| theme_settings::clamp_font_size(size.into_gpui())),
            dictation: content.dictation.unwrap_or(true),
            sound_when_done: content.sound_when_done.unwrap_or(true),
            sound_when_needs_input: content.sound_when_needs_input.unwrap_or(true),
            sound_on_error: content.sound_on_error.unwrap_or(true),
            notifications: content.notifications.unwrap_or(false),
            notify_only_in_background: content.notify_only_in_background.unwrap_or(true),
            auto_compact_tokens: content.auto_compact.unwrap_or(false).then(|| {
                content
                    .auto_compact_limit
                    .unwrap_or(ContextTokens(200_000))
                    .clamped()
            }),
            default_effort: effort(content.default_effort.unwrap_or_default()),
            default_permissions: [
                (
                    AgentKind::Claude,
                    claude_permission(permission.claude_code.unwrap_or_default()),
                ),
                (
                    AgentKind::Codex,
                    codex_permission(permission.codex.unwrap_or_default()),
                ),
                (
                    AgentKind::Opencode,
                    opencode_permission(permission.opencode.unwrap_or_default()),
                ),
                (
                    AgentKind::Antigravity,
                    antigravity_permission(permission.antigravity.unwrap_or_default()),
                ),
            ],
            agents,
            steer_while_working: content.while_working.unwrap_or_default()
                == AgentChatWhileWorking::Steer,
            confirm_quit_while_working: content.confirm_quit_while_working.unwrap_or(true),
            prevent_idle_sleep: content.prevent_idle_sleep.unwrap_or(true),
            claude_in_chrome: content.claude_in_chrome.unwrap_or(true),
            commit_message: {
                let commit_message = content.commit_message.unwrap_or_default();
                CommitMessageSettings {
                    agent: commit_message.agent.and_then(AgentKind::from_setting),
                    model: commit_message
                        .model
                        .filter(|model| !model.trim().is_empty()),
                    instructions: commit_message
                        .instructions
                        .filter(|instructions| !instructions.trim().is_empty()),
                }
            },
        }
    }
}

fn effort(effort: AgentChatDefaultEffort) -> Option<ReasoningLevel> {
    match effort {
        AgentChatDefaultEffort::LastUsed => None,
        AgentChatDefaultEffort::Minimal => Some(ReasoningLevel::Minimal),
        AgentChatDefaultEffort::Low => Some(ReasoningLevel::Low),
        AgentChatDefaultEffort::Medium => Some(ReasoningLevel::Medium),
        AgentChatDefaultEffort::High => Some(ReasoningLevel::High),
        AgentChatDefaultEffort::XHigh => Some(ReasoningLevel::XHigh),
        AgentChatDefaultEffort::Max => Some(ReasoningLevel::Max),
    }
}

fn claude_permission(mode: ClaudeCodePermissionDefault) -> PermissionMode {
    match mode {
        ClaudeCodePermissionDefault::Ask => PermissionMode::Ask,
        ClaudeCodePermissionDefault::AcceptEdits => PermissionMode::AcceptEdits,
        ClaudeCodePermissionDefault::Auto => PermissionMode::Auto,
        ClaudeCodePermissionDefault::DontAsk => PermissionMode::DontAsk,
        ClaudeCodePermissionDefault::Bypass => PermissionMode::FullAccess,
    }
}

fn codex_permission(mode: CodexPermissionDefault) -> PermissionMode {
    match mode {
        CodexPermissionDefault::ReadOnly => PermissionMode::ReadOnly,
        CodexPermissionDefault::Auto => PermissionMode::Auto,
        CodexPermissionDefault::ApproveForMe => PermissionMode::ApproveForMe,
        CodexPermissionDefault::FullAccess => PermissionMode::FullAccess,
    }
}

fn opencode_permission(mode: OpencodePermissionDefault) -> PermissionMode {
    match mode {
        OpencodePermissionDefault::Ask => PermissionMode::Ask,
        OpencodePermissionDefault::AcceptEdits => PermissionMode::AcceptEdits,
        OpencodePermissionDefault::Auto => PermissionMode::Auto,
        OpencodePermissionDefault::FullAccess => PermissionMode::FullAccess,
    }
}

fn antigravity_permission(mode: AntigravityPermissionDefault) -> PermissionMode {
    match mode {
        AntigravityPermissionDefault::Ask => PermissionMode::Ask,
        AntigravityPermissionDefault::AcceptEdits => PermissionMode::AcceptEdits,
        AntigravityPermissionDefault::Auto => PermissionMode::Auto,
        AntigravityPermissionDefault::FullAccess => PermissionMode::FullAccess,
    }
}

impl AgentKind {
    pub(crate) fn from_setting(agent: AgentChatAgent) -> Option<Self> {
        match agent {
            AgentChatAgent::Automatic => None,
            AgentChatAgent::ClaudeCode => Some(AgentKind::Claude),
            AgentChatAgent::Codex => Some(AgentKind::Codex),
            AgentChatAgent::Opencode => Some(AgentKind::Opencode),
            AgentChatAgent::Antigravity => Some(AgentKind::Antigravity),
        }
    }

    pub(crate) fn to_setting(self) -> AgentChatAgent {
        match self {
            AgentKind::Claude => AgentChatAgent::ClaudeCode,
            AgentKind::Codex => AgentChatAgent::Codex,
            AgentKind::Opencode => AgentChatAgent::Opencode,
            AgentKind::Antigravity => AgentChatAgent::Antigravity,
        }
    }
}
