//! 通用弹窗：提示 / 是否 / 是否取消三类，对应 Python 版 ttkbootstrap 的 messagebox。
//!
//! 主程序里同一时刻只弹一个：后来的请求顶掉前一个，答复通过 `ui()` 返回。

use egui::{Align, Align2, Label, Layout, RichText, Window};

use super::theme::{self, DANGER, SECONDARY, WARNING};

/// 用户在弹窗里选的那一项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// 「确定」/「是」/「保存」
    Yes,
    /// 「否」/「不保存」
    No,
    /// 「取消」，或直接关掉弹窗
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Alert,
    YesNo,
    YesNoCancel,
}

#[derive(Default)]
pub struct MessageBox {
    open: bool,
    title: String,
    text: String,
    kind: Option<Kind>,
    danger: bool,
}

impl MessageBox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 只有「确定」一个按钮的提示。
    pub fn alert(&mut self, title: &str, text: &str) {
        self.show(title, text, Kind::Alert, false);
    }

    /// 失败类提示，文字用危险色。
    pub fn error(&mut self, title: &str, text: &str) {
        self.show(title, text, Kind::Alert, true);
    }

    /// 「是 / 否」。
    pub fn confirm(&mut self, title: &str, text: &str) {
        self.show(title, text, Kind::YesNo, false);
    }

    /// 「保存 / 不保存 / 取消」，对应 Python 版 `askyesnocancel`。
    pub fn ask_save(&mut self, title: &str, text: &str) {
        self.show(title, text, Kind::YesNoCancel, false);
    }

    fn show(&mut self, title: &str, text: &str, kind: Kind, danger: bool) {
        self.title = title.to_string();
        self.text = text.to_string();
        self.kind = Some(kind);
        self.danger = danger;
        self.open = true;
    }

    /// 画弹窗；用户给了答复才返回 `Some`，没关就继续等。
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Answer> {
        if !self.open {
            return None;
        }
        let kind = self.kind.unwrap_or(Kind::Alert);
        let title = self.title.clone();
        let text = self.text.clone();
        let color = if self.danger { DANGER } else { WARNING };
        let mut answer = None;
        let mut open = true;
        Window::new(title.as_str())
            .id(egui::Id::unique("app_messagebox"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                ui.add(Label::new(RichText::new(text.as_str()).color(color)).wrap());
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match kind {
                        Kind::Alert => {
                            if ui.add(theme::primary_button("确定")).clicked() {
                                answer = Some(Answer::Yes);
                            }
                        }
                        Kind::YesNo => {
                            if ui.add(theme::primary_button("是")).clicked() {
                                answer = Some(Answer::Yes);
                            }
                            if ui.add(theme::outline_button("否", SECONDARY)).clicked() {
                                answer = Some(Answer::No);
                            }
                        }
                        Kind::YesNoCancel => {
                            if ui.add(theme::primary_button("保存")).clicked() {
                                answer = Some(Answer::Yes);
                            }
                            if ui.add(theme::outline_button("不保存", DANGER)).clicked() {
                                answer = Some(Answer::No);
                            }
                            if ui.button("取消").clicked() {
                                answer = Some(Answer::Cancel);
                            }
                        }
                    }
                });
            });
        if !open {
            answer = Some(Answer::Cancel);
        }
        if answer.is_some() {
            self.open = false;
            self.kind = None;
        }
        answer
    }
}
