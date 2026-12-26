#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::MESH_RPC_REPLAY;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::DomainEventDispatcher;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{OutboxHistoryPage, OutboxHistoryQuery};
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::store::DomainEventStore;
#[cfg(feature = "domain-events-sql")]
use crate::domain_events::store::insert_outbox_in_tx_with_table;
#[cfg(feature = "domain-events-sql")]
use crate::domain_events::tables::DomainEventTables;
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, InboxReceipt, InboxStatsSnapshot, NewOutboxRecord,
    OutboxMeta, OutboxRecord, RelayTickReport, ReplayReport, ReplayRequest,
};
#[cfg(feature = "domain-events-mesh")]
use crate::mesh::MeshClient;
use crate::outbox::OutboxWakeup;
use kxed_runtime::event::Event;
#[cfg(feature = "domain-events-sql")]
use sea_orm::ConnectionTrait;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct DomainEventsInner {
    pub(crate) service_name: String,
    pub(crate) config: Arc<DomainEventsConfig>,
    pub(crate) store: Arc<dyn DomainEventStore>,
    pub(crate) transport: Arc<dyn DomainEventTransport>,
    pub(crate) dispatcher: DomainEventDispatcher,
    pub(crate) relay: Arc<OutboxRelay>,
    pub(crate) wakeup: OutboxWakeup,
    pub(crate) event_bridges: Arc<std::collections::BTreeMap<&'static str, String>>,
    #[cfg(feature = "domain-events-sql")]
    #[allow(dead_code)]
    pub(crate) tables: DomainEventTables,
    #[cfg(feature = "domain-events-mesh")]
    pub(crate) mesh: Option<MeshClient>,
}

/// 面向业务代码的跨服务领域事件句柄，通过 `ctx.domain_events()` 获取。
#[derive(Clone)]
pub struct DomainEvents {
    inner: Option<Arc<DomainEventsInner>>,
}

impl DomainEvents {
    pub(crate) fn new(inner: DomainEventsInner) -> Self {
        Self {
            inner: Some(Arc::new(inner)),
        }
    }

    pub(crate) fn unconfigured() -> Self {
        Self { inner: None }
    }

    pub(crate) fn inner_ref(&self) -> Option<&Arc<DomainEventsInner>> {
        self.inner.as_ref()
    }

    pub(crate) fn require_inner(&self) -> Result<&Arc<DomainEventsInner>, DomainEventError> {
        self.inner.as_ref().ok_or(DomainEventError::NotConfigured)
    }

    pub fn source_service(&self) -> Result<&str, DomainEventError> {
        Ok(self.require_inner()?.service_name.as_str())
    }

    /// 返回当前生效的默认 Outbox 最大投递尝试次数。
    pub fn max_attempts(&self) -> Result<u32, DomainEventError> {
        Ok(self.require_inner()?.config.max_attempts)
    }

    /// 返回当前生效的 `[domain_events]` 运行配置只读引用。
    pub fn config(&self) -> Result<&DomainEventsConfig, DomainEventError> {
        Ok(self.require_inner()?.config.as_ref())
    }

    /// 只读分页查询历史 Outbox 事件（支持事件名、状态、时间半开区间 `[from, to)`、实体键前缀与游标分页），供对账补漏与只读拉取使用。
    pub async fn query_history(
        &self,
        mut query: OutboxHistoryQuery,
    ) -> Result<OutboxHistoryPage, DomainEventError> {
        let inner = self.require_inner()?;
        if query.limit.is_none() {
            query.limit = Some(inner.config.default_replay_limit);
        }
        let _ = query.clone().normalize(inner.config.default_replay_limit)?;
        inner.store.query_outbox_history(query).await
    }

    /// 在业务数据库事务内原子写入 Outbox 记录（默认元数据）；事务回滚则事件一起消失。
    #[cfg(feature = "domain-events-sql")]
    pub async fn emit_in_tx<C, E>(
        &self,
        tx: &C,
        event: &E,
    ) -> Result<OutboxRecord, DomainEventError>
    where
        C: ConnectionTrait,
        E: Event,
    {
        self.emit_in_tx_with(tx, event, OutboxMeta::default()).await
    }

