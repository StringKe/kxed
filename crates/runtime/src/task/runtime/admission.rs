use super::RuntimeShared;
use crate::task::entry::{Entry, WorkItem};
use crate::task::idempotency::{Admission, Fingerprint, Reservation};
use crate::task::registry::ErasedRunner;
use crate::task::service::next_id;
use crate::task::{CancellationToken, TaskId, TaskOptions, TaskOrigin, TaskSubmitError};
use bytes::Bytes;
use std::any::TypeId;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::time::Instant;

pub(crate) struct EncodedRoot {
    pub fixed_id: Option<TaskId>,
    pub kind: u64,
    pub name: &'static str,
    pub version: u32,
    pub type_id: TypeId,
    pub payload: Bytes,
    pub runner: Arc<dyn ErasedRunner>,
    pub origin: TaskOrigin,
    pub scheduled: bool,
    pub due: Instant,
    pub deadline: Option<Instant>,
    pub context_deadline: Option<SystemTime>,
    pub options: TaskOptions,
    pub durable: Option<Arc<crate::task::durable::ExecutionLease>>,
    pub attempt: u32,
    pub actor: kxed_core::audit::Actor,
    pub trace: super::RunTrace,
}

pub(crate) struct RootAdmission {
    pub entry: Arc<Entry>,
}

enum Deduplication {
    Existing(Arc<Entry>),
    Fresh(Option<Reservation>),
}

pub(crate) async fn admit_encoded_root(
    shared: &Arc<RuntimeShared>,
    root: EncodedRoot,
    admission_deadline: Instant,
) -> Result<RootAdmission, TaskSubmitError> {
    super::run_before_deadline(
        Some(admission_deadline),
        admit_root(shared, root, admission_deadline),
    )
    .await
    .map_err(|_| TaskSubmitError::AdmissionTimeout)?
}

async fn admit_root(
    shared: &Arc<RuntimeShared>,
    root: EncodedRoot,
    admission_deadline: Instant,
) -> Result<RootAdmission, TaskSubmitError> {
    let reservation = match deduplicate(shared, &root, admission_deadline).await? {
        Deduplication::Existing(entry) => {
            return Ok(RootAdmission { entry });
        }
        Deduplication::Fresh(reservation) => reservation,
    };
    let queue_pool = if root.scheduled {
        &shared.scheduled_pool
    } else {
        &shared.ready_pool
    };
    let result_limit = root.options.result_limit();
    if !queue_pool.accepts(root.payload.len()) || !shared.result_pool.accepts(result_limit) {
        return Err(TaskSubmitError::TooLarge);
    }
    // 先看结果保留区：它只在 retention 到期时腾出，排队等到 admission 期限只会把「满」报成超时。
    // 这里只探测不占用，队列等待期间不压住别人的结果额度；排完队再按同样规则取。
    if shared.result_pool.try_acquire_raw(result_limit)?.is_none() {
        return Err(TaskSubmitError::ResultsFull);
    }
    let payload_lease = queue_pool.acquire_raw(root.payload.len()).await?;
    let result_lease = shared
        .result_pool
        .try_acquire_raw(result_limit)?
        .ok_or(TaskSubmitError::ResultsFull)?;
    let admission = shared
        .admission
        .read()
        .unwrap_or_else(|error| error.into_inner());
    // 与 `check_external_admission` 同构：容量等待可能跨过启动屏障提交，发布 entry 之前必须再确认一次两道闸门都还开着。
    if !shared.is_activated() || !shared.external_open.load(Ordering::Acquire) {
        return Err(TaskSubmitError::Closed);
    }
    if Instant::now() >= admission_deadline {
        return Err(TaskSubmitError::AdmissionTimeout);
    }
    if root
        .options
        .cancellation()
        .is_some_and(CancellationToken::is_cancelled)
    {
        return Err(TaskSubmitError::CancelledBeforeAdmission);
    }
    let id = root.fixed_id.unwrap_or_else(next_id);
    if shared.get(id).is_some() {
        return Err(TaskSubmitError::IdempotencyConflict);
    }
    let priority = root
        .options
        .priority()
        .unwrap_or_else(|| root.runner.priority());
    let work = WorkItem {
        payload: root.payload,
        runner: root.runner,
        origin: root.origin,
        deadline: root.deadline,
        context_deadline: root.context_deadline,
        retry: root.options.retry(),
        idempotency_key: root.options.idempotency_key().cloned(),
        affinity: root.options.affinity().cloned(),
        result_limit,
        attempt: root.attempt,
        durable: root.durable,
        retry_due: None,
        payload_lease,
        actor: root.actor,
        trace: root.trace,
        progress: None,
    };
    let entry = Entry::new(
        id,
        root.kind,
        root.name,
        root.version,
        root.type_id,
        root.scheduled,
        priority,
        work,
        root.options.cancellation().cloned(),
        result_lease,
        shared.inflight.clone(),
        shared.idle.clone(),
    );
    let commit = || -> Result<(), TaskSubmitError> {
        shared.register(&entry)?;
        shared.metrics.record_start(entry.mode, &entry.origin);
        if root.scheduled {
            shared.push_scheduled(root.due, entry.clone());
        } else {
            shared.push_ready(entry.clone());
        }
        Ok(())
    };
    if let Some(reservation) = reservation {
        if !reservation.publish_with(entry.clone(), commit)? {
            shared.rollback_admission(entry.id);
            return Err(TaskSubmitError::IdempotencyConflict);
        }
    } else {
        commit()?;
    }
    drop(admission);
    Ok(RootAdmission { entry })
}

async fn deduplicate(
    shared: &Arc<RuntimeShared>,
    root: &EncodedRoot,
    deadline: Instant,
) -> Result<Deduplication, TaskSubmitError> {
    if root.durable.is_some() {
        return Ok(Deduplication::Fresh(None));
    }
    let Some(key) = root.options.idempotency_key().cloned() else {
        return Ok(Deduplication::Fresh(None));
    };
    let fingerprint = Fingerprint::from_parts(
        root.kind,
        root.version,
        root.runner.mode(),
        &root.payload,
        root.origin.clone(),
        &root.options,
    );
    match shared
        .idempotency
        .admit(
            root.name,
            key,
            fingerprint,
            deadline,
            root.options.cancellation().cloned(),
        )
        .await?
    {
        Admission::Existing(entry) => Ok(Deduplication::Existing(entry)),
        Admission::Fresh(reservation) => Ok(Deduplication::Fresh(Some(reservation))),
    }
}
