use super::key::{current_delivery_key, idempotency_key, keyed_event_id, next_event_id};
use super::task::{delivery_options, input_limit, DurableEventDelivery};
use crate::{AppCtx, CallFailure, Event, FailureClass, Reject, TaskService, TaskSubmitError};
use axum::http::StatusCode;
use kxed_event::{durable_subscribers, postcard_bytes};
use kxed_task::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_task::{IdempotencyKey, InstanceTrigger, TaskOptions, TaskOptionsError, TaskSpec};
use std::future::Future;
use std::sync::Arc;

/// `emit_durable` 的失败。`Submit` 原样带出 Task 接纳的错误；`CommitUnknown` 与 `PartiallyAdmitted` 只有经
/// `emit_durable_with_key` 用同一个 key 重发才不会让已接纳的订阅者再执行一次。
#[non_exhaustive]
#[derive(Debug)]
pub enum EmitDurableError {
    /// Task 运行在没有持久存储的显式内存模式。
    DurableStorageRequired,
    /// `emit_durable_in` 需要 SQL Task 存储；Redis 存储或应用自带的 store 不能加入调用方事务。
    TransactionUnsupported,
    Encode(Reject),
    Submit(TaskSubmitError),
    /// `admitted` 里的订阅者已接纳、会执行，之后的订阅者接纳失败；经 `emit_durable_with_key` 用同一个 key 重发只补投其余订阅者，
    /// 不带 key 的重发会让已接纳的再执行一次。
    PartiallyAdmitted {
        admitted: Vec<String>,
        error: TaskSubmitError,
    },
}

impl std::fmt::Display for EmitDurableError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DurableStorageRequired => formatter
                .write_str("durable events need persistent Task storage; set tasks.storage.url"),
            Self::TransactionUnsupported => formatter.write_str(
                "emit_durable_in needs SQL Task storage on the same database as the connection",
            ),
            Self::Encode(Reject::TooLarge) => write!(
                formatter,
                "durable event is too large: each delivery record (payload, event identity and subscriber name) must fit the Task input limit, the smaller of {} bytes and tasks.ready.bytes, which is below the plain emit limit",
                DurableEventDelivery::MAX_ENCODED_INPUT_BYTES
            ),
            Self::Encode(reject) => {
                write!(formatter, "durable event could not be encoded: {reject:?}")
            }
            Self::Submit(error) => write!(
                formatter,
                "durable event delivery was not admitted: {error}"
            ),
            Self::PartiallyAdmitted { admitted, error } => write!(
                formatter,
                "durable event was admitted for {} before a later subscriber failed: {error}",
                admitted.join(", ")
            ),
        }
    }
}

impl std::error::Error for EmitDurableError {}

impl CallFailure for EmitDurableError {
    fn code(&self) -> &'static str {
        match self {
            Self::DurableStorageRequired => "event_durable_storage_required",
            Self::TransactionUnsupported => "event_transaction_unsupported",
            Self::Encode(reject) => CallFailure::code(reject),
            Self::Submit(error) => CallFailure::code(error),
            Self::PartiallyAdmitted { .. } => "event_partially_admitted",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Encode(reject) => CallFailure::class(reject),
            Self::Submit(error) => CallFailure::class(error),
            Self::PartiallyAdmitted { .. } => FailureClass::Indeterminate,
            Self::DurableStorageRequired | Self::TransactionUnsupported => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Encode(reject) => reject.may_have_executed(),
            Self::Submit(error) => error.may_have_executed(),
            Self::PartiallyAdmitted { .. } => true,
            Self::DurableStorageRequired | Self::TransactionUnsupported => false,
        }
    }
}