    /// 在业务数据库事务内原子写入带自定义元数据的 Outbox 记录。
    #[cfg(feature = "domain-events-sql")]
    pub async fn emit_in_tx_with<C, E>(
        &self,
        tx: &C,
        event: &E,
        meta: OutboxMeta,
    ) -> Result<OutboxRecord, DomainEventError>
    where
        C: ConnectionTrait,
        E: Event,
    {
        let started = std::time::Instant::now();
        let inner = self.require_inner()?;
        let outbox_table = inner.store.sql_outbox_table().ok_or_else(|| {
            DomainEventError::Unsupported(
                "emit_in_tx requires DomainEvents backed by SqlDomainEventStore".to_owned(),
            )
        })?;
        let new_record = build_new_record(inner, event, meta)?;
        let res = insert_outbox_in_tx_with_table(tx, outbox_table, &new_record).await;
        crate::outbox::trace::record_event(
            "outbox.enqueue",
            "domain_event_tx",
            &inner.service_name,
            E::NAME,
            started,
            res.is_err(),
        );
        let saved = res?;
        inner.wakeup.trigger();
        Ok(saved)
    }

    /// 直接写入当前配置的 Outbox Store（支持 SQL 或纯内存 Store），并立即唤醒 Relay。
    pub async fn emit<E: Event>(&self, event: &E) -> Result<OutboxRecord, DomainEventError> {
        self.emit_with(event, OutboxMeta::default()).await
    }

    /// 直接写入带自定义元数据的 Outbox 记录并唤醒 Relay。
    pub async fn emit_with<E: Event>(
        &self,
        event: &E,
        meta: OutboxMeta,
    ) -> Result<OutboxRecord, DomainEventError> {
        let started = std::time::Instant::now();
        let inner = self.require_inner()?;
        let new_record = build_new_record(inner, event, meta)?;
        let res = inner.store.insert_outbox(new_record).await;
        crate::outbox::trace::record_event(
            "outbox.enqueue",
            "domain_event",
            &inner.service_name,
            E::NAME,
            started,
            res.is_err(),
        );
        let saved = res?;
        inner.wakeup.trigger();
        Ok(saved)
    }

    /// 手动唤醒后台 Outbox Relay（通常在外部事务提交后调用以消除轮询延迟）。
    pub fn notify_relay(&self) {
        if let Some(inner) = &self.inner {
            inner.wakeup.trigger();
        }
    }

    /// 在指定时刻确定性执行一轮 Outbox 认领与投递。
    pub async fn drain_once_at(&self, now_ms: i64) -> Result<RelayTickReport, DomainEventError> {
        self.require_inner()?.relay.drain_once_at(now_ms).await
    }

    /// 查询死信列表。
    pub async fn list_dead_letters(
        &self,
        limit: u32,
    ) -> Result<Vec<OutboxRecord>, DomainEventError> {
        self.require_inner()?.store.list_dead_letters(limit).await
    }

    /// 将指定 `event_id` 的死信重置为待投递并唤醒 Relay。
    pub async fn retry_dead_letter(&self, event_id: &str) -> Result<bool, DomainEventError> {
        let inner = self.require_inner()?;
        let now_ms = kxed_utils::time::now_unix_ms_i64();
        let retried = inner.store.retry_dead_letter(event_id, now_ms).await?;
        if retried {
            inner.wakeup.trigger();
        }
        Ok(retried)
    }

    /// 将全部死信批量重置为待投递并唤醒 Relay。
    pub async fn retry_all_dead_letters(&self) -> Result<u64, DomainEventError> {
        let inner = self.require_inner()?;
        let now_ms = kxed_utils::time::now_unix_ms_i64();
        let count = inner.store.retry_all_dead_letters(now_ms).await?;
        if count > 0 {
            inner.wakeup.trigger();
        }
        Ok(count)
    }

