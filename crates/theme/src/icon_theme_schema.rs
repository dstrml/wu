#![allow(missing_docs)]

use gpui::SharedString;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

use crate::AppearanceContent;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(from = "IconThemeFamilySource")]
pub struct IconThemeFamilyContent {
    pub name: String,
    pub author: String,
    pub themes: Vec<IconThemeContent>,
}

#[derive(Deserialize, JsonSchema)]
struct IconThemeFamilySource {
    name: String,
    author: String,
    #[serde(default)]
    file_stems_by_icon: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    file_suffixes_by_icon: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    file_icons: HashMap<String, IconDefinitionContent>,
    #[serde(default)]
    directory_aliases: BTreeMap<String, Vec<String>>,
    themes: Vec<IconThemeContent>,
}

impl From<IconThemeFamilySource> for IconThemeFamilyContent {
    fn from(mut source: IconThemeFamilySource) -> Self {
        for theme in &mut source.themes {
            for (groups, entries) in [
                (&source.file_stems_by_icon, &mut theme.file_stems),
                (&source.file_suffixes_by_icon, &mut theme.file_suffixes),
            ] {
                for (icon, names) in groups {
                    for name in names {
                        entries.entry(name.clone()).or_insert_with(|| icon.clone());
                    }
                }
            }
            for (name, icon) in &source.file_icons {
                theme
                    .file_icons
                    .entry(name.clone())
                    .or_insert_with(|| icon.clone());
            }
            let directories: Vec<_> = source
                .directory_aliases
                .iter()
                .filter_map(|(target, aliases)| {
                    theme
                        .named_directory_icons
                        .get(target)
                        .cloned()
                        .map(|icon| (aliases, icon))
                })
                .collect();
            for (aliases, icon) in directories {
                for alias in aliases {
                    theme
                        .named_directory_icons
                        .entry(alias.clone())
                        .or_insert_with(|| icon.clone());
                }
            }
        }
        Self {
            name: source.name,
            author: source.author,
            themes: source.themes,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IconThemeContent {
    pub name: String,
    pub appearance: AppearanceContent,
    #[serde(default)]
    pub directory_icons: DirectoryIconsContent,
    #[serde(default)]
    pub named_directory_icons: HashMap<String, DirectoryIconsContent>,
    #[serde(default)]
    pub chevron_icons: ChevronIconsContent,
    #[serde(default)]
    pub file_stems: HashMap<String, String>,
    #[serde(default)]
    pub file_suffixes: HashMap<String, String>,
    #[serde(default)]
    pub file_icons: HashMap<String, IconDefinitionContent>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DirectoryIconsContent {
    pub collapsed: Option<SharedString>,
    pub expanded: Option<SharedString>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChevronIconsContent {
    pub collapsed: Option<SharedString>,
    pub expanded: Option<SharedString>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IconDefinitionContent {
    pub path: SharedString,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn family_icon_mappings_preserve_theme_overrides() -> anyhow::Result<()> {
        let family: IconThemeFamilyContent = serde_json::from_value(json!({
            "name": "Test", "author": "Test",
            "file_stems_by_icon": { "config": ["Config", "CONFIG"] },
            "file_suffixes_by_icon": { "rust": ["rs"] },
            "file_icons": { "rust": { "path": "rust.svg" } },
            "directory_aliases": { "src": ["Src", "SRC"] },
            "themes": [{
                "name": "Light", "appearance": "light",
                "file_stems": { "Config": "custom" },
                "file_icons": { "rust": { "path": "light.svg" } },
                "named_directory_icons": {
                    "src": { "collapsed": "folder.svg" },
                    "Src": { "collapsed": "custom.svg" }
                }
            }]
        }))?;
        let expanded = serde_json::to_value(family)?;
        let theme = &expanded["themes"][0];
        assert_eq!(
            theme["file_stems"],
            json!({"Config": "custom", "CONFIG": "config"})
        );
        assert_eq!(theme["file_suffixes"], json!({"rs": "rust"}));
        assert_eq!(theme["file_icons"]["rust"]["path"], "light.svg");
        assert_eq!(
            theme["named_directory_icons"]["Src"]["collapsed"],
            "custom.svg"
        );
        assert_eq!(
            theme["named_directory_icons"]["SRC"]["collapsed"],
            "folder.svg"
        );
        Ok(())
    }
}
