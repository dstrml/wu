use gpui::{Hsla, rgba};
use std::sync::LazyLock;

use crate::ColorScale;
use crate::scale::{ColorScaleSet, ColorScales};
use crate::{SystemColors, ThemeColors};

pub(crate) fn neutral() -> &'static ColorScaleSet {
    static NEUTRAL: LazyLock<ColorScaleSet> = LazyLock::new(sand);
    &NEUTRAL
}

const ADDED_COLOR: Hsla = Hsla {
    h: 134. / 360.,
    s: 0.55,
    l: 0.40,
    a: 1.0,
};
const WORD_ADDED_COLOR: Hsla = Hsla {
    h: 134. / 360.,
    s: 0.55,
    l: 0.40,
    a: 0.35,
};
const MODIFIED_COLOR: Hsla = Hsla {
    h: 48. / 360.,
    s: 0.76,
    l: 0.47,
    a: 1.0,
};
const REMOVED_COLOR: Hsla = Hsla {
    h: 350. / 360.,
    s: 0.88,
    l: 0.25,
    a: 1.0,
};
const WORD_DELETED_COLOR: Hsla = Hsla {
    h: 350. / 360.,
    s: 0.88,
    l: 0.25,
    a: 0.80,
};

/// The default colors for the theme.
///
/// Themes that do not specify all colors are refined off of these defaults.
impl ThemeColors {
    /// Returns the default colors for light themes.
    ///
    /// Themes that do not specify all colors are refined off of these defaults.
    pub fn light() -> Self {
        let system = SystemColors::default();

        Self {
            border: neutral().light().step_6(),
            border_variant: neutral().light().step_5(),
            border_focused: blue().light().step_5(),
            border_selected: blue().light().step_5(),
            border_transparent: system.transparent,
            border_disabled: neutral().light().step_3(),
            elevated_surface_background: neutral().light().step_2(),
            surface_background: neutral().light().step_2(),
            background: neutral().light().step_1(),
            element_background: neutral().light().step_3(),
            element_hover: neutral().light_alpha().step_4(),
            element_active: neutral().light_alpha().step_5(),
            element_selected: neutral().light_alpha().step_5(),
            element_disabled: neutral().light_alpha().step_3(),
            element_selection_background: blue().light().step_3().alpha(0.25),
            drop_target_background: blue().light_alpha().step_2(),
            drop_target_border: neutral().light().step_12(),
            ghost_element_background: system.transparent,
            ghost_element_hover: neutral().light_alpha().step_3(),
            ghost_element_active: neutral().light_alpha().step_4(),
            ghost_element_selected: neutral().light_alpha().step_5(),
            ghost_element_disabled: neutral().light_alpha().step_3(),
            text: neutral().light().step_12(),
            text_muted: neutral().light().step_10(),
            text_placeholder: neutral().light().step_10(),
            text_disabled: neutral().light().step_9(),
            text_accent: blue().light().step_11(),
            icon: neutral().light().step_11(),
            icon_muted: neutral().light().step_10(),
            icon_disabled: neutral().light().step_9(),
            icon_placeholder: neutral().light().step_10(),
            icon_accent: blue().light().step_11(),
            debugger_accent: red().light().step_10(),
            status_bar_background: neutral().light().step_2(),
            title_bar_background: neutral().light().step_2(),
            title_bar_inactive_background: neutral().light().step_3(),
            toolbar_background: neutral().light().step_1(),
            tab_bar_background: neutral().light().step_2(),
            tab_inactive_background: neutral().light().step_2(),
            tab_active_background: neutral().light().step_1(),
            search_match_background: neutral().light().step_5(),
            search_active_match_background: neutral().light().step_7(),
            panel_background: neutral().light().step_2(),
            panel_focused_border: blue().light().step_10(),
            panel_indent_guide: neutral().light_alpha().step_5(),
            panel_indent_guide_hover: neutral().light_alpha().step_6(),
            panel_indent_guide_active: neutral().light_alpha().step_6(),
            panel_overlay_background: neutral().light().step_2(),
            panel_overlay_hover: neutral().light().step_4(),
            pane_focused_border: blue().light().step_5(),
            pane_group_border: neutral().light().step_6(),
            scrollbar_thumb_background: neutral().light_alpha().step_3(),
            scrollbar_thumb_hover_background: neutral().light_alpha().step_4(),
            scrollbar_thumb_active_background: neutral().light_alpha().step_5(),
            scrollbar_thumb_border: gpui::transparent_black(),
            scrollbar_track_background: gpui::transparent_black(),
            scrollbar_track_border: neutral().light().step_5(),
            minimap_thumb_background: neutral().light_alpha().step_3().alpha(0.7),
            minimap_thumb_hover_background: neutral().light_alpha().step_4().alpha(0.7),
            minimap_thumb_active_background: neutral().light_alpha().step_5().alpha(0.7),
            minimap_thumb_border: gpui::transparent_black(),
            editor_foreground: neutral().light().step_12(),
            editor_code_lens_foreground: None,
            editor_background: neutral().light().step_1(),
            editor_gutter_background: neutral().light().step_1(),
            editor_subheader_background: neutral().light().step_2(),
            editor_active_line_background: neutral().light_alpha().step_3(),
            editor_highlighted_line_background: neutral().light_alpha().step_3(),
            editor_debugger_active_line_background: yellow().dark_alpha().step_3(),
            editor_line_number: neutral().light().step_10(),
            editor_hover_line_number: neutral().light().step_12(),
            editor_active_line_number: neutral().light().step_11(),
            editor_invisible: neutral().light().step_10(),
            editor_wrap_guide: neutral().light_alpha().step_7(),
            editor_active_wrap_guide: neutral().light_alpha().step_8(),
            editor_indent_guide: neutral().light_alpha().step_5(),
            editor_indent_guide_active: neutral().light_alpha().step_6(),
            editor_document_highlight_read_background: neutral().light_alpha().step_3(),
            editor_document_highlight_write_background: neutral().light_alpha().step_4(),
            editor_document_highlight_bracket_background: green().light_alpha().step_5(),
            editor_diff_hunk_added_background: ADDED_COLOR.opacity(0.16),
            editor_diff_hunk_added_hollow_background: ADDED_COLOR.opacity(0.08),
            editor_diff_hunk_added_hollow_border: ADDED_COLOR.opacity(0.48),
            editor_diff_hunk_deleted_background: REMOVED_COLOR.opacity(0.16),
            editor_diff_hunk_deleted_hollow_background: REMOVED_COLOR.opacity(0.08),
            editor_diff_hunk_deleted_hollow_border: REMOVED_COLOR.opacity(0.48),
            terminal_background: neutral().light().step_1(),
            terminal_foreground: black().light().step_12(),
            terminal_bright_foreground: black().light().step_11(),
            terminal_dim_foreground: black().light().step_10(),
            terminal_ansi_background: neutral().light().step_1(),
            terminal_ansi_bright_black: black().light().step_11(),
            terminal_ansi_bright_red: red().light().step_10(),
            terminal_ansi_bright_green: green().light().step_10(),
            terminal_ansi_bright_yellow: yellow().light().step_10(),
            terminal_ansi_bright_blue: blue().light().step_10(),
            terminal_ansi_bright_magenta: violet().light().step_10(),
            terminal_ansi_bright_cyan: cyan().light().step_10(),
            terminal_ansi_bright_white: neutral().light().step_11(),
            terminal_ansi_black: black().light().step_12(),
            terminal_ansi_red: red().light().step_11(),
            terminal_ansi_green: green().light().step_11(),
            terminal_ansi_yellow: yellow().light().step_11(),
            terminal_ansi_blue: blue().light().step_11(),
            terminal_ansi_magenta: violet().light().step_11(),
            terminal_ansi_cyan: cyan().light().step_11(),
            terminal_ansi_white: neutral().light().step_12(),
            terminal_ansi_dim_black: black().light().step_11(),
            terminal_ansi_dim_red: red().light().step_10(),
            terminal_ansi_dim_green: green().light().step_10(),
            terminal_ansi_dim_yellow: yellow().light().step_10(),
            terminal_ansi_dim_blue: blue().light().step_10(),
            terminal_ansi_dim_magenta: violet().light().step_10(),
            terminal_ansi_dim_cyan: cyan().light().step_10(),
            terminal_ansi_dim_white: neutral().light().step_11(),
            link_text_hover: orange().light().step_10(),
            version_control_added: ADDED_COLOR,
            version_control_deleted: REMOVED_COLOR,
            version_control_modified: MODIFIED_COLOR,
            version_control_renamed: MODIFIED_COLOR,
            version_control_conflict: orange().light().step_12(),
            version_control_ignored: gray().light().step_12(),
            version_control_word_added: WORD_ADDED_COLOR,
            version_control_word_deleted: WORD_DELETED_COLOR,
            version_control_conflict_marker_ours: green().light().step_10().alpha(0.5),
            version_control_conflict_marker_theirs: blue().light().step_10().alpha(0.5),
        }
    }

