use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::{DomainEventDispatcher, SubscriptionRegistry};
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::service::{DomainEvents, DomainEventsInner};
#[cfg(feature = "domain-events-sql")]
use crate::domain_events::store::{domain_events_migrations_with_tables, SqlDomainEventStore};
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::tables::DomainEventTables;
#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::transport::{install_mesh_handlers, MeshDomainEventTransport};
use crate::domain_events::transport::{
    BridgedTransport, DomainEventTransport, NoopTransport, WebhookBridge,
};
use crate::domain_events::types::{DomainEventRoute, VersionedKey};
#[cfg(feature = "domain-events-mesh")]
use crate::mesh::{AppCtxMesh, MeshPlugin};
#[cfg(feature = "domain-events-sql")]
use crate::seaorm::{PluginMigrations, SeaOrmPlugin, PRIORITY_PLUGIN};
use kxed_core::command::CommandProcess;
use kxed_core::database::TableNameError;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
#[cfg(feature = "domain-events-mesh")]
use kxed_core::AppCtx;
use kxed_core::AppErr;
use kxed_runtime::event::Event;
#[cfg(feature = "domain-events-sql")]
use sea_orm::DatabaseConnection;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::Notify;

/// 声明跨服务领域事件能力已注册的能力标记。
pub struct DomainEventsCapability;

impl PluginCapability for DomainEventsCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("DomainEventsPlugin::new(service)", "domain-events"),
    );
}

/// 跨服务事务 Outbox + Mesh 事件总线 + 幂等 Inbox + 历史重放官方插件。
pub struct DomainEventsPlugin {
    service_name: String,
    config_override: Option<DomainEventsConfig>,
    store_override: Option<Arc<dyn DomainEventStore>>,
    transport_override: Option<Arc<dyn DomainEventTransport>>,
    webhook_bridges: Vec<Arc<dyn WebhookBridge>>,
    extra_routes: BTreeMap<String, Vec<DomainEventRoute>>,
    subscriptions: SubscriptionRegistry,
    tables: Result<DomainEventTables, TableNameError>,
    relay: Option<Arc<OutboxRelay>>,
}

impl DomainEventsPlugin {
    pub fn new(service_name: impl Into<String>) -> Self {
        Self {
            service_name: service_name.into(),
            config_override: None,
            store_override: None,
            transport_override: None,
            webhook_bridges: Vec::new(),
            extra_routes: BTreeMap::new(),
            subscriptions: SubscriptionRegistry::new(),
            tables: Ok(DomainEventTables::default()),
            relay: None,
        }
    }

    /// 为 SQL 领域事件存储配置统一表名前缀（`<prefix>_domain_outbox` / `<prefix>_domain_inbox` / `<prefix>_domain_watermark`）；非法前缀将在配置校验与启动阶段被拒绝。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables = DomainEventTables::with_prefix(prefix.as_ref());
        self
    }

    /// 为 SQL 领域事件存储逐表覆写物理表名；非法或重复表名将在配置校验与启动阶段被拒绝。
    #[must_use]
    pub fn with_tables(mut self, tables: DomainEventTables) -> Self {
        self.tables = tables.validate().map(|()| tables);
        self
    }

    fn resolve_tables(&self) -> PluginResult<&DomainEventTables> {
        self.tables
            .as_ref()
            .map_err(|error| PluginError::config(error.to_string()))
    }

    #[must_use]
    pub fn with_config(mut self, config: DomainEventsConfig) -> Self {
        self.config_override = Some(config);
        self
    }

    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn DomainEventStore>) -> Self {
        self.store_override = Some(store);
        self
    }

    #[must_use]
    pub fn with_transport(mut self, transport: Arc<dyn DomainEventTransport>) -> Self {
        self.transport_override = Some(transport);
        self
    }

    /// 挂载外部 Webhook 桥接回调（如桥接至 `kxed::plugins::webhook::SignedWebhookOutbox`）。
    #[must_use]
    pub fn with_webhook_bridge<B: WebhookBridge + 'static>(mut self, bridge: B) -> Self {
        self.webhook_bridges.push(Arc::new(bridge));
        self
    }

    /// 添加静态路由：将指定 `event_name` 投递给 `target_peer` 的 `consumer_group`。
    #[must_use]
    pub fn with_route(
        mut self,
        event_name: impl Into<String>,
        consumer_group: impl Into<String>,
        target_peer: impl Into<String>,
    ) -> Self {
        self.extra_routes
            .entry(event_name.into())
            .or_default()
            .push(DomainEventRoute {
                consumer_group: consumer_group.into(),
                target_peer: target_peer.into(),
            });
        self
    }

    /// 声明式订阅强类型领域事件并绑定消费组。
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

    /// 声明式订阅带实体版本裁决键提取器的强类型领域事件。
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

    fn load_config(
        &self,
        from_repo: PluginResult<Arc<DomainEventsConfig>>,
    ) -> PluginResult<DomainEventsConfig> {
        let mut cfg = match &self.config_override {
            Some(override_cfg) => override_cfg.clone(),
            None => match from_repo {
                Ok(found) => (*found).clone(),
                Err(_) => DomainEventsConfig::default(),
            },
        };
        for (event_name, routes) in &self.extra_routes {
            cfg.routes
                .entry(event_name.clone())
                .or_default()
                .extend(routes.iter().cloned());
        }
        kxed_core::ConfigSection::validate(&cfg)
            .map_err(|err| PluginError::config(err.to_string()))?;
        Ok(cfg)
    }
}

