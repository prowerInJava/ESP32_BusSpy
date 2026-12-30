//! 应用内文件选择器：替代系统文件对话框，样式跟主题走。
//!
//! 系统对话框（xdg portal / Win32 通用对话框）跟界面风格完全不搭，而且会阻塞界面线程，
//! 这里改成 egui 自己画：左侧常用位置、路径栏、列表、过滤器、文件名。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    pos2, Align, Align2, ComboBox, CornerRadius, Key, Layout, Rect, ScrollArea, Sense, TextEdit,
    TextStyle, Vec2, Window,
};

use super::theme;

const SIDEBAR_WIDTH: f32 = 168.0;
const ROW_HEIGHT: f32 = 24.0;
const SIZE_COLUMN: f32 = 96.0;
const TIME_COLUMN: f32 = 152.0;
const FOOTER_HEIGHT: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileMode {
    /// 选一个文件。
    OpenFile,
    /// 选多个文件。
    OpenFiles,
    /// 选保存位置，文件名可改。
    SaveFile,
    /// 选父目录并填写要新建的文件夹名。
    SaveFolder,
    /// 选目录。
    PickFolder,
}

/// 一条过滤器；扩展名为空表示所有文件。
pub struct FileFilter {
    label: String,
    extensions: Vec<String>,
}

impl FileFilter {
    pub fn new(label: &str, extensions: &[&str]) -> Self {
        Self {
            label: label.to_string(),
            extensions: extensions
                .iter()
                .map(|item| item.to_ascii_lowercase())
                .collect(),
        }
    }

    pub fn all_files() -> Self {
        Self::new("所有文件", &[])
    }

    fn matches(&self, path: &Path) -> bool {
        if self.extensions.is_empty() {
            return true;
        }
        path.extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|extension| self.extensions.contains(&extension))
    }
}

pub struct FileRequest {
    pub title: String,
    pub mode: FileMode,
    pub filters: Vec<FileFilter>,
    pub start_dir: Option<PathBuf>,
    /// 保存模式下预填的文件名。
    pub suggested_name: Option<String>,
}

impl FileRequest {
    pub fn new(title: &str, mode: FileMode) -> Self {
        Self {
            title: title.to_string(),
            mode,
            filters: vec![FileFilter::all_files()],
            start_dir: None,
            suggested_name: None,
        }
    }

    pub fn filters(mut self, filters: Vec<FileFilter>) -> Self {
        self.filters = filters;
        self
    }

    pub fn start_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.start_dir = dir;
        self
    }

    pub fn suggested_name(mut self, name: &str) -> Self {
        self.suggested_name = Some(name.to_string());
        self
    }
}

pub enum FileOutcome {
    Picked(Vec<PathBuf>),
    Cancelled,
}

struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

#[derive(Default)]
pub struct FilePicker {
    request: Option<FileRequest>,
    dir: PathBuf,
    path_edit: String,
    entries: Vec<Entry>,
    selected: Vec<PathBuf>,
    name: String,
    filter: usize,
    error: Option<String>,
    last_dir: Option<PathBuf>,
}

