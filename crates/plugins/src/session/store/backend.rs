use crate::session::SessionKey;
use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use time::OffsetDateTime;
use tower_sessions_core::session_store;

/// 会话记录的归属分池，隔离匿名访客流量与已登录用户的容量和存活上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionClass {
    /// 未认证访客会话，受 `session.anonymous.ttl` 与匿名容量池约束。
    Anonymous,
    /// 已认证用户会话，使用完整会话期限与已认证容量池。
    Authenticated,
}

/// 经大小校验与序列化后待写入 [`SessionBackend`] 的会话记录。
#[derive(Clone, Debug)]
pub struct StoredRecord {
    /// 已通过 `session.max_record_bytes` 检查的 JSON 字节。
    pub bytes: Vec<u8>,
    /// 记录的过期时刻。
    pub expiry: OffsetDateTime,
    /// 记录所属的会话分池。
    pub class: SessionClass,
}

/// [`SessionBackend::load`] 的原始字节读取结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadedRecord {
    /// 记录不存在或已过期。
    Missing,
    /// 原始字节超过 `max_bytes` 上限，后端无需将完整内容读入内存。
    Oversized,
    /// 未超限的已编码记录字节。
    Encoded(Vec<u8>),
}

/// 自定义会话存储的字节级后端接口，由 [`crate::session::SessionRecords`] 统一负责编解码、大小门禁与超时控制。
/// 方法仅接收摘要键 [`SessionKey`]，不接触客户端 Cookie 明文；调用超时取消时实现不得残留半写状态。
pub trait SessionBackend: Debug + Send + Sync + 'static {
    /// 仅当 `key` 尚不存在或已过期时写入并返回 `true`；键冲突返回 `false`，由上层换新 ID 重试。
    fn create(
        &self,
        key: SessionKey,
        record: &StoredRecord,
    ) -> impl Future<Output = session_store::Result<bool>> + Send;

    /// 仅覆盖仍存在且未过期的记录；已删除或过期时忽略写入，防止并发请求恢复已注销的会话。
    fn save(
        &self,
        key: SessionKey,
        record: &StoredRecord,
    ) -> impl Future<Output = session_store::Result<()>> + Send;

    /// 按键读取未过期记录；原始字节长度超过 `max_bytes` 时返回 [`LoadedRecord::Oversized`]。
    fn load(
        &self,
        key: SessionKey,
        max_bytes: usize,
    ) -> impl Future<Output = session_store::Result<LoadedRecord>> + Send;

    /// 删除指定存储键对应的会话记录。
    fn delete(&self, key: SessionKey) -> impl Future<Output = session_store::Result<()>> + Send;

    /// 返回当前未过期的会话记录总数，供 `session stat` 命令展示；不支持计数时返回 `None`。
    fn count(&self) -> impl Future<Output = session_store::Result<Option<u64>>> + Send {
        async { Ok(None) }
    }

    /// 声明后端是否支持服务端按 [`SessionKey`] 回读与单点吊销（如 `SessionReader::read` 与 `SessionReader::delete`）。
    /// 服务端存储后端默认返回 `true`；客户端加密 Cookie 后端无服务端状态，覆写为 `false`。
    fn supports_server_lookup(&self) -> bool {
        true
    }

    /// 声明后端是否实现 [`try_lease`](Self::try_lease) 与 [`release_lease`](Self::release_lease)；未实现而路由挂载 [`crate::session::session_block`] 时启动失败。
    fn supports_lease(&self) -> bool {
        false
    }

    /// 当 `key` 无有效租约时以 `owner` 占用 `lease_duration` 并返回 `true`，已被占用返回 `false`；租约到期自动失效。
    fn try_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> impl Future<Output = session_store::Result<bool>> + Send {
        let _ = (key, owner, lease_duration);
        async { Err(lease_unsupported()) }
    }

    /// 释放 `owner` 当前持有的租约；租约已过期或已被其他请求接手时保持幂等无操作。
    fn release_lease(
        &self,
        key: SessionKey,
        owner: u128,
    ) -> impl Future<Output = session_store::Result<()>> + Send {
        let _ = (key, owner);
        async { Err(lease_unsupported()) }
    }
}

fn lease_unsupported() -> session_store::Error {
    session_store::Error::Backend("this session backend does not implement leases".to_owned())
}

type Boxed<'a, T> = Pin<Box<dyn Future<Output = session_store::Result<T>> + Send + 'a>>;

pub(crate) trait ErasedBackend: Debug + Send + Sync + 'static {
    fn create<'a>(&'a self, key: SessionKey, record: &'a StoredRecord) -> Boxed<'a, bool>;
    fn save<'a>(&'a self, key: SessionKey, record: &'a StoredRecord) -> Boxed<'a, ()>;
    fn load(&self, key: SessionKey, max_bytes: usize) -> Boxed<'_, LoadedRecord>;
    fn delete(&self, key: SessionKey) -> Boxed<'_, ()>;
    fn count(&self) -> Boxed<'_, Option<u64>>;
    fn supports_server_lookup(&self) -> bool;
    fn supports_lease(&self) -> bool;
    fn try_lease(&self, key: SessionKey, owner: u128, lease_duration: Duration) -> Boxed<'_, bool>;
    fn release_lease(&self, key: SessionKey, owner: u128) -> Boxed<'_, ()>;
    fn kind(&self) -> &'static str;
}

impl<B: SessionBackend> ErasedBackend for B {
    fn create<'a>(&'a self, key: SessionKey, record: &'a StoredRecord) -> Boxed<'a, bool> {
        Box::pin(SessionBackend::create(self, key, record))
    }

    fn save<'a>(&'a self, key: SessionKey, record: &'a StoredRecord) -> Boxed<'a, ()> {
        Box::pin(SessionBackend::save(self, key, record))
    }

    fn load(&self, key: SessionKey, max_bytes: usize) -> Boxed<'_, LoadedRecord> {
        Box::pin(SessionBackend::load(self, key, max_bytes))
    }

    fn delete(&self, key: SessionKey) -> Boxed<'_, ()> {
        Box::pin(SessionBackend::delete(self, key))
    }

    fn count(&self) -> Boxed<'_, Option<u64>> {
        Box::pin(SessionBackend::count(self))
    }

    fn supports_server_lookup(&self) -> bool {
        SessionBackend::supports_server_lookup(self)
    }

    fn supports_lease(&self) -> bool {
        SessionBackend::supports_lease(self)
    }

    fn try_lease(&self, key: SessionKey, owner: u128, lease_duration: Duration) -> Boxed<'_, bool> {
        Box::pin(SessionBackend::try_lease(self, key, owner, lease_duration))
    }

    fn release_lease(&self, key: SessionKey, owner: u128) -> Boxed<'_, ()> {
        Box::pin(SessionBackend::release_lease(self, key, owner))
    }

    fn kind(&self) -> &'static str {
        let name = std::any::type_name::<B>();
        let path = name.split('<').next().unwrap_or(name);
        path.rsplit("::").next().unwrap_or(path)
    }
}
