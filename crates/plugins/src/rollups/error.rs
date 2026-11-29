use crate::seaorm::sea_orm::DbErr;
use crate::seaorm::ErrorCause;
use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use std::fmt;

/// 来源表写入护栏拦截到的违规详情。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnmarkedSourceWriteError {
    /// 对已注册来源表的 UPDATE 未更新游标列，且涉及非豁免列。
    MissingCursorUpdate {
        table: String,
        cursor_column: String,
    },
    /// 对已注册来源表的落桶列修改或硬删除前，同一事务内缺少对应 `rollup_mark`。
    MissingRollupMark {
        table: String,
        rollup: String,
        reason: String,
    },
}

impl fmt::Display for UnmarkedSourceWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingCursorUpdate {
                table,
                cursor_column,
            } => write!(
                f,
                "untracked UPDATE on rollup source table `{table}` without updating cursor column `{cursor_column}`"
            ),
            Self::MissingRollupMark {
                table,
                rollup,
                reason,
            } => write!(
                f,
                "unmarked write on rollup source table `{table}` for rollup `{rollup}` ({reason}); call ctx.rollup_mark within the same transaction or wrap with rollups::untracked"
            ),
        }
    }
}

impl std::error::Error for UnmarkedSourceWriteError {}

/// 预聚合引擎与报表水位线调用的稳定错误类型。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RollupError {
    /// 应用未注册 `RollupsPlugin`。
    NotRegistered,
    /// 全局水位线尚未发布（如冷启动首次刻度前）；事实接口据此回 503 与 `Retry-After: 60`。
    CutoffNotPublished,
    /// 指定的汇总表名未注册。
    NotFound(String),
    /// 参数、日期区间、游标或配置无效。
    InvalidRequest(String),
    /// 账本口径版本高于当前进程代码版本，拒绝写入或发布。
    StaleVersion {
        rollup: String,
        ledger_version: i32,
        code_version: i32,
    },
    /// 写入护栏拦截到未打标或未刷游标的来源表写入。
    UnmarkedSourceWrite(UnmarkedSourceWriteError),
    /// 写锁被其他实例占用或数据库暂时性锁冲突。
    Busy(String),
    /// 数据库暂时不可达。
    Unavailable(String),
    /// 存储或重算执行失败。
    Storage(String),
}

impl RollupError {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidRequest(message.into())
    }

    pub(crate) fn database(operation: &'static str, error: &DbErr) -> Self {
        let cause = ErrorCause::of(error);
        tracing::warn!(
            kind = cause.kind,
            code = cause.code.as_deref(),
            error = cause.detail.as_deref(),
            connection = cause.connection,
            transient = cause.transient,
            operation,
            "rollups database operation failed"
        );
        if cause.connection || cause.transient {
            Self::Unavailable(format!("{operation} unavailable"))
        } else {
            Self::Storage(format!("{operation} failed"))
        }
    }
}

impl fmt::Display for RollupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => f.write_str("RollupsPlugin is not registered"),
            Self::CutoffNotPublished => f.write_str("rollup cutoff has not been published yet"),
            Self::NotFound(name) => write!(f, "rollup `{name}` is not registered"),
            Self::InvalidRequest(message) => write!(f, "invalid rollup request: {message}"),
            Self::StaleVersion {
                rollup,
                ledger_version,
                code_version,
            } => write!(
                f,
                "rollup `{rollup}` ledger version {ledger_version} is newer than code version {code_version}"
            ),
            Self::UnmarkedSourceWrite(error) => error.fmt(f),
            Self::Busy(message) => write!(f, "rollup engine is busy: {message}"),
            Self::Unavailable(message) => write!(f, "rollup storage is unavailable: {message}"),
            Self::Storage(message) => write!(f, "rollup storage error: {message}"),
        }
    }
}

impl std::error::Error for RollupError {}

impl From<UnmarkedSourceWriteError> for RollupError {
    fn from(error: UnmarkedSourceWriteError) -> Self {
        Self::UnmarkedSourceWrite(error)
    }
}

impl CallFailure for RollupError {
    fn code(&self) -> &'static str {
        match self {
            Self::NotRegistered => "state_not_registered",
            Self::CutoffNotPublished | Self::Unavailable(_) => "database_unavailable",
            Self::NotFound(_) => "not_found",
            Self::InvalidRequest(_) => "invalid_rollup_request",
            Self::StaleVersion { .. } => "database_stale",
            Self::UnmarkedSourceWrite(_) => "database_violation",
            Self::Busy(_) => "database_busy",
            Self::Storage(_) => "database_failed",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::CutoffNotPublished | Self::Unavailable(_) | Self::Busy(_) => {
                FailureClass::NotExecuted
            }
            _ => FailureClass::Settled,
        }
    }
}

impl From<RollupError> for AppErr {
    #[track_caller]
    fn from(error: RollupError) -> Self {
        match &error {
            RollupError::InvalidRequest(message) => {
                AppErr::new(StatusCode::BAD_REQUEST, message.clone())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            RollupError::NotFound(name) => {
                AppErr::new(StatusCode::NOT_FOUND, format!("rollup `{name}` not found"))
                    .with_code(error.code())
                    .with_failure(&error)
            }
            RollupError::CutoffNotPublished
            | RollupError::Unavailable(_)
            | RollupError::Busy(_) => {
                call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE)
            }
            RollupError::StaleVersion { .. } => {
                AppErr::new(StatusCode::CONFLICT, error.to_string())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            RollupError::UnmarkedSourceWrite(_) => {
                AppErr::new(StatusCode::CONFLICT, error.to_string())
                    .with_code(error.code())
                    .with_failure(&error)
            }
            RollupError::NotRegistered | RollupError::Storage(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}