impl Plugin for DomainEventsPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<DomainEventsCapability>();
        #[cfg(feature = "domain-events-sql")]
        {
            declaration.after::<SeaOrmPlugin>();
            if let Ok(tables) = &self.tables {
                let tables = tables.clone();
                declaration.publish(PluginMigrations::new(
                    "domain_events",
                    PRIORITY_PLUGIN,
                    move || domain_events_migrations_with_tables(tables.clone()),
                ));
            }
        }
        #[cfg(feature = "domain-events-mesh")]
        declaration.after::<MeshPlugin>();
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.resolve_tables()?;
        if self.service_name.trim().is_empty() {
            return Err(PluginError::config(
                "DomainEventsPlugin service_name must not be empty",
            ));
        }
        let _ = self.load_config(probe.config::<DomainEventsConfig>())?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let tables = self.resolve_tables()?.clone();
        if self.service_name.trim().is_empty() {
            return Err(PluginError::config(
                "DomainEventsPlugin service_name must not be empty",
            ));
        }
        let config = Arc::new(self.load_config(ctx.config::<DomainEventsConfig>())?);
        let command = CommandProcess::is_active(&ctx.app_state());
        let store = self.resolve_store(&ctx, command, &tables).await?;
        #[cfg(feature = "domain-events-mesh")]
        let (transport, mesh_client) = self.resolve_transport(&ctx, &config);
        #[cfg(not(feature = "domain-events-mesh"))]
        let transport = self.resolve_transport(&ctx, &config);

        let instance_id = config
            .instance_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("{}-{}", self.service_name, kxed_utils::id::next_id()));
        let wake = Arc::new(Notify::new());
        let relay = Arc::new(OutboxRelay::new(
            Arc::clone(&store),
            Arc::clone(&transport),
            Arc::clone(&config),
            instance_id,
            Arc::clone(&wake),
        ));
        let dispatcher =
            DomainEventDispatcher::new(Arc::clone(&store), Arc::new(self.subscriptions.clone()));

        let service = DomainEvents::new(DomainEventsInner {
            service_name: self.service_name.clone(),
            config: Arc::clone(&config),
            store,
            transport,
            dispatcher,
            relay: Arc::clone(&relay),
            wake,
            #[cfg(feature = "domain-events-sql")]
            tables,
            #[cfg(feature = "domain-events-mesh")]
            mesh: mesh_client,
        });
        ctx.provide(service.clone())?;

        #[cfg(feature = "domain-events-mesh")]
        install_mesh_handlers(&ctx, &service);

        if config.enabled && !command {
            let stop = ctx.stop_token();
            let runner = Arc::clone(&relay);
            ctx.spawn("domain-events-relay", async move {
                runner.run(stop).await;
                Ok(())
            })?;
            self.relay = Some(relay);
        }
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.relay.take();
        Ok(())
    }
}

impl DomainEventsPlugin {
    async fn resolve_store(
        &self,
        ctx: &PluginRun,
        command: bool,
        #[cfg_attr(not(feature = "domain-events-sql"), expect(unused_variables))]
        tables: &DomainEventTables,
    ) -> PluginResult<Arc<dyn DomainEventStore>> {
        if let Some(store) = &self.store_override {
            return Ok(Arc::clone(store));
        }
        #[cfg(feature = "domain-events-sql")]
        if let Some(db) = ctx.app_state().get::<DatabaseConnection>() {
            let sql_store = SqlDomainEventStore::new((*db).clone())
                .with_tables(tables.clone())
                .map_err(|err| PluginError::config(err.to_string()))?;
            if !command {
                sql_store
                    .check_tables()
                    .await
                    .map_err(|err| PluginError::message(err.to_string()))?;
            }
            return Ok(Arc::new(sql_store));
        }
        let _ = (ctx, command);
        Ok(Arc::new(MemoryDomainEventStore::new()))
    }

    #[cfg(feature = "domain-events-mesh")]
    fn resolve_transport(
        &self,
        ctx: &PluginRun,
        config: &DomainEventsConfig,
    ) -> (
        Arc<dyn DomainEventTransport>,
        Option<crate::mesh::MeshClient>,
    ) {
        let app_ctx = AppCtx::new(ctx.app_state());
        let mesh_client = app_ctx.mesh();
        let has_mesh = mesh_client.local_instance_id().is_some();
        let base: Arc<dyn DomainEventTransport> = if let Some(custom) = &self.transport_override {
            Arc::clone(custom)
        } else if has_mesh {
            Arc::new(MeshDomainEventTransport::new(
                mesh_client.clone(),
                config.routes.clone(),
            ))
        } else {
            Arc::new(NoopTransport)
        };
        let transport = self.wrap_bridges(base);
        (transport, has_mesh.then_some(mesh_client))
    }

    #[cfg(not(feature = "domain-events-mesh"))]
    fn resolve_transport(
        &self,
        _ctx: &PluginRun,
        _config: &DomainEventsConfig,
    ) -> Arc<dyn DomainEventTransport> {
        let base: Arc<dyn DomainEventTransport> = self
            .transport_override
            .clone()
            .unwrap_or_else(|| Arc::new(NoopTransport));
        self.wrap_bridges(base)
    }

    fn wrap_bridges(&self, base: Arc<dyn DomainEventTransport>) -> Arc<dyn DomainEventTransport> {
        if self.webhook_bridges.is_empty() {
            base
        } else {
            Arc::new(BridgedTransport::new(base, self.webhook_bridges.clone()))
        }
    }
}
