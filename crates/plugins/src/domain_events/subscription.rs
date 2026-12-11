use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{DomainEventEnvelope, VersionedKey};
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub(crate) type ErasedEventHandler = Arc<
    dyn Fn(DomainEventEnvelope) -> BoxFuture<'static, Result<(), DomainEventError>> + Send + Sync,
>;

#[cfg(feature = "domain-events-sql")]
pub(crate) type ErasedTxEventHandler = Arc<
    dyn for<'tx> Fn(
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

    /// 订阅强类型领域事件并与 Inbox/水位同事务执行业务 SQL 写入；失败则整事务回滚以便重试。
    #[cfg(feature = "domain-events-sql")]
    pub fn subscribe_in_tx<E, F>(&mut self, consumer_group: impl Into<String>, handler: F)
    where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                &'tx sea_orm::DatabaseTransaction,
                E,
                DomainEventEnvelope,
            ) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.register_tx_entry::<E, _>(consumer_group.into(), None, handler);
    }

    /// 订阅带实体版本裁决键提取器的强类型领域事件，并与 Inbox/水位同事务执行业务 SQL 写入。
    #[cfg(feature = "domain-events-sql")]
    pub fn subscribe_versioned_in_tx<E, K, F>(
        &mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        K: Fn(&E, &DomainEventEnvelope) -> Option<VersionedKey> + Send + Sync + 'static,
        F: for<'tx> Fn(
                &'tx sea_orm::DatabaseTransaction,
                E,
                DomainEventEnvelope,
            ) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        let erased_extractor = erase_key_extractor::<E, K>(key_extractor);
        self.register_tx_entry::<E, _>(consumer_group.into(), Some(erased_extractor), handler);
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
                handler: SubscriptionHandler::AtLeastOnce(erased),
            });
    }

    #[cfg(feature = "domain-events-sql")]
    fn register_tx_entry<E, F>(
        &mut self,
        consumer_group: String,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: F,
    ) where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                &'tx sea_orm::DatabaseTransaction,
                E,
                DomainEventEnvelope,
            ) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        let handler = Arc::new(handler);
        let group_for_err = consumer_group.clone();
        let erased: ErasedTxEventHandler = Arc::new(move |tx, envelope| {
            let handler = Arc::clone(&handler);
            let group_for_err = group_for_err.clone();
            Box::pin(async move {
                let event: E = serde_json::from_str(&envelope.payload_json)
                    .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
                handler(tx, event, envelope)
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
                handler: SubscriptionHandler::TransactionalSql(erased),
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

fn erase_key_extractor<E, K>(key_extractor: K) -> ErasedKeyExtractor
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
