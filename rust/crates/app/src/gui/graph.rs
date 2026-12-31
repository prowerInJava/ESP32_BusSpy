//! 波形页 —— 仿 CANoe 的 Graphics 窗口。
//!
//! 采样策略和 Python 版一致：接收线程只按（通道, ID, 扩展位）做快速筛选，被监视的
//! 报文才入队，解码留给界面线程；绘制时按 x 像素分桶，60 秒窗口上万个采样点也只画
//! 几百条线段。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use busspy_core::bstp::Frame;
use busspy_core::codec::SignalValues;
use busspy_core::database::{DatabaseManager, MessageInfo, SignalInfo};
use busspy_core::tracebuf::{Key, TraceBuffer};
use egui::{
    Align, Align2, Color32, FontId, Label, Layout, Pos2, Rect, Response, RichText, ScrollArea,
    Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use serde_json::{json, Value};

use super::picker::{PickMessage, PickSignal, Picker};
use super::signal::Overrides;
use super::theme::{self, DANGER, WARNING};

const PALETTE: [&str; 10] = [
    "#2e86de", "#ee5253", "#10ac84", "#f368e0", "#ff9f43", "#54a0ff", "#01a3a4", "#c8d6e5",
    "#5f27cd", "#feca57",
];

const WINDOWS: [(&str, f64); 6] = [
    ("1 秒", 1.0),
    ("5 秒", 5.0),
    ("10 秒", 10.0),
    ("30 秒", 30.0),
    ("60 秒", 60.0),
    ("5 分钟", 300.0),
];
const DEFAULT_WINDOW: usize = 2;

/// 每条曲线最多留这么多采样点。
const MAX_POINTS: usize = 60_000;
/// 界面线程没跟上时队列的上限，超出的帧直接丢并计数。
const INBOX_LIMIT: usize = 200_000;
const BACKFILL_LIMIT: usize = 20_000;

const DEFAULT_LEGEND_WIDTH: f32 = 320.0;
const MIN_LEGEND_WIDTH: f32 = 240.0;
const MAX_LEGEND_WIDTH: f32 = 640.0;
const ROW_HEIGHT: f32 = 18.0;
const LEGEND_GAP: f32 = 6.0;
// 默认列宽；实际宽度会随面板变宽，窄面板则收敛到下边的最小可读宽度。
const NAME_WIDTH: f32 = 132.0;
const VALUE_WIDTH: f32 = 90.0;
const NODE_WIDTH: f32 = 62.0;
const MIN_NAME_WIDTH: f32 = 88.0;
const MIN_VALUE_WIDTH: f32 = 64.0;
const MIN_NODE_WIDTH: f32 = 44.0;

const PAD_LEFT: f32 = 78.0;
const PAD_RIGHT: f32 = 14.0;
const PAD_TOP: f32 = 12.0;
const PAD_BOTTOM: f32 = 26.0;
const GRID_ROWS: usize = 5;
const GRID_COLS: usize = 6;
const TIP_LINE_HEIGHT: f32 = 15.0;
/// 悬浮框里名称、读数、单位三列之间的间隔。
const TIP_COLUMN_GAP: f32 = 8.0;
/// 画布上的文字比正文小一号，刻度才不至于把曲线挤没。
const CANVAS_FONT_SIZE: f32 = 10.0;
/// 曲线线宽恒为 1：宽线走的光栅路径更慢，60 秒窗口重绘一次能差出一个数量级。
const SERIES_WIDTH: f32 = 1.0;

const CANVAS_FILL: Color32 = Color32::from_rgb(0x11, 0x16, 0x1c);
const PLOT_FILL: Color32 = Color32::from_rgb(0x16, 0x1c, 0x24);
const PLOT_BORDER: Color32 = Color32::from_rgb(0x2b, 0x34, 0x40);
const GRID_LINE: Color32 = Color32::from_rgb(0x23, 0x2c, 0x38);
const AXIS_TEXT: Color32 = Color32::from_rgb(0x8b, 0x97, 0xa6);
const CURSOR_LINE: Color32 = Color32::from_rgb(0x5a, 0x66, 0x76);
const CURSOR_DOT_EDGE: Color32 = Color32::from_rgb(0xf5, 0xf7, 0xfa);
const TIP_FILL: Color32 = Color32::from_rgb(0x0b, 0x0f, 0x14);
const TIP_BORDER: Color32 = Color32::from_rgb(0x3a, 0x46, 0x54);
const TIP_TIME: Color32 = Color32::from_rgb(0xc8, 0xd6, 0xe5);

/// 接收线程与界面线程之间的队列。
pub struct Inbox {
    keys: HashSet<Key>,
    enabled: bool,
    frames: Vec<Frame>,
    dropped: u64,
}

pub type SharedInbox = Arc<Mutex<Inbox>>;

/// 在接收线程里跑：只做 ID 筛选，命中才入队。
pub fn collect(inbox: &SharedInbox, frames: &[Frame]) {
    let Ok(mut inbox) = inbox.lock() else {
        return;
    };
    if !inbox.enabled || inbox.keys.is_empty() {
        return;
    }
    for frame in frames {
        if frame.ts_us == 0 {
            continue;
        }
        if !inbox.keys.contains(&(frame.chn, frame.can_id, frame.ide)) {
            continue;
        }
        if inbox.frames.len() >= INBOX_LIMIT {
            inbox.dropped += 1;
            continue;
        }
        inbox.frames.push(frame.clone());
    }
}

struct Series {
    key: Key,
    message: MessageInfo,
    signal: SignalInfo,
    color: Color32,
    points: VecDeque<(f64, f64)>,
    last_value: Option<f64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScaleMode {
    Each,
    Shared,
}

/// 上一帧的绘图区几何，工具栏用它算游标时间，免得读数比曲线慢一帧。
struct PlotView {
    rect: Rect,
    plot: Rect,
}

struct LegendDrag {
    start: usize,
    current: usize,
    base: HashSet<usize>,
}

pub struct GraphPage {
    inbox: SharedInbox,
    series: Vec<Series>,
    watch: HashMap<Key, Vec<usize>>,
    selected: HashSet<usize>,
    legend_anchor: Option<usize>,
    legend_drag: Option<LegendDrag>,
    legend_width: f32,
    window_index: usize,
    paused: bool,
    scale_mode: ScaleMode,
    t0_us: Option<u64>,
    backfilled_until: HashMap<Key, u64>,
    backfill_pending: bool,
    view: Option<PlotView>,
    notice: Option<String>,
    picker: Picker,
}

impl GraphPage {
    pub fn new() -> Self {
        Self {
            inbox: Arc::new(Mutex::new(Inbox {
                keys: HashSet::new(),
                enabled: true,
                frames: Vec::new(),
                dropped: 0,
            })),
            series: Vec::new(),
            watch: HashMap::new(),
            selected: HashSet::new(),
            legend_anchor: None,
            legend_drag: None,
            legend_width: DEFAULT_LEGEND_WIDTH,
            window_index: DEFAULT_WINDOW,
            paused: false,
            scale_mode: ScaleMode::Each,
            t0_us: None,
            backfilled_until: HashMap::new(),
            backfill_pending: false,
            view: None,
            notice: None,
            picker: Picker::default(),
        }
    }

    /// 接收线程往这里推帧。
    pub fn inbox(&self) -> SharedInbox {
        Arc::clone(&self.inbox)
    }

    /// 每个 tick 都调用，隐藏页也要继续收点，否则切回来时窗口是空的。
    pub fn ingest(&mut self, databases: &DatabaseManager, overrides: &mut Overrides) {
        let frames = {
            let Ok(mut inbox) = self.inbox.lock() else {
                return;
            };
            if inbox.frames.is_empty() {
                return;
            }
            std::mem::take(&mut inbox.frames)
        };
        for frame in &frames {
            self.ingest_frame(frame, databases, overrides, false);
        }
        self.show_decode_warnings(databases);
    }

    fn ingest_frame(
        &mut self,
        frame: &Frame,
        databases: &DatabaseManager,
        overrides: &mut Overrides,
        backfill: bool,
    ) {
        let key = (frame.chn, frame.can_id, frame.ide);
        let Some(indices) = self.watch.get(&key) else {
            return;
        };
        if !backfill {
            if self
                .backfilled_until
                .get(&key)
                .is_some_and(|cutoff| frame.ts_us < *cutoff)
            {
                self.backfilled_until.remove(&key);
            }
            if self
                .backfilled_until
                .get(&key)
                .is_some_and(|cutoff| frame.ts_us <= *cutoff)
            {
                return;
            }
        }
        let t0 = *self.t0_us.get_or_insert(frame.ts_us);
        if frame.ts_us < t0 {
            return;
        }
        let elapsed = (frame.ts_us - t0) as f64 / 1e6;
        let mut decoded: Vec<(u64, String, Option<SignalValues>)> = Vec::new();
        for &index in indices {
            if backfill && !self.series[index].points.is_empty() {
                continue;
            }
            let message = &self.series[index].message;
            let slot = match decoded
                .iter()
                .position(|(db_id, name, _)| *db_id == message.db_id() && name == &message.name)
            {
                Some(slot) => slot,
                None => {
                    let mut values = databases.decode_message(message, &frame.data);
                    if let Some(values) = values.as_mut() {
                        overrides.apply(message, frame, values);
                    }
                    decoded.push((message.db_id(), message.name.clone(), values));
                    decoded.len() - 1
                }
            };
            let Some(values) = decoded[slot].2.as_ref() else {
                continue;
            };
            let series = &mut self.series[index];
            let Some(value) = values.get(&series.signal.name) else {
                continue;
            };
            if !value.is_finite() {
                continue;
            }
            series.points.push_back((elapsed, value));
            if series.points.len() > MAX_POINTS {
                series.points.pop_front();
            }
            series.last_value = Some(value);
        }
    }

    /// 新增曲线后回填 Trace 里已有的最近帧，避免只有历史帧的报文永远没有波形。
    pub fn backfill(
        &mut self,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        overrides: &mut Overrides,
    ) {
        let mut frames = buffer.with_frames(|frames| {
            let mut out = Vec::new();
            for frame in frames.iter().rev() {
                if frame.ts_us == 0
                    || !self
                        .watch
                        .contains_key(&(frame.chn, frame.can_id, frame.ide))
                {
                    continue;
                }
                out.push(frame.clone());
                if out.len() >= BACKFILL_LIMIT {
                    break;
                }
            }
            out.reverse();
            out
        });
        if frames.is_empty() {
            return;
        }
        let oldest = frames.iter().map(|frame| frame.ts_us).min().unwrap_or(0);
        if oldest > 0 {
            if let Some(current) = self.t0_us {
                if oldest < current {
                    let shift = (current - oldest) as f64 / 1e6;
                    for series in &mut self.series {
                        for (stamp, _) in &mut series.points {
                            *stamp += shift;
                        }
                    }
                    self.t0_us = Some(oldest);
                }
            } else {
                self.t0_us = Some(oldest);
            }
        }
        for frame in &frames {
            self.ingest_frame(frame, databases, overrides, true);
            let key = (frame.chn, frame.can_id, frame.ide);
            let cutoff = self.backfilled_until.entry(key).or_insert(frame.ts_us);
            *cutoff = (*cutoff).max(frame.ts_us);
        }
        frames.clear();
        self.show_decode_warnings(databases);
    }

    fn show_decode_warnings(&mut self, databases: &DatabaseManager) {
        if self.notice.is_some() {
            return;
        }
        if let Some(warning) = databases.take_decode_warnings().into_iter().next() {
            self.notice = Some(format!("波形解码失败：{warning}"));
        }
    }

    /// Override 注入的采样点：改了值但总线还没来新帧时，波形上也要能看见。
    pub fn apply_override(
        &mut self,
        info: &MessageInfo,
        signal_name: &str,
        value: f64,
        ts_us: u64,
    ) {
        let t0 = *self.t0_us.get_or_insert(ts_us);
        let elapsed = (ts_us as f64 - t0 as f64) / 1e6;
        for series in &mut self.series {
            if series.message.db_id() != info.db_id()
                || series.message.name != info.name
                || series.signal.name != signal_name
            {
                continue;
            }
            series.points.push_back((elapsed, value));
            if series.points.len() > MAX_POINTS {
                series.points.pop_front();
            }
            series.last_value = Some(value);
        }
    }

    pub fn clear_data(&mut self) {
        for series in &mut self.series {
            series.points.clear();
            series.last_value = None;
        }
        self.t0_us = None;
        self.backfilled_until.clear();
        self.backfill_pending = false;
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.frames.clear();
        }
    }

    pub fn retain_databases(&mut self, databases: &DatabaseManager) {
        let before = self.series.len();
        self.series
            .retain(|series| databases.database_for_message(&series.message).is_some());
        if self.series.len() == before {
            return;
        }
        self.selected.clear();
        self.legend_anchor = None;
        self.legend_drag = None;
        self.rebuild_watch();
        if self.series.is_empty() {
            self.clear_data();
        }
    }

    // ---------- 曲线维护 ----------

    fn add_series(&mut self, info: &MessageInfo, signal: &SignalInfo) -> bool {
        if self.series.iter().any(|series| {
            series.message.db_id() == info.db_id()
                && series.message.name == info.name
                && series.signal.name == signal.name
        }) {
            return false;
        }
        let color =
            parse_color(PALETTE[self.series.len() % PALETTE.len()]).unwrap_or(Color32::GRAY);
        self.series.push(Series {
            key: (info.chn as u8, info.frame_id as u32, info.is_extended),
            message: info.clone(),
            signal: signal.clone(),
            color,
            points: VecDeque::new(),
            last_value: None,
        });
        self.rebuild_watch();
        true
    }

    fn rebuild_watch(&mut self) {
        self.watch.clear();
        for (index, series) in self.series.iter().enumerate() {
            self.watch.entry(series.key).or_default().push(index);
        }
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.keys = self.watch.keys().copied().collect();
        }
        self.backfilled_until
            .retain(|key, _| self.watch.contains_key(key));
    }

    fn remove_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        // 先删大的下标：小的下标不会因为它前面的元素被移走而错位。
        let mut indices: Vec<usize> = self.selected.drain().collect();
        indices.sort_unstable_by(|left, right| right.cmp(left));
        for index in indices {
            if index < self.series.len() {
                self.series.remove(index);
            }
        }
        self.rebuild_watch();
        self.legend_anchor = None;
        self.legend_drag = None;
    }

    fn select_legend_range(&mut self, start: usize, end: usize, base: &HashSet<usize>) {
        if start >= self.series.len() || end >= self.series.len() {
            return;
        }
        let (start, end) = (start.min(end), start.max(end));
        self.selected = base.clone();
        self.selected.extend(start..=end);
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.enabled = !paused;
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    // ---------- 工程序列化 ----------

    pub fn to_config(&self, databases: &DatabaseManager) -> Vec<Value> {
        self.series
            .iter()
            .map(|series| {
                let database = databases
                    .database_for_message(&series.message)
                    .map(|database| database.path.clone());
                json!({
                    "message": series.message.name,
                    "signal": series.signal.name,
                    "color": color_hex(series.color),
                    "chn": series.message.chn,
                    "channel": series.message.channel,
                    "frame_id": series.message.frame_id,
                    "is_extended": series.message.is_extended,
                    "database": database,
                })
            })
            .collect()
    }

    pub fn from_config(&mut self, items: &[Value], databases: &DatabaseManager) {
        self.series.clear();
        self.selected.clear();
        self.legend_anchor = None;
        self.legend_drag = None;
        self.t0_us = None;
        self.backfilled_until.clear();
        self.backfill_pending = false;
        self.rebuild_watch();
        let mut colors: Vec<Option<Color32>> = Vec::new();
        let mut added = false;
        for entry in items {
            let Some(object) = entry.as_object() else {
                continue;
            };
            let Some(name) = object.get("message").and_then(Value::as_str) else {
                continue;
            };
            let info = if ["chn", "frame_id", "is_extended"]
                .iter()
                .all(|key| object.contains_key(*key))
            {
                databases
                    .messages_for_identity(
                        name,
                        object
                            .get("frame_id")
                            .and_then(Value::as_i64)
                            .unwrap_or_default(),
                        object
                            .get("is_extended")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        object
                            .get("chn")
                            .and_then(Value::as_u64)
                            .map(|chn| chn as u32),
                        object.get("channel").and_then(Value::as_str),
                        object.get("database").and_then(Value::as_str),
                    )
                    .first()
                    .copied()
            } else {
                // 老工程没有端点身份，只能按报文名尽力而为。
                databases
                    .all_messages(false)
                    .into_iter()
                    .find(|info| info.name == name)
            };
            let Some(info) = info else {
                continue;
            };
            let signal_name = object
                .get("signal")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some(signal) = info
                .signals
                .iter()
                .find(|signal| signal.name == signal_name)
            else {
                continue;
            };
            let color = object
                .get("color")
                .and_then(Value::as_str)
                .and_then(parse_color);
            if self.add_series(info, signal) {
                colors.push(color);
                added = true;
            }
        }
        for (series, color) in self.series.iter_mut().zip(colors) {
            if let Some(color) = color {
                series.color = color;
            }
        }
        // from_config 没有 TraceBuffer/Overrides 参数；等下一次 ui 带着它们进来时再回填。
        self.backfill_pending = added;
    }

    // ---------- 界面 ----------

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        databases: &DatabaseManager,
        buffer: &TraceBuffer,
        overrides: &mut Overrides,
    ) {
        if self.backfill_pending {
            self.backfill_pending = false;
            self.backfill(buffer, databases, overrides);
        }
        self.toolbar(ui, databases);
        ui.separator();
        let panel = egui::Panel::left("graph_legend")
            .resizable(true)
            .default_size(self.legend_width)
            .min_size(MIN_LEGEND_WIDTH)
            .max_size(MAX_LEGEND_WIDTH)
            .show(ui, |ui| self.legend(ui, databases));
        self.legend_width = panel
            .response
            .rect
            .width()
            .clamp(MIN_LEGEND_WIDTH, MAX_LEGEND_WIDTH);
        self.plot(ui);
        let mut added = false;
        if let Some(picks) = self.picker.window(ui, "graph_picker") {
            for (message_index, signal_index) in picks {
                let pick = &self.picker.messages[message_index];
                let Some(info) = databases
                    .messages_for_identity(
                        &pick.name,
                        pick.frame_id,
                        pick.is_extended,
                        Some(pick.chn),
                        pick.channel.as_deref(),
                        pick.database.as_deref(),
                    )
                    .first()
                    .copied()
                else {
                    continue;
                };
                let Some(signal) = info.signals.get(signal_index) else {
                    continue;
                };
                added |= self.add_series(info, signal);
            }
        }
        if added {
            self.backfill(buffer, databases, overrides);
        }
        self.notice_window(ui);
    }

    fn toolbar(&mut self, ui: &mut Ui, databases: &DatabaseManager) {
        ui.horizontal_wrapped(|ui| {
            if ui.add(theme::primary_button("添加信号…")).clicked() {
                self.open_picker(databases);
            }
            if ui.add(theme::outline_button("删除选中", DANGER)).clicked() {
                self.remove_selected();
            }
            if ui.add(theme::outline_button("清空数据", WARNING)).clicked() {
                self.clear_data();
            }
            ui.add_space(8.0);
            ui.label("时间窗口");
            egui::ComboBox::from_id_salt("graph_window")
                .selected_text(WINDOWS[self.window_index].0)
                .width(90.0)
                .show_ui(ui, |ui| {
                    for (index, (text, _)) in WINDOWS.iter().enumerate() {
                        ui.selectable_value(&mut self.window_index, index, *text);
                    }
                });
            ui.add_space(8.0);
            let mut paused = self.paused;
            if ui.checkbox(&mut paused, "暂停").changed() {
                self.set_paused(paused);
            }
            ui.label("Y轴");
            ui.selectable_value(&mut self.scale_mode, ScaleMode::Each, "各自缩放");
            ui.selectable_value(&mut self.scale_mode, ScaleMode::Shared, "原始值");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let pointer = ui.ctx().input(|input| input.pointer.hover_pos());
                if let (Some(view), Some(pos)) = (self.view.as_ref(), pointer) {
                    if !self.picker.is_open() {
                        let (t_start, t_end) = self.time_range();
                        if let Some(stamp) = cursor_time(view, t_start, t_end, pos) {
                            ui.label(format!("游标 t = {stamp:.3} s"));
                        }
                    }
                }
                let dropped = self
                    .inbox
                    .lock()
                    .map(|inbox| inbox.dropped)
                    .unwrap_or_default();
                if dropped > 0 {
                    ui.label(format!("队列溢出 {}", super::group(dropped)));
                }
            });
        });
    }

    fn legend(&mut self, ui: &mut Ui, databases: &DatabaseManager) {
        let [name_width, value_width, node_width] = legend_column_widths(ui);
        ui.label(RichText::new("曲线").strong());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = LEGEND_GAP;
            legend_cell(ui, name_width, Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new("信号").strong()))
            });
            legend_cell(
                ui,
                value_width,
                Layout::right_to_left(Align::Center),
                |ui| ui.add(Label::new(RichText::new("当前值").strong())),
            );
            legend_cell(ui, node_width, Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new("节点").strong()))
            });
        });
        ui.separator();

        let dark = ui.visuals().dark_mode;
        let selection_fill = ui.visuals().selection.bg_fill;
        let ctrl = ui.input(|input| input.modifiers.ctrl);
        let shift = ui.input(|input| input.modifiers.shift);
        if ctrl && !self.picker.is_open() && ui.input(|input| input.key_pressed(egui::Key::A)) {
            self.selected.clear();
            self.selected.extend(0..self.series.len());
            self.legend_anchor = None;
            self.legend_drag = None;
        }

        let mut clicked: Option<usize> = None;
        let mut drag_started = None;
        let mut drag_stopped = false;
        let mut rows = Vec::new();
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, series) in self.series.iter().enumerate() {
                    let role = databases.message_role(Some(&series.message));
                    let fill = role_background(role, dark).unwrap_or(Color32::TRANSPARENT);
                    let value = match series.last_value {
                        Some(value) => format!("{} {}", format_g(value, 6), series.signal.unit)
                            .trim_end()
                            .to_string(),
                        None => "-".to_string(),
                    };
                    let node = series.message.sender_name();
                    let selected = self.selected.contains(&index);
                    let row = egui::Frame::NONE
                        .fill(if selected { selection_fill } else { fill })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = LEGEND_GAP;
                                legend_cell(
                                    ui,
                                    name_width,
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.add(
                                            Label::new(
                                                RichText::new(series.signal.name.as_str())
                                                    .color(series.color),
                                            )
                                            .truncate()
                                            .selectable(false)
                                            .sense(Sense::empty()),
                                        )
                                    },
                                );
                                legend_cell(
                                    ui,
                                    value_width,
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.add(
                                            Label::new(RichText::new(value.as_str()).monospace())
                                                .truncate()
                                                .selectable(false)
                                                .sense(Sense::empty()),
                                        )
                                    },
                                );
                                legend_cell(
                                    ui,
                                    node_width,
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.add(
                                            Label::new(node.as_str())
                                                .truncate()
                                                .selectable(false)
                                                .sense(Sense::empty()),
                                        )
                                    },
                                );
                            });
                        });
                    // 文字列不参与命中测试，整行统一响应点击与拖动。
                    let response = ui.interact(
                        row.response.rect,
                        egui::Id::unique(("graph_legend_row", index)),
                        Sense::click_and_drag(),
                    );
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
            if shift {
                let anchor = self.legend_anchor.unwrap_or(index);
                let base = if ctrl {
                    self.selected.clone()
                } else {
                    HashSet::new()
                };
                self.select_legend_range(anchor, index, &base);
            } else if ctrl {
                if !self.selected.remove(&index) {
                    self.selected.insert(index);
                }
                self.legend_anchor = Some(index);
            } else {
                self.selected.clear();
                self.selected.insert(index);
                self.legend_anchor = Some(index);
            }
        }

        if let Some(index) = drag_started {
            let (start, base) = if shift {
                (
                    self.legend_anchor.unwrap_or(index),
                    if ctrl {
                        self.selected.clone()
                    } else {
                        HashSet::new()
                    },
                )
            } else {
                (
                    index,
                    if ctrl {
                        self.selected.clone()
                    } else {
                        HashSet::new()
                    },
                )
            };
            self.legend_anchor = Some(start);
            self.legend_drag = Some(LegendDrag {
                start,
                current: index,
                base: base.clone(),
            });
            self.select_legend_range(start, index, &base);
        }

        if let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) {
            if let Some(drag) = self.legend_drag.as_ref() {
                if let Some(current) = legend_row_at(&rows, pointer) {
                    if current != drag.current {
                        let start = drag.start;
                        let base = drag.base.clone();
                        self.legend_drag.as_mut().unwrap().current = current;
                        self.select_legend_range(start, current, &base);
                    }
                }
            }
        }
        if drag_stopped || !ui.input(|input| input.pointer.any_down()) {
            self.legend_drag = None;
        }
    }

    fn plot(&mut self, ui: &mut Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        self.view = None;
        let painter = ui.painter_at(rect);
        let plot = Rect::from_min_max(
            rect.left_top() + Vec2::new(PAD_LEFT, PAD_TOP),
            rect.right_bottom() - Vec2::new(PAD_RIGHT, PAD_BOTTOM),
        );
        if rect.width() < 50.0
            || rect.height() < 50.0
            || plot.width() <= 0.0
            || plot.height() <= 0.0
        {
            painter.rect_filled(rect, 0.0, CANVAS_FILL);
            return;
        }
        self.view = Some(PlotView { rect, plot });
        // 只铺绘图区四周的留白：绘图区本身由 draw_grid 铺，整块再铺一遍等于白烧一整层像素。
        for band in [
            Rect::from_min_max(rect.left_top(), Pos2::new(rect.right(), plot.top())),
            Rect::from_min_max(Pos2::new(rect.left(), plot.bottom()), rect.right_bottom()),
            Rect::from_min_max(
                Pos2::new(rect.left(), plot.top()),
                Pos2::new(plot.left(), plot.bottom()),
            ),
            Rect::from_min_max(
                Pos2::new(plot.right(), plot.top()),
                Pos2::new(rect.right(), plot.bottom()),
            ),
        ] {
            painter.rect_filled(band, 0.0, CANVAS_FILL);
        }
        self.draw_plot(ui, &response, rect, plot);
    }

    fn time_range(&self) -> (f64, f64) {
        let t_end = self
            .series
            .iter()
            .filter_map(|series| series.points.back().map(|(stamp, _)| *stamp))
            .fold(0.0_f64, f64::max);
        ((t_end - WINDOWS[self.window_index].1).max(0.0), t_end)
    }

    fn draw_plot(&self, ui: &Ui, response: &Response, rect: Rect, plot: Rect) {
        let (t_start, t_end) = self.time_range();

        let ranges: Vec<Option<(f64, f64)>> = self
            .series
            .iter()
            .map(|series| window_range(series, t_start))
            .collect();

        let per_series = self.scale_mode == ScaleMode::Each;
        let (axis_min, axis_max, as_percent) = if per_series {
            (0.0, 1.0, true)
        } else {
            let mut low = f64::INFINITY;
            let mut high = f64::NEG_INFINITY;
            for range in ranges.iter().flatten() {
                low = low.min(range.0);
                high = high.max(range.1);
            }
            if low.is_finite() && high.is_finite() {
                (low, high, false)
            } else {
                (0.0, 1.0, false)
            }
        };

        let painter = ui.painter_at(rect);
        draw_grid(
            &painter, plot, t_start, t_end, axis_min, axis_max, as_percent,
        );

        let view = PlotView { rect, plot };
        let cursor = response
            .hover_pos()
            .and_then(|pos| cursor_time(&view, t_start, t_end, pos).map(|stamp| (pos.x, stamp)));

        let plot_painter = ui.painter_at(plot);
        let mut hints: Vec<TipRow> = Vec::new();
        for (series, range) in self.series.iter().zip(&ranges) {
            let Some((low, high)) = *range else {
                continue;
            };
            let (low, high) = if per_series {
                (low, high)
            } else {
                (axis_min, axis_max)
            };
            draw_series(&plot_painter, series, plot, t_start, t_end, low, high);
            let Some((_, cursor_t)) = cursor else {
                continue;
            };
            let Some((stamp, value)) = sample_at(series, cursor_t) else {
                continue;
            };
            if stamp < t_start {
                continue;
            }
            let center = Pos2::new(
                plot.left()
                    + ((stamp - t_start) / (t_end - t_start).max(1e-9)) as f32 * plot.width(),
                plot.bottom() - ((value - low) / (high - low).max(1e-9)) as f32 * plot.height(),
            );
            plot_painter.circle_filled(center, 3.0, series.color);
            plot_painter.circle_stroke(center, 3.0, Stroke::new(1.0, CURSOR_DOT_EDGE));
            hints.push(TipRow {
                color: series.color,
                name: series.signal.name.clone(),
                value: format_g(value, 6),
                unit: series.signal.unit.clone(),
            });
        }

        let Some((cursor_x, cursor_t)) = cursor else {
            return;
        };
        for shape in Shape::dashed_line(
            &[
                Pos2::new(cursor_x, plot.top()),
                Pos2::new(cursor_x, plot.bottom()),
            ],
            Stroke::new(1.0, CURSOR_LINE),
            2.0,
            2.0,
        ) {
            painter.add(shape);
        }
        draw_tooltip(&painter, rect, cursor_x, plot.top(), cursor_t, &hints);
    }

    fn open_picker(&mut self, databases: &DatabaseManager) {
        let messages: Vec<PickMessage> = databases
            .all_messages(false)
            .iter()
            .filter(|info| {
                databases
                    .database_for_message(info)
                    .map_or(true, |database| {
                        database.network.is_none()
                            || info.channel.as_ref().is_some_and(|channel| {
                                database
                                    .channel_map
                                    .iter()
                                    .any(|(mapped, _)| mapped == channel)
                            })
                    })
            })
            .map(|info| PickMessage {
                name: info.name.clone(),
                id_text: info.id_text(),
                frame_id: info.frame_id,
                is_extended: info.is_extended,
                chn: info.chn,
                channel: info.channel.clone(),
                database: databases
                    .database_for_message(info)
                    .map(|database| database.path.clone()),
                comment: info.comment.clone(),
                signals: info
                    .signals
                    .iter()
                    .map(|signal| PickSignal {
                        name: signal.name.clone(),
                        unit: signal.unit.clone(),
                        comment: signal.comment.clone(),
                    })
                    .collect(),
            })
            .collect();
        if messages.is_empty() {
            self.notice = Some("请先通过「数据库 -> 加载 DBC/ARXML」载入数据库".to_string());
            return;
        }
        self.picker = Picker::new(messages);
    }

    fn notice_window(&mut self, ui: &mut Ui) {
        let Some(text) = self.notice.clone() else {
            return;
        };
        let mut open = true;
        let mut closed = false;
        egui::Window::new("没有数据库")
            .open(&mut open)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                ui.label(text);
                if ui.button("确定").clicked() {
                    closed = true;
                }
            });
        if closed || !open {
            self.notice = None;
        }
    }
}

