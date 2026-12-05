use super::{latest, since_v0_1_0, since_v0_6_0};
use crate::wasm_host::WasmState;
use anyhow::Result;
use extension::WorktreeDelegate;
use gpui::BackgroundExecutor;
use semver::Version;
use std::sync::{Arc, OnceLock};
use wasmtime::component::{Linker, Resource};

pub const MIN_VERSION: Version = Version::new(0, 0, 6);

wasmtime::component::bindgen!({
    imports: {
        default: async | trappable,
    },
    exports: {
        default: async,
    },
    path: "../extension_api/wit/since_v0.0.6",
    with: {
        "worktree": ExtensionWorktree,
        "zed:extension/github": since_v0_6_0::zed::extension::github,
        "zed:extension/lsp": since_v0_1_0::zed::extension::lsp,
        "zed:extension/nodejs": latest::zed::extension::nodejs,
        "zed:extension/platform": since_v0_6_0::zed::extension::platform,
    },
});

pub type ExtensionWorktree = Arc<dyn WorktreeDelegate>;

extension_linker!();

convert_command!();

impl From<SettingsLocation> for latest::SettingsLocation {
    fn from(value: SettingsLocation) -> Self {
        Self {
            worktree_id: value.worktree_id,
            // Passing the path here causes project settings reads to fail,
            // since the extension passes the absolute path to the worktree,
            // not a relative one like the settings API expects.
            //
            // This has been fixed in the API itself as of v0.2.0. Align the behavior
            // here so that older extensions can also read project settings.
            path: String::new(),
        }
    }
}

convert_installation_status!();

convert_downloaded_file_type!();

impl From<Range> for latest::Range {
    fn from(value: Range) -> Self {
        Self {
            start: value.start,
            end: value.end,
        }
    }
}

impl From<CodeLabelSpan> for latest::CodeLabelSpan {
    fn from(value: CodeLabelSpan) -> Self {
        match value {
            CodeLabelSpan::CodeRange(range) => Self::CodeRange(range.into()),
            CodeLabelSpan::Literal(literal) => Self::Literal(literal.into()),
        }
    }
}

convert_label_literal!();

impl From<CodeLabel> for latest::CodeLabel {
    fn from(value: CodeLabel) -> Self {
        Self {
            code: value.code,
            spans: value.spans.into_iter().map(Into::into).collect(),
            filter_range: value.filter_range.into(),
        }
    }
}

forward_worktree!();

forward_extension_imports!();
