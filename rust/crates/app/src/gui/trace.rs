//! Trace 页 —— 仿 CANoe 的核心窗口。
//!
//! 固定模式按（通道, ID, 扩展位）聚合，行数等于总线上的唯一报文数，不随时间
//! 增长；滚动模式把新帧追加到底，最多留 5000 行。信号解码是惰性的：只解展开
//! 的那几行，全量解码在高负载下会吃掉大量 CPU。

use std::collections::{HashMap, HashSet, VecDeque};

use busspy_core::bstp::{self, Frame};
use busspy_core::database::{DatabaseManager, MessageInfo};
use busspy_core::device::Device;
use busspy_core::tracebuf::{Aggregate, Key, TraceBuffer};
use egui::{
    Align, Align2, Button, Color32, Label, Layout, Rect, Response, RichText, ScrollArea, Sense,
    Shape, TextEdit, Ui, UiBuilder, Vec2,
};
use serde_json::{json, Value};

use super::graph::{format_g, role_background};
use super::signal::{Edit, Overrides};

const MAX_SCROLL_ROWS: usize = 5000;
/// 单次刷新最多追加的滚动行数，剩下的下一轮再来。
const SCROLL_DRAIN: usize = 2000;
const ROW_HEIGHT: f32 = 18.0;
const ARROW_WIDTH: f32 = 22.0;
/// 展开后数据库里查不到这条帧的定义时，给用户一个明确的交代。
const NO_DATABASE_MATCH: &str = "（无数据库匹配）";
// 前景色与 Python 版的 tag_configure 保持一致，否则和数据库树、信号页对不上。
const TX_COLOR: Color32 = Color32::from_rgb(0x1f, 0x8f, 0xff);
const ERR_COLOR: Color32 = Color32::from_rgb(0xe7, 0x4c, 0x3c);
const SIGNAL_COLOR: Color32 = Color32::from_rgb(0x7a, 0x86, 0x99);

struct Column {
    title: &'static str,
    width: f32,
    monospace: bool,
    /// 报文名与数据列左对齐，其余居中，与 Python 版的 column anchor 一致。
    left: bool,
}

/// 数据列不设宽度，吃掉剩余空间。
const COLUMNS: [Column; 10] = [
    Column {
        title: "时间",
        width: 100.0,
        monospace: true,
        left: false,
    },
    Column {
        title: "通道",
        width: 150.0,
        monospace: false,
        left: false,
    },
    Column {
        title: "方向",
        width: 60.0,
        monospace: false,
        left: false,
    },
    Column {
        title: "ID",
        width: 86.0,
        monospace: true,
        left: false,
    },
    Column {
        title: "报文名",
        width: 180.0,
        monospace: false,
        left: true,
    },
    Column {
        title: "节点",
        width: 90.0,
        monospace: false,
        left: false,
    },
    Column {
        title: "长度",
        width: 60.0,
        monospace: true,
        left: false,
    },
    Column {
        title: "类型",
        width: 100.0,
        monospace: false,
        left: false,
    },
    Column {
        title: "周期ms Rx/Tx",
        width: 96.0,
        monospace: true,
        left: false,
    },
    Column {
        title: "计数",
        width: 70.0,
        monospace: true,
        left: false,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fixed,
    Scroll,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DirFilter {
    All,
    Rx,
    Tx,
}

impl DirFilter {
    fn key(self) -> &'static str {
        match self {
            DirFilter::All => "ALL",
            DirFilter::Rx => "RX",
            DirFilter::Tx => "TX",
        }
    }

    fn from_key(text: &str) -> Self {
        match text {
            "RX" => DirFilter::Rx,
            "TX" => DirFilter::Tx,
            _ => DirFilter::All,
        }
    }
}

/// 导出格式由工具栏按钮决定，弹保存对话框、写文件都归主会话。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Csv,
    Blf,
    Asc,
}

/// 通道列右键菜单里能做的事；真正下发命令归主会话。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChannelAction {
    BusOn(u8),
    BusOff(u8),
    Reset(u8),
    ResetBaseline,
    Configure(u8),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterKind {
    Direction,
    Id,
    Name,
}

/// 表头点出来的过滤小窗：Python 版是点表头弹菜单 / 输入框。
struct FilterDialog {
    kind: FilterKind,
    text: String,
    focused: bool,
}

