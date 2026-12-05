use std::{cell::RefCell, num::NonZeroU32};

use crate::{
    ClosePosition, ItemSettingsContent, VsCodeSettingsSource, default_settings,
    settings_content::LanguageSettingsContent, test_settings,
};

use super::*;
use collections::BTreeSet;
use fs::FakeFs;
use unindent::Unindent;
use util::rel_path::rel_path;

#[derive(Debug, PartialEq)]
struct AutoUpdateSetting {
    auto_update: bool,
}

impl Settings for AutoUpdateSetting {
    fn from_settings(content: &SettingsContent) -> Self {
        AutoUpdateSetting {
            auto_update: content.auto_update.unwrap(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct ItemSettings {
    close_position: ClosePosition,
    git_status: bool,
}

impl Settings for ItemSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let content = content.tabs.clone().unwrap();
        ItemSettings {
            close_position: content.close_position.unwrap(),
            git_status: content.git_status.unwrap(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct DefaultLanguageSettings {
    tab_size: NonZeroU32,
    preferred_line_length: u32,
}

impl Settings for DefaultLanguageSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let content = &content.project.all_languages.defaults;
        DefaultLanguageSettings {
            tab_size: content.tab_size.unwrap(),
            preferred_line_length: content.preferred_line_length.unwrap(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct ThemeSettings {
    buffer_font_family: FontFamilyName,
    buffer_font_fallbacks: Vec<FontFamilyName>,
}

impl Settings for ThemeSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let content = content.theme.clone();
        ThemeSettings {
            buffer_font_family: content.buffer_font_family.unwrap(),
            buffer_font_fallbacks: content.buffer_font_fallbacks.unwrap(),
        }
    }
}

#[gpui::test]
async fn test_update_settings_file_updates_store_before_watcher(cx: &mut gpui::TestAppContext) {
    let fs = FakeFs::new(cx.background_executor.clone());
    fs.create_dir(paths::settings_file().parent().unwrap())
        .await
        .unwrap();
    fs.insert_file(
        paths::settings_file(),
        r#"{ "tabs": { "close_position": "right" } }"#.as_bytes().to_vec(),
    )
    .await;
    fs.pause_events();
    cx.run_until_parked();

    let success = SettingsParseResult {
        parse_status: ParseStatus::Success,
    };
    let parse_results = Rc::new(RefCell::new(Vec::new()));

    cx.update(|cx| {
        let mut store = SettingsStore::new(cx, &default_settings());
        store.register_setting::<ItemSettings>();
        store.watch_settings_files(fs.clone(), cx, {
            let parse_results = parse_results.clone();
            move |_, result, _| {
                parse_results.borrow_mut().push(result);
            }
        });
        cx.set_global(store);
    });

    // Calling watch_settings_files loads user and global settings.
    assert_eq!(
        parse_results.borrow().as_slice(),
        &[success.clone(), success.clone()]
    );
    cx.update(|cx| {
        assert_eq!(
            cx.global::<SettingsStore>()
                .get::<ItemSettings>(None)
                .close_position,
            ClosePosition::Right
        );
    });

    // Updating the settings file returns a channel that resolves once the settings are loaded.
    let rx = cx.update(|cx| {
        cx.global::<SettingsStore>()
            .update_settings_file_with_completion(fs.clone(), move |settings, _| {
                settings.tabs.get_or_insert_default().close_position = Some(ClosePosition::Left);
            })
    });
    assert!(rx.await.unwrap().is_ok());
    assert_eq!(
        parse_results.borrow().as_slice(),
        &[success.clone(), success.clone()]
    );
    cx.update(|cx| {
        assert_eq!(
            cx.global::<SettingsStore>()
                .get::<ItemSettings>(None)
                .close_position,
            ClosePosition::Left
        );
    });

    // When the FS event occurs, the settings are recognized as unchanged.
    fs.flush_events(100);
    cx.run_until_parked();
    assert_eq!(
        parse_results.borrow().as_slice(),
        &[
            success.clone(),
            success.clone(),
            SettingsParseResult {
                parse_status: ParseStatus::Unchanged,
            }
        ]
    );
}

#[gpui::test]
fn test_default_settings_release_channel_overrides(cx: &mut App) {
    // The test deals with overrides and should ignore the other set-ups (Preview and Stable runs)
    if *release_channel::RELEASE_CHANNEL != release_channel::ReleaseChannel::Dev {
        return;
    }

    let mut defaults: serde_json::Value =
        crate::parse_json_with_comments(&default_settings()).unwrap();
    let root = defaults
        .as_object_mut()
        .expect("default settings must be a JSON object");
    root.insert("dev".into(), serde_json::json!({ "auto_update": false }));
    root.insert("stable".into(), serde_json::json!({ "auto_update": true }));
    let defaults_with_overrides = serde_json::to_string(&defaults).unwrap();

    let mut store = SettingsStore::new(cx, &defaults_with_overrides);
    store.register_setting::<AutoUpdateSetting>();

    assert_eq!(
        store.get::<AutoUpdateSetting>(None),
        &AutoUpdateSetting { auto_update: false },
        "dev override from default settings should apply",
    );
}

#[gpui::test]
fn test_settings_store_basic(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &default_settings());
    store.register_setting::<AutoUpdateSetting>();
    store.register_setting::<ItemSettings>();
    store.register_setting::<DefaultLanguageSettings>();

    assert_eq!(
        store.get::<AutoUpdateSetting>(None),
        &AutoUpdateSetting { auto_update: true }
    );
    assert_eq!(
        store.get::<ItemSettings>(None).close_position,
        ClosePosition::Right
    );

    store
        .set_user_settings(
            r#"{
                    "auto_update": false,
                    "tabs": {
                      "close_position": "left"
                    }
                }"#,
            cx,
        )
        .unwrap();

    assert_eq!(
        store.get::<AutoUpdateSetting>(None),
        &AutoUpdateSetting { auto_update: false }
    );
    assert_eq!(
        store.get::<ItemSettings>(None).close_position,
        ClosePosition::Left
    );

    store
        .set_local_settings(
            WorktreeId::from_usize(1),
            LocalSettingsPath::InWorktree(rel_path("root1").into()),
            LocalSettingsKind::Settings,
            Some(r#"{ "tab_size": 5 }"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            WorktreeId::from_usize(1),
            LocalSettingsPath::InWorktree(rel_path("root1/subdir").into()),
            LocalSettingsKind::Settings,
            Some(r#"{ "preferred_line_length": 50 }"#),
            cx,
        )
        .unwrap();

    store
        .set_local_settings(
            WorktreeId::from_usize(1),
            LocalSettingsPath::InWorktree(rel_path("root2").into()),
            LocalSettingsKind::Settings,
            Some(r#"{ "tab_size": 9, "auto_update": true}"#),
            cx,
        )
        .unwrap();

    assert_eq!(
        store.get::<DefaultLanguageSettings>(Some(SettingsLocation {
            worktree_id: WorktreeId::from_usize(1),
            path: rel_path("root1/something"),
        })),
        &DefaultLanguageSettings {
            preferred_line_length: 80,
            tab_size: 5.try_into().unwrap(),
        }
    );
    assert_eq!(
        store.get::<DefaultLanguageSettings>(Some(SettingsLocation {
            worktree_id: WorktreeId::from_usize(1),
            path: rel_path("root1/subdir/something"),
        })),
        &DefaultLanguageSettings {
            preferred_line_length: 50,
            tab_size: 5.try_into().unwrap(),
        }
    );
    assert_eq!(
        store.get::<DefaultLanguageSettings>(Some(SettingsLocation {
            worktree_id: WorktreeId::from_usize(1),
            path: rel_path("root2/something"),
        })),
        &DefaultLanguageSettings {
            preferred_line_length: 80,
            tab_size: 9.try_into().unwrap(),
        }
    );
    assert_eq!(
        store.get::<AutoUpdateSetting>(Some(SettingsLocation {
            worktree_id: WorktreeId::from_usize(1),
            path: rel_path("root2/something")
        })),
        &AutoUpdateSetting { auto_update: false }
    );
}

#[gpui::test]
fn test_setting_store_assign_json_before_register(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store
        .set_user_settings(r#"{ "auto_update": false }"#, cx)
        .unwrap();
    store.register_setting::<AutoUpdateSetting>();

    assert_eq!(
        store.get::<AutoUpdateSetting>(None),
        &AutoUpdateSetting { auto_update: false }
    );
}

#[track_caller]
fn check_settings_update(
    store: &mut SettingsStore,
    old_json: String,
    update: fn(&mut SettingsContent),
    expected_new_json: String,
    cx: &mut App,
) {
    store.set_user_settings(&old_json, cx).ok();
    let edits = store.edits_for_update(&old_json, update).unwrap();
    let mut new_json = old_json;
    for (range, replacement) in edits.into_iter() {
        new_json.replace_range(range, &replacement);
    }
    pretty_assertions::assert_eq!(new_json, expected_new_json);
}

#[gpui::test]
fn test_setting_store_update(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());

    // entries added and updated
    check_settings_update(
        &mut store,
        r#"{
                "languages": {
                    "JSON": {
                        "auto_indent": "syntax_aware"
                    }
                }
            }"#
        .unindent(),
        |settings| {
            settings
                .languages_mut()
                .get_mut("JSON")
                .unwrap()
                .auto_indent = Some(crate::AutoIndentMode::None);

            settings.languages_mut().insert(
                "Rust".into(),
                LanguageSettingsContent {
                    auto_indent: Some(crate::AutoIndentMode::SyntaxAware),
                    ..Default::default()
                },
            );
        },
        r#"{
                "languages": {
                    "Rust": {
                        "auto_indent": "syntax_aware"
                    },
                    "JSON": {
                        "auto_indent": "none"
                    }
                }
            }"#
        .unindent(),
        cx,
    );

    // entries removed
    check_settings_update(
        &mut store,
        r#"{
                "languages": {
                    "Rust": {
                        "language_setting_2": true
                    },
                    "JSON": {
                        "language_setting_1": false
                    }
                }
            }"#
        .unindent(),
        |settings| {
            settings.languages_mut().remove("JSON").unwrap();
        },
        r#"{
                "languages": {
                    "Rust": {
                        "language_setting_2": true
                    }
                }
            }"#
        .unindent(),
        cx,
    );

    check_settings_update(
        &mut store,
        r#"{
                "languages": {
                    "Rust": {
                        "language_setting_2": true
                    },
                    "JSON": {
                        "language_setting_1": false
                    }
                }
            }"#
        .unindent(),
        |settings| {
            settings.languages_mut().remove("Rust").unwrap();
        },
        r#"{
                "languages": {
                    "JSON": {
                        "language_setting_1": false
                    }
                }
            }"#
        .unindent(),
        cx,
    );

    // weird formatting
    check_settings_update(
        &mut store,
        r#"{
                "tabs":   { "close_position": "left", "name": "Max"  }
                }"#
        .unindent(),
        |settings| {
            settings.tabs.as_mut().unwrap().close_position = Some(ClosePosition::Left);
        },
        r#"{
                "tabs":   { "close_position": "left", "name": "Max"  }
                }"#
        .unindent(),
        cx,
    );

    // single-line formatting, other keys
    check_settings_update(
        &mut store,
        r#"{ "one": 1, "two": 2 }"#.to_owned(),
        |settings| settings.auto_update = Some(true),
        r#"{ "auto_update": true, "one": 1, "two": 2 }"#.to_owned(),
        cx,
    );

    // empty object
    check_settings_update(
        &mut store,
        r#"{
                "tabs": {}
            }"#
        .unindent(),
        |settings| settings.tabs.as_mut().unwrap().close_position = Some(ClosePosition::Left),
        r#"{
                "tabs": {
                    "close_position": "left"
                }
            }"#
        .unindent(),
        cx,
    );

    // no content
    check_settings_update(
        &mut store,
        r#""#.unindent(),
        |settings| {
            settings.tabs = Some(ItemSettingsContent {
                git_status: Some(true),
                ..Default::default()
            })
        },
        r#"{
              "tabs": {
                "git_status": true
              }
            }
            "#
        .unindent(),
        cx,
    );

    check_settings_update(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        |settings| settings.title_bar.get_or_insert_default().show_branch_name = Some(true),
        r#"{
              "title_bar": {
                "show_branch_name": true
              }
            }
            "#
        .unindent(),
        cx,
    );
}

