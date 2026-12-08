use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::DomainEventStore;
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::RelayTickReport;
use kxed_core::plugin::PluginStopToken;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

/// 跨实例安全的 Outbox Relay，负责租约抢占、投递、指数退避重试与死信流转。
pub struct OutboxRelay {
    store: Arc<dyn DomainEventStore>,
    transport: Arc<dyn DomainEventTransport>,
    config: Arc<DomainEventsConfig>,
    instance_id: String,
    wake: Arc<Notify>,
    round_seq: AtomicU64,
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
            instance_id,
            wake,
            round_seq: AtomicU64::new(0),
        }
    }

    /// 触发即时唤醒，避免等待下一个 `poll_interval`。
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    /// 在指定时刻执行一轮确定性 Outbox 认领与投递，供测试与手工驱动使用。
    pub async fn drain_once_at(&self, now_ms: i64) -> Result<RelayTickReport, DomainEventError> {
        let seq = self.round_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let lease_token = format!("{}:{seq}", self.instance_id);
        self.run_single_round(&lease_token, now_ms).await
    }

    /// 后台主循环：支持 `Notify` 即时唤醒与 `poll_interval` 兜底，停机时主动交还租约。
    pub async fn run(self: Arc<Self>, stop: PluginStopToken) {
        let poll_interval = self.config.poll_interval;
        loop {
            let now_ms = crate::time::now_unix_ms_i64();
            let seq = self.round_seq.fetch_add(1, Ordering::Relaxed) + 1;
            let lease_token = format!("{}:{seq}", self.instance_id);
            let run_round = self.run_single_round(&lease_token, now_ms);
            tokio::select! {
                () = stop.cancelled() => {
                    let _ = self.store.surrender_leases(&lease_token, crate::time::now_unix_ms_i64()).await;
                    return;
                }
                result = run_round => {
                    if let Err(err) = result {
                        tracing::warn!(error = %err, "domain events outbox relay tick failed");
                    }
                }
            }

            tokio::select! {
                () = stop.cancelled() => return,
                () = self.wake.notified() => {}
                () = tokio::time::sleep(poll_interval) => {}
            }
        }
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
        for record in records {
            let envelope = record.to_envelope();
            match self.transport.deliver(&envelope).await {
                Ok(()) => {
                    if self.store.mark_sent(lease_token, record.id, now_ms).await? {
                        report.sent += 1;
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
                    }
                }
            }
        }
        Ok(report)
    }
}
