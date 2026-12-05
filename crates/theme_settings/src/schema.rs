#![allow(missing_docs)]

use gpui::{HighlightStyle, Hsla};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings::IntoGpui;
pub use settings::{
    FontStyleContent, HighlightStyleContent, StatusColorsContent, ThemeColorsContent,
    ThemeStyleContent,
};
pub use settings::{FontWeightContent, WindowBackgroundContent};

use theme::{StatusColorsRefinement, ThemeColorsRefinement, try_parse_color};

const LIGHT_DIFF_HUNK_FILLED_OPACITY: f32 = 0.16;
const LIGHT_DIFF_HUNK_HOLLOW_BACKGROUND_OPACITY: f32 = 0.08;
const LIGHT_DIFF_HUNK_HOLLOW_BORDER_OPACITY: f32 = 0.48;
const DARK_DIFF_HUNK_FILLED_OPACITY: f32 = 0.12;
const DARK_DIFF_HUNK_HOLLOW_BACKGROUND_OPACITY: f32 = 0.06;
const DARK_DIFF_HUNK_HOLLOW_BORDER_OPACITY: f32 = 0.36;

/// The content of a serialized theme family.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ThemeFamilyContent {
    pub name: String,
    pub author: String,
    pub themes: Vec<ThemeContent>,
}

/// The content of a serialized theme.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ThemeContent {
    pub name: String,
    pub appearance: theme::AppearanceContent,
    pub style: settings::ThemeStyleContent,
}