    /// Returns the default colors for dark themes.
    ///
    /// Themes that do not specify all colors are refined off of these defaults.
    pub fn dark() -> Self {
        let system = SystemColors::default();

        Self {
            border: neutral().dark().step_6(),
            border_variant: neutral().dark().step_5(),
            border_focused: blue().dark().step_5(),
            border_selected: blue().dark().step_5(),
            border_transparent: system.transparent,
            border_disabled: neutral().dark().step_3(),
            elevated_surface_background: neutral().dark().step_2(),
            surface_background: neutral().dark().step_2(),
            background: neutral().dark().step_1(),
            element_background: neutral().dark().step_3(),
            element_hover: neutral().dark_alpha().step_4(),
            element_active: neutral().dark_alpha().step_5(),
            element_selected: neutral().dark_alpha().step_5(),
            element_disabled: neutral().dark_alpha().step_3(),
            element_selection_background: blue().dark().step_3().alpha(0.25),
            drop_target_background: blue().dark_alpha().step_2(),
            drop_target_border: neutral().dark().step_12(),
            ghost_element_background: system.transparent,
            ghost_element_hover: neutral().dark_alpha().step_4(),
            ghost_element_active: neutral().dark_alpha().step_5(),
            ghost_element_selected: neutral().dark_alpha().step_5(),
            ghost_element_disabled: neutral().dark_alpha().step_3(),
            text: neutral().dark().step_12(),
            text_muted: neutral().dark().step_11(),
            text_placeholder: neutral().dark().step_10(),
            text_disabled: neutral().dark().step_9(),
            text_accent: blue().dark().step_11(),
            icon: neutral().dark().step_11(),
            icon_muted: neutral().dark().step_10(),
            icon_disabled: neutral().dark().step_9(),
            icon_placeholder: neutral().dark().step_10(),
            icon_accent: blue().dark().step_11(),
            debugger_accent: red().light().step_10(),
            status_bar_background: neutral().dark().step_2(),
            title_bar_background: neutral().dark().step_2(),
            title_bar_inactive_background: neutral().dark().step_3(),
            toolbar_background: neutral().dark().step_1(),
            tab_bar_background: neutral().dark().step_2(),
            tab_inactive_background: neutral().dark().step_2(),
            tab_active_background: neutral().dark().step_1(),
            search_match_background: neutral().dark().step_5(),
            search_active_match_background: neutral().dark().step_3(),
            panel_background: neutral().dark().step_2(),
            panel_focused_border: blue().dark().step_8(),
            panel_indent_guide: neutral().dark_alpha().step_4(),
            panel_indent_guide_hover: neutral().dark_alpha().step_6(),
            panel_indent_guide_active: neutral().dark_alpha().step_6(),
            panel_overlay_background: neutral().dark().step_2(),
            panel_overlay_hover: neutral().dark().step_4(),
            pane_focused_border: blue().dark().step_5(),
            pane_group_border: neutral().dark().step_6(),
            scrollbar_thumb_background: neutral().dark_alpha().step_3(),
            scrollbar_thumb_hover_background: neutral().dark_alpha().step_4(),
            scrollbar_thumb_active_background: neutral().dark_alpha().step_5(),
            scrollbar_thumb_border: gpui::transparent_black(),
            scrollbar_track_background: gpui::transparent_black(),
            scrollbar_track_border: neutral().dark().step_5(),
            minimap_thumb_background: neutral().dark_alpha().step_3().alpha(0.7),
            minimap_thumb_hover_background: neutral().dark_alpha().step_4().alpha(0.7),
            minimap_thumb_active_background: neutral().dark_alpha().step_5().alpha(0.7),
            minimap_thumb_border: gpui::transparent_black(),
            editor_foreground: neutral().dark().step_12(),
            editor_code_lens_foreground: None,
            editor_background: neutral().dark().step_1(),
            editor_gutter_background: neutral().dark().step_1(),
            editor_subheader_background: neutral().dark().step_3(),
            editor_active_line_background: neutral().dark_alpha().step_3(),
            editor_highlighted_line_background: yellow().dark_alpha().step_4(),
            editor_debugger_active_line_background: yellow().dark_alpha().step_3(),
            editor_line_number: neutral().dark_alpha().step_10(),
            editor_hover_line_number: neutral().dark_alpha().step_12(),
            editor_active_line_number: neutral().dark_alpha().step_11(),
            editor_invisible: neutral().dark_alpha().step_4(),
            editor_wrap_guide: neutral().dark_alpha().step_4(),
            editor_active_wrap_guide: neutral().dark_alpha().step_4(),
            editor_indent_guide: neutral().dark_alpha().step_4(),
            editor_indent_guide_active: neutral().dark_alpha().step_6(),
            editor_document_highlight_read_background: neutral().dark_alpha().step_4(),
            editor_document_highlight_write_background: neutral().dark_alpha().step_4(),
            editor_document_highlight_bracket_background: green().dark_alpha().step_6(),
            editor_diff_hunk_added_background: ADDED_COLOR.opacity(0.12),
            editor_diff_hunk_added_hollow_background: ADDED_COLOR.opacity(0.06),
            editor_diff_hunk_added_hollow_border: ADDED_COLOR.opacity(0.36),
            editor_diff_hunk_deleted_background: REMOVED_COLOR.opacity(0.12),
            editor_diff_hunk_deleted_hollow_background: REMOVED_COLOR.opacity(0.06),
            editor_diff_hunk_deleted_hollow_border: REMOVED_COLOR.opacity(0.36),
            terminal_background: neutral().dark().step_1(),
            terminal_ansi_background: neutral().dark().step_1(),
            terminal_foreground: white().dark().step_12(),
            terminal_bright_foreground: white().dark().step_11(),
            terminal_dim_foreground: white().dark().step_10(),
            terminal_ansi_black: black().dark().step_12(),
            terminal_ansi_bright_black: black().dark().step_11(),
            terminal_ansi_dim_black: black().dark().step_10(),
            terminal_ansi_red: red().dark().step_11(),
            terminal_ansi_bright_red: red().dark().step_10(),
            terminal_ansi_dim_red: red().dark().step_9(),
            terminal_ansi_green: green().dark().step_11(),
            terminal_ansi_bright_green: green().dark().step_10(),
            terminal_ansi_dim_green: green().dark().step_9(),
            terminal_ansi_yellow: yellow().dark().step_11(),
            terminal_ansi_bright_yellow: yellow().dark().step_10(),
            terminal_ansi_dim_yellow: yellow().dark().step_9(),
            terminal_ansi_blue: blue().dark().step_11(),
            terminal_ansi_bright_blue: blue().dark().step_10(),
            terminal_ansi_dim_blue: blue().dark().step_9(),
            terminal_ansi_magenta: violet().dark().step_11(),
            terminal_ansi_bright_magenta: violet().dark().step_10(),
            terminal_ansi_dim_magenta: violet().dark().step_9(),
            terminal_ansi_cyan: cyan().dark().step_11(),
            terminal_ansi_bright_cyan: cyan().dark().step_10(),
            terminal_ansi_dim_cyan: cyan().dark().step_9(),
            terminal_ansi_white: neutral().dark().step_12(),
            terminal_ansi_bright_white: neutral().dark().step_11(),
            terminal_ansi_dim_white: neutral().dark().step_10(),
            link_text_hover: orange().dark().step_10(),
            version_control_added: ADDED_COLOR,
            version_control_deleted: REMOVED_COLOR,
            version_control_modified: MODIFIED_COLOR,
            version_control_renamed: MODIFIED_COLOR,
            version_control_conflict: orange().dark().step_12(),
            version_control_ignored: gray().dark().step_12(),
            version_control_word_added: WORD_ADDED_COLOR,
            version_control_word_deleted: WORD_DELETED_COLOR,
            version_control_conflict_marker_ours: green().dark().step_10().alpha(0.5),
            version_control_conflict_marker_theirs: blue().dark().step_10().alpha(0.5),
        }
    }
}