// ---------- 绘制辅助 ----------

/// 表头与数据行共用同一组列宽：默认按偏好比例展开，窄面板收敛到最小可读宽度。
fn legend_column_widths(ui: &Ui) -> [f32; 3] {
    let minimum = [MIN_NAME_WIDTH, MIN_VALUE_WIDTH, MIN_NODE_WIDTH];
    let preferred = [NAME_WIDTH, VALUE_WIDTH, NODE_WIDTH];
    let scroll = ui.spacing().scroll;
    let scrollbar_width = if scroll.floating {
        scroll.floating_allocated_width
    } else {
        scroll.bar_width + scroll.bar_inner_margin + scroll.bar_outer_margin
    };
    let available = (ui.available_width() - scrollbar_width - LEGEND_GAP * 2.0).max(0.0);
    let minimum_total: f32 = minimum.iter().sum();
    let preferred_total: f32 = preferred.iter().sum();
    if available <= minimum_total {
        let scale = available / minimum_total;
        return minimum.map(|width| width * scale);
    }
    if available >= preferred_total {
        let extra = available - preferred_total;
        return preferred.map(|width| width + extra * width / preferred_total);
    }
    let ratio = (available - minimum_total) / (preferred_total - minimum_total);
    std::array::from_fn(|index| minimum[index] + (preferred[index] - minimum[index]) * ratio)
}