/// 选中态要跨帧稳定：固定模式靠聚合键不行（行会整条替换），滚动模式靠下标更不行
/// （头部会被裁掉），所以两种模式都发一个自增的稳定编号。
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum RowId {
    Frame(u64),
    Signal(u64, usize),
}

struct Row {
    row_id: u64,
    key: Key,
    time: String,
    chn: String,
    dir: &'static str,
    id: String,
    name: String,
    node: String,
    len: usize,
    kind: String,
    period: String,
    count: u64,
    data: String,
    frame: Frame,
    has_signals: bool,
    role: &'static str,
}

enum Item<'a> {
    Frame(&'a Row, bool),
    Signal {
        parent: u64,
        index: usize,
        name: String,
        value: String,
        raw: Option<f64>,
    },
}

/// 展开信号行的改值编辑态：双击值列进入，回车提交、Esc / 失焦放弃。
struct SignalEditor {
    parent: u64,
    index: usize,
    text: String,
    focused: bool,
}

#[derive(Default)]
pub struct TracePage {
    mode: Mode,
    autoscroll: bool,
    filter_id: String,
    filter_name: String,
    dir_filter: DirFilter,
    rows: Vec<Row>,
    index: HashMap<Key, usize>,
    scroll: VecDeque<Row>,
    expanded: HashSet<Key>,
    visible: bool,
    info: String,
    next_id: u64,
    selected: HashSet<RowId>,
    filter_dialog: Option<FilterDialog>,
    export_request: Option<ExportKind>,
    editor: Option<SignalEditor>,
}

impl Default for Mode {
    fn default() -> Self {
        Mode::Fixed
    }
}

impl Default for DirFilter {
    fn default() -> Self {
        DirFilter::All
    }
}

impl TracePage {
    pub fn new() -> Self {
        Self {
            autoscroll: true,
            ..Self::default()
        }
    }

    /// 工具栏按钮只记请求；主会话在 mod.rs 里接线，真正导出时取走。
    pub fn take_export_request(&mut self) -> Option<ExportKind> {
        self.export_request.take()
    }

