//! 程序元信息：上位机版本与协议版本。
//!
//! 上位机与固件分开管理、互不绑定：固件版本由设备在 HELLO_ACK 里上报，
//! 这里不写死 —— 同一个上位机要能连不同版本的固件。

pub const APP_NAME: &str = "BusSpyTool";
pub const DEVICE_NAME: &str = "ESP32-BusSpyTool";
pub const COMPANY: &str = "BusSpy";
pub const AUTHOR: &str = "Jacky Yin";
pub const AUTHOR_EMAIL: &str = "jackhuan@icloud.com";
pub const DESCRIPTION: &str = "多总线分析与仿真工程（通道能力由设备上报）";
pub const PROTOCOL_NAME: &str = "BSTP";
pub const PROTOCOL_VERSION: u8 = 1;
pub const VERSION_LABEL: &str = "开发版";
pub const HOST_VERSION_FILE: &str = "HOST_VERSION";

/// 与仓库根目录 `HOST_VERSION` 文件保持一致；底部测试会在文件存在时核对，
/// 防止改了一处忘了另一处。打包后取不到该文件，测试直接跳过。
pub const HOST_VERSION: &str = "1.4.0.8";

pub fn host_version_text() -> &'static str {
    if HOST_VERSION.is_empty() {
        VERSION_LABEL
    } else {
        HOST_VERSION
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn host_version_matches_repo_file() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../")
            .join(HOST_VERSION_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        assert_eq!(
            text.trim(),
            HOST_VERSION,
            "{} 与 meta::HOST_VERSION 不一致，两处要一起改",
            path.display()
        );
    }
}
