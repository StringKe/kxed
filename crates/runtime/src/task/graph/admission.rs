use super::{ChildId, ChildWork, GraphRoot};
use crate::task::capacity::{ByteLease, CapacityLease};
use crate::task::codec::{encode_payload, PayloadError};
use crate::task::context::{duplicate_key, ChildEmitter};
use crate::task::registry::ErasedRunner;
use crate::task::runtime::RuntimeShared;
use crate::task::{ChildKey, MapEmitError, NormalTask, TaskFuture, TaskSubmitError};
use bytes::Bytes;
use std::future::{poll_fn, Future};
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::task::Poll;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::Instant;

type Leases = (CapacityLease, CapacityLease, ByteLease, CapacityLease);

pub(crate) struct GraphEmitter<C> {
    root: Arc<GraphRoot>,
    runner: Arc<dyn ErasedRunner>,
    marker: PhantomData<C>,
}

impl<C> GraphEmitter<C> {
    pub fn new(root: Arc<GraphRoot>, runner: Arc<dyn ErasedRunner>) -> Self {
        Self {
            root,
            runner,
            marker: PhantomData,
        }
    }
}

impl<C: NormalTask> ChildEmitter<C> for GraphEmitter<C> {
    fn emit_child<'a>(
        &'a self,
        key: ChildKey,
        child: C,
    ) -> TaskFuture<'a, Result<(), MapEmitError>> {
        Box::pin(async move { self.root.admit(key, child, self.runner.clone()).await })
    }

    fn emit_children<'a>(
        &'a self,
        children: Vec<(ChildKey, C)>,
    ) -> TaskFuture<'a, Result<(), MapEmitError>> {
        Box::pin(async move { self.root.admit_all(children, self.runner.clone()).await })
    }

    fn seal(&self) -> TaskFuture<'_, Result<(), MapEmitError>> {
        Box::pin(async move { self.root.seal() })
    }
}

impl GraphRoot {
    async fn admit<C: NormalTask>(
        &self,
        key: ChildKey,
        child: C,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), MapEmitError> {
        self.check_open(false)?;
        self.check_key(&key)?;
        let shared = self.shared.upgrade().ok_or(MapEmitError::Closed)?;
        let payload = encode_child(&shared, &child)?;
        self.admit_payload::<C>(&shared, key, payload, runner).await
    }

    /// 进程内图没有存储往返，整批校验后逐个接纳，每个 child 仍按单个 `emit_child` 背压。
    async fn admit_all<C: NormalTask>(
        &self,
        children: Vec<(ChildKey, C)>,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), MapEmitError> {
        if children.is_empty() {
            return Ok(());
        }
        self.check_open(false)?;
        self.check_batch(&children)?;
        let shared = self.shared.upgrade().ok_or(MapEmitError::Closed)?;
        let mut payloads = Vec::with_capacity(children.len());
        for (key, child) in children {
            payloads.push((key, encode_child(&shared, &child)?));
        }
        for (key, payload) in payloads {
            self.admit_payload::<C>(&shared, key, payload, runner.clone())
                .await?;
        }
        Ok(())
    }

    async fn admit_payload<C: NormalTask>(
        &self,
        shared: &RuntimeShared,
        key: ChildKey,
        payload: Bytes,
        runner: Arc<dyn ErasedRunner>,
    ) -> Result<(), MapEmitError> {
        let graph_bytes = payload.len() + C::MAX_ENCODED_RESULT_BYTES;
        let acquire = async {
            let payload_lease = shared
                .graph_child_payload_pool
                .acquire_raw(payload.len())
                .await?;
            let result_lease = shared
                .graph_child_result_pool
                .acquire_raw(C::MAX_ENCODED_RESULT_BYTES)
                .await?;
            let graph_lease = shared.graph_bytes_pool.acquire(graph_bytes).await?;
            let root_lease = self.root_pool.acquire_raw(graph_bytes).await?;
            Ok::<_, TaskSubmitError>((payload_lease, result_lease, graph_lease, root_lease))
        };
        let admission = crate::task::runtime::deadline_after(shared.settings.admission_timeout);
        let deadline = self.deadline.map_or(admission, |root| root.min(admission));
        let root_deadline = self.deadline.is_some_and(|root| root <= admission);
        let deadline_error = || {
            if root_deadline {
                MapEmitError::DeadlineExceeded
            } else {
                MapEmitError::AdmissionTimeout
            }
        };
        let (acquired, lent) = {
            let waiting = async {
                tokio::select! {
                    biased;
                    _ = self.entry.cancellation.cancelled() => Err(MapEmitError::Cancelled),
                    result = crate::task::runtime::run_before_deadline(Some(deadline), acquire) => match result {
                        Ok(Ok(leases)) => Ok(leases),
                        Ok(Err(error)) => Err(map_capacity(error)),
                        Err(_) => Err(deadline_error()),
                    }
                }
            };
            tokio::pin!(waiting);
            let first = poll_fn(|cx| Poll::Ready(waiting.as_mut().poll(cx))).await;
            match first {
                Poll::Ready(result) => (result, false),
                Poll::Pending => {
                    let lent = self.lend_execution();
                    (waiting.await, lent)
                }
            }
        };
        let deadline_error = deadline_error();
        let published = acquired.and_then(|leases| {
            self.publish::<C>(key, payload, runner, leases, deadline, deadline_error)
        });
        if lent {
            self.reclaim_execution(shared).await;
        }
        published
    }

