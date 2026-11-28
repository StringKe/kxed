use crate::task::capacity::{ByteLease, CapacityLease};
use crate::task::codec::{decode_bounded, decode_payload, encode_bounded};
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::{
    ChildKey, ChildOutcomeOf, NormalTask, TaskControlError, TaskFailure, TaskOutcome, TaskStatus,
};
use bytes::Bytes;
use std::sync::Arc;

pub(crate) struct ChildResult {
    key: ChildKey,
    attempts: u32,
    wire: Bytes,
    _result_lease: CapacityLease,
    _graph_lease: ByteLease,
    _root_lease: CapacityLease,
}

impl ChildResult {
    pub fn decode<C: NormalTask>(self) -> Result<Option<ChildOutcomeOf<C>>, TaskControlError> {
        let outcome = decode::<C>(&self.wire)?;
        Ok(Some(crate::task::MapChildOutcome {
            child_key: self.key,
            attempts: self.attempts,
            outcome: Arc::new(outcome),
        }))
    }
}

impl super::GraphRoot {
    pub fn next_outcome<C: NormalTask>(
        &self,
    ) -> Result<Option<ChildOutcomeOf<C>>, TaskControlError> {
        let result = {
            let mut state = self.lock();
            if state.reduce_next >= state.report.accepted {
                return Ok(None);
            }
            let ordinal = state.reduce_next;
            let result = state
                .outcomes
                .remove(&ordinal)
                .ok_or(TaskControlError::OwnerUnavailable)?;
            state.reduce_next += 1;
            result
        };
        result.decode::<C>()
    }
}

pub(crate) struct ChildResultInput {
    pub kind: u64,
    pub version: u32,
    pub key: ChildKey,
    pub attempts: u32,
    pub result_lease: CapacityLease,
    pub graph_lease: ByteLease,
    pub root_lease: CapacityLease,
    pub status: TaskStatus,
    pub outcome: StoredOutcome,
}

pub(crate) fn store(input: ChildResultInput) -> (TaskStatus, ChildResult) {
    let ChildResultInput {
        kind,
        version,
        key,
        attempts,
        mut result_lease,
        mut graph_lease,
        mut root_lease,
        status,
        outcome,
    } = input;
    let limit = result_lease.bytes();
    let (status, wire) = encode(kind, version, status, outcome, limit);
    if !result_lease.shrink_bytes_to(wire.len())
        || !graph_lease.shrink_bytes_to(wire.len())
        || !root_lease.shrink_bytes_to(wire.len())
    {
        let wire = encode_bounded(
            &StoredResult {
                kind,
                version,
                outcome: StoredOutcome::Lost,
            },
            limit,
        )
        .unwrap_or_default();
        let _ = result_lease.shrink_bytes_to(wire.len());
        let _ = graph_lease.shrink_bytes_to(wire.len());
        let _ = root_lease.shrink_bytes_to(wire.len());
        return (
            TaskStatus::Lost,
            ChildResult {
                key,
                attempts,
                wire,
                _result_lease: result_lease,
                _graph_lease: graph_lease,
                _root_lease: root_lease,
            },
        );
    }
    (
        status,
        ChildResult {
            key,
            attempts,
            wire,
            _result_lease: result_lease,
            _graph_lease: graph_lease,
            _root_lease: root_lease,
        },
    )
}

pub(crate) fn encode(
    kind: u64,
    version: u32,
    status: TaskStatus,
    outcome: StoredOutcome,
    limit: usize,
) -> (TaskStatus, Bytes) {
    if let Ok(wire) = encode_bounded(
        &StoredResult {
            kind,
            version,
            outcome,
        },
        limit,
    ) {
        return (status, wire);
    }
    if let Ok(wire) = encode_bounded(
        &StoredResult {
            kind,
            version,
            outcome: StoredOutcome::FailedResultTooLarge { limit },
        },
        limit,
    ) {
        return (TaskStatus::Failed, wire);
    }
    let wire = encode_bounded(
        &StoredResult {
            kind,
            version,
            outcome: StoredOutcome::Lost,
        },
        limit,
    )
    .unwrap_or_default();
    (TaskStatus::Lost, wire)
}

pub(crate) fn decode<C: NormalTask>(
    wire: &[u8],
) -> Result<TaskOutcome<C::Output, C::Error>, TaskControlError> {
    let stored = decode_bounded::<StoredResult>(wire).codec()?;
    if stored.kind != C::KEY || stored.version != C::VERSION {
        return Err(TaskControlError::OwnerUnavailable);
    }
    decode_outcome::<C>(stored.outcome)
}

fn decode_outcome<C: NormalTask>(
    outcome: StoredOutcome,
) -> Result<TaskOutcome<C::Output, C::Error>, TaskControlError> {
    let outcome = match outcome {
        StoredOutcome::Succeeded(bytes) => TaskOutcome::Succeeded(decode_payload(&bytes).codec()?),
        StoredOutcome::FailedBusiness(bytes) => {
            TaskOutcome::Failed(TaskFailure::Business(decode_payload(&bytes).codec()?))
        }
        StoredOutcome::RetryExhausted { attempts, last } => {
            TaskOutcome::Failed(TaskFailure::RetryExhausted {
                attempts,
                last: decode_payload(&last).codec()?,
            })
        }
        StoredOutcome::FailedNotExecuted { attempt } => {
            TaskOutcome::Failed(TaskFailure::NotExecuted { attempt })
        }
        StoredOutcome::FailedIndeterminate { attempt } => {
            TaskOutcome::Failed(TaskFailure::Indeterminate { attempt })
        }
        StoredOutcome::FailedUnreadable => TaskOutcome::Failed(TaskFailure::Unreadable),
        StoredOutcome::FailedPanic => TaskOutcome::Failed(TaskFailure::Panic),
        StoredOutcome::FailedCodec => TaskOutcome::Failed(TaskFailure::Codec),
        StoredOutcome::FailedResultTooLarge { limit } => {
            TaskOutcome::Failed(TaskFailure::ResultTooLarge { limit })
        }
        StoredOutcome::FailedAttemptTimeout { attempt } => {
            TaskOutcome::Failed(TaskFailure::AttemptTimeout { attempt })
        }
        StoredOutcome::FailedNoExecutor => TaskOutcome::Failed(TaskFailure::NoExecutor),
        StoredOutcome::Cancelled => TaskOutcome::Cancelled,
        StoredOutcome::DeadlineExceeded => TaskOutcome::DeadlineExceeded,
        StoredOutcome::Lost => TaskOutcome::Lost,
        StoredOutcome::FailedMap(_)
        | StoredOutcome::FailedMapNotSealed
        | StoredOutcome::FailedMapperStateTooLarge { .. }
        | StoredOutcome::FailedChildren(_)
        | StoredOutcome::FailedReduce(_) => return Err(TaskControlError::OwnerUnavailable),
    };
    Ok(outcome)
}

trait Codec<T> {
    fn codec(self) -> Result<T, TaskControlError>;
}

impl<T, E> Codec<T> for Result<T, E> {
    fn codec(self) -> Result<T, TaskControlError> {
        self.map_err(|_| TaskControlError::OwnerUnavailable)
    }
}