fn legend_row_at(rows: &[(usize, Rect)], pointer: Pos2) -> Option<usize> {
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

/// 图例的定宽单元格：对齐方式由调用方给，默认的 `add_sized` 会把内容居中。
fn legend_cell<R>(ui: &mut Ui, width: f32, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> R {
    // 先按列宽占位再摆内容：allocate_ui_with_layout 只按内容最小矩形推进父光标，
    // 表头「信号」和数据行「StatusSig」内容宽度不同，列就会错开。
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::empty());
    let mut cell = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    add(&mut cell)
}

fn window_range(series: &Series, t_start: f64) -> Option<(f64, f64)> {
    if series.points.is_empty() {
        return None;
    }
    let start = series.points.partition_point(|(stamp, _)| *stamp < t_start);
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for &(_, value) in series.points.iter().skip(start) {
        low = low.min(value);
        high = high.max(value);
    }
    let (mut low, mut high) = if low.is_finite() && high.is_finite() {
        (low, high)
    } else {
        (0.0, 1.0)
    };
    if high - low < 1e-9 {
        low -= 1.0;
        high += 1.0;
    }
    let margin = (high - low) * 0.08;
    Some((low - margin, high + margin))
}

/// 指针位置换算成时间；绘图区之外一律不给读数，工具栏与图上 tooltip 共用这一处判定。
fn cursor_time(view: &PlotView, t_start: f64, t_end: f64, pos: Pos2) -> Option<f64> {
    if !view.rect.contains(pos) || pos.x < view.plot.left() || pos.x > view.plot.right() {
        return None;
    }
    let ratio = (pos.x - view.plot.left()) / view.plot.width();
    Some(t_start + ratio as f64 * (t_end - t_start).max(1e-9))
}

fn sample_at(series: &Series, stamp: f64) -> Option<(f64, f64)> {
    let index = series.points.partition_point(|(time, _)| *time <= stamp);
    if index > 0 {
        series.points.get(index - 1).copied()
    } else {
        series.points.front().copied()
    }
}

fn draw_grid(
    painter: &egui::Painter,
    plot: Rect,
    t_start: f64,
    t_end: f64,
    y_min: f64,
    y_max: f64,
    as_percent: bool,
) {
    let font = FontId::monospace(CANVAS_FONT_SIZE);
    painter.rect_filled(plot, 0.0, PLOT_FILL);
    painter.rect_stroke(plot, 0.0, Stroke::new(1.0, PLOT_BORDER), StrokeKind::Inside);
    for index in 0..=GRID_ROWS {
        let ratio = index as f32 / GRID_ROWS as f32;
        let y = plot.top() + plot.height() * ratio;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0, GRID_LINE),
        );
        let text = if as_percent {
            format!("{:.0}%", 100.0 - 100.0 * index as f64 / GRID_ROWS as f64)
        } else {
            format_g(y_max - (y_max - y_min) * index as f64 / GRID_ROWS as f64, 4)
        };
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            text,
            font.clone(),
            AXIS_TEXT,
        );
    }
    for index in 0..=GRID_COLS {
        let ratio = index as f32 / GRID_COLS as f32;
        let x = plot.left() + plot.width() * ratio;
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0, GRID_LINE),
        );
        let stamp = t_start + (t_end - t_start) * index as f64 / GRID_COLS as f64;
        painter.text(
            Pos2::new(x, plot.bottom() + 12.0),
            Align2::CENTER_TOP,
            format!("{stamp:.2}"),
            font.clone(),
            AXIS_TEXT,
        );
    }
}

