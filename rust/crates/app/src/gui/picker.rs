//! 添加监视信号的两级对话框：先挑报文，再勾信号。

use std::collections::HashSet;

use egui::{Align2, Button, Pos2, Rect, RichText, ScrollArea, Sense, TextEdit, Ui};

use super::search::Query;

const ROW_HEIGHT: f32 = 18.0;
const PICK_LIMIT: usize = 2000;

pub struct PickSignal {
    pub name: String,
    pub unit: String,
    pub comment: String,
}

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

struct MessageDrag {
    start: usize,
    current: usize,
    base: HashSet<usize>,
}

struct SignalDrag {
    start: usize,
    current: usize,
    base: HashSet<(usize, usize)>,
}

#[derive(Default)]
pub struct Picker {
    open: bool,
    filter: String,
    pub messages: Vec<PickMessage>,
    shown: Vec<usize>,
    selected: HashSet<usize>,
    signals: Vec<(usize, usize)>,
    checked: HashSet<(usize, usize)>,
    last_list: ListFocus,
    message_anchor: Option<usize>,
    signal_anchor: Option<usize>,
    message_drag: Option<MessageDrag>,
    signal_drag: Option<SignalDrag>,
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
        let mut selected: Vec<usize> = self.selected.iter().copied().collect();
        selected.sort_unstable();
        for index in selected {
            for signal_index in 0..self.messages[index].signals.len() {
                self.signals.push((index, signal_index));
            }
        }
    }

    fn select_all_messages(&mut self) {
        self.selected = self.shown.iter().copied().collect();
        self.message_anchor = None;
        self.reload_signals();
    }

    fn select_message_range(&mut self, start: usize, end: usize, base: &HashSet<usize>) {
        let (Some(start), Some(end)) = (
            self.shown.iter().position(|index| *index == start),
            self.shown.iter().position(|index| *index == end),
        ) else {
            return;
        };
        let (start, end) = (start.min(end), start.max(end));
        self.selected = base.clone();
        self.selected
            .extend(self.shown[start..=end].iter().copied());
        self.reload_signals();
    }

    fn select_all_signals(&mut self) {
        self.checked.extend(self.signals.iter().copied());
    }

    fn clear_signals(&mut self) {
        for pair in &self.signals {
            self.checked.remove(pair);
        }
    }

    fn select_signal_range(&mut self, start: usize, end: usize, base: &HashSet<(usize, usize)>) {
        if start >= self.signals.len() || end >= self.signals.len() {
            return;
        }
        let (start, end) = (start.min(end), start.max(end));
        self.checked = base.clone();
        self.checked
            .extend(self.signals[start..=end].iter().copied());
    }

    /// 画对话框；点了「添加」才返回选中的（报文下标, 信号下标）。
    pub fn window(&mut self, ui: &mut Ui, id_salt: &str) -> Option<Vec<(usize, usize)>> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut confirm = false;
        let mut picks = Vec::new();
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
                    let response =
                        ui.add(TextEdit::singleline(&mut self.filter).desired_width(240.0));
                    if response.changed() {
                        self.reload_messages();
                    }
                    if !response.has_focus()
                        && ui.input(|input| input.modifiers.ctrl)
                        && ui.input(|input| input.key_pressed(egui::Key::A))
                    {
                        match self.last_list {
                            ListFocus::Messages => self.select_all_messages(),
                            ListFocus::Signals => self.select_all_signals(),
                        }
                    }
                });
                ui.add_space(4.0);
                ui.columns(2, |columns| {
                    columns[0].group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("报文").strong());
                            if ui.small_button("全选").clicked() {
                                self.select_all_messages();
                                self.last_list = ListFocus::Messages;
                            }
                        });
                        message_list(ui, self);
                    });
                    columns[1].group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("信号（可多选）").strong());
                            if ui.small_button("全选").clicked() {
                                self.select_all_signals();
                                self.last_list = ListFocus::Signals;
                            }
                            if ui.small_button("清空").clicked() {
                                self.clear_signals();
                                self.last_list = ListFocus::Signals;
                            }
                        });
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
                            .filter(|pair| self.checked.contains(pair))
                            .copied()
                            .collect();
                    }
                });
            });
        self.open = open && !confirm;
        confirm.then_some(picks)
    }
}

