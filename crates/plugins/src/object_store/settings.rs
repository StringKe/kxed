use crate::object_store::disks::{self, DiskConfig};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// 读写两份缓冲额度的缺省，与 HttpClient 的 `max_in_flight_response_bytes` 缺省相同。
pub(crate) const DEFAULT_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
const MIN_BUFFER_BYTES: u64 = 1024 * 1024;
const MAX_BUFFER_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// `read_buffer_bytes` 与 `write_buffer_bytes` 的配置键与 `ObjectStorePlugin::with_*_buffer_bytes` 共用的范围。
pub(crate) fn check_buffer_bytes(key: &'static str, bytes: u64) -> Result<(), ConfigError> {
    ConfigError::ensure_range(
        ObjectStoreConfig::NAMESPACE,
        key,
        bytes,
        MIN_BUFFER_BYTES,
        MAX_BUFFER_BYTES,
    )
}

/// `object_store.*`：各后端共用的调优键、缺省 disk 与具名 disk。`ObjectStorePlugin` 的三个构造器都在 start 时把额度应用到发布的句柄上，代码里的 [`ObjectStorePlugin::with_read_buffer_bytes`](crate::object_store::ObjectStorePlugin::with_read_buffer_bytes) 与 `with_write_buffer_bytes` 覆盖它。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectStoreConfig {
    /// 读进内存、尚未被调用方取走的段合计上限，plugin 发布的缺省存储与各具名 disk 句柄共用这一份。
    pub read_buffer_bytes: u64,
    /// 分片上传缓冲与在途的分片合计上限，同样由发布的全部句柄共用。
    pub write_buffer_bytes: u64,
    /// 非空时 `ctx.object_store()` 取这个具名 disk，忽略顶层 `object_store.s3` 与 `object_store.local`。
    #[serde(default)]
    pub(crate) default: String,
    #[serde(default)]
    pub(crate) disks: BTreeMap<String, DiskConfig>,
    /// `object_store.s3` 与 `object_store.local` 各归自己的 section 校验，这里只接住整棵子树。
    #[serde(default, rename = "s3")]
    _s3: Value,
    #[serde(default, rename = "local")]
    _local: Value,
}

/// 接住的 `s3` 子树里凭据是明文，Debug 只输出本 section 自己的键。
impl std::fmt::Debug for ObjectStoreConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ObjectStoreConfig")
            .field("read_buffer_bytes", &self.read_buffer_bytes)
            .field("write_buffer_bytes", &self.write_buffer_bytes)
            .field("default", &self.default)
            .field("disks", &self.disks)
            .finish_non_exhaustive()
    }
}

kxed_core::config_section!(
    ObjectStoreConfig,
    owners = [crate::object_store::ObjectStorePlugin],
    cluster_consistent = [
        "default",
        "disks.*.mirror_to",
        "disks.*.mirror_policy",
        "disks.*.prefix",
        "disks.*.read_only",
        "disks.*.s3.bucket",
        "disks.*.s3.region",
        "disks.*.s3.endpoint"
    ],
    secret_keys = ["disks.*.s3.access_key_id", "disks.*.s3.secret_access_key"]
);

impl ConfigSection for ObjectStoreConfig {
    const NAMESPACE: &'static str = "object_store";

    fn defaults() -> Value {
        json!({
            "read_buffer_bytes": DEFAULT_BUFFER_BYTES,
            "write_buffer_bytes": DEFAULT_BUFFER_BYTES
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        check_buffer_bytes("read_buffer_bytes", self.read_buffer_bytes)?;
        check_buffer_bytes("write_buffer_bytes", self.write_buffer_bytes)?;
        disks::validate(&self.disks, &self.default)
    }
}
