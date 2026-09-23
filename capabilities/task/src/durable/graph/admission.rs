use super::GraphExecution;
use crate::codec::encode_bounded;
use crate::context::ChildEmitter;
use crate::durable::envelope::Envelope;
use crate::storage::{GraphAppendOutcome, GraphChildAdmission, TaskAdmission};
use crate::{ChildKey, MapEmitError, NormalTask, TaskFuture, TaskId, TaskMode, TaskOptions};
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

impl GraphExecution {
    pub(crate) fn emitter<C: NormalTask>(self: Arc<Self>) -> Arc<dyn ChildEmitter<C>> {
        Arc::new(Emitter::<C>(self, PhantomData))
    }

    async fn emit<C: NormalTask>(&self, key: ChildKey, child: C) -> Result<(), MapEmitError> {
        let mut emission = self.emission.lock().await;
        if !self.lease.is_live() {
            return Err(MapEmitError::Closed);
        }
        if emission.sealed {
            return Err(MapEmitError::Sealed);
        }
        if emission.keys.contains(&key) {
            return Err(MapEmitError::DuplicateKey(key));
        }
        let definition = self.definition().map_err(|_| MapEmitError::Closed)?;
        if emission.emitted >= definition.max_children {
            return Err(MapEmitError::Capacity);
        }
        let limit = C::MAX_ENCODED_INPUT_BYTES
            .min(self.shared.settings.graph_child_payload_bytes)
            .min(self.shared.settings.ready_bytes);
        let payload = std::panic::catch_unwind(AssertUnwindSafe(|| encode_bounded(&child, limit)))
            .map_err(|_| MapEmitError::Serialization)?
            .map_err(|error| match error {
                postcard::Error::SerializeBufferFull => MapEmitError::Capacity,
                _ => MapEmitError::Serialization,
            })?;
        let mut options = TaskOptions::new(C::MAX_ENCODED_RESULT_BYTES)
            .map_err(|_| MapEmitError::Capacity)?
            .with_retry(self.envelope.retry);
        if let Some(key) = &self.envelope.idempotency_key {
            options = options.with_idempotency_key(key.clone());
        }
        if let Some(affinity) = &self.envelope.affinity {
            options = options.with_affinity(affinity.clone());
        }
        let input = Envelope::new(
            TaskMode::Normal,
            payload,
            self.envelope.origin.clone(),
            self.envelope.deadline,
            &options,
        )
        .encode()
        .map_err(|_| MapEmitError::Capacity)?;
        let task = TaskAdmission {
            id: self.child_id(emission.emitted),
            task_type: definition.child_type.clone(),
            fingerprint: blake3::derive_key("kxed.task.graph.child-admission.v1", &input),
            input,
            due_unix_millis: 0,
            scheduled: false,
            idempotency: None,
        };
        let request = GraphChildAdmission {
            root: self.lease.token,
            ordinal: emission.emitted,
            key: key.clone(),
            task,
        };
        let outcome = self
            .request(|| self.lease.store.append_graph_child(request.clone()))
            .await
            .map_err(|_| MapEmitError::Closed)?;
        match outcome {
            GraphAppendOutcome::Inserted | GraphAppendOutcome::Existing => {
                emission.emitted += 1;
                emission.keys.insert(key);
                // 本机空闲领取者已进入轮询等待时，子任务接纳必须主动唤醒。
                self.signals.admitted.notify_one();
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

    fn child_id(&self, ordinal: u32) -> TaskId {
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
    fn emit<'a>(&'a self, key: ChildKey, child: C) -> TaskFuture<'a, Result<(), MapEmitError>> {
        Box::pin(self.0.emit(key, child))
    }

    fn seal(&self) -> TaskFuture<'_, Result<(), MapEmitError>> {
        Box::pin(self.0.seal())
    }
}
