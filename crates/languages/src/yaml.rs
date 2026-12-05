use anyhow::Result;
use async_trait::async_trait;
use gpui::AsyncApp;
use language::{LspAdapter, LspAdapterDelegate, Toolchain, language_settings::AllLanguageSettings};
use lsp::{LanguageServerName, Uri};
use node_runtime::NodeRuntime;
use project::lsp_store::language_server_settings;
use serde_json::Value;
use settings::{Settings, SettingsLocation};
use std::sync::Arc;
use util::{merge_json_value_into, rel_path::RelPath};

const SERVER_PATH: &str = "node_modules/yaml-language-server/bin/yaml-language-server";

pub(crate) struct Yaml;
pub(crate) type YamlLspAdapter = crate::npm::NpmLspAdapter<Yaml>;

impl YamlLspAdapter {
    const SERVER_NAME: LanguageServerName = LanguageServerName::new_static("yaml-language-server");
    pub fn new(node: NodeRuntime) -> Self {
        Self {
            node,
            configuration: Yaml,
            server: &crate::npm::NpmServer {
                package: "yaml-language-server",
                executable: "yaml-language-server",
                script: SERVER_PATH,
            },
        }
    }
}

#[async_trait(?Send)]
impl LspAdapter for YamlLspAdapter {
    fn name(&self) -> LanguageServerName {
        Self::SERVER_NAME
    }

    async fn workspace_configuration(
        self: Arc<Self>,
        delegate: &Arc<dyn LspAdapterDelegate>,
        _: Option<Toolchain>,
        _: Option<Uri>,
        cx: &mut AsyncApp,
    ) -> Result<Value> {
        let location = SettingsLocation {
            worktree_id: delegate.worktree_id(),
            path: RelPath::empty(),
        };

        let tab_size = cx.update(|cx| {
            AllLanguageSettings::get(Some(location), cx)
                .language(Some(location), Some(&"YAML".into()), cx)
                .tab_size
        });

        let mut options = serde_json::json!({
            "[yaml]": {"editor.tabSize": tab_size},
            "yaml": {"format": {"enable": true}}
        });

        let project_options = cx.update(|cx| {
            language_server_settings(delegate.as_ref(), &Self::SERVER_NAME, cx)
                .and_then(|s| worktree_root(delegate, s.settings.clone()))
        });
        if let Some(override_options) = project_options {
            merge_json_value_into(override_options, &mut options);
        }
        Ok(options)
    }
}

fn worktree_root(delegate: &Arc<dyn LspAdapterDelegate>, settings: Option<Value>) -> Option<Value> {
    let Some(Value::Object(mut settings_map)) = settings else {
        return settings;
    };

    let Some(Value::Object(yaml_config)) = settings_map.get_mut("yaml") else {
        return Some(Value::Object(settings_map));
    };

    let Some(Value::Object(schemas)) = yaml_config.remove("schemas") else {
        return Some(Value::Object(settings_map));
    };

    let schemas = schemas
        .into_iter()
        .map(|(url, v)| {
            if !url.starts_with(".") && !url.starts_with("~") {
                (url, v)
            } else {
                let resolved_url = delegate
                    .resolve_relative_path(url.into())
                    .to_string_lossy()
                    .into_owned();
                (resolved_url, v)
            }
        })
        .collect::<serde_json::Map<String, Value>>();

    yaml_config.insert("schemas".into(), Value::Object(schemas));
    Some(Value::Object(settings_map))
}
