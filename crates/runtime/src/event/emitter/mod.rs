mod core_bridge;
mod error;
mod options;
#[cfg(test)]
mod tests;

pub use error::RuntimeEmitError;
pub use options::{EmitOptions, PendingRuntimeEvent, PendingRuntimeEvents, RuntimeDeliveryMode};

use crate::event::codec::encode_event;
use crate::event::context::{
    current_event_hop_depth, current_event_propagation, sync_within_event_propagation,
    DEFAULT_MAX_EVENT_HOPS, MAX_ALLOWED_EVENT_HOPS,
};
#[cfg(not(feature = "task"))]
use crate::event::durable_subscribers;
use crate::event::{declared_event, Bytes, Event, EventService, Reject};
#[cfg(feature = "task")]
use crate::event::{
    durable::publication::{emit_plain, publication_encoded, submit_batch, Publication},
    EmitError,
};
#[cfg(feature = "task")]
use crate::task::{IdempotencyKey, TaskSubmitError};
use kxed_core::plugin::AppState;
use kxed_core::{execution_origin, AppCtx, ExecutionOrigin};
use std::sync::Arc;

/// 统一事件发射桥接器：由 `EventPlugin` 自动注入 `AppState`，动态对接 `EventService` 与可选 `TaskService`。
/// 统一覆盖本机 `#[on(E)]`、`#[on(E, every_process)]`、`#[on(E, durable)]` 与事务内 `.within(&tx)`，并执行来源与跳数防放大校验。
#[derive(Clone)]
pub struct RuntimeEventEmitter {
    state: AppState,
    max_hops: u8,
}

impl RuntimeEventEmitter {
    /// 使用共享 [`AppState`] 构造统一发射器（默认最大跳数 [`DEFAULT_MAX_EVENT_HOPS`]）。
    pub fn new(state: AppState) -> Self {
        Self {
            state,
            max_hops: DEFAULT_MAX_EVENT_HOPS,
        }
    }

    /// 配置默认最大事件级联跳数（限制在 `1..=MAX_ALLOWED_EVENT_HOPS`）。
    #[must_use]
    pub fn with_max_hops(mut self, max_hops: u8) -> Self {
        self.max_hops = max_hops.clamp(1, MAX_ALLOWED_EVENT_HOPS);
        self
    }

    /// 返回当前生效的默认最大事件级联跳数。
    pub fn max_hops(&self) -> u8 {
        self.max_hops
    }

    /// 从 [`AppCtx`] 获取已注册的统一事件发射器。
    pub fn from_app(app: &AppCtx) -> Option<Arc<Self>> {
        app.state::<Self>()
    }

    /// 以默认选项统一发射类型化事件（自动覆盖本机、`every_process` 与 `durable` 订阅者）。
    pub async fn emit<E: Event>(&self, event: E) -> Result<(), RuntimeEmitError> {
        self.emit_with(event, EmitOptions::default()).await
    }

    /// 带幂等键、关联/因果标识与跳数选项发射类型化事件。
    pub async fn emit_with<E: Event>(
        &self,
        event: E,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        let payload =
            encode_event(&event, crate::fabric::MAX_PAYLOAD).map_err(RuntimeEmitError::Encode)?;
        self.emit_raw(E::NAME, payload, options).await
    }

    /// 在调用方 SeaORM 事务内发射类型化事件，提交后投递全部 `durable` 与普通订阅者，回滚则全部撤销。
    #[cfg(feature = "task-sql")]
    pub async fn emit_within<E: Event>(
        &self,
        event: E,
        transaction: &sea_orm::DatabaseTransaction,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        let payload =
            encode_event(&event, crate::fabric::MAX_PAYLOAD).map_err(RuntimeEmitError::Encode)?;
        self.emit_raw_within(E::NAME, payload, transaction, options)
            .await
    }

    /// 按声明名解析已注册的静态事件名后执行统一原始字节发射（供上层无泛型 SPI 桥接使用）。
    pub async fn emit_declared_raw(
        &self,
        name: &str,
        payload: Bytes,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        let Some(identity) = declared_event(name) else {
            return Err(RuntimeEmitError::Emit(Reject::NoRoute));
        };
        self.emit_raw(identity, payload, options).await
    }

