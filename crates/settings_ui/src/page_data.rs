use gpui::{Action as _, App};
use i18n::n;
use settings::{LanguageSettingsContent, SettingsContent};
use std::sync::Arc;
use strum::IntoDiscriminant as _;
use theme::SystemAppearance;
use ui::IntoElement;

use crate::{
    ActionLink, DynamicItem, PROJECT, SettingField, SettingItem, SettingsFieldMetadata,
    SettingsPage, SettingsPageItem, SubPageLink, USER, active_language, all_language_names,
};

const DEFAULT_STRING: String = String::new();
/// A default empty string reference. Useful in `pick` functions for cases either in dynamic item fields, or when dealing with `settings::Maybe`
/// to avoid the "NO DEFAULT" case.
const DEFAULT_EMPTY_STRING: Option<&String> = Some(&DEFAULT_STRING);

macro_rules! settings_field {
    ($path:literal, $($first:ident).+ $(=> $($next:ident).+)* $(,)?) => {
        SettingField {
            json_path: Some($path),
            pick: |settings| settings.$($first).+ $(.as_ref()?.$($next).+)*.as_ref(),
            write: |settings, value, _| {
                settings.$($first).+ $(.get_or_insert_default().$($next).+)* = value;
            },
        }
    };
}

macro_rules! language_field {
    ($path:literal, $field:ident) => {
        SettingField {
            json_path: Some($path),
            pick: |settings| language_settings_field(settings, |language| language.$field.as_ref()),
            write: |settings, value, _| {
                language_settings_field_mut(settings, value, |language, value| {
                    language.$field = value
                })
            },
        }
    };
}

fn setting(
    title: &'static str,
    description: &'static str,
    field: impl super::AnySettingField + 'static,
    files: super::FileMask,
) -> SettingsPageItem {
    SettingsPageItem::SettingItem(SettingItem {
        title,
        description,
        field: Box::new(field),
        metadata: None,
        files,
    })
}

macro_rules! concat_sections {
    (@vec, $($arr:expr),+ $(,)?) => {{
        let total_len = 0_usize $(+ $arr.len())+;
        let mut out = Vec::with_capacity(total_len);

        $(
            out.extend($arr);
        )+

        out
    }};

    ($($arr:expr),+ $(,)?) => {{
        let total_len = 0_usize $(+ $arr.len())+;

        let mut out: Box<[std::mem::MaybeUninit<_>]> = Box::new_uninit_slice(total_len);

        let mut index = 0usize;
        $(
            let array = $arr;
            for item in array {
                out[index].write(item);
                index += 1;
            }
        )+

        debug_assert_eq!(index, total_len);

        // SAFETY: we wrote exactly `total_len` elements.
        unsafe { out.assume_init() }
    }};
}

pub(crate) fn settings_data(cx: &App) -> Vec<SettingsPage> {
    vec![
        general_page(cx),
        appearance_page(),
        keymap_page(),
        editor_page(),
        languages_and_tools_page(cx),
        search_and_files_page(),
        window_and_layout_page(),
        panels_page(),
        debugger_page(),
        terminal_page(),
        version_control_page(),
        agent_chat_page(),
        network_page(),
        developer_page(),
    ]
}

fn developer_page() -> SettingsPage {
    SettingsPage {
        title: n!("Developer"),
        items: Box::new([
            SettingsPageItem::SectionHeader(n!("Instrumentation")),
            setting(
                n!("Performance Profiler"),
                n!(
                    "Collect timing data for foreground and background executor tasks so they can be inspected via `wu: open performance profiler`. May lead to increased memory usage."
                ),
                settings_field!(
                    "instrumentation.performance_profiler.enabled",
                    instrumentation => performance_profiler => enabled
                ),
                USER,
            ),
        ]),
    }
}

fn general_page(cx: &App) -> SettingsPage {
    fn general_settings_section(_cx: &App) -> Vec<SettingsPageItem> {
        vec![
            SettingsPageItem::SectionHeader(n!("General Settings")),
            setting(
                n!("Accessible Mode"),
                n!(
                    "Optimize Wu's interface for assistive technology such as screen readers. When enabled, otherwise-collapsed controls stay expanded and keyboard-reachable."
                ),
                settings_field!("accessible_mode", workspace.accessible_mode),
                USER,
            ),
            setting(
                n!("When Closing With No Tabs"),
                n!("What to do when using the 'close active item' action with no tabs."),
                settings_field!(
                    "when_closing_with_no_tabs",
                    workspace.when_closing_with_no_tabs
                ),
                USER,
            ),
            setting(
                n!("On Last Window Closed"),
                n!("What to do when the last window is closed."),
                settings_field!("on_last_window_closed", workspace.on_last_window_closed),
                USER,
            ),
            setting(
                n!("Use System Path Prompts"),
                n!("Use native OS dialogs for 'Open' and 'Save As'."),
                settings_field!("use_system_path_prompts", workspace.use_system_path_prompts),
                USER,
            ),
            setting(
                n!("Use System Prompts"),
                n!("Use native OS dialogs for confirmations."),
                settings_field!("use_system_prompts", workspace.use_system_prompts),
                USER,
            ),
            setting(
                n!("Redact Private Values"),
                n!("Hide the values of variables in private files."),
                settings_field!("redact_private_values", editor.redact_private_values),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Private Files"),
                description: n!(
                    "Globs to match against file paths to determine if a file is private."
                ),
                field: Box::new(
                    settings_field!("private_files", project.worktree.private_files)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("CLI Default Open Behavior"),
                description: n!("How `wu <path>` opens directories when no flag is specified."),
                field: Box::new(settings_field!(
                    "cli_default_open_behavior",
                    workspace.cli_default_open_behavior
                )),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            setting(
                n!("Reveal If Open"),
                n!("When enabled, Wu will prefer already-open buffers."),
                settings_field!("reveal_if_open", workspace.reveal_if_open),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Default Open Behavior"),
                description: n!("How projects open from the UI by default."),
                field: Box::new(settings_field!(
                    "default_open_behavior",
                    workspace.default_open_behavior
                )),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }
    fn security_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Security")),
            setting(
                n!("Trust All Projects By Default"),
                n!(
                    "When opening Wu, avoid Restricted Mode by auto-trusting all projects, enabling use of all features without having to give permission to each new project."
                ),
                settings_field!("session.trust_all_projects", session => trust_all_worktrees),
                USER,
            ),
        ]
    }

    fn workspace_restoration_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Workspace Restoration")),
            setting(
                n!("Restore Unsaved Buffers"),
                n!("Whether or not to restore unsaved buffers on restart."),
                settings_field!("session.restore_unsaved_buffers", session => restore_unsaved_buffers),
                USER,
            ),
            setting(
                n!("Restore On Startup"),
                n!("What to restore from the previous session when opening Wu."),
                settings_field!("restore_on_startup", workspace.restore_on_startup),
                USER,
            ),
        ]
    }

    fn scoped_settings_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Scoped Settings")),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Settings Profiles"),
                description: n!(
                    "Any number of settings profiles that are temporarily applied on top of your existing user settings."
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("settings_profiles"),
                        pick: |settings_content| Some(settings_content),
                        write: |_settings_content, _value, _| {},
                    }
                    .unimplemented(),
                ),
                metadata: None,
            }),
        ]
    }

    fn auto_update_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Auto Update")),
            setting(
                n!("Auto Update"),
                n!("Whether or not to automatically check for updates."),
                settings_field!("auto_update", auto_update),
                USER,
            ),
        ]
    }

    fn extensions_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Extensions")),
            setting(
                n!("Suggest Extensions"),
                n!("Whether to suggest installing extensions based on the files you open."),
                settings_field!("suggest_extensions", extension.suggest_extensions),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("General"),
        items: concat_sections!(
            @vec,
            general_settings_section(cx),
            security_section(),
            workspace_restoration_section(),
            scoped_settings_section(),
            auto_update_section(),
            extensions_section(),
        )
        .into(),
    }
}