    pub fn set_visible(
        &mut self,
        visible: bool,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
    ) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.rebuild(buffer, databases);
    }

    pub fn rebuild(&mut self, buffer: &TraceBuffer, databases: &DatabaseManager) {
        self.rows.clear();
        self.index.clear();
        self.scroll.clear();
        self.expanded.clear();
        // 行都没了，留着旧选中态只会在下一次点选时突然冒出来。
        self.selected.clear();
        self.editor = None;
        if !self.visible {
            buffer.set_pending_enabled(false);
            return;
        }
        match self.mode {
            Mode::Fixed => {
                buffer.set_pending_enabled(false);
                for aggregate in buffer.aggregates() {
                    self.upsert_fixed(&aggregate, databases);
                }
            }
            Mode::Scroll => {
                // 快照与后续增量要在同一把锁里分界，重建期间到来的帧留给下次刷新。
                let frames = buffer.snapshot_for_scroll();
                let mut matched: Vec<&Frame> = Vec::new();
                for frame in frames.iter().rev() {
                    if self.passes(frame, lookup(databases, frame), None) {
                        matched.push(frame);
                        if matched.len() == MAX_SCROLL_ROWS {
                            break;
                        }
                    }
                }
                for frame in matched.into_iter().rev() {
                    let row_id = self.next_row_id();
                    let row = build_row(frame, lookup(databases, frame), None, databases, row_id);
                    self.scroll.push_back(row);
                }
            }
        }
    }

    pub fn refresh(
        &mut self,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        device: Option<&Device>,
    ) {
        if !self.visible {
            return;
        }
        match self.mode {
            Mode::Fixed => {
                for aggregate in buffer.drain_dirty() {
                    self.upsert_fixed(&aggregate, databases);
                }
            }
            Mode::Scroll => {
                for frame in buffer.drain_pending(SCROLL_DRAIN) {
                    let info = lookup(databases, &frame);
                    if self.passes(&frame, info, None) {
                        let row_id = self.next_row_id();
                        let row = build_row(&frame, info, None, databases, row_id);
                        self.scroll.push_back(row);
                    }
                }
                let overflow = self.scroll.len().saturating_sub(MAX_SCROLL_ROWS);
                if overflow > 0 {
                    self.scroll.drain(..overflow);
                }
            }
        }
        self.info = info_text(buffer, device);
    }

    pub fn to_config(&self) -> Value {
        json!({
            "mode": match self.mode {
                Mode::Fixed => "fixed",
                Mode::Scroll => "scroll",
            },
            "filter_id": self.filter_id,
            "filter_name": self.filter_name,
            "filter_dir": self.dir_filter.key(),
            "autoscroll": self.autoscroll,
        })
    }

    pub fn from_config(
        &mut self,
        value: &Value,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
    ) {
        let Some(object) = value.as_object() else {
            return;
        };
        if let Some(mode) = object.get("mode").and_then(Value::as_str) {
            self.mode = if mode == "scroll" {
                Mode::Scroll
            } else {
                Mode::Fixed
            };
        }
        if let Some(text) = object.get("filter_id").and_then(Value::as_str) {
            self.filter_id = text.to_string();
        }
        if let Some(text) = object.get("filter_name").and_then(Value::as_str) {
            self.filter_name = text.to_string();
        }
        if let Some(text) = object.get("filter_dir").and_then(Value::as_str) {
            self.dir_filter = DirFilter::from_key(text);
        }
        if let Some(flag) = object.get("autoscroll").and_then(Value::as_bool) {
            self.autoscroll = flag;
        }
        self.rebuild(buffer, databases);
    }

    // ---------- 行维护 ----------

    fn next_row_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn passes(
        &self,
        frame: &Frame,
        info: Option<&MessageInfo>,
        aggregate: Option<&Aggregate>,
    ) -> bool {
        let text = self.filter_id.trim();
        if !text.is_empty() {
            let wanted = u32::from_str_radix(text.trim_start_matches("0x"), 16).ok();
            if wanted.is_some_and(|wanted| frame.can_id != wanted) {
                return false;
            }
        }
        let wanted_name = self.filter_name.trim().to_lowercase();
        if !wanted_name.is_empty() {
            let name = info.map(|info| info.name.as_str()).unwrap_or("");
            let haystack = format!("{name} {}", frame.id_text()).to_lowercase();
            if !haystack.contains(&wanted_name) {
                return false;
            }
        }
        let (tx_count, rx_count) = match aggregate {
            Some(aggregate) => (aggregate.tx_count, aggregate.rx_count),
            None if frame.tx => (1, 0),
            None => (0, 1),
        };
        match self.dir_filter {
            DirFilter::Tx => tx_count > 0,
            DirFilter::Rx => rx_count > 0,
            DirFilter::All => true,
        }
    }

    fn upsert_fixed(&mut self, aggregate: &Aggregate, databases: &DatabaseManager) {
        let Some(frame) = &aggregate.last else {
            return;
        };
        let info = lookup(databases, frame);
        if !self.passes(frame, info, Some(aggregate)) {
            return;
        }
        let key = (aggregate.chn, aggregate.can_id, aggregate.ide);
        let existing = self.index.get(&key).copied();
        // 固定模式只改值、不删不插，行的编号也得跟着原行走，否则选中态每帧都丢。
        let row_id = match existing {
            Some(position) => self.rows[position].row_id,
            None => self.next_row_id(),
        };
        let row = build_row(frame, info, Some(aggregate), databases, row_id);
        match existing {
            // 只改值、不删不插，刷新成本才与总线负载无关。
            Some(position) => self.rows[position] = row,
            None => {
                self.index.insert(key, self.rows.len());
                self.rows.push(row);
            }
        }
    }

    fn display_items(
        &self,
        databases: &DatabaseManager,
        overrides: &mut Overrides,
    ) -> Vec<Item<'_>> {
        match self.mode {
            Mode::Fixed => {
                let mut items = Vec::with_capacity(self.rows.len());
                for row in &self.rows {
                    let expanded = self.expanded.contains(&row.key);
                    items.push(Item::Frame(row, expanded));
                    if !expanded {
                        continue;
                    }
                    match decode_signals(databases, overrides, &row.frame) {
                        Some(signals) => {
                            for (index, (name, value, raw)) in signals.into_iter().enumerate() {
                                items.push(Item::Signal {
                                    parent: row.row_id,
                                    index,
                                    name,
                                    value,
                                    raw,
                                });
                            }
                        }
                        None => items.push(Item::Signal {
                            parent: row.row_id,
                            index: 0,
                            name: NO_DATABASE_MATCH.to_string(),
                            value: String::new(),
                            raw: None,
                        }),
                    }
                }
                items
            }
            Mode::Scroll => self
                .scroll
                .iter()
                .map(|row| Item::Frame(row, false))
                .collect(),
        }
    }

    // ---------- 界面 ----------

    /// 返回本帧提交出来的信号改值；通道右键菜单里的动作塞进 `channel_actions`，
    /// 真正下发命令归主会话。
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        buffer: &TraceBuffer,
        databases: &DatabaseManager,
        overrides: &mut Overrides,
        channel_actions: &mut Vec<ChannelAction>,
    ) -> Option<Edit> {
        self.toolbar(ui, buffer, databases);
        ui.separator();
        let mut out = TableOutput::default();
        // 编辑态要跟着信号行一起画，但 display_items 借用了 self，只能先摘出来再放回去。
        let mut editor = self.editor.take();
        {
            let items = self.display_items(databases, overrides);
            self.table(ui, &items, &mut editor, &mut out);
        }
        for key in out.toggles {
            if !self.expanded.remove(&key) {
                self.expanded.insert(key);
            }
        }
        let ctrl = ui.input(|input| input.modifiers.ctrl);
        for id in out.clicks {
            if ctrl {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
            } else {
                self.selected.clear();
                self.selected.insert(id);
            }
        }
        if let Some(kind) = out.want_filter {
            let text = match kind {
                FilterKind::Direction => String::new(),
                FilterKind::Id => self.filter_id.clone(),
                FilterKind::Name => self.filter_name.clone(),
            };
            self.filter_dialog = Some(FilterDialog {
                kind,
                text,
                focused: false,
            });
        }
        let committed = out.commit.is_some();
        let edit = out
            .commit
            .take()
            .and_then(|(parent, index, text)| self.resolve_edit(databases, parent, index, text));
        if committed || out.cancel {
            editor = None;
        }
        self.editor = editor;
        self.filter_window(ui, buffer, databases);
        channel_actions.append(&mut out.channel_actions);
        edit
    }

    /// 把（父行编号, 信号下标, 文本）还原成主会话要用的改值请求。
    fn resolve_edit(
        &self,
        databases: &DatabaseManager,
        parent: u64,
        index: usize,
        text: String,
    ) -> Option<Edit> {
        let row = self.rows.iter().find(|row| row.row_id == parent)?;
        let info = lookup(databases, &row.frame)?;
        let signal = info.signals.get(index)?.clone();
        Some(Edit {
            message: info.clone(),
            signal,
            frame: row.frame.clone(),
            text,
        })
    }

    fn toolbar(&mut self, ui: &mut Ui, buffer: &TraceBuffer, databases: &DatabaseManager) {
        ui.horizontal_wrapped(|ui| {
            // 工具栏紧贴左侧数据库面板的分隔线，留一点空隙。
            ui.add_space(8.0);
            ui.label("模式");
            if ui
                .selectable_label(self.mode == Mode::Fixed, "固定(聚合)")
                .clicked()
            {
                self.mode = Mode::Fixed;
                self.rebuild(buffer, databases);
            }
            if ui
                .selectable_label(self.mode == Mode::Scroll, "滚动")
                .clicked()
            {
                self.mode = Mode::Scroll;
                self.rebuild(buffer, databases);
            }
            ui.add_space(8.0);
            ui.checkbox(&mut self.autoscroll, "自动滚动");
            ui.add_space(8.0);
            ui.menu_button("导出…", |ui| {
                if ui.button("导出为 CSV…").clicked() {
                    self.export_request = Some(ExportKind::Csv);
                    ui.close();
                }
                if ui.button("导出为 BLF…").clicked() {
                    self.export_request = Some(ExportKind::Blf);
                    ui.close();
                }
                if ui.button("导出为 ASC…").clicked() {
                    self.export_request = Some(ExportKind::Asc);
                    ui.close();
                }
            });
            ui.add_space(8.0);
            ui.label(&self.info);
        });
    }

    /// 表头始终带一个下拉标记，当前过滤条件紧跟其后；Python 版用的是 `▾`，
    /// 但自带字体和 CJK 兜底字体都没有这个码位（会显示成方块），所以换成 `▼`。
    fn heading(&self, index: usize) -> String {
        let title = COLUMNS[index].title;
        match filter_kind(index) {
            Some(FilterKind::Direction) => match self.dir_filter {
                DirFilter::All => format!("{title}▼"),
                filter => format!("{title}▼ [{}]", filter.key()),
            },
            Some(FilterKind::Id) if !self.filter_id.trim().is_empty() => format!("{title}▼ *"),
            Some(FilterKind::Name) if !self.filter_name.trim().is_empty() => format!("{title}▼ *"),
            Some(_) => format!("{title}▼"),
            None => title.to_string(),
        }
    }

    fn filter_window(&mut self, ui: &mut Ui, buffer: &TraceBuffer, databases: &DatabaseManager) {
        let Some(mut dialog) = self.filter_dialog.take() else {
            return;
        };
        let kind = dialog.kind;
        let current = self.dir_filter;
        let title = match kind {
            FilterKind::Direction => "过滤方向",
            FilterKind::Id => "过滤 ID",
            FilterKind::Name => "过滤报文名",
        };
        let mut open = true;
        let mut apply = false;
        let mut clear = false;
        let mut chosen: Option<DirFilter> = None;
        egui::Window::new(title)
            .id(egui::Id::unique("trace_filter"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ui.ctx(), |ui| {
                if kind == FilterKind::Direction {
                    ui.horizontal(|ui| {
                        for filter in [DirFilter::All, DirFilter::Tx, DirFilter::Rx] {
                            if ui
                                .selectable_label(current == filter, filter.key())
                                .clicked()
                            {
                                chosen = Some(filter);
                            }
                        }
                    });
                    return;
                }
                ui.label(match kind {
                    FilterKind::Id => "输入十六进制 ID（空=全部）",
                    _ => "输入报文名包含的文本（空=全部）",
                });
                let response = ui.add(TextEdit::singleline(&mut dialog.text).desired_width(240.0));
                if !dialog.focused {
                    response.request_focus();
                    dialog.focused = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("应用").clicked() {
                        apply = true;
                    }
                    if ui.button("清除").clicked() {
                        clear = true;
                    }
                });
            });

        if let Some(filter) = chosen {
            self.dir_filter = filter;
            self.rebuild(buffer, databases);
            return;
        }
        if apply || clear {
            let value = if clear {
                String::new()
            } else {
                dialog.text.trim().to_string()
            };
            match kind {
                FilterKind::Id => self.filter_id = value,
                FilterKind::Name => self.filter_name = value,
                FilterKind::Direction => {}
            }
            self.rebuild(buffer, databases);
            return;
        }
        if open {
            self.filter_dialog = Some(dialog);
        }
    }

    fn table(
        &self,
        ui: &mut Ui,
        items: &[Item<'_>],
        editor: &mut Option<SignalEditor>,
        out: &mut TableOutput,
    ) {
        let fixed_width = ARROW_WIDTH + COLUMNS.iter().map(|column| column.width).sum::<f32>();
        let data_width = (ui.available_width() - fixed_width).max(120.0);
        let row_width = fixed_width + data_width;
        let dark = ui.visuals().dark_mode;
        let selection_fill = ui.visuals().selection.bg_fill;
        let header_fill = ui.visuals().faint_bg_color;

        egui::Frame::NONE.fill(header_fill).show(ui, |ui| {
            ui.horizontal(|ui| {
                // 列宽是精确值，单元格之间不能再有间隔，否则表头和行会错位。
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_sized([ARROW_WIDTH, ROW_HEIGHT], Label::new(""));
                for (index, column) in COLUMNS.iter().enumerate() {
                    let rich = RichText::new(self.heading(index)).strong();
                    match filter_kind(index) {
                        Some(kind) => {
                            let response = ui.add_sized(
                                [column.width, ROW_HEIGHT],
                                Button::new(rich).frame(false).truncate(),
                            );
                            if response.clicked() {
                                out.want_filter = Some(kind);
                            }
                            response.on_hover_text("点击过滤");
                        }
                        None => {
                            ui.add_sized([column.width, ROW_HEIGHT], Label::new(rich).truncate());
                        }
                    }
                }
                ui.add_sized(
                    [data_width, ROW_HEIGHT],
                    Label::new(RichText::new("数据").strong()),
                );
            });
        });
        ui.separator();

        let mut area = ScrollArea::vertical().auto_shrink([false, false]);
        if self.autoscroll && self.mode == Mode::Scroll {
            area = area.stick_to_bottom(true);
        }
        area.show_rows(ui, ROW_HEIGHT, items.len(), |ui, range| {
            for item in &items[range] {
                match item {
                    Item::Frame(row, expanded) => {
                        let id = RowId::Frame(row.row_id);
                        let fill = if self.selected.contains(&id) {
                            selection_fill
                        } else {
                            role_background(row.role, dark).unwrap_or(Color32::TRANSPARENT)
                        };
                        let color = if row.frame.err {
                            Some(ERR_COLOR)
                        } else if row.frame.tx {
                            Some(TX_COLOR)
                        } else {
                            None
                        };
                        let (rect, response) = ui
                            .allocate_exact_size(Vec2::new(row_width, ROW_HEIGHT), Sense::click());
                        ui.painter().rect_filled(rect, 0.0, fill);
                        let mut arrow_clicked = false;
                        let mut channel_clicked = false;
                        let mut cell_clicked = false;
                        // 通道列单独接右键；编号要在外层算，子作用域的 id 未必跨帧稳定。
                        let channel_id = ui.make_persistent_id(("trace-chn", row.row_id));
                        let channel = row.frame.chn;
                        ui.scope_builder(
                            UiBuilder::new()
                                .max_rect(rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                if row.has_signals {
                                    if arrow(ui, *expanded).clicked() {
                                        out.toggles.push(row.key);
                                        arrow_clicked = true;
                                    }
                                } else {
                                    ui.allocate_exact_size(
                                        Vec2::new(ARROW_WIDTH, ROW_HEIGHT),
                                        Sense::hover(),
                                    );
                                }
                                let len_text = row.len.to_string();
                                let count_text = row.count.to_string();
                                for (index, column) in COLUMNS.iter().enumerate() {
                                    let text = match index {
                                        0 => row.time.as_str(),
                                        1 => row.chn.as_str(),
                                        2 => row.dir,
                                        3 => row.id.as_str(),
                                        4 => row.name.as_str(),
                                        5 => row.node.as_str(),
                                        6 => len_text.as_str(),
                                        7 => row.kind.as_str(),
                                        8 => row.period.as_str(),
                                        _ => count_text.as_str(),
                                    };
                                    if index != 1 {
                                        cell_clicked |= cell(
                                            ui,
                                            column.width,
                                            text,
                                            column.monospace,
                                            column.left,
                                            color,
                                        )
                                        .clicked();
                                        continue;
                                    }
                                    let position = ui.next_widget_position();
                                    cell(
                                        ui,
                                        column.width,
                                        text,
                                        column.monospace,
                                        column.left,
                                        color,
                                    );
                                    let rect = Rect::from_min_size(
                                        position,
                                        Vec2::new(column.width, ROW_HEIGHT),
                                    );
                                    let response = ui.interact(rect, channel_id, Sense::click());
                                    if response.clicked() {
                                        channel_clicked = true;
                                    }
                                    response.context_menu(|ui| {
                                        if ui.button("复制通道").clicked() {
                                            ui.ctx().copy_text(row.chn.clone());
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("开启通道").clicked() {
                                            out.channel_actions.push(ChannelAction::BusOn(channel));
                                            ui.close();
                                        }
                                        if ui.button("关闭通道").clicked() {
                                            out.channel_actions
                                                .push(ChannelAction::BusOff(channel));
                                            ui.close();
                                        }
                                        ui.separator();
                                        if ui.button("复位 CAN 通道").clicked() {
                                            out.channel_actions.push(ChannelAction::Reset(channel));
                                            ui.close();
                                        }
                                        if ui.button("恢复测试基线…").clicked() {
                                            out.channel_actions.push(ChannelAction::ResetBaseline);
                                            ui.close();
                                        }
                                        if ui.button("CAN-FD / TDC 配置…").clicked() {
                                            out.channel_actions
                                                .push(ChannelAction::Configure(channel));
                                            ui.close();
                                        }
                                    });
                                }
                                cell_clicked |=
                                    cell(ui, data_width, &row.data, true, true, color).clicked();
                            },
                        );
                        if (response.clicked() || channel_clicked || cell_clicked) && !arrow_clicked
                        {
                            out.clicks.push(id);
                        }
                    }
                    Item::Signal {
                        parent,
                        index,
                        name,
                        value,
                        raw,
                    } => {
                        let id = RowId::Signal(*parent, *index);
                        let fill = if self.selected.contains(&id) {
                            selection_fill
                        } else {
                            Color32::TRANSPARENT
                        };
                        let (rect, response) = ui
                            .allocate_exact_size(Vec2::new(row_width, ROW_HEIGHT), Sense::click());
                        ui.painter().rect_filled(rect, 0.0, fill);
                        let mut value_clicked = false;
                        let mut cell_clicked = false;
                        let editing = editor
                            .as_ref()
                            .is_some_and(|state| state.parent == *parent && state.index == *index);
                        ui.scope_builder(
                            UiBuilder::new()
                                .max_rect(rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                ui.allocate_exact_size(
                                    Vec2::new(ARROW_WIDTH, ROW_HEIGHT),
                                    Sense::hover(),
                                );
                                let blank = COLUMNS[0].width
                                    + COLUMNS[1].width
                                    + COLUMNS[2].width
                                    + COLUMNS[3].width;
                                ui.allocate_exact_size(
                                    Vec2::new(blank, ROW_HEIGHT),
                                    Sense::hover(),
                                );
                                cell_clicked |= cell(
                                    ui,
                                    COLUMNS[4].width,
                                    name,
                                    false,
                                    true,
                                    Some(SIGNAL_COLOR),
                                )
                                .clicked();
                                let rest = COLUMNS[5].width
                                    + COLUMNS[6].width
                                    + COLUMNS[7].width
                                    + COLUMNS[8].width
                                    + COLUMNS[9].width;
                                ui.allocate_exact_size(Vec2::new(rest, ROW_HEIGHT), Sense::hover());
                                if editing {
                                    if let Some(state) = editor.as_mut() {
                                        let response = ui.add(
                                            TextEdit::singleline(&mut state.text)
                                                .desired_width(data_width - 4.0),
                                        );
                                        if !state.focused {
                                            response.request_focus();
                                            state.focused = true;
                                        }
                                        let focused = response.has_focus() || response.lost_focus();
                                        let enter =
                                            ui.input(|input| input.key_pressed(egui::Key::Enter));
                                        let escape =
                                            ui.input(|input| input.key_pressed(egui::Key::Escape));
                                        if focused && enter {
                                            out.commit =
                                                Some((*parent, *index, state.text.clone()));
                                        } else if (focused && escape) || response.lost_focus() {
                                            out.cancel = true;
                                        }
                                    }
                                } else {
                                    let response =
                                        cell(ui, data_width, value, true, true, Some(SIGNAL_COLOR));
                                    // 双击值列进编辑态，与信号页的改值入口保持一致。
                                    if response.double_clicked() {
                                        *editor = Some(SignalEditor {
                                            parent: *parent,
                                            index: *index,
                                            text: raw
                                                .map(|value| format_g(value, 6))
                                                .unwrap_or_default(),
                                            focused: false,
                                        });
                                    } else if response.clicked() {
                                        value_clicked = true;
                                    }
                                }
                            },
                        );
                        if response.clicked() || value_clicked || cell_clicked {
                            out.clicks.push(id);
                        }
                    }
                }
            }
        });
    }
}

/// 表格这一帧攒下来的交互结果，统一带出 `table()`。
#[derive(Default)]
struct TableOutput {
    toggles: Vec<Key>,
    clicks: Vec<RowId>,
    want_filter: Option<FilterKind>,
    channel_actions: Vec<ChannelAction>,
    commit: Option<(u64, usize, String)>,
    cancel: bool,
}

fn filter_kind(index: usize) -> Option<FilterKind> {
    match index {
        2 => Some(FilterKind::Direction),
        3 => Some(FilterKind::Id),
        4 => Some(FilterKind::Name),
        _ => None,
    }
}

/// 展开箭头画成多边形：字体里没有三角符号，用字形会显示成方框。
fn arrow(ui: &mut Ui, expanded: bool) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ARROW_WIDTH, ROW_HEIGHT), Sense::click());
    let color = if response.hovered() {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let triangle = Rect::from_center_size(rect.center(), Vec2::new(8.0, 8.0));
    let rotation = if expanded {
        0.0
    } else {
        -std::f32::consts::FRAC_PI_2
    };
    ui.painter()
        .add(Shape::rotated_triangle(triangle, rotation, color));
    response
}

