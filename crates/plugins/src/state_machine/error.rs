use crate::state_machine::store::StoreError;
use kxed_core::{AppErr, StatusCode};
use thiserror::Error;

/// 状态机定义、运行期流转与存储适配器统一错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum StateMachineError {
    /// 状态机定义不合法（如空名称、重复转移规则）。
    #[error("invalid state machine definition: {0}")]
    InvalidDefinition(String),

    /// 实体实例不存在。
    #[error("state machine instance not found: {machine}/{entity_id}")]
    NotFound { machine: String, entity_id: String },

    /// 实体实例已存在。
    #[error("state machine instance already exists: {machine}/{entity_id}")]
    AlreadyExists { machine: String, entity_id: String },

    /// 当前状态下不允许执行指定事件。
    #[error(
        "invalid transition for {machine}/{entity_id}: state `{from}` does not accept event `{event}`"
    )]
    InvalidTransition {
        machine: String,
        entity_id: String,
        from: String,
        event: String,
    },

    /// 转移守卫条件拒绝本次流转。
    #[error("transition guard rejected {machine}/{entity_id} on `{from}` -> `{event}`: {reason}")]
    GuardRejected {
        machine: String,
        entity_id: String,
        from: String,
        event: String,
        reason: String,
    },

    /// 乐观锁版本号冲突，说明并发请求已先一步变更状态。
    #[error(
        "state machine version conflict for {machine}/{entity_id}: expected {expected}, actual {actual}"
    )]
    VersionConflict {
        machine: String,
        entity_id: String,
        expected: u64,
        actual: u64,
    },

    /// 同一幂等键被用于不同的事件，拒绝静默重放原转移结果。
    #[error(
        "state machine idempotency conflict for {machine}/{entity_id} key `{key}`: recorded event `{recorded_event}`, requested `{requested_event}`"
    )]
    IdempotencyConflict {
        machine: String,
        entity_id: String,
        key: String,
        recorded_event: String,
        requested_event: String,
    },

    /// 存储层返回的状态名无法解析为目标状态类型。
    #[error("unknown stored state `{state}` for machine `{machine}`")]
    UnknownState { machine: String, state: String },

    /// 上下文数据序列化或反序列化失败。
    #[error("state machine context codec failed: {0}")]
    Codec(String),

    /// 转移成功落盘后，后置异步回调执行失败。
    #[error("after-transition hook failed: {0}")]
    HookFailed(String),

    /// 当前所选存储后端不支持请求的操作（如非 SQL 句柄调用 SQL 事务入口）。
    #[error("state machine backend does not support operation: {0}")]
    Unsupported(String),

    /// 底层存储适配器错误。
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<StateMachineError> for AppErr {
    fn from(error: StateMachineError) -> Self {
        match error {
            StateMachineError::NotFound { .. } => {
                AppErr::new(StatusCode::NOT_FOUND, "state_machine_not_found")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::AlreadyExists { .. } => {
                AppErr::new(StatusCode::CONFLICT, "state_machine_already_exists")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::InvalidTransition { .. } => {
                AppErr::new(StatusCode::CONFLICT, "state_machine_invalid_transition")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::GuardRejected { .. } => AppErr::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "state_machine_guard_rejected",
            )
            .with_detail("reason", error.to_string()),
            StateMachineError::VersionConflict { .. } => {
                AppErr::new(StatusCode::CONFLICT, "state_machine_version_conflict")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::IdempotencyConflict { .. } => {
                AppErr::new(StatusCode::CONFLICT, "state_machine_idempotency_conflict")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::InvalidDefinition(_)
            | StateMachineError::UnknownState { .. }
            | StateMachineError::Codec(_)
            | StateMachineError::HookFailed(_) => {
                AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "state_machine_error")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::Unsupported(_) => {
                AppErr::new(StatusCode::NOT_IMPLEMENTED, "state_machine_unsupported")
                    .with_detail("reason", error.to_string())
            }
            StateMachineError::Store(store) => store.into(),
        }
    }
}