#[gpui::test]
fn test_edits_for_update_preserves_unknown_keys(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<AutoUpdateSetting>();

    let old_json = r#"{
            "some_unknown_key": "should_be_preserved",
            "auto_update": false
        }"#
    .unindent();

    check_settings_update(
        &mut store,
        old_json,
        |settings| settings.auto_update = Some(true),
        r#"{
            "some_unknown_key": "should_be_preserved",
            "auto_update": true
        }"#
        .unindent(),
        cx,
    );
}

#[gpui::test]
fn test_edits_for_update_returns_error_on_invalid_json(cx: &mut App) {
    let store = SettingsStore::new(cx, &test_settings());

    let invalid_json = r#"{ this is not valid json at all !!!"#;
    let result = store.edits_for_update(invalid_json, |_| {});
    assert!(result.is_err());
}

#[gpui::test]
fn test_vscode_import(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<DefaultLanguageSettings>();
    store.register_setting::<ItemSettings>();
    store.register_setting::<AutoUpdateSetting>();
    store.register_setting::<ThemeSettings>();

    // create settings that werent present
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#" { "editor.tabSize": 37 } "#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "tab_size": 37
            }
            "#
        .unindent(),
        cx,
    );

    // persist settings that were present
    check_vscode_import(
        &mut store,
        r#"{
                "preferred_line_length": 99,
            }
            "#
        .unindent(),
        r#"{ "editor.tabSize": 42 }"#.to_owned(),
        r#"{
                "base_keymap": "VSCode",
                "minimap": {
                    "show": "always"
                },
                "tab_size": 42,
                "preferred_line_length": 99,
            }
            "#
        .unindent(),
        cx,
    );

    // don't clobber settings that aren't present in vscode
    check_vscode_import(
        &mut store,
        r#"{
                "preferred_line_length": 99,
                "tab_size": 42
            }
            "#
        .unindent(),
        r#"{}"#.to_owned(),
        r#"{
                "base_keymap": "VSCode",
                "minimap": {
                    "show": "always"
                },
                "preferred_line_length": 99,
                "tab_size": 42
            }
            "#
        .unindent(),
        cx,
    );

    // custom enum
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "git.decorations.enabled": true }"#.to_owned(),
        r#"{
              "project_panel": {
                "git_status": true
              },
              "outline_panel": {
                "git_status": true
              },
              "base_keymap": "VSCode",
              "tabs": {
                "git_status": true
              },
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // explorer sort settings
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{
              "explorer.sortOrder": "mixed",
              "explorer.sortOrderLexicographicOptions": "lower"
            }"#
        .unindent(),
        r#"{
              "project_panel": {
                "sort_mode": "mixed",
                "sort_order": "lower"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // font-family
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.fontFamily": "Cascadia Code, 'Consolas', Courier New" }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "buffer_font_fallbacks": [
                "Consolas",
                "Courier New"
              ],
              "buffer_font_family": "Cascadia Code"
            }
            "#
        .unindent(),
        cx,
    );

    // terminal bell settings - newer accessibility setting
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "accessibility.signals.terminalBell": { "sound": "on" } }"#.to_owned(),
        r#"{
              "terminal": {
                "bell": "system"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // terminal bell settings - newer accessibility setting disabled
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "accessibility.signals.terminalBell": { "sound": "off" } }"#.to_owned(),
        r#"{
              "terminal": {
                "bell": "off"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // terminal bell settings - older enableBell setting (true)
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "terminal.integrated.enableBell": true }"#.to_owned(),
        r#"{
              "terminal": {
                "bell": "system"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // terminal bell settings - older enableBell setting (false)
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "terminal.integrated.enableBell": false }"#.to_owned(),
        r#"{
              "terminal": {
                "bell": "off"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // newer accessibility setting takes precedence over older enableBell
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{
              "accessibility.signals.terminalBell": { "sound": "off" },
              "terminal.integrated.enableBell": true
            }"#
        .to_owned(),
        r#"{
              "terminal": {
                "bell": "off"
              },
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // hover sticky settings
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{
              "editor.hover.sticky": false,
              "editor.hover.hidingDelay": 500
            }"#
        .to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "hover_popover_hiding_delay": 500,
              "hover_popover_sticky": false
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSave: true with formatOnSaveMode: modificationsIfAvailable
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "modificationsIfAvailable" }"#
            .to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "modifications_if_available"
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSave: true with formatOnSaveMode: modifications
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "modifications" }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "modifications"
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSave: true with formatOnSaveMode: file
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": true, "editor.formatOnSaveMode": "file" }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "on"
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSaveMode is ignored when formatOnSave is disabled, as in VS Code
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": false, "editor.formatOnSaveMode": "modifications" }"#
            .to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "off"
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSaveMode alone does nothing, as formatOnSave defaults to false in VS Code
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSaveMode": "modifications" }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSaveMode not set, formatOnSave: true
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": true }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "on"
            }
            "#
        .unindent(),
        cx,
    );

    // formatOnSaveMode not set, formatOnSave: false
    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{ "editor.formatOnSave": false }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "format_on_save": "off"
            }
            "#
        .unindent(),
        cx,
    );

    // re-importing a file association that is already present should be
    // idempotent rather than appending a duplicate extension (#56536)
    check_vscode_import(
        &mut store,
        r#"{
              "file_types": {
                "c": ["*.keymap"]
              }
            }
            "#
        .unindent(),
        r#"{ "files.associations": { "*.keymap": "c" } }"#.to_owned(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "file_types": {
                "c": ["*.keymap"]
              }
            }
            "#
        .unindent(),
        cx,
    );

    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{
              "window.title": "${activeEditorShort}${separator}${rootName}${separator}${appName}",
              "window.titleSeparator": " - "
            }"#
        .unindent(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              },
              "window_title_separator": " - ",
              "window_title_format": "${fileName}${separator}${projectName}${separator}${appName}"
            }
            "#
        .unindent(),
        cx,
    );

    check_vscode_import(
        &mut store,
        r#"{
            }
            "#
        .unindent(),
        r#"{
              "window.title": "${unsupportedVariable}"
            }"#
        .unindent(),
        r#"{
              "base_keymap": "VSCode",
              "minimap": {
                "show": "always"
              }
            }
            "#
        .unindent(),
        cx,
    );
}

