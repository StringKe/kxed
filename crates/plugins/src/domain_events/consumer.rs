use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::{DomainEventStore, InboxCommit, is_stale_version};
use crate::domain_events::subscription::{SubscriptionEntry, SubscriptionHandler};
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, InboxReceipt, InboxSkipReason, InboxStats,
    InboxStatsSnapshot, SubscriptionMode, VersionedKey, WatermarkRecord, WatermarkSnapshot,
};
use kxed_core::AppCtx;
use std::sync::Arc;

pub use crate::domain_events::subscription::{SubscriptionHandle, SubscriptionRegistry};

/// 消费端幂等 Inbox 与乱序版本裁决调度器。
#[derive(Clone)]
pub struct DomainEventDispatcher {
    store: Arc<dyn DomainEventStore>,
    registry: Arc<SubscriptionRegistry>,
    app_ctx: Option<AppCtx>,
    stats: Arc<InboxStats>,
}

impl DomainEventDispatcher {
    pub fn new(store: Arc<dyn DomainEventStore>, registry: Arc<SubscriptionRegistry>) -> Self {
        Self {
            store,
            registry,
            app_ctx: None,
            stats: Arc::new(InboxStats::default()),
        }
    }

    /// 绑定应用上下文，供 `subscribe*_ctx` 订阅回调读取已注册插件状态。
    #[must_use]
    pub fn with_app_ctx(mut self, ctx: AppCtx) -> Self {
        self.app_ctx = Some(ctx);
        self
    }

    pub fn has_local_consumer(&self, event_name: &str, consumer_group: &str) -> bool {
        self.registry.has_consumer_group(event_name, consumer_group)
    }

    /// 返回当前调度器的入站处理与跳过统计快照。
    pub fn stats(&self) -> InboxStatsSnapshot {
        self.stats.snapshot()
    }

    /// 分发一条入站领域事件；若指定了 `target_consumer_group` 且本地无匹配订阅，已有 Inbox 记录则幂等确认，否则返回 `ConsumerGroupNotFound`。
    pub async fn dispatch(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxOutcome>, DomainEventError> {
        let receipts = self.dispatch_with_receipts(envelope).await?;
        Ok(receipts.into_iter().map(|r| r.outcome).collect())
    }

    /// 分发一条入站领域事件并返回含订阅模式、跳过原因与实体水位的完整回执。
    pub async fn dispatch_with_receipts(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxReceipt>, DomainEventError> {
        let matched: Vec<&SubscriptionEntry> = self
            .registry
            .by_event
            .get(&envelope.event_name)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| {
                        envelope
                            .target_consumer_group
                            .as_deref()
                            .is_none_or(|target| entry.consumer_group == target)
                    })
                    .collect()
            })
            .unwrap_or_default();

        if matched.is_empty() {
            if let Some(target) = envelope.target_consumer_group.as_deref() {
                let seen = self
                    .store
                    .has_inbox_event(target, &envelope.source_service, &envelope.event_id)
                    .await?;
                if seen {
                    let receipt = InboxReceipt {
                        consumer_group: target.to_owned(),
                        mode: SubscriptionMode::EveryEvent,
                        outcome: InboxOutcome::DuplicateSkipped,
                        skip_reason: Some(InboxSkipReason::DuplicateEventId),
                        entity_key: envelope.entity_key,
                        watermark: None,
                    };
                    self.stats.record(&receipt);
                    return Ok(vec![receipt]);
                }
                return Err(DomainEventError::ConsumerGroupNotFound {
                    event_name: envelope.event_name,
                    consumer_group: target.to_owned(),
                });
            }
            return Ok(Vec::new());
        }