type StaticColorScale = [u32; 12];

struct StaticColorScaleSet {
    scale: &'static str,
    light: StaticColorScale,
    light_alpha: StaticColorScale,
    dark: StaticColorScale,
    dark_alpha: StaticColorScale,
}

impl From<StaticColorScaleSet> for ColorScaleSet {
    fn from(value: StaticColorScaleSet) -> Self {
        fn to_color_scale(colors: StaticColorScale) -> ColorScale {
            colors
                .into_iter()
                .map(|color| Hsla::from(rgba(color)))
                .collect()
        }

        Self::new(
            value.scale,
            to_color_scale(value.light),
            to_color_scale(value.light_alpha),
            to_color_scale(value.dark),
            to_color_scale(value.dark_alpha),
        )
    }
}

/// Color scales used to build the default themes.
pub fn default_color_scales() -> ColorScales {
    ColorScales {
        gray: gray(),
        mauve: mauve(),
        slate: slate(),
        sage: sage(),
        olive: olive(),
        sand: sand(),
        gold: gold(),
        bronze: bronze(),
        brown: brown(),
        yellow: yellow(),
        amber: amber(),
        orange: orange(),
        tomato: tomato(),
        red: red(),
        ruby: ruby(),
        crimson: crimson(),
        pink: pink(),
        plum: plum(),
        purple: purple(),
        violet: violet(),
        iris: iris(),
        indigo: indigo(),
        blue: blue(),
        cyan: cyan(),
        teal: teal(),
        jade: jade(),
        green: green(),
        grass: grass(),
        lime: lime(),
        mint: mint(),
        sky: sky(),
        black: black(),
        white: white(),
    }
}

pub(crate) fn gray() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Gray",
        light: [
            0xfcfcfcff, 0xf9f9f9ff, 0xf0f0f0ff, 0xe8e8e8ff, 0xe0e0e0ff, 0xd9d9d9ff, 0xcececeff,
            0xbbbbbbff, 0x8d8d8dff, 0x838383ff, 0x646464ff, 0x202020ff,
        ],
        light_alpha: [
            0x00000003, 0x00000006, 0x0000000f, 0x00000017, 0x0000001f, 0x00000026, 0x00000031,
            0x00000044, 0x00000072, 0x0000007c, 0x0000009b, 0x000000df,
        ],
        dark: [
            0x111111ff, 0x191919ff, 0x222222ff, 0x2a2a2aff, 0x313131ff, 0x3a3a3aff, 0x484848ff,
            0x606060ff, 0x6e6e6eff, 0x7b7b7bff, 0xb4b4b4ff, 0xeeeeeeff,
        ],
        dark_alpha: [
            0x00000000, 0xffffff09, 0xffffff12, 0xffffff1b, 0xffffff22, 0xffffff2c, 0xffffff3b,
            0xffffff55, 0xffffff64, 0xffffff72, 0xffffffaf, 0xffffffed,
        ],
    }
    .into()
}

pub(crate) fn mauve() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Mauve",
        light: [
            0xfdfcfdff, 0xfaf9fbff, 0xf2eff3ff, 0xeae7ecff, 0xe3dfe6ff, 0xdbd8e0ff, 0xd0cdd7ff,
            0xbcbac7ff, 0x8e8c99ff, 0x84828eff, 0x65636dff, 0x211f26ff,
        ],
        light_alpha: [
            0x55005503, 0x2b005506, 0x30004010, 0x20003618, 0x20003820, 0x14003527, 0x10003332,
            0x08003145, 0x05001d73, 0x0500197d, 0x0400119c, 0x020008e0,
        ],
        dark: [
            0x121113ff, 0x1a191bff, 0x232225ff, 0x2b292dff, 0x323035ff, 0x3c393fff, 0x49474eff,
            0x625f69ff, 0x6f6d78ff, 0x7c7a85ff, 0xb5b2bcff, 0xeeeef0ff,
        ],
        dark_alpha: [
            0x00000000, 0xf5f4f609, 0xebeaf814, 0xeee5f81d, 0xefe6fe25, 0xf1e6fd30, 0xeee9ff40,
            0xeee7ff5d, 0xeae6fd6e, 0xece9fd7c, 0xf5f1ffb7, 0xfdfdffef,
        ],
    }
    .into()
}

pub(crate) fn slate() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Slate",
        light: [
            0xfcfcfdff, 0xf9f9fbff, 0xf0f0f3ff, 0xe8e8ecff, 0xe0e1e6ff, 0xd9d9e0ff, 0xcdced6ff,
            0xb9bbc6ff, 0x8b8d98ff, 0x80838dff, 0x60646cff, 0x1c2024ff,
        ],
        light_alpha: [
            0x00005503, 0x00005506, 0x0000330f, 0x00002d17, 0x0009321f, 0x00002f26, 0x00062e32,
            0x00083046, 0x00051d74, 0x00071b7f, 0x0007149f, 0x000509e3,
        ],
        dark: [
            0x111113ff, 0x18191bff, 0x212225ff, 0x272a2dff, 0x2e3135ff, 0x363a3fff, 0x43484eff,
            0x5a6169ff, 0x696e77ff, 0x777b84ff, 0xb0b4baff, 0xedeef0ff,
        ],
        dark_alpha: [
            0x00000000, 0xd8f4f609, 0xddeaf814, 0xd3edf81d, 0xd9edfe25, 0xd6ebfd30, 0xd9edff40,
            0xd9edff5d, 0xdfebfd6d, 0xe5edfd7b, 0xf1f7feb5, 0xfcfdffef,
        ],
    }
    .into()
}

pub(crate) fn sage() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Sage",
        light: [
            0xfbfdfcff, 0xf7f9f8ff, 0xeef1f0ff, 0xe6e9e8ff, 0xdfe2e0ff, 0xd7dad9ff, 0xcbcfcdff,
            0xb8bcbaff, 0x868e8bff, 0x7c8481ff, 0x5f6563ff, 0x1a211eff,
        ],
        light_alpha: [
            0x00804004, 0x00402008, 0x002d1e11, 0x001f1519, 0x00180820, 0x00140d28, 0x00140a34,
            0x000f0847, 0x00110b79, 0x00100a83, 0x000a07a0, 0x000805e5,
        ],
        dark: [
            0x101211ff, 0x171918ff, 0x202221ff, 0x272a29ff, 0x2e3130ff, 0x373b39ff, 0x444947ff,
            0x5b625fff, 0x63706bff, 0x717d79ff, 0xadb5b2ff, 0xeceeedff,
        ],
        dark_alpha: [
            0x00000000, 0xf0f2f108, 0xf3f5f412, 0xf2fefd1a, 0xf1fbfa22, 0xedfbf42d, 0xedfcf73c,
            0xebfdf657, 0xdffdf266, 0xe5fdf674, 0xf4fefbb0, 0xfdfffeed,
        ],
    }
    .into()
}