/// Returns the syntax style overrides in the [`ThemeContent`].
pub fn syntax_overrides(this: &settings::ThemeStyleContent) -> Vec<(String, HighlightStyle)> {
    this.syntax
        .iter()
        .map(|(key, style)| {
            (
                key.clone(),
                HighlightStyle {
                    color: optional_color(&style.color),
                    background_color: optional_color(&style.background_color),
                    font_style: style.font_style.map(|s| s.into_gpui()),
                    font_weight: style.font_weight.map(|w| w.into_gpui()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

pub fn status_colors_refinement(colors: &settings::StatusColorsContent) -> StatusColorsRefinement {
    StatusColorsRefinement {
        conflict: optional_color(&colors.conflict),
        conflict_background: optional_color(&colors.conflict_background),
        conflict_border: optional_color(&colors.conflict_border),
        created: optional_color(&colors.created),
        created_background: optional_color(&colors.created_background),
        created_border: optional_color(&colors.created_border),
        deleted: optional_color(&colors.deleted),
        deleted_background: optional_color(&colors.deleted_background),
        deleted_border: optional_color(&colors.deleted_border),
        error: optional_color(&colors.error),
        error_background: optional_color(&colors.error_background),
        error_border: optional_color(&colors.error_border),
        hidden: optional_color(&colors.hidden),
        hidden_background: optional_color(&colors.hidden_background),
        hidden_border: optional_color(&colors.hidden_border),
        hint: optional_color(&colors.hint),
        hint_background: optional_color(&colors.hint_background),
        hint_border: optional_color(&colors.hint_border),
        ignored: optional_color(&colors.ignored),
        ignored_background: optional_color(&colors.ignored_background),
        ignored_border: optional_color(&colors.ignored_border),
        info: optional_color(&colors.info),
        info_background: optional_color(&colors.info_background),
        info_border: optional_color(&colors.info_border),
        modified: optional_color(&colors.modified),
        modified_background: optional_color(&colors.modified_background),
        modified_border: optional_color(&colors.modified_border),
        predictive: optional_color(&colors.predictive),
        predictive_background: optional_color(&colors.predictive_background),
        predictive_border: optional_color(&colors.predictive_border),
        renamed: optional_color(&colors.renamed),
        renamed_background: optional_color(&colors.renamed_background),
        renamed_border: optional_color(&colors.renamed_border),
        success: optional_color(&colors.success),
        success_background: optional_color(&colors.success_background),
        success_border: optional_color(&colors.success_border),
        unreachable: optional_color(&colors.unreachable),
        unreachable_background: optional_color(&colors.unreachable_background),
        unreachable_border: optional_color(&colors.unreachable_border),
        warning: optional_color(&colors.warning),
        warning_background: optional_color(&colors.warning_background),
        warning_border: optional_color(&colors.warning_border),
    }
}

pub fn theme_colors_refinement(
    this: &settings::ThemeColorsContent,
    status_colors: &StatusColorsRefinement,
    is_light: bool,
) -> ThemeColorsRefinement {
    let border = optional_color(&this.border);
    let editor_document_highlight_read_background =
        optional_color(&this.editor_document_highlight_read_background);
    let scrollbar_thumb_background = optional_color(&this.scrollbar_thumb_background)
        .or_else(|| optional_color(&this.deprecated_scrollbar_thumb_background));
    let scrollbar_thumb_hover_background = optional_color(&this.scrollbar_thumb_hover_background);
    let scrollbar_thumb_active_background =
        optional_color(&this.scrollbar_thumb_active_background).or(scrollbar_thumb_background);
    let scrollbar_thumb_border = optional_color(&this.scrollbar_thumb_border);
    let element_hover = optional_color(&this.element_hover);
    let panel_background = optional_color(&this.panel_background);
    let search_match_background = optional_color(&this.search_match_background);
    let search_active_match_background =
        optional_color(&this.search_active_match_background).or(search_match_background);
    let version_control_added =
        optional_color(&this.version_control_added).or(status_colors.created);
    let version_control_deleted =
        optional_color(&this.version_control_deleted).or(status_colors.deleted);
    let (hunk_fill, hunk_hollow_bg, hunk_hollow_border) = if is_light {
        (
            LIGHT_DIFF_HUNK_FILLED_OPACITY,
            LIGHT_DIFF_HUNK_HOLLOW_BACKGROUND_OPACITY,
            LIGHT_DIFF_HUNK_HOLLOW_BORDER_OPACITY,
        )
    } else {
        (
            DARK_DIFF_HUNK_FILLED_OPACITY,
            DARK_DIFF_HUNK_HOLLOW_BACKGROUND_OPACITY,
            DARK_DIFF_HUNK_HOLLOW_BORDER_OPACITY,
        )
    };
    ThemeColorsRefinement {
        border,
        border_variant: optional_color(&this.border_variant),
        border_focused: optional_color(&this.border_focused),
        border_selected: optional_color(&this.border_selected),
        border_transparent: optional_color(&this.border_transparent),
        border_disabled: optional_color(&this.border_disabled),
        elevated_surface_background: optional_color(&this.elevated_surface_background),
        surface_background: optional_color(&this.surface_background),
        background: optional_color(&this.background),
        element_background: optional_color(&this.element_background),
        element_hover,
        element_active: optional_color(&this.element_active),
        element_selected: optional_color(&this.element_selected),
        element_disabled: optional_color(&this.element_disabled),
        element_selection_background: optional_color(&this.element_selection_background),
        drop_target_background: optional_color(&this.drop_target_background),
        drop_target_border: optional_color(&this.drop_target_border),
        ghost_element_background: optional_color(&this.ghost_element_background),
        ghost_element_hover: optional_color(&this.ghost_element_hover),
        ghost_element_active: optional_color(&this.ghost_element_active),
        ghost_element_selected: optional_color(&this.ghost_element_selected),
        ghost_element_disabled: optional_color(&this.ghost_element_disabled),
        text: optional_color(&this.text),
        text_muted: optional_color(&this.text_muted),
        text_placeholder: optional_color(&this.text_placeholder),
        text_disabled: optional_color(&this.text_disabled),
        text_accent: optional_color(&this.text_accent),
        icon: optional_color(&this.icon),
        icon_muted: optional_color(&this.icon_muted),
        icon_disabled: optional_color(&this.icon_disabled),
        icon_placeholder: optional_color(&this.icon_placeholder),
        icon_accent: optional_color(&this.icon_accent),
        debugger_accent: optional_color(&this.debugger_accent),
        status_bar_background: optional_color(&this.status_bar_background),
        title_bar_background: optional_color(&this.title_bar_background),
        title_bar_inactive_background: optional_color(&this.title_bar_inactive_background),
        toolbar_background: optional_color(&this.toolbar_background),
        tab_bar_background: optional_color(&this.tab_bar_background),
        tab_inactive_background: optional_color(&this.tab_inactive_background),
        tab_active_background: optional_color(&this.tab_active_background),
        search_match_background,
        search_active_match_background,
        panel_background,
        panel_focused_border: optional_color(&this.panel_focused_border),
        panel_indent_guide: optional_color(&this.panel_indent_guide),
        panel_indent_guide_hover: optional_color(&this.panel_indent_guide_hover),
        panel_indent_guide_active: optional_color(&this.panel_indent_guide_active),
        panel_overlay_background: optional_color(&this.panel_overlay_background)
            .or(panel_background.map(ensure_opaque)),
        panel_overlay_hover: optional_color(&this.panel_overlay_hover).or(panel_background
            .zip(element_hover)
            .map(|(panel_bg, hover_bg)| panel_bg.blend(hover_bg))
            .map(ensure_opaque)),
        pane_focused_border: optional_color(&this.pane_focused_border),
        pane_group_border: optional_color(&this.pane_group_border).or(border),
        scrollbar_thumb_background,
        scrollbar_thumb_hover_background,
        scrollbar_thumb_active_background,
        scrollbar_thumb_border,
        scrollbar_track_background: optional_color(&this.scrollbar_track_background),
        scrollbar_track_border: optional_color(&this.scrollbar_track_border),
        minimap_thumb_background: optional_color(&this.minimap_thumb_background)
            .or(scrollbar_thumb_background.map(ensure_non_opaque)),
        minimap_thumb_hover_background: optional_color(&this.minimap_thumb_hover_background)
            .or(scrollbar_thumb_hover_background.map(ensure_non_opaque)),
        minimap_thumb_active_background: optional_color(&this.minimap_thumb_active_background)
            .or(scrollbar_thumb_active_background.map(ensure_non_opaque)),
        minimap_thumb_border: optional_color(&this.minimap_thumb_border).or(scrollbar_thumb_border),
        editor_foreground: optional_color(&this.editor_foreground),
        editor_code_lens_foreground: optional_color(&this.editor_code_lens_foreground),
        editor_background: optional_color(&this.editor_background),
        editor_gutter_background: optional_color(&this.editor_gutter_background),
        editor_subheader_background: optional_color(&this.editor_subheader_background),
        editor_active_line_background: optional_color(&this.editor_active_line_background),
        editor_highlighted_line_background: optional_color(
            &this.editor_highlighted_line_background,
        ),
        editor_debugger_active_line_background: optional_color(
            &this.editor_debugger_active_line_background,
        ),
        editor_line_number: optional_color(&this.editor_line_number),
        editor_hover_line_number: optional_color(&this.editor_hover_line_number),
        editor_active_line_number: optional_color(&this.editor_active_line_number),
        editor_invisible: optional_color(&this.editor_invisible),
        editor_wrap_guide: optional_color(&this.editor_wrap_guide),
        editor_active_wrap_guide: optional_color(&this.editor_active_wrap_guide),
        editor_indent_guide: optional_color(&this.editor_indent_guide),
        editor_indent_guide_active: optional_color(&this.editor_indent_guide_active),
        editor_document_highlight_read_background,
        editor_document_highlight_write_background: optional_color(
            &this.editor_document_highlight_write_background,
        ),
        editor_document_highlight_bracket_background: optional_color(
            &this.editor_document_highlight_bracket_background,
        )
        .or(editor_document_highlight_read_background),
        editor_diff_hunk_added_background: optional_color(&this.editor_diff_hunk_added_background)
            .or_else(|| version_control_added.map(|c| c.opacity(hunk_fill))),
        editor_diff_hunk_added_hollow_background: optional_color(
            &this.editor_diff_hunk_added_hollow_background,
        )
        .or_else(|| version_control_added.map(|c| c.opacity(hunk_hollow_bg))),
        editor_diff_hunk_added_hollow_border: optional_color(
            &this.editor_diff_hunk_added_hollow_border,
        )
        .or_else(|| version_control_added.map(|c| c.opacity(hunk_hollow_border))),
        editor_diff_hunk_deleted_background: optional_color(
            &this.editor_diff_hunk_deleted_background,
        )
        .or_else(|| version_control_deleted.map(|c| c.opacity(hunk_fill))),
        editor_diff_hunk_deleted_hollow_background: optional_color(
            &this.editor_diff_hunk_deleted_hollow_background,
        )
        .or_else(|| version_control_deleted.map(|c| c.opacity(hunk_hollow_bg))),
        editor_diff_hunk_deleted_hollow_border: optional_color(
            &this.editor_diff_hunk_deleted_hollow_border,
        )
        .or_else(|| version_control_deleted.map(|c| c.opacity(hunk_hollow_border))),
        terminal_background: optional_color(&this.terminal_background),
        terminal_ansi_background: optional_color(&this.terminal_ansi_background),
        terminal_foreground: optional_color(&this.terminal_foreground),
        terminal_bright_foreground: optional_color(&this.terminal_bright_foreground),
        terminal_dim_foreground: optional_color(&this.terminal_dim_foreground),
        terminal_ansi_black: optional_color(&this.terminal_ansi_black),
        terminal_ansi_bright_black: optional_color(&this.terminal_ansi_bright_black),
        terminal_ansi_dim_black: optional_color(&this.terminal_ansi_dim_black),
        terminal_ansi_red: optional_color(&this.terminal_ansi_red),
        terminal_ansi_bright_red: optional_color(&this.terminal_ansi_bright_red),
        terminal_ansi_dim_red: optional_color(&this.terminal_ansi_dim_red),
        terminal_ansi_green: optional_color(&this.terminal_ansi_green),
        terminal_ansi_bright_green: optional_color(&this.terminal_ansi_bright_green),
        terminal_ansi_dim_green: optional_color(&this.terminal_ansi_dim_green),
        terminal_ansi_yellow: optional_color(&this.terminal_ansi_yellow),
        terminal_ansi_bright_yellow: optional_color(&this.terminal_ansi_bright_yellow),
        terminal_ansi_dim_yellow: optional_color(&this.terminal_ansi_dim_yellow),
        terminal_ansi_blue: optional_color(&this.terminal_ansi_blue),
        terminal_ansi_bright_blue: optional_color(&this.terminal_ansi_bright_blue),
        terminal_ansi_dim_blue: optional_color(&this.terminal_ansi_dim_blue),
        terminal_ansi_magenta: optional_color(&this.terminal_ansi_magenta),
        terminal_ansi_bright_magenta: optional_color(&this.terminal_ansi_bright_magenta),
        terminal_ansi_dim_magenta: optional_color(&this.terminal_ansi_dim_magenta),
        terminal_ansi_cyan: optional_color(&this.terminal_ansi_cyan),
        terminal_ansi_bright_cyan: optional_color(&this.terminal_ansi_bright_cyan),
        terminal_ansi_dim_cyan: optional_color(&this.terminal_ansi_dim_cyan),
        terminal_ansi_white: optional_color(&this.terminal_ansi_white),
        terminal_ansi_bright_white: optional_color(&this.terminal_ansi_bright_white),
        terminal_ansi_dim_white: optional_color(&this.terminal_ansi_dim_white),
        link_text_hover: optional_color(&this.link_text_hover),
        version_control_added,
        version_control_deleted,
        version_control_modified: optional_color(&this.version_control_modified)
            .or(status_colors.modified),
        version_control_renamed: optional_color(&this.version_control_renamed)
            .or(status_colors.modified),
        version_control_conflict: optional_color(&this.version_control_conflict)
            .or(status_colors.ignored),
        version_control_ignored: optional_color(&this.version_control_ignored)
            .or(status_colors.ignored),
        version_control_word_added: optional_color(&this.version_control_word_added),
        version_control_word_deleted: optional_color(&this.version_control_word_deleted),
        #[allow(deprecated)]
        version_control_conflict_marker_ours: this
            .version_control_conflict_marker_ours
            .as_ref()
            .or(this.version_control_conflict_ours_background.as_ref())
            .and_then(|color| try_parse_color(color).ok()),
        #[allow(deprecated)]
        version_control_conflict_marker_theirs: this
            .version_control_conflict_marker_theirs
            .as_ref()
            .or(this.version_control_conflict_theirs_background.as_ref())
            .and_then(|color| try_parse_color(color).ok()),
    }
}

fn ensure_non_opaque(color: Hsla) -> Hsla {
    const MAXIMUM_OPACITY: f32 = 0.7;
    if color.a <= MAXIMUM_OPACITY {
        color
    } else {
        Hsla {
            a: MAXIMUM_OPACITY,
            ..color
        }
    }
}

fn ensure_opaque(color: Hsla) -> Hsla {
    Hsla { a: 1.0, ..color }
}

fn optional_color(value: &Option<settings::ThemeColor>) -> Option<Hsla> {
    value
        .as_deref()
        .and_then(|color| try_parse_color(color).ok())
}

#[cfg(test)]
mod tests {

    use super::{
        StatusColorsContent, ThemeColorsContent, status_colors_refinement, theme_colors_refinement,
        try_parse_color,
    };

    #[test]
    fn explicit_diff_hunk_colors_take_precedence_over_fallbacks() {
        let mut colors = ThemeColorsContent::default();
        colors.editor_diff_hunk_added_background = Some("#112233".into());
        colors.editor_diff_hunk_added_hollow_background = Some("#223344".into());
        colors.editor_diff_hunk_added_hollow_border = Some("#334455".into());
        colors.editor_diff_hunk_deleted_background = Some("#445566".into());
        colors.editor_diff_hunk_deleted_hollow_background = Some("#556677".into());
        colors.editor_diff_hunk_deleted_hollow_border = Some("#667788".into());
        colors.version_control_added = Some("#00ff00".into());
        colors.version_control_deleted = Some("#ff0000".into());

        let refinement = theme_colors_refinement(
            &colors,
            &status_colors_refinement(&StatusColorsContent::default()),
            true,
        );

        assert_eq!(
            refinement.editor_diff_hunk_added_background,
            Some(parse_color("#112233"))
        );
        assert_eq!(
            refinement.editor_diff_hunk_added_hollow_background,
            Some(parse_color("#223344"))
        );
        assert_eq!(
            refinement.editor_diff_hunk_added_hollow_border,
            Some(parse_color("#334455"))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_background,
            Some(parse_color("#445566"))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_hollow_background,
            Some(parse_color("#556677"))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_hollow_border,
            Some(parse_color("#667788"))
        );
    }

    #[test]
    fn diff_hunk_colors_fallback_to_version_control_colors() {
        let mut colors = ThemeColorsContent::default();
        colors.version_control_added = Some("#00ff00".into());
        colors.version_control_deleted = Some("#ff0000".into());

        let refinement = theme_colors_refinement(
            &colors,
            &status_colors_refinement(&StatusColorsContent::default()),
            true,
        );

        let added = parse_color("#00ff00");
        let deleted = parse_color("#ff0000");

        assert_eq!(
            refinement.editor_diff_hunk_added_background,
            Some(added.opacity(0.16))
        );
        assert_eq!(
            refinement.editor_diff_hunk_added_hollow_background,
            Some(added.opacity(0.08))
        );
        assert_eq!(
            refinement.editor_diff_hunk_added_hollow_border,
            Some(added.opacity(0.48))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_background,
            Some(deleted.opacity(0.16))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_hollow_background,
            Some(deleted.opacity(0.08))
        );
        assert_eq!(
            refinement.editor_diff_hunk_deleted_hollow_border,
            Some(deleted.opacity(0.48))
        );
    }

    #[test]
    fn diff_hunk_opacity_fallbacks_use_correct_values_for_light_and_dark_themes() {
        let mut colors = ThemeColorsContent::default();
        colors.version_control_added = Some("#00ff00".into());

        let light_refinement = theme_colors_refinement(
            &colors,
            &status_colors_refinement(&StatusColorsContent::default()),
            true,
        );
        let dark_refinement = theme_colors_refinement(
            &colors,
            &status_colors_refinement(&StatusColorsContent::default()),
            false,
        );

        let added = parse_color("#00ff00");

        assert_eq!(
            light_refinement.editor_diff_hunk_added_background,
            Some(added.opacity(0.16))
        );
        assert_eq!(
            light_refinement.editor_diff_hunk_added_hollow_background,
            Some(added.opacity(0.08))
        );
        assert_eq!(
            light_refinement.editor_diff_hunk_added_hollow_border,
            Some(added.opacity(0.48))
        );

        assert_eq!(
            dark_refinement.editor_diff_hunk_added_background,
            Some(added.opacity(0.12))
        );
        assert_eq!(
            dark_refinement.editor_diff_hunk_added_hollow_background,
            Some(added.opacity(0.06))
        );
        assert_eq!(
            dark_refinement.editor_diff_hunk_added_hollow_border,
            Some(added.opacity(0.36))
        );
    }

    #[test]
    fn diff_hunk_fallbacks_are_absent_when_status_and_version_control_colors_are_missing() {
        let refinement = theme_colors_refinement(
            &ThemeColorsContent::default(),
            &status_colors_refinement(&StatusColorsContent::default()),
            true,
        );

        assert_eq!(refinement.editor_diff_hunk_added_background, None);
        assert_eq!(refinement.editor_diff_hunk_added_hollow_background, None);
        assert_eq!(refinement.editor_diff_hunk_added_hollow_border, None);
        assert_eq!(refinement.editor_diff_hunk_deleted_background, None);
        assert_eq!(refinement.editor_diff_hunk_deleted_hollow_background, None);
        assert_eq!(refinement.editor_diff_hunk_deleted_hollow_border, None);
    }

    fn parse_color(color: &str) -> gpui::Hsla {
        match try_parse_color(color) {
            Ok(color) => color,
            Err(error) => panic!("failed to parse color {color}: {error}"),
        }
    }
}
