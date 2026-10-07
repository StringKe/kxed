//! `livecell.uploads.*`：上传在共享对象存储里的 key 前缀与单次请求上限。连接参数归
//! `object_store.s3.*`；`LivecellPlugin::object_store_uploads` 打开后前缀非法让 build 失败。

use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectStoreUploadSettings {
    /// 对象 key 的前缀段，上传落在 `<prefix>/<page>/<uuid>-<name>`。
    pub prefix: String,
    /// 单次存储请求的上限，超时按存储暂不可用回 503。
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
}

kxed_core::config_section!(
    ObjectStoreUploadSettings,
    plugins = [crate::LivecellPlugin],
    cluster_consistent = ["prefix"]
);

impl ConfigSection for ObjectStoreUploadSettings {
    const NAMESPACE: &'static str = "livecell.uploads";

    fn defaults() -> Value {
        json!({
            "prefix": "uploads",
            "timeout": "10s"
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if super::prefix_path(&self.prefix).is_err() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "prefix must be a non-empty object path without `.` or `..` segments"
                    .to_string(),
            });
        }
        ConfigError::ensure_duration_range(
            Self::NAMESPACE,
            "timeout",
            self.timeout,
            Duration::from_secs(1),
            Duration::from_secs(300),
        )
    }
}