pub(crate) fn olive() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Olive",
        light: [
            0xfcfdfcff, 0xf8faf8ff, 0xeff1efff, 0xe7e9e7ff, 0xdfe2dfff, 0xd7dad7ff, 0xcccfccff,
            0xb9bcb8ff, 0x898e87ff, 0x7f847dff, 0x60655fff, 0x1d211cff,
        ],
        light_alpha: [
            0x00550003, 0x00490007, 0x00200010, 0x00160018, 0x00180020, 0x00140028, 0x000f0033,
            0x040f0047, 0x050f0078, 0x040e0082, 0x020a00a0, 0x010600e3,
        ],
        dark: [
            0x111210ff, 0x181917ff, 0x212220ff, 0x282a27ff, 0x2f312eff, 0x383a36ff, 0x454843ff,
            0x5c625bff, 0x687066ff, 0x767d74ff, 0xafb5adff, 0xeceeecff,
        ],
        dark_alpha: [
            0x00000000, 0xf1f2f008, 0xf4f5f312, 0xf3fef21a, 0xf2fbf122, 0xf4faed2c, 0xf2fced3b,
            0xedfdeb57, 0xebfde766, 0xf0fdec74, 0xf6fef4b0, 0xfdfffded,
        ],
    }
    .into()
}

pub(crate) fn sand() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Sand",
        light: [
            0xfdfdfcff, 0xf9f9f8ff, 0xf1f0efff, 0xe9e8e6ff, 0xe2e1deff, 0xdad9d6ff, 0xcfcecaff,
            0xbcbbb5ff, 0x8d8d86ff, 0x82827cff, 0x63635eff, 0x21201cff,
        ],
        light_alpha: [
            0x55550003, 0x25250007, 0x20100010, 0x1f150019, 0x1f180021, 0x19130029, 0x19140035,
            0x1915014a, 0x0f0f0079, 0x0c0c0083, 0x080800a1, 0x060500e3,
        ],
        dark: [
            0x111110ff, 0x191918ff, 0x222221ff, 0x2a2a28ff, 0x31312eff, 0x3b3a37ff, 0x494844ff,
            0x62605bff, 0x6f6d66ff, 0x7c7b74ff, 0xb5b3adff, 0xeeeeecff,
        ],
        dark_alpha: [
            0x00000000, 0xf4f4f309, 0xf6f6f513, 0xfefef31b, 0xfbfbeb23, 0xfffaed2d, 0xfffbed3c,
            0xfff9eb57, 0xfffae965, 0xfffdee73, 0xfffcf4b0, 0xfffffded,
        ],
    }
    .into()
}

pub(crate) fn gold() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Gold",
        light: [
            0xfdfdfcff, 0xfaf9f2ff, 0xf2f0e7ff, 0xeae6dbff, 0xe1dccfff, 0xd8d0bfff, 0xcbc0aaff,
            0xb9a88dff, 0x978365ff, 0x8c7a5eff, 0x71624bff, 0x3b352bff,
        ],
        light_alpha: [
            0x55550003, 0x9d8a000d, 0x75600018, 0x6b4e0024, 0x60460030, 0x64440040, 0x63420055,
            0x633d0072, 0x5332009a, 0x492d00a1, 0x362100b4, 0x130c00d4,
        ],
        dark: [
            0x121211ff, 0x1b1a17ff, 0x24231fff, 0x2d2b26ff, 0x38352eff, 0x444039ff, 0x544f46ff,
            0x696256ff, 0x978365ff, 0xa39073ff, 0xcbb99fff, 0xe8e2d9ff,
        ],
        dark_alpha: [
            0x91911102, 0xf9e29d0b, 0xf8ecbb15, 0xffeec41e, 0xfeecc22a, 0xfeebcb37, 0xffedcd48,
            0xfdeaca5f, 0xffdba690, 0xfedfb09d, 0xfee7c6c8, 0xfef7ede7,
        ],
    }
    .into()
}

pub(crate) fn bronze() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Bronze",
        light: [
            0xfdfcfcff, 0xfdf7f5ff, 0xf6edeaff, 0xefe4dfff, 0xe7d9d3ff, 0xdfcdc5ff, 0xd3bcb3ff,
            0xc2a499ff, 0xa18072ff, 0x957468ff, 0x7d5e54ff, 0x43302bff,
        ],
        light_alpha: [
            0x55000003, 0xcc33000a, 0x92250015, 0x80280020, 0x7423002c, 0x7324003a, 0x6c1f004c,
            0x671c0066, 0x551a008d, 0x4c150097, 0x3d0f00ab, 0x1d0600d4,
        ],
        dark: [
            0x141110ff, 0x1c1917ff, 0x262220ff, 0x302a27ff, 0x3b3330ff, 0x493e3aff, 0x5a4c47ff,
            0x6f5f58ff, 0xa18072ff, 0xae8c7eff, 0xd4b3a5ff, 0xede0d9ff,
        ],
        dark_alpha: [
            0xd1110004, 0xfbbc910c, 0xfaceb817, 0xfacdb622, 0xffd2c12d, 0xffd1c03c, 0xfdd0c04f,
            0xffd6c565, 0xfec7b09b, 0xfecab5a9, 0xffd7c6d1, 0xfff1e9ec,
        ],
    }
    .into()
}

pub(crate) fn brown() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Brown",
        light: [
            0xfefdfcff, 0xfcf9f6ff, 0xf6eee7ff, 0xf0e4d9ff, 0xebdacaff, 0xe4cdb7ff, 0xdcbc9fff,
            0xcea37eff, 0xad7f58ff, 0xa07553ff, 0x815e46ff, 0x3e332eff,
        ],
        light_alpha: [
            0xaa550003, 0xaa550009, 0xa04b0018, 0x9b4a0026, 0x9f4d0035, 0xa04e0048, 0xa34e0060,
            0x9f4a0081, 0x823c00a7, 0x723300ac, 0x522100b9, 0x140600d1,
        ],
        dark: [
            0x12110fff, 0x1c1816ff, 0x28211dff, 0x322922ff, 0x3e3128ff, 0x4d3c2fff, 0x614a39ff,
            0x7c5f46ff, 0xad7f58ff, 0xb88c67ff, 0xdbb594ff, 0xf2e1caff,
        ],
        dark_alpha: [
            0x91110002, 0xfba67c0c, 0xfcb58c19, 0xfbbb8a24, 0xfcb88931, 0xfdba8741, 0xffbb8856,
            0xffbe8773, 0xfeb87da8, 0xffc18cb3, 0xfed1aad9, 0xfeecd4f2,
        ],
    }
    .into()
}

