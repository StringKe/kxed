use super::task::{delivery_options, DurableEventDelivery};
use crate::{AppCtx, CallFailure, Event, FailureClass, Reject, TaskService, TaskSubmitError};
use axum::http::StatusCode;
use kxed_event::{durable_subscribers, event_payload_limit, postcard_bytes};
use kxed_task::storage::{TaskStoreLocality, TaskStoreScope};
use kxed_task::{InstanceTrigger, TaskOptions, TaskOptionsError};
use std::future::Future;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

/// `emit_durable` 的失败。`Submit` 原样带出 Task 接纳的错误，其中 `CommitUnknown` 需要按原事件重发。
#[non_exhaustive]
#[derive(Debug)]
pub enum EmitDurableError {
    /// Task 运行在没有持久存储的显式内存模式。
    DurableStorageRequired,
    /// `emit_durable_in` 需要 SQL Task 存储；Redis 存储或应用自带的 store 不能加入调用方事务。
    TransactionUnsupported,
    Encode(Reject),
    Submit(TaskSubmitError),
}

impl std::fmt::Display for EmitDurableError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DurableStorageRequired => formatter
                .write_str("durable events need persistent Task storage; set tasks.storage.url"),
            Self::TransactionUnsupported => formatter.write_str(
                "emit_durable_in needs SQL Task storage on the same database as the connection",
            ),
            Self::Encode(reject) => {
                write!(formatter, "durable event could not be encoded: {reject:?}")
            }
            Self::Submit(error) => write!(
                formatter,
                "durable event delivery was not admitted: {error}"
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
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Encode(reject) => CallFailure::class(reject),
            Self::Submit(error) => CallFailure::class(error),
            Self::DurableStorageRequired | Self::TransactionUnsupported => FailureClass::Settled,
        }
    }

    fn may_have_executed(&self) -> bool {
        match self {
            Self::Encode(reject) => reject.may_have_executed(),
            Self::Submit(error) => error.may_have_executed(),
            Self::DurableStorageRequired | Self::TransactionUnsupported => false,
        }
    }
}

impl From<EmitDurableError> for crate::AppErr {
    fn from(error: EmitDurableError) -> Self {
        match error {
            EmitDurableError::Submit(error) => error.into(),
            EmitDurableError::Encode(reject) => reject.into(),
            error => kxed_core::app_err_of(&error, StatusCode::INTERNAL_SERVER_ERROR),
        }
    }
}

/// 每个 `#[on(E, durable)]` 订阅者各接纳一条持久 Task：进程崩溃、重启或换进程执行都不丢，失败按退避重试，
/// 最终失败进死信。普通 `emit` 不执行 durable 订阅者。
pub trait AppCtxDurableEvents {
    fn emit_durable<E: Event>(
        &self,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;

    /// 在调用方的 sea-orm 连接或事务里接纳：事务回滚则投递不存在。连接必须指向 Task 存储所在的数据库。
    fn emit_durable_in<E: Event, C: sea_orm::ConnectionTrait>(
        &self,
        connection: &C,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send;
}

impl<X: AsRef<AppCtx> + ?Sized> AppCtxDurableEvents for X {
    fn emit_durable<E: Event>(
        &self,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        let prepared = prepare(self.as_ref(), &event);
        async move {
            let (service, deliveries) = prepared?;
            for (task, options) in deliveries {
                service
                    .submit(task, InstanceTrigger::Now, options)
                    .await
                    .map_err(submit_error)?;
            }
            Ok(())
        }
    }

    fn emit_durable_in<E: Event, C: sea_orm::ConnectionTrait>(
        &self,
        connection: &C,
        event: E,
    ) -> impl Future<Output = Result<(), EmitDurableError>> + Send {
        let prepared = prepare(self.as_ref(), &event);
        async move {
            let (service, deliveries) = prepared?;
            for (task, options) in deliveries {
                service
                    .submit_in(connection, task, InstanceTrigger::Now, options)
                    .await
                    .map_err(submit_error)?;
            }
            Ok(())
        }
    }
}

type Prepared = (Arc<TaskService>, Vec<(DurableEventDelivery, TaskOptions)>);

fn prepare<E: Event>(app: &AppCtx, event: &E) -> Result<Prepared, EmitDurableError> {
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
    if payload.len() > event_payload_limit(E::IDENTITY.len()) {
        return Err(EmitDurableError::Encode(Reject::TooLarge));
    }
    let event_id = next_event_id();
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
    Ok((service, deliveries))
}

fn submit_error(error: TaskSubmitError) -> EmitDurableError {
    match error {
        TaskSubmitError::TransactionUnsupported => EmitDurableError::TransactionUnsupported,
        error => EmitDurableError::Submit(error),
    }
}

/// 同一次 emit 的同一订阅者只接纳一次；不同 emit 的 event id 不同，各自独立投递。
pub(super) fn idempotency_key(event_id: &[u8; 32], handler: &str) -> String {
    let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.delivery.v1");
    hasher.update(event_id);
    hasher.update(handler.as_bytes());
    hasher.finalize().to_hex().to_string()
}

/// 进程级随机种子加单调计数：跨进程、跨重启不重复，不需要协调。
pub(super) fn next_event_id() -> [u8; 32] {
    static SEED: LazyLock<[u8; 32]> = LazyLock::new(|| {
        let random = RandomState::new();
        let mut hasher = blake3::Hasher::new_derive_key("kxed.event.durable.seed.v1");
        hasher.update(&random.hash_one(std::process::id()).to_le_bytes());
        hasher.update(&RandomState::new().hash_one(0_u8).to_le_bytes());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        hasher.update(&now.as_nanos().to_le_bytes());
        *hasher.finalize().as_bytes()
    });
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = blake3::Hasher::new_keyed(&SEED);
    hasher.update(&COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    *hasher.finalize().as_bytes()
}
