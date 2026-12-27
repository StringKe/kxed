use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::DomainEventStore;
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::{OutboxRecord, RelayTickReport};
use crate::outbox::LeaseOwner;
use futures_util::stream::{self, StreamExt as _};
use kxed_core::plugin::{BackgroundDrain, PluginStopToken};
use kxed_core::{RequestContext, TraceContext};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Notify;
use tracing::Instrument as _;

/// 跨实例安全的 Outbox Relay，复用 `crate::outbox` 统一租约令牌与后台循环底座。
pub struct OutboxRelay {
    store: Arc<dyn DomainEventStore>,
    transport: Arc<dyn DomainEventTransport>,
    config: Arc<DomainEventsConfig>,
    owner: LeaseOwner,
    wake: Arc<Notify>,
}

impl OutboxRelay {
    pub fn new(
        store: Arc<dyn DomainEventStore>,
        transport: Arc<dyn DomainEventTransport>,
        config: Arc<DomainEventsConfig>,
        instance_id: String,
        wake: Arc<Notify>,
    ) -> Self {
        Self {
            store,
            transport,
            config,
            owner: LeaseOwner::with_prefix(instance_id),
            wake,
        }
    }

    /// 触发即时唤醒，避免等待下一个 `poll_interval`。
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn instance_id(&self) -> &str {
        self.owner.prefix()
    }

    /// 在指定时刻执行一轮确定性 Outbox 认领与投递，供测试与手工驱动使用。
    pub async fn drain_once_at(&self, now_ms: i64) -> Result<RelayTickReport, DomainEventError> {
        let lease_token = self.owner.next_token();
        self.run_single_round(&lease_token, now_ms).await
    }

    /// 后台主循环：支持 `Notify` 即时唤醒与 `poll_interval` 兜底，停机时主动交还租约。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) {
        self.run_with_drain(stop, BackgroundDrain::new()).await;
    }

    /// 后台主循环：复用统一 `crate::outbox::run_relay_loop_with_drain`，响应 `/drain/tasks` 暂停/恢复协调与进程停机，停机时交还租约。
    pub async fn run_with_drain(self: Arc<Self>, stop: PluginStopToken, drain: BackgroundDrain) {
        let poll_interval = self.config.poll_interval;
        let wake = Arc::clone(&self.wake);
        crate::outbox::run_relay_loop_with_drain(
            poll_interval,
            wake,
            stop,
            drain,
            || self.owner.next_token(),
            |lease_token| {
                let this = Arc::clone(&self);
                let token = lease_token.clone();
                Box::pin(async move {
                    match this
                        .run_single_round(&token, kxed_utils::time::now_unix_ms_i64())
                        .await
                    {
                        Ok(report) => {
                            if should_continue_immediately(&report, this.config.batch_size) {
                                this.wake.notify_one();
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "domain events outbox relay tick failed");
                        }
                    }
                })
            },
            |lease_token| {
                let this = Arc::clone(&self);
                async move {
                    let _ = this
                        .store
                        .surrender_leases(&lease_token, kxed_utils::time::now_unix_ms_i64())
                        .await;
                }
            },
        )
        .await;
    }

    async fn run_single_round(
        &self,
        lease_token: &str,
        now_ms: i64,
    ) -> Result<RelayTickReport, DomainEventError> {
        let lease_until_ms = now_ms.saturating_add(self.config.lease_duration_ms());
        let records = self
            .store
            .claim_outbox(lease_token, now_ms, lease_until_ms, self.config.batch_size)
            .await?;
        let mut report = RelayTickReport {
            claimed: records.len() as u64,
            ..Default::default()
        };
        let groups = group_by_ordering_key(records);
        let concurrency = self.config.relay_concurrency.max(1);
        let mut results = stream::iter(groups)
            .map(|group| self.deliver_group(lease_token, now_ms, group))
            .buffer_unordered(concurrency);
        while let Some(group_report) = results.next().await {
            let group_report = group_report?;
            report.sent += group_report.sent;
            report.retried += group_report.retried;
            report.dead_lettered += group_report.dead_lettered;
        }
        Ok(report)
    }

    async fn deliver_group(
        &self,
        lease_token: &str,
        now_ms: i64,
        records: Vec<OutboxRecord>,
    ) -> Result<RelayTickReport, DomainEventError> {
        let mut report = RelayTickReport::default();
        let mut iter = records.into_iter();
        while let Some(record) = iter.next() {
            let envelope = record.to_envelope();
            let deliver_span = envelope
                .traceparent
                .as_deref()
                .and_then(TraceContext::from_traceparent)
                .and_then(|parent| kxed_core::trace::instrument(&parent, "outbox.deliver"))
                .unwrap_or_else(|| {
                    tracing::info_span!(
                        "outbox.deliver",
                        event_id = %envelope.event_id,
                        event_name = %envelope.event_name,
                        request_id = envelope.request_id.as_deref().unwrap_or("")
                    )
                });
            let deliver = async {
                let fut = self.transport.deliver(&envelope);
                match &envelope.request_id {
                    Some(req_id) => {
                        let req_ctx = RequestContext::for_audit(req_id.clone());
                        kxed_core::audit::within_request(req_ctx, fut).await
                    }
                    None => fut.await,
                }
            }
            .instrument(deliver_span);
            match deliver.await {
                Ok(()) => {
                    if self.store.mark_sent(lease_token, record.id, now_ms).await? {
                        report.sent += 1;
                    } else {
                        self.release_remaining(lease_token, iter).await?;
                        break;
                    }
                }
                Err(err) => {
                    let message = err.to_string();
                    if record.attempts >= record.max_attempts {
                        if self
                            .store
                            .mark_dead_letter(lease_token, record.id, &message)
                            .await?
                        {
                            report.dead_lettered += 1;
                        } else {
                            self.release_remaining(lease_token, iter).await?;
                            break;
                        }
                    } else {
                        let next_at =
                            now_ms.saturating_add(self.config.backoff_ms(record.attempts));
                        if self
                            .store
                            .reschedule(lease_token, record.id, next_at, &message)
                            .await?
                        {
                            report.retried += 1;
                        }
                        self.release_remaining(lease_token, iter).await?;
                        break;
                    }
                }
            }
        }
        Ok(report)
    }

    async fn release_remaining(
        &self,
        lease_token: &str,
        remaining: impl Iterator<Item = OutboxRecord>,
    ) -> Result<(), DomainEventError> {
        let ids: Vec<i64> = remaining.map(|r| r.id).collect();
        if !ids.is_empty() {
            let _ = self.store.release_claimed_leases(lease_token, &ids).await?;
        }
        Ok(())
    }
}

fn should_continue_immediately(report: &RelayTickReport, batch_size: u32) -> bool {
    report.claimed >= u64::from(batch_size) && report.sent > 0
}

fn group_by_ordering_key(records: Vec<OutboxRecord>) -> Vec<Vec<OutboxRecord>> {
    let mut index_by_key: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<Vec<OutboxRecord>> = Vec::new();
    for record in records {
        let key = record.ordering_key().to_owned();
        if let Some(&idx) = index_by_key.get(&key) {
            groups[idx].push(record);
        } else {
            let idx = groups.len();
            index_by_key.insert(key, idx);
            groups.push(vec![record]);
        }
    }
    groups
}