pub(crate) fn yellow() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Yellow",
        light: [
            0xfdfdf9ff, 0xfefce9ff, 0xfffab8ff, 0xfff394ff, 0xffe770ff, 0xf3d768ff, 0xe4c767ff,
            0xd5ae39ff, 0xffe629ff, 0xffdc00ff, 0x9e6c00ff, 0x473b1fff,
        ],
        light_alpha: [
            0xaaaa0006, 0xf4dd0016, 0xffee0047, 0xffe3016b, 0xffd5008f, 0xebbc0097, 0xd2a10098,
            0xc99700c6, 0xffe100d6, 0xffdc00ff, 0x9e6c00ff, 0x2e2000e0,
        ],
        dark: [
            0x14120bff, 0x1b180fff, 0x2d2305ff, 0x362b00ff, 0x433500ff, 0x524202ff, 0x665417ff,
            0x836a21ff, 0xffe629ff, 0xffff57ff, 0xf5e147ff, 0xf6eeb4ff,
        ],
        dark_alpha: [
            0xd1510004, 0xf9b4000b, 0xffaa001e, 0xfdb70028, 0xfebb0036, 0xfec40046, 0xfdcb225c,
            0xfdca327b, 0xffe629ff, 0xffff57ff, 0xfee949f5, 0xfef6baf6,
        ],
    }
    .into()
}

pub(crate) fn amber() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Amber",
        light: [
            0xfefdfbff, 0xfefbe9ff, 0xfff7c2ff, 0xffee9cff, 0xfbe577ff, 0xf3d673ff, 0xe9c162ff,
            0xe2a336ff, 0xffc53dff, 0xffba18ff, 0xab6400ff, 0x4f3422ff,
        ],
        light_alpha: [
            0xc0800004, 0xf4d10016, 0xffde003d, 0xffd40063, 0xf8cf0088, 0xeab5008c, 0xdc9b009d,
            0xda8a00c9, 0xffb300c2, 0xffb300e7, 0xab6400ff, 0x341500dd,
        ],
        dark: [
            0x16120cff, 0x1d180fff, 0x302008ff, 0x3f2700ff, 0x4d3000ff, 0x5c3d05ff, 0x714f19ff,
            0x8f6424ff, 0xffc53dff, 0xffd60aff, 0xffca16ff, 0xffe7b3ff,
        ],
        dark_alpha: [
            0xe63c0006, 0xfd9b000d, 0xfa820022, 0xfc820032, 0xfd8b0041, 0xfd9b0051, 0xffab2567,
            0xffae3587, 0xffc53dff, 0xffd60aff, 0xffca16ff, 0xffe7b3ff,
        ],
    }
    .into()
}

pub(crate) fn orange() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Orange",
        light: [
            0xfefcfbff, 0xfff7edff, 0xffefd6ff, 0xffdfb5ff, 0xffd19aff, 0xffc182ff, 0xf5ae73ff,
            0xec9455ff, 0xf76b15ff, 0xef5f00ff, 0xcc4e00ff, 0x582d1dff,
        ],
        light_alpha: [
            0xc0400004, 0xff8e0012, 0xff9c0029, 0xff91014a, 0xff8b0065, 0xff81007d, 0xed6c008c,
            0xe35f00aa, 0xf65e00ea, 0xef5f00ff, 0xcc4e00ff, 0x431200e2,
        ],
        dark: [
            0x17120eff, 0x1e160fff, 0x331e0bff, 0x462100ff, 0x562800ff, 0x66350cff, 0x7e451dff,
            0xa35829ff, 0xf76b15ff, 0xff801fff, 0xffa057ff, 0xffe0c2ff,
        ],
        dark_alpha: [
            0xec360007, 0xfe6d000e, 0xfb6a0025, 0xff590039, 0xff61004a, 0xfd75045c, 0xff832c75,
            0xfe84389d, 0xfe6d15f7, 0xff801fff, 0xffa057ff, 0xffe0c2ff,
        ],
    }
    .into()
}

pub(crate) fn tomato() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Tomato",
        light: [
            0xfffcfcff, 0xfff8f7ff, 0xfeebe7ff, 0xffdcd3ff, 0xffcdc2ff, 0xfdbdafff, 0xf5a898ff,
            0xec8e7bff, 0xe54d2eff, 0xdd4425ff, 0xd13415ff, 0x5c271fff,
        ],
        light_alpha: [
            0xff000003, 0xff200008, 0xf52b0018, 0xff35002c, 0xff2e003d, 0xf92d0050, 0xe7280067,
            0xdb250084, 0xdf2600d1, 0xd72400da, 0xcd2200ea, 0x460900e0,
        ],
        dark: [
            0x181111ff, 0x1f1513ff, 0x391714ff, 0x4e1511ff, 0x5e1c16ff, 0x6e2920ff, 0x853a2dff,
            0xac4d39ff, 0xe54d2eff, 0xec6142ff, 0xff977dff, 0xfbd3cbff,
        ],
        dark_alpha: [
            0xf1121208, 0xff55330f, 0xff35232b, 0xfd201142, 0xfe332153, 0xff4f3864, 0xfd644a7d,
            0xfe6d4ea7, 0xfe5431e4, 0xff6847eb, 0xff977dff, 0xffd6cefb,
        ],
    }
    .into()
}

pub(crate) fn red() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Red",
        light: [
            0xfffcfcff, 0xfff7f7ff, 0xfeebecff, 0xffdbdcff, 0xffcdceff, 0xfdbdbeff, 0xf4a9aaff,
            0xeb8e90ff, 0xe5484dff, 0xdc3e42ff, 0xce2c31ff, 0x641723ff,
        ],
        light_alpha: [
            0xff000003, 0xff000008, 0xf3000d14, 0xff000824, 0xff000632, 0xf8000442, 0xdf000356,
            0xd2000571, 0xdb0007b7, 0xd10005c1, 0xc40006d3, 0x55000de8,
        ],
        dark: [
            0x191111ff, 0x201314ff, 0x3b1219ff, 0x500f1cff, 0x611623ff, 0x72232dff, 0x8c333aff,
            0xb54548ff, 0xe5484dff, 0xec5d5eff, 0xff9592ff, 0xffd1d9ff,
        ],
        dark_alpha: [
            0xf4121209, 0xf22f3e11, 0xff173f2d, 0xfe0a3b44, 0xff204756, 0xff3e5668, 0xff536184,
            0xff5d61b0, 0xfe4e54e4, 0xff6465eb, 0xff9592ff, 0xffd1d9ff,
        ],
    }
    .into()
}

pub(crate) fn ruby() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Ruby",
        light: [
            0xfffcfdff, 0xfff7f8ff, 0xfeeaedff, 0xffdce1ff, 0xffced6ff, 0xf8bfc8ff, 0xefacb8ff,
            0xe592a3ff, 0xe54666ff, 0xdc3b5dff, 0xca244dff, 0x64172bff,
        ],
        light_alpha: [
            0xff005503, 0xff002008, 0xf3002515, 0xff002523, 0xff002a31, 0xe4002440, 0xce002553,
            0xc300286d, 0xdb002cb9, 0xd2002cc4, 0xc10030db, 0x550016e8,
        ],
        dark: [
            0x191113ff, 0x1e1517ff, 0x3a141eff, 0x4e1325ff, 0x5e1a2eff, 0x6f2539ff, 0x883447ff,
            0xb3445aff, 0xe54666ff, 0xec5a72ff, 0xff949dff, 0xfed2e1ff,
        ],
        dark_alpha: [
            0xf4124a09, 0xfe5a7f0e, 0xff235d2c, 0xfd195e42, 0xfe2d6b53, 0xff447665, 0xff577d80,
            0xff5c7cae, 0xfe4c70e4, 0xff617beb, 0xff949dff, 0xffd3e2fe,
        ],
    }
    .into()
}

