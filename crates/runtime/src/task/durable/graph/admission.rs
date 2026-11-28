use super::{Emission, GraphExecution};
use crate::task::codec::{encode_payload, PayloadError};
use crate::task::context::{duplicate_key, ChildEmitter};
use crate::task::durable::envelope::Envelope;
use crate::task::storage::{
    GraphAppendOutcome, GraphChildBatch, GraphChildEntry, GraphDefinition, TaskAdmission,
    GRAPH_APPEND_BATCH, GRAPH_APPEND_BATCH_BYTES,
};
use crate::task::{ChildKey, MapEmitError, NormalTask, TaskFuture, TaskId, TaskMode, TaskOptions};
use bytes::Bytes;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

impl GraphExecution {
    pub(crate) fn emitter<C: NormalTask>(self: Arc<Self>) -> Arc<dyn ChildEmitter<C>> {
        Arc::new(Emitter::<C>(self, PhantomData))
    }

    /// 整批校验先于任何存储写入；存储按块提交，已提交的块在 map 重放时得到相同记录。
    async fn emit_all<C: NormalTask>(
        &self,
        children: Vec<(ChildKey, C)>,
    ) -> Result<(), MapEmitError> {
        if children.is_empty() {
            return Ok(());
        }
        let mut emission = self.emission.lock().await;
        if !self.lease.is_live() {
            return Err(MapEmitError::Closed);
        }
        if emission.sealed {
            return Err(MapEmitError::Sealed);
        }
        if let Some(key) = duplicate_key(&emission.keys, children.iter().map(|(key, _)| key)) {
            return Err(MapEmitError::DuplicateKey(key));
        }
        let definition = self.definition().map_err(|_| MapEmitError::Closed)?;
        let total = u32::try_from(children.len())
            .ok()
            .and_then(|count| emission.emitted.checked_add(count));
        if total.is_none_or(|total| total > definition.max_children) {
            return Err(MapEmitError::Capacity);
        }
        let mut inputs = Vec::with_capacity(children.len());
        for (key, child) in children {
            inputs.push((key, self.child_input(&child)?));
        }
        let mut inputs = inputs.into_iter().peekable();
        while inputs.peek().is_some() {
            let mut entries = Vec::new();
            let mut bytes = 0;
            while let Some((key, input)) = inputs.next_if(|(key, input)| {
                entries.is_empty()
                    || (entries.len() < GRAPH_APPEND_BATCH
                        && bytes + key.as_str().len() + input.len() <= GRAPH_APPEND_BATCH_BYTES)
            }) {
                bytes += key.as_str().len() + input.len();
                let ordinal = emission.emitted + entries.len() as u32;
                entries.push(self.child_entry(definition, ordinal, key, input));
            }
            self.append(&mut emission, entries).await?;
        }
        Ok(())
    }

    async fn append(
        &self,
        emission: &mut Emission,
        children: Vec<GraphChildEntry>,
    ) -> Result<(), MapEmitError> {
        let batch = GraphChildBatch {
            root: self.lease.token,
            children,
        };
        let outcome = self
            .request(|| self.lease.store.append_graph_children(batch.clone()))
            .await
            .map_err(|_| MapEmitError::Closed)?;
        match outcome {
            GraphAppendOutcome::Inserted | GraphAppendOutcome::Existing => {
                emission.emitted += batch.children.len() as u32;
                emission
                    .keys
                    .extend(batch.children.into_iter().map(|child| child.key));
                self.signals.admitted(crate::task::TaskMode::Normal);
                Ok(())
            }
            GraphAppendOutcome::Fenced => {
                self.lease.revoke();
                Err(MapEmitError::Closed)
            }
            GraphAppendOutcome::Capacity => Err(MapEmitError::Capacity),
            GraphAppendOutcome::Sealed => Err(MapEmitError::Sealed),
        }
    }

