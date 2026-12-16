use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::{is_stale_version, DomainEventStore, InboxCommit};
use crate::domain_events::subscription::{SubscriptionEntry, SubscriptionHandler};
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use kxed_core::AppCtx;
use std::sync::Arc;

pub use crate::domain_events::subscription::SubscriptionRegistry;

/// 消费端幂等 Inbox 与乱序版本裁决调度器。
#[derive(Clone)]
pub struct DomainEventDispatcher {
    store: Arc<dyn DomainEventStore>,
    registry: Arc<SubscriptionRegistry>,
    app_ctx: Option<AppCtx>,
}

impl DomainEventDispatcher {
    pub fn new(store: Arc<dyn DomainEventStore>, registry: Arc<SubscriptionRegistry>) -> Self {
        Self {
            store,
            registry,
            app_ctx: None,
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

    /// 分发一条入站领域事件；若指定了 `target_consumer_group` 且本地无匹配订阅，已有 Inbox 记录则幂等确认，否则返回 `ConsumerGroupNotFound`。
    pub async fn dispatch(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxOutcome>, DomainEventError> {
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
                    return Ok(vec![InboxOutcome::DuplicateSkipped]);
                }
                return Err(DomainEventError::ConsumerGroupNotFound {
                    event_name: envelope.event_name,
                    consumer_group: target.to_owned(),
                });
            }
            return Ok(Vec::new());
        }

        let mut outcomes = Vec::with_capacity(matched.len());
        for entry in matched {
            let outcome = self.dispatch_single(entry, &envelope).await?;
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    async fn dispatch_single(
        &self,
        entry: &SubscriptionEntry,
        envelope: &DomainEventEnvelope,
    ) -> Result<InboxOutcome, DomainEventError> {
        #[cfg_attr(
            not(feature = "domain-events-sql"),
            allow(clippy::infallible_destructuring_match)
        )]
        let handler = match &entry.handler {
            SubscriptionHandler::AtLeastOnce(handler) => handler,
            #[cfg(feature = "domain-events-sql")]
            SubscriptionHandler::TransactionalSql(handler) => {
                let versioned_key = resolve_versioned_key(entry, envelope)?;
                let handler = Arc::clone(handler);
                let env_clone = envelope.clone();
                let app_ctx = self.app_ctx.clone();
                return self
                    .store
                    .execute_inbox_tx(
                        &entry.consumer_group,
                        envelope,
                        versioned_key,
                        Box::new(move |tx| handler(app_ctx, tx, env_clone)),
                    )
                    .await;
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
            return Ok(InboxOutcome::DuplicateSkipped);
        }

        let versioned_key = resolve_versioned_key(entry, envelope)?;
        if let Some(ref vk) = versioned_key {
            if !vk.force_override {
                if let Some(existing) = self
                    .store
                    .get_watermark(&entry.consumer_group, &vk.entity_key)
                    .await?
                {
                    if is_stale_version(vk.schema_version, vk.source_updated_at_ms, &existing) {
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
                            InboxOutcome::StaleIgnored
                        } else {
                            InboxOutcome::DuplicateSkipped
                        });
                    }
                }
            }
        }

        handler(self.app_ctx.clone(), envelope.clone()).await?;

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
            InboxOutcome::Processed
        } else {
            InboxOutcome::DuplicateSkipped
        })
    }
}

fn resolve_versioned_key(
    entry: &SubscriptionEntry,
    envelope: &DomainEventEnvelope,
) -> Result<Option<VersionedKey>, DomainEventError> {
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
