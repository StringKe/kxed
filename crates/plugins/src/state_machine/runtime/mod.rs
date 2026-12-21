//! 状态机运行期句柄与强类型执行器。

mod commit;
mod execute;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
mod tx;

#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
pub use tx::PendingTxTransition;

use crate::state_machine::core::{EventKey, MachineDefinition, StateKey};
use crate::state_machine::events::{
    StateMachineEventEmitter, StateMachineEventListener, StateMachineTransitionEvent,
};
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
use crate::state_machine::store::SqlStateMachineStore;
use crate::state_machine::store::StateMachineStore;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
use crate::state_machine::StateMachineTables;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

/// 强类型的状态机实例快照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedRecord<S, C> {
    pub machine: String,
    pub entity_id: String,
    pub state: S,
    pub version: u64,
    pub data: C,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

/// 由 [`crate::state_machine::StateMachinePlugin`] 注入到 `AppCtx` 的运行时句柄。
#[derive(Clone)]
pub struct StateMachineHandle {
    store: Arc<dyn StateMachineStore>,
    #[cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ))]
    sql_store: Option<SqlStateMachineStore>,
    backend_timeout: Duration,
    events: StateMachineEventEmitter,
}

impl std::fmt::Debug for StateMachineHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StateMachineHandle")
            .field("backend_timeout", &self.backend_timeout)
            .finish()
    }
}

impl StateMachineHandle {
    /// 使用任意实现了 [`StateMachineStore`] 的适配器构造运行时句柄。
    pub fn new(store: Arc<dyn StateMachineStore>, backend_timeout: Duration) -> Self {
        Self {
            store,
            #[cfg(any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            ))]
            sql_store: None,
            backend_timeout,
            events: StateMachineEventEmitter::new(),
        }
    }

    /// 基于 [`SqlStateMachineStore`] 构造句柄，并保留 SQL 事务协同入口。
    #[cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))
    )]
    pub fn with_sql(store: SqlStateMachineStore, backend_timeout: Duration) -> Self {
        let dyn_store: Arc<dyn StateMachineStore> = Arc::new(store.clone());
        Self {
            store: dyn_store,
            sql_store: Some(store),
            backend_timeout,
            events: StateMachineEventEmitter::new(),
        }
    }

    /// 绑定自定义脱敏事件发射器。
    #[must_use]
    pub fn with_event_emitter(mut self, emitter: StateMachineEventEmitter) -> Self {
        self.events = emitter;
        self
    }

    /// 登记脱敏事件同步回调。
    pub fn on_event(&self, listener: StateMachineEventListener) {
        self.events.add_listener(listener);
    }

    /// 订阅脱敏事件广播流。
    pub fn subscribe_events(
        &self,
    ) -> tokio::sync::broadcast::Receiver<StateMachineTransitionEvent> {
        self.events.subscribe()
    }

    /// 返回底层存储适配器引用。
    pub fn store(&self) -> &Arc<dyn StateMachineStore> {
        &self.store
    }

    /// 当前句柄使用 SQL 后端时返回 [`SqlStateMachineStore`] 引用。
    #[cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "state-machine-sql",
            all(feature = "state-machine", feature = "seaorm")
        )))
    )]
    pub fn sql_store(&self) -> Option<&SqlStateMachineStore> {
        self.sql_store.as_ref()
    }

    /// 单次存储适配器调用超时上限。
    pub fn backend_timeout(&self) -> Duration {
        self.backend_timeout
    }

    /// 将声明式 [`MachineDefinition`] 绑定到当前存储适配器，返回强类型执行句柄。
    pub fn bind<S, E, C>(&self, definition: MachineDefinition<S, E, C>) -> BoundMachine<S, E, C>
    where
        S: StateKey,
        E: EventKey,
        C: Serialize + DeserializeOwned + Clone + Send + Sync + 'static,
    {
        BoundMachine {
            definition,
            store: Arc::clone(&self.store),
            #[cfg(any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            ))]
            sql_tables: self
                .sql_store
                .as_ref()
                .map(|store| store.tables().clone())
                .unwrap_or_default(),
            backend_timeout: self.backend_timeout,
            events: self.events.clone(),
        }
    }
}

