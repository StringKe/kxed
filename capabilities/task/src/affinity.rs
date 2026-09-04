use crate::TaskOptionsError;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

pub const MAX_AFFINITY_NAMESPACE_BYTES: usize = 256;
pub const MAX_AFFINITY_KEY_BYTES: usize = 256;

/// 远端请求信封里 affinity 的最坏占用：1 字节 `Option` 判别式，加 namespace 与
/// key 各自的 postcard varint 长度前缀（满额 256 为 2 字节）与满额内容。
/// 声明期从跨进程帧上限里扣掉它，满额 payload 带上 affinity 才不会在远端超帧。
pub const AFFINITY_ENVELOPE_OVERHEAD: usize =
    1 + (2 + MAX_AFFINITY_NAMESPACE_BYTES) + (2 + MAX_AFFINITY_KEY_BYTES);

/// 业务声明的放置亲和 key：facade 用与 Resident 相同的 HRW 判据算出目标进程，
/// 同一个 key 的 Task 与同名 Resident 实体因此落在同一进程，房间结算不必跨进程
/// 回读状态。`namespace` 取 `Resident::NAMESPACE`，`key` 是实体 id 的字节。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TaskAffinity {
    namespace: Cow<'static, str>,
    key: Bytes,
}

impl TaskAffinity {
    /// `namespace` 必须是非空 ASCII 且不超过 `MAX_AFFINITY_NAMESPACE_BYTES`，
    /// `key` 必须是非空、合法 UTF-8 且不超过 `MAX_AFFINITY_KEY_BYTES`。
    pub fn new(namespace: &'static str, key: impl Into<Bytes>) -> Result<Self, TaskOptionsError> {
        Self::checked(Cow::Borrowed(namespace), key.into())
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn key(&self) -> &Bytes {
        &self.key
    }

    /// 放置 digest 只接受 `&str`，构造期已经把 key 钉成合法 UTF-8，
    /// 这里的解码不可能失败，亲和判定因此没有静默退化的分支。
    pub fn key_str(&self) -> &str {
        std::str::from_utf8(&self.key).expect("affinity key is validated as UTF-8 at construction")
    }

    /// 错误只说明违反了哪一条边界，不带 namespace 或 key 内容：亲和 key 是业务
    /// 实体 id，进日志和跨进程错误里等于把它公开一遍。
    fn checked(namespace: Cow<'static, str>, key: Bytes) -> Result<Self, TaskOptionsError> {
        if namespace.is_empty()
            || !namespace.is_ascii()
            || namespace.len() > MAX_AFFINITY_NAMESPACE_BYTES
        {
            return Err(TaskOptionsError::InvalidAffinityNamespace);
        }
        if key.is_empty() {
            return Err(TaskOptionsError::EmptyAffinityKey);
        }
        if key.len() > MAX_AFFINITY_KEY_BYTES {
            return Err(TaskOptionsError::AffinityKeyTooLong);
        }
        // 放置 digest 的 id 参数是 `&str`：非 UTF-8 的 key 永远算不出与
        // Resident 一致的 digest，构造期拒绝比运行期静默落到别的进程安全。
        if std::str::from_utf8(&key).is_err() {
            return Err(TaskOptionsError::AffinityKeyNotUtf8);
        }
        Ok(Self { namespace, key })
    }
}

#[derive(Serialize)]
struct AffinityRef<'a> {
    namespace: &'a str,
    key: &'a Bytes,
}

#[derive(Deserialize)]
struct AffinityWire {
    namespace: String,
    key: Bytes,
}

impl Serialize for TaskAffinity {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        AffinityRef {
            namespace: &self.namespace,
            key: &self.key,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TaskAffinity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // wire 上的 namespace 不可能是 `'static`，但边界与本地声明必须同一组：
        // 对端发来的越界 affinity 在重建时就被拒绝，而不是带进放置判据。
        let wire = AffinityWire::deserialize(deserializer)?;
        Self::checked(Cow::Owned(wire.namespace), wire.key).map_err(serde::de::Error::custom)
    }
}