fn cell(
    ui: &mut Ui,
    width: f32,
    text: &str,
    monospace: bool,
    left: bool,
    color: Option<Color32>,
) -> Response {
    let mut rich = RichText::new(text);
    if monospace {
        rich = rich.monospace();
    }
    if let Some(color) = color {
        rich = rich.color(color);
    }
    let label = Label::new(rich).truncate().selectable(true);
    let response = if left {
        // 子 Ui 只按 min_rect 推进父光标，报文名为空的行会把后面的列整体往左挤，
        // 所以先把整列宽度占掉，再在固定矩形里排版。
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::empty());
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.add(label)
    } else {
        ui.add_sized([width, ROW_HEIGHT], label)
    };
    response.context_menu(|ui| {
        if ui.button("复制").clicked() {
            ui.ctx().copy_text(text.to_string());
            ui.close();
        }
    });
    response
}

fn lookup<'a>(databases: &'a DatabaseManager, frame: &Frame) -> Option<&'a MessageInfo> {
    databases.lookup(
        i64::from(frame.can_id),
        frame.ide,
        Some(u32::from(frame.chn)),
    )
}

fn frame_type(frame: &Frame) -> String {
    if frame.err {
        return "ERR".to_string();
    }
    if frame.rtr {
        return "RTR".to_string();
    }
    if !frame.fd {
        return "CAN".to_string();
    }
    let mut text = String::from("CAN-FD");
    if frame.brs {
        text.push_str("/BRS");
    }
    if frame.esi {
        text.push_str("/ESI");
    }
    text
}

