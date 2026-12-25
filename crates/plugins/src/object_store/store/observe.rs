//! 对象存储客户端的事件发射与调试 trace 记录辅助方法。

use super::{ObjectStoreClient, ObjectStoreError};
use crate::object_store::events::{
    ObjectStoreEvent, ObjectStoreEventBus, ObjectStoreOperation, error_outcome, redact_path_summary,
};
use crate::object_store::trace::record_op;
use object_store::path::Path;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;

impl ObjectStoreClient {
    /// 返回当前客户端关联的脱敏事件总线。
    pub fn event_bus(&self) -> &ObjectStoreEventBus {
        &self.event_bus
    }

    /// 订阅当前客户端发出的对象存储核心操作脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<ObjectStoreEvent> {
        self.event_bus.subscribe()
    }

    #[must_use]
    pub(crate) fn with_event_bus(mut self, bus: ObjectStoreEventBus) -> Self {
        self.event_bus = bus;
        self
    }

    #[must_use]
    pub(crate) fn with_bucket_label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.bucket = label.into();
        self
    }

    pub(super) fn observe_mutation(
        &self,
        operation: ObjectStoreOperation,
        path: &Path,
        destination: Option<&Path>,
        bytes: Option<u64>,
        started: Instant,
        error: Option<&ObjectStoreError>,
    ) {
        let path_summary = redact_path_summary(path);
        let destination_summary = destination.map(redact_path_summary);
        let outcome = error.map_or("ok", error_outcome);
        let failed = error.is_some();
        record_op(
            operation.as_str(),
            self.backend,
            &self.bucket,
            &path_summary,
            bytes,
            outcome,
            started,
            failed,
        );
        self.event_bus.publish(ObjectStoreEvent {
            backend: self.backend.to_owned(),
            bucket: self.bucket.to_string(),
            operation,
            path_summary,
            destination_summary,
            bytes,
            outcome: outcome.to_owned(),
            duration_ms: kxed_utils::time::duration_ms_i64(started.elapsed()),
            occurred_at_ms: kxed_utils::time::now_unix_ms_i64(),
        });
    }

    pub(super) fn observe_read(
        &self,
        op: &'static str,
        path: Option<&Path>,
        bytes: Option<u64>,
        started: Instant,
        error: Option<&ObjectStoreError>,
    ) {
        let path_summary = path.map(redact_path_summary).unwrap_or_default();
        let outcome = error.map_or("ok", error_outcome);
        record_op(
            op,
            self.backend,
            &self.bucket,
            &path_summary,
            bytes,
            outcome,
            started,
            error.is_some(),
        );
    }
}