    /// 按 `event_name` 与时间窗口重放已发送历史事件给指定 `consumer_group`。
    pub async fn replay(&self, request: ReplayRequest) -> Result<ReplayReport, DomainEventError> {
        let inner = self.require_inner()?;
        if request.event_name.trim().is_empty() || request.consumer_group.trim().is_empty() {
            return Err(DomainEventError::InvalidArgument(
                "replay event_name and consumer_group must not be empty".to_owned(),
            ));
        }
        let limit = request.limit.unwrap_or(inner.config.default_replay_limit);
        let records = inner
            .store
            .list_sent_for_replay(
                &request.event_name,
                request.from_occurred_at_ms,
                request.to_occurred_at_ms,
                limit,
            )
            .await?;

        let mut report = ReplayReport {
            matched: records.len() as u64,
            ..Default::default()
        };
        let local_target = inner
            .dispatcher
            .has_local_consumer(&request.event_name, &request.consumer_group);

        for record in records {
            let mut envelope = record.to_envelope();
            envelope.target_consumer_group = Some(request.consumer_group.clone());
            envelope.replay = true;

            let res = if local_target {
                inner.dispatcher.dispatch(envelope).await.map(|_| ())
            } else {
                inner.transport.deliver(&envelope).await
            };
            match res {
                Ok(()) => report.delivered += 1,
                Err(err) => {
                    report.failed += 1;
                    report.errors.push(format!("{}: {err}", record.event_id));
                }
            }
        }
        Ok(report)
    }

    /// 经消费端幂等 Inbox 与乱序裁决管线分发入站事件。
    pub async fn dispatch_inbound(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxOutcome>, DomainEventError> {
        self.require_inner()?.dispatcher.dispatch(envelope).await
    }

    /// 经消费端管线分发入站事件并返回含订阅模式、跳过原因与水位的完整回执。
    pub async fn dispatch_inbound_with_receipts(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxReceipt>, DomainEventError> {
        self.require_inner()?
            .dispatcher
            .dispatch_with_receipts(envelope)
            .await
    }

    /// 返回本服务消费端入站分发累计统计快照。
    pub fn inbox_stats(&self) -> Result<InboxStatsSnapshot, DomainEventError> {
        Ok(self.require_inner()?.dispatcher.stats())
    }

    /// 通过 Mesh `_kxed.domain_event.replay.v1` RPC 向源服务请求历史事件重放。
    #[cfg(feature = "domain-events-mesh")]
    pub async fn request_remote_replay(
        &self,
        source_peer: &str,
        request: ReplayRequest,
    ) -> Result<ReplayReport, DomainEventError> {
        let inner = self.require_inner()?;
        let mesh = inner.mesh.as_ref().ok_or(DomainEventError::Unavailable)?;
        mesh.peer(source_peer)
            .call(MESH_RPC_REPLAY, &request)
            .await
            .map_err(|err| DomainEventError::Transport(err.to_string()))
    }
}

fn build_new_record<E: Event>(
    inner: &DomainEventsInner,
    event: &E,
    meta: OutboxMeta,
) -> Result<NewOutboxRecord, DomainEventError> {
    let payload_json =
        serde_json::to_string(event).map_err(|err| DomainEventError::serialize(E::NAME, err))?;
    Ok(build_named_record(inner, E::NAME, payload_json, meta))
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.trim().is_empty())
}

pub(crate) fn build_named_record(
    inner: &DomainEventsInner,
    event_name: &str,
    payload_json: String,
    meta: OutboxMeta,
) -> NewOutboxRecord {
    let now_ms = kxed_utils::time::now_unix_ms_i64();
    let event_id =
        non_empty(meta.event_id).unwrap_or_else(|| kxed_utils::id::next_id().to_string());
    let idempotency_key = non_empty(meta.idempotency_key).unwrap_or_else(|| event_id.clone());
    let partition_key = non_empty(meta.partition_key)
        .or_else(|| meta.entity_key.clone())
        .unwrap_or_else(|| event_id.clone());
    let occurred_at_ms = meta.occurred_at_ms.unwrap_or(now_ms);
    let source_updated_at_ms = meta.source_updated_at_ms.unwrap_or(occurred_at_ms);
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
        source_updated_at_ms,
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