#[track_caller]
fn check_vscode_import(
    store: &mut SettingsStore,
    old: String,
    vscode: String,
    expected: String,
    cx: &mut App,
) {
    store.set_user_settings(&old, cx).ok();
    let new = store
        .get_vscode_edits(
            old,
            &VsCodeSettings::from_str(&vscode, VsCodeSettingsSource::VsCode).unwrap(),
        )
        .unwrap();
    pretty_assertions::assert_eq!(new, expected);
}

#[gpui::test]
fn test_update_git_settings(cx: &mut App) {
    let store = SettingsStore::new(cx, &test_settings());

    let actual = store
        .new_text_for_update("{}".to_string(), |current| {
            current
                .git
                .get_or_insert_default()
                .inline_blame
                .get_or_insert_default()
                .enabled = Some(true);
        })
        .unwrap();
    pretty_assertions::assert_str_eq!(
        actual,
        r#"{
              "git": {
                "inline_blame": {
                  "enabled": true
                }
              }
            }
            "#
        .unindent()
    );
}

#[gpui::test]
fn test_global_settings(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<ItemSettings>();

    // Set global settings - these should override defaults but not user settings
    store
        .set_global_settings(
            r#"{
                    "tabs": {
                        "close_position": "right",
                        "git_status": true,
                    }
                }"#,
            cx,
        )
        .unwrap();

    // Before user settings, global settings should apply
    assert_eq!(
        store.get::<ItemSettings>(None),
        &ItemSettings {
            close_position: ClosePosition::Right,
            git_status: true,
        }
    );

    // Set user settings - these should override both defaults and global
    store
        .set_user_settings(
            r#"{
                    "tabs": {
                        "close_position": "left"
                    }
                }"#,
            cx,
        )
        .unwrap();

    // User settings should override global settings
    assert_eq!(
        store.get::<ItemSettings>(None),
        &ItemSettings {
            close_position: ClosePosition::Left,
            git_status: true, // Staff from global settings
        }
    );
}

