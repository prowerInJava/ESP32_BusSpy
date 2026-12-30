//! 数据库解析结果缓存：键 = 绝对路径 + 大小 + 修改时间 + 版本，文件或机器一变就失效。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::meta;

/// 解析结果结构变化时必须换版本，否则旧缓存会把没有信号定义的报文继续发下来。
pub const CACHE_SCHEMA: u32 = 1;

const ENV_DIR: &str = "BUSSPY_DB_CACHE_DIR";

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    schema: u32,
    kind: String,
    key: String,
    payload: T,
}

/// 文件指纹：大小 + 修改时间（秒与纳秒）。取不到就返回 `None`，不缓存。
pub fn file_stamp(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let (secs, nanos) = match modified.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => (elapsed.as_secs() as i64, elapsed.subsec_nanos()),
        Err(error) => (-(error.duration().as_secs() as i64), 0),
    };
    Some(format!("{}|{secs}.{nanos}", metadata.len()))
}

/// 缓存文件路径。键本身写进文件，命中前再核对一次，哈希撞了也不会串库。
pub fn cache_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{:016x}.json", fnv1a64(key)))
}

pub fn read<T: DeserializeOwned>(dir: &Path, kind: &str, key: &str) -> Option<T> {
    let text = fs::read_to_string(cache_file(dir, key)).ok()?;
    let envelope: Envelope<T> = serde_json::from_str(&text).ok()?;
    if envelope.schema != CACHE_SCHEMA || envelope.kind != kind || envelope.key != key {
        return None;
    }
    Some(envelope.payload)
}

pub fn write<T: Serialize>(dir: &Path, kind: &str, key: &str, payload: &T) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let envelope = Envelope {
        schema: CACHE_SCHEMA,
        kind: kind.to_string(),
        key: key.to_string(),
        payload,
    };
    let Ok(text) = serde_json::to_string(&envelope) else {
        return false;
    };
    let path = cache_file(dir, key);
    let temporary = path.with_extension("json.tmp");
    if fs::write(&temporary, text).is_err() {
        return false;
    }
    fs::rename(&temporary, &path).is_ok()
}

/// 工程目录里的解析快照种类；与解析缓存的 `dbc` / `arxml` 等种类互不混读。
pub const SNAPSHOT_KIND: &str = "snapshot";

/// 按工程里记下的文件路径写快照。快照不依赖原始数据库文件，所以只校验种类与结构版本。
pub fn write_snapshot<T: Serialize>(path: &Path, payload: &T) -> bool {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let envelope = Envelope {
        schema: CACHE_SCHEMA,
        kind: SNAPSHOT_KIND.to_string(),
        key: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        payload,
    };
    let Ok(text) = serde_json::to_string(&envelope) else {
        return false;
    };
    let temporary = path.with_extension("json.tmp");
    if fs::write(&temporary, text).is_err() {
        return false;
    }
    fs::rename(&temporary, path).is_ok()
}

pub fn read_snapshot<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    let envelope: Envelope<T> = serde_json::from_str(&text).ok()?;
    if envelope.schema != CACHE_SCHEMA || envelope.kind != SNAPSHOT_KIND {
        return None;
    }
    Some(envelope.payload)
}

/// 默认缓存目录：`<可写目录>/dbcache`，与 Python 版 `paths.db_cache_dir()` 对齐。
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(ENV_DIR).filter(|value| !value.is_empty()) {
        return PathBuf::from(dir);
    }
    let local = user_data_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    for candidate in exe_dir.into_iter().chain(std::iter::once(local.clone())) {
        if probe_writable(&candidate) {
            return candidate.join("dbcache");
        }
    }
    local.join("dbcache")
}

fn user_data_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local").join("share"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join(meta::APP_NAME)
}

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

fn fnv1a64(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("busspy-dbcache-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trips_payload_and_rejects_foreign_keys() {
        let dir = temp_dir("round-trip");
        assert!(write(&dir, "dbc", "key-a", &vec![1i64, 2, 3]));
        assert_eq!(read::<Vec<i64>>(&dir, "dbc", "key-a"), Some(vec![1, 2, 3]));
        assert!(read::<Vec<i64>>(&dir, "dbc", "key-b").is_none());
        assert!(read::<Vec<i64>>(&dir, "arxml", "key-a").is_none());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_stamp_follows_content_and_mtime() {
        let dir = temp_dir("stamp");
        let path = dir.join("Main.dbc");
        fs::write(&path, "VERSION \"\"").unwrap();
        let first = file_stamp(&path).expect("应有指纹");
        let again = file_stamp(&path).expect("应有指纹");
        assert_eq!(first, again);

        fs::write(&path, "VERSION \"\" BS_").unwrap();
        assert_ne!(first, file_stamp(&path).expect("改内容后指纹要变"));
        assert!(file_stamp(&dir.join("missing.dbc")).is_none());

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn digest_is_stable_and_key_sensitive() {
        assert_eq!(fnv1a64("abc"), fnv1a64("abc"));
        assert_ne!(fnv1a64("abc"), fnv1a64("abd"));
        assert_eq!(
            cache_file(Path::new("d"), "abc"),
            cache_file(Path::new("d"), "abc")
        );
    }
}
