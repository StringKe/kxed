use crate::task::TaskOptionsError;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

pub const MAX_AFFINITY_NAMESPACE_BYTES: usize = 256;
pub const MAX_AFFINITY_KEY_BYTES: usize = 256;

/// 远端执行请求信封中 `TaskAffinity` 的最大字节开销（`Option` 标签加两段变长长度前缀与满额内容），声明期从单帧上限中预留。
pub const AFFINITY_ENVELOPE_OVERHEAD: usize =
    1 + (2 + MAX_AFFINITY_NAMESPACE_BYTES) + (2 + MAX_AFFINITY_KEY_BYTES);

/// 任务执行亲和路由键：宿主按与 Resident 一致的 HRW 哈希算法选定目标节点，使同键任务与对应实体落于同一进程（`namespace` 取 `Resident::NAME`）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TaskAffinity {
    namespace: Cow<'static, str>,
    key: Bytes,
}

impl TaskAffinity {
    /// 构造经边界校验的亲和键：`namespace` 须为非空 ASCII（`<= 256` 字节），`key` 须为非空合法 UTF-8（`<= 256` 字节）。
    pub fn new(namespace: &'static str, key: impl Into<Bytes>) -> Result<Self, TaskOptionsError> {
        Self::checked(Cow::Borrowed(namespace), key.into())
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn key(&self) -> &Bytes {
        &self.key
    }

    /// 返回在构造期已完成 UTF-8 校验的键值切片，供 HRW 放置摘要计算直接使用。
    pub fn key_str(&self) -> &str {
        std::str::from_utf8(&self.key).expect("affinity key is validated as UTF-8 at construction")
    }

    /// 校验命名空间与键值边界；错误类型不含原始实体 ID 以防泄露业务标识。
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
        // HRW 放置摘要接收 `&str`，构造期拒绝非 UTF-8 键值以避免运行期选路分叉。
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
        // 反序列化时执行与本地构造相同的边界与 UTF-8 校验。
        let wire = AffinityWire::deserialize(deserializer)?;
        Self::checked(Cow::Owned(wire.namespace), wire.key).map_err(serde::de::Error::custom)
    }
}