fn draw_series(
    painter: &egui::Painter,
    series: &Series,
    plot: Rect,
    t_start: f64,
    t_end: f64,
    y_min: f64,
    y_max: f64,
) {
    let span_t = (t_end - t_start).max(1e-9);
    let span_y = (y_max - y_min).max(1e-9);
    let start = series.points.partition_point(|(stamp, _)| *stamp < t_start);

    // 按 x 像素分桶，每列只留最后一个采样；点是按时间有序的，x 单调，尾部覆盖即可。
    let mut points: Vec<Pos2> = Vec::new();
    let mut column: Option<i32> = None;
    let mut column_y = 0.0_f32;
    for &(stamp, value) in series.points.iter().skip(start) {
        let x = plot.left() + ((stamp - t_start) / span_t) as f32 * plot.width();
        let y = plot.bottom() - ((value - y_min) / span_y) as f32 * plot.height();
        let cell = x.floor() as i32;
        if column == Some(cell) {
            column_y = y;
            continue;
        }
        if let Some(previous) = column {
            // 阶梯线：CAN 信号是离散采样，两点之间保持上一个值。
            points.push(Pos2::new(previous as f32, column_y));
            points.push(Pos2::new(cell as f32, column_y));
            points.push(Pos2::new(cell as f32, y));
        }
        column = Some(cell);
        column_y = y;
    }
    if let Some(previous) = column {
        let point = Pos2::new(previous as f32, column_y);
        if points.last() != Some(&point) {
            points.push(point);
        }
    }
    if points.len() < 2 {
        return;
    }
    painter.add(Shape::line(points, Stroke::new(SERIES_WIDTH, series.color)));
}