fn appearance_page() -> SettingsPage {
    fn language_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Language")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Interface Language"),
                description: n!(
                    "The language of Wu's menus, panels and settings. Some parts update after you reopen them or restart Wu."
                ),
                field: Box::new(settings_field!("ui_language", theme.ui_language)),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }

    fn theme_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Theme")),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Theme Mode"),
                    description: n!(
                        "Choose a static, fixed theme or dynamically select themes based on appearance and light/dark modes."
                    ),
                    field: Box::new(SettingField {
                            json_path: Some("theme$"),
                        pick: |settings_content| {
                            Some(&dynamic_variants::<settings::ThemeSelection>()[
                                settings_content
                                    .theme
                                    .theme
                                    .as_ref()?
                                    .discriminant() as usize])
                        },
                        write: |settings_content, value, app: &App| {
                            let Some(value) = value else {
                                settings_content.theme.theme = None;
                                return;
                            };
                            let settings_value = settings_content.theme.theme.get_or_insert_default();
                            *settings_value = match value {
                                settings::ThemeSelectionDiscriminants::Static => {
                                    let name = match settings_value {
                                        settings::ThemeSelection::Static(_) => return,
                                        settings::ThemeSelection::Dynamic { mode, light, dark } => {
                                            match mode {
                                                theme_settings::ThemeAppearanceMode::Light => light.clone(),
                                                theme_settings::ThemeAppearanceMode::Dark => dark.clone(),
                                                theme_settings::ThemeAppearanceMode::System => {
                                                    if SystemAppearance::global(app).is_light() {
                                                        light.clone()
                                                    } else {
                                                        dark.clone()
                                                    }
                                                }
                                            }
                                        },
                                    };
                                    settings::ThemeSelection::Static(name)
                                },
                                settings::ThemeSelectionDiscriminants::Dynamic => {
                                    let static_name = match settings_value {
                                        settings::ThemeSelection::Static(theme_name) => theme_name.clone(),
                                        settings::ThemeSelection::Dynamic {..} => return,
                                    };

                                    settings::ThemeSelection::Dynamic {
                                        mode: settings::ThemeAppearanceMode::System,
                                        light: static_name.clone(),
                                        dark: static_name,
                                    }
                                },
                            };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(settings_content.theme.theme.as_ref()?.discriminant() as usize)
                },
                fields: dynamic_variants::<settings::ThemeSelection>().into_iter().map(|variant| {
                    match variant {
                        settings::ThemeSelectionDiscriminants::Static => vec![
                            SettingItem {
                                files: USER,
                                title: n!("Theme Name"),
                                description: n!("The name of your selected theme."),
                                field: Box::new(SettingField {
                                                    json_path: Some("theme"),
                                    pick: |settings_content| {
                                        match settings_content.theme.theme.as_ref() {
                                            Some(settings::ThemeSelection::Static(name)) => Some(name),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .theme.get_or_insert_default() {
                                                settings::ThemeSelection::Static(theme_name) => *theme_name = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            }
                        ],
                        settings::ThemeSelectionDiscriminants::Dynamic => vec![
                            SettingItem {
                                files: USER,
                                title: n!("Mode"),
                                description: n!(
                                    "Choose whether to use the selected light or dark theme or to follow your OS appearance configuration."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("theme.mode"),
                                    pick: |settings_content| {
                                        match settings_content.theme.theme.as_ref() {
                                            Some(settings::ThemeSelection::Dynamic { mode, ..}) => Some(mode),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .theme.get_or_insert_default() {
                                                settings::ThemeSelection::Dynamic{ mode, ..} => *mode = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER,
                                title: n!("Light Theme"),
                                description: n!(
                                    "The theme to use when mode is set to light, or when mode is set to system and it is in light mode."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("theme.light"),
                                    pick: |settings_content| {
                                        match settings_content.theme.theme.as_ref() {
                                            Some(settings::ThemeSelection::Dynamic { light, ..}) => Some(light),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .theme.get_or_insert_default() {
                                                settings::ThemeSelection::Dynamic{ light, ..} => *light = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER,
                                title: n!("Dark Theme"),
                                description: n!(
                                    "The theme to use when mode is set to dark, or when mode is set to system and it is in dark mode."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("theme.dark"),
                                    pick: |settings_content| {
                                        match settings_content.theme.theme.as_ref() {
                                            Some(settings::ThemeSelection::Dynamic { dark, ..}) => Some(dark),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .theme.get_or_insert_default() {
                                                settings::ThemeSelection::Dynamic{ dark, ..} => *dark = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            }
                        ],
                    }
                }).collect(),
            }),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Icon Theme"),
                    description: n!(
                        "The custom set of icons Wu will associate with files and directories."
                    ),
                    field: Box::new(SettingField {
                            json_path: Some("icon_theme$"),
                        pick: |settings_content| {
                            Some(&dynamic_variants::<settings::IconThemeSelection>()[
                                settings_content
                                    .theme
                                    .icon_theme
                                    .as_ref()?
                                    .discriminant() as usize])
                        },
                        write: |settings_content, value, app| {
                            let Some(value) = value else {
                                settings_content.theme.icon_theme = None;
                                return;
                            };
                            let settings_value = settings_content.theme.icon_theme.get_or_insert_with(|| {
                                settings::IconThemeSelection::Static(settings::IconThemeName(theme::SYMBOLS_ICON_THEME_NAME.into()))
                            });
                            *settings_value = match value {
                                settings::IconThemeSelectionDiscriminants::Static => {
                                    let name = match settings_value {
                                        settings::IconThemeSelection::Static(_) => return,
                                        settings::IconThemeSelection::Dynamic { mode, light, dark } => {
                                            match mode {
                                                theme_settings::ThemeAppearanceMode::Light => light.clone(),
                                                theme_settings::ThemeAppearanceMode::Dark => dark.clone(),
                                                theme_settings::ThemeAppearanceMode::System => {
                                                    if SystemAppearance::global(app).is_light() {
                                                        light.clone()
                                                    } else {
                                                        dark.clone()
                                                    }
                                                }
                                            }
                                        },
                                    };
                                    settings::IconThemeSelection::Static(name)
                                },
                                settings::IconThemeSelectionDiscriminants::Dynamic => {
                                    let static_name = match settings_value {
                                        settings::IconThemeSelection::Static(theme_name) => theme_name.clone(),
                                        settings::IconThemeSelection::Dynamic {..} => return,
                                    };

                                    settings::IconThemeSelection::Dynamic {
                                        mode: settings::ThemeAppearanceMode::System,
                                        light: static_name.clone(),
                                        dark: static_name,
                                    }
                                },
                            };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(settings_content.theme.icon_theme.as_ref()?.discriminant() as usize)
                },
                fields: dynamic_variants::<settings::IconThemeSelection>().into_iter().map(|variant| {
                    match variant {
                        settings::IconThemeSelectionDiscriminants::Static => vec![
                            SettingItem {
                                files: USER,
                                title: n!("Icon Theme Name"),
                                description: n!("The name of your selected icon theme."),
                                field: Box::new(SettingField {
                                                    json_path: Some("icon_theme$string"),
                                    pick: |settings_content| {
                                        match settings_content.theme.icon_theme.as_ref() {
                                            Some(settings::IconThemeSelection::Static(name)) => Some(name),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .icon_theme.as_mut() {
                                                Some(settings::IconThemeSelection::Static(theme_name)) => *theme_name = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            }
                        ],
                        settings::IconThemeSelectionDiscriminants::Dynamic => vec![
                            SettingItem {
                                files: USER,
                                title: n!("Mode"),
                                description: n!(
                                    "Choose whether to use the selected light or dark icon theme or to follow your OS appearance configuration."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("icon_theme"),
                                    pick: |settings_content| {
                                        match settings_content.theme.icon_theme.as_ref() {
                                            Some(settings::IconThemeSelection::Dynamic { mode, ..}) => Some(mode),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .icon_theme.as_mut() {
                                                Some(settings::IconThemeSelection::Dynamic{ mode, ..}) => *mode = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER,
                                title: n!("Light Icon Theme"),
                                description: n!(
                                    "The icon theme to use when mode is set to light, or when mode is set to system and it is in light mode."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("icon_theme.light"),
                                    pick: |settings_content| {
                                        match settings_content.theme.icon_theme.as_ref() {
                                            Some(settings::IconThemeSelection::Dynamic { light, ..}) => Some(light),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .icon_theme.as_mut() {
                                                Some(settings::IconThemeSelection::Dynamic{ light, ..}) => *light = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER,
                                title: n!("Dark Icon Theme"),
                                description: n!(
                                    "The icon theme to use when mode is set to dark, or when mode is set to system and it is in dark mode."
                                ),
                                field: Box::new(SettingField {
                                                    json_path: Some("icon_theme.dark"),
                                    pick: |settings_content| {
                                        match settings_content.theme.icon_theme.as_ref() {
                                            Some(settings::IconThemeSelection::Dynamic { dark, ..}) => Some(dark),
                                            _ => None
                                        }
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .theme
                                            .icon_theme.as_mut() {
                                                Some(settings::IconThemeSelection::Dynamic{ dark, ..}) => *dark = value,
                                                _ => return
                                            }
                                    },
                                }),
                                metadata: None,
                            }
                        ],
                    }
                }).collect(),
            }),
        ]
    }

    fn buffer_font_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("Buffer Font")),
            setting(
                n!("Font Family"),
                n!("Font family for editor text."),
                settings_field!("buffer_font_family", theme.buffer_font_family),
                USER,
            ),
            setting(
                n!("Font Size"),
                n!("Font size for editor text."),
                settings_field!("buffer_font_size", theme.buffer_font_size),
                USER,
            ),
            setting(
                n!("Font Weight"),
                n!("Font weight for editor text (100-900)."),
                settings_field!("buffer_font_weight", theme.buffer_font_weight),
                USER,
            ),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Line Height"),
                    description: n!("Line height for editor text."),
                    field: Box::new(SettingField {
                        json_path: Some("buffer_line_height$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::BufferLineHeight>()[settings_content
                                    .theme
                                    .buffer_line_height
                                    .as_ref()?
                                    .discriminant()
                                    as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let Some(value) = value else {
                                settings_content.theme.buffer_line_height = None;
                                return;
                            };
                            let settings_value = settings_content
                                .theme
                                .buffer_line_height
                                .get_or_insert_with(|| settings::BufferLineHeight::default());
                            *settings_value = match value {
                                settings::BufferLineHeightDiscriminants::Comfortable => {
                                    settings::BufferLineHeight::Comfortable
                                }
                                settings::BufferLineHeightDiscriminants::Standard => {
                                    settings::BufferLineHeight::Standard
                                }
                                settings::BufferLineHeightDiscriminants::Custom => {
                                    let custom_value =
                                        theme_settings::buffer_line_height_from_settings(
                                            *settings_value,
                                        )
                                        .value();
                                    settings::BufferLineHeight::Custom(custom_value)
                                }
                            };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .theme
                            .buffer_line_height
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::BufferLineHeight>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::BufferLineHeightDiscriminants::Comfortable => vec![],
                        settings::BufferLineHeightDiscriminants::Standard => vec![],
                        settings::BufferLineHeightDiscriminants::Custom => vec![SettingItem {
                            files: USER,
                            title: n!("Custom Line Height"),
                            description: n!("Custom line height value (must be at least 1.0)."),
                            field: Box::new(SettingField {
                                json_path: Some("buffer_line_height"),
                                pick: |settings_content| match settings_content
                                    .theme
                                    .buffer_line_height
                                    .as_ref()
                                {
                                    Some(settings::BufferLineHeight::Custom(value)) => Some(value),
                                    _ => None,
                                },
                                write: |settings_content, value, _| {
                                    let Some(value) = value else {
                                        return;
                                    };
                                    match settings_content.theme.buffer_line_height.as_mut() {
                                        Some(settings::BufferLineHeight::Custom(line_height)) => {
                                            *line_height = f32::max(value, 1.0)
                                        }
                                        _ => return,
                                    }
                                },
                            }),
                            metadata: None,
                        }],
                    })
                    .collect(),
            }),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Font Features"),
                description: n!("The OpenType features to enable for rendering in text buffers."),
                field: Box::new(
                    settings_field!("buffer_font_features", theme.buffer_font_features)
                        .unimplemented(),
                ),
                metadata: None,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Font Fallbacks"),
                description: n!("The font fallbacks to use for rendering in text buffers."),
                field: Box::new(
                    settings_field!("buffer_font_fallbacks", theme.buffer_font_fallbacks)
                        .unimplemented(),
                ),
                metadata: None,
            }),
        ]
    }

    fn ui_font_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("UI Font")),
            setting(
                n!("Font Family"),
                n!("Font family for UI elements."),
                settings_field!("ui_font_family", theme.ui_font_family),
                USER,
            ),
            setting(
                n!("Font Size"),
                n!("Font size for UI elements."),
                settings_field!("ui_font_size", theme.ui_font_size),
                USER,
            ),
            setting(
                n!("Font Weight"),
                n!("Font weight for UI elements (100-900)."),
                settings_field!("ui_font_weight", theme.ui_font_weight),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Font Features"),
                description: n!("The OpenType features to enable for rendering in UI elements."),
                field: Box::new(
                    settings_field!("ui_font_features", theme.ui_font_features).unimplemented(),
                ),
                metadata: None,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Font Fallbacks"),
                description: n!("The font fallbacks to use for rendering in the UI."),
                field: Box::new(
                    settings_field!("ui_font_fallbacks", theme.ui_font_fallbacks).unimplemented(),
                ),
                metadata: None,
            }),
        ]
    }

    fn markdown_preview_font_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Markdown Preview Font")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Family"),
                description: n!(
                    "Font family for the markdown preview. Falls back to the UI font family."
                ),
                field: Box::new(SettingField {
                    json_path: Some("markdown_preview.font_family"),
                    pick: |settings_content| {
                        settings_content
                            .markdown_preview
                            .as_ref()
                            .and_then(|preview| preview.font_family.as_ref())
                            .or(settings_content.theme.markdown_preview_font_family.as_ref())
                            .or(settings_content.theme.ui_font_family.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content.theme.markdown_preview_font_family = None;
                        settings_content
                            .markdown_preview
                            .get_or_insert_default()
                            .font_family = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Code Font Family"),
                description: n!(
                    "Font family for code blocks in the markdown preview. Falls back to the editor font family."
                ),
                field: Box::new(SettingField {
                    json_path: Some("markdown_preview.code_font_family"),
                    pick: |settings_content| {
                        settings_content
                            .markdown_preview
                            .as_ref()
                            .and_then(|preview| preview.code_font_family.as_ref())
                            .or(settings_content
                                .theme
                                .markdown_preview_code_font_family
                                .as_ref())
                            .or(settings_content.theme.buffer_font_family.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content.theme.markdown_preview_code_font_family = None;
                        settings_content
                            .markdown_preview
                            .get_or_insert_default()
                            .code_font_family = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Size"),
                description: n!(
                    "Font size for the markdown preview. Falls back to the editor font size."
                ),
                field: Box::new(SettingField {
                    json_path: Some("markdown_preview.font_size"),
                    pick: |settings_content| {
                        settings_content
                            .markdown_preview
                            .as_ref()
                            .and_then(|preview| preview.font_size.as_ref())
                            .or(settings_content.theme.markdown_preview_font_size.as_ref())
                            .or(settings_content.theme.buffer_font_size.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content.theme.markdown_preview_font_size = None;
                        settings_content
                            .markdown_preview
                            .get_or_insert_default()
                            .font_size = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Heading Font Weight"),
                n!(
                    "Font weight for headings in the markdown preview, in CSS units from 100 to 900."
                ),
                settings_field!("markdown_preview.heading_font_weight", markdown_preview => heading_font_weight),
                USER,
            ),
        ]
    }

    fn text_rendering_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Text Rendering")),
            setting(
                n!("Text Rendering Mode"),
                n!("The text rendering mode to use."),
                settings_field!("text_rendering_mode", workspace.text_rendering_mode),
                USER,
            ),
            setting(
                n!("Display P3"),
                n!("(macOS only) render windows using the Display P3 color space."),
                settings_field!("use_display_p3", workspace.use_display_p3),
                USER,
            ),
        ]
    }

    fn cursor_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("Cursor")),
            setting(
                n!("Multi Cursor Modifier"),
                n!("Modifier key for adding multiple cursors."),
                settings_field!("multi_cursor_modifier", editor.multi_cursor_modifier),
                USER,
            ),
            setting(
                n!("Cursor Blink"),
                n!("Whether the cursor blinks in the editor."),
                settings_field!("cursor_blink", editor.cursor_blink),
                USER,
            ),
            setting(
                n!("Cursor Animation"),
                n!("Whether the cursor smoothly animates when moving around the editor."),
                settings_field!("cursor_animation.enabled", editor.cursor_animation => enabled),
                USER,
            ),
            setting(
                n!("Cursor Shape"),
                n!("Cursor shape for the editor."),
                settings_field!("cursor_shape", editor.cursor_shape),
                USER,
            ),
            setting(
                n!("Hide Mouse"),
                n!("When to hide the mouse cursor."),
                settings_field!("hide_mouse", hide_mouse),
                USER,
            ),
            setting(
                n!("Reduce Motion"),
                n!(
                    "Whether to reduce non-essential motion, such as loading spinners, by rendering them in a static state."
                ),
                settings_field!("reduce_motion", reduce_motion),
                USER,
            ),
        ]
    }

    fn highlighting_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Highlighting")),
            setting(
                n!("Unnecessary Code Fade"),
                n!("How much to fade out unused code (0.0 - 0.9)."),
                settings_field!("unnecessary_code_fade", theme.unnecessary_code_fade),
                USER,
            ),
            setting(
                n!("Current Line Highlight"),
                n!("How to highlight the current line."),
                settings_field!("current_line_highlight", editor.current_line_highlight),
                USER,
            ),
            setting(
                n!("Selection Highlight"),
                n!("Highlight all occurrences of selected text."),
                settings_field!("selection_highlight", editor.selection_highlight),
                USER,
            ),
            setting(
                n!("Rounded Selection"),
                n!("Whether the text selection should have rounded corners."),
                settings_field!("rounded_selection", editor.rounded_selection),
                USER,
            ),
            setting(
                n!("Minimum Contrast For Highlights"),
                n!(
                    "The minimum APCA perceptual contrast to maintain when rendering text over highlight backgrounds."
                ),
                settings_field!(
                    "minimum_contrast_for_highlights",
                    editor.minimum_contrast_for_highlights
                ),
                USER,
            ),
        ]
    }

    fn guides_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Guides")),
            setting(
                n!("Show Wrap Guides"),
                n!("Show wrap guides (vertical rulers)."),
                settings_field!(
                    "show_wrap_guides",
                    project.all_languages.defaults.show_wrap_guides
                ),
                USER | PROJECT,
            ),
            // todo(settings_ui): This needs a custom component
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Wrap Guides"),
                description: n!("Character counts at which to show wrap guides."),
                field: Box::new(
                    settings_field!("wrap_guides", project.all_languages.defaults.wrap_guides)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    let items: Box<[SettingsPageItem]> = concat_sections!(
        language_section(),
        theme_section(),
        buffer_font_section(),
        ui_font_section(),
        markdown_preview_font_section(),
        text_rendering_section(),
        cursor_section(),
        highlighting_section(),
        guides_section(),
    );

    SettingsPage {
        title: n!("Appearance"),
        items,
    }
}

fn keymap_page() -> SettingsPage {
    fn keybindings_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Keybindings")),
            SettingsPageItem::ActionLink(ActionLink {
                title: n!("Edit Keybindings"),
                description: Some(n!("Customize keybindings in the keymap editor.")),
                button_text: n!("Open Keymap"),
                on_click: Arc::new(|settings_window, window, cx| {
                    let Some(original_window) = settings_window.original_window else {
                        return;
                    };
                    original_window
                        .update(cx, |_workspace, original_window, cx| {
                            original_window
                                .dispatch_action(wu_actions::OpenKeymap.boxed_clone(), cx);
                            original_window.activate_window();
                        })
                        .ok();
                    window.remove_window();
                }),
                files: USER,
            }),
        ]
    }

    fn base_keymap_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Base Keymap")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Base Keymap"),
                description: n!("The name of a base set of key bindings to use."),
                field: Box::new(settings_field!("base_keymap", base_keymap)),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }

    let items: Box<[SettingsPageItem]> =
        concat_sections!(keybindings_section(), base_keymap_section(),);

    SettingsPage {
        title: n!("Keymap"),
        items,
    }
}

fn editor_page() -> SettingsPage {
    fn auto_save_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Auto Save")),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Auto Save Mode"),
                    description: n!("When to auto save buffer changes."),
                    field: Box::new(SettingField {
                        json_path: Some("autosave$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::AutosaveSetting>()[settings_content
                                    .workspace
                                    .autosave
                                    .as_ref()?
                                    .discriminant()
                                    as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let Some(value) = value else {
                                settings_content.workspace.autosave = None;
                                return;
                            };
                            let settings_value = settings_content
                                .workspace
                                .autosave
                                .get_or_insert_with(|| settings::AutosaveSetting::Off);
                            *settings_value = match value {
                                settings::AutosaveSettingDiscriminants::Off => {
                                    settings::AutosaveSetting::Off
                                }
                                settings::AutosaveSettingDiscriminants::AfterDelay => {
                                    let milliseconds = match settings_value {
                                        settings::AutosaveSetting::AfterDelay { milliseconds } => {
                                            *milliseconds
                                        }
                                        _ => settings::DelayMs(1000),
                                    };
                                    settings::AutosaveSetting::AfterDelay { milliseconds }
                                }
                                settings::AutosaveSettingDiscriminants::OnFocusChange => {
                                    settings::AutosaveSetting::OnFocusChange
                                }
                                settings::AutosaveSettingDiscriminants::OnWindowChange => {
                                    settings::AutosaveSetting::OnWindowChange
                                }
                            };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(settings_content.workspace.autosave.as_ref()?.discriminant() as usize)
                },
                fields: dynamic_variants::<settings::AutosaveSetting>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::AutosaveSettingDiscriminants::Off => vec![],
                        settings::AutosaveSettingDiscriminants::AfterDelay => vec![SettingItem {
                            files: USER,
                            title: n!("Delay (milliseconds)"),
                            description: n!("Save after inactivity period (in milliseconds)."),
                            field: Box::new(SettingField {
                                json_path: Some("autosave.after_delay.milliseconds"),
                                pick: |settings_content| match settings_content
                                    .workspace
                                    .autosave
                                    .as_ref()
                                {
                                    Some(settings::AutosaveSetting::AfterDelay {
                                        milliseconds,
                                    }) => Some(milliseconds),
                                    _ => None,
                                },
                                write: |settings_content, value, _| {
                                    let Some(value) = value else {
                                        settings_content.workspace.autosave = None;
                                        return;
                                    };
                                    match settings_content.workspace.autosave.as_mut() {
                                        Some(settings::AutosaveSetting::AfterDelay {
                                            milliseconds,
                                        }) => *milliseconds = value,
                                        _ => return,
                                    }
                                },
                            }),
                            metadata: None,
                        }],
                        settings::AutosaveSettingDiscriminants::OnFocusChange => vec![],
                        settings::AutosaveSettingDiscriminants::OnWindowChange => vec![],
                    })
                    .collect(),
            }),
        ]
    }

    fn multibuffer_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("Multibuffer")),
            setting(
                n!("Double Click In Multibuffer"),
                n!("What to do when multibuffer is double-clicked in some of its excerpts."),
                settings_field!(
                    "double_click_in_multibuffer",
                    editor.double_click_in_multibuffer
                ),
                USER,
            ),
            setting(
                n!("Expand Excerpt Lines"),
                n!("How many lines to expand the multibuffer excerpts by default."),
                settings_field!("expand_excerpt_lines", editor.expand_excerpt_lines),
                USER,
            ),
            setting(
                n!("Excerpt Context Lines"),
                n!("How many lines of context to provide in multibuffer excerpts by default."),
                settings_field!("excerpt_context_lines", editor.excerpt_context_lines),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Expand Outlines With Depth"),
                description: n!("Default depth to expand outline items in the current file."),
                field: Box::new(SettingField {
                    json_path: Some("outline_panel.expand_outlines_with_depth"),
                    pick: |settings_content| {
                        settings_content
                            .outline_panel
                            .as_ref()
                            .and_then(|outline_panel| {
                                outline_panel.expand_outlines_with_depth.as_ref()
                            })
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .outline_panel
                            .get_or_insert_default()
                            .expand_outlines_with_depth = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Diff View Style"),
                n!("How to display diffs in the editor."),
                settings_field!("diff_view_style", editor.diff_view_style),
                USER,
            ),
            setting(
                n!("Minimum Split Diff Width"),
                n!(
                    "The minimum width (in columns) at which the split diff view is used. When the editor is narrower, the diff view automatically switches to unified mode. Set to 0 to disable."
                ),
                settings_field!("minimum_split_diff_width", editor.minimum_split_diff_width),
                USER,
            ),
        ]
    }

    fn scrolling_section() -> [SettingsPageItem; 9] {
        [
            SettingsPageItem::SectionHeader(n!("Scrolling")),
            setting(
                n!("Scroll Beyond Last Line"),
                n!("Whether the editor will scroll beyond the last line."),
                settings_field!("scroll_beyond_last_line", editor.scroll_beyond_last_line),
                USER,
            ),
            setting(
                n!("Vertical Scroll Margin"),
                n!("The number of lines to keep above/below the cursor when auto-scrolling."),
                settings_field!("vertical_scroll_margin", editor.vertical_scroll_margin),
                USER,
            ),
            setting(
                n!("Horizontal Scroll Margin"),
                n!(
                    "The number of characters to keep on either side when scrolling with the mouse."
                ),
                settings_field!("horizontal_scroll_margin", editor.horizontal_scroll_margin),
                USER,
            ),
            setting(
                n!("Scroll Sensitivity"),
                n!("Scroll sensitivity multiplier for both horizontal and vertical scrolling."),
                settings_field!("scroll_sensitivity", editor.scroll_sensitivity),
                USER,
            ),
            setting(
                n!("Mouse Wheel Zoom"),
                n!(
                    "Whether to zoom the editor font size with the mouse wheel while holding the primary modifier key."
                ),
                settings_field!("mouse_wheel_zoom", editor.mouse_wheel_zoom),
                USER,
            ),
            setting(
                n!("Fast Scroll Sensitivity"),
                n!(
                    "Fast scroll sensitivity multiplier for both horizontal and vertical scrolling."
                ),
                settings_field!("fast_scroll_sensitivity", editor.fast_scroll_sensitivity),
                USER,
            ),
            setting(
                n!("Autoscroll On Clicks"),
                n!("Whether to scroll when clicking near the edge of the visible text area."),
                settings_field!("autoscroll_on_clicks", editor.autoscroll_on_clicks),
                USER,
            ),
            setting(
                n!("Sticky Scroll"),
                n!("Whether to stick scopes to the top of the editor"),
                settings_field!("sticky_scroll.enabled", editor.sticky_scroll => enabled),
                USER,
            ),
        ]
    }

    fn signature_help_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Signature Help")),
            setting(
                n!("Auto Signature Help"),
                n!("Automatically show a signature help pop-up."),
                settings_field!("auto_signature_help", editor.auto_signature_help),
                USER,
            ),
            setting(
                n!("Show Signature Help After Edits"),
                n!(
                    "Show the signature help pop-up after completions or bracket pairs are inserted."
                ),
                settings_field!(
                    "show_signature_help_after_edits",
                    editor.show_signature_help_after_edits
                ),
                USER,
            ),
            setting(
                n!("Snippet Sort Order"),
                n!("Determines how snippets are sorted relative to other completion items."),
                settings_field!("snippet_sort_order", editor.snippet_sort_order),
                USER,
            ),
        ]
    }

    fn hover_popover_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Hover Popover")),
            setting(
                n!("Enabled"),
                n!(
                    "Show the informational hover box when moving the mouse over symbols in the editor."
                ),
                settings_field!("hover_popover_enabled", editor.hover_popover_enabled),
                USER,
            ),
            // todo(settings ui): add units to this number input
            setting(
                n!("Delay"),
                n!("Time to wait in milliseconds before showing the informational hover box."),
                settings_field!("hover_popover_delay", editor.hover_popover_delay),
                USER,
            ),
            setting(
                n!("Sticky"),
                n!(
                    "Whether the hover popover sticks when the mouse moves toward it, allowing interaction with its contents."
                ),
                settings_field!("hover_popover_sticky", editor.hover_popover_sticky),
                USER,
            ),
            // todo(settings ui): add units to this number input
            setting(
                n!("Hiding Delay"),
                n!(
                    "Time to wait in milliseconds before hiding the hover popover after the mouse moves away."
                ),
                settings_field!(
                    "hover_popover_hiding_delay",
                    editor.hover_popover_hiding_delay
                ),
                USER,
            ),
        ]
    }

    fn drag_and_drop_selection_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Drag And Drop Selection")),
            setting(
                n!("Enabled"),
                n!("Enable drag and drop selection."),
                settings_field!("drag_and_drop_selection.enabled", editor.drag_and_drop_selection => enabled),
                USER,
            ),
            setting(
                n!("Delay"),
                n!("Delay in milliseconds before drag and drop selection starts."),
                settings_field!("drag_and_drop_selection.delay", editor.drag_and_drop_selection => delay),
                USER,
            ),
        ]
    }

    fn gutter_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("Gutter")),
            setting(
                n!("Show Line Numbers"),
                n!("Show line numbers in the gutter."),
                settings_field!("gutter.line_numbers", editor.gutter => line_numbers),
                USER,
            ),
            setting(
                n!("Relative Line Numbers"),
                n!(
                    "Controls line number display in the editor's gutter. \"disabled\" shows absolute line numbers, \"enabled\" shows relative line numbers for each absolute line, and \"wrapped\" shows relative line numbers for every line, absolute or wrapped."
                ),
                settings_field!("relative_line_numbers", editor.relative_line_numbers),
                USER,
            ),
            setting(
                n!("Show Runnables"),
                n!("Show runnable buttons in the gutter."),
                settings_field!("gutter.runnables", editor.gutter => runnables),
                USER,
            ),
            setting(
                n!("Show Breakpoints"),
                n!("Show breakpoints in the gutter."),
                settings_field!("gutter.breakpoints", editor.gutter => breakpoints),
                USER,
            ),
            setting(
                n!("Show Bookmarks"),
                n!("Show bookmarks in the gutter."),
                settings_field!("gutter.bookmarks", editor.gutter => bookmarks),
                USER,
            ),
            setting(
                n!("Show Folds"),
                n!("Show code folding controls in the gutter."),
                settings_field!("gutter.folds", editor.gutter => folds),
                USER,
            ),
            setting(
                n!("Min Line Number Digits"),
                n!("Minimum number of characters to reserve space for in the gutter."),
                settings_field!("gutter.min_line_number_digits", editor.gutter => min_line_number_digits),
                USER,
            ),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    title: n!("Git Gutter Width"),
                    description: n!(
                        "Width of the git diff indicators in the gutter. Default scales with the buffer font size."
                    ),
                    field: Box::new(SettingField {
                        json_path: Some("gutter.git_gutter_width$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::GitGutterWidth>()[settings_content
                                    .editor
                                    .gutter
                                    .as_ref()?
                                    .git_gutter_width
                                    .as_ref()?
                                    .discriminant()
                                    as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let gutter = settings_content.editor.gutter.get_or_insert_default();
                            gutter.git_gutter_width = value.map(|value| match value {
                                settings::GitGutterWidthDiscriminants::Default => {
                                    settings::GitGutterWidth::Default
                                }
                                settings::GitGutterWidthDiscriminants::Custom => {
                                    let width = match gutter.git_gutter_width {
                                        Some(settings::GitGutterWidth::Custom(width)) => {
                                            settings::PixelSetting(*width)
                                        }
                                        _ => settings::PixelSetting(3.0),
                                    };
                                    settings::GitGutterWidth::Custom(width)
                                }
                            });
                        },
                    }),
                    metadata: None,
                    files: USER,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .editor
                            .gutter
                            .as_ref()?
                            .git_gutter_width
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::GitGutterWidth>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::GitGutterWidthDiscriminants::Default => vec![],
                        settings::GitGutterWidthDiscriminants::Custom => vec![SettingItem {
                            files: USER,
                            title: n!("Custom Width"),
                            description: n!("Width in pixels of the git diff indicators."),
                            field: Box::new(SettingField {
                                json_path: Some("gutter.git_gutter_width"),
                                pick: |settings_content| match settings_content
                                    .editor
                                    .gutter
                                    .as_ref()
                                    .and_then(|gutter| gutter.git_gutter_width.as_ref())
                                {
                                    Some(settings::GitGutterWidth::Custom(value)) => Some(value),
                                    _ => None,
                                },
                                write: |settings_content, value, _| {
                                    let Some(value) = value else {
                                        return;
                                    };
                                    if let Some(settings::GitGutterWidth::Custom(width)) =
                                        settings_content
                                            .editor
                                            .gutter
                                            .as_mut()
                                            .and_then(|gutter| gutter.git_gutter_width.as_mut())
                                    {
                                        *width = value;
                                    }
                                },
                            }),
                            metadata: None,
                        }],
                    })
                    .collect(),
            }),
            setting(
                n!("Inline Code Actions"),
                n!("Show code action button at start of buffer line."),
                settings_field!("inline_code_actions", editor.inline_code_actions),
                USER,
            ),
        ]
    }

    fn scrollbar_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("Scrollbar")),
            setting(
                n!("Show"),
                n!("When to show the scrollbar in the editor."),
                settings_field!("scrollbar", editor.scrollbar => show),
                USER,
            ),
            setting(
                n!("Cursors"),
                n!("Show cursor positions in the scrollbar."),
                settings_field!("scrollbar.cursors", editor.scrollbar => cursors),
                USER,
            ),
            setting(
                n!("Git Diff"),
                n!("Show Git diff indicators in the scrollbar."),
                settings_field!("scrollbar.git_diff", editor.scrollbar => git_diff),
                USER,
            ),
            setting(
                n!("Search Results"),
                n!("Show buffer search result indicators in the scrollbar."),
                settings_field!("scrollbar.search_results", editor.scrollbar => search_results),
                USER,
            ),
            setting(
                n!("Selected Text"),
                n!("Show selected text occurrences in the scrollbar."),
                settings_field!("scrollbar.selected_text", editor.scrollbar => selected_text),
                USER,
            ),
            setting(
                n!("Selected Symbol"),
                n!("Show selected symbol occurrences in the scrollbar."),
                settings_field!("scrollbar.selected_symbol", editor.scrollbar => selected_symbol),
                USER,
            ),
            setting(
                n!("Diagnostics"),
                n!("Which diagnostic indicators to show in the scrollbar."),
                settings_field!("scrollbar.diagnostics", editor.scrollbar => diagnostics),
                USER,
            ),
            setting(
                n!("Horizontal Scrollbar"),
                n!("When false, forcefully disables the horizontal scrollbar."),
                settings_field!("scrollbar.axes.horizontal", editor.scrollbar => axes => horizontal),
                USER,
            ),
            setting(
                n!("Vertical Scrollbar"),
                n!("When false, forcefully disables the vertical scrollbar."),
                settings_field!("scrollbar.axes.vertical", editor.scrollbar => axes => vertical),
                USER,
            ),
        ]
    }

    fn minimap_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("Minimap")),
            setting(
                n!("Show"),
                n!("When to show the minimap in the editor."),
                settings_field!("minimap.show", editor.minimap => show),
                USER,
            ),
            setting(
                n!("Display In"),
                n!("Where to show the minimap in the editor."),
                settings_field!("minimap.display_in", editor.minimap => display_in),
                USER,
            ),
            setting(
                n!("Thumb"),
                n!("When to show the minimap thumb."),
                settings_field!("minimap.thumb", editor.minimap => thumb),
                USER,
            ),
            setting(
                n!("Thumb Border"),
                n!("Border style for the minimap's scrollbar thumb."),
                settings_field!("minimap.thumb_border", editor.minimap => thumb_border),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Current Line Highlight"),
                description: n!("How to highlight the current line in the minimap."),
                field: Box::new(SettingField {
                    json_path: Some("minimap.current_line_highlight"),
                    pick: |settings_content| {
                        settings_content
                            .editor
                            .minimap
                            .as_ref()
                            .and_then(|minimap| minimap.current_line_highlight.as_ref())
                            .or(settings_content.editor.current_line_highlight.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .editor
                            .minimap
                            .get_or_insert_default()
                            .current_line_highlight = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Max Width Columns"),
                n!("Maximum number of columns to display in the minimap."),
                settings_field!("minimap.max_width_columns", editor.minimap => max_width_columns),
                USER,
            ),
        ]
    }

    fn toolbar_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Toolbar")),
            setting(
                n!("Breadcrumbs"),
                n!("Show breadcrumbs."),
                settings_field!("toolbar.breadcrumbs", editor.toolbar => breadcrumbs),
                USER,
            ),
            setting(
                n!("Quick Actions"),
                n!("Show quick action buttons (e.g., search, selection, editor controls, etc.)."),
                settings_field!("toolbar.quick_actions", editor.toolbar => quick_actions),
                USER,
            ),
            setting(
                n!("Selections Menu"),
                n!("Show the selections menu in the editor toolbar."),
                settings_field!("toolbar.selections_menu", editor.toolbar => selections_menu),
                USER,
            ),
            setting(
                n!("Code Actions"),
                n!("Show code action buttons in the editor toolbar."),
                settings_field!("toolbar.code_actions", editor.toolbar => code_actions),
                USER,
            ),
        ]
    }

    let items = concat_sections!(
        auto_save_section(),
        multibuffer_section(),
        scrolling_section(),
        signature_help_section(),
        hover_popover_section(),
        drag_and_drop_selection_section(),
        gutter_section(),
        scrollbar_section(),
        minimap_section(),
        toolbar_section(),
        language_settings_data(),
    );

    SettingsPage {
        title: n!("Editor"),
        items: items,
    }
}

