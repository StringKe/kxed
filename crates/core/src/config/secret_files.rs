//! 免明文 `.env` 落盘的机密文件注入：`CREDENTIALS_DIRECTORY`（systemd `LoadCredential=`）与 `KXED__*_FILE`。

use super::credentials::KEY_VARIABLE;
use super::error::ConfigError;
use super::selector::os_string;
use crate::SecretString;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// systemd `LoadCredential=` / `LoadCredentialEncrypted=` 注入的只读凭据目录环境变量。
pub(super) const CREDENTIALS_DIR_VAR: &str = "CREDENTIALS_DIRECTORY";
/// `KXED_CREDENTIALS_KEY` 的文件指针变体，便于 Docker/K8s/systemd 免明文传递主密钥。
pub(super) const KEY_FILE_VARIABLE: &str = "KXED_CREDENTIALS_KEY_FILE";
/// 单个机密文件读取上限，防止误指向大文件撑爆内存。
pub(super) const MAX_SECRET_FILE_BYTES: u64 = 64 * 1024;

const KXED_PREFIX: &str = "KXED__";
const FILE_SUFFIX: &str = "_FILE";

/// 从 `CREDENTIALS_DIRECTORY` 或 `KXED__*_FILE` 解析出的键值对、来源文件路径与需要脱敏的键路径。
#[derive(Default)]
pub(super) struct SecretFileLayer {
    pub(super) env_map: config::Map<String, String>,
    pub(super) files: Vec<PathBuf>,
    pub(super) keys: Vec<String>,
}

/// 进程环境快照：`KXED__*`（已剔除 `*_FILE`）与经 `KXED__*_FILE` 读取出的值分开收集，并在冲突时 fail-closed。
pub(super) struct ProcessEnvResult {
    pub(super) env_map: config::Map<String, String>,
    pub(super) files: Vec<PathBuf>,
    pub(super) keys: Vec<String>,
}

/// 解析 `CREDENTIALS_DIRECTORY` 目录路径（builder 显式值优先于进程环境变量）。
pub(super) fn resolve_credentials_dir(
    configured: Option<&Path>,
    process_environment: bool,
) -> Result<Option<PathBuf>, ConfigError> {
    if let Some(dir) = configured {
        return Ok(Some(dir.to_path_buf()));
    }
    if !process_environment {
        return Ok(None);
    }
    let Some(raw) = std::env::var_os(CREDENTIALS_DIR_VAR) else {
        return Ok(None);
    };
    let text = os_string(CREDENTIALS_DIR_VAR, raw)?;
    Ok((!text.is_empty()).then(|| PathBuf::from(text)))
}

/// 从 `KXED_CREDENTIALS_KEY_FILE` 或 `CREDENTIALS_DIRECTORY/KXED_CREDENTIALS_KEY` 回退解析加密配置主密钥。
pub(super) fn resolve_credentials_key_fallback(
    process_environment: bool,
    credentials_dir: Option<&Path>,
) -> Result<Option<SecretString>, ConfigError> {
    if process_environment {
        if let Some(raw) = std::env::var_os(KEY_FILE_VARIABLE) {
            let path_text = os_string(KEY_FILE_VARIABLE, raw)?;
            if !path_text.is_empty() {
                let value = read_secret_file(KEY_FILE_VARIABLE, Path::new(&path_text))?;
                return Ok((!value.is_empty()).then(|| SecretString::from(value)));
            }
        }
    }
    let Some(dir) = credentials_dir else {
        return Ok(None);
    };
    let key_path = dir.join(KEY_VARIABLE);
    if !super::source::present(&key_path)? {
        return Ok(None);
    }
    let value = read_secret_file(KEY_VARIABLE, &key_path)?;
    Ok((!value.is_empty()).then(|| SecretString::from(value)))
}