pub(crate) fn crimson() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Crimson",
        light: [
            0xfffcfdff, 0xfef7f9ff, 0xffe9f0ff, 0xfedce7ff, 0xfaceddff, 0xf3bed1ff, 0xeaacc3ff,
            0xe093b2ff, 0xe93d82ff, 0xdf3478ff, 0xcb1d63ff, 0x621639ff,
        ],
        light_alpha: [
            0xff005503, 0xe0004008, 0xff005216, 0xf8005123, 0xe5004f31, 0xd0004b41, 0xbf004753,
            0xb6004a6c, 0xe2005bc2, 0xd70056cb, 0xc4004fe2, 0x530026e9,
        ],
        dark: [
            0x191114ff, 0x201318ff, 0x381525ff, 0x4d122fff, 0x5c1839ff, 0x6d2545ff, 0x873356ff,
            0xb0436eff, 0xe93d82ff, 0xee518aff, 0xff92adff, 0xfdd3e8ff,
        ],
        dark_alpha: [
            0xf4126709, 0xf22f7a11, 0xfe2a8b2a, 0xfd158741, 0xfd278f51, 0xfe459763, 0xfd559b7f,
            0xfe5b9bab, 0xfe418de8, 0xff5693ed, 0xff92adff, 0xffd5eafd,
        ],
    }
    .into()
}

pub(crate) fn pink() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Pink",
        light: [
            0xfffcfeff, 0xfef7fbff, 0xfee9f5ff, 0xfbdcefff, 0xf6cee7ff, 0xefbfddff, 0xe7acd0ff,
            0xdd93c2ff, 0xd6409fff, 0xcf3897ff, 0xc2298aff, 0x651249ff,
        ],
        light_alpha: [
            0xff00aa03, 0xe0008008, 0xf4008c16, 0xe2008b23, 0xd1008331, 0xc0007840, 0xb6006f53,
            0xaf006f6c, 0xc8007fbf, 0xc2007ac7, 0xb60074d6, 0x59003bed,
        ],
        dark: [
            0x191117ff, 0x21121dff, 0x37172fff, 0x4b143dff, 0x591c47ff, 0x692955ff, 0x833869ff,
            0xa84885ff, 0xd6409fff, 0xde51a8ff, 0xff8dccff, 0xfdd1eaff,
        ],
        dark_alpha: [
            0xf412bc09, 0xf420bb12, 0xfe37cc29, 0xfc1ec43f, 0xfd35c24e, 0xfd51c75f, 0xfd62c87b,
            0xff68c8a2, 0xfe49bcd4, 0xff5cc0dc, 0xff8dccff, 0xffd3ecfd,
        ],
    }
    .into()
}

pub(crate) fn plum() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Plum",
        light: [
            0xfefcffff, 0xfdf7fdff, 0xfbebfbff, 0xf7def8ff, 0xf2d1f3ff, 0xe9c2ecff, 0xdeade3ff,
            0xcf91d8ff, 0xab4abaff, 0xa144afff, 0x953ea3ff, 0x53195dff,
        ],
        light_alpha: [
            0xaa00ff03, 0xc000c008, 0xcc00cc14, 0xc200c921, 0xb700bd2e, 0xa400b03d, 0x9900a852,
            0x9000a56e, 0x89009eb5, 0x7f0092bb, 0x730086c1, 0x40004be6,
        ],
        dark: [
            0x181118ff, 0x201320ff, 0x351a35ff, 0x451d47ff, 0x512454ff, 0x5e3061ff, 0x734079ff,
            0x92549cff, 0xab4abaff, 0xb658c4ff, 0xe796f3ff, 0xf4d4f4ff,
        ],
        dark_alpha: [
            0xf112f108, 0xf22ff211, 0xfd4cfd27, 0xf646ff3a, 0xf455ff48, 0xf66dff56, 0xf07cfd70,
            0xee84ff95, 0xe961feb6, 0xed70ffc0, 0xf19cfef3, 0xfeddfef4,
        ],
    }
    .into()
}

pub(crate) fn purple() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Purple",
        light: [
            0xfefcfeff, 0xfbf7feff, 0xf7edfeff, 0xf2e2fcff, 0xead5f9ff, 0xe0c4f4ff, 0xd1afecff,
            0xbe93e4ff, 0x8e4ec6ff, 0x8347b9ff, 0x8145b5ff, 0x402060ff,
        ],
        light_alpha: [
            0xaa00aa03, 0x8000e008, 0x8e00f112, 0x8d00e51d, 0x8000db2a, 0x7a01d03b, 0x6d00c350,
            0x6600c06c, 0x5c00adb1, 0x53009eb8, 0x52009aba, 0x250049df,
        ],
        dark: [
            0x18111bff, 0x1e1523ff, 0x301c3bff, 0x3d224eff, 0x48295cff, 0x54346bff, 0x664282ff,
            0x8457aaff, 0x8e4ec6ff, 0x9a5cd0ff, 0xd19dffff, 0xecd9faff,
        ],
        dark_alpha: [
            0xb412f90b, 0xb744f714, 0xc150ff2d, 0xbb53fd42, 0xbe5cfd51, 0xc16dfd61, 0xc378fd7a,
            0xc47effa4, 0xb661ffc2, 0xbc6fffcd, 0xd19dffff, 0xf1ddfffa,
        ],
    }
    .into()
}

pub(crate) fn violet() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Violet",
        light: [
            0xfdfcfeff, 0xfaf8ffff, 0xf4f0feff, 0xebe4ffff, 0xe1d9ffff, 0xd4cafeff, 0xc2b5f5ff,
            0xaa99ecff, 0x6e56cfff, 0x654dc4ff, 0x6550b9ff, 0x2f265fff,
        ],
        light_alpha: [
            0x5500aa03, 0x4900ff07, 0x4400ee0f, 0x4300ff1b, 0x3600ff26, 0x3100fb35, 0x2d01dd4a,
            0x2b00d066, 0x2400b7a9, 0x2300abb2, 0x1f0099af, 0x0b0043d9,
        ],
        dark: [
            0x14121fff, 0x1b1525ff, 0x291f43ff, 0x33255bff, 0x3c2e69ff, 0x473876ff, 0x56468bff,
            0x6958adff, 0x6e56cfff, 0x7d66d9ff, 0xbaa7ffff, 0xe2ddfeff,
        ],
        dark_alpha: [
            0x4422ff0f, 0x853ff916, 0x8354fe36, 0x7d51fd50, 0x845ffd5f, 0x8f6cfd6d, 0x9879ff83,
            0x977dfea8, 0x8668ffcc, 0x9176fed7, 0xbaa7ffff, 0xe3defffe,
        ],
    }
    .into()
}

pub(crate) fn iris() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Iris",
        light: [
            0xfdfdffff, 0xf8f8ffff, 0xf0f1feff, 0xe6e7ffff, 0xdadcffff, 0xcbcdffff, 0xb8baf8ff,
            0x9b9ef0ff, 0x5b5bd6ff, 0x5151cdff, 0x5753c6ff, 0x272962ff,
        ],
        light_alpha: [
            0x0000ff02, 0x0000ff07, 0x0011ee0f, 0x000bff19, 0x000eff25, 0x000aff34, 0x0008e647,
            0x0008d964, 0x0000c0a4, 0x0000b6ae, 0x0600abac, 0x000246d8,
        ],
        dark: [
            0x13131eff, 0x171625ff, 0x202248ff, 0x262a65ff, 0x303374ff, 0x3d3e82ff, 0x4a4a95ff,
            0x5958b1ff, 0x5b5bd6ff, 0x6e6adeff, 0xb1a9ffff, 0xe0dffeff,
        ],
        dark_alpha: [
            0x3636fe0e, 0x564bf916, 0x525bff3b, 0x4d58ff5a, 0x5b62fd6b, 0x6d6ffd7a, 0x7777fe8e,
            0x7b7afeac, 0x6a6afed4, 0x7d79ffdc, 0xb1a9ffff, 0xe1e0fffe,
        ],
    }
    .into()
}

