use std::path::PathBuf;

/// 一次加载读到了哪些来源。只记录来源不记录生效值：值里可能有 secret。
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ConfigSources {
    pub environment: String,
    pub environment_source: EnvironmentOrigin,
    /// 读到了 `environments/<环境>` 目录或 `.env.<环境>`。
    pub environment_overlay: bool,
    /// 只在读文件开启且目录存在时为 `Some`。
    pub config_dir: Option<PathBuf>,
    /// 按合并顺序排列，后面的文件覆盖前面的同名 key。
    pub files: Vec<PathBuf>,
    pub dotenv: Vec<PathBuf>,
    /// dotenv 文件里既不是 `KXED__` 配置也不是环境选择器的键名，框架不读取它们。
    pub dotenv_ignored: Vec<String>,
    pub process_environment: bool,
    /// 读入的加密配置文件 `<config-dir>/credentials/<environment>.toml.enc`。
    pub credentials: Option<PathBuf>,
    /// 经 `CREDENTIALS_DIRECTORY` 或 `KXED__*_FILE` 读入的机密文件路径（只记录路径不记录值）。
    pub secret_files: Vec<PathBuf>,
    pub(super) credential_keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvironmentOrigin {
    Builder,
    Process,
    Dotenv,
    Default,
}

impl ConfigSources {
    /// 没有显式选环境却读到了环境 overlay：自行打包的部署漏设 `KXED_ENV` 时，开发用的 local overlay 会静默生效。
    pub fn has_implicit_environment_overlay(&self) -> bool {
        self.environment_source == EnvironmentOrigin::Default && self.environment_overlay
    }

    /// `path`（点分、不带数组下标）由加密配置文件写出或在它写出的键下面；`config show` 把这些值按 secret 隐藏。
    #[doc(hidden)]
    pub fn is_credential(&self, path: &str) -> bool {
        self.credential_keys.iter().any(|key| {
            path.get(..key.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(key))
                && matches!(path.as_bytes().get(key.len()), None | Some(b'.' | b'['))
        })
    }
}

impl EnvironmentOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Builder => "builder",
            Self::Process => "process",
            Self::Dotenv => "dotenv",
            Self::Default => "default",
        }
    }
}