impl From<EmitDurableError> for crate::AppErr {
    fn from(error: EmitDurableError) -> Self {
        match error {
            EmitDurableError::Submit(error) => error.into(),
            EmitDurableError::Encode(reject) => reject.into(),
            EmitDurableError::PartiallyAdmitted { ref admitted, .. } => {
                let admitted = admitted.join(",");
                kxed_core::app_err_of(&error, StatusCode::GATEWAY_TIMEOUT)
                    .with_detail("admitted", admitted)
            }
            error => kxed_core::app_err_of(&error, StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

/// 每个 `#[on(E, durable)]` 订阅者各接纳一条持久 Task：进程崩溃、重启或换进程执行都不丢，`Settled` 的失败直接进死信，
/// 其余按退避重试、最终失败进死信。普通 `emit` 不执行 durable 订阅者。
pub trait AppCtxDurableEvents {
    /// 订阅者逐条接纳，前面已接纳、后面失败时返回 `PartiallyAdmitted`。每次调用都是一个新事件，
    /// 重发会重复执行已接纳的订阅者；需要安全重发时用 [`Self::emit_durable_with_key`]。
    fn emit_durable<E: Event>(
        &self,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;

    /// 调用方给出事件的稳定 key（如订单号）：Task 存储保留期内同一事件类型、同一 key、同一内容的重发不再投递已接纳的订阅者，
    /// `CommitUnknown` 与 `PartiallyAdmitted` 后照原样重发即可；同一 key 换了内容返回 `Submit(IdempotencyConflict)`。
    fn emit_durable_with_key<E: Event>(
        &self,
        key: IdempotencyKey,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;

    /// 在调用方的 sea-orm 事务里接纳，事务须开在 Task 存储所在的数据库上。只收事务是为了让错误分类成立：
    /// 返回错误时调用方回滚（`?` 丢弃事务即回滚），已接纳的记录随之撤销；不需要同提交时用 `emit_durable`。
    fn emit_durable_in<E: Event>(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;

    /// `emit_durable_in` 加稳定 key：事务 COMMIT 结果未知、整笔事务重做时，已提交的那次接纳不会再投递一次。
    fn emit_durable_in_with_key<E: Event>(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        key: IdempotencyKey,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;

    /// 正在执行的 durable 订阅者这一次投递的稳定键：同一事件、同一订阅者的每次重试都相同，不同订阅者不同，
    /// 订阅者用它对副作用做条件写去重。不在 durable 订阅者里（或在它 `tokio::spawn` 出去的工作里）时为 `None`。
    fn durable_delivery_key(&self) -> Option<IdempotencyKey> {
        current_delivery_key()
    }
}

impl<X: AsRef<AppCtx> + ?Sized> AppCtxDurableEvents for X {
    fn emit_durable<E: Event>(
        &self,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        admit(prepare(self.as_ref(), &event, None))
    }

    fn emit_durable_with_key<E: Event>(
        &self,
        key: IdempotencyKey,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        admit(prepare(self.as_ref(), &event, Some(&key)))
    }

    fn emit_durable_in<E: Event>(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        admit_in(transaction, prepare(self.as_ref(), &event, None))
    }

    fn emit_durable_in_with_key<E: Event>(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        key: IdempotencyKey,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        admit_in(transaction, prepare(self.as_ref(), &event, Some(&key)))
    }
}

pub(super) type Prepared = (Arc<TaskService>, Vec<(DurableEventDelivery, TaskOptions)>);

async fn admit(prepared: Result<Prepared, EmitDurableError>) -> Result<(), EmitDurableError> {
    let (service, deliveries) = prepared?;
    let service: &TaskService = &service;
    submit_each(deliveries, move |task, options| async move {
        service
            .submit(task, InstanceTrigger::Now, options)
            .await
            .map(drop)
    })
    .await
}

async fn admit_in(
    transaction: &sea_orm::DatabaseTransaction,
    prepared: Result<Prepared, EmitDurableError>,
) -> Result<(), EmitDurableError> {
    let (service, deliveries) = prepared?;
    let service: &TaskService = &service;
    submit_together(deliveries, move |task, options| {
        service.submit_in(transaction, task, InstanceTrigger::Now, options)
    })
    .await
}

pub(super) fn prepare<E: Event>(
    app: &AppCtx,
    event: &E,
    key: Option<&IdempotencyKey>,
) -> Result<Prepared, EmitDurableError> {
    let service = app
        .state::<TaskService>()
        .ok_or(EmitDurableError::Submit(TaskSubmitError::Closed))?;
    let durable = app
        .state::<TaskStoreScope>()
        .is_some_and(|scope| scope.locality() != TaskStoreLocality::Memory);
    if !durable {
        return Err(EmitDurableError::DurableStorageRequired);
    }
    let payload = postcard_bytes(event).map_err(EmitDurableError::Encode)?;
    let event_id = key.map_or_else(next_event_id, |key| keyed_event_id(E::IDENTITY, key));
    let deliveries = durable_subscribers(E::IDENTITY)
        .iter()
        .map(|handler| {
            let options = delivery_options(idempotency_key(&event_id, handler.handler))?;
            let task = DurableEventDelivery {
                identity: E::IDENTITY.to_owned(),
                version: E::VERSION,
                handler: handler.handler.to_owned(),
                payload: payload.to_vec(),
            };
            Ok((task, options))
        })
        .collect::<Result<Vec<_>, TaskOptionsError>>()
        .map_err(|error| EmitDurableError::Submit(TaskSubmitError::InvalidOptions(error)))?;
    let limit = input_limit(service.settings().ready_bytes);
    if deliveries.iter().any(|(task, _)| !task.fits(limit)) {
        return Err(EmitDurableError::Encode(Reject::TooLarge));
    }
    Ok((service, deliveries))
}

/// 各订阅者的记录分别提交，不在同一事务里：后面的失败不撤销前面的接纳。
pub(super) async fn submit_each<F, Fut>(
    deliveries: Vec<(DurableEventDelivery, TaskOptions)>,
    mut submit: F,
) -> Result<(), EmitDurableError>
where
    F: FnMut(DurableEventDelivery, TaskOptions) -> Fut,
    Fut: Future<Output = Result<(), TaskSubmitError>>,
{
    let mut admitted = Vec::new();
    for (task, options) in deliveries {
        let handler = task.handler.clone();
        if let Err(error) = submit(task, options).await {
            return Err(match submit_error(error) {
                EmitDurableError::Submit(error) if !admitted.is_empty() => {
                    EmitDurableError::PartiallyAdmitted { admitted, error }
                }
                error => error,
            });
        }
        admitted.push(handler);
    }
    Ok(())
}

/// 全部记录在调用方同一事务里：任何一条失败都随事务回滚撤销前面的接纳，错误保留单条 `Submit` 的分类。
pub(super) async fn submit_together<F, Fut, R>(
    deliveries: Vec<(DurableEventDelivery, TaskOptions)>,
    mut submit: F,
) -> Result<(), EmitDurableError>
where
    F: FnMut(DurableEventDelivery, TaskOptions) -> Fut,
    Fut: Future<Output = Result<R, TaskSubmitError>>,
{
    for (task, options) in deliveries {
        submit(task, options).await.map_err(submit_error)?;
    }
    Ok(())
}

fn submit_error(error: TaskSubmitError) -> EmitDurableError {
    match error {
        TaskSubmitError::TransactionUnsupported => EmitDurableError::TransactionUnsupported,
        error => EmitDurableError::Submit(error),
    }
}
