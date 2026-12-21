//! 状态机标准脱敏事件类型与发射辅助：仅暴露安全元信息，不泄露业务载荷 `data`、`metadata` 或原始 `idempotency_key`。

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

const BROADCAST_CAPACITY: usize = 128;

/// 状态机生命周期与转移事件类别。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateMachineEventKind {
    /// 创建了新实例。
    Created,
    /// 实例发生状态转移（含幂等重放标记）。
    Transitioned,
    /// 转移因守卫、规则或版本冲突被拒绝。
    Rejected,
}

/// 状态机脱敏事件载荷（不含业务 `data`、`metadata` 与原始幂等键；敏感操作人标识自动脱敏）。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.state_machine.transition")
)]
#[cfg_attr(
    not(any(feature = "domain-events", feature = "i18n-db")),
    derive(Serialize, Deserialize)
)]
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateMachineTransitionEvent {
    pub kind: StateMachineEventKind,
    pub machine: String,
    pub entity_id_redacted: String,
    pub from_state: Option<String>,
    pub to_state: String,
    pub event: Option<String>,
    pub version: u64,
    pub actor_redacted: Option<String>,
    pub has_idempotency_key: bool,
    pub idempotent_replay: bool,
    pub occurred_at_unix_ms: i64,
}

impl StateMachineTransitionEvent {
    /// 构造实例创建脱敏事件。
    pub fn created(
        machine: impl Into<String>,
        entity_id: &str,
        initial_state: impl Into<String>,
        version: u64,
        occurred_at_unix_ms: i64,
    ) -> Self {
        Self {
            kind: StateMachineEventKind::Created,
            machine: machine.into(),
            entity_id_redacted: redact_identifier(entity_id),
            from_state: None,
            to_state: initial_state.into(),
            event: None,
            version,
            actor_redacted: None,
            has_idempotency_key: false,
            idempotent_replay: false,
            occurred_at_unix_ms,
        }
    }

    /// 构造状态转移脱敏事件。
    #[expect(clippy::too_many_arguments)]
    pub fn transitioned(
        machine: impl Into<String>,
        entity_id: &str,
        from_state: impl Into<String>,
        to_state: impl Into<String>,
        event: impl Into<String>,
        version: u64,
        actor: Option<&str>,
        has_idempotency_key: bool,
        idempotent_replay: bool,
        occurred_at_unix_ms: i64,
    ) -> Self {
        Self {
            kind: StateMachineEventKind::Transitioned,
            machine: machine.into(),
            entity_id_redacted: redact_identifier(entity_id),
            from_state: Some(from_state.into()),
            to_state: to_state.into(),
            event: Some(event.into()),
            version,
            actor_redacted: actor.map(redact_identifier),
            has_idempotency_key,
            idempotent_replay,
            occurred_at_unix_ms,
        }
    }

    /// 构造转移被拒绝的脱敏事件。
    pub fn rejected(
        machine: impl Into<String>,
        entity_id: &str,
        from_state: Option<&str>,
        event: impl Into<String>,
        actor: Option<&str>,
        occurred_at_unix_ms: i64,
    ) -> Self {
        Self {
            kind: StateMachineEventKind::Rejected,
            machine: machine.into(),
            entity_id_redacted: redact_identifier(entity_id),
            from_state: from_state.map(str::to_owned),
            to_state: String::new(),
            event: Some(event.into()),
            version: 0,
            actor_redacted: actor.map(redact_identifier),
            has_idempotency_key: false,
            idempotent_replay: false,
            occurred_at_unix_ms,
        }
    }
}

/// 对实体或操作人标识做不可逆脱敏摘要，避免邮箱、手机号或令牌原文进入事件总线。
pub fn redact_identifier(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return format!("***(len={})", chars.len());
    }
    format!(
        "{}***{}(len={})",
        chars[0],
        chars[chars.len() - 1],
        chars.len()
    )
}

/// 进程内同步事件回调类型。
pub type StateMachineEventListener = Arc<dyn Fn(&StateMachineTransitionEvent) + Send + Sync>;

/// 状态机脱敏事件发射器：支持进程内回调、广播订阅以及存在 `EventService` 时的可选发布。
#[derive(Clone)]
pub struct StateMachineEventEmitter {
    broadcast: broadcast::Sender<StateMachineTransitionEvent>,
    listeners: Arc<RwLock<Vec<StateMachineEventListener>>>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    event_service: Option<Arc<kxed_runtime::event::EventService>>,
}

impl Default for StateMachineEventEmitter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for StateMachineEventEmitter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StateMachineEventEmitter")
            .field("listeners", &self.listeners.read().len())
            .finish()
    }
}

impl StateMachineEventEmitter {
    pub fn new() -> Self {
        let (broadcast, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            broadcast,
            listeners: Arc::new(RwLock::new(Vec::new())),
            #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
            event_service: None,
        }
    }

    /// 绑定可选的 `EventService`，存在时将脱敏事件同步发往事件总线。
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    #[must_use]
    pub fn with_event_service(
        mut self,
        service: Option<Arc<kxed_runtime::event::EventService>>,
    ) -> Self {
        self.event_service = service;
        self
    }

    /// 登记进程内脱敏事件回调钩子。
    pub fn add_listener(&self, listener: StateMachineEventListener) {
        self.listeners.write().push(listener);
    }

    /// 订阅进程内脱敏事件广播流。
    pub fn subscribe(&self) -> broadcast::Receiver<StateMachineTransitionEvent> {
        self.broadcast.subscribe()
    }

    /// 发射脱敏事件到所有回调、广播订阅者与可选 `EventService`。
    pub fn emit(&self, event: StateMachineTransitionEvent) {
        let snapshot: Vec<StateMachineEventListener> = self.listeners.read().clone();
        for listener in &snapshot {
            listener(&event);
        }
        let _ = self.broadcast.send(event.clone());
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(service) = &self.event_service {
            if let Err(error) = service.emit(event) {
                tracing::debug!(
                    target: "kxed::state_machine",
                    ?error,
                    "failed to publish redacted state machine event to EventService"
                );
            }
        }
    }
}
