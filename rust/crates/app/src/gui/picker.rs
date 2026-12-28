//! 添加监视信号的两级对话框：先挑报文，再勾信号。
//!
//! 波形页与信号页共用同一套交互（含 Ctrl+A 全选）。这里只存重新定位定义所需的
//! 快照字段，不持有数据库的借用。

use egui::{Align, Align2, Layout, RichText, ScrollArea, TextEdit, Ui, Vec2};

use super::search::Query;

const ROW_HEIGHT: f32 = 18.0;
/// 对话框最多列出这么多报文。
const PICK_LIMIT: usize = 2000;

/// 信号快照：名字、单位与注释。
pub struct PickSignal {
    pub name: String,
    pub unit: String,
    pub comment: String,
}

/// 报文快照：够按身份重新定位定义就行。
pub struct PickMessage {
    pub name: String,
    pub id_text: String,
    pub frame_id: i64,
    pub is_extended: bool,
    pub chn: u32,
    pub channel: Option<String>,
    pub database: Option<String>,
    pub comment: String,
    pub signals: Vec<PickSignal>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ListFocus {
    #[default]
    Messages,
    Signals,
}

#[derive(Default)]
pub struct Picker {
    open: bool,
    filter: String,
    pub messages: Vec<PickMessage>,
    shown: Vec<usize>,
    selected: Vec<usize>,
    signals: Vec<(usize, usize)>,
    checked: Vec<bool>,
    last_list: ListFocus,
}

impl Picker {
    pub fn new(messages: Vec<PickMessage>) -> Self {
        let mut picker = Self {
            open: true,
            messages,
            ..Self::default()
        };
        picker.reload_messages();
        picker
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn reload_messages(&mut self) {
        let query = Query::new(&self.filter);
        let limit = if query.is_empty() {
            PICK_LIMIT
        } else {
            usize::MAX
        };
        self.shown.clear();
        self.selected.clear();
        self.reload_signals();
        for (index, message) in self.messages.iter().enumerate() {
            if !query.is_empty() && !message_matches(message, &query) {
                continue;
            }
            self.shown.push(index);
            if self.shown.len() >= limit {
                break;
            }
        }
    }

    fn reload_signals(&mut self) {
        self.signals.clear();
        self.checked.clear();
        for &index in &self.selected {
            for signal_index in 0..self.messages[index].signals.len() {
                self.signals.push((index, signal_index));
                self.checked.push(false);
            }
        }
    }

    /// 画对话框；点了「添加」才返回选中的（报文下标, 信号下标）。
    pub fn window(&mut self, ui: &mut Ui, id_salt: &str) -> Option<Vec<(usize, usize)>> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut confirm = false;
        let mut picks: Vec<(usize, usize)> = Vec::new();
        egui::Window::new("添加监视信号")
            .id(egui::Id::unique(id_salt))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([760.0, 480.0])
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("搜索报文/信号/注释");
                    if ui
                        .add(TextEdit::singleline(&mut self.filter).desired_width(240.0))
                        .changed()
                    {
                        self.reload_messages();
                    }
                });
                ui.add_space(4.0);
                ui.columns(2, |columns| {
                    columns[0].group(|ui| {
                        ui.label(RichText::new("报文").strong());
                        message_list(ui, self);
                    });
                    columns[1].group(|ui| {
                        ui.label(RichText::new("信号（可多选）").strong());
                        signal_list(ui, self);
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(super::theme::primary_button("添加")).clicked() {
                        confirm = true;
                        picks = self
                            .signals
                            .iter()
                            .zip(&self.checked)
                            .filter(|(_, checked)| **checked)
                            .map(|(pair, _)| *pair)
                            .collect();
                    }
                });
            });
        self.open = open && !confirm;
        confirm.then_some(picks)
    }
}

/// 报文自身或它的任一信号命中关键字。
fn message_matches(message: &PickMessage, query: &Query) -> bool {
    query.hits_text(&message.name)
        || query.hits_id(&message.id_text, message.frame_id)
        || query.hits_text(&message.comment)
        || message
            .signals
            .iter()
            .any(|signal| query.hits_text(&signal.name) || query.hits_text(&signal.comment))
}

fn message_list(ui: &mut Ui, picker: &mut Picker) {
    let ctrl = ui.input(|input| input.modifiers.ctrl);
    if ctrl && ui.input(|input| input.key_pressed(egui::Key::A)) {
        match picker.last_list {
            ListFocus::Messages => {
                picker.selected = picker.shown.clone();
                picker.reload_signals();
            }
            ListFocus::Signals => {
                picker.checked.iter_mut().for_each(|checked| *checked = true);
            }
        }
    }
    let mut clicked: Option<usize> = None;
    let messages = &picker.messages;
    let shown = &picker.shown;
    let selected = &picker.selected;
    ScrollArea::vertical()
        .max_height(360.0)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, shown.len(), |ui, range| {
            for &index in &shown[range] {
                let message = &messages[index];
                let text = format!("{}  {}", message.id_text, message.name);
                let response = ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), ROW_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let button =
                            egui::Button::selectable(selected.contains(&index), text).truncate();
                        if message.comment.is_empty() {
                            ui.add(button)
                        } else {
                            ui.add(button).on_hover_text(message.comment.clone())
                        }
                    },
                );
                if response.inner.clicked() {
                    clicked = Some(index);
                }
            }
        });
    let Some(index) = clicked else {
        return;
    };
    picker.last_list = ListFocus::Messages;
    if ctrl {
        match picker.selected.iter().position(|item| *item == index) {
            Some(position) => {
                picker.selected.remove(position);
            }
            None => picker.selected.push(index),
        }
    } else {
        picker.selected.clear();
        picker.selected.push(index);
    }
    picker.reload_signals();
}

fn signal_list(ui: &mut Ui, picker: &mut Picker) {
    let multi = picker.selected.len() > 1;
    let messages = &picker.messages;
    let signals = &picker.signals;
    let mut clicked: Option<usize> = None;
    ScrollArea::vertical()
        .max_height(360.0)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, signals.len(), |ui, range| {
            for row in range {
                let (message_index, signal_index) = signals[row];
                let message = &messages[message_index];
                let signal = &message.signals[signal_index];
                let label = if multi {
                    format!("{} / {}", message.name, signal.name)
                } else {
                    signal.name.clone()
                };
                let text = if signal.unit.is_empty() {
                    label
                } else {
                    format!("{label}  [{}]", signal.unit)
                };
                let checked = picker.checked[row];
                let response = ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), ROW_HEIGHT),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        let button = egui::Button::selectable(checked, text).truncate();
                        if signal.comment.is_empty() {
                            ui.add(button)
                        } else {
                            ui.add(button).on_hover_text(signal.comment.clone())
                        }
                    },
                );
                if response.inner.clicked() {
                    clicked = Some(row);
                }
            }
        });
    let Some(row) = clicked else {
        return;
    };
    picker.last_list = ListFocus::Signals;
    picker.checked[row] = !picker.checked[row];
}