#[gpui::test]
fn test_get_value_for_field_basic(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<DefaultLanguageSettings>();

    store
        .set_user_settings(r#"{"preferred_line_length": 0}"#, cx)
        .unwrap();
    let local = (WorktreeId::from_usize(0), RelPath::empty_arc());
    store
        .set_local_settings(
            local.0,
            LocalSettingsPath::InWorktree(local.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();

    fn get(content: &SettingsContent) -> Option<&u32> {
        content
            .project
            .all_languages
            .defaults
            .preferred_line_length
            .as_ref()
    }

    let default_value = *get(&store.default_settings).unwrap();

    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local.clone()), get),
        (SettingsFile::User, Some(&0))
    );
    assert_eq!(
        store.get_value_from_file(SettingsFile::User, get),
        (SettingsFile::User, Some(&0))
    );
    store.set_user_settings(r#"{}"#, cx).unwrap();
    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local.clone()), get),
        (SettingsFile::Default, Some(&default_value))
    );
    store
        .set_local_settings(
            local.0,
            LocalSettingsPath::InWorktree(local.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 80}"#),
            cx,
        )
        .unwrap();
    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local.clone()), get),
        (SettingsFile::Project(local), Some(&80))
    );
    assert_eq!(
        store.get_value_from_file(SettingsFile::User, get),
        (SettingsFile::Default, Some(&default_value))
    );
}