fn languages_and_tools_page(cx: &App) -> SettingsPage {
    fn file_types_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("File Types")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("File Type Associations"),
                description: n!(
                    "A mapping from languages to files and file extensions that should be treated as that language."
                ),
                field: Box::new(
                    settings_field!("file_type_associations", project.all_languages.file_types)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn diagnostics_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Diagnostics")),
            setting(
                n!("Max Severity"),
                n!("Which level to use to filter out diagnostics displayed in the editor."),
                settings_field!("diagnostics_max_severity", editor.diagnostics_max_severity),
                USER,
            ),
            setting(
                n!("Include Warnings"),
                n!("Whether to show warnings or not by default."),
                settings_field!("diagnostics.include_warnings", diagnostics => include_warnings),
                USER,
            ),
        ]
    }

    fn inline_diagnostics_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Inline Diagnostics")),
            setting(
                n!("Enabled"),
                n!("Whether to show diagnostics inline or not."),
                settings_field!("diagnostics.inline.enabled", diagnostics => inline => enabled),
                USER,
            ),
            setting(
                n!("Update Debounce"),
                n!(
                    "The delay in milliseconds to show inline diagnostics after the last diagnostic update."
                ),
                settings_field!("diagnostics.inline.update_debounce_ms", diagnostics => inline => update_debounce_ms),
                USER,
            ),
            setting(
                n!("Padding"),
                n!(
                    "The amount of padding between the end of the source line and the start of the inline diagnostic."
                ),
                settings_field!("diagnostics.inline.padding", diagnostics => inline => padding),
                USER,
            ),
            setting(
                n!("Minimum Column"),
                n!("The minimum column at which to display inline diagnostics."),
                settings_field!("diagnostics.inline.min_column", diagnostics => inline => min_column),
                USER,
            ),
        ]
    }

    fn lsp_pull_diagnostics_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("LSP Pull Diagnostics")),
            setting(
                n!("Enabled"),
                n!("Whether to pull for language server-powered diagnostics or not."),
                settings_field!("diagnostics.lsp_pull_diagnostics.enabled", diagnostics => lsp_pull_diagnostics => enabled),
                USER,
            ),
            // todo(settings_ui): Needs unit
            setting(
                n!("Debounce"),
                n!("Minimum time to wait before pulling diagnostics from the language server(s)."),
                settings_field!("diagnostics.lsp_pull_diagnostics.debounce_ms", diagnostics => lsp_pull_diagnostics => debounce_ms),
                USER,
            ),
        ]
    }

    fn lsp_highlights_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("LSP Highlights")),
            setting(
                n!("Debounce"),
                n!("The debounce delay before querying highlights from the language."),
                settings_field!("lsp_highlight_debounce", editor.lsp_highlight_debounce),
                USER,
            ),
        ]
    }

    fn languages_list_section(cx: &App) -> Box<[SettingsPageItem]> {
        // todo(settings_ui): Refresh on extension (un)/installed
        // Note that `crates/json_schema_store` solves the same problem, there is probably a way to unify the two
        std::iter::once(SettingsPageItem::SectionHeader(n!("Languages")))
            .chain(all_language_names(cx).into_iter().map(|language_name| {
                let link = format!("languages.{language_name}");
                SettingsPageItem::SubPageLink(SubPageLink {
                    title: language_name,
                    r#type: crate::SubPageType::Language,
                    description: None,
                    search_aliases: &[],
                    json_path: Some(link.leak()),
                    in_json: true,
                    files: USER | PROJECT,
                    render: |this, scroll_handle, window, cx| {
                        let items: Box<[SettingsPageItem]> = concat_sections!(
                            language_settings_data(),
                            non_editor_language_settings_data(),
                        );
                        this.render_sub_page_items(
                            items.iter().enumerate(),
                            scroll_handle,
                            window,
                            cx,
                        )
                        .into_any_element()
                    },
                })
            }))
            .collect()
    }

    SettingsPage {
        title: n!("Languages & Tools"),
        items: {
            concat_sections!(
                non_editor_language_settings_data(),
                file_types_section(),
                diagnostics_section(),
                inline_diagnostics_section(),
                lsp_pull_diagnostics_section(),
                lsp_highlights_section(),
                languages_list_section(cx),
            )
        },
    }
}

fn search_and_files_page() -> SettingsPage {
    fn search_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("Search")),
            setting(
                n!("Whole Word"),
                n!("Search for whole words by default."),
                settings_field!("search.whole_word", editor.search => whole_word),
                USER,
            ),
            setting(
                n!("Case Sensitive"),
                n!("Search case-sensitively by default."),
                settings_field!("search.case_sensitive", editor.search => case_sensitive),
                USER,
            ),
            setting(
                n!("Use Smartcase Search"),
                n!(
                    "Whether to automatically enable case-sensitive search based on the search query."
                ),
                settings_field!("use_smartcase_search", editor.use_smartcase_search),
                USER,
            ),
            setting(
                n!("Include Ignored"),
                n!("Include ignored files in search results by default."),
                settings_field!("search.include_ignored", editor.search => include_ignored),
                USER,
            ),
            setting(
                n!("Regex"),
                n!("Use regex search by default."),
                settings_field!("search.regex", editor.search => regex),
                USER,
            ),
            setting(
                n!("Search Wrap"),
                n!("Whether the editor search results will loop."),
                settings_field!("search_wrap", editor.search_wrap),
                USER,
            ),
            setting(
                n!("Center on Match"),
                n!("Whether to center the current match in the editor"),
                settings_field!("editor.search.center_on_match", editor.search => center_on_match),
                USER,
            ),
            setting(
                n!("Search on Type"),
                n!("Start searching as you type in project search, without pressing Enter."),
                settings_field!("editor.search.search_on_type", editor.search => search_on_type),
                USER,
            ),
            setting(
                n!("Seed Search Query From Cursor"),
                n!("When to populate a new search's query based on the text under the cursor."),
                settings_field!(
                    "seed_search_query_from_cursor",
                    editor.seed_search_query_from_cursor
                ),
                USER,
            ),
        ]
    }

    fn file_finder_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("File Finder")),
            // todo: null by default
            setting(
                n!("Include Ignored in Search"),
                n!("Use gitignored files when searching."),
                settings_field!("file_finder.include_ignored", file_finder => include_ignored),
                USER,
            ),
            setting(
                n!("File Icons"),
                n!("Show file icons in the file finder."),
                settings_field!("file_finder.file_icons", file_finder => file_icons),
                USER,
            ),
            setting(
                n!("Skip Focus For Active In Search"),
                n!(
                    "Whether the file finder should skip focus for the active file in search results."
                ),
                settings_field!("file_finder.skip_focus_for_active_in_search", file_finder => skip_focus_for_active_in_search),
                USER,
            ),
            setting(
                n!("Prefill Query From Selection"),
                n!(
                    "Whether to pre-fill the file finder's query with the text selected in the focused item (e.g. an editor or a terminal)."
                ),
                settings_field!("file_finder.prefill_query_from_selection", file_finder => prefill_query_from_selection),
                USER,
            ),
        ]
    }

    fn file_scan_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("File Scan")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("File Scan Exclusions"),
                description: n!(
                    "Files or globs of files that will be excluded by Wu entirely. They will be skipped during file scans, file searches, and not be displayed in the project file tree. Takes precedence over \"File Scan Inclusions\""
                ),
                field: Box::new(
                    settings_field!(
                        "file_scan_exclusions",
                        project.worktree.file_scan_exclusions
                    )
                    .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("File Scan Inclusions"),
                description: n!(
                    "Files or globs of files that will be included by Wu, even when ignored by git. This is useful for files that are not tracked by git, but are still important to your project. Note that globs that are overly broad can slow down Wu's file scanning. \"File Scan Exclusions\" takes precedence over these inclusions"
                ),
                field: Box::new(
                    settings_field!(
                        "file_scan_inclusions",
                        project.worktree.file_scan_inclusions
                    )
                    .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("File Scan Depth"),
                n!(
                    "Maximum directory depth to eagerly index outside of git repositories; contents of directories at this depth or deeper are indexed on demand. Repositories rooted shallower than this depth are always indexed fully. In projects that are not rooted at a git repository, repositories directly inside a root folder activate their git features immediately; deeper ones activate on first use. 0 means no limit and activates all git repositories immediately"
                ),
                settings_field!("file_scan_depth", project.worktree.file_scan_depth),
                USER | PROJECT,
            ),
            setting(
                n!("Scan Symbolic Links"),
                n!("When to scan content of linked directories"),
                settings_field!("scan_symlinks", project.worktree.scan_symlinks),
                USER,
            ),
            setting(
                n!("Restore File State"),
                n!("Restore previous file state when reopening."),
                settings_field!("restore_on_file_reopen", workspace.restore_on_file_reopen),
                USER,
            ),
            setting(
                n!("Close on File Delete"),
                n!("Automatically close files that have been deleted."),
                settings_field!("close_on_file_delete", workspace.close_on_file_delete),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("Search & Files"),
        items: concat_sections![search_section(), file_finder_section(), file_scan_section()],
    }
}