/// 绑定了具体 [`MachineDefinition`] 与存储适配器的强类型状态机执行器。
pub struct BoundMachine<S, E, C = serde_json::Value> {
    pub(crate) definition: MachineDefinition<S, E, C>,
    pub(crate) store: Arc<dyn StateMachineStore>,
    #[cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    ))]
    pub(crate) sql_tables: StateMachineTables,
    pub(crate) backend_timeout: Duration,
    pub(crate) events: StateMachineEventEmitter,
}

impl<S: Clone, E, C> Clone for BoundMachine<S, E, C> {
    fn clone(&self) -> Self {
        Self {
            definition: self.definition.clone(),
            store: Arc::clone(&self.store),
            #[cfg(any(
                feature = "state-machine-sql",
                all(feature = "state-machine", feature = "seaorm")
            ))]
            sql_tables: self.sql_tables.clone(),
            backend_timeout: self.backend_timeout,
            events: self.events.clone(),
        }
    }
}

impl<S, E, C> BoundMachine<S, E, C>
where
    S: StateKey,
    E: EventKey,
{
    /// 返回绑定的状态机拓扑定义。
    pub fn definition(&self) -> &MachineDefinition<S, E, C> {
        &self.definition
    }

    pub(super) fn observe_created(&self, record: &TypedRecord<S, C>, started: std::time::Instant) {
        crate::state_machine::trace::record_op(
            "create",
            &record.machine,
            record.state.as_str(),
            started,
            false,
        );
        self.events.emit(StateMachineTransitionEvent::created(
            record.machine.clone(),
            &record.entity_id,
            record.state.as_str(),
            record.version,
            record.created_at_unix_ms,
        ));
    }

    pub(super) fn observe_transition(
        &self,
        outcome: &crate::state_machine::core::TransitionOutcome<S, E, C>,
        actor: Option<&str>,
        has_idem: bool,
        started: std::time::Instant,
    ) {
        let summary = format!("{}->{}", outcome.from.as_str(), outcome.to.as_str());
        crate::state_machine::trace::record_op("fire", &outcome.machine, &summary, started, false);
        self.events.emit(StateMachineTransitionEvent::transitioned(
            outcome.machine.clone(),
            &outcome.entity_id,
            outcome.from.as_str(),
            outcome.to.as_str(),
            outcome.event.as_str(),
            outcome.version,
            actor,
            has_idem,
            outcome.idempotent_replay,
            outcome.occurred_at_unix_ms,
        ));
    }

    pub(super) fn observe_rejected(
        &self,
        entity_id: &str,
        from: Option<&str>,
        event: &str,
        actor: Option<&str>,
        started: std::time::Instant,
    ) {
        let machine = self.definition.name();
        crate::state_machine::trace::record_op("fire", machine, event, started, true);
        self.events.emit(StateMachineTransitionEvent::rejected(
            machine,
            entity_id,
            from,
            event,
            actor,
            crate::state_machine::store::now_unix_ms(),
        ));
    }
}

pub(super) struct FinalizedCommit<S, E, C> {
    pub(super) outcome: crate::state_machine::core::TransitionOutcome<S, E, C>,
    pub(super) hook_event: Option<crate::state_machine::core::AfterTransitionEvent<S, E, C>>,
}

pub(super) struct PreparedCommit<S, E, C> {
    pub(super) from: S,
    pub(super) to: S,
    pub(super) event: E,
    pub(super) data: C,
    pub(super) actor: Option<String>,
    pub(super) metadata: serde_json::Value,
    pub(super) request: crate::state_machine::store::CommitRequest,
}

pub(super) async fn run_hooks<S, E, C>(
    hooks: &[crate::state_machine::core::AfterTransitionHook<S, E, C>],
    event: crate::state_machine::core::AfterTransitionEvent<S, E, C>,
) -> Result<(), crate::state_machine::StateMachineError>
where
    S: Clone,
    E: Clone,
    C: Clone,
{
    for hook in hooks {
        (hook)(event.clone())
            .await
            .map_err(crate::state_machine::StateMachineError::HookFailed)?;
    }
    Ok(())
}

pub(super) async fn with_timeout<T, F>(
    duration: Duration,
    future: F,
) -> Result<T, crate::state_machine::store::StoreError>
where
    F: std::future::Future<Output = Result<T, crate::state_machine::store::StoreError>>,
{
    tokio::time::timeout(duration, future).await.map_err(|_| {
        crate::state_machine::store::StoreError::Unavailable(
            "storage adapter operation timed out".to_owned(),
        )
    })?
}