#[gpui::test]
fn test_get_value_for_field_local_worktrees_dont_interfere(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<DefaultLanguageSettings>();
    store.register_setting::<AutoUpdateSetting>();

    let local_1 = (WorktreeId::from_usize(0), RelPath::empty_arc());

    let local_1_child = (
        WorktreeId::from_usize(0),
        RelPath::new(std::path::Path::new("child1"), util::paths::PathStyle::Unix)
            .unwrap()
            .into_arc(),
    );

    let local_2 = (WorktreeId::from_usize(1), RelPath::empty_arc());
    let local_2_child = (
        WorktreeId::from_usize(1),
        RelPath::new(std::path::Path::new("child2"), util::paths::PathStyle::Unix)
            .unwrap()
            .into_arc(),
    );

    fn get(content: &SettingsContent) -> Option<&u32> {
        content
            .project
            .all_languages
            .defaults
            .preferred_line_length
            .as_ref()
    }

    store
        .set_local_settings(
            local_1.0,
            LocalSettingsPath::InWorktree(local_1.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 1}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            local_1_child.0,
            LocalSettingsPath::InWorktree(local_1_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            local_2.0,
            LocalSettingsPath::InWorktree(local_2.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 2}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            local_2_child.0,
            LocalSettingsPath::InWorktree(local_2_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();

    // each local child should only inherit from it's parent
    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local_2_child), get),
        (SettingsFile::Project(local_2), Some(&2))
    );
    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local_1_child.clone()), get),
        (SettingsFile::Project(local_1.clone()), Some(&1))
    );

    // adjacent children should be treated as siblings not inherit from each other
    let local_1_adjacent_child = (local_1.0, rel_path("adjacent_child").into_arc());
    store
        .set_local_settings(
            local_1_adjacent_child.0,
            LocalSettingsPath::InWorktree(local_1_adjacent_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            local_1_child.0,
            LocalSettingsPath::InWorktree(local_1_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 3}"#),
            cx,
        )
        .unwrap();

    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local_1_adjacent_child.clone()), get),
        (SettingsFile::Project(local_1.clone()), Some(&1))
    );
    store
        .set_local_settings(
            local_1_adjacent_child.0,
            LocalSettingsPath::InWorktree(local_1_adjacent_child.1),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 3}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            local_1_child.0,
            LocalSettingsPath::InWorktree(local_1_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();
    assert_eq!(
        store.get_value_from_file(SettingsFile::Project(local_1_child), get),
        (SettingsFile::Project(local_1), Some(&1))
    );
}