fn window_and_layout_page() -> SettingsPage {
    fn activity_bar_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Activity Bar")),
            setting(
                n!("Show Activity Bar"),
                n!("Show the activity bar with the dock panel buttons on the side of the window."),
                settings_field!("activity_bar.show", activity_bar => show),
                USER,
            ),
            setting(
                n!("Activity Bar Position"),
                n!("Which side of the window the activity bar is on."),
                settings_field!("activity_bar.position", activity_bar => position),
                USER,
            ),
            setting(
                n!("Icon Size"),
                n!("Size of the activity bar icons, in pixels."),
                settings_field!("activity_bar.icon_size", activity_bar => icon_size),
                USER,
            ),
        ]
    }

    fn status_bar_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("Status Bar")),
            setting(
                n!("Project Panel Button"),
                n!("Show the project panel button in the status bar."),
                settings_field!("project_panel.button", project_panel => button),
                USER,
            ),
            setting(
                n!("Active Language Button"),
                n!("Show the active language button in the status bar."),
                settings_field!("status_bar.active_language_button", status_bar => active_language_button),
                USER,
            ),
            setting(
                n!("Active Encoding Button"),
                n!("Control when to show the active encoding in the status bar."),
                settings_field!("status_bar.active_encoding_button", status_bar => active_encoding_button),
                USER,
            ),
            setting(
                n!("Cursor Position Button"),
                n!("Show the cursor position button in the status bar."),
                settings_field!("status_bar.cursor_position_button", status_bar => cursor_position_button),
                USER,
            ),
            setting(
                n!("Line Endings Button"),
                n!("Show the active line endings button in the status bar."),
                settings_field!("status_bar.line_endings_button", status_bar => line_endings_button),
                USER,
            ),
            setting(
                n!("Terminal Button"),
                n!("Show the terminal button in the status bar."),
                settings_field!("terminal.button", terminal => button),
                USER,
            ),
            setting(
                n!("Diagnostics Button"),
                n!("Show the project diagnostics button in the status bar."),
                settings_field!("diagnostics.button", diagnostics => button),
                USER,
            ),
            setting(
                n!("Debugger Button"),
                n!("Show the debugger button in the status bar."),
                settings_field!("debugger.button", debugger => button),
                USER,
            ),
            setting(
                n!("Active File Name"),
                n!("Show the name of the active file in the status bar."),
                settings_field!("status_bar.show_active_file", status_bar => show_active_file),
                USER,
            ),
        ]
    }

    fn title_bar_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Title Bar")),
            setting(
                n!("Show Branch Status Icon"),
                n!("Show git status indicators on the branch icon in the titlebar."),
                settings_field!("title_bar.show_branch_status_icon", title_bar => show_branch_status_icon),
                USER,
            ),
            setting(
                n!("Show Branch Name"),
                n!("Show the branch name button in the titlebar."),
                settings_field!("title_bar.show_branch_name", title_bar => show_branch_name),
                USER,
            ),
            setting(
                n!("Show Worktree Name"),
                n!("Show the worktree name button in the titlebar."),
                settings_field!("title_bar.show_worktree_name", title_bar => show_worktree_name),
                USER,
            ),
            setting(
                n!("Show Project Items"),
                n!("Show the project host and name in the titlebar."),
                settings_field!("title_bar.show_project_items", title_bar => show_project_items),
                USER,
            ),
            setting(
                n!("Show Onboarding Banner"),
                n!("Show banners announcing new features in the titlebar."),
                settings_field!("title_bar.show_onboarding_banner", title_bar => show_onboarding_banner),
                USER,
            ),
            setting(
                n!("Show Menus"),
                n!("Show the menus in the titlebar."),
                settings_field!("title_bar.show_menus", title_bar => show_menus),
                USER,
            ),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Button Layout"),
                    description: n!(
                        "(Linux only) choose how window control buttons are laid out in the titlebar."
                    ),
                    field: Box::new(SettingField {
                        json_path: Some("title_bar.button_layout$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::WindowButtonLayoutContent>()
                                    [settings_content
                                        .title_bar
                                        .as_ref()?
                                        .button_layout
                                        .as_ref()?
                                        .discriminant()
                                        as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let Some(value) = value else {
                                settings_content
                                    .title_bar
                                    .get_or_insert_default()
                                    .button_layout = None;
                                return;
                            };

                            let current_custom_layout = settings_content
                                .title_bar
                                .as_ref()
                                .and_then(|title_bar| title_bar.button_layout.as_ref())
                                .and_then(|button_layout| match button_layout {
                                    settings::WindowButtonLayoutContent::Custom(layout) => {
                                        Some(layout.clone())
                                    }
                                    _ => None,
                                });

                            let button_layout = match value {
                                settings::WindowButtonLayoutContentDiscriminants::PlatformDefault => {
                                    settings::WindowButtonLayoutContent::PlatformDefault
                                }
                                settings::WindowButtonLayoutContentDiscriminants::Standard => {
                                    settings::WindowButtonLayoutContent::Standard
                                }
                                settings::WindowButtonLayoutContentDiscriminants::Custom => {
                                    settings::WindowButtonLayoutContent::Custom(
                                        current_custom_layout.unwrap_or_else(|| {
                                            "close:minimize,maximize".to_string()
                                        }),
                                    )
                                }
                            };

                            settings_content
                                .title_bar
                                .get_or_insert_default()
                                .button_layout = Some(button_layout);
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .title_bar
                            .as_ref()?
                            .button_layout
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::WindowButtonLayoutContent>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::WindowButtonLayoutContentDiscriminants::PlatformDefault => {
                            vec![]
                        }
                        settings::WindowButtonLayoutContentDiscriminants::Standard => vec![],
                        settings::WindowButtonLayoutContentDiscriminants::Custom => {
                            vec![SettingItem {
                                files: USER,
                                title: n!("Custom Button Layout"),
                                description: n!(
                                    "GNOME-style layout string such as \"close:minimize,maximize\"."
                                ),
                                field: Box::new(SettingField {
                                    json_path: Some("title_bar.button_layout"),
                                    pick: |settings_content| match settings_content
                                        .title_bar
                                        .as_ref()?
                                        .button_layout
                                        .as_ref()?
                                    {
                                        settings::WindowButtonLayoutContent::Custom(layout) => {
                                            Some(layout)
                                        }
                                        _ => DEFAULT_EMPTY_STRING,
                                    },
                                    write: |settings_content, value, _| {
                                        settings_content
                                            .title_bar
                                            .get_or_insert_default()
                                            .button_layout =
                                            value.map(settings::WindowButtonLayoutContent::Custom);
                                    },
                                }),
                                metadata: Some(Box::new(SettingsFieldMetadata {
                                    placeholder: Some("close:minimize,maximize"),
                                    ..Default::default()
                                })),
                            }]
                        }
                    })
                    .collect(),
            }),
        ]
    }

    fn tab_bar_section() -> [SettingsPageItem; 9] {
        [
            SettingsPageItem::SectionHeader(n!("Tab Bar")),
            setting(
                n!("Show Tab Bar"),
                n!("Show the tab bar in the editor."),
                settings_field!("tab_bar.show", tab_bar => show),
                USER,
            ),
            setting(
                n!("Show Git Status In Tabs"),
                n!("Show the Git file status on a tab item."),
                settings_field!("tabs.git_status", tabs => git_status),
                USER,
            ),
            setting(
                n!("Show File Icons In Tabs"),
                n!("Show the file icon for a tab."),
                settings_field!("tabs.file_icons", tabs => file_icons),
                USER,
            ),
            setting(
                n!("Tab Close Position"),
                n!("Position of the close button in a tab."),
                settings_field!("tabs.close_position", tabs => close_position),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Maximum Tabs"),
                description: n!("Maximum open tabs in a pane. Will not close an unsaved tab."),
                // todo(settings_ui): The default for this value is null and it's use in code
                // is complex, so I'm going to come back to this later
                field: Box::new(settings_field!("max_tabs", workspace.max_tabs).unimplemented()),
                metadata: None,
            }),
            setting(
                n!("Show Navigation History Buttons"),
                n!("Show the navigation history buttons in the tab bar."),
                settings_field!("tab_bar.show_nav_history_buttons", tab_bar => show_nav_history_buttons),
                USER,
            ),
            setting(
                n!("Show Tab Bar Buttons"),
                n!("Show the tab bar buttons (New, Split Pane, Zoom)."),
                settings_field!("tab_bar.show_tab_bar_buttons", tab_bar => show_tab_bar_buttons),
                USER,
            ),
            setting(
                n!("Pinned Tabs Layout"),
                n!("Show pinned tabs in a separate row above unpinned tabs."),
                settings_field!("tab_bar.show_pinned_tabs_in_separate_row", tab_bar => show_pinned_tabs_in_separate_row),
                USER,
            ),
        ]
    }

    fn tab_settings_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Tab Settings")),
            setting(
                n!("Activate On Close"),
                n!("What to do after closing the current tab."),
                settings_field!("tabs.activate_on_close", tabs => activate_on_close),
                USER,
            ),
            setting(
                n!("Tab Show Diagnostics"),
                n!("Which files containing diagnostic errors/warnings to mark in the tabs."),
                settings_field!("tabs.show_diagnostics", tabs => show_diagnostics),
                USER,
            ),
            setting(
                n!("Show Close Button"),
                n!("Controls the appearance behavior of the tab's close button."),
                settings_field!("tabs.show_close_button", tabs => show_close_button),
                USER,
            ),
        ]
    }

    fn preview_tabs_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Preview Tabs")),
            setting(
                n!("Preview Tabs Enabled"),
                n!("Show opened editors as preview tabs."),
                settings_field!("preview_tabs.enabled", preview_tabs => enabled),
                USER,
            ),
            setting(
                n!("Enable Preview From Project Panel"),
                n!(
                    "Whether to open tabs in preview mode when opened from the project panel with a single click or the Open action."
                ),
                settings_field!("preview_tabs.enable_preview_from_project_panel", preview_tabs => enable_preview_from_project_panel),
                USER,
            ),
            setting(
                n!("Enable Preview From File Finder"),
                n!("Whether to open tabs in preview mode when selected from the file finder."),
                settings_field!("preview_tabs.enable_preview_from_file_finder", preview_tabs => enable_preview_from_file_finder),
                USER,
            ),
            setting(
                n!("Enable Preview From Multibuffer"),
                n!("Whether to open tabs in preview mode when opened from a multibuffer."),
                settings_field!("preview_tabs.enable_preview_from_multibuffer", preview_tabs => enable_preview_from_multibuffer),
                USER,
            ),
            setting(
                n!("Enable Preview Multibuffer From Code Navigation"),
                n!(
                    "Whether to open tabs in preview mode when code navigation is used to open a multibuffer."
                ),
                settings_field!("preview_tabs.enable_preview_multibuffer_from_code_navigation", preview_tabs => enable_preview_multibuffer_from_code_navigation),
                USER,
            ),
            setting(
                n!("Enable Preview File From Code Navigation"),
                n!(
                    "Whether to open tabs in preview mode when code navigation is used to open a single file."
                ),
                settings_field!("preview_tabs.enable_preview_file_from_code_navigation", preview_tabs => enable_preview_file_from_code_navigation),
                USER,
            ),
            setting(
                n!("Enable Keep Preview On Code Navigation"),
                n!(
                    "Whether to keep tabs in preview mode when code navigation is used to navigate away from them. If `enable_preview_file_from_code_navigation` or `enable_preview_multibuffer_from_code_navigation` is also true, the new tab may replace the existing one."
                ),
                settings_field!("preview_tabs.enable_keep_preview_on_code_navigation", preview_tabs => enable_keep_preview_on_code_navigation),
                USER,
            ),
        ]
    }

    fn layout_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Layout")),
            setting(
                n!("Bottom Dock Layout"),
                n!("Layout mode for the bottom dock."),
                settings_field!("bottom_dock_layout", workspace.bottom_dock_layout),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Centered Layout Left Padding"),
                description: n!("Left padding for centered layout."),
                field: Box::new(
                    settings_field!("centered_layout.left_padding", workspace.centered_layout => left_padding),
                ),
                metadata: None,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Centered Layout Right Padding"),
                description: n!("Right padding for centered layout."),
                field: Box::new(
                    settings_field!("centered_layout.right_padding", workspace.centered_layout => right_padding),
                ),
                metadata: None,
            }),
            setting(
                n!("Focus Follows Mouse"),
                n!("Whether to change focus to a pane when the mouse hovers over it."),
                settings_field!("focus_follows_mouse.enabled", workspace.focus_follows_mouse => enabled),
                USER,
            ),
            setting(
                n!("Focus Follows Mouse Debounce ms"),
                n!("Amount of time to wait before changing focus."),
                settings_field!("focus_follows_mouse.debounce_ms", workspace.focus_follows_mouse => debounce_ms),
                USER,
            ),
        ]
    }

    fn window_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Window")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Title Format"),
                description: n!(
                    "Window title template. Available variables are `${projectName}`, `${fileName}`, `${filePath}`, `${relativePath}`, `${fileStem}`, `${remoteName}`, `${remoteHost}`, `${appName}`, `${branch}`, and `${separator}`. `${separator}` is omitted when adjacent variables are empty, but literal text is preserved. If the template renders to nothing, the default template is used instead."
                ),
                field: Box::new(SettingField {
                    json_path: Some("window_title_format"),
                    pick: |settings_content| {
                        settings_content.workspace.window_title_format.as_ref()
                    },
                    write: |settings_content, value, _| {
                        settings_content.workspace.window_title_format =
                            value.filter(|format| !format.is_empty());
                    },
                }),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    placeholder: Some("${projectName}${separator}${fileName}"),
                    ..Default::default()
                })),
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Title Separator"),
                description: n!(
                    "String substituted for `${separator}` in the window title format. Include any surrounding whitespace in the value."
                ),
                field: Box::new(settings_field!(
                    "window_title_separator",
                    workspace.window_title_separator
                )),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    placeholder: Some(" — "),
                    ..Default::default()
                })),
                files: USER,
            }),
            // todo(settings_ui): Should we filter by platform.as_ref()?
            setting(
                n!("Use System Window Tabs"),
                n!("(macOS only) whether to allow Windows to tab together."),
                settings_field!("use_system_window_tabs", workspace.use_system_window_tabs),
                USER,
            ),
            setting(
                n!("Fullscreen Mode"),
                n!("(macOS only) which fullscreen mode the toggle fullscreen action enters."),
                settings_field!("fullscreen_mode", workspace.fullscreen_mode),
                USER,
            ),
            setting(
                n!("Window Decorations"),
                n!("(Linux only) whether Wu or your compositor should draw window decorations."),
                settings_field!("window_decorations", workspace.window_decorations),
                USER,
            ),
        ]
    }

    fn pane_modifiers_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Pane Modifiers")),
            setting(
                n!("Inactive Opacity"),
                n!("Opacity of inactive panels (0.0 - 1.0)."),
                settings_field!("active_pane_modifiers.inactive_opacity", workspace.active_pane_modifiers => inactive_opacity),
                USER,
            ),
            setting(
                n!("Border Size"),
                n!("Size of the border surrounding the active pane."),
                settings_field!("active_pane_modifiers.border_size", workspace.active_pane_modifiers => border_size),
                USER,
            ),
            setting(
                n!("Zoomed Padding"),
                n!("Show padding for zoomed panes."),
                settings_field!("zoomed_padding", workspace.zoomed_padding),
                USER,
            ),
            setting(
                n!("Close Panel on Toggle"),
                n!(
                    "Whether invoking a panel's ToggleFocus action while it's already focused closes the panel, instead of just moving focus back to the editor."
                ),
                settings_field!("close_panel_on_toggle", workspace.close_panel_on_toggle),
                USER,
            ),
        ]
    }

    fn pane_split_direction_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Pane Split Direction")),
            setting(
                n!("Vertical Split Direction"),
                n!("Direction to split vertically."),
                settings_field!(
                    "pane_split_direction_vertical",
                    workspace.pane_split_direction_vertical
                ),
                USER,
            ),
            setting(
                n!("Horizontal Split Direction"),
                n!("Direction to split horizontally."),
                settings_field!(
                    "pane_split_direction_horizontal",
                    workspace.pane_split_direction_horizontal
                ),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("Window & Layout"),
        items: concat_sections![
            activity_bar_section(),
            status_bar_section(),
            title_bar_section(),
            tab_bar_section(),
            tab_settings_section(),
            preview_tabs_section(),
            layout_section(),
            window_section(),
            pane_modifiers_section(),
            pane_split_direction_section(),
        ],
    }
}

