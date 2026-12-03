use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// `templates.sites.<namespace>`：按站点命名空间声明的独立模板目录、品牌错误页目录与回退策略。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SiteTemplatesConfig {
    /// 站点专属模板目录；相对路径按进程工作目录解析，start 时规范化为绝对路径。
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// 站点专属错误页目录（相对于站点或基础模板根）。
    #[serde(default)]
    pub error_pages: Option<String>,
    /// 站点模板未命中时是否回退基础模板目录，默认 `true`。
    #[serde(default = "default_fallback_to_default")]
    pub fallback_to_default: bool,
}

impl Default for SiteTemplatesConfig {
    fn default() -> Self {
        Self {
            dir: None,
            error_pages: None,
            fallback_to_default: true,
        }
    }
}

fn default_fallback_to_default() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[non_exhaustive]
pub struct TemplatesConfig {
    /// 相对路径按进程工作目录解析，start 时规范化为绝对路径。
    pub dir: PathBuf,
    /// 后台线程按间隔检查目录变化，有变化时下一次渲染重建 `Environment`，需要 crate feature `autoreload`。
    pub autoreload: bool,
    /// 按站点命名空间配置的独立模板目录与错误页设置（`[templates.sites.<namespace>]`）。
    #[serde(default)]
    pub sites: BTreeMap<String, SiteTemplatesConfig>,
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
            "autoreload": false,
            "sites": {}
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.dir.as_os_str().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "dir must not be empty".to_owned(),
            });
        }
        for (namespace, site) in &self.sites {
            if namespace.trim().is_empty() {
                return Err(ConfigError::Section {
                    namespace: Self::NAMESPACE,
                    message: "sites key must not be empty".to_owned(),
                });
            }
            if let Some(dir) = &site.dir {
                if dir.as_os_str().is_empty() {
                    return Err(ConfigError::Section {
                        namespace: Self::NAMESPACE,
                        message: format!("sites.{namespace}.dir must not be empty"),
                    });
                }
            }
        }
        Ok(())
    }
}
