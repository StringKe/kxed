use super::DomainEventsPlugin;
use crate::domain_events::cleanup::DomainEventsCleanup;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::relay::OutboxRelay;
#[cfg(feature = "domain-events-sql")]
use crate::domain_events::store::SqlDomainEventStore;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::tables::DomainEventTables;
#[cfg(feature = "domain-events-mesh")]
use crate::domain_events::transport::MeshDomainEventTransport;
use crate::domain_events::transport::{BridgedTransport, DomainEventTransport, NoopTransport};
#[cfg(feature = "domain-events-mesh")]
use crate::mesh::{AppCtxMesh, MeshPlugin};
use crate::outbox::OutboxWakeup;
#[cfg(feature = "domain-events-sql")]
use crate::seaorm::SeaOrmPlugin;
#[cfg(feature = "domain-events-mesh")]
use kxed_core::AppCtx;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
#[cfg(feature = "domain-events-sql")]
use sea_orm::DatabaseConnection;
use std::sync::Arc;

const MISSING_OUTBOUND_TRANSPORT: &str = "domain_events has outbound routes configured while enabled, but no delivery transport is active (neither MeshPlugin, transport_override nor webhook_bridges); register and enable MeshPlugin (feature `domain-events-mesh`), pass DomainEventsPlugin::with_transport(...)/with_webhook_bridge(...), or set domain_events.enabled = false";

