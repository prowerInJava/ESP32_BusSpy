//! 外观包：按 Apple HIG 的 macOS 规范统一配色、字号、间距与控件观感。
//!
//! 只动样式层，不改各页面的布局逻辑：颜色、圆角、间距、控件状态统一在这里，
//! 各页面拿 `theme` 里的调色板与按钮助手，不再各写一份颜色常量。
//!
//! 取值口径（Apple HIG）：
//! - 颜色用 System Colors，主强调色只给强交互元素；
//! - 正文 13 px、小字 11 px、标题 15 px；
//! - 间距 4 / 8 / 16 / 20，窗口内边距 20；
//! - 平铺式布局：控件不描硬边框，分组不套框，只用间距与微弱分隔线分层。

use std::collections::BTreeMap;

use egui::style::{Selection, WidgetVisuals};
use egui::{
    Button, Color32, CornerRadius, FontId, Frame, Margin, RichText, Shadow, Stroke, Style,
    TextStyle, Vec2, Visuals,
};

/// Apple System Colors（取深色档；浅色档与之只差几个色阶，共用一套）。
pub const PRIMARY: Color32 = Color32::from_rgb(0x0A, 0x84, 0xFF); // Blue
pub const SECONDARY: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x93); // Gray
pub const SUCCESS: Color32 = Color32::from_rgb(0x30, 0xD1, 0x58); // Green
pub const INFO: Color32 = Color32::from_rgb(0x64, 0xD2, 0xFF); // Teal
pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x0A); // Orange
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x45, 0x3A); // Red

/// macOS 字号层级：正文 13、小字 11、标题 15。
pub const BODY_SIZE: f32 = 13.0;
pub const SMALL_SIZE: f32 = 11.0;
pub const HEADING_SIZE: f32 = 15.0;

/// 整套样式：浅色 / 深色各一套。
pub fn style(dark: bool) -> Style {
    let mut style = Style::default();
    style.visuals = visuals(dark);
    style.text_styles = text_styles();

    // 控件间距 8，区块间距由页面自己加 12~16。
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    // 12 px 水平内距 + 13 px 文字 ≈ 22 px 高的 macOS 标准按钮。
    style.spacing.button_padding = Vec2::new(12.0, 3.0);
    style.spacing.interact_size = Vec2::new(40.0, 22.0);
    style.spacing.combo_width = 160.0;
    style.spacing.tooltip_width = 360.0;
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.window_margin = Margin::same(20);
    style
}

fn text_styles() -> BTreeMap<TextStyle, FontId> {
    [
        (TextStyle::Small, FontId::proportional(SMALL_SIZE)),
        (TextStyle::Body, FontId::proportional(BODY_SIZE)),
        (TextStyle::Button, FontId::proportional(BODY_SIZE)),
        (TextStyle::Heading, FontId::proportional(HEADING_SIZE)),
        (TextStyle::Monospace, FontId::monospace(BODY_SIZE)),
    ]
    .into()
}