fn panels_page() -> SettingsPage {
    fn project_panel_section() -> [SettingsPageItem; 31] {
        [
            SettingsPageItem::SectionHeader(n!("Project Panel")),
            setting(
                n!("Project Panel Dock"),
                n!("Where to dock the project panel."),
                settings_field!("project_panel.dock", project_panel => dock),
                USER,
            ),
            setting(
                n!("Project Panel Default Width"),
                n!("Default width of the project panel in pixels."),
                settings_field!("project_panel.default_width", project_panel => default_width),
                USER,
            ),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    title: n!("Project Panel Title Tooltips Delay"),
                    description: n!(
                        "Delay in milliseconds before tooltips appear for project panel titles."
                    ),
                    field: Box::new(SettingField {
                        json_path: Some("project_panel.title_tooltip_delay$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::ProjectPanelTitleTooltipDelay>()
                                    [settings_content
                                        .project_panel
                                        .as_ref()?
                                        .title_tooltip_delay
                                        .as_ref()?
                                        .discriminant()
                                        as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let project_panel =
                                settings_content.project_panel.get_or_insert_default();
                            project_panel.title_tooltip_delay = value.map(|value| match value {
                                settings::ProjectPanelTitleTooltipDelayDiscriminants::Default => {
                                    settings::ProjectPanelTitleTooltipDelay::Default
                                }
                                settings::ProjectPanelTitleTooltipDelayDiscriminants::Disabled => {
                                    settings::ProjectPanelTitleTooltipDelay::Disabled
                                }
                                settings::ProjectPanelTitleTooltipDelayDiscriminants::Custom => {
                                    let delay = match project_panel.title_tooltip_delay {
                                        Some(settings::ProjectPanelTitleTooltipDelay::Custom(
                                            delay,
                                        )) => settings::DelayMs(delay.0),
                                        _ => settings::DelayMs(1500),
                                    };
                                    settings::ProjectPanelTitleTooltipDelay::Custom(delay)
                                }
                            });
                        },
                    }),
                    metadata: None,
                    files: USER,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .project_panel
                            .as_ref()?
                            .title_tooltip_delay
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::ProjectPanelTitleTooltipDelay>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::ProjectPanelTitleTooltipDelayDiscriminants::Default => vec![],
                        settings::ProjectPanelTitleTooltipDelayDiscriminants::Disabled => vec![],
                        settings::ProjectPanelTitleTooltipDelayDiscriminants::Custom => {
                            vec![SettingItem {
                                files: USER,
                                title: n!("Custom Delay"),
                                description: n!(
                                    "Delay in milliseconds of the project panel title tooltips."
                                ),
                                field: Box::new(SettingField {
                                    json_path: Some("project_panel.title_tooltip_delay"),
                                    pick: |settings_content| match settings_content
                                        .project_panel
                                        .as_ref()
                                        .and_then(|project_panel| {
                                            project_panel.title_tooltip_delay.as_ref()
                                        }) {
                                        Some(settings::ProjectPanelTitleTooltipDelay::Custom(
                                            value,
                                        )) => Some(value),
                                        _ => None,
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        if let Some(
                                            settings::ProjectPanelTitleTooltipDelay::Custom(width),
                                        ) = settings_content.project_panel.as_mut().and_then(
                                            |project_panel| {
                                                project_panel.title_tooltip_delay.as_mut()
                                            },
                                        ) {
                                            *width = value;
                                        }
                                    },
                                }),
                                metadata: None,
                            }]
                        }
                    })
                    .collect(),
            }),
            setting(
                n!("Hide .gitignore"),
                n!("Whether to hide the gitignore entries in the project panel."),
                settings_field!("project_panel.hide_gitignore", project_panel => hide_gitignore),
                USER,
            ),
            setting(
                n!("Entry Spacing"),
                n!("Spacing between worktree entries in the project panel."),
                settings_field!("project_panel.entry_spacing", project_panel => entry_spacing),
                USER,
            ),
            setting(
                n!("File Icons"),
                n!("Show file icons in the project panel."),
                settings_field!("project_panel.file_icons", project_panel => file_icons),
                USER,
            ),
            setting(
                n!("Folder Indicator"),
                n!("What to show for directories in the project panel."),
                settings_field!("project_panel.folder_indicator", project_panel => folder_indicator),
                USER,
            ),
            setting(
                n!("Git Status"),
                n!("Show the Git status in the project panel."),
                settings_field!("project_panel.git_status", project_panel => git_status),
                USER,
            ),
            setting(
                n!("Indent Size"),
                n!("Amount of indentation for nested items."),
                settings_field!("project_panel.indent_size", project_panel => indent_size),
                USER,
            ),
            setting(
                n!("Auto Reveal Entries"),
                n!(
                    "Whether to reveal entries in the project panel automatically when a corresponding project entry becomes active."
                ),
                settings_field!("project_panel.auto_reveal_entries", project_panel => auto_reveal_entries),
                USER,
            ),
            setting(
                n!("Starts Open"),
                n!("Whether the project panel should open on startup."),
                settings_field!("project_panel.starts_open", project_panel => starts_open),
                USER,
            ),
            setting(
                n!("Auto Fold Directories"),
                n!(
                    "Whether to fold directories automatically and show compact folders when a directory has only one subdirectory inside."
                ),
                settings_field!("project_panel.auto_fold_dirs", project_panel => auto_fold_dirs),
                USER,
            ),
            setting(
                n!("Bold Folder Labels"),
                n!("Whether to show folder names with bold text in the project panel."),
                settings_field!("project_panel.bold_folder_labels", project_panel => bold_folder_labels),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Scrollbar"),
                description: n!("Show the scrollbar in the project panel."),
                field: Box::new(SettingField {
                    json_path: Some("project_panel.scrollbar.show"),
                    pick: |settings_content| {
                        show_scrollbar_or_editor(settings_content, |settings_content| {
                            settings_content
                                .project_panel
                                .as_ref()?
                                .scrollbar
                                .as_ref()?
                                .show
                                .as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .project_panel
                            .get_or_insert_default()
                            .scrollbar
                            .get_or_insert_default()
                            .show = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Horizontal Scroll"),
                n!(
                    "Whether to allow horizontal scrolling in the project panel. When disabled, the view is always locked to the leftmost position and long file names are clipped."
                ),
                settings_field!("project_panel.scrollbar.horizontal_scroll", project_panel => scrollbar => horizontal_scroll),
                USER,
            ),
            setting(
                n!("Show Diagnostics"),
                n!(
                    "Which files containing diagnostic errors/warnings to mark in the project panel."
                ),
                settings_field!("project_panel.show_diagnostics", project_panel => show_diagnostics),
                USER,
            ),
            setting(
                n!("Diagnostic Badges"),
                n!("Show error and warning count badges next to file names in the project panel."),
                settings_field!("project_panel.diagnostic_badges", project_panel => diagnostic_badges),
                USER,
            ),
            setting(
                n!("Git Status Indicator"),
                n!("Show a git status indicator next to file names in the project panel."),
                settings_field!("project_panel.git_status_indicator", project_panel => git_status_indicator),
                USER,
            ),
            setting(
                n!("Sticky Scroll"),
                n!("Whether to stick parent directories at top of the project panel."),
                settings_field!("project_panel.sticky_scroll", project_panel => sticky_scroll),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Show Indent Guides"),
                description: n!("Show indent guides in the project panel."),
                field: Box::new(
                    settings_field!("project_panel.indent_guides.show", project_panel => indent_guides => show),
                ),
                metadata: None,
            }),
            setting(
                n!("Drag and Drop"),
                n!("Whether to enable drag-and-drop operations in the project panel."),
                settings_field!("project_panel.drag_and_drop", project_panel => drag_and_drop),
                USER,
            ),
            setting(
                n!("Hide Root"),
                n!("Whether to hide the root entry when only one folder is open in the window."),
                settings_field!("project_panel.hide_root", project_panel => hide_root),
                USER,
            ),
            setting(
                n!("Hide Hidden"),
                n!("Whether to hide the hidden entries in the project panel."),
                settings_field!("project_panel.hide_hidden", project_panel => hide_hidden),
                USER,
            ),
            setting(
                n!("Sort Mode"),
                n!("Sort order for entries in the project panel."),
                settings_field!("project_panel.sort_mode", project_panel => sort_mode),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Sort Order"),
                description: n!(
                    "Whether to sort file and folder names case-sensitively in the project panel."
                ),
                field: Box::new(SettingField {
                    pick: |settings_content| {
                        settings_content.project_panel.as_ref()?.sort_order.as_ref()
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .project_panel
                            .get_or_insert_default()
                            .sort_order = value;
                    },
                    json_path: Some("project_panel.sort_order"),
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Open Mode"),
                n!("Whether files open with a single click or a double click."),
                settings_field!("project_panel.open_mode", project_panel => open_mode),
                USER,
            ),
            setting(
                n!("Auto Open Files On Create"),
                n!("Whether to automatically open newly created files in the editor."),
                settings_field!("project_panel.auto_open.on_create", project_panel => auto_open => on_create),
                USER,
            ),
            setting(
                n!("Auto Open Files On Paste"),
                n!("Whether to automatically open files after pasting or duplicating them."),
                settings_field!("project_panel.auto_open.on_paste", project_panel => auto_open => on_paste),
                USER,
            ),
            setting(
                n!("Auto Open Files On Drop"),
                n!("Whether to automatically open files dropped from external sources."),
                settings_field!("project_panel.auto_open.on_drop", project_panel => auto_open => on_drop),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Hidden Files"),
                description: n!(
                    "Globs to match files that will be considered \"hidden\" and can be hidden from the project panel."
                ),
                field: Box::new(
                    settings_field!("hidden_files", project.worktree.hidden_files).unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
        ]
    }

    fn terminal_panel_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Terminal Panel")),
            setting(
                n!("Terminal Dock"),
                n!("Where to dock the terminal panel."),
                settings_field!("terminal.dock", terminal => dock),
                USER,
            ),
            setting(
                n!("Starts Open"),
                n!("Whether the terminal panel should open on startup."),
                settings_field!("terminal.starts_open", terminal => starts_open),
                USER,
            ),
            setting(
                n!("Terminal Panel Flexible Sizing"),
                n!(
                    "Whether the terminal panel should use flexible (proportional) sizing when docked to the left or right."
                ),
                settings_field!("terminal.flexible", terminal => flexible),
                USER,
            ),
            setting(
                n!("Show Count Badge"),
                n!("Show a badge on the terminal panel icon with the count of open terminals."),
                settings_field!("terminal.show_count_badge", terminal => show_count_badge),
                USER,
            ),
        ]
    }

    fn search_panel_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Search Panel")),
            setting(
                n!("Search Panel Button"),
                n!("Show the search panel button in the activity bar."),
                settings_field!("search_panel.button", search_panel => button),
                USER,
            ),
            setting(
                n!("Search Panel Dock"),
                n!("Where to dock the search panel."),
                settings_field!("search_panel.dock", search_panel => dock),
                USER,
            ),
            setting(
                n!("Search Panel Default Width"),
                n!("Default width of the search panel in pixels."),
                settings_field!("search_panel.default_width", search_panel => default_width),
                USER,
            ),
        ]
    }

    fn outline_panel_section() -> [SettingsPageItem; 12] {
        [
            SettingsPageItem::SectionHeader(n!("Outline Panel")),
            setting(
                n!("Outline Panel Button"),
                n!("Show the outline panel button in the status bar."),
                settings_field!("outline_panel.button", outline_panel => button),
                USER,
            ),
            setting(
                n!("Outline Panel Dock"),
                n!("Where to dock the outline panel."),
                settings_field!("outline_panel.dock", outline_panel => dock),
                USER,
            ),
            setting(
                n!("Outline Panel Default Width"),
                n!("Default width of the outline panel in pixels."),
                settings_field!("outline_panel.default_width", outline_panel => default_width),
                USER,
            ),
            setting(
                n!("File Icons"),
                n!("Show file icons in the outline panel."),
                settings_field!("outline_panel.file_icons", outline_panel => file_icons),
                USER,
            ),
            setting(
                n!("Folder Indicator"),
                n!("What to show for directories in the outline panel."),
                settings_field!("outline_panel.folder_indicator", outline_panel => folder_indicator),
                USER,
            ),
            setting(
                n!("Git Status"),
                n!("Show the Git status in the outline panel."),
                settings_field!("outline_panel.git_status", outline_panel => git_status),
                USER,
            ),
            setting(
                n!("Indent Size"),
                n!("Amount of indentation for nested items."),
                settings_field!("outline_panel.indent_size", outline_panel => indent_size),
                USER,
            ),
            setting(
                n!("Auto Reveal Entries"),
                n!("Whether to reveal when a corresponding outline entry becomes active."),
                settings_field!("outline_panel.auto_reveal_entries", outline_panel => auto_reveal_entries),
                USER,
            ),
            setting(
                n!("Auto Fold Directories"),
                n!(
                    "Whether to fold directories automatically when a directory contains only one subdirectory."
                ),
                settings_field!("outline_panel.auto_fold_dirs", outline_panel => auto_fold_dirs),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                files: USER,
                title: n!("Show Indent Guides"),
                description: n!("When to show indent guides in the outline panel."),
                field: Box::new(
                    settings_field!("outline_panel.indent_guides.show", outline_panel => indent_guides => show),
                ),
                metadata: None,
            }),
            setting(
                n!("Hide Symbols in Multi-Buffers"),
                n!(
                    "Whether to hide symbols, excerpts and search matches in the outline panel when a multi-buffer view is active."
                ),
                settings_field!("outline_panel.multi_buffer_hide_symbols", outline_panel => multi_buffer_hide_symbols),
                USER,
            ),
        ]
    }

    fn git_panel_section() -> [SettingsPageItem; 19] {
        [
            SettingsPageItem::SectionHeader(n!("Git Panel")),
            setting(
                n!("Git Panel Button"),
                n!("Show the Git panel button in the status bar."),
                settings_field!("git_panel.button", git_panel => button),
                USER,
            ),
            setting(
                n!("Git Panel Dock"),
                n!("Where to dock the Git panel."),
                settings_field!("git_panel.dock", git_panel => dock),
                USER,
            ),
            setting(
                n!("Starts Open"),
                n!("Whether the git panel should open on startup."),
                settings_field!("git_panel.starts_open", git_panel => starts_open),
                USER,
            ),
            setting(
                n!("Git Panel Default Width"),
                n!("Default width of the Git panel in pixels."),
                settings_field!("git_panel.default_width", git_panel => default_width),
                USER,
            ),
            setting(
                n!("Git Panel Status Style"),
                n!("How entry statuses are displayed."),
                settings_field!("git_panel.status_style", git_panel => status_style),
                USER,
            ),
            setting(
                n!("Fallback Branch Name"),
                n!("Default branch name will be when init.defaultbranch is not set in Git."),
                settings_field!("git_panel.fallback_branch_name", git_panel => fallback_branch_name),
                USER,
            ),
            setting(
                n!("Sort By"),
                n!("How to sort entries in the git panel."),
                settings_field!("git_panel.sort_by", git_panel => sort_by),
                USER,
            ),
            setting(
                n!("Group By"),
                n!("How to group entries in the git panel."),
                settings_field!("git_panel.group_by", git_panel => group_by),
                USER,
            ),
            setting(
                n!("Collapse Untracked Diff"),
                n!("Whether to collapse untracked files in the diff panel."),
                settings_field!("git_panel.collapse_untracked_diff", git_panel => collapse_untracked_diff),
                USER,
            ),
            setting(
                n!("Tree View"),
                n!("Enable to show entries in tree view list, disable to show in flat view list."),
                settings_field!("git_panel.tree_view", git_panel => tree_view),
                USER,
            ),
            setting(
                n!("File Icons"),
                n!("Show file icons next to the Git status icon."),
                settings_field!("git_panel.file_icons", git_panel => file_icons),
                USER,
            ),
            setting(
                n!("Folder Indicator"),
                n!("What to show for directories in the git panel."),
                settings_field!("git_panel.folder_indicator", git_panel => folder_indicator),
                USER,
            ),
            setting(
                n!("Diff Stats"),
                n!(
                    "Whether to show the addition/deletion change count next to each file in the Git panel."
                ),
                settings_field!("git_panel.diff_stats", git_panel => diff_stats),
                USER,
            ),
            setting(
                n!("Primary Click Behavior"),
                n!("Default action when clicking a changed file in the Git panel."),
                settings_field!("git_panel.entry_primary_click_action", git_panel => entry_primary_click_action),
                USER,
            ),
            setting(
                n!("History Style"),
                n!("How commits are shown in the Git panel's History tab."),
                settings_field!("git_panel.history_style", git_panel => history_style),
                USER,
            ),
            setting(
                n!("Show Count Badge"),
                n!(
                    "Whether to show a badge on the git panel icon with the count of uncommitted changes."
                ),
                settings_field!("git_panel.show_count_badge", git_panel => show_count_badge),
                USER,
            ),
            setting(
                n!("Commit Title Max Length"),
                n!(
                    "Maximum length of the commit message title before a warning is shown. Set to 0 to disable."
                ),
                settings_field!("git_panel.commit_title_max_length", git_panel => commit_title_max_length),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Scroll Bar"),
                description: n!("How and when the scrollbar should be displayed."),
                field: Box::new(SettingField {
                    json_path: Some("git_panel.scrollbar.show"),
                    pick: |settings_content| {
                        show_scrollbar_or_editor(settings_content, |settings_content| {
                            settings_content
                                .git_panel
                                .as_ref()?
                                .scrollbar
                                .as_ref()?
                                .show
                                .as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .git_panel
                            .get_or_insert_default()
                            .scrollbar
                            .get_or_insert_default()
                            .show = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
        ]
    }

    fn debugger_panel_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Debugger Panel")),
            setting(
                n!("Debugger Panel Dock"),
                n!("The dock position of the debug panel."),
                settings_field!("debugger.dock", debugger => dock),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("Panels"),
        items: concat_sections![
            project_panel_section(),
            search_panel_section(),
            terminal_panel_section(),
            outline_panel_section(),
            git_panel_section(),
            debugger_panel_section(),
        ],
    }
}

fn debugger_page() -> SettingsPage {
    fn general_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("General")),
            setting(
                n!("Stepping Granularity"),
                n!("Determines the stepping granularity for debug operations."),
                settings_field!("debugger.stepping_granularity", debugger => stepping_granularity),
                USER,
            ),
            setting(
                n!("Save Breakpoints"),
                n!("Whether breakpoints should be reused across Wu sessions."),
                settings_field!("debugger.save_breakpoints", debugger => save_breakpoints),
                USER,
            ),
            setting(
                n!("Timeout"),
                n!(
                    "Time in milliseconds until timeout error when connecting to a TCP debug adapter."
                ),
                settings_field!("debugger.timeout", debugger => timeout),
                USER,
            ),
            setting(
                n!("Log DAP Communications"),
                n!("Whether to log messages between active debug adapters and Wu."),
                settings_field!("debugger.log_dap_communications", debugger => log_dap_communications),
                USER,
            ),
            setting(
                n!("Format DAP Log Messages"),
                n!("Whether to format DAP messages when adding them to debug adapter logger."),
                settings_field!("debugger.format_dap_log_messages", debugger => format_dap_log_messages),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("Debugger"),
        items: concat_sections![general_section()],
    }
}

fn terminal_page() -> SettingsPage {
    fn environment_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Environment")),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER | PROJECT,
                    title: n!("Shell"),
                    description: n!("What shell to use when opening a terminal."),
                    field: Box::new(SettingField {
                        json_path: Some("terminal.shell$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::Shell>()[settings_content
                                    .terminal
                                    .as_ref()?
                                    .project
                                    .shell
                                    .as_ref()?
                                    .discriminant()
                                    as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let Some(value) = value else {
                                if let Some(terminal) = settings_content.terminal.as_mut() {
                                    terminal.project.shell = None;
                                }
                                return;
                            };
                            let settings_value = settings_content
                                .terminal
                                .get_or_insert_default()
                                .project
                                .shell
                                .get_or_insert_with(|| settings::Shell::default());
                            let default_shell = if cfg!(target_os = "windows") {
                                "powershell.exe"
                            } else {
                                "sh"
                            };
                            *settings_value = match value {
                                settings::ShellDiscriminants::System => settings::Shell::System,
                                settings::ShellDiscriminants::Program => {
                                    let program = match settings_value {
                                        settings::Shell::Program(program) => program.clone(),
                                        settings::Shell::WithArguments { program, .. } => {
                                            program.clone()
                                        }
                                        _ => String::from(default_shell),
                                    };
                                    settings::Shell::Program(program)
                                }
                                settings::ShellDiscriminants::WithArguments => {
                                    let (program, args, title_override) = match settings_value {
                                        settings::Shell::Program(program) => {
                                            (program.clone(), vec![], None)
                                        }
                                        settings::Shell::WithArguments {
                                            program,
                                            args,
                                            title_override,
                                        } => {
                                            (program.clone(), args.clone(), title_override.clone())
                                        }
                                        _ => (String::from(default_shell), vec![], None),
                                    };
                                    settings::Shell::WithArguments {
                                        program,
                                        args,
                                        title_override,
                                    }
                                }
                            };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .terminal
                            .as_ref()?
                            .project
                            .shell
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::Shell>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::ShellDiscriminants::System => vec![],
                        settings::ShellDiscriminants::Program => vec![SettingItem {
                            files: USER | PROJECT,
                            title: n!("Program"),
                            description: n!("The shell program to use."),
                            field: Box::new(SettingField {
                                json_path: Some("terminal.shell"),
                                pick: |settings_content| match settings_content
                                    .terminal
                                    .as_ref()?
                                    .project
                                    .shell
                                    .as_ref()
                                {
                                    Some(settings::Shell::Program(program)) => Some(program),
                                    _ => None,
                                },
                                write: |settings_content, value, _| {
                                    let Some(value) = value else {
                                        return;
                                    };
                                    match settings_content
                                        .terminal
                                        .get_or_insert_default()
                                        .project
                                        .shell
                                        .as_mut()
                                    {
                                        Some(settings::Shell::Program(program)) => *program = value,
                                        _ => return,
                                    }
                                },
                            }),
                            metadata: None,
                        }],
                        settings::ShellDiscriminants::WithArguments => vec![
                            SettingItem {
                                files: USER | PROJECT,
                                title: n!("Program"),
                                description: n!("The shell program to run."),
                                field: Box::new(SettingField {
                                    json_path: Some("terminal.shell.program"),
                                    pick: |settings_content| match settings_content
                                        .terminal
                                        .as_ref()?
                                        .project
                                        .shell
                                        .as_ref()
                                    {
                                        Some(settings::Shell::WithArguments {
                                            program, ..
                                        }) => Some(program),
                                        _ => None,
                                    },
                                    write: |settings_content, value, _| {
                                        let Some(value) = value else {
                                            return;
                                        };
                                        match settings_content
                                            .terminal
                                            .get_or_insert_default()
                                            .project
                                            .shell
                                            .as_mut()
                                        {
                                            Some(settings::Shell::WithArguments {
                                                program,
                                                ..
                                            }) => *program = value,
                                            _ => return,
                                        }
                                    },
                                }),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER | PROJECT,
                                title: n!("Arguments"),
                                description: n!("The arguments to pass to the shell program."),
                                field: Box::new(
                                    SettingField {
                                        json_path: Some("terminal.shell.args"),
                                        pick: |settings_content| match settings_content
                                            .terminal
                                            .as_ref()?
                                            .project
                                            .shell
                                            .as_ref()
                                        {
                                            Some(settings::Shell::WithArguments {
                                                args, ..
                                            }) => Some(args),
                                            _ => None,
                                        },
                                        write: |settings_content, value, _| {
                                            let Some(value) = value else {
                                                return;
                                            };
                                            match settings_content
                                                .terminal
                                                .get_or_insert_default()
                                                .project
                                                .shell
                                                .as_mut()
                                            {
                                                Some(settings::Shell::WithArguments {
                                                    args,
                                                    ..
                                                }) => *args = value,
                                                _ => return,
                                            }
                                        },
                                    }
                                    .unimplemented(),
                                ),
                                metadata: None,
                            },
                            SettingItem {
                                files: USER | PROJECT,
                                title: n!("Title Override"),
                                description: n!(
                                    "An optional string to override the title of the terminal tab."
                                ),
                                field: Box::new(SettingField {
                                    json_path: Some("terminal.shell.title_override"),
                                    pick: |settings_content| match settings_content
                                        .terminal
                                        .as_ref()?
                                        .project
                                        .shell
                                        .as_ref()
                                    {
                                        Some(settings::Shell::WithArguments {
                                            title_override,
                                            ..
                                        }) => title_override.as_ref().or(DEFAULT_EMPTY_STRING),
                                        _ => None,
                                    },
                                    write: |settings_content, value, _| match settings_content
                                        .terminal
                                        .get_or_insert_default()
                                        .project
                                        .shell
                                        .as_mut()
                                    {
                                        Some(settings::Shell::WithArguments {
                                            title_override,
                                            ..
                                        }) => *title_override = value.filter(|s| !s.is_empty()),
                                        _ => return,
                                    },
                                }),
                                metadata: None,
                            },
                        ],
                    })
                    .collect(),
            }),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER | PROJECT,
                    title: n!("Working Directory"),
                    description: n!("What working directory to use when launching the terminal."),
                    field: Box::new(SettingField {
                        json_path: Some("terminal.working_directory$"),
                        pick: |settings_content| {
                            Some(
                                &dynamic_variants::<settings::WorkingDirectory>()[settings_content
                                    .terminal
                                    .as_ref()?
                                    .project
                                    .working_directory
                                    .as_ref()?
                                    .discriminant()
                                    as usize],
                            )
                        },
                        write: |settings_content, value, _| {
                            let Some(value) = value else {
                                if let Some(terminal) = settings_content.terminal.as_mut() {
                                    terminal.project.working_directory = None;
                                }
                                return;
                            };
                            let settings_value = settings_content
                                .terminal
                                .get_or_insert_default()
                                .project
                                .working_directory
                                .get_or_insert_with(|| {
                                    settings::WorkingDirectory::CurrentProjectDirectory
                                });
                            *settings_value = match value {
                                    settings::WorkingDirectoryDiscriminants::CurrentFileDirectory => {
                                        settings::WorkingDirectory::CurrentFileDirectory
                                    },
                                    settings::WorkingDirectoryDiscriminants::CurrentProjectDirectory => {
                                        settings::WorkingDirectory::CurrentProjectDirectory
                                    }
                                    settings::WorkingDirectoryDiscriminants::FirstProjectDirectory => {
                                        settings::WorkingDirectory::FirstProjectDirectory
                                    }
                                    settings::WorkingDirectoryDiscriminants::AlwaysHome => {
                                        settings::WorkingDirectory::AlwaysHome
                                    }
                                    settings::WorkingDirectoryDiscriminants::Always => {
                                        let directory = match settings_value {
                                            settings::WorkingDirectory::Always { .. } => return,
                                            _ => String::new(),
                                        };
                                        settings::WorkingDirectory::Always { directory }
                                    }
                                };
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        settings_content
                            .terminal
                            .as_ref()?
                            .project
                            .working_directory
                            .as_ref()?
                            .discriminant() as usize,
                    )
                },
                fields: dynamic_variants::<settings::WorkingDirectory>()
                    .into_iter()
                    .map(|variant| match variant {
                        settings::WorkingDirectoryDiscriminants::CurrentFileDirectory => vec![],
                        settings::WorkingDirectoryDiscriminants::CurrentProjectDirectory => vec![],
                        settings::WorkingDirectoryDiscriminants::FirstProjectDirectory => vec![],
                        settings::WorkingDirectoryDiscriminants::AlwaysHome => vec![],
                        settings::WorkingDirectoryDiscriminants::Always => vec![SettingItem {
                            files: USER | PROJECT,
                            title: n!("Directory"),
                            description: n!("The directory path to use (will be shell expanded)."),
                            field: Box::new(SettingField {
                                json_path: Some("terminal.working_directory.always"),
                                pick: |settings_content| match settings_content
                                    .terminal
                                    .as_ref()?
                                    .project
                                    .working_directory
                                    .as_ref()
                                {
                                    Some(settings::WorkingDirectory::Always { directory }) => {
                                        Some(directory)
                                    }
                                    _ => None,
                                },
                                write: |settings_content, value, _| {
                                    let value = value.unwrap_or_default();
                                    match settings_content
                                        .terminal
                                        .get_or_insert_default()
                                        .project
                                        .working_directory
                                        .as_mut()
                                    {
                                        Some(settings::WorkingDirectory::Always { directory }) => {
                                            *directory = value
                                        }
                                        _ => return,
                                    }
                                },
                            }),
                            metadata: None,
                        }],
                    })
                    .collect(),
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Environment Variables"),
                description: n!("Key-value pairs to add to the terminal's environment."),
                field: Box::new(
                    settings_field!("terminal.env", terminal => project.env).unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Detect Virtual Environment"),
                description: n!(
                    "Activates the Python virtual environment, if one is found, in the terminal's working directory."
                ),
                field: Box::new(
                    settings_field!("terminal.detect_venv", terminal => project.detect_venv)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn font_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Font")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Size"),
                description: n!(
                    "Font size for terminal text. If not set, defaults to buffer font size."
                ),
                field: Box::new(SettingField {
                    json_path: Some("terminal.font_size"),
                    pick: |settings_content| {
                        settings_content
                            .terminal
                            .as_ref()
                            .and_then(|terminal| terminal.font_size.as_ref())
                            .or(settings_content.theme.buffer_font_size.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content.terminal.get_or_insert_default().font_size = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Family"),
                description: n!(
                    "Font family for terminal text. If not set, defaults to buffer font family."
                ),
                field: Box::new(SettingField {
                    json_path: Some("terminal.font_family"),
                    pick: |settings_content| {
                        settings_content
                            .terminal
                            .as_ref()
                            .and_then(|terminal| terminal.font_family.as_ref())
                            .or(settings_content.theme.buffer_font_family.as_ref())
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .terminal
                            .get_or_insert_default()
                            .font_family = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Fallbacks"),
                description: n!(
                    "Font fallbacks for terminal text. If not set, defaults to buffer font fallbacks."
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("terminal.font_fallbacks"),
                        pick: |settings_content| {
                            settings_content
                                .terminal
                                .as_ref()
                                .and_then(|terminal| terminal.font_fallbacks.as_ref())
                                .or(settings_content.theme.buffer_font_fallbacks.as_ref())
                        },
                        write: |settings_content, value, _| {
                            settings_content
                                .terminal
                                .get_or_insert_default()
                                .font_fallbacks = value;
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Font Weight"),
                n!("Font weight for terminal text in CSS weight units (100-900)."),
                settings_field!("terminal.font_weight", terminal => font_weight),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Font Features"),
                description: n!("Font features for terminal text."),
                field: Box::new(
                    SettingField {
                        json_path: Some("terminal.font_features"),
                        pick: |settings_content| {
                            settings_content
                                .terminal
                                .as_ref()
                                .and_then(|terminal| terminal.font_features.as_ref())
                                .or(settings_content.theme.buffer_font_features.as_ref())
                        },
                        write: |settings_content, value, _| {
                            settings_content
                                .terminal
                                .get_or_insert_default()
                                .font_features = value;
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
        ]
    }

    fn display_settings_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Display Settings")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Line Height"),
                description: n!("Line height for terminal text."),
                field: Box::new(
                    settings_field!("terminal.line_height", terminal => line_height)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Cursor Shape"),
                n!("Default cursor shape for the terminal (bar, block, underline, or hollow)."),
                settings_field!("terminal.cursor_shape", terminal => cursor_shape),
                USER,
            ),
            setting(
                n!("Cursor Blinking"),
                n!("Sets the cursor blinking behavior in the terminal."),
                settings_field!("terminal.blinking", terminal => blinking),
                USER,
            ),
            setting(
                n!("Alternate Scroll"),
                n!(
                    "Whether alternate scroll mode is active by default (converts mouse scroll to arrow keys in apps like Vim)."
                ),
                settings_field!("terminal.alternate_scroll", terminal => alternate_scroll),
                USER,
            ),
            setting(
                n!("Minimum Contrast"),
                n!(
                    "The minimum APCA perceptual contrast between foreground and background colors (0-106)."
                ),
                settings_field!("terminal.minimum_contrast", terminal => minimum_contrast),
                USER,
            ),
        ]
    }

    fn behavior_settings_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Behavior Settings")),
            setting(
                n!("Option As Meta"),
                n!("Whether the option key behaves as the meta key."),
                settings_field!("terminal.option_as_meta", terminal => option_as_meta),
                USER,
            ),
            setting(
                n!("Copy On Select"),
                n!(
                    "Whether selecting text in the terminal automatically copies to the system clipboard."
                ),
                settings_field!("terminal.copy_on_select", terminal => copy_on_select),
                USER,
            ),
            setting(
                n!("Keep Selection On Copy"),
                n!("Whether to keep the text selection after copying it to the clipboard."),
                settings_field!("terminal.keep_selection_on_copy", terminal => keep_selection_on_copy),
                USER,
            ),
            setting(
                n!("Open Links In Mouse Mode"),
                n!(
                    "Whether cmd-click (ctrl-click on Linux and Windows) opens hyperlinks even when the terminal application has enabled mouse reporting. When disabled, these clicks are forwarded to the application; links can still be opened with shift-cmd-click."
                ),
                settings_field!("terminal.open_links_in_mouse_mode", terminal => open_links_in_mouse_mode),
                USER,
            ),
            setting(
                n!("Audible Bell"),
                n!("Whether to play a sound when the BEL character (`\\a`, `0x07`) is printed"),
                settings_field!("terminal.bell", terminal => bell),
                USER,
            ),
        ]
    }

    fn layout_settings_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Layout Settings")),
            setting(
                n!("Default Width"),
                n!("Default width when the terminal is docked to the left or right (in pixels)."),
                settings_field!("terminal.default_width", terminal => default_width),
                USER,
            ),
            setting(
                n!("Default Height"),
                n!("Default height when the terminal is docked to the bottom (in pixels)."),
                settings_field!("terminal.default_height", terminal => default_height),
                USER,
            ),
        ]
    }

    fn advanced_settings_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Advanced Settings")),
            setting(
                n!("Max Scroll History Lines"),
                n!(
                    "Maximum number of lines to keep in scrollback history (max: 100,000; 0 disables scrolling)."
                ),
                settings_field!("terminal.max_scroll_history_lines", terminal => max_scroll_history_lines),
                USER,
            ),
            setting(
                n!("Scroll Multiplier"),
                n!("The multiplier for scrolling in the terminal with the mouse wheel"),
                settings_field!("terminal.scroll_multiplier", terminal => scroll_multiplier),
                USER,
            ),
        ]
    }

    fn toolbar_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Toolbar")),
            setting(
                n!("Breadcrumbs"),
                n!("Display the terminal title in breadcrumbs inside the terminal pane."),
                settings_field!("terminal.toolbar.breadcrumbs", terminal => toolbar => breadcrumbs),
                USER,
            ),
        ]
    }

    fn scrollbar_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Scrollbar")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Scrollbar"),
                description: n!("When to show the scrollbar in the terminal."),
                field: Box::new(SettingField {
                    json_path: Some("terminal.scrollbar.show"),
                    pick: |settings_content| {
                        show_scrollbar_or_editor(settings_content, |settings_content| {
                            settings_content
                                .terminal
                                .as_ref()?
                                .scrollbar
                                .as_ref()?
                                .show
                                .as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        settings_content
                            .terminal
                            .get_or_insert_default()
                            .scrollbar
                            .get_or_insert_default()
                            .show = value;
                    },
                }),
                metadata: None,
                files: USER,
            }),
        ]
    }

    SettingsPage {
        title: n!("Terminal"),
        items: concat_sections![
            environment_section(),
            font_section(),
            display_settings_section(),
            behavior_settings_section(),
            layout_settings_section(),
            advanced_settings_section(),
            toolbar_section(),
            scrollbar_section(),
        ],
    }
}

fn version_control_page() -> SettingsPage {
    fn git_integration_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Git Integration")),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Disable Git Integration"),
                    description: n!("Disable all Git integration features in Wu."),
                    field: Box::new(SettingField::<bool> {
                        json_path: Some("git.disable_git"),
                        pick: |settings_content| {
                            settings_content
                                .git
                                .as_ref()?
                                .enabled
                                .as_ref()?
                                .disable_git
                                .as_ref()
                        },
                        write: |settings_content, value, _| {
                            settings_content
                                .git
                                .get_or_insert_default()
                                .enabled
                                .get_or_insert_default()
                                .disable_git = value;
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    let disabled = settings_content
                        .git
                        .as_ref()?
                        .enabled
                        .as_ref()?
                        .disable_git
                        .unwrap_or(false);
                    Some(if disabled { 0 } else { 1 })
                },
                fields: vec![
                    vec![],
                    vec![
                        SettingItem {
                            files: USER,
                            title: n!("Enable Git Status"),
                            description: n!("Show Git status information in the editor."),
                            field: Box::new(SettingField::<bool> {
                                json_path: Some("git.enable_status"),
                                pick: |settings_content| {
                                    settings_content
                                        .git
                                        .as_ref()?
                                        .enabled
                                        .as_ref()?
                                        .enable_status
                                        .as_ref()
                                },
                                write: |settings_content, value, _| {
                                    settings_content
                                        .git
                                        .get_or_insert_default()
                                        .enabled
                                        .get_or_insert_default()
                                        .enable_status = value;
                                },
                            }),
                            metadata: None,
                        },
                        SettingItem {
                            files: USER,
                            title: n!("Enable Git Diff"),
                            description: n!("Show Git diff information in the editor."),
                            field: Box::new(SettingField::<bool> {
                                json_path: Some("git.enable_diff"),
                                pick: |settings_content| {
                                    settings_content
                                        .git
                                        .as_ref()?
                                        .enabled
                                        .as_ref()?
                                        .enable_diff
                                        .as_ref()
                                },
                                write: |settings_content, value, _| {
                                    settings_content
                                        .git
                                        .get_or_insert_default()
                                        .enabled
                                        .get_or_insert_default()
                                        .enable_diff = value;
                                },
                            }),
                            metadata: None,
                        },
                    ],
                ],
            }),
        ]
    }

    fn git_gutter_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Git Gutter")),
            setting(
                n!("Visibility"),
                n!("Control whether Git status is shown in the editor's gutter."),
                settings_field!("git.git_gutter", git => git_gutter),
                USER,
            ),
            // todo(settings_ui): Figure out the right default for this value in default.json
            setting(
                n!("Debounce"),
                n!(
                    "Debounce threshold in milliseconds after which changes are reflected in the Git gutter."
                ),
                settings_field!("git.gutter_debounce", git => gutter_debounce),
                USER,
            ),
        ]
    }

    fn inline_git_blame_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Inline Git Blame")),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    title: n!("Enabled"),
                    description: n!(
                        "Whether or not to show Git blame data for the currently focused line."
                    ),
                    field: Box::new(
                        settings_field!("git.inline_blame.enabled", git => inline_blame => enabled),
                    ),
                    metadata: None,
                    files: USER,
                },
                pick_discriminant: |settings_content| {
                    Some(
                        *settings_content
                            .git
                            .as_ref()?
                            .inline_blame
                            .as_ref()?
                            .enabled
                            .as_ref()? as usize,
                    )
                },
                fields: vec![
                    vec![],
                    vec![SettingItem {
                        title: n!("Location"),
                        description: n!("Where to render Git blame when it is enabled."),
                        field: Box::new(
                            settings_field!("git.inline_blame.location", git => inline_blame => location),
                        ),
                        metadata: None,
                        files: USER,
                    }],
                ],
            }),
            setting(
                n!("Delay"),
                n!("The delay after which the inline blame information is shown."),
                settings_field!("git.inline_blame.delay_ms", git => inline_blame => delay_ms),
                USER,
            ),
            setting(
                n!("Padding"),
                n!(
                    "Padding between the end of the source line and the start of the inline blame in columns."
                ),
                settings_field!("git.inline_blame.padding", git => inline_blame => padding),
                USER,
            ),
            setting(
                n!("Minimum Column"),
                n!("The minimum column number at which to show the inline blame information."),
                settings_field!("git.inline_blame.min_column", git => inline_blame => min_column),
                USER,
            ),
            setting(
                n!("Show Commit Summary"),
                n!("Show commit summary as part of the inline blame."),
                settings_field!("git.inline_blame.show_commit_summary", git => inline_blame => show_commit_summary),
                USER,
            ),
        ]
    }

    fn git_blame_view_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Git Blame View")),
            setting(
                n!("Show Avatar"),
                n!("Show the avatar of the author of the commit."),
                settings_field!("git.blame.show_avatar", git => blame => show_avatar),
                USER,
            ),
        ]
    }

    fn branch_picker_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Branch Picker")),
            setting(
                n!("Show Author Name"),
                n!("Show author name as part of the commit information in branch picker."),
                settings_field!("git.branch_picker.show_author_name", git => branch_picker => show_author_name),
                USER,
            ),
        ]
    }

    fn git_graph_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Git Graph")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Date Format"),
                description: n!("How commit dates are shown in the Git Graph."),
                field: Box::new(settings_field!("git.graph_date_format", git => graph_date_format)),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }

    fn git_hunks_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Git Hunks")),
            setting(
                n!("Hunk Style"),
                n!("How Git hunks are displayed visually in the editor."),
                settings_field!("git.hunk_style", git => hunk_style),
                USER,
            ),
            setting(
                n!("Diff Base"),
                n!(
                    "Whether git features show changes relative to HEAD (uncommitted changes) or to the default branch (all changes on the current branch)."
                ),
                settings_field!("git.diff_base", git => diff_base),
                USER,
            ),
            setting(
                n!("Path Style"),
                n!("Should the name or path be displayed first in the git view."),
                settings_field!("git.path_style", git => path_style),
                USER,
            ),
            setting(
                n!("Show Stage/Restore Buttons"),
                n!("Whether to show the stage and restore buttons on diff hunks."),
                settings_field!("git.show_stage_restore_buttons", git => show_stage_restore_buttons),
                USER,
            ),
        ]
    }

    fn file_diff_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("File Diff")),
            setting(
                n!("Show Full File by Default"),
                n!("Whether newly opened file diffs show the full file instead of changes only."),
                settings_field!("git.file_diff.show_full_file", git => file_diff => show_full_file),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: n!("Version Control"),
        items: concat_sections![
            git_integration_section(),
            git_gutter_section(),
            inline_git_blame_section(),
            git_blame_view_section(),
            git_graph_section(),
            branch_picker_section(),
            file_diff_section(),
            git_hunks_section(),
        ],
    }
}