    /// 使用静态事件名与预编码载荷执行统一发射，按 [`RuntimeDeliveryMode`] 覆盖本机、`every_process` 与 `durable` 订阅者。
    pub async fn emit_raw(
        &self,
        name: &'static str,
        payload: Bytes,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        let limit = options
            .max_hops
            .unwrap_or(self.max_hops)
            .clamp(1, MAX_ALLOWED_EVENT_HOPS);
        check_guard(name, limit)?;
        let propagation = current_event_propagation().merge_overrides(
            options.correlation_id.as_deref(),
            options.causation_id.as_deref(),
        );
        match options.delivery {
            RuntimeDeliveryMode::LocalOnly => {
                let service = self
                    .state
                    .require::<EventService>()
                    .map_err(|_| RuntimeEmitError::Emit(Reject::Closed))?;
                return sync_within_event_propagation(propagation, || {
                    service.emit_local_only(name, payload)
                })
                .map_err(RuntimeEmitError::Emit);
            }
            RuntimeDeliveryMode::Broadcast => {
                let service = self
                    .state
                    .require::<EventService>()
                    .map_err(|_| RuntimeEmitError::Emit(Reject::Closed))?;
                return sync_within_event_propagation(propagation, || {
                    service.emit_beside_durable(name, payload)
                })
                .map_err(RuntimeEmitError::Emit);
            }
            RuntimeDeliveryMode::All => {}
        }
        #[cfg(feature = "task")]
        {
            let app = AppCtx::new(self.state.clone());
            let key = options
                .idempotency_key
                .map(IdempotencyKey::new)
                .transpose()
                .map_err(|error| EmitError::Submit(TaskSubmitError::from(error)))?;
            let Publication {
                identity,
                payload,
                deliveries,
            } = publication_encoded(&app, name, payload, key.as_ref(), false, limit)?;
            let durable = !deliveries.is_empty();
            if durable {
                submit_batch(&app, deliveries).await?;
            }
            sync_within_event_propagation(propagation, || {
                emit_plain(&app, identity, payload, durable)
            })?;
            Ok(())
        }
        #[cfg(not(feature = "task"))]
        {
            if !durable_subscribers(name).is_empty() {
                return Err(RuntimeEmitError::DurableStorageRequired { event: name });
            }
            let service = self
                .state
                .require::<EventService>()
                .map_err(|_| RuntimeEmitError::Emit(Reject::Closed))?;
            sync_within_event_propagation(propagation, || {
                service.emit_beside_durable(name, payload)
            })
            .map_err(RuntimeEmitError::Emit)
        }
    }

    /// 在 SeaORM 事务内发射预编码事件载荷，提交后触发全部 `durable` 与普通订阅者。
    #[cfg(feature = "task-sql")]
    pub async fn emit_raw_within(
        &self,
        name: &'static str,
        payload: Bytes,
        transaction: &sea_orm::DatabaseTransaction,
        options: EmitOptions,
    ) -> Result<(), RuntimeEmitError> {
        use crate::event::durable::publication::submit_together;
        use crate::task::AppCtxTasks as _;

        let limit = options
            .max_hops
            .unwrap_or(self.max_hops)
            .clamp(1, MAX_ALLOWED_EVENT_HOPS);
        check_guard(name, limit)?;
        let app = AppCtx::new(self.state.clone());
        let fresh_keys = options.idempotency_key.is_none();
        let key = options
            .idempotency_key
            .map(IdempotencyKey::new)
            .transpose()
            .map_err(|error| EmitError::Submit(TaskSubmitError::from(error)))?;
        let prepared = publication_encoded(&app, name, payload, key.as_ref(), true, limit)?;
        crate::task::storage::within_one_transaction(fresh_keys, async move {
            submit_together(prepared.deliveries, |task, key| {
                app.submit(task).key(key).within(transaction)
            })
            .await
        })
        .await
        .map_err(Into::into)
    }

    /// 依次派发外部事务提交后收集的 [`PendingRuntimeEvents`]；任一条失败即中止并返回错误。
    pub async fn flush_pending(
        &self,
        pending: PendingRuntimeEvents,
    ) -> Result<(), RuntimeEmitError> {
        for event in pending.into_vec() {
            self.emit_raw(event.name, event.payload, event.options)
                .await?;
        }
        Ok(())
    }
}

fn check_guard(event: &'static str, limit: u8) -> Result<(), RuntimeEmitError> {
    if execution_origin() == ExecutionOrigin::EventHandler {
        return Err(RuntimeEmitError::ForbiddenOrigin { event });
    }
    let depth = current_event_hop_depth();
    if depth >= limit {
        tracing::warn!(
            event_name = event,
            hop_depth = depth,
            max_hops = limit,
            "event emission blocked by anti-amplification hop limit"
        );
        return Err(RuntimeEmitError::MaxHopsExceeded {
            event,
            depth,
            limit,
        });
    }
    Ok(())
}
