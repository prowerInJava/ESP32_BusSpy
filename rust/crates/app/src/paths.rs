//! 运行期要写入的目录：目前只有界面偏好文件。
//!
//! 优先用 exe 所在目录，运维就地能看；exe 放在只读位置时回落到
//! `%LOCALAPPDATA%\BusSpyTool`，否则界面会在启动时静默失败。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use busspy_core::meta;

fn probe_writable(directory: &Path) -> bool {
    if fs::create_dir_all(directory).is_err() {
        return false;
    }
    let probe = directory.join(".write_probe");
    match fs::write(&probe, b"") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn writable_dir() -> &'static Path {
    static CACHE: OnceLock<PathBuf> = OnceLock::new();
    CACHE.get_or_init(|| {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(meta::APP_NAME);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        for candidate in exe_dir.into_iter().chain(std::iter::once(local.clone())) {
            if probe_writable(&candidate) {
                return candidate;
            }
        }
        local
    })
}

pub fn settings_file() -> PathBuf {
    writable_dir().join("settings.json")
}
