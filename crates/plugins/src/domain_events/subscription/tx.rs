use super::{
    ErasedKeyExtractor, ErasedTxEventHandler, SubscriptionHandle, SubscriptionHandler,
    SubscriptionRegistry, erase_key_extractor,
};
use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{DomainEventEnvelope, SubscriptionMode, VersionedKey};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use std::sync::Arc;

impl SubscriptionRegistry {
    /// 订阅强类型领域事件并与 Inbox/水位同事务执行业务 SQL 写入（默认逐条处理）；失败则整事务回滚以便重试。
    pub fn subscribe_in_tx<E, F>(
        &mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> SubscriptionHandle<'_>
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
        self.register_tx_entry::<E, _>(
            consumer_group.into(),
            SubscriptionMode::EveryEvent,
            None,
            handler,
        )
    }

    /// 订阅带 [`AppCtx`] 注入的强类型领域事件，并与 Inbox/水位同事务执行业务 SQL 写入（默认逐条处理）。
    pub fn subscribe_in_tx_ctx<E, F>(
        &mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> SubscriptionHandle<'_>
    where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                AppCtx,
                &'tx sea_orm::DatabaseTransaction,
                E,
                DomainEventEnvelope,
            ) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.register_tx_ctx_entry::<E, _>(
            consumer_group.into(),
            SubscriptionMode::EveryEvent,
            None,
            handler,
        )
    }

    /// 订阅带实体版本裁决键提取器的强类型领域事件（显式按实体取最新状态），并与 Inbox/水位同事务执行业务 SQL 写入。
    pub fn subscribe_versioned_in_tx<E, K, F>(
        &mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> SubscriptionHandle<'_>
    where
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
        self.register_tx_entry::<E, _>(
            consumer_group.into(),
            SubscriptionMode::LatestPerEntity,
            Some(erased_extractor),
            handler,
        )
    }

    /// 订阅带 [`AppCtx`] 注入与实体版本裁决键提取器的强类型领域事件（显式按实体取最新状态），并与 Inbox/水位同事务执行业务 SQL 写入。
    pub fn subscribe_versioned_in_tx_ctx<E, K, F>(
        &mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> SubscriptionHandle<'_>
    where
        E: Event + DeserializeOwned,
        K: Fn(&E, &DomainEventEnvelope) -> Option<VersionedKey> + Send + Sync + 'static,
        F: for<'tx> Fn(
                AppCtx,
                &'tx sea_orm::DatabaseTransaction,
                E,
                DomainEventEnvelope,
            ) -> BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        let erased_extractor = erase_key_extractor::<E, K>(key_extractor);
        self.register_tx_ctx_entry::<E, _>(
            consumer_group.into(),
            SubscriptionMode::LatestPerEntity,
            Some(erased_extractor),
            handler,
        )
    }

    fn register_tx_entry<E, F>(
        &mut self,
        consumer_group: String,
        mode: SubscriptionMode,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: F,
    ) -> SubscriptionHandle<'_>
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
        let handler = Arc::new(handler);
        let group_for_err = consumer_group.clone();
        let erased: ErasedTxEventHandler = Arc::new(move |_ctx, tx, envelope| {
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
        self.push_entry(
            E::NAME,
            consumer_group,
            mode,
            key_extractor,
            SubscriptionHandler::TransactionalSql(erased),
        )
    }

    fn register_tx_ctx_entry<E, F>(
        &mut self,
        consumer_group: String,
        mode: SubscriptionMode,
        key_extractor: Option<ErasedKeyExtractor>,
        handler: F,
    ) -> SubscriptionHandle<'_>
    where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                AppCtx,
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
        let erased: ErasedTxEventHandler = Arc::new(move |ctx, tx, envelope| {
            let handler = Arc::clone(&handler);
            let group_for_err = group_for_err.clone();
            Box::pin(async move {
                let ctx = ctx.ok_or_else(|| DomainEventError::Handler {
                    consumer_group: group_for_err.clone(),
                    message: "AppCtx is not bound to DomainEventDispatcher".to_owned(),
                })?;
                let event: E = serde_json::from_str(&envelope.payload_json)
                    .map_err(|err| DomainEventError::deserialize(E::NAME, err))?;
                handler(ctx, tx, event, envelope)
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
            mode,
            key_extractor,
            SubscriptionHandler::TransactionalSql(erased),
        )
    }
}