fn message_matches(message: &PickMessage, query: &Query) -> bool {
    query.hits_text(&message.name)
        || query.hits_id(&message.id_text, message.frame_id)
        || query.hits_text(&message.comment)
        || message
            .signals
            .iter()
            .any(|signal| query.hits_text(&signal.name) || query.hits_text(&signal.comment))
}

fn selectable_row(ui: &mut Ui, selected: bool, text: String, comment: &str) -> egui::Response {
    let response = ui.add_sized(
        [ui.available_width(), ROW_HEIGHT],
        Button::selectable(selected, text)
            .truncate()
            .sense(Sense::hover()),
    );
    let response = if comment.is_empty() {
        response
    } else {
        response.on_hover_text(comment)
    };
    ui.interact(
        response.rect,
        response.id.with("range"),
        Sense::click_and_drag(),
    )
}

fn row_at(rows: &[(usize, Rect)], pointer: Pos2) -> Option<usize> {
    let first = rows.first()?;
    let last = rows.last()?;
    if pointer.y < first.1.top() {
        Some(first.0)
    } else if pointer.y > last.1.bottom() {
        Some(last.0)
    } else {
        rows.iter()
            .find(|(_, rect)| rect.contains(pointer))
            .map(|(index, _)| *index)
    }
}

fn message_list(ui: &mut Ui, picker: &mut Picker) {
    let ctrl = ui.input(|input| input.modifiers.ctrl);
    let shift = ui.input(|input| input.modifiers.shift);
    let mut clicked = None;
    let mut drag_started = None;
    let mut drag_stopped = false;
    let mut rows = Vec::new();
    ScrollArea::vertical()
        .id_salt("picker-messages")
        .max_height(360.0)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, picker.shown.len(), |ui, range| {
            for &index in &picker.shown[range] {
                let message = &picker.messages[index];
                let text = format!("{}  {}", message.id_text, message.name);
                let response =
                    selectable_row(ui, picker.selected.contains(&index), text, &message.comment);
                rows.push((index, response.rect));
                if response.clicked() {
                    clicked = Some(index);
                }
                if response.drag_started() {
                    drag_started = Some(index);
                }
                drag_stopped |= response.drag_stopped();
            }
        });

    if let Some(index) = clicked {
        picker.last_list = ListFocus::Messages;
        if shift {
            let anchor = picker.message_anchor.unwrap_or(index);
            let base = if ctrl {
                picker.selected.clone()
            } else {
                HashSet::new()
            };
            picker.select_message_range(anchor, index, &base);
        } else if ctrl {
            if !picker.selected.remove(&index) {
                picker.selected.insert(index);
            }
            picker.message_anchor = Some(index);
            picker.reload_signals();
        } else {
            picker.selected.clear();
            picker.selected.insert(index);
            picker.message_anchor = Some(index);
            picker.reload_signals();
        }
    }

    if let Some(index) = drag_started {
        picker.last_list = ListFocus::Messages;
        let (start, base) = if shift {
            let anchor = picker.message_anchor.unwrap_or(index);
            (
                anchor,
                if ctrl {
                    picker.selected.clone()
                } else {
                    HashSet::new()
                },
            )
        } else {
            (
                index,
                if ctrl {
                    picker.selected.clone()
                } else {
                    HashSet::new()
                },
            )
        };
        picker.message_anchor = Some(start);
        picker.message_drag = Some(MessageDrag {
            start,
            current: index,
            base: base.clone(),
        });
        picker.select_message_range(start, index, &base);
    }

    if let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) {
        if let Some(drag) = picker.message_drag.as_ref() {
            if let Some(current) = row_at(&rows, pointer) {
                if current != drag.current {
                    let start = drag.start;
                    let base = drag.base.clone();
                    picker.message_drag.as_mut().unwrap().current = current;
                    picker.select_message_range(start, current, &base);
                }
            }
        }
    }
    if drag_stopped || !ui.input(|input| input.pointer.any_down()) {
        picker.message_drag = None;
    }
}

