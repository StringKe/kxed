use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};

/// 与 HttpClient 的 `max_in_flight_response_bytes` 缺省相同。
pub(crate) const DEFAULT_READ_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const MIN_READ_BUFFER_BYTES: u64 = 1024 * 1024;
const MAX_READ_BUFFER_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// 配置键与 [`ObjectStorePlugin::read_buffer_bytes`](crate::ObjectStorePlugin::read_buffer_bytes) 共用的范围。
pub(crate) fn check_read_buffer_bytes(bytes: u64) -> Result<(), ConfigError> {
    ConfigError::ensure_range(
        ObjectStoreSettings::NAMESPACE,
        "read_buffer_bytes",
        bytes,
        MIN_READ_BUFFER_BYTES,
        MAX_READ_BUFFER_BYTES,
    )
}

/// `object_store.*`：两种后端共用的调优键。[`ObjectStorePlugin::new`](crate::ObjectStorePlugin::new) 在 start 时把它应用到发布的句柄上，
/// `ObjectStorePlugin::stores` 不读它，额度用 [`ObjectStorePlugin::read_buffer_bytes`](crate::ObjectStorePlugin::read_buffer_bytes) 设置。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectStoreSettings {
    /// 读进内存、尚未被调用方取走的段合计上限，属于 plugin 发布的那一个 `ObjectStores` 句柄。
    pub read_buffer_bytes: u64,
    /// `object_store.s3` 与 `object_store.local` 各归自己的 section 校验，这里只接住整棵子树。
    #[serde(default, rename = "s3")]
    _s3: Value,
    #[serde(default, rename = "local")]
    _local: Value,
}

/// 接住的 `s3` 子树里凭据是明文，Debug 只输出本 section 自己的键。
impl std::fmt::Debug for ObjectStoreSettings {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStoreSettings")
            .field("read_buffer_bytes", &self.read_buffer_bytes)
            .finish_non_exhaustive()
    }
}

kxed_core::config_section!(ObjectStoreSettings, plugins = [crate::ObjectStorePlugin]);

impl ConfigSection for ObjectStoreSettings {
    const NAMESPACE: &'static str = "object_store";

    fn defaults() -> Value {
        json!({ "read_buffer_bytes": DEFAULT_READ_BUFFER_BYTES })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        check_read_buffer_bytes(self.read_buffer_bytes)
    }
}