pub(crate) fn indigo() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Indigo",
        light: [
            0xfdfdfeff, 0xf7f9ffff, 0xedf2feff, 0xe1e9ffff, 0xd2deffff, 0xc1d0ffff, 0xabbdf9ff,
            0x8da4efff, 0x3e63ddff, 0x3358d4ff, 0x3a5bc7ff, 0x1f2d5cff,
        ],
        light_alpha: [
            0x00008002, 0x0040ff08, 0x0047f112, 0x0044ff1e, 0x0044ff2d, 0x003eff3e, 0x0037ed54,
            0x0034dc72, 0x0031d2c1, 0x002ec9cc, 0x002bb7c5, 0x001046e0,
        ],
        dark: [
            0x11131fff, 0x141726ff, 0x182449ff, 0x1d2e62ff, 0x253974ff, 0x304384ff, 0x3a4f97ff,
            0x435db1ff, 0x3e63ddff, 0x5472e4ff, 0x9eb1ffff, 0xd6e1ffff,
        ],
        dark_alpha: [
            0x1133ff0f, 0x3354fa17, 0x2f62ff3c, 0x3566ff57, 0x4171fd6b, 0x5178fd7c, 0x5a7fff90,
            0x5b81feac, 0x4671ffdb, 0x5c7efee3, 0x9eb1ffff, 0xd6e1ffff,
        ],
    }
    .into()
}

pub(crate) fn blue() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Blue",
        light: [
            0xfbfdffff, 0xf4faffff, 0xe6f4feff, 0xd5efffff, 0xc2e5ffff, 0xacd8fcff, 0x8ec8f6ff,
            0x5eb1efff, 0x0090ffff, 0x0588f0ff, 0x0d74ceff, 0x113264ff,
        ],
        light_alpha: [
            0x0080ff04, 0x008cff0b, 0x008ff519, 0x009eff2a, 0x0093ff3d, 0x0088f653, 0x0083eb71,
            0x0084e6a1, 0x0090ffff, 0x0086f0fa, 0x006dcbf2, 0x002359ee,
        ],
        dark: [
            0x0d1520ff, 0x111927ff, 0x0d2847ff, 0x003362ff, 0x004074ff, 0x104d87ff, 0x205d9eff,
            0x2870bdff, 0x0090ffff, 0x3b9effff, 0x70b8ffff, 0xc2e6ffff,
        ],
        dark_alpha: [
            0x004df211, 0x1166fb18, 0x0077ff3a, 0x0075ff57, 0x0081fd6b, 0x0f89fd7f, 0x2a91fe98,
            0x3094feb9, 0x0090ffff, 0x3b9effff, 0x70b8ffff, 0xc2e6ffff,
        ],
    }
    .into()
}

pub(crate) fn cyan() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Cyan",
        light: [
            0xfafdfeff, 0xf2fafbff, 0xdef7f9ff, 0xcaf1f6ff, 0xb5e9f0ff, 0x9ddde7ff, 0x7dcedcff,
            0x3db9cfff, 0x00a2c7ff, 0x0797b9ff, 0x107d98ff, 0x0d3c48ff,
        ],
        light_alpha: [
            0x0099cc05, 0x009db10d, 0x00c2d121, 0x00bcd435, 0x01b4cc4a, 0x00a7c162, 0x009fbb82,
            0x00a3c0c2, 0x00a2c7ff, 0x0094b7f8, 0x007491ef, 0x00323ef2,
        ],
        dark: [
            0x0b161aff, 0x101b20ff, 0x082c36ff, 0x003848ff, 0x004558ff, 0x045468ff, 0x12677eff,
            0x11809cff, 0x00a2c7ff, 0x23afd0ff, 0x4ccce6ff, 0xb6ecf7ff,
        ],
        dark_alpha: [
            0x0091f70a, 0x02a7f211, 0x00befd28, 0x00baff3b, 0x00befd4d, 0x00c7fd5e, 0x14cdff75,
            0x11cfff95, 0x00cfffc3, 0x28d6ffcd, 0x52e1fee5, 0xbbf3fef7,
        ],
    }
    .into()
}

pub(crate) fn teal() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Teal",
        light: [
            0xfafefdff, 0xf3fbf9ff, 0xe0f8f3ff, 0xccf3eaff, 0xb8eae0ff, 0xa1ded2ff, 0x83cdc1ff,
            0x53b9abff, 0x12a594ff, 0x0d9b8aff, 0x008573ff, 0x0d3d38ff,
        ],
        light_alpha: [
            0x00cc9905, 0x00aa800c, 0x00c69d1f, 0x00c39633, 0x00b49047, 0x00a6855e, 0x0099807c,
            0x009783ac, 0x009e8ced, 0x009684f2, 0x008573ff, 0x00332df2,
        ],
        dark: [
            0x0d1514ff, 0x111c1bff, 0x0d2d2aff, 0x023b37ff, 0x084843ff, 0x145750ff, 0x1c6961ff,
            0x207e73ff, 0x12a594ff, 0x0eb39eff, 0x0bd8b6ff, 0xadf0ddff,
        ],
        dark_alpha: [
            0x00deab05, 0x12fbe60c, 0x00ffe61e, 0x00ffe92d, 0x00ffea3b, 0x1cffe84b, 0x2efde85f,
            0x32ffe775, 0x13ffe49f, 0x0dffe0ae, 0x0afed5d6, 0xb8ffebef,
        ],
    }
    .into()
}

pub(crate) fn jade() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Jade",
        light: [
            0xfbfefdff, 0xf4fbf7ff, 0xe6f7edff, 0xd6f1e3ff, 0xc3e9d7ff, 0xacdec8ff, 0x8bceb6ff,
            0x56ba9fff, 0x29a383ff, 0x26997bff, 0x208368ff, 0x1d3b31ff,
        ],
        light_alpha: [
            0x00c08004, 0x00a3460b, 0x00ae4819, 0x00a85129, 0x00a2553c, 0x009a5753, 0x00945f74,
            0x00976ea9, 0x00916bd6, 0x008764d9, 0x007152df, 0x002217e2,
        ],
        dark: [
            0x0d1512ff, 0x121c18ff, 0x0f2e22ff, 0x0b3b2cff, 0x114837ff, 0x1b5745ff, 0x246854ff,
            0x2a7e68ff, 0x29a383ff, 0x27b08bff, 0x1fd8a4ff, 0xadf0d4ff,
        ],
        dark_alpha: [
            0x00de4505, 0x27fba60c, 0x02f99920, 0x00ffaa2d, 0x11ffb63b, 0x34ffc24b, 0x45fdc75e,
            0x48ffcf75, 0x38feca9d, 0x31fec7ab, 0x21fec0d6, 0xb8ffe1ef,
        ],
    }
    .into()
}

pub(crate) fn green() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Green",
        light: [
            0xfbfefcff, 0xf4fbf6ff, 0xe6f6ebff, 0xd6f1dfff, 0xc4e8d1ff, 0xadddc0ff, 0x8eceaaff,
            0x5bb98bff, 0x30a46cff, 0x2b9a66ff, 0x218358ff, 0x193b2dff,
        ],
        light_alpha: [
            0x00c04004, 0x00a32f0b, 0x00a43319, 0x00a83829, 0x019c393b, 0x00963c52, 0x00914071,
            0x00924ba4, 0x008f4acf, 0x008647d4, 0x00713fde, 0x002616e6,
        ],
        dark: [
            0x0e1512ff, 0x121b17ff, 0x132d21ff, 0x113b29ff, 0x174933ff, 0x20573eff, 0x28684aff,
            0x2f7c57ff, 0x30a46cff, 0x33b074ff, 0x3dd68cff, 0xb1f1cbff,
        ],
        dark_alpha: [
            0x00de4505, 0x29f99d0b, 0x22ff991e, 0x11ff992d, 0x2bffa23c, 0x44ffaa4b, 0x50fdac5e,
            0x54ffad73, 0x44ffa49e, 0x43fea4ab, 0x46fea5d4, 0xbbffd7f0,
        ],
    }
    .into()
}