impl DomainEventsPlugin {
    /// 判定当前配置与已注册插件组合是否使用进程内存储（含显式注入的进程内 store 与内存 SQLite 主库）。
    pub(crate) fn check_memory_store(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Result<bool, String>> {
        if let Some(store) = &self.store_override {
            return Ok(store.check_process_local());
        }
        #[cfg(feature = "domain-events-sql")]
        if probe.is_registered::<SeaOrmPlugin>() {
            return crate::seaorm::check_database_process_local(probe);
        }
        let _ = probe;
        Ok(Ok(true))
    }

    pub(super) fn process_local_use(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Option<kxed_core::ProcessLocalUse>> {
        let reason: String = match self.check_memory_store(probe)? {
            Ok(false) => return Ok(None),
            Err(reason) => {
                #[cfg(feature = "domain-events-sql")]
                {
                    crate::seaorm::format_indeterminate_reason(
                        "domain_events",
                        "domain_events",
                        &reason,
                    )
                }
                #[cfg(not(feature = "domain-events-sql"))]
                {
                    format!(
                        "domain_events is unable to verify whether its database is process-local ({reason}); set fabric.allow_process_local = [\"domain_events\"]"
                    )
                }
            }
            Ok(true) => {
                if self.store_override.is_some() {
                    "domain_events uses a process-local store (in-memory store or in-memory SQLite) injected via DomainEventsPlugin::with_store(...); pass a shared store such as SqlDomainEventStore on a shared database (with domain-events-sql) for multi-process safety, or set fabric.allow_process_local = [\"domain_events\"]".to_string()
                } else {
                    #[cfg(feature = "domain-events-sql")]
                    let uses_seaorm = probe.is_registered::<SeaOrmPlugin>();
                    #[cfg(not(feature = "domain-events-sql"))]
                    let uses_seaorm = false;
                    if uses_seaorm {
                        "domain_events uses SeaOrmPlugin backed by an in-memory SQLite database, which is process-local; point database.url at a shared database for multi-process safety, or set fabric.allow_process_local = [\"domain_events\"]".to_string()
                    } else {
                        "domain_events uses an in-memory outbox/inbox store when SeaOrmPlugin is not registered; register SeaOrmPlugin with domain-events-sql or pass a shared DomainEventsPlugin::with_store(...) for cluster safety, or set fabric.allow_process_local = [\"domain_events\"]".to_string()
                    }
                }
            }
        };
        Ok(Some(kxed_core::ProcessLocalUse::new(
            kxed_core::ProcessLocalSurface::DomainEvents,
            reason,
        )))
    }

    /// 预检阶段拦截「启用且配了出站路由却无任何投递通道」的配置，防止静默退回 `NoopTransport` 丢事件。
    pub(super) fn check_outbound_transport_in_probe(
        &self,
        probe: &ProcessLocalProbe,
        config: &DomainEventsConfig,
    ) -> PluginResult {
        if probe.is_command_process()
            || !config.enabled
            || config.routes.is_empty()
            || self.transport_override.is_some()
            || !self.webhook_bridges.is_empty()
        {
            return Ok(());
        }
        #[cfg(feature = "domain-events-mesh")]
        if probe.is_registered::<MeshPlugin>() {
            let mesh_enabled = match probe
                .published::<crate::mesh::plugin::MeshEnabledOverride>()
                .last()
            {
                Some(flag) => flag.0,
                None => probe.config::<crate::mesh::MeshConfig>()?.enabled,
            };
            if mesh_enabled {
                return Ok(());
            }
        }
        let _ = probe;
        Err(PluginError::config(MISSING_OUTBOUND_TRANSPORT))
    }

    pub(super) fn spawn_relay(
        &mut self,
        ctx: &PluginRun,
        relay: Arc<OutboxRelay>,
        wakeup: OutboxWakeup,
    ) -> PluginResult {
        let stop = ctx.stop_token();
        let drain = ctx.background_drain();
        let runner = Arc::clone(&relay);
        ctx.spawn_worker("domain-events-relay", async move {
            tokio::join!(
                runner.run_with_drain(stop.clone(), drain),
                wakeup.run_subscriber_bridge(stop),
            );
            Ok(())
        })?;
        if ctx.has_background_workers() {
            self.relay = Some(relay);
        }
        Ok(())
    }

    pub(super) fn spawn_cleanup(
        &self,
        ctx: &PluginRun,
        cleanup: Arc<DomainEventsCleanup>,
    ) -> PluginResult {
        let stop = ctx.stop_token();
        let drain = ctx.background_drain();
        ctx.spawn_worker("domain-events-cleanup", async move {
            cleanup.run_with_drain(stop, drain).await;
            Ok(())
        })?;
        Ok(())
    }

    pub(super) async fn resolve_store(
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
    pub(super) fn resolve_transport(
        &self,
        ctx: &PluginRun,
        config: &DomainEventsConfig,
        command: bool,
    ) -> PluginResult<(
        Arc<dyn DomainEventTransport>,
        Option<crate::mesh::MeshClient>,
    )> {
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
            if !command
                && config.enabled
                && !config.routes.is_empty()
                && self.webhook_bridges.is_empty()
            {
                return Err(PluginError::config(MISSING_OUTBOUND_TRANSPORT));
            }
            Arc::new(NoopTransport)
        };
        let transport = self.wrap_bridges(base);
        Ok((transport, has_mesh.then_some(mesh_client)))
    }

    #[cfg(not(feature = "domain-events-mesh"))]
    pub(super) fn resolve_transport(
        &self,
        _ctx: &PluginRun,
        config: &DomainEventsConfig,
        command: bool,
    ) -> PluginResult<Arc<dyn DomainEventTransport>> {
        let base: Arc<dyn DomainEventTransport> = if let Some(custom) = &self.transport_override {
            Arc::clone(custom)
        } else {
            if !command
                && config.enabled
                && !config.routes.is_empty()
                && self.webhook_bridges.is_empty()
            {
                return Err(PluginError::config(MISSING_OUTBOUND_TRANSPORT));
            }
            Arc::new(NoopTransport)
        };
        Ok(self.wrap_bridges(base))
    }

    fn wrap_bridges(&self, base: Arc<dyn DomainEventTransport>) -> Arc<dyn DomainEventTransport> {
        if self.webhook_bridges.is_empty() {
            base
        } else {
            Arc::new(BridgedTransport::new(base, self.webhook_bridges.clone()))
        }
    }

    pub(super) fn validate_bridges(&self) -> PluginResult {
        for (source, target) in &self.event_bridges {
            if target.trim().is_empty() {
                return Err(PluginError::config(format!(
                    "DomainEventsPlugin bridge_event target for `{source}` must not be empty"
                )));
            }
        }
        Ok(())
    }
}
