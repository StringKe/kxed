mod subscribe;
mod wiring;

use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::{DomainEventDispatcher, SubscriptionRegistry};
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::service::{DomainEvents, DomainEventsInner};
use crate::domain_events::store::DomainEventStore;
use crate::domain_events::tables::{DomainEventTableOverride, DomainEventTables};
#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::transport::install_mesh_handlers;
use crate::domain_events::transport::{DomainEventTransport, WebhookBridge};
use crate::domain_events::types::DomainEventRoute;
#[cfg(feature = "domain-events-mesh")]
use crate::mesh::MeshPlugin;
#[cfg(feature = "domain-events-sql")]
use crate::seaorm::SeaOrmPlugin;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::{AppCtx, ProcessLocalSurface, ProcessLocalUse};
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(feature = "domain-events-sql")]
use std::sync::Mutex;
use std::time::Duration;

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
    max_attempts_override: Option<u32>,
    base_backoff_override: Option<Duration>,
    max_backoff_override: Option<Duration>,
    store_override: Option<Arc<dyn DomainEventStore>>,
    transport_override: Option<Arc<dyn DomainEventTransport>>,
    webhook_bridges: Vec<Arc<dyn WebhookBridge>>,
    extra_routes: BTreeMap<String, Vec<DomainEventRoute>>,
    subscriptions: SubscriptionRegistry,
    event_bridges: BTreeMap<&'static str, String>,
    tables: DomainEventTableOverride,
    #[cfg(feature = "domain-events-sql")]
    resolved_tables: Arc<Mutex<Option<DomainEventTables>>>,
    relay: Option<Arc<OutboxRelay>>,
}

impl DomainEventsPlugin {
    pub fn new(service_name: impl Into<String>) -> Self {
        Self {
            service_name: service_name.into(),
            config_override: None,
            max_attempts_override: None,
            base_backoff_override: None,
            max_backoff_override: None,
            store_override: None,
            transport_override: None,
            webhook_bridges: Vec::new(),
            extra_routes: BTreeMap::new(),
            subscriptions: SubscriptionRegistry::new(),
            event_bridges: BTreeMap::new(),
            tables: DomainEventTableOverride::default(),
            #[cfg(feature = "domain-events-sql")]
            resolved_tables: Arc::new(Mutex::new(None)),
            relay: None,
        }
    }