/// 悬浮框里的一行：名称、读数、单位分列摆放，读数列右对齐。
struct TipRow {
    color: Color32,
    name: String,
    value: String,
    unit: String,
}

fn draw_tooltip(
    painter: &egui::Painter,
    rect: Rect,
    cursor_x: f32,
    top: f32,
    stamp: f64,
    hints: &[TipRow],
) {
    let font = FontId::monospace(CANVAS_FONT_SIZE);
    let text_width = |text: &str| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    let time_text = format!("t = {stamp:.3} s");
    let name_width = hints
        .iter()
        .map(|row| text_width(&row.name))
        .fold(0.0_f32, f32::max);
    let value_width = hints
        .iter()
        .map(|row| text_width(&row.value))
        .fold(0.0_f32, f32::max);
    let unit_width = hints
        .iter()
        .map(|row| text_width(&row.unit))
        .fold(0.0_f32, f32::max);
    let columns_width = name_width + TIP_COLUMN_GAP + value_width + TIP_COLUMN_GAP + unit_width;
    let width = text_width(&time_text).max(columns_width) + 16.0;
    let height = TIP_LINE_HEIGHT * (hints.len() + 1) as f32 + 8.0;
    let mut x = cursor_x + 14.0;
    if x + width > rect.right() - 6.0 {
        x = cursor_x - 14.0 - width;
    }
    let y = top + 8.0;
    let tip = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, height));
    painter.rect_filled(tip, 0.0, TIP_FILL);
    painter.rect_stroke(tip, 0.0, Stroke::new(1.0, TIP_BORDER), StrokeKind::Inside);
    painter.text(
        Pos2::new(x + 8.0, y + 4.0),
        Align2::LEFT_TOP,
        time_text,
        font.clone(),
        TIP_TIME,
    );
    let value_right = x + 8.0 + name_width + TIP_COLUMN_GAP + value_width;
    for (index, row) in hints.iter().enumerate() {
        let line_y = y + 4.0 + TIP_LINE_HEIGHT * (index + 1) as f32;
        painter.text(
            Pos2::new(x + 8.0, line_y),
            Align2::LEFT_TOP,
            row.name.as_str(),
            font.clone(),
            row.color,
        );
        painter.text(
            Pos2::new(value_right, line_y),
            Align2::RIGHT_TOP,
            row.value.as_str(),
            font.clone(),
            row.color,
        );
        painter.text(
            Pos2::new(value_right + TIP_COLUMN_GAP, line_y),
            Align2::LEFT_TOP,
            row.unit.as_str(),
            font.clone(),
            row.color,
        );
    }
}

