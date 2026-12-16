use super::DomainEventsPlugin;
use crate::domain_events::types::VersionedKey;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::event::Event;
use serde::de::DeserializeOwned;
use std::future::Future;

impl DomainEventsPlugin {
    /// 声明式订阅强类型领域事件并绑定消费组（至少一次 at-least-once，业务回调需自保幂等）。
    #[must_use]
    pub fn with_subscribe<E, F, Fut>(
        mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        F: Fn(E, crate::domain_events::DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.subscriptions
            .subscribe::<E, _, _>(consumer_group, handler);
        self
    }

    /// 声明式订阅带 [`AppCtx`] 注入的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
    #[must_use]
    pub fn with_subscribe_ctx<E, F, Fut>(
        mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        F: Fn(AppCtx, E, crate::domain_events::DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.subscriptions
            .subscribe_ctx::<E, _, _>(consumer_group, handler);
        self
    }

    /// 声明式订阅带实体版本裁决键提取器的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
    #[must_use]
    pub fn with_subscribe_versioned<E, K, F, Fut>(
        mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        K: Fn(&E, &crate::domain_events::DomainEventEnvelope) -> Option<VersionedKey>
            + Send
            + Sync
            + 'static,
        F: Fn(E, crate::domain_events::DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.subscriptions.subscribe_versioned::<E, _, _, _>(
            consumer_group,
            key_extractor,
            handler,
        );
        self
    }

    /// 声明式订阅带 [`AppCtx`] 注入与实体版本裁决键提取器的强类型领域事件（至少一次 at-least-once，业务回调需自保幂等）。
    #[must_use]
    pub fn with_subscribe_versioned_ctx<E, K, F, Fut>(
        mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        K: Fn(&E, &crate::domain_events::DomainEventEnvelope) -> Option<VersionedKey>
            + Send
            + Sync
            + 'static,
        F: Fn(AppCtx, E, crate::domain_events::DomainEventEnvelope) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.subscriptions.subscribe_versioned_ctx::<E, _, _, _>(
            consumer_group,
            key_extractor,
            handler,
        );
        self
    }

    /// 声明式订阅强类型领域事件并与 Inbox/水位同事务执行业务 SQL 写入。
    #[cfg(feature = "domain-events-sql")]
    #[must_use]
    pub fn with_subscribe_in_tx<E, F>(
        mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                &'tx sea_orm::DatabaseTransaction,
                E,
                crate::domain_events::DomainEventEnvelope,
            ) -> futures_util::future::BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.subscriptions
            .subscribe_in_tx::<E, _>(consumer_group, handler);
        self
    }

    /// 声明式订阅带 [`AppCtx`] 注入的强类型领域事件，并与 Inbox/水位同事务执行业务 SQL 写入。
    #[cfg(feature = "domain-events-sql")]
    #[must_use]
    pub fn with_subscribe_in_tx_ctx<E, F>(
        mut self,
        consumer_group: impl Into<String>,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        F: for<'tx> Fn(
                AppCtx,
                &'tx sea_orm::DatabaseTransaction,
                E,
                crate::domain_events::DomainEventEnvelope,
            ) -> futures_util::future::BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.subscriptions
            .subscribe_in_tx_ctx::<E, _>(consumer_group, handler);
        self
    }

    /// 声明式订阅带实体版本裁决键提取器的强类型领域事件，并与 Inbox/水位同事务执行业务 SQL 写入。
    #[cfg(feature = "domain-events-sql")]
    #[must_use]
    pub fn with_subscribe_versioned_in_tx<E, K, F>(
        mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        K: Fn(&E, &crate::domain_events::DomainEventEnvelope) -> Option<VersionedKey>
            + Send
            + Sync
            + 'static,
        F: for<'tx> Fn(
                &'tx sea_orm::DatabaseTransaction,
                E,
                crate::domain_events::DomainEventEnvelope,
            ) -> futures_util::future::BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.subscriptions.subscribe_versioned_in_tx::<E, _, _>(
            consumer_group,
            key_extractor,
            handler,
        );
        self
    }

    /// 声明式订阅带 [`AppCtx`] 注入与实体版本裁决键提取器的强类型领域事件，并与 Inbox/水位同事务执行业务 SQL 写入。
    #[cfg(feature = "domain-events-sql")]
    #[must_use]
    pub fn with_subscribe_versioned_in_tx_ctx<E, K, F>(
        mut self,
        consumer_group: impl Into<String>,
        key_extractor: K,
        handler: F,
    ) -> Self
    where
        E: Event + DeserializeOwned,
        K: Fn(&E, &crate::domain_events::DomainEventEnvelope) -> Option<VersionedKey>
            + Send
            + Sync
            + 'static,
        F: for<'tx> Fn(
                AppCtx,
                &'tx sea_orm::DatabaseTransaction,
                E,
                crate::domain_events::DomainEventEnvelope,
            ) -> futures_util::future::BoxFuture<'tx, Result<(), AppErr>>
            + Send
            + Sync
            + 'static,
    {
        self.subscriptions.subscribe_versioned_in_tx_ctx::<E, _, _>(
            consumer_group,
            key_extractor,
            handler,
        );
        self
    }
}