fn agent_chat_page() -> SettingsPage {
    fn general_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("General")),
            setting(
                n!("Enable Agent Chat"),
                n!(
                    "Show the agent panel and its commands. When off, Wu hides everything agent-related."
                ),
                settings_field!("agent_chat.enabled", agent_chat => enabled),
                USER,
            ),
            setting(
                n!("Agent Panel Dock"),
                n!("Where to dock the agent panel."),
                settings_field!("agent_chat.dock", agent_chat => dock),
                USER,
            ),
            setting(
                n!("Chat Panel Dock"),
                n!("Where to dock a chat you move out of its tab."),
                settings_field!("agent_chat.chat_panel_dock", agent_chat => chat_panel_dock),
                USER,
            ),
        ]
    }

    fn chat_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Chat")),
            setting(
                n!("Send With"),
                n!("Which key sends a message from the chat box."),
                settings_field!("agent_chat.send_with", agent_chat => send_with),
                USER,
            ),
            setting(
                n!("While Working"),
                n!(
                    "What a message sent while the agent is working does. Queue sends it when the agent finishes; Steer sends it right away."
                ),
                settings_field!("agent_chat.while_working", agent_chat => while_working),
                USER,
            ),
            setting(
                n!("Compact Transcript"),
                n!(
                    "Fold each turn's thinking, tool calls and narration into one line, leaving only the reply."
                ),
                settings_field!("agent_chat.compact_transcript", agent_chat => compact_transcript),
                USER,
            ),
            setting(
                n!("Model Picker"),
                n!("The layout of the model and effort picker."),
                settings_field!("agent_chat.model_picker", agent_chat => model_picker),
                USER,
            ),
            setting(
                n!("Dictation"),
                n!("Show a microphone button for on-device dictation."),
                settings_field!("agent_chat.dictation", agent_chat => dictation),
                USER,
            ),
            setting(
                n!("Ask Before Quitting"),
                n!(
                    "Ask before quitting or restarting Wu while an agent is working, since that stops it."
                ),
                settings_field!("agent_chat.confirm_quit_while_working", agent_chat => confirm_quit_while_working),
                USER,
            ),
            setting(
                n!("Keep Computer Awake"),
                n!("Keep the computer from going to sleep while an agent is working."),
                settings_field!("agent_chat.prevent_idle_sleep", agent_chat => prevent_idle_sleep),
                USER,
            ),
        ]
    }

    fn notifications_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Notifications")),
            setting(
                n!("Sound When Done"),
                n!("Play a sound when an agent finishes."),
                settings_field!("agent_chat.sound_when_done", agent_chat => sound_when_done),
                USER,
            ),
            setting(
                n!("Sound When Input Is Needed"),
                n!("Play a sound when an agent needs your input."),
                settings_field!("agent_chat.sound_when_needs_input", agent_chat => sound_when_needs_input),
                USER,
            ),
            setting(
                n!("Sound On Error"),
                n!("Play a sound when an agent fails."),
                settings_field!("agent_chat.sound_on_error", agent_chat => sound_on_error),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Desktop Notifications"),
                description: if cfg!(target_os = "macos") {
                    n!(
                        "Show a notification when an agent finishes, needs input or fails. Allow Wu to send notifications in System Settings for this to work."
                    )
                } else {
                    n!("Show a notification when an agent finishes, needs input or fails.")
                },
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.notifications"),
                    pick: |settings_content| {
                        settings_content.agent_chat.as_ref()?.notifications.as_ref()
                    },
                    write: |settings_content, value, cx| {
                        settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .notifications = value;
                        if cfg!(target_os = "macos") && value == Some(true) {
                            ask_to_allow_notifications(cx);
                        }
                    },
                }),
                metadata: None,
                files: USER,
            }),
            setting(
                n!("Only In Background"),
                n!("Only notify when Wu is not the active app."),
                settings_field!("agent_chat.notify_only_in_background", agent_chat => notify_only_in_background),
                USER,
            ),
        ]
    }

    fn new_chats_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("New Chats")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Default Effort"),
                description: n!(
                    "The effort new chats start with. Last Used keeps the effort of your last chat with that agent. A model that doesn't offer it uses its own default."
                ),
                field: Box::new(
                    settings_field!("agent_chat.default_effort", agent_chat => default_effort),
                ),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Claude Code Permission"),
                description: n!(
                    "The permission mode new Claude Code chats start with. You can still change it in each chat."
                ),
                field: Box::new(
                    settings_field!("agent_chat.default_permission.claude_code", agent_chat => default_permission => claude_code),
                ),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Codex Permission"),
                description: n!(
                    "The permission mode new Codex chats start with. You can still change it in each chat."
                ),
                field: Box::new(
                    settings_field!("agent_chat.default_permission.codex", agent_chat => default_permission => codex),
                ),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("OpenCode Permission"),
                description: n!(
                    "The permission mode new OpenCode chats start with. You can still change it in each chat."
                ),
                field: Box::new(
                    settings_field!("agent_chat.default_permission.opencode", agent_chat => default_permission => opencode),
                ),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Antigravity Permission"),
                description: n!(
                    "The permission mode new Antigravity chats start with. You can still change it in each chat."
                ),
                field: Box::new(
                    settings_field!("agent_chat.default_permission.antigravity", agent_chat => default_permission => antigravity),
                ),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }

    fn agents_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Agents")),
            setting(
                n!("Claude in Chrome"),
                n!(
                    "Let Claude Code chats use your Chrome browser through the Claude in Chrome extension. Applies from the next message."
                ),
                settings_field!("agent_chat.claude_in_chrome", agent_chat => claude_in_chrome),
                USER,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Claude Code"),
                description: n!(
                    "Show Claude Code in the new chat menu and in Continue Saved Chat. At least one agent stays shown."
                ),
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.agents.claude_code"),
                    pick: |settings_content| {
                        settings_content
                            .agent_chat
                            .as_ref()?
                            .agents
                            .as_ref()?
                            .claude_code
                            .as_ref()
                    },
                    write: |settings_content, value, _| {
                        let agents = settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .agents
                            .get_or_insert_default();
                        agents.claude_code = value;
                        keep_one_agent_shown(agents, |agents| &mut agents.claude_code);
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Codex"),
                description: n!(
                    "Show Codex in the new chat menu and in Continue Saved Chat. At least one agent stays shown."
                ),
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.agents.codex"),
                    pick: |settings_content| {
                        settings_content
                            .agent_chat
                            .as_ref()?
                            .agents
                            .as_ref()?
                            .codex
                            .as_ref()
                    },
                    write: |settings_content, value, _| {
                        let agents = settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .agents
                            .get_or_insert_default();
                        agents.codex = value;
                        keep_one_agent_shown(agents, |agents| &mut agents.codex);
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("OpenCode"),
                description: n!(
                    "Show OpenCode in the new chat menu and in Continue Saved Chat. At least one agent stays shown."
                ),
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.agents.opencode"),
                    pick: |settings_content| {
                        settings_content
                            .agent_chat
                            .as_ref()?
                            .agents
                            .as_ref()?
                            .opencode
                            .as_ref()
                    },
                    write: |settings_content, value, _| {
                        let agents = settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .agents
                            .get_or_insert_default();
                        agents.opencode = value;
                        keep_one_agent_shown(agents, |agents| &mut agents.opencode);
                    },
                }),
                metadata: None,
                files: USER,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Antigravity"),
                description: n!(
                    "Show Antigravity in the new chat menu and in Continue Saved Chat. At least one agent stays shown."
                ),
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.agents.antigravity"),
                    pick: |settings_content| {
                        settings_content
                            .agent_chat
                            .as_ref()?
                            .agents
                            .as_ref()?
                            .antigravity
                            .as_ref()
                    },
                    write: |settings_content, value, _| {
                        let agents = settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .agents
                            .get_or_insert_default();
                        agents.antigravity = value;
                        keep_one_agent_shown(agents, |agents| &mut agents.antigravity);
                    },
                }),
                metadata: None,
                files: USER,
            }),
        ]
    }

    fn context_section() -> [SettingsPageItem; 3] {
        [
            SettingsPageItem::SectionHeader(n!("Context")),
            setting(
                n!("Auto-Compact"),
                n!(
                    "Compact the conversation once its context reaches the limit below. Works with Claude Code and Codex."
                ),
                settings_field!("agent_chat.auto_compact", agent_chat => auto_compact),
                USER,
            ),
            setting(
                n!("Context Limit"),
                n!("The context size, in tokens, that triggers compaction. Between 100K and 1M."),
                settings_field!("agent_chat.auto_compact_limit", agent_chat => auto_compact_limit),
                USER,
            ),
        ]
    }

    fn commit_message_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Commit Messages")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Commit Message Agent"),
                description: n!(
                    "The agent that writes commit messages in the Git panel. When unset, the first installed agent."
                ),
                field: Box::new(SettingField {
                    json_path: Some("agent_chat.commit_message.agent"),
                    pick: |settings_content| {
                        settings_content
                            .agent_chat
                            .as_ref()?
                            .commit_message
                            .as_ref()?
                            .agent
                            .as_ref()
                    },
                    write: |settings_content, value, _| {
                        let commit_message = settings_content
                            .agent_chat
                            .get_or_insert_default()
                            .commit_message
                            .get_or_insert_default();
                        if commit_message.agent != value {
                            commit_message.model = None;
                        }
                        commit_message.agent = value;
                    },
                }),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER,
            }),
            setting(
                n!("Commit Message Model"),
                n!("The model that writes commit messages. When unset, a small, fast model."),
                settings_field!("agent_chat.commit_message.model", agent_chat => commit_message => model),
                USER,
            ),
            setting(
                n!("Commit Message Instructions"),
                n!("Extra instructions for commit messages, such as the language or style to use."),
                settings_field!("agent_chat.commit_message.instructions", agent_chat => commit_message => instructions),
                USER,
            ),
        ]
    }

    SettingsPage {
        title: AGENT_CHAT_PAGE,
        items: concat_sections![
            general_section(),
            chat_section(),
            new_chats_section(),
            agents_section(),
            context_section(),
            commit_message_section(),
            notifications_section()
        ],
    }
}

