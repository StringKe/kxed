use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

/// `object_store.local.*`：本机目录后端。写了这一段，[`ObjectStorePlugin::new`](crate::object_store::ObjectStorePlugin::new) 就把对象存到 `root` 下，跳过 `object_store.s3`；两段同时配置时预检与 build 同样失败。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct LocalStoreConfig {
    /// 对象根目录，相对路径按进程工作目录解析，start 时不存在就创建。
    pub root: String,
}

kxed_core::config_section!(
    LocalStoreConfig,
    owners = [crate::object_store::ObjectStorePlugin]
);

impl ConfigSection for LocalStoreConfig {
    const NAMESPACE: &'static str = "object_store.local";

    fn defaults() -> Value {
        json!({ "root": "" })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.root.trim().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "root is required".to_string(),
            });
        }
        Ok(())
    }
}
