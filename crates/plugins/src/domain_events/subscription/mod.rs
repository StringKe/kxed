#[cfg(feature = "domain-events-sql")]
mod tx;

use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{DomainEventEnvelope, VersionedKey};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub(crate) type ErasedEventHandler = Arc<
    dyn Fn(Option<AppCtx>, DomainEventEnvelope) -> BoxFuture<'static, Result<(), DomainEventError>>
        + Send
        + Sync,
>;

#[cfg(feature = "domain-events-sql")]
pub(crate) type ErasedTxEventHandler = Arc<
    dyn for<'tx> Fn(
            Option<AppCtx>,
            &'tx sea_orm::DatabaseTransaction,
            DomainEventEnvelope,
        ) -> BoxFuture<'tx, Result<(), DomainEventError>>
        + Send
        + Sync,
>;

pub(crate) type ErasedKeyExtractor = Arc<
    dyn Fn(&DomainEventEnvelope) -> Result<Option<VersionedKey>, DomainEventError> + Send + Sync,
>;

#[derive(Clone)]
pub(crate) enum SubscriptionHandler {
    AtLeastOnce(ErasedEventHandler),
    #[cfg(feature = "domain-events-sql")]
    TransactionalSql(ErasedTxEventHandler),
}

#[derive(Clone)]
pub(crate) struct SubscriptionEntry {
    pub(crate) consumer_group: String,
    pub(crate) key_extractor: Option<ErasedKeyExtractor>,
    pub(crate) handler: SubscriptionHandler,
}

/// 声明式领域事件订阅注册表，支持按事件名挂载多个消费组处理器。
#[derive(Clone, Default)]
pub struct SubscriptionRegistry {
    pub(crate) by_event: HashMap<String, Vec<SubscriptionEntry>>,
}

impl SubscriptionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 订阅指定强类型领域事件并绑定 `consumer_group`（至少一次 at-least-once，业务回调需自保幂等）。
    pub fn subscribe<E, F, Fut>(&mut self, consumer_group: impl Into<String>, handler: F)
    where
        E: Event + DeserializeOwned,
        F: Fn(E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.register_entry::<E, _, _>(consumer_group.into(), None, handler);
    }

    /// 订阅带 [`AppCtx`] 注入的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
    pub fn subscribe_ctx<E, F, Fut>(&mut self, consumer_group: impl Into<String>, handler: F)
    where
        E: Event + DeserializeOwned,
        F: Fn(AppCtx, E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.register_ctx_entry::<E, _, _>(consumer_group.into(), None, handler);
    }

    /// 订阅带实体版本裁决键提取器的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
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
        let erased_extractor = erase_key_extractor::<E, K>(key_extractor);
        self.register_entry::<E, _, _>(consumer_group.into(), Some(erased_extractor), handler);
    }

    /// 订阅带 [`AppCtx`] 注入与实体版本裁决键提取器的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
    pub fn subscribe_versioned_ctx<E, K, F, Fut>(
        &mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        K: Fn(&E, &DomainEventEnvelope) -> Option<VersionedKey> + Send + Sync + 'static,
        F: Fn(AppCtx, E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let erased_extractor = erase_key_extractor::<E, K>(key_extractor);
        self.register_ctx_entry::<E, _, _>(consumer_group.into(), Some(erased_extractor), handler);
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
        let erased: ErasedEventHandler = Arc::new(move |_ctx, envelope| {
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
        self.push_entry(
            E::NAME,
            consumer_group,
            key_extractor,
            SubscriptionHandler::AtLeastOnce(erased),
        );
    }

    fn register_ctx_entry<E, F, Fut>(
        &mut self,
        consumer_group: String,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        F: Fn(AppCtx, E, DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let group_for_err = consumer_group.clone();
        let erased: ErasedEventHandler = Arc::new(move |ctx, envelope| {
            let handler = Arc::clone(&handler);
            let group_for_err = group_for_err.clone();
            Box::pin(async move {
                let ctx = ctx.ok_or_else(|| DomainEventError::Handler {
                    consumer_group: group_for_err.clone(),
                    message: "AppCtx is not bound to DomainEventDispatcher".to_owned(),
                })?;
                let event: E = serde_json::from_str(&envelope.payload_json)
                    .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
                handler(ctx, event, envelope)
                    .await
                    .map_err(|err| DomainEventError::Handler {
                        consumer_group: group_for_err,
                        message: err.to_string(),
                    })
            })
        });
        self.push_entry(
            E::NAME,
            consumer_group,
            key_extractor,
            SubscriptionHandler::AtLeastOnce(erased),
        );
    }

    pub(super) fn push_entry(
        &mut self,
        event_name: &str,
        consumer_group: String,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: SubscriptionHandler,
    ) {
        self.by_event
            .entry(event_name.to_owned())
            .or_default()
            .push(SubscriptionEntry {
                consumer_group,
                key_extractor,
                handler,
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

pub(super) fn erase_key_extractor<E, K>(key_extractor: K) -> ErasedKeyExtractor
where
    E: Event + DeserializeOwned,
    K: Fn(&E, &DomainEventEnvelope) -> Option<VersionedKey> + Send + Sync + 'static,
{
    let extractor = Arc::new(key_extractor);
    Arc::new(move |envelope| {
        let parsed: E = serde_json::from_str(&envelope.payload_json)
            .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
        Ok(extractor(&parsed, envelope))
    })
}
