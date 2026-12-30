//! 工程文件 —— 仿 CANoe 的 Configuration，打开即用。
//!
//! 把「总线网络 + 数据库 + 常用收发项 + 监控/波形」存成一个工程目录：
//! `<目录>/<目录名>.bsp` 存配置，`<目录>/dbcache/db*.json` 存每份数据库的解析快照。
//! 有了快照，重新打开工程不需要原始 ARXML / DBC。
//!
//! 与 settings.json 的分工不要混：
//! - settings.json：主题、窗口几何、上次用的串口 —— 程序偏好，跟这台电脑走
//! - 工程目录：数据库、发送列表、监控/波形 —— 工作内容，跟项目走，可分发
//!
//! 路径一律存相对于工程文件所在目录的相对路径，否则把工程发给同事全是断链；
//! 只有目标不在工程目录树下（跨盘符）时才退化为绝对路径。
//!
//! 老的单文件 `*.bsp` 仍然能打开；再保存时会转成工程目录。

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::database::{AddOptions, DatabaseManager, DatabaseSnapshot};
use crate::dbcache;

pub const PROJECT_SUFFIX: &str = ".bsp";
pub const PROJECT_VERSION: u64 = 3;
/// 工程目录里放解析快照的子目录。
pub const SNAPSHOT_DIR: &str = "dbcache";

/// 工程文件里的一条数据库记录（字段名与 Python 版 `_collect_project` 一致）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectDatabase {
    pub path: String,
    /// 硬件端点，对应工程文件里的 `channel`。
    pub chn: u32,
    /// 旧工程只存了一个 ARXML 通道名时用它。
    pub arxml_channel: Option<String>,
    pub channel_map: Option<Vec<(String, u32)>>,
    pub nodes: Option<Vec<String>>,
    pub monitored_nodes: Option<Vec<String>>,
    pub dbc_dir: Option<PathBuf>,
    pub extra_buses: Vec<String>,
    /// 工程目录里的解析快照；有它就不需要原始数据库文件。
    pub snapshot: Option<PathBuf>,
}

impl ProjectDatabase {
    fn from_value(project: &Project, item: &Value) -> Option<Self> {
        let object = item.as_object()?;
        let stored = object
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if stored.is_empty() {
            return None;
        }
        let dbc_dir = object
            .get("dbc_dir")
            .and_then(Value::as_str)
            .filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(project.to_absolute(dir)));
        Some(Self {
            path: project.to_absolute(stored),
            chn: object
                .get("channel")
                .or_else(|| object.get("chn"))
                .and_then(value_as_u32)
                .unwrap_or(0),
            arxml_channel: object
                .get("arxml_channel")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
            channel_map: object
                .get("channel_map")
                .and_then(Value::as_object)
                .map(|map| {
                    map.iter()
                        .filter_map(|(channel, endpoint)| {
                            value_as_u32(endpoint).map(|endpoint| (channel.clone(), endpoint))
                        })
                        .collect()
                }),
            nodes: string_array(object.get("nodes")),
            monitored_nodes: string_array(object.get("monitored_nodes")),
            dbc_dir,
            extra_buses: string_array(object.get("extra_buses")).unwrap_or_default(),
            snapshot: object
                .get("snapshot")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(|name| PathBuf::from(project.to_absolute(name))),
        })
    }

    pub fn to_add_options(&self, use_cache: bool) -> AddOptions {
        AddOptions {
            channel: self.arxml_channel.clone(),
            nodes: self.nodes.clone(),
            monitored_nodes: self.monitored_nodes.clone(),
            dbc_dir: self.dbc_dir.clone(),
            extra_buses: self.extra_buses.clone(),
            channel_map: self.channel_map.clone(),
            cache: use_cache,
        }
    }
}

/// 把工程里的数据库条目喂给 `DatabaseManager`，返回需要提示给用户的告警。
pub fn load_databases(
    project: &Project,
    manager: &mut DatabaseManager,
    progress: impl FnMut(&str),
) -> Vec<String> {
    load_databases_with(project, manager, true, progress)
}