    /// 为 SQL 领域事件存储配置统一表名前缀（`<prefix>_domain_outbox` / `<prefix>_domain_inbox` / `<prefix>_domain_watermark`）；非法前缀将在配置校验与启动阶段被拒绝。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables.set_prefix(prefix.as_ref());
        self
    }

    /// 为 SQL 领域事件存储逐表覆写物理表名（优先级高于 [`Self::with_table_prefix`] 与全局默认值）。
    #[must_use]
    pub fn with_tables(mut self, tables: DomainEventTables) -> Self {
        self.tables.set_tables(tables);
        self
    }

    fn resolve_tables(&self, probe: &ProcessLocalProbe) -> PluginResult<DomainEventTables> {
        self.tables.resolve(probe)
    }

    #[must_use]
    pub fn with_config(mut self, config: DomainEventsConfig) -> Self {
        self.config_override = Some(config);
        self
    }

    /// 覆写 Outbox 默认最大重试次数（不覆盖配置文件中的路由、轮询间隔等其他项）。
    #[must_use]
    pub fn with_max_attempts(mut self, max_attempts: u32) -> Self {
        self.max_attempts_override = Some(max_attempts);
        self
    }

    /// 覆写 Outbox 重试初始退避与退避上限（不覆盖配置文件中的其他项）。
    #[must_use]
    pub fn with_backoff(mut self, base_backoff: Duration, max_backoff: Duration) -> Self {
        self.base_backoff_override = Some(base_backoff);
        self.max_backoff_override = Some(max_backoff);
        self
    }

    /// 覆写 Outbox 重试退避上限（不覆盖配置文件中的其他项）。
    #[must_use]
    pub fn with_max_backoff(mut self, max_backoff: Duration) -> Self {
        self.max_backoff_override = Some(max_backoff);
        self
    }

    /// 一次性覆写 Outbox 最大重试次数与退避区间（不覆盖配置文件中的其他项）。
    #[must_use]
    pub fn with_retry_policy(
        mut self,
        max_attempts: u32,
        base_backoff: Duration,
        max_backoff: Duration,
    ) -> Self {
        self.max_attempts_override = Some(max_attempts);
        self.base_backoff_override = Some(base_backoff);
        self.max_backoff_override = Some(max_backoff);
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

    /// 声明式桥接进程内 `kxed_runtime::event::Event` 到跨服务 Outbox，映射为指定的外部 `event_name`。
    #[must_use]
    pub fn bridge_event<E: kxed_runtime::event::Event>(
        mut self,
        event_name: impl Into<String>,
    ) -> Self {
        self.event_bridges.insert(E::NAME, event_name.into());
        self
    }

    fn validate_bridges(&self) -> PluginResult {
        for (source, target) in &self.event_bridges {
            if target.trim().is_empty() {
                return Err(PluginError::config(format!(
                    "DomainEventsPlugin bridge_event target for `{source}` must not be empty"
                )));
            }
        }
        Ok(())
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
        if let Some(max_attempts) = self.max_attempts_override {
            cfg.max_attempts = max_attempts;
        }
        if let Some(base_backoff) = self.base_backoff_override {
            cfg.base_backoff = base_backoff;
        }
        if let Some(max_backoff) = self.max_backoff_override {
            cfg.max_backoff = max_backoff;
        }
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
        if self.store_override.is_none() {
            declaration.after::<SeaOrmPlugin>();
            self.tables
                .publish_migrations(Arc::clone(&self.resolved_tables), declaration);
        }
        #[cfg(feature = "domain-events-mesh")]
        declaration.after::<MeshPlugin>();
        #[cfg(feature = "redis")]
        declaration.after::<crate::redis::RedisPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if !self.uses_memory_store(probe) {
            return Ok(Vec::new());
        }
        Ok(vec![ProcessLocalUse::new(
            ProcessLocalSurface::DomainEvents,
            "domain_events uses an in-memory outbox/inbox store when SeaOrmPlugin is not registered; register SeaOrmPlugin with domain-events-sql or pass DomainEventsPlugin::with_store(...) for cluster safety, or set fabric.allow_process_local = [\"domain_events\"]",
        )])
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let cfg = probe.config::<DomainEventsConfig>()?;
        kxed_core::ConfigSection::validate(cfg.as_ref())
            .map_err(|err| PluginError::config(err.to_string()))
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        #[cfg(feature = "domain-events-sql")]
        if self.store_override.is_none() {
            self.tables
                .resolve_for_build(&ctx.process_local_probe()?, &self.resolved_tables)?;
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.resolve_tables(probe)?;
        self.validate_bridges()?;
        if self.service_name.trim().is_empty() {
            return Err(PluginError::config(
                "DomainEventsPlugin service_name must not be empty",
            ));
        }
        let cfg = self.load_config(probe.config::<DomainEventsConfig>())?;
        self.check_outbound_transport_in_probe(probe, &cfg)?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::outbox::trace::OutboxTraceContributor))?;
        let probe = ctx.process_local_probe()?;
        let tables = self.resolve_tables(&probe)?;
        self.validate_bridges()?;
        if self.service_name.trim().is_empty() {
            return Err(PluginError::config(
                "DomainEventsPlugin service_name must not be empty",
            ));
        }
        let config = Arc::new(self.load_config(ctx.config::<DomainEventsConfig>())?);
        let command = CommandProcess::is_active(&ctx.app_state());
        let store = self.resolve_store(&ctx, command, &tables).await?;
        #[cfg(feature = "domain-events-mesh")]
        let (transport, mesh_client) = self.resolve_transport(&ctx, &config, command)?;
        #[cfg(not(feature = "domain-events-mesh"))]
        let transport = self.resolve_transport(&ctx, &config, command)?;

        let instance_id = config
            .instance_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("{}-{}", self.service_name, kxed_utils::id::next_id()));
        let wakeup = crate::outbox::OutboxWakeup::from_plugin_run(&ctx, "domain_events");
        let relay = Arc::new(OutboxRelay::new(
            Arc::clone(&store),
            Arc::clone(&transport),
            Arc::clone(&config),
            instance_id,
            wakeup.local_notifier(),
        ));
        let dispatcher =
            DomainEventDispatcher::new(Arc::clone(&store), Arc::new(self.subscriptions.clone()))
                .with_app_ctx(AppCtx::new(ctx.app_state()));

        let service = DomainEvents::new(DomainEventsInner {
            service_name: self.service_name.clone(),
            config: Arc::clone(&config),
            store,
            transport,
            dispatcher,
            relay: Arc::clone(&relay),
            wakeup: wakeup.clone(),
            event_bridges: Arc::new(self.event_bridges.clone()),
            #[cfg(feature = "domain-events-sql")]
            tables,
            #[cfg(feature = "domain-events-mesh")]
            mesh: mesh_client,
        });
        ctx.provide(service.clone())?;
        #[cfg(feature = "domain-events-mesh")]
        if !command {
            install_mesh_handlers(&ctx, &service);
        }
        if config.enabled && !command {
            self.spawn_relay(&ctx, relay, wakeup)?;
        }
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        self.relay.take();
        Ok(())
    }
}
