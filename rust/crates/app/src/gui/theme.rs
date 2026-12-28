//! 外观包：把 egui 的默认观感往 Python 版那套 ttkbootstrap 扁平带边框的桌面风格靠。
//!
//! 只动样式层，不改任何页面的布局逻辑：控件边框、圆角、间距、配色统一在这里，
//! 各页面拿 `theme` 里的调色板与按钮助手，不再各写一份颜色常量。

use egui::{
    Button, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Style, Vec2, Visuals,
};
use egui::style::{Selection, WidgetVisuals};

/// 与 Python 版 bootstyle 同一套 Bootstrap 调色板。
pub const PRIMARY: Color32 = Color32::from_rgb(0x0d, 0x6e, 0xfd);
pub const SECONDARY: Color32 = Color32::from_rgb(0x6c, 0x75, 0x7d);
pub const SUCCESS: Color32 = Color32::from_rgb(0x19, 0x87, 0x54);
pub const INFO: Color32 = Color32::from_rgb(0x17, 0xa2, 0xb8);
pub const WARNING: Color32 = Color32::from_rgb(0xff, 0xc1, 0x07);
pub const DANGER: Color32 = Color32::from_rgb(0xdc, 0x35, 0x45);

/// 整套样式：浅色 / 深色各一套。
pub fn style(dark: bool) -> Style {
    let mut style = Style::default();
    style.visuals = visuals(dark);

    // ttkbootstrap 的按钮比 egui 默认宽松一圈，太挤会显得像调试面板。
    style.spacing.item_spacing = Vec2::new(8.0, 5.0);
    style.spacing.button_padding = Vec2::new(10.0, 4.0);
    style.spacing.interact_size = Vec2::new(40.0, 22.0);
    style.spacing.combo_width = 160.0;
    style.spacing.tooltip_width = 360.0;
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.window_margin = Margin::same(8);
    style
}

fn visuals(dark: bool) -> Visuals {
    let mut visuals = if dark { Visuals::dark() } else { Visuals::light() };

    // 背景 / 边框 / 文字：边框是 ttkbootstrap 观感的关键，egui 默认按钮没有边框。
    let (panel, border, text, faint, extreme, button, button_hover, button_active) = if dark {
        (
            Color32::from_gray(24),
            Color32::from_gray(72),
            Color32::from_gray(230),
            Color32::from_gray(32),
            Color32::from_gray(16),
            Color32::from_gray(44),
            Color32::from_gray(58),
            Color32::from_gray(36),
        )
    } else {
        (
            Color32::from_gray(248),
            Color32::from_gray(200),
            Color32::from_gray(30),
            Color32::from_gray(238),
            Color32::WHITE,
            Color32::WHITE,
            Color32::from_gray(236),
            Color32::from_gray(222),
        )
    };

    visuals.panel_fill = panel;
    visuals.window_fill = panel;
    visuals.window_stroke = Stroke::new(1.0, border);
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(4);
    visuals.faint_bg_color = faint;
    visuals.extreme_bg_color = extreme;
    visuals.text_edit_bg_color = Some(extreme);
    visuals.hyperlink_color = PRIMARY;
    visuals.warn_fg_color = WARNING;
    visuals.error_fg_color = DANGER;
    visuals.button_frame = true;
    visuals.indent_has_left_vline = true;
    visuals.disabled_alpha = 0.45;
    visuals.selection = Selection {
        bg_fill: if dark {
            Color32::from_rgb(0x1f, 0x3f, 0x6b)
        } else {
            Color32::from_rgb(0xcf, 0xe2, 0xff)
        },
        stroke: Stroke::new(1.0, text),
    };

    visuals.widgets.noninteractive = WidgetVisuals {
        weak_bg_fill: panel,
        bg_fill: panel,
        bg_stroke: Stroke::new(1.0, border),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(4),
        expansion: 0.0,
    };
    visuals.widgets.inactive = WidgetVisuals {
        weak_bg_fill: button,
        bg_fill: button,
        bg_stroke: Stroke::new(1.0, border),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(4),
        expansion: 0.0,
    };
    visuals.widgets.hovered = WidgetVisuals {
        weak_bg_fill: button_hover,
        bg_fill: button_hover,
        bg_stroke: Stroke::new(1.0, PRIMARY),
        fg_stroke: Stroke::new(1.0, text),
        corner_radius: CornerRadius::same(4),
        expansion: 0.0,
    };
    visuals.widgets.active = WidgetVisuals {
        weak_bg_fill: button_active,
        bg_fill: button_active,
        bg_stroke: Stroke::new(1.0, PRIMARY),
        fg_stroke: Stroke::new(1.5, text),
        corner_radius: CornerRadius::same(4),
        expansion: 0.0,
    };
    visuals.widgets.open = visuals.widgets.hovered;

    // 给以后用 egui_extras 表格的页面（数据库树、发送页）统一表格观感。
    let line = Stroke::new(1.0, if dark { Color32::from_gray(52) } else { Color32::from_gray(222) });
    visuals.table.striped = true;
    visuals.table.stripe_fill = Some(faint);
    visuals.table.header_fill = faint;
    visuals.table.outer_stroke = Stroke::new(1.0, border);
    visuals.table.corner_radius = CornerRadius::same(4);
    visuals.table.header_stroke = line;
    visuals.table.row_stroke = line;
    visuals.table.column_stroke = line;
    visuals.table.cell_margin = Margin::symmetric(6, 3);

    visuals
}

/// 实心主色按钮，对应 Python 版 bootstyle="primary"。
pub fn primary_button(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(Color32::WHITE)).fill(PRIMARY)
}

/// 描边按钮，对应 bootstyle="*-outline"。
pub fn outline_button(label: &str, color: Color32) -> Button<'_> {
    Button::new(RichText::new(label).color(color))
        .stroke(Stroke::new(1.0, color))
        .fill(Color32::TRANSPARENT)
}

/// 带标题的分组框，对应 ttkbootstrap 的 Labelframe。
pub fn labelframe(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    let frame = Frame::group(ui.style());
    let horizontal_margin = frame.inner_margin.sum().x + 2.0 * frame.stroke.width;
    let content_width = (ui.available_width() - horizontal_margin).max(0.0);
    frame.show(ui, |ui| {
        ui.set_width(content_width);
        ui.label(RichText::new(title).strong());
        ui.add_space(4.0);
        add(ui);
    });
}