pub fn load_databases_with(
    project: &Project,
    manager: &mut DatabaseManager,
    use_cache: bool,
    mut progress: impl FnMut(&str),
) -> Vec<String> {
    let mut warnings = Vec::new();
    for entry in project.database_entries() {
        // 工程目录自带解析快照时直接用，原始 ARXML / DBC 不在也能开。
        if let Some(snapshot) = entry
            .snapshot
            .as_ref()
            .and_then(|path| dbcache::read_snapshot::<DatabaseSnapshot>(path))
        {
            progress("读取工程快照…");
            let index = manager.add_snapshot(
                entry.path.clone(),
                entry.chn,
                snapshot,
                &entry.to_add_options(use_cache),
            );
            if let Some(error) = manager
                .database(index)
                .and_then(|database| database.load_error.clone())
            {
                warnings.push(format!("快照加载失败 {}: {error}", entry.path));
            }
            continue;
        }
        if !Path::new(&entry.path).is_file() {
            warnings.push(format!("工程里的数据库不存在，跳过：{}", entry.path));
            continue;
        }
        let index = manager.add_with_options(
            entry.path.clone(),
            entry.chn,
            &mut progress,
            &entry.to_add_options(use_cache),
        );
        if let Some(error) = manager
            .database(index)
            .and_then(|database| database.load_error.clone())
        {
            warnings.push(format!("加载失败 {}: {error}", entry.path));
        }
    }
    warnings
}

fn value_as_u32(value: &Value) -> Option<u32> {
    value
        .as_i64()
        .and_then(|number| u32::try_from(number).ok())
        .or_else(|| {
            value
                .as_str()
                .and_then(|text| text.trim().parse::<u32>().ok())
        })
}