pub(super) fn role_background(role: &str, dark: bool) -> Option<Color32> {
    match (role, dark) {
        ("simulated", true) => Some(Color32::from_rgb(0x1e, 0x4d, 0x2b)),
        ("simulated", false) => Some(Color32::from_rgb(0xc8, 0xe6, 0xc9)),
        ("monitored", true) => Some(Color32::from_rgb(0x5a, 0x4a, 0x12)),
        ("monitored", false) => Some(Color32::from_rgb(0xff, 0xf3, 0xbf)),
        _ => None,
    }
}

fn parse_color(text: &str) -> Option<Color32> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(red, green, blue))
}

fn color_hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

/// 对齐 Python 的 `{value:g}`：按有效数字输出，指数太大或太小时才用科学计数。
pub(super) fn format_g(value: f64, precision: usize) -> String {
    if !value.is_finite() {
        return "NaN".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let precision = precision.max(1);
    let magnitude = value.abs().log10().floor() as i32;
    if magnitude < -4 || magnitude >= precision as i32 {
        let mantissa = value / 10f64.powi(magnitude);
        return format!("{:.*}e{:+03}", precision - 1, mantissa, magnitude);
    }
    let decimals = (precision as i32 - 1 - magnitude).max(0) as usize;
    let text = format!("{value:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use busspy_core::database::{CanDatabase, DatabaseSnapshot};
    use busspy_core::dbc::{ByteOrder, DbcMessage, DbcSignal};

    fn database_with_signal(path: &str, frame_id: u32) -> (CanDatabase, MessageInfo, SignalInfo) {
        let signal = DbcSignal {
            name: "Signal".to_string(),
            short_name: "Signal".to_string(),
            start: 0,
            length: 8,
            byte_order: ByteOrder::LittleEndian,
            is_signed: false,
            is_float: false,
            scale: 1.0,
            offset: 0.0,
            unit: None,
            minimum: None,
            maximum: None,
            comment: None,
            choices: Vec::new(),
            raw_initial: None,
            initial: None,
            is_multiplexer: false,
            multiplexer_ids: None,
            multiplexer_signal: None,
            receivers: Vec::new(),
        };
        let message = DbcMessage {
            name: format!("Message{frame_id:X}"),
            short_name: format!("Message{frame_id:X}"),
            frame_id,
            is_extended: false,
            is_fd: true,
            length: 8,
            cycle_time: None,
            senders: Vec::new(),
            comment: None,
            signals: vec![signal],
            unused_bit_pattern: 0,
        };
        let mut database = CanDatabase::new(path, 0);
        assert!(database.load_snapshot(DatabaseSnapshot {
            kind: "dbc".to_string(),
            messages: vec![message],
            warnings: Vec::new(),
            network: None,
            buses: Vec::new(),
        }));
        let info = database.messages()[0].clone();
        let signal = info.signals[0].clone();
        (database, info, signal)
    }

    #[test]
    fn removing_database_prunes_only_its_series() {
        let (first, first_info, first_signal) = database_with_signal("first.dbc", 0x120);
        let (second, second_info, second_signal) = database_with_signal("second.dbc", 0x121);
        let mut databases = DatabaseManager::new();
        databases.add_loaded(first);
        databases.add_loaded(second);
        let mut page = GraphPage::new();
        assert!(page.add_series(&first_info, &first_signal));
        assert!(page.add_series(&second_info, &second_signal));
        page.selected.insert(0);
        page.t0_us = Some(1_000);

        databases.remove("first.dbc");
        page.retain_databases(&databases);

        assert_eq!(page.series.len(), 1);
        assert_eq!(page.series[0].message.name, second_info.name);
        assert!(page.selected.is_empty());
        assert_eq!(page.watch.len(), 1);
        assert!(page.watch.contains_key(&(0, 0x121, false)));
        assert_eq!(page.t0_us, Some(1_000));
    }

    #[test]
    fn clearing_databases_clears_series_watch_and_timeline() {
        let (database, info, signal) = database_with_signal("only.dbc", 0x120);
        let mut databases = DatabaseManager::new();
        databases.add_loaded(database);
        let mut page = GraphPage::new();
        assert!(page.add_series(&info, &signal));
        page.selected.insert(0);
        page.t0_us = Some(1_000);
        page.backfilled_until.insert((0, 0x120, false), 2_000);
        page.backfill_pending = true;
        page.inbox.lock().unwrap().frames.push(Frame::default());

        databases.clear();
        page.retain_databases(&databases);

        assert!(page.series.is_empty());
        assert!(page.watch.is_empty());
        assert!(page.selected.is_empty());
        assert_eq!(page.t0_us, None);
        assert!(page.backfilled_until.is_empty());
        assert!(!page.backfill_pending);
        let inbox = page.inbox.lock().unwrap();
        assert!(inbox.keys.is_empty());
        assert!(inbox.frames.is_empty());
    }

    #[test]
    fn replay_timestamp_rollback_clears_backfill_cutoff() {
        let key = (0, 0x120, false);
        let mut page = GraphPage::new();
        page.watch.insert(key, Vec::new());
        page.t0_us = Some(1_000);
        page.backfilled_until.insert(key, 2_000);
        let databases = DatabaseManager::new();
        let mut overrides = Overrides::default();
        let frame = Frame {
            chn: key.0,
            can_id: key.1,
            ide: key.2,
            ts_us: 1_500,
            ..Frame::default()
        };
        page.ingest_frame(&frame, &databases, &mut overrides, false);
        assert!(!page.backfilled_until.contains_key(&key));

        page.backfilled_until.insert(key, 2_000);
        let duplicate = Frame {
            ts_us: 2_000,
            ..frame
        };
        page.ingest_frame(&duplicate, &databases, &mut overrides, false);
        assert_eq!(page.backfilled_until.get(&key), Some(&2_000));
    }
}
