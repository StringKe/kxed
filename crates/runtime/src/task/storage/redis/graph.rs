use super::{commit, graph_record, lease, record, scripts, RedisTaskStore};
use crate::task::storage::{
    GraphAppendOutcome, GraphChildAdmission, GraphChildBatch, GraphChildrenQuery, GraphDefinition,
    GraphMapCheckpoint, GraphProgress, GraphStore, StoredGraph, StoredGraphChild, TaskLease,
    TaskStoreError,
};
use crate::task::{ChildKey, TaskFuture};
use bytes::Bytes;
use fred::types::Value;
use serde_json::json;

impl GraphStore for RedisTaskStore {
    fn open_graph(
        &self,
        root: TaskLease,
        definition: GraphDefinition,
    ) -> TaskFuture<'_, Result<Option<StoredGraph>, TaskStoreError>> {
        Box::pin(async move {
            definition.validate()?;
            let metadata = graph_record::GraphRecord::new(root, &definition)?;
            let value = self
                .graph_call(
                    "open",
                    root,
                    json!({"lease": lease(root), "graph": metadata}),
                    &[definition.cancelled_child_result],
                )
                .await?;
            if value.is_null() {
                Ok(None)
            } else {
                graph_record::decode(root, value).map(Some)
            }
        })
    }

    fn append_graph_child(
        &self,
        child: GraphChildAdmission,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        self.append_graph_children(child.into())
    }

    fn append_graph_children(
        &self,
        batch: GraphChildBatch,
    ) -> TaskFuture<'_, Result<GraphAppendOutcome, TaskStoreError>> {
        Box::pin(async move {
            batch.validate()?;
            let mut children = Vec::with_capacity(batch.children.len());
            let mut inputs = Vec::with_capacity(batch.children.len());
            for child in batch.children {
                let mut metadata = record::Record::new(&child.task, self.inner.actor_id)?;
                metadata.ordinal = Some(child.ordinal);
                metadata.child_key = Some(const_hex::encode(child.key.as_str()));
                metadata.initial_digest = Some(const_hex::encode(blake3::derive_key(
                    "kxed.task.graph.child-input.v1",
                    &child.task.input,
                )));
                children.push(json!({
                    "record": metadata, "input_bytes": child.task.input.len(), "key_bytes": child.key.as_str().len(),
                }));
                inputs.push(child.task.input);
            }
            let request = json!({"lease": lease(batch.root), "children": children});
            let value = self
                .graph_call("append", batch.root, request, &inputs)
                .await?;
            if value.is_null() {
                return Ok(GraphAppendOutcome::Fenced);
            }
            match value.convert::<String>().map_err(record::corrupt)?.as_str() {
                "inserted" => Ok(GraphAppendOutcome::Inserted),
                "existing" => Ok(GraphAppendOutcome::Existing),
                "capacity" => Ok(GraphAppendOutcome::Capacity),
                "sealed" => Ok(GraphAppendOutcome::Sealed),
                _ => Err(TaskStoreError::CorruptRecord),
            }
        })
    }

    fn seal_graph(
        &self,
        root: TaskLease,
        emitted: u32,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.graph_flag(
                "seal",
                root,
                json!({"lease": lease(root), "emitted": emitted}),
                &[],
            )
            .await
        })
    }

    fn checkpoint_graph_map(
        &self,
        checkpoint: GraphMapCheckpoint,
    ) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            checkpoint.validate()?;
            let request = json!({"lease": lease(checkpoint.root), "emitted": checkpoint.emitted, "mapper": checkpoint.mapper_state.is_some()});
            self.graph_flag(
                "checkpoint_map",
                checkpoint.root,
                request,
                &[checkpoint.mapper_state.unwrap_or_default()],
            )
            .await
        })
    }

    fn begin_graph_reduce(&self, root: TaskLease) -> TaskFuture<'_, Result<bool, TaskStoreError>> {
        Box::pin(async move {
            self.graph_flag("reduce", root, json!({"lease": lease(root)}), &[])
                .await
        })
    }

    fn graph_progress(
        &self,
        root: TaskLease,
    ) -> TaskFuture<'_, Result<Option<GraphProgress>, TaskStoreError>> {
        Box::pin(async move {
            let value = self
                .eval(
                    &scripts::GRAPH,
                    "progress",
                    json!({"lease": lease(root)}),
                    &[],
                )
                .await?;
            if value.is_null() {
                return Ok(None);
            }
            let (value, terminal_children): (Value, u32) =
                value.convert().map_err(record::corrupt)?;
            let graph = graph_record::decode(root, value)?;
            if terminal_children > graph.emitted {
                return Err(TaskStoreError::CorruptRecord);
            }
            Ok(Some(GraphProgress {
                graph,
                terminal_children,
            }))
        })
    }

    fn batch_progress(
        &self,
        root: crate::task::TaskId,
    ) -> TaskFuture<'_, Result<Option<crate::task::storage::BatchProgress>, TaskStoreError>> {
        Box::pin(async move {
            let request = json!({"id": root.to_string()});
            let value = self.eval(&scripts::GRAPH, "batch", request, &[]).await?;
            if value.is_null() {
                return Ok(None);
            }
            let (total, sealed, pending, succeeded, failed): (u32, u8, u32, u32, u32) =
                value.convert().map_err(record::corrupt)?;
            let finished = total
                .checked_sub(pending)
                .ok_or(TaskStoreError::CorruptRecord)?;
            let cancelled = finished
                .checked_sub(succeeded.saturating_add(failed))
                .ok_or(TaskStoreError::CorruptRecord)?;
            Ok(Some(crate::task::storage::BatchProgress {
                total,
                sealed: sealed == 1,
                succeeded,
                failed,
                cancelled,
            }))
        })
    }

    fn graph_children(
        &self,
        query: GraphChildrenQuery,
    ) -> TaskFuture<'_, Result<Option<Vec<StoredGraphChild>>, TaskStoreError>> {
        Box::pin(async move {
            query.validate()?;
            let value = self.eval(&scripts::GRAPH, "children", json!({"lease": lease(query.root), "after": query.after.map_or(json!(false), |after| json!(after)), "limit": query.limit}), &[]).await?;
            if value.is_null() {
                return Ok(None);
            }
            let rows: Vec<(u32, String, Value)> = value.convert().map_err(record::corrupt)?;
            let mut children = Vec::with_capacity(rows.len());
            for (ordinal, key, value) in rows {
                let key = String::from_utf8(const_hex::decode(key).map_err(record::corrupt)?)
                    .map_err(record::corrupt)?;
                children.push(StoredGraphChild {
                    ordinal,
                    key: ChildKey::new(key).map_err(record::corrupt)?,
                    task: record::decode(value)?,
                });
            }
            Ok(Some(children))
        })
    }
}

impl RedisTaskStore {
    async fn graph_call(
        &self,
        operation: &str,
        root: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<Value, TaskStoreError> {
        self.eval(&scripts::GRAPH, operation, request, bytes)
            .await
            .map_err(|error| commit(error, root.id))
    }

    async fn graph_flag(
        &self,
        operation: &str,
        root: TaskLease,
        request: serde_json::Value,
        bytes: &[Bytes],
    ) -> Result<bool, TaskStoreError> {
        let value = self.graph_call(operation, root, request, bytes).await?;
        if value.is_null() {
            Ok(false)
        } else {
            value.convert().map_err(record::corrupt)
        }
    }
}
