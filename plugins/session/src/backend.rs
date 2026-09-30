use std::fmt::Debug;
use time::OffsetDateTime;
use tower_sessions::session::Id;
use tower_sessions::session_store;

/// record 的归属池。已登录记录与匿名记录分开计容量和存活时间，匿名流量不能挤掉已登录用户。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionClass {
    Anonymous,
    Authenticated,
}

/// 写入 backend 的一条已编码 record。`bytes` 已经过 `session.max_record_bytes` 检查。
#[derive(Clone, Debug)]
pub struct StoredRecord {
    pub bytes: Vec<u8>,
    pub expiry: OffsetDateTime,
    pub class: SessionClass,
}

/// backend 读取结果。backend 只按原始字节长度判断超限，不解码 record。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadedRecord {
    Missing,
    /// 原始字节超过调用方给出的上限；backend 不必把整条 record 读入内存。
    Oversized,
    Encoded(Vec<u8>),
}

/// 字节级存储；编码、大小门禁、匿名存活上限与 `session.backend_timeout_ms` 期限由 `SessionRecords` 负责。
/// 超时的调用 future 被直接丢弃，实现必须能在任意 `.await` 点取消而不留下半写状态。
/// `class` 供按池分配容量的 backend 使用，其他 backend 可以忽略。
#[async_trait::async_trait]
pub trait SessionBackend: Debug + Send + Sync + 'static {
    /// 只在 `id` 尚不存在时写入；已存在返回 `false`，调用方换 id 重试。
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool>;

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()>;

    /// 原始字节超过 `max_bytes` 时返回 `Oversized`。
    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord>;

    async fn delete(&self, id: &Id) -> session_store::Result<()>;
}