fn build_row(
    frame: &Frame,
    info: Option<&MessageInfo>,
    aggregate: Option<&Aggregate>,
    databases: &DatabaseManager,
    row_id: u64,
) -> Row {
    let key = (frame.chn, frame.can_id, frame.ide);
    let (dir, period, count) = match aggregate {
        Some(aggregate) => (
            aggregate.direction(),
            aggregate.period_text(),
            aggregate.count,
        ),
        None => (frame.direction(), String::new(), 1),
    };
    Row {
        row_id,
        key,
        time: format!("{:.4}", frame.ts_us as f64 / 1e6),
        chn: bstp::channel_name(frame.chn).to_string(),
        dir,
        id: frame.id_text(),
        name: info.map(|info| info.name.clone()).unwrap_or_default(),
        node: info.map(|info| info.sender_name()).unwrap_or_default(),
        len: frame.data.len(),
        kind: frame_type(frame),
        period,
        count,
        data: frame.data_text(),
        frame: frame.clone(),
        has_signals: info.is_some_and(|info| !info.signals.is_empty()),
        role: databases.message_role(info),
    }
}

fn decode_signals(
    databases: &DatabaseManager,
    overrides: &mut Overrides,
    frame: &Frame,
) -> Option<Vec<(String, String, Option<f64>)>> {
    let info = lookup(databases, frame)?;
    let mut values = databases.decode_message(info, &frame.data)?;
    overrides.apply(info, frame, &mut values);
    Some(
        info.signals
            .iter()
            .map(|signal| {
                let raw = values.get(&signal.name);
                let text = match raw {
                    Some(value) => {
                        let unit = signal.unit.trim();
                        if unit.is_empty() {
                            compact(value)
                        } else {
                            format!("{} {unit}", compact(value))
                        }
                    }
                    None => "-".to_string(),
                };
                (signal.name.clone(), text, raw)
            })
            .collect(),
    )
}