    fn child_input<C: NormalTask>(&self, child: &C) -> Result<Bytes, MapEmitError> {
        let limit = C::MAX_ENCODED_INPUT_BYTES
            .min(self.shared.settings.map_child_payload_bytes)
            .min(self.shared.settings.ready_bytes);
        let rejected = |error| match error {
            PayloadError::TooLarge => MapEmitError::Capacity,
            PayloadError::Invalid => MapEmitError::Serialization,
        };
        let plain = std::panic::catch_unwind(AssertUnwindSafe(|| encode_payload(child, limit)))
            .map_err(|_| MapEmitError::Serialization)?
            .map_err(rejected)?;
        let payload =
            crate::task::sealed::seal::<C>(&self.shared.app, plain, limit).map_err(rejected)?;
        let options = TaskOptions::default().with_max_result(C::MAX_ENCODED_RESULT_BYTES);
        options.validate().map_err(|_| MapEmitError::Capacity)?;
        let mut options = options.with_retry(self.envelope.retry);
        if let Some(key) = &self.envelope.idempotency_key {
            options = options.with_idempotency_key(key.clone());
        }
        if let Some(affinity) = &self.envelope.affinity {
            options = options.with_affinity(affinity.clone());
        }
        Envelope::new(
            TaskMode::Normal,
            payload,
            self.envelope.origin.clone(),
            self.envelope.deadline,
            &options,
        )
        .encode()
        .map_err(|_| MapEmitError::Capacity)
    }

    fn child_entry(
        &self,
        definition: &GraphDefinition,
        ordinal: u32,
        key: ChildKey,
        input: Bytes,
    ) -> GraphChildEntry {
        let task = TaskAdmission {
            id: self.child_id(ordinal),
            task_type: definition.child_type.clone(),
            fingerprint: blake3::derive_key("kxed.task.graph.child-admission.v1", &input),
            input,
            due_unix_ms: 0,
            scheduled: false,
            idempotency: None,
            actor: self.actor.clone(),
            priority: crate::task::TaskPriority::Normal,
            trace: kxed_core::trace::current(),
            exclusive: None,
            unique: None,
        };
        GraphChildEntry { ordinal, key, task }
    }

    async fn seal(&self) -> Result<(), MapEmitError> {
        let mut emission = self.emission.lock().await;
        if emission.sealed {
            return Err(MapEmitError::AlreadySealed);
        }
        let sealed = self
            .request(|| {
                self.lease
                    .store
                    .seal_graph(self.lease.token, emission.emitted)
            })
            .await
            .map_err(|_| MapEmitError::Closed)?;
        if !sealed {
            self.lease.revoke();
            return Err(MapEmitError::Closed);
        }
        emission.sealed = true;
        Ok(())
    }

    pub(super) fn child_id(&self, ordinal: u32) -> TaskId {
        let mut input = [0_u8; 36];
        input[..16].copy_from_slice(self.lease.token.id.as_bytes());
        input[16..32].copy_from_slice(&self.lease.token.incarnation);
        input[32..].copy_from_slice(&ordinal.to_be_bytes());
        let digest = blake3::derive_key("kxed.task.stored-graph.child-id.v1", &input);
        let mut id = [0_u8; 16];
        id.copy_from_slice(&digest[..16]);
        TaskId::from_bytes(id)
    }
}

struct Emitter<C>(Arc<GraphExecution>, PhantomData<C>);

impl<C: NormalTask> ChildEmitter<C> for Emitter<C> {
    fn emit_child<'a>(
        &'a self,
        key: ChildKey,
        child: C,
    ) -> TaskFuture<'a, Result<(), MapEmitError>> {
        self.emit_children(vec![(key, child)])
    }

    fn emit_children<'a>(
        &'a self,
        children: Vec<(ChildKey, C)>,
    ) -> TaskFuture<'a, Result<(), MapEmitError>> {
        let root = self.0.clone();
        detached(async move { root.emit_all(children).await })
    }

    fn seal(&self) -> TaskFuture<'_, Result<(), MapEmitError>> {
        let root = self.0.clone();
        detached(async move { root.seal().await })
    }
}

/// 在独立任务中完成存储写入并同步推进本地 `emission` 计数，避免调用方超时丢弃 future 后本地计数停留在原值而与已提交记录冲突。
fn detached<'a>(
    work: impl std::future::Future<Output = Result<(), MapEmitError>> + Send + 'static,
) -> TaskFuture<'a, Result<(), MapEmitError>> {
    let task = tokio::spawn(work);
    Box::pin(async move {
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(MapEmitError::Closed),
        }
    })
}
