//! 进程内事件到跨服务 DomainEvents Outbox 的声明式桥接支持。

use crate::domain_events::error::DomainEventError;
use crate::domain_events::service::{DomainEvents, DomainEventsInner};
use crate::domain_events::types::{NewOutboxRecord, OutboxMeta, OutboxRecord};
use kxed_runtime::event::Event;

impl DomainEvents {
    /// 查询进程内事件类型 `E` 是否已通过 `DomainEventsPlugin::bridge_event::<E>(...)` 登记桥接，返回目标跨服务事件名。
    pub fn bridged_event_name<E: Event>(&self) -> Option<&str> {
        self.bridged_event_name_for(E::NAME)
    }

    /// 按进程内事件声明名查询其桥接目标跨服务事件名。
    pub fn bridged_event_name_for(&self, source_event_name: &str) -> Option<&str> {
        self.inner_ref()?
            .event_bridges
            .get(source_event_name)
            .map(String::as_str)
    }

    /// 按显式事件名与已序列化 JSON 载荷直接写入 Outbox 并唤醒 Relay。
    pub async fn emit_named(
        &self,
        event_name: &str,
        payload_json: String,
        meta: OutboxMeta,
    ) -> Result<OutboxRecord, DomainEventError> {
        if event_name.trim().is_empty() {
            return Err(DomainEventError::InvalidArgument(
                "domain event name must not be empty".to_owned(),
            ));
        }
        let started = std::time::Instant::now();
        let inner = self.require_inner()?;
        let new_record = build_named_record(inner, event_name, payload_json, meta);
        let res = inner.store.insert_outbox(new_record).await;
        crate::outbox::trace::record_event(
            "outbox.enqueue",
            "domain_event_bridge",
            &inner.service_name,
            event_name,
            started,
            res.is_err(),
        );
        let saved = res?;
        inner.wakeup.trigger();
        Ok(saved)
    }

    /// 将已登记桥接的进程内事件 `E` 转发写入跨服务 Outbox；未登记桥接时返回 `Ok(None)`。
    pub async fn forward_bridged<E: Event>(
        &self,
        event: &E,
    ) -> Result<Option<OutboxRecord>, DomainEventError> {
        self.forward_bridged_with(event, OutboxMeta::default())
            .await
    }

    /// 将已登记桥接的进程内事件 `E` 带自定义元数据转发写入跨服务 Outbox；未登记桥接时返回 `Ok(None)`。
    pub async fn forward_bridged_with<E: Event>(
        &self,
        event: &E,
        meta: OutboxMeta,
    ) -> Result<Option<OutboxRecord>, DomainEventError> {
        let Some(target_name) = self.bridged_event_name::<E>().map(str::to_owned) else {
            return Ok(None);
        };
        let payload_json = serde_json::to_string(event)
            .map_err(|err| DomainEventError::serialize(E::NAME, err))?;
        self.emit_named(&target_name, payload_json, meta)
            .await
            .map(Some)
    }

    /// 按进程内事件名与 JSON 载荷转发桥接事件（便于统一事件总线/订阅器转发）；未登记桥接时返回 `Ok(None)`。
    pub async fn forward_bridged_json(
        &self,
        source_event_name: &str,
        payload_json: String,
        meta: OutboxMeta,
    ) -> Result<Option<OutboxRecord>, DomainEventError> {
        let Some(target_name) = self
            .bridged_event_name_for(source_event_name)
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        self.emit_named(&target_name, payload_json, meta)
            .await
            .map(Some)
    }
}

pub(crate) fn build_new_record<E: Event>(
    inner: &DomainEventsInner,
    event: &E,
    meta: OutboxMeta,
) -> Result<NewOutboxRecord, DomainEventError> {
    let payload_json =
        serde_json::to_string(event).map_err(|err| DomainEventError::serialize(E::NAME, err))?;
    Ok(build_named_record(inner, E::NAME, payload_json, meta))
}

pub(crate) fn build_named_record(
    inner: &DomainEventsInner,
    event_name: &str,
    payload_json: String,
    meta: OutboxMeta,
) -> NewOutboxRecord {
    let non_empty = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    let now_ms = kxed_utils::time::now_unix_ms_i64();
    let event_id =
        non_empty(meta.event_id).unwrap_or_else(|| kxed_utils::id::next_id().to_string());
    let idempotency_key = non_empty(meta.idempotency_key).unwrap_or_else(|| event_id.clone());
    let partition_key = non_empty(meta.partition_key)
        .or_else(|| meta.entity_key.clone())
        .unwrap_or_else(|| event_id.clone());
    let occurred_at_ms = meta.occurred_at_ms.unwrap_or(now_ms);
    NewOutboxRecord {
        event_id,
        source_service: inner.service_name.clone(),
        event_name: event_name.to_owned(),
        schema_version: meta.schema_version.unwrap_or(1),
        idempotency_key,
        partition_key,
        entity_key: meta.entity_key,
        payload_json,
        occurred_at_ms,
        source_updated_at_ms: meta.source_updated_at_ms.unwrap_or(occurred_at_ms),
        max_attempts: meta
            .max_attempts
            .unwrap_or(inner.config.max_attempts)
            .max(1),
        created_at_ms: now_ms,
        request_id: non_empty(meta.request_id).or_else(kxed_core::audit::current_request_id),
        traceparent: non_empty(meta.traceparent)
            .or_else(|| kxed_core::trace::current().map(kxed_core::TraceContext::to_traceparent)),
    }
}
