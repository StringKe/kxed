use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 异步守卫与回调统一的 Box Future 类型。
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 守卫函数上下文，包含当前实例状态、事件与业务载荷。
#[derive(Clone, Debug)]
pub struct GuardCtx<'a, S, E, C> {
    pub machine: &'a str,
    pub entity_id: &'a str,
    pub from: &'a S,
    pub event: &'a E,
    pub to: &'a S,
    pub version: u64,
    pub data: &'a C,
    pub actor: Option<&'a str>,
    pub metadata: &'a serde_json::Value,
}

/// 转移完成后传给异步后置回调的事件载荷。
#[derive(Clone, Debug)]
pub struct AfterTransitionEvent<S, E, C> {
    pub machine: String,
    pub entity_id: String,
    pub from: S,
    pub to: S,
    pub event: E,
    pub version: u64,
    pub data: C,
    pub actor: Option<String>,
    pub metadata: serde_json::Value,
    pub occurred_at_unix_ms: i64,
    pub idempotent_replay: bool,
}

/// 同步或异步守卫判定函数；返回 `Err(reason)` 表示拒绝流转。
pub type TransitionGuard<S, E, C> = Arc<
    dyn for<'a> Fn(GuardCtx<'a, S, E, C>) -> BoxFuture<'a, Result<(), String>> + Send + Sync,
>;

/// 状态成功落盘后触发的异步副作用回调。
pub type AfterTransitionHook<S, E, C> = Arc<
    dyn Fn(AfterTransitionEvent<S, E, C>) -> BoxFuture<'static, Result<(), String>> + Send + Sync,
>;

/// 触发一次状态转移时的附加选项。
#[derive(Clone, Debug, Default)]
pub struct FireOptions<C = serde_json::Value> {
    /// 可选幂等键，相同键重放时直接返回上次转移结果。
    pub idempotency_key: Option<String>,
    /// 操作人或触发来源标识，写入审计日志。
    pub actor: Option<String>,
    /// 附加审计元数据。
    pub metadata: serde_json::Value,
    /// 可选的上下文更新闭包（将在守卫通过后、落盘前应用）。
    pub next_data: Option<C>,
    /// 期望的当前版本号；省略时使用刚读取到的版本执行 CAS。
    pub expected_version: Option<u64>,
}

impl<C> FireOptions<C> {
    /// 构造默认触发选项。
    pub fn new() -> Self {
        Self {
            idempotency_key: None,
            actor: None,
            metadata: serde_json::Value::Null,
            next_data: None,
            expected_version: None,
        }
    }

    /// 设置幂等键。
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    /// 设置操作者标识。
    pub fn with_actor(mut self, actor: impl Into<String>) -> Self {
        self.actor = Some(actor.into());
        self
    }

    /// 设置审计元数据。
    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = metadata;
        self
    }

    /// 随本次转移一并更新持久化上下文数据。
    pub fn with_next_data(mut self, data: C) -> Self {
        self.next_data = Some(data);
        self
    }

    /// 显式指定乐观锁期望版本号。
    pub fn with_expected_version(mut self, version: u64) -> Self {
        self.expected_version = Some(version);
        self
    }
}

/// 一次状态转移成功后的返回结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitionOutcome<S, E, C> {
    pub machine: String,
    pub entity_id: String,
    pub from: S,
    pub to: S,
    pub event: E,
    pub version: u64,
    pub data: C,
    pub occurred_at_unix_ms: i64,
    /// 为 `true` 表示本次命中幂等键直接重放了历史结果，未重新落盘。
    pub idempotent_replay: bool,
}
