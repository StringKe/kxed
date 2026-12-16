use super::loader::kxed_environment;
use super::source::present;
use super::ConfigError;
use config::builder::DefaultState;
use config::ConfigBuilder;
use std::path::{Path, PathBuf};

pub(super) const ENVIRONMENT_SELECTOR: &str = "KXED_ENV";
pub(super) const CONFIG_DIR_SELECTOR: &str = "KXED_CONFIG_DIR";
pub(super) const ENV_FILE_SELECTOR: &str = "KXED_ENV_FILE";
const SELECTORS: [&str; 3] = [
    ENVIRONMENT_SELECTOR,
    CONFIG_DIR_SELECTOR,
    ENV_FILE_SELECTOR,
];
const CONFIG_PREFIX: &str = "KXED__";

/// 读过一次的 dotenv 文件：`<root>/.env` 先提供环境选择器，再作为配置层加入，不重复读盘。
pub(super) struct DotenvFile {
    path: PathBuf,
    entries: Vec<(String, String)>,
}

impl DotenvFile {
    pub(super) fn read(path: PathBuf) -> Result<Option<Self>, ConfigError> {
        if !present(&path)? {
            return Ok(None);
        }
        Self::read_required(path).map(Some)
    }

    /// 显式指定的 env 文件必须存在且可读；不存在或语法非法均 fail-closed 返回错误。
    pub(super) fn read_required(path: PathBuf) -> Result<Self, ConfigError> {
        let lines = dotenvy::from_path_iter(&path).map_err(|error| dotenv_error(&path, error))?;
        let mut entries = Vec::new();
        for entry in lines {
            let (key, value) = entry.map_err(|error| dotenv_error(&path, error))?;
            entries.push((key, value));
        }
        Ok(Self { path, entries })
    }

    /// 同名键以最后一次出现为准，与配置层的合并顺序一致。
    pub(super) fn selector(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// `.env.<env>` 由选择结果决定读哪一份，它反过来再改选择结果只会自相矛盾。
    pub(super) fn reject_selectors(&self) -> Result<(), ConfigError> {
        match SELECTORS
            .into_iter()
            .find(|name| self.selector(name).is_some())
        {
            Some(name) => Err(ConfigError::EnvironmentSelector {
                path: self.path.clone(),
                name,
            }),
            None => Ok(()),
        }
    }

    /// sqlx 等工具共用 `.env`，非 `KXED__` 的键不报错，只把键名记进 `ignored` 供启动日志列出。
    pub(super) fn add_to(
        &self,
        builder: ConfigBuilder<DefaultState>,
        ignored: &mut Vec<String>,
    ) -> ConfigBuilder<DefaultState> {
        let mut values = config::Map::new();
        for (key, value) in &self.entries {
            let configured = key
                .get(..CONFIG_PREFIX.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(CONFIG_PREFIX));
            if configured {
                values.insert(key.clone(), value.clone());
            } else if !SELECTORS.iter().any(|selector| selector == key) && !ignored.contains(key) {
                ignored.push(key.clone());
            }
        }
        builder.add_source(kxed_environment(Some(values)))
    }

    pub(super) fn into_path(self) -> PathBuf {
        self.path
    }
}

/// 解析错误不回显行内容（可能含 secret），io 错误保留 errno。
fn dotenv_error(path: &Path, error: dotenvy::Error) -> ConfigError {
    match error {
        dotenvy::Error::Io(source) => ConfigError::Read {
            path: path.to_path_buf(),
            source,
        },
        _ => ConfigError::Dotenv {
            path: path.to_path_buf(),
        },
    }
}
