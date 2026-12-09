use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::{is_stale_version, DomainEventStore, InboxCommit};
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

type ErasedEventHandler = Arc<
    dyn Fn(DomainEventEnvelope) -> BoxFuture<'static, Result<(), DomainEventError>> + Send + Sync,
>;

type ErasedKeyExtractor = Arc<
    dyn Fn(&DomainEventEnvelope) -> Result<Option<VersionedKey>, DomainEventError> + Send + Sync,
>;

#[derive(Clone)]
struct SubscriptionEntry {
    consumer_group: String,
    key_extractor: Option<ErasedKeyExtractor>,
    handler: ErasedEventHandler,
}

/// 声明式领域事件订阅注册表，支持按事件名挂载多个消费组处理器。
#[derive(Clone, Default)]
pub struct SubscriptionRegistry {
    by_event: HashMap<String, Vec<SubscriptionEntry>>,
}

impl SubscriptionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 订阅指定强类型领域事件并绑定 `consumer_group`。
    pub fn subscribe<E, F, Fut>(&mut self, consumer_group: impl Into<String>, handler: F)
    where
        E: Event + DeserializeOwned,
        F: Fn(E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.register_entry::<E, _, _>(consumer_group.into(), None, handler);
    }

    /// 订阅带实体版本裁决键提取器的强类型领域事件。
    pub fn subscribe_versioned<E, K, F, Fut>(
        &mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        K: Fn(&E, &DomainEventEnvelope) -> Option<VersionedKey> + Send + Sync + 'static,
        F: Fn(E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let extractor = Arc::new(key_extractor);
        let erased_extractor: ErasedKeyExtractor = Arc::new(move |envelope| {
            let parsed: E = serde_json::from_str(&envelope.payload_json)
                .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
            Ok(extractor(&parsed, envelope))
        });
        self.register_entry::<E, _, _>(consumer_group.into(), Some(erased_extractor), handler);
    }

    fn register_entry<E, F, Fut>(
        &mut self,
        consumer_group: String,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        F: Fn(E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let group_for_err = consumer_group.clone();
        let erased: ErasedEventHandler = Arc::new(move |envelope| {
            let handler = Arc::clone(&handler);
            let group_for_err = group_for_err.clone();
            Box::pin(async move {
                let event: E = serde_json::from_str(&envelope.payload_json)
                    .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
                handler(event, envelope)
                    .await
                    .map_err(|err| DomainEventError::Handler {
                        consumer_group: group_for_err,
                        message: err.to_string(),
                    })
            })
        });
        self.by_event
            .entry(E::NAME.to_owned())
            .or_default()
            .push(SubscriptionEntry {
                consumer_group,
                key_extractor,
                handler: erased,
            });
    }

    pub fn has_consumer_group(&self, event_name: &str, consumer_group: &str) -> bool {
        self.by_event.get(event_name).is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry.consumer_group == consumer_group)
        })
    }

    pub fn is_empty(&self) -> bool {
        self.by_event.is_empty()
    }
}

/// 消费端幂等 Inbox 与乱序版本裁决调度器。
#[derive(Clone)]
pub struct DomainEventDispatcher {
    store: Arc<dyn DomainEventStore>,
    registry: Arc<SubscriptionRegistry>,
}

impl DomainEventDispatcher {
    pub fn new(store: Arc<dyn DomainEventStore>, registry: Arc<SubscriptionRegistry>) -> Self {
        Self { store, registry }
    }

    pub fn has_local_consumer(&self, event_name: &str, consumer_group: &str) -> bool {
        self.registry.has_consumer_group(event_name, consumer_group)
    }

    /// 分发一条入站领域事件；若信封指定了 `target_consumer_group`，仅投递给该消费组。
    pub async fn dispatch(
        &self,
        envelope: DomainEventEnvelope,
    ) -> Result<Vec<InboxOutcome>, DomainEventError> {
        let Some(entries) = self.registry.by_event.get(&envelope.event_name) else {
            return Ok(Vec::new());
        };
        let mut outcomes = Vec::new();
        for entry in entries {
            if let Some(target) = envelope.target_consumer_group.as_deref() {
                if entry.consumer_group != target {
                    continue;
                }
            }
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

        (entry.handler)(envelope.clone()).await?;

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