#[gpui::test]
fn test_get_overrides_for_field(cx: &mut App) {
    let mut store = SettingsStore::new(cx, &test_settings());
    store.register_setting::<DefaultLanguageSettings>();

    let wt0_root = (WorktreeId::from_usize(0), RelPath::empty_arc());
    let wt0_child1 = (WorktreeId::from_usize(0), rel_path("child1").into_arc());
    let wt0_child2 = (WorktreeId::from_usize(0), rel_path("child2").into_arc());

    let wt1_root = (WorktreeId::from_usize(1), RelPath::empty_arc());
    let wt1_subdir = (WorktreeId::from_usize(1), rel_path("subdir").into_arc());

    fn get(content: &SettingsContent) -> &Option<u32> {
        &content.project.all_languages.defaults.preferred_line_length
    }

    store
        .set_user_settings(r#"{"preferred_line_length": 100}"#, cx)
        .unwrap();

    store
        .set_local_settings(
            wt0_root.0,
            LocalSettingsPath::InWorktree(wt0_root.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 80}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            wt0_child1.0,
            LocalSettingsPath::InWorktree(wt0_child1.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 120}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            wt0_child2.0,
            LocalSettingsPath::InWorktree(wt0_child2.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();

    store
        .set_local_settings(
            wt1_root.0,
            LocalSettingsPath::InWorktree(wt1_root.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 90}"#),
            cx,
        )
        .unwrap();
    store
        .set_local_settings(
            wt1_subdir.0,
            LocalSettingsPath::InWorktree(wt1_subdir.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{}"#),
            cx,
        )
        .unwrap();

    let overrides = store.get_overrides_for_field(SettingsFile::Default, get);
    assert_eq!(
        overrides,
        vec![
            SettingsFile::User,
            SettingsFile::Project(wt0_root.clone()),
            SettingsFile::Project(wt0_child1.clone()),
            SettingsFile::Project(wt1_root.clone()),
        ]
    );

    let overrides = store.get_overrides_for_field(SettingsFile::User, get);
    assert_eq!(
        overrides,
        vec![
            SettingsFile::Project(wt0_root.clone()),
            SettingsFile::Project(wt0_child1.clone()),
            SettingsFile::Project(wt1_root.clone()),
        ]
    );

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt0_root), get);
    assert_eq!(overrides, vec![]);

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt0_child1.clone()), get);
    assert_eq!(overrides, vec![]);

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt0_child2), get);
    assert_eq!(overrides, vec![]);

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt1_root), get);
    assert_eq!(overrides, vec![]);

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt1_subdir), get);
    assert_eq!(overrides, vec![]);

    let wt0_deep_child = (
        WorktreeId::from_usize(0),
        rel_path("child1/subdir").into_arc(),
    );
    store
        .set_local_settings(
            wt0_deep_child.0,
            LocalSettingsPath::InWorktree(wt0_deep_child.1.clone()),
            LocalSettingsKind::Settings,
            Some(r#"{"preferred_line_length": 140}"#),
            cx,
        )
        .unwrap();

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt0_deep_child), get);
    assert_eq!(overrides, vec![]);

    let overrides = store.get_overrides_for_field(SettingsFile::Project(wt0_child1), get);
    assert_eq!(overrides, vec![]);
}

#[test]
fn test_file_ord() {
    let wt0_root = SettingsFile::Project((WorktreeId::from_usize(0), RelPath::empty_arc()));
    let wt0_child1 =
        SettingsFile::Project((WorktreeId::from_usize(0), rel_path("child1").into_arc()));
    let wt0_child2 =
        SettingsFile::Project((WorktreeId::from_usize(0), rel_path("child2").into_arc()));

    let wt1_root = SettingsFile::Project((WorktreeId::from_usize(1), RelPath::empty_arc()));
    let wt1_subdir =
        SettingsFile::Project((WorktreeId::from_usize(1), rel_path("subdir").into_arc()));

    let mut files = vec![
        &wt1_root,
        &SettingsFile::Default,
        &wt0_root,
        &wt1_subdir,
        &wt0_child2,
        &SettingsFile::Server,
        &wt0_child1,
        &SettingsFile::User,
    ];

    files.sort();
    pretty_assertions::assert_eq!(
        files,
        vec![
            &wt0_child2,
            &wt0_child1,
            &wt0_root,
            &wt1_subdir,
            &wt1_root,
            &SettingsFile::Server,
            &SettingsFile::User,
            &SettingsFile::Default,
        ]
    )
}

#[test]
fn test_virtual_font_names_are_resolved() {
    let system = "System Font";
    let system_shared = SharedString::new_static(system);
    for name in VIRTUAL_FONT_NAMES {
        assert_ne!(
            gpui::font_name_with_fallbacks(name, system),
            name,
            "{name} is listed in VIRTUAL_FONT_NAMES but not resolved by font_name_with_fallbacks"
        );
        let name_shared = SharedString::new_static(name);
        assert_ne!(
            gpui::font_name_with_fallbacks_shared(&name_shared, &system_shared),
            &name_shared,
            "{name} is listed in VIRTUAL_FONT_NAMES but not resolved by font_name_with_fallbacks_shared"
        );
    }
}