impl FilePicker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.request.is_some()
    }

    pub fn open(&mut self, request: FileRequest) {
        let start = request
            .start_dir
            .clone()
            .filter(|dir| dir.is_dir())
            .or_else(|| self.last_dir.clone().filter(|dir| dir.is_dir()))
            .or_else(|| home_dir())
            .unwrap_or_else(|| PathBuf::from("."));
        self.name = request.suggested_name.clone().unwrap_or_default();
        self.filter = 0;
        self.selected.clear();
        self.error = None;
        self.dir = start;
        self.request = Some(request);
        self.reload();
    }

    /// 画选择器；`None` 表示还开着，用户确认或取消后返回一次结果。
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<FileOutcome> {
        if self.request.is_none() {
            return None;
        }
        let title = self.request.as_ref()?.title.clone();
        let mut open = true;
        let mut outcome = None;
        Window::new(title.as_str())
            .id(egui::Id::unique("app_file_picker"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .min_size(Vec2::new(640.0, 400.0))
            .default_size(Vec2::new(880.0, 540.0))
            .anchor(Align2::CENTER_CENTER, [0.0_f32, 0.0])
            .show(ctx, |ui| {
                let height = ui.available_height();
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(SIDEBAR_WIDTH, height),
                        Layout::top_down(Align::Min),
                        |ui| self.sidebar(ui),
                    );
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            self.path_row(ui);
                            ui.add_space(6.0);
                            self.header_row(ui);
                            let list_height = (ui.available_height() - FOOTER_HEIGHT).max(120.0);
                            self.list(ui, list_height, &mut outcome);
                            self.footer(ui, &mut outcome);
                        },
                    );
                });
            });
        if !open && outcome.is_none() {
            outcome = Some(FileOutcome::Cancelled);
        }
        if ui_escape_pressed(ctx) && outcome.is_none() {
            outcome = Some(FileOutcome::Cancelled);
        }
        if outcome.is_some() {
            self.last_dir = Some(self.dir.clone());
            self.request = None;
            self.selected.clear();
        }
        outcome
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.label(theme::section_label("位置"));
        ui.add_space(4.0);
        for (label, dir) in shortcuts() {
            let selected = self.dir == dir;
            let response = ui.selectable_label(selected, label);
            if response.clicked() {
                self.navigate(dir);
            }
        }
    }

    fn path_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let up = ui.add_enabled(self.dir.parent().is_some(), theme::quiet_button("上级"));
            if up.clicked() {
                if let Some(parent) = self.dir.parent().map(Path::to_path_buf) {
                    self.navigate(parent);
                }
            }
            ui.add(
                TextEdit::singleline(&mut self.path_edit)
                    .desired_width(ui.available_width() - 76.0)
                    .hint_text("输入路径后回车"),
            );
            if ui.input(|input| input.key_pressed(Key::Enter))
                && self.path_edit.trim() != self.dir.to_string_lossy().trim()
            {
                let target = PathBuf::from(self.path_edit.trim());
                if target.is_dir() {
                    self.navigate(target);
                } else {
                    self.error = Some(format!("不是目录：{}", self.path_edit.trim()));
                }
            }
            if ui.add(theme::quiet_button("刷新")).clicked() {
                self.reload();
            }
        });
    }

    fn header_row(&self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::hover());
        let font = TextStyle::Small.resolve(ui.style());
        let color = ui.visuals().weak_text_color();
        let text = ui.painter();
        text.text(
            pos2(rect.left() + 8.0, rect.center().y),
            Align2::LEFT_CENTER,
            "名称",
            font.clone(),
            color,
        );
        text.text(
            pos2(
                rect.right() - TIME_COLUMN - SIZE_COLUMN - 8.0,
                rect.center().y,
            ),
            Align2::RIGHT_CENTER,
            "大小",
            font.clone(),
            color,
        );
        text.text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "修改时间",
            font,
            color,
        );
    }

    fn list(&mut self, ui: &mut egui::Ui, height: f32, outcome: &mut Option<FileOutcome>) {
        let mut open_dir = None;
        let mut toggle = None;
        let mut double_clicked = None;
        ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &self.error {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(error.as_str()).color(theme::DANGER));
                    return;
                }
                if self.entries.is_empty() {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("这个目录里没有符合条件的文件").weak());
                    return;
                }
                let width = ui.available_width();
                for entry in &self.entries {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
                    if ui.is_rect_visible(rect) {
                        self.paint_row(ui, rect, entry, response.hovered());
                    }
                    if response.double_clicked() {
                        if entry.is_dir {
                            open_dir = Some(entry.path.clone());
                        } else {
                            double_clicked = Some(entry.path.clone());
                        }
                    } else if response.clicked() {
                        toggle = Some(entry.path.clone());
                    }
                }
            });
        if let Some(dir) = open_dir {
            self.navigate(dir);
            return;
        }
        if let Some(path) = double_clicked {
            *outcome = Some(self.double_click_file(path));
        }
        if let Some(path) = toggle {
            self.click(path);
        }
    }

    fn double_click_file(&mut self, path: PathBuf) -> FileOutcome {
        let mode = self.request.as_ref().map(|request| request.mode);
        if mode != Some(FileMode::OpenFiles) || !self.selected.contains(&path) {
            self.selected = vec![path.clone()];
        }
        if mode == Some(FileMode::SaveFile) {
            if let Some(name) = path.file_name() {
                self.name = name.to_string_lossy().into_owned();
            }
        }
        self.confirm()
    }

    fn paint_row(&self, ui: &egui::Ui, rect: Rect, entry: &Entry, hovered: bool) {
        let visuals = ui.visuals();
        let selected = self.selected.iter().any(|path| path == &entry.path);
        let row = rect.shrink2(Vec2::new(2.0, 1.0));
        if selected {
            ui.painter()
                .rect_filled(row, CornerRadius::same(5), visuals.selection.bg_fill);
        } else if hovered {
            ui.painter().rect_filled(
                row,
                CornerRadius::same(5),
                visuals.widgets.hovered.weak_bg_fill,
            );
        }
        let color = if selected {
            visuals.selection.stroke.color
        } else if entry.is_dir {
            theme::PRIMARY
        } else {
            visuals.text_color()
        };
        let font = TextStyle::Body.resolve(ui.style());
        let name_right = rect.right() - TIME_COLUMN - SIZE_COLUMN - 12.0;
        let name_rect = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top()),
            pos2(name_right, rect.bottom()),
        );
        let painter = ui.painter().with_clip_rect(name_rect);
        painter.text(
            pos2(name_rect.left(), rect.center().y),
            Align2::LEFT_CENTER,
            &entry.name,
            font.clone(),
            color,
        );
        if let Some(size) = entry.size {
            ui.painter().text(
                pos2(rect.right() - TIME_COLUMN - 8.0, rect.center().y),
                Align2::RIGHT_CENTER,
                format_size(size),
                font.clone(),
                ui.visuals().weak_text_color(),
            );
        }
        if let Some(time) = entry.modified {
            ui.painter().text(
                pos2(rect.right() - 8.0, rect.center().y),
                Align2::RIGHT_CENTER,
                format_time(time),
                font,
                ui.visuals().weak_text_color(),
            );
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui, outcome: &mut Option<FileOutcome>) {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let mode = self.request.as_ref().map(|request| request.mode);
            if matches!(mode, Some(FileMode::SaveFile | FileMode::SaveFolder)) {
                let hint = if mode == Some(FileMode::SaveFolder) {
                    "工程文件夹名"
                } else {
                    "文件名"
                };
                ui.add(
                    TextEdit::singleline(&mut self.name)
                        .desired_width(260.0)
                        .hint_text(hint),
                );
            }
            let mut chosen = None;
            if mode != Some(FileMode::SaveFolder) {
                if let Some(request) = &self.request {
                    if request.filters.len() > 1 {
                        let selected = request
                            .filters
                            .get(self.filter)
                            .map(|filter| filter.label.clone())
                            .unwrap_or_default();
                        // 下拉项点击只改内层 selectable_value 的响应，ComboBox 外层
                        // response.changed() 不会置位，所以这里自己比较选中项。
                        let mut picked = self.filter;
                        let _ = ComboBox::from_id_salt("file_picker_filter")
                            .selected_text(selected)
                            .width(180.0)
                            .show_ui(ui, |ui| {
                                for (index, filter) in request.filters.iter().enumerate() {
                                    ui.selectable_value(&mut picked, index, &filter.label);
                                }
                            });
                        if picked != self.filter {
                            chosen = Some(picked);
                        }
                    }
                }
            }
            if let Some(index) = chosen {
                self.change_filter(index);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = match mode {
                    Some(FileMode::SaveFile | FileMode::SaveFolder) => "保存",
                    Some(FileMode::PickFolder) => "选择",
                    _ => "打开",
                };
                if ui.add(theme::primary_button(label)).clicked() {
                    *outcome = Some(self.confirm());
                }
                if ui.add(theme::quiet_button("取消")).clicked() {
                    *outcome = Some(FileOutcome::Cancelled);
                }
            });
        });
    }

    fn change_filter(&mut self, index: usize) {
        if self.filter == index {
            return;
        }
        self.filter = index;
        self.selected.clear();
        self.error = None;
        self.reload();
    }

    fn click(&mut self, path: PathBuf) {
        let mode = self.request.as_ref().map(|request| request.mode);
        match mode {
            Some(FileMode::OpenFiles) => {
                if let Some(index) = self.selected.iter().position(|item| item == &path) {
                    self.selected.remove(index);
                } else {
                    self.selected.push(path);
                }
            }
            Some(FileMode::SaveFile) => {
                if let Some(name) = path.file_name() {
                    self.name = name.to_string_lossy().into_owned();
                }
                self.selected = vec![path];
            }
            Some(FileMode::SaveFolder) => {
                self.selected = vec![path];
            }
            _ => {
                if let Some(name) = path.file_name() {
                    self.name = name.to_string_lossy().into_owned();
                }
                self.selected = vec![path];
            }
        }
    }

    fn confirm(&mut self) -> FileOutcome {
        let Some(request) = &self.request else {
            return FileOutcome::Cancelled;
        };
        match request.mode {
            FileMode::SaveFolder => {
                let name = self.name.trim();
                if name.is_empty()
                    || name == "."
                    || name == ".."
                    || name.chars().any(|ch| {
                        ch.is_control()
                            || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
                    })
                {
                    self.error = Some("请输入有效的工程文件夹名".to_string());
                    return FileOutcome::Picked(Vec::new());
                }
                FileOutcome::Picked(vec![self.dir.join(name)])
            }
            FileMode::PickFolder => {
                let dir = self
                    .selected
                    .first()
                    .filter(|path| path.is_dir())
                    .cloned()
                    .unwrap_or_else(|| self.dir.clone());
                FileOutcome::Picked(vec![dir])
            }
            FileMode::SaveFile => {
                let name = self.name.trim();
                if name.is_empty() {
                    self.error = Some("先填文件名".to_string());
                    return FileOutcome::Picked(Vec::new());
                }
                FileOutcome::Picked(vec![self.dir.join(name)])
            }
            FileMode::OpenFile => match self.selected.first().cloned() {
                Some(path) => FileOutcome::Picked(vec![path]),
                None => {
                    self.error = Some("先选一个文件".to_string());
                    FileOutcome::Picked(Vec::new())
                }
            },
            FileMode::OpenFiles => {
                let files: Vec<PathBuf> = self
                    .selected
                    .iter()
                    .filter(|path| path.is_file())
                    .cloned()
                    .collect();
                if files.is_empty() {
                    self.error = Some("先选文件".to_string());
                    return FileOutcome::Picked(Vec::new());
                }
                FileOutcome::Picked(files)
            }
        }
    }

    fn navigate(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.selected.clear();
        self.error = None;
        self.reload();
    }

    fn reload(&mut self) {
        self.path_edit = self.dir.to_string_lossy().into_owned();
        self.entries.clear();
        let Ok(reader) = fs::read_dir(&self.dir) else {
            self.error = Some(format!("读不了这个目录：{}", self.dir.display()));
            return;
        };
        let filter = self
            .request
            .as_ref()
            .and_then(|request| request.filters.get(self.filter));
        for item in reader.flatten() {
            let path = item.path();
            let is_dir = path.is_dir();
            if !is_dir {
                if let Some(filter) = filter {
                    if !filter.matches(&path) {
                        continue;
                    }
                }
            }
            let metadata = item.metadata().ok();
            self.entries.push(Entry {
                name: item.file_name().to_string_lossy().into_owned(),
                is_dir,
                size: metadata
                    .as_ref()
                    .filter(|_| !is_dir)
                    .map(|metadata| metadata.len()),
                modified: metadata.and_then(|metadata| metadata.modified().ok()),
                path,
            });
        }
        self.entries.sort_by(|left, right| {
            right
                .is_dir
                .cmp(&left.is_dir)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
    }
}

fn ui_escape_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|input| input.key_pressed(Key::Escape))
}

