use super::{ChildId, ChildWork, GraphRoot};
use crate::codec::encode_bounded;
use crate::context::{duplicate_key, ChildEmitter};
use crate::registry::ErasedRunner;
use crate::runtime::RuntimeShared;
use crate::{ChildKey, MapEmitError, NormalTask, TaskFuture, TaskSubmitError};
use bytes::Bytes;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use tokio::time::Instant;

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
    fn emit<'a>(&'a self, key: ChildKey, child: C) -> TaskFuture<'a, Result<(), MapEmitError>> {
        Box::pin(async move { self.root.admit(key, child, self.runner.clone()).await })
    }

    fn emit_all<'a>(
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

    /// 进程内图没有存储往返，整批校验后逐个接纳，每个 child 仍按单个 `emit` 背压。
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
        let admission = crate::runtime::deadline_after(shared.settings.admission_deadline);
        let deadline = self.deadline.map_or(admission, |root| root.min(admission));
        let root_deadline = self.deadline.is_some_and(|root| root <= admission);
        let deadline_error = || {
            if root_deadline {
                MapEmitError::DeadlineExceeded
            } else {
                MapEmitError::AdmissionTimeout
            }
        };
        let acquired = tokio::select! {
            biased;
            _ = self.entry.cancellation.cancelled() => return Err(MapEmitError::Cancelled),
            result = crate::runtime::run_before_deadline(Some(deadline), acquire) => match result {
                Ok(Ok(leases)) => leases,
                Ok(Err(error)) => return Err(map_capacity(error)),
                Err(_) => return Err(deadline_error()),
            }
        };
        self.check_open(false)?;
        let (payload_lease, result_lease, graph_lease, root_lease) = acquired;
        let mut state = self.lock();
        if Instant::now() >= deadline {
            return Err(deadline_error());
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
            kind: C::KIND,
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
    let payload_limit = C::MAX_ENCODED_INPUT_BYTES.min(shared.settings.graph_child_payload_bytes);
    let payload =
        std::panic::catch_unwind(AssertUnwindSafe(|| encode_bounded(child, payload_limit)))
            .map_err(|_| MapEmitError::Serialization)?
            .map_err(|error| match error {
                postcard::Error::SerializeBufferFull => MapEmitError::Capacity,
                _ => MapEmitError::Serialization,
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