fn string_array(value: Option<&Value>) -> Option<Vec<String>> {
    let items = value?.as_array()?;
    Some(
        items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

/// 一个工程。字段与 docs/DESIGN.md §5.4 的 JSON 结构一一对应。
#[derive(Debug, Clone, Default)]
pub struct Project {
    pub name: String,
    pub databases: Vec<Value>,
    pub hardware: Map<String, Value>,
    pub device: Map<String, Value>,
    pub transmit: Vec<Value>,
    pub watch: Vec<Value>,
    pub graph: Vec<Value>,
    pub trace: Map<String, Value>,
    pub layout: Map<String, Value>,
    /// 运行态，不写进文件
    pub path: Option<PathBuf>,
    pub dirty: bool,
    directory_format: bool,
}

impl Project {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ..Self::default()
        }
    }

    pub fn display_name(&self) -> String {
        let base = self
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.name.clone());
        format!("{base}{}", if self.dirty { " *" } else { "" })
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    // ---------- 路径相对化 ----------

    fn base_dir(&self) -> Option<PathBuf> {
        self.path
            .as_ref()
            .and_then(|path| path.parent())
            .map(|parent| parent.to_path_buf())
    }

    /// 存盘时用。不在工程目录树下（含跨盘符）就保持绝对路径。
    pub fn to_relative(&self, target: &str) -> String {
        relativize(self.base_dir().as_deref(), target)
    }

    /// 读盘时用。
    pub fn to_absolute(&self, stored: &str) -> String {
        absolutize(self.base_dir().as_deref(), stored)
    }

    /// 工程里记录的全部数据库条目；相对路径已还原成绝对路径。
    pub fn database_entries(&self) -> Vec<ProjectDatabase> {
        self.databases
            .iter()
            .filter_map(|item| ProjectDatabase::from_value(self, item))
            .collect()
    }

    // ---------- 读写 ----------

    pub fn to_value(&self) -> Value {
        let databases: Vec<Value> = self
            .databases
            .iter()
            .map(|item| {
                let mut item = item.clone();
                if let Some(object) = item.as_object_mut() {
                    let path = object
                        .get("path")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    object.insert("path".into(), json!(self.to_relative(&path)));
                    if let Some(dbc_dir) = object.get("dbc_dir").and_then(|value| value.as_str()) {
                        if !dbc_dir.is_empty() {
                            let relative = self.to_relative(dbc_dir);
                            object.insert("dbc_dir".into(), json!(relative));
                        }
                    }
                    if let Some(snapshot) = object.get("snapshot").and_then(|value| value.as_str())
                    {
                        // 写快照时存的就是相对路径，别再按 cwd 解析一遍
                        if Path::new(snapshot).is_absolute() {
                            let relative = self.to_relative(snapshot);
                            object.insert("snapshot".into(), json!(relative));
                        }
                    }
                }
                item
            })
            .collect();
        let with_database = |items: &Vec<Value>| -> Vec<Value> {
            items
                .iter()
                .map(|item| {
                    let mut item = item.clone();
                    if let Some(object) = item.as_object_mut() {
                        if let Some(database) =
                            object.get("database").and_then(|value| value.as_str())
                        {
                            if !database.is_empty() {
                                let relative = self.to_relative(database);
                                object.insert("database".into(), json!(relative));
                            }
                        }
                    }
                    item
                })
                .collect()
        };
        json!({
            "version": PROJECT_VERSION,
            "name": self.name,
            "hardware": Value::Object(self.hardware.clone()),
            "databases": databases,
            "device": Value::Object(self.device.clone()),
            "transmit": with_database(&self.transmit),
            "watch": with_database(&self.watch),
            "graph": with_database(&self.graph),
            "trace": Value::Object(self.trace.clone()),
            "layout": Value::Object(self.layout.clone()),
        })
    }

    /// 存成工程目录：`<目录>/<目录名>.bsp` + `<目录>/dbcache/db*.json`。
    ///
    /// `dir` 是工程目录；不给就沿用当前工程位置 —— 单文件工程会转成同名目录。
    /// 给了 `manager` 就把每份数据库的解析快照写进目录，工程从此不依赖原始文件。
    pub fn save(
        &mut self,
        dir: Option<&Path>,
        manager: Option<&DatabaseManager>,
    ) -> Result<(), String> {
        let (directory, file) = self.resolve_target(dir)?;
        fs::create_dir_all(&directory)
            .map_err(|error| format!("保存工程失败 {}: {error}", directory.display()))?;
        if let Some(manager) = manager {
            self.write_snapshots(&directory, manager)?;
        }
        self.path = Some(file.clone());
        let text = serde_json::to_string_pretty(&self.to_value())
            .map_err(|error| format!("工程序列化失败: {error}"))?;
        fs::write(&file, text)
            .map_err(|error| format!("保存工程失败 {}: {error}", file.display()))?;
        self.directory_format = true;
        self.dirty = false;
        Ok(())
    }

    /// 工程目录与其中的 `.bsp` 文件。
    fn resolve_target(&self, dir: Option<&Path>) -> Result<(PathBuf, PathBuf), String> {
        let Some(dir) = dir else {
            let Some(path) = self.path.clone() else {
                return Err("工程还没有路径，请用「另存为」".to_string());
            };
            let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.name.clone());
            // 已经是工程目录（原位更新）还是老的单文件工程（转成同名目录）
            let in_place = self.directory_format;
            if in_place {
                return Ok((parent, path));
            }
            let directory = parent.join(&stem);
            return Ok((
                directory.clone(),
                directory.join(format!("{stem}{PROJECT_SUFFIX}")),
            ));
        };
        let directory = absolute_path(dir);
        let name = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.name.clone());
        let file = directory.join(format!("{name}{PROJECT_SUFFIX}"));
        Ok((directory, file))
    }

    /// 把已加载数据库的解析快照写进工程目录，并在工程记录里记下快照文件。
    fn write_snapshots(
        &mut self,
        directory: &Path,
        manager: &DatabaseManager,
    ) -> Result<(), String> {
        let cache_dir = directory.join(SNAPSHOT_DIR);
        let mut written = 0usize;
        for (entry, database) in self.databases.iter_mut().zip(manager.databases()) {
            let Some(snapshot) = database.snapshot() else {
                continue;
            };
            let name = format!("db{written}.json");
            let path = cache_dir.join(&name);
            if !dbcache::write_snapshot(&path, &snapshot) {
                return Err(format!("写数据库快照失败 {}", path.display()));
            }
            if let Some(object) = entry.as_object_mut() {
                object.insert(
                    "snapshot".to_string(),
                    json!(format!("{SNAPSHOT_DIR}/{name}")),
                );
            }
            written += 1;
        }
        prune_snapshots(&cache_dir, written);
        Ok(())
    }

    /// 读盘。给目录时自动找目录里的工程文件。
    pub fn load(path: &Path) -> Result<Project, String> {
        let path = resolve_project_file(path)?;
        let text = fs::read_to_string(&path)
            .map_err(|error| format!("读取工程失败 {}: {error}", path.display()))?;
        let data: Value =
            serde_json::from_str(&text).map_err(|error| format!("工程 JSON 解析失败: {error}"))?;
        let Some(object) = data.as_object() else {
            return Err("工程文件格式不对：顶层不是对象".to_string());
        };
        // 高版本不拒绝打开 —— 多出来的字段忽略即可
        let version = object
            .get("version")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        if version > PROJECT_VERSION {
            eprintln!("工程版本 {version} 高于本程序支持的 {PROJECT_VERSION}，部分配置可能被忽略");
        }
        let fallback_name = path
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名工程".to_string());
        let mut project = Project {
            name: object
                .get("name")
                .and_then(|value| value.as_str())
                .filter(|name| !name.is_empty())
                .map(|name| name.to_string())
                .unwrap_or(fallback_name),
            databases: array_of(object.get("databases")),
            hardware: object_of(object.get("hardware")),
            device: object_of(object.get("device")),
            transmit: array_of(object.get("transmit")),
            watch: array_of(object.get("watch")),
            graph: array_of(object.get("graph")),
            trace: object_of(object.get("trace")),
            layout: object_of(object.get("layout")),
            path: Some(absolute_path(&path)),
            dirty: false,
            directory_format: version >= PROJECT_VERSION,
        };
        // 路径转回绝对，后续各层只跟绝对路径打交道
        let base = project.base_dir();
        for item in project.databases.iter_mut() {
            if let Some(entry) = item.as_object_mut() {
                let path = entry
                    .get("path")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                entry.insert("path".into(), json!(absolutize(base.as_deref(), &path)));
                if let Some(dbc_dir) = entry.get("dbc_dir").and_then(|value| value.as_str()) {
                    if !dbc_dir.is_empty() {
                        let absolute = absolutize(base.as_deref(), dbc_dir);
                        entry.insert("dbc_dir".into(), json!(absolute));
                    }
                }
                if let Some(snapshot) = entry.get("snapshot").and_then(|value| value.as_str()) {
                    if !snapshot.is_empty() {
                        let absolute = absolutize(base.as_deref(), snapshot);
                        entry.insert("snapshot".into(), json!(absolute));
                    }
                }
            }
        }
        for item in project
            .graph
            .iter_mut()
            .chain(project.watch.iter_mut())
            .chain(project.transmit.iter_mut())
        {
            if let Some(entry) = item.as_object_mut() {
                if let Some(database) = entry.get("database").and_then(|value| value.as_str()) {
                    if !database.is_empty() {
                        let absolute = absolutize(base.as_deref(), database);
                        entry.insert("database".into(), json!(absolute));
                    }
                }
            }
        }
        Ok(project)
    }
}