/// Pages that show only their first setting, the feature's own toggle, while that feature is off.
pub(crate) fn pages_with_feature_off(settings: &SettingsContent) -> Vec<&'static str> {
    let agent_chat_enabled = settings
        .agent_chat
        .as_ref()
        .and_then(|agent_chat| agent_chat.enabled)
        .unwrap_or(true);
    if agent_chat_enabled {
        Vec::new()
    } else {
        vec![AGENT_CHAT_PAGE]
    }
}

const AGENT_CHAT_PAGE: &str = n!("Agent Chat");

fn ask_to_allow_notifications(cx: &App) {
    let permission = cx.request_system_notification_permission();
    cx.spawn(async move |cx| {
        if !permission.await.unwrap_or(false) {
            cx.update(|cx| {
                cx.open_url(&format!(
                    "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={}",
                    release_channel::RELEASE_CHANNEL.app_id()
                ))
            });
        }
    })
    .detach();
}

fn keep_one_agent_shown(
    agents: &mut settings::AgentChatAgentsContent,
    changed: fn(&mut settings::AgentChatAgentsContent) -> &mut Option<bool>,
) {
    let all_hidden = [
        agents.claude_code,
        agents.codex,
        agents.opencode,
        agents.antigravity,
    ]
    .iter()
    .all(|shown| *shown == Some(false));
    if all_hidden {
        *changed(agents) = None;
    }
}

fn network_page() -> SettingsPage {
    fn network_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Network")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Proxy"),
                description: n!("The proxy to use for network requests."),
                field: Box::new(settings_field!("proxy", proxy)),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    placeholder: Some("socks5h://localhost:10808"),
                    ..Default::default()
                })),
                files: USER,
            }),
        ]
    }

    SettingsPage {
        title: n!("Network"),
        items: concat_sections![network_section()],
    }
}

fn language_settings_field<T>(
    settings_content: &SettingsContent,
    get_language_setting_field: fn(&LanguageSettingsContent) -> Option<&T>,
) -> Option<&T> {
    let all_languages = &settings_content.project.all_languages;

    active_language()
        .and_then(|current_language_name| {
            all_languages
                .languages
                .0
                .get(current_language_name.as_ref())
        })
        .and_then(get_language_setting_field)
        .or_else(|| get_language_setting_field(&all_languages.defaults))
}

fn language_settings_field_mut<T>(
    settings_content: &mut SettingsContent,
    value: Option<T>,
    write: fn(&mut LanguageSettingsContent, Option<T>),
) {
    let all_languages = &mut settings_content.project.all_languages;
    let language_content = if let Some(current_language) = active_language() {
        all_languages
            .languages
            .0
            .entry(current_language.to_string())
            .or_default()
    } else {
        &mut all_languages.defaults
    };
    write(language_content, value);
}