#[test]
fn test_font_family_schema_accepts_virtual_aliases() -> Result<()> {
    let schema = SettingsStore::json_schema(&SettingsJsonSchemaParams {
        language_names: &[],
        font_names: &["IBM Plex Sans".to_string(), "Lilex".to_string()],
        theme_names: &[],
        icon_theme_names: &[],
        lsp_adapter_names: &[],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    });

    let font_names = schema
        .pointer("/$defs/FontFamilyName/enum")
        .and_then(Value::as_array)
        .context("FontFamilyName schema should contain allowed font names")?;

    for font_name in ["IBM Plex Sans", "Lilex"]
        .into_iter()
        .chain(VIRTUAL_FONT_NAMES)
    {
        assert!(
            font_names
                .iter()
                .any(|value| value.as_str() == Some(font_name)),
            "FontFamilyName schema should accept {font_name}"
        );
    }

    Ok(())
}

#[gpui::test]
fn test_lsp_settings_schema_generation(cx: &mut App) {
    SettingsStore::test(cx);

    let schema = SettingsStore::json_schema(&SettingsJsonSchemaParams {
        language_names: &["Rust".to_string(), "TypeScript".to_string()],
        font_names: &["Zed Mono".to_string()],
        theme_names: &["One Dark".into()],
        icon_theme_names: &["Zed Icons".into()],
        lsp_adapter_names: &[
            "rust-analyzer".to_string(),
            "typescript-language-server".to_string(),
        ],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    });

    let properties = schema
        .pointer("/$defs/LspSettingsMap/properties")
        .expect("LspSettingsMap should have properties")
        .as_object()
        .unwrap();

    assert!(properties.contains_key("rust-analyzer"));
    assert!(properties.contains_key("typescript-language-server"));

    let init_options_ref = properties
        .get("rust-analyzer")
        .unwrap()
        .pointer("/properties/initialization_options/$ref")
        .expect("initialization_options should have a $ref")
        .as_str()
        .unwrap();

    assert_eq!(
        init_options_ref,
        "wu://schemas/settings/lsp/rust-analyzer/initialization_options"
    );

    let settings_ref = properties
        .get("rust-analyzer")
        .unwrap()
        .pointer("/properties/settings/$ref")
        .expect("settings should have a $ref")
        .as_str()
        .unwrap();

    assert_eq!(
        settings_ref,
        "wu://schemas/settings/lsp/rust-analyzer/settings"
    );
}

#[gpui::test]
fn test_lsp_project_settings_schema_generation(cx: &mut App) {
    SettingsStore::test(cx);

    let schema = SettingsStore::project_json_schema(&SettingsJsonSchemaParams {
        language_names: &["Rust".to_string(), "TypeScript".to_string()],
        font_names: &["Zed Mono".to_string()],
        theme_names: &["One Dark".into()],
        icon_theme_names: &["Zed Icons".into()],
        lsp_adapter_names: &[
            "rust-analyzer".to_string(),
            "typescript-language-server".to_string(),
        ],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    });

    let properties = schema
        .pointer("/$defs/LspSettingsMap/properties")
        .expect("LspSettingsMap should have properties")
        .as_object()
        .unwrap();

    assert!(properties.contains_key("rust-analyzer"));
    assert!(properties.contains_key("typescript-language-server"));

    let init_options_ref = properties
        .get("rust-analyzer")
        .unwrap()
        .pointer("/properties/initialization_options/$ref")
        .expect("initialization_options should have a $ref")
        .as_str()
        .unwrap();

    assert_eq!(
        init_options_ref,
        "wu://schemas/settings/lsp/rust-analyzer/initialization_options"
    );

    let settings_ref = properties
        .get("rust-analyzer")
        .unwrap()
        .pointer("/properties/settings/$ref")
        .expect("settings should have a $ref")
        .as_str()
        .unwrap();

    assert_eq!(
        settings_ref,
        "wu://schemas/settings/lsp/rust-analyzer/settings"
    );
}

#[gpui::test]
fn test_file_types_schema_generation(cx: &mut App) {
    SettingsStore::test(cx);

    let schema = SettingsStore::json_schema(&SettingsJsonSchemaParams {
        language_names: &["Rust".to_string(), "TypeScript".to_string()],
        font_names: &["Zed Mono".to_string()],
        theme_names: &["One Dark".into()],
        icon_theme_names: &["Zed Icons".into()],
        lsp_adapter_names: &[],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    });

    let file_type_map = schema
        .pointer("/$defs/FileTypeMap")
        .expect("schema should have a FileTypeMap definition");
    let properties = file_type_map
        .pointer("/properties")
        .expect("FileTypeMap should have properties")
        .as_object()
        .expect("FileTypeMap properties should be an object");

    let mut language_names = properties.keys().collect::<Vec<_>>();
    language_names.sort();
    assert_eq!(language_names, ["Rust", "TypeScript"]);

    let patterns_schema = file_type_map
        .pointer("/additionalProperties")
        .expect("FileTypeMap should validate values of unknown language names");
    assert_eq!(properties.get("Rust"), Some(patterns_schema));
    assert_eq!(properties.get("TypeScript"), Some(patterns_schema));
}

