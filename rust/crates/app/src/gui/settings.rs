//! 界面偏好，跟工程文件分开：主题、连接目标、缩放、窗口位置、上次工程。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub conn_mode: String,
    pub target: String,
    pub udp_host: String,
    pub udp_port: u16,
    /// 手动缩放；None 表示跟随系统
    pub ui_scale: Option<f32>,
    pub window_size: Option<[f32; 2]>,
    pub window_pos: Option<[f32; 2]>,
    pub last_project: String,
    pub auto_open_project: bool,
    pub debug_logging: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            conn_mode: "usb".to_string(),
            target: String::new(),
            udp_host: "192.168.4.1".to_string(),
            udp_port: 8000,
            ui_scale: None,
            window_size: None,
            window_pos: None,
            last_project: String::new(),
            auto_open_project: true,
            debug_logging: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = crate::paths::settings_file();
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = crate::paths::settings_file();
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        if let Err(error) = std::fs::write(&path, text) {
            eprintln!("保存设置失败 {}: {error}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_logging_defaults_off() {
        assert!(!Settings::default().debug_logging);
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.debug_logging);
    }
}
