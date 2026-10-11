use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;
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

/// 字节级存储，实现方把方法写成 `async fn`；编码、大小门禁、匿名存活上限与 `session.backend_timeout` 期限由 `SessionRecords` 负责。
/// 超时的调用 future 被直接丢弃，实现必须能在任意 `.await` 点取消而不留下半写状态。
/// `class` 供按池分配容量的 backend 使用，其他 backend 可以忽略。
pub trait SessionBackend: Debug + Send + Sync + 'static {
    /// 只在 `id` 尚不存在时写入；已存在返回 `false`，调用方换 id 重试。
    fn create(
        &self,
        id: &Id,
        record: &StoredRecord,
    ) -> impl Future<Output = session_store::Result<bool>> + Send;

    fn save(
        &self,
        id: &Id,
        record: &StoredRecord,
    ) -> impl Future<Output = session_store::Result<()>> + Send;

    /// 原始字节超过 `max_bytes` 时返回 `Oversized`。
    fn load(
        &self,
        id: &Id,
        max_bytes: usize,
    ) -> impl Future<Output = session_store::Result<LoadedRecord>> + Send;

    fn delete(&self, id: &Id) -> impl Future<Output = session_store::Result<()>> + Send;

    /// 未过期的 record 数，`session stat` 用；`None` 表示不支持计数。代价因后端而异，见各实现。
    fn count(&self) -> impl Future<Output = session_store::Result<Option<u64>>> + Send {
        async { Ok(None) }
    }
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = session_store::Result<T>> + Send + 'a>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，`SessionRecords` 经这一层装箱持有 backend。
pub(crate) trait ErasedBackend: Debug + Send + Sync + 'static {
    fn create<'a>(&'a self, id: &'a Id, record: &'a StoredRecord) -> Boxed<'a, bool>;
    fn save<'a>(&'a self, id: &'a Id, record: &'a StoredRecord) -> Boxed<'a, ()>;
    fn load<'a>(&'a self, id: &'a Id, max_bytes: usize) -> Boxed<'a, LoadedRecord>;
    fn delete<'a>(&'a self, id: &'a Id) -> Boxed<'a, ()>;
    fn count(&self) -> Boxed<'_, Option<u64>>;
    /// 实现类型的短名，`session stat` 的 backend 列。
    fn kind(&self) -> &'static str;
}

impl<B: SessionBackend> ErasedBackend for B {
    fn create<'a>(&'a self, id: &'a Id, record: &'a StoredRecord) -> Boxed<'a, bool> {
        Box::pin(SessionBackend::create(self, id, record))
    }

    fn save<'a>(&'a self, id: &'a Id, record: &'a StoredRecord) -> Boxed<'a, ()> {
        Box::pin(SessionBackend::save(self, id, record))
    }

    fn load<'a>(&'a self, id: &'a Id, max_bytes: usize) -> Boxed<'a, LoadedRecord> {
        Box::pin(SessionBackend::load(self, id, max_bytes))
    }

    fn delete<'a>(&'a self, id: &'a Id) -> Boxed<'a, ()> {
        Box::pin(SessionBackend::delete(self, id))
    }

    fn count(&self) -> Boxed<'_, Option<u64>> {
        Box::pin(SessionBackend::count(self))
    }

    fn kind(&self) -> &'static str {
        let name = std::any::type_name::<B>();
        let path = name.split('<').next().unwrap_or(name);
        path.rsplit("::").next().unwrap_or(path)
    }
}
