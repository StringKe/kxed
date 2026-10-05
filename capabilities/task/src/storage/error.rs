use crate::TaskId;

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TaskStoreError {
    #[error("task storage backend is not supported: use a sqlite, postgres, mysql, redis or valkey URL pointing at a supported standalone server")]
    UnsupportedBackend,
    /// URL 的 scheme 受支持，但本次构建没有打开对应的 feature。
    #[error("task storage URL requires the kxed-task feature `{feature}` (kxed facade feature `{facade_feature}`)")]
    FeatureDisabled {
        feature: &'static str,
        facade_feature: &'static str,
    },
    #[error("task storage is unavailable")]
    Unavailable,
    /// 写入队列已满、排队写入在开始执行前就到期，或 SQL 连接池每条连接都在用时等连接超时：语句没有发出，
    /// 确定没有写入，可以重试；与存储故障的 `Unavailable` 分开统计。
    #[error("task storage is overloaded and the operation was not applied")]
    Overloaded,
    #[error("task storage commit outcome is unknown for {0}")]
    CommitUnknown(TaskId),
    #[error("Cron storage commit outcome is unknown for {0}")]
    CronCommitUnknown(crate::CronScheduleId),
    #[error("task storage record is invalid")]
    InvalidRecord,
    #[error("task storage record format is unsupported or corrupt")]
    CorruptRecord,
    #[error("task idempotency key conflicts with an existing admission")]
    IdempotencyConflict,
    #[error("task storage schema does not match the configured audit columns")]
    SchemaMismatch,
    /// 内容指出违规的连接配置字段与要求，不含配置值，避免连接串里的凭据进入错误文本。
    #[error("task storage configuration is invalid: {0}")]
    InvalidConfig(&'static str),
    #[error("task storage backend is misconfigured: {0}")]
    BackendMisconfigured(&'static str),
}

impl TaskStoreError {
    /// 确定没有写入、稍后重试可能成功的错误。
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Unavailable | Self::Overloaded)
    }

    /// 写入可能已经提交：调用方要按 id 查询，而不是当作失败重做。
    pub fn may_have_committed(&self) -> bool {
        matches!(self, Self::CommitUnknown(_) | Self::CronCommitUnknown(_))
    }

    /// 后台循环按退避重试、不归到单条记录的结果：可重试错误加上 Task 写入的确认丢失。
    pub(crate) fn is_transient(&self) -> bool {
        self.is_retryable() || matches!(self, Self::CommitUnknown(_))
    }
}