/// 扫描 `CREDENTIALS_DIRECTORY` 顶层常规文件：仅读取 `KXED__*` 命名的凭据文件，其余凭据静默忽略。
pub(super) fn load_credentials_dir(dir: &Path) -> Result<SecretFileLayer, ConfigError> {
    let entries = fs::read_dir(dir).map_err(|source| ConfigError::Read {
        path: dir.to_path_buf(),
        source,
    })?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| ConfigError::Read {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(KXED_PREFIX) || name.len() == KXED_PREFIX.len() {
            continue;
        }
        let meta = fs::metadata(&path).map_err(|source| ConfigError::Read {
            path: path.clone(),
            source,
        })?;
        if !meta.is_file() {
            continue;
        }
        paths.push((name, path));
    }
    paths.sort_by(|left, right| left.0.cmp(&right.0));
    let mut layer = SecretFileLayer::default();
    for (name, path) in paths {
        let value = read_secret_file(&name, &path)?;
        layer.keys.push(env_name_to_key_path(&name));
        layer.env_map.insert(name, value);
        layer.files.push(path);
    }
    Ok(layer)
}

/// 从给定环境变量迭代器解析 `KXED__*` 与 `KXED__*_FILE`：同名直接变量与 `*_FILE` 同时非空时 fail-closed。
pub(super) fn load_process_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<ProcessEnvResult, ConfigError> {
    let mut direct: BTreeMap<String, String> = BTreeMap::new();
    let mut file_vars: BTreeMap<String, (String, String)> = BTreeMap::new();

    for (raw_key, raw_value) in vars {
        let Some(key) = raw_key.to_str() else {
            continue;
        };
        if !key.starts_with(KXED_PREFIX) {
            continue;
        }
        let value = os_string(key, raw_value)?;
        if let Some(target) = strip_file_suffix(key) {
            if value.is_empty() {
                return Err(ConfigError::SecretFile {
                    variable: key.to_owned(),
                    path: None,
                    message: "secret file path must not be empty".to_owned(),
                });
            }
            file_vars.insert(target.to_owned(), (key.to_owned(), value));
        } else {
            direct.insert(key.to_owned(), value);
        }
    }

    let mut env_map = config::Map::new();
    let mut files = Vec::new();
    let mut keys = Vec::new();

    for (target, (file_var, path_str)) in file_vars {
        if direct.get(&target).is_some_and(|value| !value.is_empty()) {
            return Err(ConfigError::EnvFileConflict {
                variable: target,
                file_variable: file_var,
            });
        }
        let path = PathBuf::from(&path_str);
        let secret = read_secret_file(&file_var, &path)?;
        keys.push(env_name_to_key_path(&target));
        env_map.insert(target, secret);
        files.push(path);
    }

    for (key, value) in direct {
        env_map.entry(key).or_insert(value);
    }

    Ok(ProcessEnvResult {
        env_map,
        files,
        keys,
    })
}

/// 读取单个机密文件：受 64 KiB 上限保护，仅剥离末尾单个 `\n` 或 `\r\n`，错误消息绝不回显文件内容。
pub(super) fn read_secret_file(variable: &str, path: &Path) -> Result<String, ConfigError> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_SECRET_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() as u64 > MAX_SECRET_FILE_BYTES {
        return Err(ConfigError::SecretFile {
            variable: variable.to_owned(),
            path: Some(path.to_path_buf()),
            message: format!("exceeds maximum allowed size of {MAX_SECRET_FILE_BYTES} bytes"),
        });
    }
    let text = String::from_utf8(bytes).map_err(|_| ConfigError::SecretFile {
        variable: variable.to_owned(),
        path: Some(path.to_path_buf()),
        message: "secret file must contain valid UTF-8".to_owned(),
    })?;
    Ok(strip_single_trailing_newline(text))
}

/// 自身语义就是「文件路径」而非机密文件注入后缀的内置配置键。
const LITERAL_FILE_PATH_VARS: &[&str] = &["KXED__SERVER__ADDR_FILE"];

fn strip_file_suffix(key: &str) -> Option<&str> {
    if LITERAL_FILE_PATH_VARS.contains(&key) {
        return None;
    }
    let target = key.strip_suffix(FILE_SUFFIX)?;
    (target.len() > KXED_PREFIX.len() && !target.ends_with("__")).then_some(target)
}

fn strip_single_trailing_newline(mut text: String) -> String {
    if text.ends_with('\n') {
        text.pop();
        if text.ends_with('\r') {
            text.pop();
        }
    }
    text
}

/// `KXED__DATABASE__URL` -> `database.url`，与 `config show` 的 `is_credential` 匹配口径一致。
pub(super) fn env_name_to_key_path(name: &str) -> String {
    name.strip_prefix(KXED_PREFIX)
        .unwrap_or(name)
        .split("__")
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(".")
}