        let mut receipts = Vec::with_capacity(matched.len());
        for entry in matched {
            let receipt = self.dispatch_single(entry, &envelope).await?;
            self.stats.record(&receipt);
            receipts.push(receipt);
        }
        Ok(receipts)
    }

    async fn dispatch_single(
        &self,
        entry: &SubscriptionEntry,
        envelope: &DomainEventEnvelope,
    ) -> Result<InboxReceipt, DomainEventError> {
        #[cfg_attr(
            not(feature = "domain-events-sql"),
            allow(clippy::infallible_destructuring_match)
        )]
        let handler = match &entry.handler {
            SubscriptionHandler::AtLeastOnce(handler) => handler,
            #[cfg(feature = "domain-events-sql")]
            SubscriptionHandler::TransactionalSql(handler) => {
                return self.dispatch_tx_single(entry, handler, envelope).await;
            }
        };
        let now_ms = kxed_utils::time::now_unix_ms_i64();
        let seen = self
            .store
            .has_inbox_event(
                &entry.consumer_group,
                &envelope.source_service,
                &envelope.event_id,
            )
            .await?;
        if seen {
            return Ok(build_receipt(
                entry,
                InboxOutcome::DuplicateSkipped,
                Some(InboxSkipReason::DuplicateEventId),
                envelope.entity_key.clone(),
                None,
            ));
        }

        let versioned_key = resolve_versioned_key(entry, envelope)?;
        let entity_key = versioned_key
            .as_ref()
            .map(|vk| vk.entity_key.clone())
            .or_else(|| envelope.entity_key.clone());
        if let Some(ref vk) = versioned_key
            && !vk.force_override
            && let Some(existing) = self
                .store
                .get_watermark(&entry.consumer_group, &vk.entity_key)
                .await?
            && is_stale_version(vk.schema_version, vk.source_updated_at_ms, &existing)
        {
            let inserted = self
                .store
                .commit_inbox(InboxCommit {
                    consumer_group: entry.consumer_group.clone(),
                    source_service: envelope.source_service.clone(),
                    event_id: envelope.event_id.clone(),
                    event_name: envelope.event_name.clone(),
                    outcome: InboxOutcome::StaleIgnored,
                    versioned_key: None,
                    processed_at_ms: now_ms,
                })
                .await?;
            return Ok(if inserted {
                build_receipt(
                    entry,
                    InboxOutcome::StaleIgnored,
                    Some(InboxSkipReason::StaleEntityWatermark),
                    entity_key,
                    Some(watermark_snapshot(&existing)),
                )
            } else {
                build_receipt(
                    entry,
                    InboxOutcome::DuplicateSkipped,
                    Some(InboxSkipReason::DuplicateEventId),
                    entity_key,
                    None,
                )
            });
        }

        handler(self.app_ctx.clone(), envelope.clone()).await?;

        let applied_watermark = versioned_key.as_ref().map(|vk| WatermarkSnapshot {
            entity_key: vk.entity_key.clone(),
            schema_version: vk.schema_version,
            source_updated_at_ms: vk.source_updated_at_ms,
        });
        let inserted = self
            .store
            .commit_inbox(InboxCommit {
                consumer_group: entry.consumer_group.clone(),
                source_service: envelope.source_service.clone(),
                event_id: envelope.event_id.clone(),
                event_name: envelope.event_name.clone(),
                outcome: InboxOutcome::Processed,
                versioned_key,
                processed_at_ms: now_ms,
            })
            .await?;
        Ok(if inserted {
            build_receipt(
                entry,
                InboxOutcome::Processed,
                None,
                entity_key,
                applied_watermark,
            )
        } else {
            build_receipt(
                entry,
                InboxOutcome::DuplicateSkipped,
                Some(InboxSkipReason::DuplicateEventId),
                entity_key,
                None,
            )
        })
    }

    #[cfg(feature = "domain-events-sql")]
    async fn dispatch_tx_single(
        &self,
        entry: &SubscriptionEntry,
        handler: &crate::domain_events::subscription::ErasedTxEventHandler,
        envelope: &DomainEventEnvelope,
    ) -> Result<InboxReceipt, DomainEventError> {
        let versioned_key = resolve_versioned_key(entry, envelope)?;
        let entity_key = versioned_key
            .as_ref()
            .map(|vk| vk.entity_key.clone())
            .or_else(|| envelope.entity_key.clone());
        let handler = Arc::clone(handler);
        let env_clone = envelope.clone();
        let app_ctx = self.app_ctx.clone();
        let outcome = self
            .store
            .execute_inbox_tx(
                &entry.consumer_group,
                envelope,
                versioned_key.clone(),
                Box::new(move |tx| handler(app_ctx, tx, env_clone)),
            )
            .await?;
        let (skip_reason, watermark) = match outcome {
            InboxOutcome::Processed => (
                None,
                versioned_key.as_ref().map(|vk| WatermarkSnapshot {
                    entity_key: vk.entity_key.clone(),
                    schema_version: vk.schema_version,
                    source_updated_at_ms: vk.source_updated_at_ms,
                }),
            ),
            InboxOutcome::DuplicateSkipped => (Some(InboxSkipReason::DuplicateEventId), None),
            InboxOutcome::StaleIgnored => {
                let existing = match versioned_key.as_ref() {
                    Some(vk) => self
                        .store
                        .get_watermark(&entry.consumer_group, &vk.entity_key)
                        .await?
                        .map(|wm| watermark_snapshot(&wm)),
                    None => None,
                };
                (Some(InboxSkipReason::StaleEntityWatermark), existing)
            }
        };
        Ok(build_receipt(
            entry,
            outcome,
            skip_reason,
            entity_key,
            watermark,
        ))
    }
}

fn build_receipt(
    entry: &SubscriptionEntry,
    outcome: InboxOutcome,
    skip_reason: Option<InboxSkipReason>,
    entity_key: Option<String>,
    watermark: Option<WatermarkSnapshot>,
) -> InboxReceipt {
    InboxReceipt {
        consumer_group: entry.consumer_group.clone(),
        mode: entry.mode,
        outcome,
        skip_reason,
        entity_key,
        watermark,
    }
}

fn watermark_snapshot(record: &WatermarkRecord) -> WatermarkSnapshot {
    WatermarkSnapshot {
        entity_key: record.entity_key.clone(),
        schema_version: record.schema_version,
        source_updated_at_ms: record.source_updated_at_ms,
    }
}

fn resolve_versioned_key(
    entry: &SubscriptionEntry,
    envelope: &DomainEventEnvelope,
) -> Result<Option<VersionedKey>, DomainEventError> {
    match entry.mode {
        SubscriptionMode::EveryEvent => Ok(None),
        SubscriptionMode::LatestPerEntity => {
            if let Some(extractor) = &entry.key_extractor {
                return extractor(envelope);
            }
            Ok(envelope.entity_key.as_ref().map(|entity_key| VersionedKey {
                entity_key: entity_key.clone(),
                schema_version: envelope.schema_version,
                source_updated_at_ms: envelope.source_updated_at_ms,
                force_override: envelope.force_override,
            }))
        }
    }
}