fn signal_list(ui: &mut Ui, picker: &mut Picker) {
    let ctrl = ui.input(|input| input.modifiers.ctrl);
    let shift = ui.input(|input| input.modifiers.shift);
    let multi = picker.selected.len() > 1;
    let mut clicked = None;
    let mut drag_started = None;
    let mut drag_stopped = false;
    let mut rows = Vec::new();
    ScrollArea::vertical()
        .id_salt("picker-signals")
        .max_height(360.0)
        .auto_shrink([false, false])
        .show_rows(ui, ROW_HEIGHT, picker.signals.len(), |ui, range| {
            for row in range {
                let (message_index, signal_index) = picker.signals[row];
                let message = &picker.messages[message_index];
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
                let response = selectable_row(
                    ui,
                    picker.checked.contains(&(message_index, signal_index)),
                    text,
                    &signal.comment,
                );
                rows.push((row, response.rect));
                if response.clicked() {
                    clicked = Some(row);
                }
                if response.drag_started() {
                    drag_started = Some(row);
                }
                drag_stopped |= response.drag_stopped();
            }
        });

    if let Some(row) = clicked {
        picker.last_list = ListFocus::Signals;
        if shift {
            let anchor = picker.signal_anchor.unwrap_or(row);
            let base = if ctrl {
                picker.checked.clone()
            } else {
                HashSet::new()
            };
            picker.select_signal_range(anchor, row, &base);
        } else {
            let pair = picker.signals[row];
            if !picker.checked.remove(&pair) {
                picker.checked.insert(pair);
            }
            picker.signal_anchor = Some(row);
        }
    }

    if let Some(row) = drag_started {
        picker.last_list = ListFocus::Signals;
        let (start, base) = if shift {
            (
                picker.signal_anchor.unwrap_or(row),
                if ctrl {
                    picker.checked.clone()
                } else {
                    HashSet::new()
                },
            )
        } else {
            (
                row,
                if ctrl {
                    picker.checked.clone()
                } else {
                    HashSet::new()
                },
            )
        };
        picker.signal_anchor = Some(start);
        picker.signal_drag = Some(SignalDrag {
            start,
            current: row,
            base: base.clone(),
        });
        picker.select_signal_range(start, row, &base);
    }

    if let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) {
        if let Some(drag) = picker.signal_drag.as_ref() {
            if let Some(current) = row_at(&rows, pointer) {
                if current != drag.current {
                    let start = drag.start;
                    let base = drag.base.clone();
                    picker.signal_drag.as_mut().unwrap().current = current;
                    picker.select_signal_range(start, current, &base);
                }
            }
        }
    }
    if drag_stopped || !ui.input(|input| input.pointer.any_down()) {
        picker.signal_drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(name: &str, signals: &[&str]) -> PickMessage {
        PickMessage {
            name: name.to_string(),
            id_text: "0x120".to_string(),
            frame_id: 0x120,
            is_extended: false,
            chn: 0,
            channel: None,
            database: None,
            comment: String::new(),
            signals: signals
                .iter()
                .map(|name| PickSignal {
                    name: (*name).to_string(),
                    unit: String::new(),
                    comment: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn message_range_uses_visible_order() {
        let mut picker = Picker::new(vec![message("A", &["a"]), message("B", &["b"])]);
        picker.select_all_messages();
        picker.select_message_range(1, 0, &HashSet::new());
        assert_eq!(picker.selected, HashSet::from([0, 1]));
        assert_eq!(picker.signals, vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn signal_checks_survive_message_reload() {
        let mut picker = Picker::new(vec![message("A", &["a", "b"]), message("B", &["c"])]);
        picker.select_all_messages();
        picker.checked.insert((0, 0));
        picker.reload_signals();
        assert!(picker.checked.contains(&(0, 0)));
        assert_eq!(picker.signals.len(), 3);
    }

    #[test]
    fn signal_range_selects_inclusive_rows() {
        let mut picker = Picker::new(vec![message("A", &["a", "b", "c"])]);
        picker.select_all_messages();
        picker.select_signal_range(2, 0, &HashSet::new());
        assert_eq!(picker.checked, HashSet::from([(0, 0), (0, 1), (0, 2)]));
    }
}