/// 给目录时找目录里的工程文件：优先同名 `.bsp`，否则要求目录里只有一个。
fn resolve_project_file(path: &Path) -> Result<PathBuf, String> {
    if !path.is_dir() {
        return Ok(path.to_path_buf());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let preferred = path.join(format!("{name}{PROJECT_SUFFIX}"));
    if preferred.is_file() {
        return Ok(preferred);
    }
    let mut found: Vec<PathBuf> = fs::read_dir(path)
        .map_err(|error| format!("读取工程目录失败 {}: {error}", path.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|candidate| {
            candidate.is_file()
                && candidate
                    .extension()
                    .map(|extension| extension.eq_ignore_ascii_case("bsp"))
                    .unwrap_or(false)
        })
        .collect();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("目录里没有工程文件：{}", path.display())),
        _ => Err(format!(
            "目录里有多个工程文件，请直接打开其中一个：{}",
            path.display()
        )),
    }
}

/// 删掉上一版遗留的快照：数据库变少时目录里会多出 `dbN.json`。
fn prune_snapshots(cache_dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(index) = name
            .strip_prefix("db")
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        if index.parse::<usize>().is_ok_and(|index| index >= keep) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn relativize(base: Option<&Path>, target: &str) -> String {
    if target.is_empty() {
        return String::new();
    }
    let Some(base) = base else {
        return target.to_string();
    };
    // os.path.relpath 会先按 cwd 把相对入参解析成绝对路径（并折叠 ..）再比工程目录，
    // 所以工程目录之外的入参一律原样返回。
    let resolved = normalize(&absolute_path(Path::new(target)));
    match resolved.strip_prefix(normalize(base)) {
        Ok(relative) => relative.to_string_lossy().replace('\\', "/"),
        Err(_) => target.to_string(),
    }
}

fn absolutize(base: Option<&Path>, stored: &str) -> String {
    if stored.is_empty() {
        return String::new();
    }
    let Some(base) = base else {
        return stored.to_string();
    };
    if Path::new(stored).is_absolute() {
        return stored.to_string();
    }
    // 工程里存的是 "/" 分隔的相对路径，拼回来要跟 os.path.normpath 一样
    // 统一成本机分隔符并折叠 `..`，否则同一个文件会出现两种写法。
    normalize(&base.join(stored)).to_string_lossy().into_owned()
}

/// 词法折叠 `.` 与 `..`，与 os.path.normpath 一致（不解析符号链接）。
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // 根目录之上没有可回退的一级；相对路径顶层的 .. 原样留着
                if !out.pop() && !path.has_root() {
                    out.push("..");
                }
            }
            _ => out.push(component.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

fn array_of(value: Option<&Value>) -> Vec<Value> {
    value
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default()
}

fn object_of(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(|value| value.as_object())
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("busspy-project-{name}"));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn round_trip_keeps_fields_and_relative_paths() {
        let root = temp_dir("round-trip");
        let directory = root.join("demo");
        let database_path = directory.join("dbc").join("bus.dbc");
        let mut project = Project::new("演示工程");
        project.databases.push(json!({
            "path": database_path.to_string_lossy(),
            "chn": 0,
            "dbc_dir": directory.join("dbc").to_string_lossy(),
        }));
        project.transmit.push(json!({
            "name": "Msg",
            "database": database_path.to_string_lossy(),
        }));
        project.graph.push(json!({
            "message": "Msg",
            "signal": "Sig",
            "database": database_path.to_string_lossy(),
        }));
        project.hardware.insert("conn_mode".into(), json!("usb"));
        project.save(Some(&directory), None).unwrap();

        let text = fs::read_to_string(directory.join("demo.bsp")).unwrap();
        assert!(text.contains(&format!("\"version\": {PROJECT_VERSION}")));
        assert!(text.contains("dbc/bus.dbc"));

        // 给目录也能开
        let loaded = Project::load(&directory).unwrap();
        assert_eq!(loaded.name, "演示工程");
        assert_eq!(loaded.databases.len(), 1);
        assert_eq!(
            loaded.databases[0]["path"].as_str().unwrap(),
            database_path.to_string_lossy()
        );
        assert_eq!(
            loaded.transmit[0]["database"].as_str().unwrap(),
            database_path.to_string_lossy()
        );
        assert_eq!(
            loaded.graph[0]["database"].as_str().unwrap(),
            database_path.to_string_lossy()
        );
        assert_eq!(loaded.hardware["conn_mode"], json!("usb"));
        assert!(!loaded.dirty);
    }

    #[test]
    fn single_file_project_becomes_a_directory_on_save() {
        let root = temp_dir("single-file");
        let file = root.join("demo.bsp");
        fs::create_dir_all(root.join(SNAPSHOT_DIR)).unwrap();
        fs::write(&file, r#"{"name": "demo"}"#).unwrap();
        let mut project = Project::load(&file).unwrap();
        project.save(None, None).unwrap();
        assert_eq!(
            project.path.as_deref(),
            Some(root.join("demo").join("demo.bsp").as_path())
        );
        assert!(root.join("demo").join("demo.bsp").is_file());
    }

    #[test]
    fn project_directory_opens_without_the_original_database() {
        let root = temp_dir("snapshot");
        let directory = root.join("demo");
        fs::create_dir_all(&directory).unwrap();
        let database_path = root.join("Main.dbc");
        fs::write(&database_path, DBC_TEXT).unwrap();

        let mut manager = DatabaseManager::new();
        manager.add(
            database_path.to_string_lossy().to_string(),
            0,
            |_| {},
            None,
            None,
        );
        assert_eq!(manager.message_count(), 1);

        let mut project = Project::new("快照工程");
        project.databases.push(json!({
            "path": database_path.to_string_lossy(),
            "channel": 0,
            "nodes": ["EcuA"],
            "monitored_nodes": ["EcuB"],
        }));
        project.save(Some(&directory), Some(&manager)).unwrap();
        assert!(directory.join(SNAPSHOT_DIR).join("db0.json").is_file());
        fs::remove_file(&database_path).unwrap();

        let loaded = Project::load(&directory).unwrap();
        let mut reopened = DatabaseManager::new();
        let warnings = load_databases_with(&loaded, &mut reopened, false, |_| {});
        assert!(warnings.is_empty(), "{warnings:?}");
        let database = reopened.database(0).expect("快照应还原出数据库");
        assert!(database.message_by_name("FrameOut").is_some());
        assert_eq!(database.node_role("EcuA"), "simulated");
    }

    #[test]
    fn outside_paths_stay_absolute() {
        let directory = temp_dir("outside");
        let project_path = directory.join("demo.bsp");
        let mut project = Project::new("x");
        project.path = Some(project_path.clone());
        let outside = std::env::temp_dir().join("elsewhere.dbc");
        assert_eq!(
            project.to_relative(&outside.to_string_lossy()),
            outside.to_string_lossy()
        );
    }

    #[test]
    fn to_relative_resolves_input_like_python() {
        let cwd = std::env::current_dir().unwrap();
        let mut project = Project::new("x");
        project.path = Some(cwd.join("demo.bsp"));
        // 相对入参先按 cwd 解析，`..` 也一并折叠
        assert_eq!(project.to_relative("./sub/../bus.dbc"), "bus.dbc");
        assert_eq!(project.to_relative("sub/bus.dbc"), "sub/bus.dbc");
        // 落到工程目录之外就保持入参原样
        assert_eq!(project.to_relative("../outside.dbc"), "../outside.dbc");
    }

    #[test]
    fn to_absolute_folds_parent_segments() {
        let directory = temp_dir("fold");
        let mut project = Project::new("x");
        project.path = Some(directory.join("demo.bsp"));
        assert_eq!(
            project.to_absolute("sub/../bus.dbc"),
            directory.join("bus.dbc").to_string_lossy()
        );
        // 已是绝对路径就原样保留
        let absolute = directory.join("keep.dbc");
        assert_eq!(
            project.to_absolute(&absolute.to_string_lossy()),
            absolute.to_string_lossy()
        );
    }

    #[test]
    fn load_rejects_non_object() {
        let directory = temp_dir("bad");
        let path = directory.join("bad.bsp");
        fs::write(&path, "[1, 2, 3]").unwrap();
        assert!(Project::load(&path).is_err());
    }

    #[test]
    fn missing_fields_default_to_empty() {
        let directory = temp_dir("sparse");
        let path = directory.join("sparse.bsp");
        fs::write(&path, "{\"version\": 2}").unwrap();
        let project = Project::load(&path).unwrap();
        assert_eq!(project.name, "sparse");
        assert!(project.databases.is_empty());
        assert!(project.hardware.is_empty());
    }

    const DBC_TEXT: &str = r#"VERSION ""

NS_ :

BS_:

BU_: EcuA EcuB

BO_ 291 FrameOut: 8 EcuA
 SG_ isGuardCntr_1 : 0|8@1+ (1,0) [0|255] "" EcuB
"#;

    #[test]
    fn database_entries_read_python_fields_and_restore_paths() {
        let directory = temp_dir("entries");
        let mut project = Project::new("x");
        project.path = Some(directory.join("demo.bsp"));
        project.databases.push(json!({
            "path": "dbc/Main.dbc",
            "channel": 2,
            "dbc_dir": "dbc",
            "extra_buses": ["ChanB"],
            "nodes": ["EcuA"],
            "monitored_nodes": ["NodeB"],
        }));
        project.databases.push(json!({
            "path": "net/Main.arxml",
            "channel": 1,
            "channel_map": {"ChanA": 1},
            "arxml_channel": "ChanA",
        }));
        project.databases.push(json!({"path": "", "channel": 0}));

        let entries = project.database_entries();
        assert_eq!(entries.len(), 2, "没有 path 的条目要丢掉");
        assert_eq!(
            entries[0].path,
            directory.join("dbc").join("Main.dbc").to_string_lossy()
        );
        assert_eq!(entries[0].chn, 2);
        assert_eq!(entries[0].dbc_dir, Some(directory.join("dbc")));
        assert_eq!(entries[0].extra_buses, vec!["ChanB".to_string()]);
        assert_eq!(entries[0].nodes, Some(vec!["EcuA".to_string()]));
        assert_eq!(entries[0].monitored_nodes, Some(vec!["NodeB".to_string()]));
        assert!(entries[0].channel_map.is_none());

        assert_eq!(
            entries[1].path,
            directory.join("net").join("Main.arxml").to_string_lossy()
        );
        assert_eq!(entries[1].chn, 1);
        assert_eq!(entries[1].arxml_channel.as_deref(), Some("ChanA"));
        assert_eq!(entries[1].channel_map, Some(vec![("ChanA".to_string(), 1)]));
        assert!(entries[1].nodes.is_none());

        let options = entries[0].to_add_options(false);
        assert!(!options.cache);
        assert!(options.channel.is_none());
        assert_eq!(options.nodes, Some(vec!["EcuA".to_string()]));
        assert_eq!(options.monitored_nodes, Some(vec!["NodeB".to_string()]));
        assert_eq!(options.dbc_dir, Some(directory.join("dbc")));
        assert_eq!(options.extra_buses, vec!["ChanB".to_string()]);

        let options = entries[1].to_add_options(true);
        assert!(options.cache);
        assert_eq!(options.channel.as_deref(), Some("ChanA"));
        assert_eq!(options.channel_map, Some(vec![("ChanA".to_string(), 1)]));
    }

    #[test]
    fn load_databases_feeds_manager_and_reports_problems() {
        let directory = temp_dir("autoload");
        let mut project = Project::new("x");
        project.path = Some(directory.join("demo.bsp"));
        fs::write(directory.join("Main.dbc"), DBC_TEXT).unwrap();
        fs::write(directory.join("Broken.kcd"), "<xml/>").unwrap();
        project.databases.push(json!({
            "path": "Main.dbc",
            "channel": 1,
            "nodes": ["EcuA"],
            "monitored_nodes": ["EcuB"],
        }));
        project
            .databases
            .push(json!({"path": "missing.dbc", "channel": 0}));
        project
            .databases
            .push(json!({"path": "Broken.kcd", "channel": 0}));

        let mut manager = DatabaseManager::new();
        let warnings = load_databases_with(&project, &mut manager, false, |_| {});
        assert_eq!(manager.len(), 2, "缺失的文件不进管理器");
        assert_eq!(manager.endpoints(), vec![0, 1]);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings[0].contains("missing.dbc"));
        assert!(warnings[1].contains("加载失败") && warnings[1].contains("Broken.kcd"));

        let database = manager.database(0).expect("第一条应已加载");
        assert!(database.load_error.is_none(), "{:?}", database.load_error);
        assert_eq!(database.chn, 1);
        assert!(database.message_by_name("FrameOut").is_some());
        assert_eq!(database.node_role("EcuA"), "simulated");
        assert_eq!(database.node_role("EcuB"), "monitored");
        assert!(manager.database(1).unwrap().load_error.is_some());
    }
}