    fn publish<C: NormalTask>(
        &self,
        key: ChildKey,
        payload: Bytes,
        runner: Arc<dyn ErasedRunner>,
        leases: Leases,
        deadline: Instant,
        deadline_error: MapEmitError,
    ) -> Result<(), MapEmitError> {
        self.check_open(false)?;
        let (payload_lease, result_lease, graph_lease, root_lease) = leases;
        let mut state = self.lock();
        if Instant::now() >= deadline {
            return Err(deadline_error);
        }
        if state.closed {
            return Err(MapEmitError::Closed);
        }
        if state.sealed {
            return Err(MapEmitError::Sealed);
        }
        if state.keys.contains(&key) {
            return Err(MapEmitError::DuplicateKey(key));
        }
        let ordinal = state.next_ordinal;
        let next = ordinal.checked_add(1).ok_or(MapEmitError::Capacity)?;
        let accepted = state
            .report
            .accepted
            .checked_add(1)
            .ok_or(MapEmitError::Capacity)?;
        if accepted > self.per_root_children {
            return Err(MapEmitError::Capacity);
        }
        let work = ChildWork {
            id: ChildId {
                root: self.entry.id,
                ordinal,
            },
            key: key.clone(),
            kind: C::KEY,
            version: C::VERSION,
            runner,
            payload,
            attempt: 0,
            result_limit: C::MAX_ENCODED_RESULT_BYTES,
            _payload_lease: payload_lease,
            result_lease,
            graph_lease,
            root_lease,
            in_flight: None,
        };
        state.keys.insert(key);
        state.next_ordinal = next;
        state.report.accepted = accepted;
        state.ready.insert(ordinal, work);
        drop(state);
        self.notify();
        Ok(())
    }

    pub fn hold_execution(&self, permit: Option<OwnedSemaphorePermit>) {
        *self.execution_slot() = permit;
    }

    pub fn release_execution(&self) {
        let permit = self.execution_slot().take();
        if permit.is_some() {
            drop(permit);
            self.notify();
        }
    }

    fn lend_execution(&self) -> bool {
        let lent = self.execution_slot().is_some();
        self.release_execution();
        lent
    }

    async fn reclaim_execution(&self, shared: &RuntimeShared) {
        self.hold_execution(shared.raw_execution().await);
        if self.is_closed() {
            self.release_execution();
        }
    }

    fn execution_slot(&self) -> std::sync::MutexGuard<'_, Option<OwnedSemaphorePermit>> {
        self.mapper_execution
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn seal(&self) -> Result<(), MapEmitError> {
        self.check_open(true)?;
        let mut state = self.lock();
        if state.closed {
            return Err(MapEmitError::Closed);
        }
        if state.sealed {
            return Err(MapEmitError::AlreadySealed);
        }
        state.sealed = true;
        drop(state);
        self.notify();
        Ok(())
    }

    fn check_open(&self, sealing: bool) -> Result<(), MapEmitError> {
        if self.entry.cancellation.is_cancelled() {
            return Err(MapEmitError::Cancelled);
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(MapEmitError::DeadlineExceeded);
        }
        let state = self.lock();
        if state.closed {
            return Err(MapEmitError::Closed);
        }
        if state.sealed {
            return Err(if sealing {
                MapEmitError::AlreadySealed
            } else {
                MapEmitError::Sealed
            });
        }
        Ok(())
    }

    fn check_key(&self, key: &ChildKey) -> Result<(), MapEmitError> {
        let state = self.lock();
        if state.keys.contains(key) {
            return Err(MapEmitError::DuplicateKey(key.clone()));
        }
        Ok(())
    }

    fn check_batch<C>(&self, children: &[(ChildKey, C)]) -> Result<(), MapEmitError> {
        let state = self.lock();
        if let Some(key) = duplicate_key(&state.keys, children.iter().map(|(key, _)| key)) {
            return Err(MapEmitError::DuplicateKey(key));
        }
        let accepted = u32::try_from(children.len())
            .ok()
            .and_then(|count| state.report.accepted.checked_add(count));
        if accepted.is_none_or(|accepted| accepted > self.per_root_children) {
            return Err(MapEmitError::Capacity);
        }
        Ok(())
    }
}

fn encode_child<C: NormalTask>(shared: &RuntimeShared, child: &C) -> Result<Bytes, MapEmitError> {
    let payload_limit = C::MAX_ENCODED_INPUT_BYTES.min(shared.settings.map_child_payload_bytes);
    let payload =
        std::panic::catch_unwind(AssertUnwindSafe(|| encode_payload(child, payload_limit)))
            .map_err(|_| MapEmitError::Serialization)?
            .map_err(|error| match error {
                PayloadError::TooLarge => MapEmitError::Capacity,
                PayloadError::Invalid => MapEmitError::Serialization,
            })?;
    if payload
        .len()
        .checked_add(C::MAX_ENCODED_RESULT_BYTES)
        .is_none()
        || !shared.graph_child_payload_pool.accepts(payload.len())
        || !shared
            .graph_child_result_pool
            .accepts(C::MAX_ENCODED_RESULT_BYTES)
    {
        return Err(MapEmitError::Capacity);
    }
    Ok(payload)
}

fn map_capacity(error: TaskSubmitError) -> MapEmitError {
    match error {
        TaskSubmitError::Closed => MapEmitError::Closed,
        TaskSubmitError::TooLarge => MapEmitError::Capacity,
        _ => MapEmitError::Capacity,
    }
}
