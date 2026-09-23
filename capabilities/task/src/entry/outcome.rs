use bytes::Bytes;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) enum StoredOutcome {
    Succeeded(Bytes),
    FailedBusiness(Bytes),
    FailedMap(Bytes),
    FailedMapNotSealed,
    FailedChildren(crate::MapReport),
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
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredResult {
    pub kind: u16,
    pub version: u32,
    pub outcome: StoredOutcome,
}