#[gpui::test]
fn test_project_json_schema_differs_from_user_schema(cx: &mut App) {
    SettingsStore::test(cx);

    let params = SettingsJsonSchemaParams {
        language_names: &["Rust".to_string()],
        font_names: &["Zed Mono".to_string()],
        theme_names: &["One Dark".into()],
        icon_theme_names: &["Zed Icons".into()],
        lsp_adapter_names: &["rust-analyzer".to_string()],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    };

    let user_schema = SettingsStore::json_schema(&params);
    let project_schema = SettingsStore::project_json_schema(&params);

    assert_ne!(user_schema, project_schema);

    let user_schema_str = serde_json::to_string(&user_schema).unwrap();
    let project_schema_str = serde_json::to_string(&project_schema).unwrap();

    assert!(user_schema_str.contains("\"auto_update\""));
    assert!(!project_schema_str.contains("\"auto_update\""));
}

static LANGUAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct SimplifiedChinese {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl SimplifiedChinese {
    fn enable() -> Self {
        let lock = LANGUAGE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        i18n::set_language(i18n::Language::SimplifiedChinese);
        Self { _lock: lock }
    }
}

impl Drop for SimplifiedChinese {
    fn drop(&mut self) {
        i18n::set_language(i18n::Language::English);
    }
}

fn collect_descriptions(schema: &Value, descriptions: &mut BTreeSet<String>) {
    match schema {
        Value::Object(object) => {
            for (key, value) in object {
                match value {
                    Value::String(description)
                        if key == "description" || key == "markdownDescription" =>
                    {
                        descriptions.insert(description.clone());
                    }
                    _ => collect_descriptions(value, descriptions),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_descriptions(item, descriptions);
            }
        }
        _ => {}
    }
}

fn keymap_schema(action_documentation: &HashMap<&str, &str>) -> Value {
    crate::KeymapFile::generate_json_schema(
        crate::KeymapFile::action_schema_generator(),
        action_documentation
            .keys()
            .map(|name| (*name, None))
            .collect(),
        action_documentation,
        &HashMap::default(),
        &HashMap::default(),
    )
}

fn schema_descriptions() -> BTreeSet<String> {
    let params = SettingsJsonSchemaParams {
        language_names: &[],
        font_names: &[],
        theme_names: &[],
        icon_theme_names: &[],
        lsp_adapter_names: &[],
        action_names: &[],
        action_documentation: &HashMap::default(),
        deprecations: &HashMap::default(),
        deprecation_messages: &HashMap::default(),
    };
    let mut descriptions = BTreeSet::new();
    for schema in [
        SettingsStore::json_schema(&params),
        SettingsStore::project_json_schema(&params),
        keymap_schema(&HashMap::default()),
    ] {
        collect_descriptions(&schema, &mut descriptions);
    }
    descriptions
}

#[test]
fn test_schema_descriptions_are_translated_to_simplified_chinese() {
    let english = schema_descriptions();
    let (untranslated, toggle_comments_description) = {
        let _chinese = SimplifiedChinese::enable();
        let untranslated = schema_descriptions()
            .intersection(&english)
            .cloned()
            .collect::<Vec<_>>();
        let keymap = keymap_schema(&HashMap::from_iter([(
            "editor::ToggleComments",
            "Toggles comments.",
        )]));
        let mut descriptions = BTreeSet::new();
        collect_descriptions(&keymap, &mut descriptions);
        let toggle_comments_description = i18n::action_description("editor::ToggleComments");
        (
            untranslated,
            toggle_comments_description
                .filter(|description| descriptions.contains(description.as_str())),
        )
    };
    assert!(
        toggle_comments_description.is_some(),
        "the keymap schema should use the Chinese description of editor::ToggleComments"
    );

    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/locales/zh-CN/schema");
    let mut stale = Vec::new();
    for entry in std::fs::read_dir(&directory).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let translations: BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        stale.extend(
            translations
                .into_keys()
                .filter(|key| !english.contains(key))
                .map(|key| format!("{}: {key:?}", path.display())),
        );
    }

    assert!(
        untranslated.is_empty() && stale.is_empty(),
        "Schema descriptions with no Chinese in assets/locales/zh-CN/schema:\n{}\n\nTranslations that match no schema description:\n{}",
        untranslated
            .iter()
            .map(|description| format!("{description:?}"))
            .collect::<Vec<_>>()
            .join("\n"),
        stale.join("\n"),
    );
}
