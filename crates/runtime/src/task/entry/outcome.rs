use bytes::Bytes;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) enum StoredOutcome {
    Succeeded(Bytes),
    FailedBusiness(Bytes),
    FailedMap(Bytes),
    FailedMapNotSealed,
    FailedChildren(crate::task::MapReport),
    FailedReduce(Bytes),
    RetryExhausted { attempts: u32, last: Bytes },
    FailedPanic,
    FailedCodec,
    FailedResultTooLarge { limit: usize },
    FailedAttemptTimeout { attempt: u32 },
    FailedNoExecutor,
    Cancelled,
    DeadlineExceeded,
    Lost,
    FailedMapperStateTooLarge { limit: usize },
    // 已持久化的结果按变体序号解码，新变体只能追加在尾部。
    FailedNotExecuted { attempt: u32 },
    FailedIndeterminate { attempt: u32 },
    FailedUnreadable,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredResult {
    pub kind: u64,
    pub version: u32,
    pub outcome: StoredOutcome,
}
