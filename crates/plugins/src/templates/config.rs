use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct TemplatesConfig {
    /// 相对路径按进程工作目录解析，start 时规范化为绝对路径。
    pub dir: PathBuf,
    /// 后台线程按间隔检查目录变化，有变化时下一次渲染重建 `Environment`，需要 crate feature `autoreload`。
    pub autoreload: bool,
}

kxed_core::config_section!(
    TemplatesConfig,
    owners = [crate::templates::TemplatesPlugin],
    cluster_consistent = ["dir"]
);

impl ConfigSection for TemplatesConfig {
    const NAMESPACE: &'static str = "templates";

    fn defaults() -> Value {
        json!({
            "dir": "templates",
            "autoreload": false
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.dir.as_os_str().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "dir must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}