pub(crate) fn grass() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Grass",
        light: [
            0xfbfefbff, 0xf5fbf5ff, 0xe9f6e9ff, 0xdaf1dbff, 0xc9e8caff, 0xb2ddb5ff, 0x94ce9aff,
            0x65ba74ff, 0x46a758ff, 0x3e9b4fff, 0x2a7e3bff, 0x203c25ff,
        ],
        light_alpha: [
            0x00c00004, 0x0099000a, 0x00970016, 0x009f0725, 0x00930536, 0x008f0a4d, 0x018b0f6b,
            0x008d199a, 0x008619b9, 0x007b17c1, 0x006514d5, 0x002006df,
        ],
        dark: [
            0x0e1511ff, 0x141a15ff, 0x1b2a1eff, 0x1d3a24ff, 0x25482dff, 0x2d5736ff, 0x366740ff,
            0x3e7949ff, 0x46a758ff, 0x53b365ff, 0x71d083ff, 0xc2f0c2ff,
        ],
        dark_alpha: [
            0x00de1205, 0x5ef7780a, 0x70fe8c1b, 0x57ff802c, 0x68ff8b3b, 0x71ff8f4b, 0x77fd925d,
            0x77fd9070, 0x65ff82a1, 0x72ff8dae, 0x89ff9fcd, 0xceffceef,
        ],
    }
    .into()
}

pub(crate) fn lime() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Lime",
        light: [
            0xfcfdfaff, 0xf8faf3ff, 0xeef6d6ff, 0xe2f0bdff, 0xd3e7a6ff, 0xc2da91ff, 0xabc978ff,
            0x8db654ff, 0xbdee63ff, 0xb0e64cff, 0x5c7c2fff, 0x37401cff,
        ],
        light_alpha: [
            0x66990005, 0x6b95000c, 0x96c80029, 0x8fc60042, 0x81bb0059, 0x72aa006e, 0x61990087,
            0x559200ab, 0x93e4009c, 0x8fdc00b3, 0x375f00d0, 0x1e2900e3,
        ],
        dark: [
            0x11130cff, 0x151a10ff, 0x1f2917ff, 0x29371dff, 0x334423ff, 0x3d522aff, 0x496231ff,
            0x577538ff, 0xbdee63ff, 0xd4ff70ff, 0xbde56cff, 0xe3f7baff,
        ],
        dark_alpha: [
            0x11bb0003, 0x78f7000a, 0x9bfd4c1a, 0xa7fe5c29, 0xaffe6537, 0xb2fe6d46, 0xb6ff6f57,
            0xb6fd6d6c, 0xcaff69ed, 0xd4ff70ff, 0xd1fe77e4, 0xe9febff7,
        ],
    }
    .into()
}

pub(crate) fn mint() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Mint",
        light: [
            0xf9fefdff, 0xf2fbf9ff, 0xddf9f2ff, 0xc8f4e9ff, 0xb3ecdeff, 0x9ce0d0ff, 0x7ecfbdff,
            0x4cbba5ff, 0x86ead4ff, 0x7de0cbff, 0x027864ff, 0x16433cff,
        ],
        light_alpha: [
            0x00d5aa06, 0x00b18a0d, 0x00d29e22, 0x00cc9937, 0x00c0914c, 0x00b08663, 0x00a17d81,
            0x009e7fb3, 0x00d3a579, 0x00c39982, 0x007763fd, 0x00312ae9,
        ],
        dark: [
            0x0e1515ff, 0x0f1b1bff, 0x092c2bff, 0x003a38ff, 0x004744ff, 0x105650ff, 0x1e685fff,
            0x277f70ff, 0x86ead4ff, 0xa8f5e5ff, 0x58d5baff, 0xc4f5e1ff,
        ],
        dark_alpha: [
            0x00dede05, 0x00f9f90b, 0x00fff61d, 0x00fff42c, 0x00fff23a, 0x0effeb4a, 0x34fde55e,
            0x41ffdf76, 0x92ffe7e9, 0xaefeedf5, 0x67ffded2, 0xcbfee9f5,
        ],
    }
    .into()
}

pub(crate) fn sky() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Sky",
        light: [
            0xf9feffff, 0xf1fafdff, 0xe1f6fdff, 0xd1f0faff, 0xbee7f5ff, 0xa9daedff, 0x8dcae3ff,
            0x60b3d7ff, 0x7ce2feff, 0x74daf8ff, 0x00749eff, 0x1d3e56ff,
        ],
        light_alpha: [
            0x00d5ff06, 0x00a4db0e, 0x00b3ee1e, 0x00ace42e, 0x00a1d841, 0x0092ca56, 0x0089c172,
            0x0085bf9f, 0x00c7fe83, 0x00bcf38b, 0x00749eff, 0x002540e2,
        ],
        dark: [
            0x0d141fff, 0x111a27ff, 0x112840ff, 0x113555ff, 0x154467ff, 0x1b537bff, 0x1f6692ff,
            0x197caeff, 0x7ce2feff, 0xa8eeffff, 0x75c7f0ff, 0xc2f3ffff,
        ],
        dark_alpha: [
            0x0044ff0f, 0x1171fb18, 0x1184fc33, 0x128fff49, 0x1c9dfd5d, 0x28a5ff72, 0x2badfe8b,
            0x1db2fea9, 0x7ce3fffe, 0xa8eeffff, 0x7cd3ffef, 0xc2f3ffff,
        ],
    }
    .into()
}

pub(crate) fn black() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "Black",
        light: [
            0x0000000d, 0x0000001a, 0x00000026, 0x00000033, 0x0000004d, 0x00000066, 0x00000080,
            0x00000099, 0x000000b3, 0x000000cc, 0x000000e6, 0x000000f2,
        ],
        light_alpha: [
            0x0000000d, 0x0000001a, 0x00000026, 0x00000033, 0x0000004d, 0x00000066, 0x00000080,
            0x00000099, 0x000000b3, 0x000000cc, 0x000000e6, 0x000000f2,
        ],
        dark: [
            0x0000000d, 0x0000001a, 0x00000026, 0x00000033, 0x0000004d, 0x00000066, 0x00000080,
            0x00000099, 0x000000b3, 0x000000cc, 0x000000e6, 0x000000f2,
        ],
        dark_alpha: [
            0x0000000d, 0x0000001a, 0x00000026, 0x00000033, 0x0000004d, 0x00000066, 0x00000080,
            0x00000099, 0x000000b3, 0x000000cc, 0x000000e6, 0x000000f2,
        ],
    }
    .into()
}

pub(crate) fn white() -> ColorScaleSet {
    StaticColorScaleSet {
        scale: "White",
        light: [
            0xffffff0d, 0xffffff1a, 0xffffff26, 0xffffff33, 0xffffff4d, 0xffffff66, 0xffffff80,
            0xffffff99, 0xffffffb3, 0xffffffcc, 0xffffffe6, 0xfffffff2,
        ],
        light_alpha: [
            0xffffff0d, 0xffffff1a, 0xffffff26, 0xffffff33, 0xffffff4d, 0xffffff66, 0xffffff80,
            0xffffff99, 0xffffffb3, 0xffffffcc, 0xffffffe6, 0xfffffff2,
        ],
        dark: [
            0xffffff0d, 0xffffff1a, 0xffffff26, 0xffffff33, 0xffffff4d, 0xffffff66, 0xffffff80,
            0xffffff99, 0xffffffb3, 0xffffffcc, 0xffffffe6, 0xfffffff2,
        ],
        dark_alpha: [
            0xffffff0d, 0xffffff1a, 0xffffff26, 0xffffff33, 0xffffff4d, 0xffffff66, 0xffffff80,
            0xffffff99, 0xffffffb3, 0xffffffcc, 0xffffffe6, 0xfffffff2,
        ],
    }
    .into()
}