fn home_dir() -> Option<PathBuf> {
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key)
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
}

fn shortcuts() -> Vec<(String, PathBuf)> {
    let mut list = Vec::new();
    if let Some(home) = home_dir() {
        list.push(("主目录".to_string(), home.clone()));
        for (label, folder) in [
            ("桌面", "Desktop"),
            ("文档", "Documents"),
            ("下载", "Downloads"),
        ] {
            let dir = home.join(folder);
            if dir.is_dir() {
                list.push((label.to_string(), dir));
            }
        }
    }
    if cfg!(windows) {
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).is_dir() {
                list.push((format!("{} 盘", letter as char), PathBuf::from(root)));
            }
        }
    } else {
        list.push(("根目录".to_string(), PathBuf::from("/")));
        if let Some(user) = std::env::var_os("USER") {
            let media = PathBuf::from("/media").join(user);
            if media.is_dir() {
                list.push(("可移动设备".to_string(), media));
            }
        }
    }
    list
}

fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn format_time(time: SystemTime) -> String {
    let Ok(elapsed) = time.duration_since(UNIX_EPOCH) else {
        return String::new();
    };
    let seconds = elapsed.as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rest / 3600,
        (rest % 3600) / 60
    )
}

/// 公历日期换算（Howard Hinnant 的 civil_from_days）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as i64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_filter_matches_extensions_case_insensitively() {
        let filter = FileFilter::new("CAN 日志", &["asc", "blf"]);
        assert!(filter.matches(Path::new("trace.ASC")));
        assert!(filter.matches(Path::new("trace.blf")));
        assert!(!filter.matches(Path::new("trace.txt")));
        assert!(FileFilter::all_files().matches(Path::new("trace.txt")));
    }

    #[test]
    fn reload_uses_selected_filter_and_keeps_directories() {
        let root = std::env::temp_dir().join(format!(
            "busspy-filer-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(root.join("capture.asc"), "").unwrap();
        fs::write(root.join("capture.blf"), "").unwrap();
        fs::write(root.join("notes.txt"), "").unwrap();

        let mut picker = FilePicker::default();
        picker.dir = root.clone();
        picker.request = Some(FileRequest::new("import", FileMode::OpenFile).filters(vec![
            FileFilter::new("CAN 日志", &["asc", "blf"]),
            FileFilter::new("BLF", &["blf"]),
            FileFilter::all_files(),
        ]));
        picker.reload();
        let names: Vec<_> = picker
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(names.contains(&"logs"));
        assert!(names.contains(&"capture.asc"));
        assert!(names.contains(&"capture.blf"));
        assert!(!names.contains(&"notes.txt"));

        picker.filter = 1;
        picker.reload();
        let names: Vec<_> = picker
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert!(names.contains(&"logs"));
        assert!(!names.contains(&"capture.asc"));
        assert!(names.contains(&"capture.blf"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn double_click_confirms_unselected_open_file() {
        let mut picker = FilePicker::default();
        picker.request = Some(FileRequest::new("open", FileMode::OpenFile));
        let path = PathBuf::from("capture.blf");
        assert!(matches!(
            picker.double_click_file(path.clone()),
            FileOutcome::Picked(paths) if paths == vec![path]
        ));
    }

    #[test]
    fn double_click_preserves_existing_multi_selection() {
        let root = std::env::temp_dir().join(format!(
            "busspy-filer-multi-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let first = root.join("first.asc");
        let second = root.join("second.blf");
        fs::write(&first, "").unwrap();
        fs::write(&second, "").unwrap();
        let mut picker = FilePicker::default();
        picker.request = Some(FileRequest::new("open", FileMode::OpenFiles));
        picker.selected = vec![first.clone(), second.clone()];
        assert!(matches!(
            picker.double_click_file(second.clone()),
            FileOutcome::Picked(paths) if paths == vec![first, second]
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_folder_creates_a_child_directory_path() {
        let mut picker = FilePicker::default();
        picker.dir = PathBuf::from("parent");
        picker.name = "demo".to_string();
        picker.request = Some(FileRequest::new("save", FileMode::SaveFolder));
        let FileOutcome::Picked(paths) = picker.confirm() else {
            panic!("应返回保存路径");
        };
        assert_eq!(paths, vec![PathBuf::from("parent/demo")]);
    }

    #[test]
    fn change_filter_reloads_entries_and_clears_selection() {
        let root = std::env::temp_dir().join(format!(
            "busspy-filer-filter-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("capture.asc"), "").unwrap();
        fs::write(root.join("capture.blf"), "").unwrap();
        fs::write(root.join("notes.txt"), "").unwrap();
        let mut picker = FilePicker::default();
        picker.dir = root.clone();
        picker.request = Some(FileRequest::new("import", FileMode::OpenFile).filters(vec![
            FileFilter::new("ASC", &["asc"]),
            FileFilter::new("BLF", &["blf"]),
        ]));
        picker.reload();
        picker.selected = vec![root.join("capture.asc")];
        picker.change_filter(1);
        let names: Vec<_> = picker
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["capture.blf"], "切换过滤器后列表应按新条件重读");
        assert!(picker.selected.is_empty(), "切换过滤器后应清空已选文件");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_folder_rejects_path_separators() {
        let mut picker = FilePicker::default();
        picker.dir = PathBuf::from("parent");
        picker.name = "../demo".to_string();
        picker.request = Some(FileRequest::new("save", FileMode::SaveFolder));
        assert!(matches!(picker.confirm(), FileOutcome::Picked(paths) if paths.is_empty()));
        assert!(picker.error.is_some());
    }
}