pub(crate) fn language_settings_data() -> Box<[SettingsPageItem]> {
    fn indentation_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Indentation")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Tab Size"),
                description: n!("How many columns a tab should occupy."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).tab_size"), // TODO(cameron): not JQ syntax because not URL-safe
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.tab_size.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.tab_size = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Hard Tabs"),
                n!("Whether to indent lines using tab characters, as opposed to multiple spaces."),
                language_field!("languages.$(language).hard_tabs", hard_tabs),
                USER | PROJECT,
            ),
            setting(
                n!("Auto Indent"),
                n!("Controls automatic indentation behavior when typing."),
                language_field!("languages.$(language).auto_indent", auto_indent),
                USER | PROJECT,
            ),
            setting(
                n!("Auto Indent On Paste"),
                n!(
                    "Whether indentation of pasted content should be adjusted based on the context."
                ),
                language_field!(
                    "languages.$(language).auto_indent_on_paste",
                    auto_indent_on_paste
                ),
                USER | PROJECT,
            ),
        ]
    }

    fn wrapping_section() -> [SettingsPageItem; 7] {
        [
            SettingsPageItem::SectionHeader(n!("Wrapping")),
            setting(
                n!("Soft Wrap"),
                n!("How to soft-wrap long lines of text."),
                language_field!("languages.$(language).soft_wrap", soft_wrap),
                USER | PROJECT,
            ),
            setting(
                n!("Soft Wrap Indent"),
                n!("How to indent soft-wrapped lines."),
                language_field!("languages.$(language).soft_wrap_indent", soft_wrap_indent),
                USER | PROJECT,
            ),
            setting(
                n!("Show Wrap Guides"),
                n!("Show wrap guides in the editor."),
                language_field!("languages.$(language).show_wrap_guides", show_wrap_guides),
                USER | PROJECT,
            ),
            setting(
                n!("Preferred Line Length"),
                n!(
                    "The column at which to soft-wrap lines, for buffers where soft-wrap is enabled."
                ),
                language_field!(
                    "languages.$(language).preferred_line_length",
                    preferred_line_length
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Wrap Guides"),
                description: n!("Character counts at which to show wrap guides in the editor."),
                field: Box::new(
                    language_field!("languages.$(language).wrap_guides", wrap_guides)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Allow Rewrap"),
                n!("Controls where the `editor::rewrap` action is allowed for this language."),
                language_field!("languages.$(language).allow_rewrap", allow_rewrap),
                USER | PROJECT,
            ),
        ]
    }

    fn indent_guides_section() -> [SettingsPageItem; 6] {
        [
            SettingsPageItem::SectionHeader(n!("Indent Guides")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Enabled"),
                description: n!("Display indent guides in the editor."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).indent_guides.enabled"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language
                                .indent_guides
                                .as_ref()
                                .and_then(|indent_guides| indent_guides.enabled.as_ref())
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.indent_guides.get_or_insert_default().enabled = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Line Width"),
                description: n!("The width of the indent guides in pixels, between 1 and 10."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).indent_guides.line_width"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language
                                .indent_guides
                                .as_ref()
                                .and_then(|indent_guides| indent_guides.line_width.as_ref())
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.indent_guides.get_or_insert_default().line_width = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Active Line Width"),
                description: n!(
                    "The width of the active indent guide in pixels, between 1 and 10."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).indent_guides.active_line_width"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language
                                .indent_guides
                                .as_ref()
                                .and_then(|indent_guides| indent_guides.active_line_width.as_ref())
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .indent_guides
                                .get_or_insert_default()
                                .active_line_width = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Coloring"),
                description: n!("Determines how indent guides are colored."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).indent_guides.coloring"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language
                                .indent_guides
                                .as_ref()
                                .and_then(|indent_guides| indent_guides.coloring.as_ref())
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.indent_guides.get_or_insert_default().coloring = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Background Coloring"),
                description: n!("Determines how indent guide backgrounds are colored."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).indent_guides.background_coloring"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.indent_guides.as_ref().and_then(|indent_guides| {
                                indent_guides.background_coloring.as_ref()
                            })
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .indent_guides
                                .get_or_insert_default()
                                .background_coloring = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn formatting_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Formatting")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Format On Save"),
                description: n!(
                    "On: format the whole buffer.\nOff: do not format.\nModifications: format only lines with unstaged changes; skips formatting when a git diff or LSP range formatting is unavailable.\nModifications If Available: same, but falls back to formatting the whole buffer."
                ),
                field: Box::new(
                    // TODO(settings_ui): this setting should just be a bool
                    language_field!("languages.$(language).format_on_save", format_on_save),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Remove Trailing Whitespace On Save"),
                n!(
                    "Whether or not to remove any trailing whitespace from lines of a buffer before saving it."
                ),
                language_field!(
                    "languages.$(language).remove_trailing_whitespace_on_save",
                    remove_trailing_whitespace_on_save
                ),
                USER | PROJECT,
            ),
            setting(
                n!("Ensure Final Newline On Save"),
                n!(
                    "Whether or not to ensure there's a single newline at the end of a buffer when saving it."
                ),
                language_field!(
                    "languages.$(language).ensure_final_newline_on_save",
                    ensure_final_newline_on_save
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Line Ending"),
                description: n!(
                    "How line endings should be handled for new files and during format and save operations."
                ),
                field: Box::new(language_field!(
                    "languages.$(language).line_ending",
                    line_ending
                )),
                metadata: Some(Box::new(SettingsFieldMetadata {
                    should_do_titlecase: Some(false),
                    ..Default::default()
                })),
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Formatter"),
                description: n!("How to perform a buffer format."),
                field: Box::new(
                    language_field!("languages.$(language).formatter", formatter).unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Use On Type Format"),
                n!(
                    "Whether to use additional LSP queries to format (and amend) the code after every \"trigger\" symbol input, defined by LSP server capabilities"
                ),
                language_field!(
                    "languages.$(language).use_on_type_format",
                    use_on_type_format
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Code Actions On Format"),
                description: n!("Additional code actions to run when formatting."),
                field: Box::new(
                    language_field!(
                        "languages.$(language).code_actions_on_format",
                        code_actions_on_format
                    )
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn autoclose_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Autoclose")),
            setting(
                n!("Use Autoclose"),
                n!(
                    "Whether to automatically type closing characters for you. For example, when you type '(', Wu will automatically add a closing ')' at the correct position."
                ),
                language_field!("languages.$(language).use_autoclose", use_autoclose),
                USER | PROJECT,
            ),
            setting(
                n!("Use Auto Surround"),
                n!(
                    "Whether to automatically surround text with characters for you. For example, when you select text and type '(', Wu will automatically surround text with ()."
                ),
                language_field!("languages.$(language).use_auto_surround", use_auto_surround),
                USER | PROJECT,
            ),
            setting(
                n!("Always Treat Brackets As Autoclosed"),
                n!(
                    "Controls whether the closing characters are always skipped over and auto-removed no matter how they were inserted."
                ),
                language_field!(
                    "languages.$(language).always_treat_brackets_as_autoclosed",
                    always_treat_brackets_as_autoclosed
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("JSX Tag Auto Close"),
                description: n!("Whether to automatically close JSX tags."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).jsx_tag_auto_close"),
                    // TODO(settings_ui): this setting should just be a bool
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.jsx_tag_auto_close.as_ref()?.enabled.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.jsx_tag_auto_close.get_or_insert_default().enabled = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn whitespace_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Whitespace")),
            setting(
                n!("Show Whitespaces"),
                n!("Whether to show tabs and spaces in the editor."),
                language_field!("languages.$(language).show_whitespaces", show_whitespaces),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Space Whitespace Indicator"),
                description: n!(
                    "Visible character used to render space characters when show_whitespaces is enabled (default: \"•\")"
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("languages.$(language).whitespace_map.space"),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language.whitespace_map.as_ref()?.space.as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language.whitespace_map.get_or_insert_default().space = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Tab Whitespace Indicator"),
                description: n!(
                    "Visible character used to render tab characters when show_whitespaces is enabled (default: \"→\")"
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("languages.$(language).whitespace_map.tab"),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language.whitespace_map.as_ref()?.tab.as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language.whitespace_map.get_or_insert_default().tab = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn completions_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Completions")),
            setting(
                n!("Show Completions On Input"),
                n!(
                    "Whether to pop the completions menu while typing in an editor without explicitly requesting it."
                ),
                language_field!(
                    "languages.$(language).show_completions_on_input",
                    show_completions_on_input
                ),
                USER | PROJECT,
            ),
            setting(
                n!("Show Completion Documentation"),
                n!(
                    "Whether to display inline and alongside documentation for items in the completions menu."
                ),
                language_field!(
                    "languages.$(language).show_completion_documentation",
                    show_completion_documentation
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Words"),
                description: n!("Controls how words are completed."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).completions.words"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.completions.as_ref()?.words.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.completions.get_or_insert_default().words = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Words Min Length"),
                description: n!(
                    "How many characters has to be in the completions query to automatically show the words-based completions."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).completions.words_min_length"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.completions.as_ref()?.words_min_length.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .completions
                                .get_or_insert_default()
                                .words_min_length = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Completion Menu Scrollbar"),
                n!("When to show the scrollbar in the completion menu."),
                settings_field!(
                    "editor.completion_menu_scrollbar",
                    editor.completion_menu_scrollbar
                ),
                USER,
            ),
            setting(
                n!("Completion Detail Alignment"),
                n!("Whether to align detail text in code completions context menus left or right."),
                settings_field!(
                    "editor.completion_detail_alignment",
                    editor.completion_detail_alignment
                ),
                USER,
            ),
            setting(
                n!("Completion Menu Item Kind"),
                n!(
                    "How to display the LSP item kind (function, method, variable, etc.) of each entry in the completions menu."
                ),
                settings_field!(
                    "editor.completion_menu_item_kind",
                    editor.completion_menu_item_kind
                ),
                USER,
            ),
        ]
    }

    fn inlay_hints_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("Inlay Hints")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Enabled"),
                description: n!("Global switch to toggle hints on and off."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.enabled"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.enabled.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.inlay_hints.get_or_insert_default().enabled = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Value Hints"),
                description: n!("Global switch to toggle inline values on and off when debugging."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.show_value_hints"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.show_value_hints.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .inlay_hints
                                .get_or_insert_default()
                                .show_value_hints = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Type Hints"),
                description: n!("Whether type hints should be shown."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.show_type_hints"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.show_type_hints.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.inlay_hints.get_or_insert_default().show_type_hints = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Parameter Hints"),
                description: n!("Whether parameter hints should be shown."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.show_parameter_hints"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.show_parameter_hints.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .inlay_hints
                                .get_or_insert_default()
                                .show_parameter_hints = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Other Hints"),
                description: n!("Whether other hints should be shown."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.show_other_hints"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.show_other_hints.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .inlay_hints
                                .get_or_insert_default()
                                .show_other_hints = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Show Background"),
                description: n!("Show a background for inlay hints."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.show_background"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.show_background.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.inlay_hints.get_or_insert_default().show_background = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Edit Debounce Ms"),
                description: n!(
                    "Whether or not to debounce inlay hints updates after buffer edits (set to 0 to disable debouncing)."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.edit_debounce_ms"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.edit_debounce_ms.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .inlay_hints
                                .get_or_insert_default()
                                .edit_debounce_ms = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Scroll Debounce Ms"),
                description: n!(
                    "Whether or not to debounce inlay hints updates after buffer scrolls (set to 0 to disable debouncing)."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).inlay_hints.scroll_debounce_ms"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.inlay_hints.as_ref()?.scroll_debounce_ms.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .inlay_hints
                                .get_or_insert_default()
                                .scroll_debounce_ms = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Toggle On Modifiers Press"),
                description: n!(
                    "Toggles inlay hints (hides or shows) when the user presses the modifiers specified."
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some(
                            "languages.$(language).inlay_hints.toggle_on_modifiers_press",
                        ),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language
                                    .inlay_hints
                                    .as_ref()?
                                    .toggle_on_modifiers_press
                                    .as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language
                                        .inlay_hints
                                        .get_or_insert_default()
                                        .toggle_on_modifiers_press = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn tasks_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("Tasks")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Enabled"),
                description: n!("Whether tasks are enabled for this language."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).tasks.enabled"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.tasks.as_ref()?.enabled.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.tasks.get_or_insert_default().enabled = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Variables"),
                description: n!("Extra task variables to set for a particular language."),
                field: Box::new(
                    SettingField {
                        json_path: Some("languages.$(language).tasks.variables"),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language.tasks.as_ref()?.variables.as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language.tasks.get_or_insert_default().variables = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Prefer LSP"),
                description: n!("Use LSP tasks over Wu language extension tasks."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).tasks.prefer_lsp"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.tasks.as_ref()?.prefer_lsp.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.tasks.get_or_insert_default().prefer_lsp = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn miscellaneous_section() -> [SettingsPageItem; 8] {
        [
            SettingsPageItem::SectionHeader(n!("Miscellaneous")),
            setting(
                n!("Language Detection"),
                n!("Whether to enable automatic language detection in unsaved buffers."),
                settings_field!("language_detection", editor.language_detection),
                USER,
            ),
            setting(
                n!("Word Diff Enabled"),
                n!(
                    "Whether to enable word diff highlighting in the editor. When enabled, changed words within modified lines are highlighted to show exactly what changed."
                ),
                language_field!("languages.$(language).word_diff_enabled", word_diff_enabled),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Debuggers"),
                description: n!("Preferred debuggers for this language."),
                field: Box::new(
                    language_field!("languages.$(language).debuggers", debuggers).unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Middle Click Paste"),
                n!("Enable middle-click paste on Linux."),
                settings_field!(
                    "languages.$(language).editor.middle_click_paste",
                    editor.middle_click_paste
                ),
                USER,
            ),
            setting(
                n!("Extend Comment On Newline"),
                n!(
                    "Whether to start a new line with a comment when a previous line is a comment as well."
                ),
                language_field!(
                    "languages.$(language).extend_comment_on_newline",
                    extend_comment_on_newline
                ),
                USER | PROJECT,
            ),
            setting(
                n!("Colorize Brackets"),
                n!("Whether to colorize brackets in the editor."),
                language_field!("languages.$(language).colorize_brackets", colorize_brackets),
                USER | PROJECT,
            ),
            setting(
                n!("Vim/Emacs Modeline Support"),
                n!("Number of lines to search for modelines (set to 0 to disable)."),
                settings_field!("modeline_lines", modeline_lines),
                USER | PROJECT,
            ),
        ]
    }

    fn global_only_miscellaneous_sub_section() -> [SettingsPageItem; 4] {
        [
            setting(
                n!("Image Viewer"),
                n!("The unit for image file sizes."),
                settings_field!("image_viewer.unit", image_viewer => unit),
                USER,
            ),
            setting(
                n!("Open Markdown Files in Preview"),
                n!("Whether to automatically open Markdown files in the preview."),
                settings_field!("markdown_preview.open_markdown_files_in_preview", markdown_preview => open_markdown_files_in_preview),
                USER,
            ),
            SettingsPageItem::DynamicItem(DynamicItem {
                discriminant: SettingItem {
                    files: USER,
                    title: n!("Limit Markdown Preview Width"),
                    description: n!(
                        "Whether to constrain the markdown preview content to a maximum width, centering it when the pane is wider, for optimal readability."
                    ),
                    field: Box::new(SettingField::<bool> {
                        json_path: Some("markdown_preview.limit_content_width"),
                        pick: |settings_content| {
                            settings_content
                                .markdown_preview
                                .as_ref()?
                                .limit_content_width
                                .as_ref()
                        },
                        write: |settings_content, value, _| {
                            settings_content
                                .markdown_preview
                                .get_or_insert_default()
                                .limit_content_width = value;
                        },
                    }),
                    metadata: None,
                },
                pick_discriminant: |settings_content| {
                    let enabled = settings_content
                        .markdown_preview
                        .as_ref()?
                        .limit_content_width
                        .unwrap_or(true);
                    Some(if enabled { 1 } else { 0 })
                },
                fields: vec![
                    vec![],
                    vec![SettingItem {
                        files: USER,
                        title: n!("Max Width"),
                        description: n!(
                            "Maximum content width in pixels. Content will be centered when the pane is wider than this value."
                        ),
                        field: Box::new(
                            settings_field!("markdown_preview.max_width", markdown_preview => max_width),
                        ),
                        metadata: None,
                    }],
                ],
            }),
            setting(
                n!("Drop Size Target"),
                n!(
                    "Relative size of the drop target in the editor that will open dropped file as a split pane."
                ),
                settings_field!("drop_target_size", workspace.drop_target_size),
                USER,
            ),
        ]
    }

    let is_global = active_language().is_none();

    let code_lens_item = [setting(
        n!("Code Lens"),
        n!("Whether and how to display code lenses from language servers."),
        settings_field!("code_lens", editor.code_lens),
        USER,
    )];

    let lsp_document_colors_item = [setting(
        n!("LSP Document Colors"),
        n!("How to render LSP color previews in the editor."),
        settings_field!("lsp_document_colors", editor.lsp_document_colors),
        USER,
    )];

    if is_global {
        concat_sections!(
            indentation_section(),
            wrapping_section(),
            indent_guides_section(),
            formatting_section(),
            autoclose_section(),
            whitespace_section(),
            completions_section(),
            inlay_hints_section(),
            code_lens_item,
            lsp_document_colors_item,
            tasks_section(),
            miscellaneous_section(),
            global_only_miscellaneous_sub_section(),
        )
    } else {
        concat_sections!(
            indentation_section(),
            wrapping_section(),
            indent_guides_section(),
            formatting_section(),
            autoclose_section(),
            whitespace_section(),
            completions_section(),
            inlay_hints_section(),
            code_lens_item,
            tasks_section(),
            miscellaneous_section(),
        )
    }
}

/// LanguageSettings items that should be included in the "Languages & Tools" page
/// not the "Editor" page
pub(crate) fn non_editor_language_settings_data() -> Box<[SettingsPageItem]> {
    fn lsp_section() -> [SettingsPageItem; 10] {
        [
            SettingsPageItem::SectionHeader(n!("LSP")),
            setting(
                n!("Enable Language Server"),
                n!("Whether to use language servers to provide code intelligence."),
                language_field!(
                    "languages.$(language).enable_language_server",
                    enable_language_server
                ),
                USER | PROJECT,
            ),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Language Servers"),
                description: n!(
                    "The list of language servers to use (or disable) for this language."
                ),
                field: Box::new(
                    language_field!("languages.$(language).language_servers", language_servers)
                        .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            setting(
                n!("Linked Edits"),
                n!(
                    "Whether to perform linked edits of associated ranges, if the LS supports it. For example, when editing opening <html> tag, the contents of the closing </html> tag will be edited as well."
                ),
                language_field!("languages.$(language).linked_edits", linked_edits),
                USER | PROJECT,
            ),
            setting(
                n!("Go To Definition Fallback"),
                n!(
                    "Whether to follow-up empty Go to definition responses from the language server."
                ),
                settings_field!(
                    "go_to_definition_fallback",
                    editor.go_to_definition_fallback
                ),
                USER,
            ),
            setting(
                n!("Go To Definition Scroll Strategy"),
                n!(
                    "How to scroll the target into view when navigating to a definition or reference."
                ),
                settings_field!(
                    "go_to_definition_scroll_strategy",
                    editor.go_to_definition_scroll_strategy
                ),
                USER,
            ),
            setting(
                n!("LSP Results Location"),
                n!(
                    "Where to show LSP results that can contain multiple locations (Go to Definition, Go to Implementation, Find All References)."
                ),
                settings_field!("lsp_results_location", editor.lsp_results_location),
                USER,
            ),
            setting(
                n!("Semantic Tokens"),
                n!(
                    "Off: Do not request semantic tokens from language servers.\nCombined: Use LSP semantic tokens together with tree-sitter highlighting.\nFull: Use LSP semantic tokens exclusively, replacing tree-sitter highlighting."
                ),
                settings_field!(
                    "languages.$(language).semantic_tokens",
                    project.all_languages.defaults.semantic_tokens
                ),
                USER | PROJECT,
            ),
            setting(
                n!("LSP Folding Ranges"),
                n!(
                    "When enabled, use folding ranges from the language server instead of indent-based folding."
                ),
                language_field!(
                    "languages.$(language).document_folding_ranges",
                    document_folding_ranges
                ),
                USER | PROJECT,
            ),
            setting(
                n!("LSP Document Symbols"),
                n!(
                    "When enabled, use the language server's document symbols for outlines and breadcrumbs instead of tree-sitter."
                ),
                language_field!("languages.$(language).document_symbols", document_symbols),
                USER | PROJECT,
            ),
        ]
    }

    fn lsp_completions_section() -> [SettingsPageItem; 4] {
        [
            SettingsPageItem::SectionHeader(n!("LSP Completions")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Enabled"),
                description: n!("Whether to fetch LSP completions or not."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).completions.lsp"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.completions.as_ref()?.lsp.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.completions.get_or_insert_default().lsp = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Fetch Timeout (milliseconds)"),
                description: n!(
                    "When fetching LSP completions, determines how long to wait for a response of a particular server (set to 0 to wait indefinitely)."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).completions.lsp_fetch_timeout_ms"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.completions.as_ref()?.lsp_fetch_timeout_ms.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language
                                .completions
                                .get_or_insert_default()
                                .lsp_fetch_timeout_ms = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Insert Mode"),
                description: n!("Controls how LSP completions are inserted."),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).completions.lsp_insert_mode"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.completions.as_ref()?.lsp_insert_mode.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.completions.get_or_insert_default().lsp_insert_mode = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn debugger_section() -> [SettingsPageItem; 2] {
        [
            SettingsPageItem::SectionHeader(n!("Debuggers")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Debuggers"),
                description: n!("Preferred debuggers for this language."),
                field: Box::new(
                    language_field!("languages.$(language).debuggers", debuggers).unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    fn prettier_section() -> [SettingsPageItem; 5] {
        [
            SettingsPageItem::SectionHeader(n!("Prettier")),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Allowed"),
                description: n!(
                    "Enables or disables formatting with Prettier for a given language."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).prettier.allowed"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.prettier.as_ref()?.allowed.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.prettier.get_or_insert_default().allowed = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Parser"),
                description: n!(
                    "Forces Prettier integration to use a specific parser name when formatting files with the language."
                ),
                field: Box::new(SettingField {
                    json_path: Some("languages.$(language).prettier.parser"),
                    pick: |settings_content| {
                        language_settings_field(settings_content, |language| {
                            language.prettier.as_ref()?.parser.as_ref()
                        })
                    },
                    write: |settings_content, value, _| {
                        language_settings_field_mut(settings_content, value, |language, value| {
                            language.prettier.get_or_insert_default().parser = value;
                        })
                    },
                }),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Plugins"),
                description: n!(
                    "Forces Prettier integration to use specific plugins when formatting files with the language."
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("languages.$(language).prettier.plugins"),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language.prettier.as_ref()?.plugins.as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language.prettier.get_or_insert_default().plugins = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
            SettingsPageItem::SettingItem(SettingItem {
                title: n!("Options"),
                description: n!(
                    "Default Prettier options, in the format as in package.json section for Prettier."
                ),
                field: Box::new(
                    SettingField {
                        json_path: Some("languages.$(language).prettier.options"),
                        pick: |settings_content| {
                            language_settings_field(settings_content, |language| {
                                language.prettier.as_ref()?.options.as_ref()
                            })
                        },
                        write: |settings_content, value, _| {
                            language_settings_field_mut(
                                settings_content,
                                value,
                                |language, value| {
                                    language.prettier.get_or_insert_default().options = value;
                                },
                            )
                        },
                    }
                    .unimplemented(),
                ),
                metadata: None,
                files: USER | PROJECT,
            }),
        ]
    }

    concat_sections!(
        lsp_section(),
        lsp_completions_section(),
        debugger_section(),
        prettier_section(),
    )
}

fn show_scrollbar_or_editor(
    settings_content: &SettingsContent,
    show: fn(&SettingsContent) -> Option<&settings::ShowScrollbar>,
) -> Option<&settings::ShowScrollbar> {
    show(settings_content).or(settings_content
        .editor
        .scrollbar
        .as_ref()
        .and_then(|scrollbar| scrollbar.show.as_ref()))
}

fn dynamic_variants<T>() -> &'static [T::Discriminant]
where
    T: strum::IntoDiscriminant,
    T::Discriminant: strum::VariantArray,
{
    <<T as strum::IntoDiscriminant>::Discriminant as strum::VariantArray>::VARIANTS
}

#[cfg(test)]
mod tests {
    use super::keep_one_agent_shown;
    use settings::AgentChatAgentsContent;

    #[test]
    fn hiding_the_last_shown_agent_keeps_it_shown() {
        let mut agents = AgentChatAgentsContent {
            claude_code: Some(false),
            codex: Some(false),
            opencode: None,
            antigravity: Some(false),
        };
        keep_one_agent_shown(&mut agents, |agents| &mut agents.opencode);
        assert_eq!(agents.opencode, None);
        agents.opencode = Some(false);
        keep_one_agent_shown(&mut agents, |agents| &mut agents.opencode);
        assert_eq!(agents.opencode, None);
        agents.codex = Some(true);
        agents.opencode = Some(false);
        keep_one_agent_shown(&mut agents, |agents| &mut agents.opencode);
        assert_eq!(agents.opencode, Some(false));
    }
}