fn compact(value: f64) -> String {
    if !value.is_finite() {
        return "NaN".to_string();
    }
    if value == value.trunc() && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn info_text(buffer: &TraceBuffer, device: Option<&Device>) -> String {
    let mut text = format!(
        "缓冲 {} 帧 / 共收 {}",
        super::group(buffer.len() as u64),
        super::group(buffer.total_received())
    );
    if buffer.history_overwritten() > 0 {
        text.push_str(&format!(
            " / 历史覆盖 {}",
            super::group(buffer.history_overwritten())
        ));
    }
    if buffer.paused_skipped() > 0 {
        text.push_str(&format!(
            " / 暂停跳过 {}",
            super::group(buffer.paused_skipped())
        ));
    }
    if buffer.pending_dropped() > 0 {
        text.push_str(&format!(
            " / 滚动队列溢出 {}",
            super::group(buffer.pending_dropped())
        ));
    }
    let pending = buffer.pending_count();
    if pending > 500 {
        text.push_str(&format!(" / 积压 {}", super::group(pending as u64)));
    }
    if let Some(device) = device {
        let stale = std::time::Duration::from_secs(5);
        let clock_invalid = device
            .stats_by_channel()
            .iter()
            .any(|(channel, stat)| !device.stat_is_stale(*channel, stale) && !stat.clock_valid);
        if clock_invalid {
            text.push_str(" / 时钟无效，周期不可用");
        }
    }
    text
}