fn visuals(dark: bool) -> Visuals {
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    // 语义色：窗口底 / 次级底 / 三级底 / 标签 / 分隔线 / 控件三态。
    let (panel, window, faint, field, text, separator, control, hover, active) = if dark {
        (
            Color32::from_rgb(0x1E, 0x1E, 0x1E),
            Color32::from_rgb(0x2C, 0x2C, 0x2E),
            Color32::from_rgb(0x2C, 0x2C, 0x2E),
            Color32::from_rgb(0x1E, 0x1E, 0x1E),
            Color32::from_rgb(0xF5, 0xF5, 0xF7),
            Color32::from_rgba_unmultiplied(255, 255, 255, 26),
            Color32::from_rgb(0x3A, 0x3A, 0x3C),
            Color32::from_rgb(0x48, 0x48, 0x4A),
            Color32::from_rgb(0x2C, 0x2C, 0x2E),
        )
    } else {
        (
            Color32::from_rgb(0xF5, 0xF5, 0xF7),
            Color32::WHITE,
            Color32::WHITE,
            Color32::WHITE,
            Color32::from_rgb(0x1D, 0x1D, 0x1F),
            Color32::from_rgba_unmultiplied(0, 0, 0, 26),
            Color32::WHITE,
            Color32::from_rgb(0xF5, 0xF5, 0xF7),
            Color32::from_rgb(0xE8, 0xE8, 0xED),
        )
    };
    // Focus Ring：强调色 40% 透明度，深色模式下当描边用。
    let focus = Color32::from_rgba_unmultiplied(0x0A, 0x84, 0xFF, 102);

    visuals.panel_fill = panel;
    visuals.window_fill = window;
    visuals.window_stroke = Stroke::new(1.0, separator);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.faint_bg_color = faint;
    visuals.extreme_bg_color = field;
    visuals.text_edit_bg_color = Some(field);
    visuals.hyperlink_color = PRIMARY;
    visuals.warn_fg_color = WARNING;
    visuals.error_fg_color = DANGER;
    visuals.weak_text_alpha = 0.55;
    visuals.button_frame = true;
    visuals.collapsing_header_frame = false;
    visuals.indent_has_left_vline = false;
    visuals.disabled_alpha = 0.4;
    visuals.grid.striped = false;
    visuals.selection = Selection {
        bg_fill: if dark {
            Color32::from_rgba_unmultiplied(0x0A, 0x84, 0xFF, 89)
        } else {
            Color32::from_rgba_unmultiplied(0x00, 0x7A, 0xFF, 51)
        },
        stroke: Stroke::new(1.0, text),
    };
    if dark {
        // 深色模式阴影看不见，改用窗口底色差 + 微弱描边分层。
        let none = Shadow {
            offset: [0, 0],
            blur: 0,
            spread: 0,
            color: Color32::TRANSPARENT,
        };
        visuals.window_shadow = none;
        visuals.popup_shadow = none;
    }

    visuals.widgets.noninteractive = WidgetVisuals {
        weak_bg_fill: panel,
        bg_fill: panel,
        bg_stroke: Stroke::new(1.0, separator),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(5),
        expansion: 0.0,
    };
    visuals.widgets.inactive = WidgetVisuals {
        weak_bg_fill: control,
        bg_fill: control,
        bg_stroke: Stroke::new(1.0, separator),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(5),
        expansion: 0.0,
    };
    visuals.widgets.hovered = WidgetVisuals {
        weak_bg_fill: hover,
        bg_fill: hover,
        bg_stroke: Stroke::new(1.0, focus),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(5),
        expansion: 0.0,
    };
    visuals.widgets.active = WidgetVisuals {
        weak_bg_fill: active,
        bg_fill: active,
        bg_stroke: Stroke::new(1.0, PRIMARY),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(5),
        expansion: 0.0,
    };
    visuals.widgets.open = visuals.widgets.hovered;

    // 表格：不要斑马纹和竖线，只留表头底纹与行分隔线。
    visuals.table.striped = false;
    visuals.table.stripe_fill = None;
    visuals.table.header_fill = faint;
    visuals.table.outer_stroke = Stroke::NONE;
    visuals.table.header_stroke = Stroke::new(1.0, separator);
    visuals.table.row_stroke = Stroke::new(1.0, separator);
    visuals.table.column_stroke = Stroke::NONE;
    visuals.table.cell_margin = Margin::symmetric(8, 4);

    visuals
}

/// 实心强调色按钮：整窗只该有一个主操作。
pub fn primary_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(Color32::WHITE)).fill(PRIMARY)
}

/// 次要按钮：标准控件底 + 语义色文字，保留 hover / 按下反馈。
pub fn outline_button(label: &str, color: Color32) -> Button<'_> {
    Button::new(RichText::new(label).color(color))
}

/// 无边框文字按钮，用于低强调操作（取消、刷新、上级）。
pub fn quiet_button(label: &str) -> Button<'_> {
    Button::new(label).frame(false)
}

/// 区块标题：11 px 弱化文字，不加粗、不大写。
pub fn section_label(text: &str) -> RichText {
    RichText::new(text).size(SMALL_SIZE).weak()
}

/// 分组：HIG 要求平铺，分组只用标题 + 间距，不套框。
pub fn labelframe(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    ui.label(section_label(title));
    ui.add_space(2.0);
    add(ui);
}

/// Segmented Control：2~5 个互斥选项的切换。
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[T],
    label: impl Fn(&T) -> String,
) {
    Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for item in items {
                    ui.selectable_value(current, *item, label(item));
                }
            });
        });
}
