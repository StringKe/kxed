use super::AuthPlugin;
use crate::auth::engine::{AuthzAuditSink, CedarAuthorizer, EntityStore, MemoryEntityStore};
use crate::auth::sync::{AppAuthzManifest, AuthSyncHub, AuthSyncMode, AuthSyncSpoke};
use crate::auth::AuthConfig;
use kxed_core::auth::{Authorizer, EntityTypeSchema, SchemaFragment, SchemaRegistry};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use std::sync::Arc;

/// 周期对账连续失败到这个次数时升级为 warn，恢复时再记一条 info。
#[cfg(feature = "mesh")]
const RECONCILE_WARN_AFTER: u32 = 2;

impl AuthPlugin {
    pub(super) async fn setup_authorizer(
        &mut self,
        ctx: &PluginRun,
        config: &AuthConfig,
    ) -> PluginResult<Option<Arc<CedarAuthorizer>>> {
        if let Some(custom) = self.custom_authorizer.clone() {
            ctx.provide::<Arc<dyn Authorizer>>(custom)?;
            return Ok(None);
        }
        if let Some(cedar) = self.custom_cedar.clone() {
            let dyn_authz: Arc<dyn Authorizer> = cedar.clone();
            ctx.provide(cedar.clone())?;
            ctx.provide::<Arc<dyn Authorizer>>(dyn_authz)?;
            return Ok(Some(cedar));
        }

        let mut registry = SchemaRegistry::new();
        for fragment in &self.schema_fragments {
            registry
                .register_fragment(fragment.clone())
                .map_err(|err| PluginError::config(err.to_string()))?;
        }
        let has_explicit_principal = registry.entities().any(|entity| {
            entity.table.is_none()
                && entity.columns.is_empty()
                && !matches!(
                    entity.name.as_str(),
                    "Group" | "Role" | "System" | "Resource"
                )
        });
        if !has_explicit_principal {
            for guard_name in self
                .guards
                .iter()
                .filter_map(|guard| guard.name.as_ref().map(|name| name.as_str()))
                .chain(std::iter::once(config.default_guard.as_str()))
            {
                if !registry.entities().any(|entity| entity.name == guard_name) {
                    let _ = registry.register_entity(
                        EntityTypeSchema::new(guard_name).with_member_of(["Role", "Group"]),
                    );
                }
            }
        }
        let mut policy_src = String::new();
        if let Some(dir) = &config.policies_dir {
            let loaded = CedarAuthorizer::load_policies_dir(std::path::Path::new(dir))
                .map_err(|err| PluginError::config(err.to_string()))?;
            policy_src.push_str(&loaded);
            policy_src.push('\n');
        }
        for src in &self.inline_policies {
            policy_src.push_str(src);
            policy_src.push('\n');
        }

        let (store, effective_sink) = self.resolve_entity_store_and_sink(ctx).await?;
        let mut cedar = CedarAuthorizer::build(&registry, &policy_src, store)
            .map_err(|err| PluginError::config(err.to_string()))?
            .with_audit_decisions(config.audit_decisions);
        if let Some(sink) = effective_sink {
            cedar = cedar.with_audit_sink(sink);
        }
        if let Some(ability_map) = self.sync_setup.ability_map.clone() {
            cedar = cedar.with_token_ability_map(ability_map);
        }
        let cedar = Arc::new(cedar);
        let dyn_authz: Arc<dyn Authorizer> = cedar.clone();
        ctx.provide(cedar.clone())?;
        ctx.provide::<Arc<dyn Authorizer>>(dyn_authz)?;
        Ok(Some(cedar))
    }

    async fn resolve_entity_store_and_sink(
        &mut self,
        ctx: &PluginRun,
    ) -> PluginResult<(Arc<dyn EntityStore>, Option<Arc<dyn AuthzAuditSink>>)> {
        let initial_sink = self.authz_audit_sink.clone();
        match self.entity_store.clone() {
            Some(s) => {
                #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
                let sink = if initial_sink.is_none() {
                    if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                        let sql_sink =
                            Arc::new(crate::auth::engine::SqlAuthzAuditSink::new((*db).clone()));
                        sql_sink
                            .ensure_schema()
                            .await
                            .map_err(|err| PluginError::context("authz audit schema", err))?;
                        self.sql_audit_sink = Some(Arc::clone(&sql_sink));
                        Some(sql_sink as Arc<dyn AuthzAuditSink>)
                    } else {
                        None
                    }
                } else {
                    initial_sink
                };
                #[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
                let sink = initial_sink;
                Ok((s, sink))
            }
            None => {
                #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
                {
                    if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                        let authz_tables = self.resolved_authz_tables()?;
                        let mut sql_store = crate::auth::engine::SqlEntityStore::new_with_tables(
                            (*db).clone(),
                            authz_tables,
                        )
                        .map_err(|err| {
                            PluginError::config(format!("invalid authz table configuration: {err}"))
                        })?;
                        sql_store
                            .ensure_schema()
                            .await
                            .map_err(|err| PluginError::context("authz entity schema", err))?;
                        let sink = if let Some(custom_sink) = initial_sink {
                            sql_store = sql_store.with_audit_sink(custom_sink.clone());
                            Some(custom_sink)
                        } else {
                            let sql_sink = Arc::new(crate::auth::engine::SqlAuthzAuditSink::new(
                                (*db).clone(),
                            ));
                            sql_sink
                                .ensure_schema()
                                .await
                                .map_err(|err| PluginError::context("authz audit schema", err))?;
                            sql_store = sql_store.with_sql_audit_sink(sql_sink.clone());
                            self.sql_audit_sink = Some(Arc::clone(&sql_sink));
                            Some(sql_sink as Arc<dyn AuthzAuditSink>)
                        };
                        return Ok((Arc::new(sql_store), sink));
                    }
                }
                let _ = ctx;
                Ok((Arc::new(MemoryEntityStore::new()), initial_sink))
            }
        }
    }

    pub(super) async fn setup_sync(
        &self,
        ctx: &PluginRun,
        config: &AuthConfig,
        cedar: Arc<CedarAuthorizer>,
    ) -> PluginResult {
        match config.sync.mode {
            AuthSyncMode::Standalone => {}
            AuthSyncMode::Hub => {
                let mut hub_instance = AuthSyncHub::new(cedar);
                hub_instance
                    .authority_id()
                    .await
                    .map_err(|err| PluginError::context("auth sync hub authority_id", err))?;
                if let Some(materializer) = self.sync_setup.materializer.clone() {
                    hub_instance = hub_instance.with_manifest_materializer(materializer);
                }
                if let Some(verifier) = self.sync_setup.pat_verifier.clone() {
                    hub_instance = hub_instance.with_pat_verifier(verifier);
                } else if let Some(sessions) = ctx.app_state().get::<crate::auth::AuthSessions>() {
                    hub_instance = hub_instance.with_pat_verifier(Arc::new(
                        crate::auth::AuthSessionsPatVerifier::new(sessions),
                    ));
                }
                if let Some(allowed_peers) = self.sync_setup.allowed_peers.clone() {
                    hub_instance = hub_instance.with_allowed_peers(allowed_peers);
                }
                let hub = ctx.provide(hub_instance)?;
                #[cfg(not(feature = "mesh"))]
                let _ = hub;
                #[cfg(feature = "mesh")]
                {
                    use crate::mesh::AppCtxMesh;
                    let mesh_client = kxed_core::AppCtx::new(ctx.app_state()).mesh();
                    if mesh_client.local_instance_id().is_some() {
                        hub.attach_mesh(mesh_client);
                    }
                    if let Some(registrar) = ctx
                        .app_state()
                        .get::<crate::mesh::plugin::MeshHandlerRegistrar>()
                    {
                        AuthSyncHub::install_mesh_handlers(&hub, &registrar);
                    }
                }
            }
            AuthSyncMode::Spoke => {
                let manifest = self.sync_setup.manifest.clone().unwrap_or_else(|| {
                    let mut combined = SchemaFragment::new(None);
                    let mut action_ids = Vec::new();
                    for frag in &self.schema_fragments {
                        combined.entities.extend(frag.entities.clone());
                        for act in &frag.actions {
                            action_ids.push(act.id.clone());
                            combined.actions.push(act.clone());
                        }
                    }
                    AppAuthzManifest {
                        app_slug: "spoke".to_owned(),
                        build_version: env!("CARGO_PKG_VERSION").to_owned(),
                        schema_fragment: combined,
                        action_ids,
                        display_name: None,
                        admin_url: None,
                        role_templates: Vec::new(),
                    }
                });
                let hub_peer = config
                    .sync
                    .hub_peer
                    .clone()
                    .unwrap_or_else(|| "hub".to_owned());
                let spoke =
                    ctx.provide(AuthSyncSpoke::new(manifest, cedar).with_hub_peer(hub_peer))?;
                #[cfg(not(feature = "mesh"))]
                let _ = spoke;
                #[cfg(feature = "mesh")]
                {
                    use crate::mesh::AppCtxMesh;
                    let mesh_client = kxed_core::AppCtx::new(ctx.app_state()).mesh();
                    if mesh_client.local_instance_id().is_some() {
                        spoke.attach_mesh(mesh_client);
                    }
                    if let Some(registrar) = ctx
                        .app_state()
                        .get::<crate::mesh::plugin::MeshHandlerRegistrar>()
                    {
                        AuthSyncSpoke::install_mesh_handlers(&spoke, &registrar);
                    }
                }
            }
        }
        Ok(())
    }

    #[cfg(feature = "auth-oauth")]
    pub(super) async fn setup_oauth_store(&self, ctx: &PluginRun) -> PluginResult {
        let oauth_store: Arc<dyn crate::auth::oauth::OAuthIdentityStore> = if let Some(custom) =
            self.oauth_store.clone()
        {
            custom
        } else {
            #[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
            {
                if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                    let oauth_tables = self.resolved_oauth_tables()?;
                    crate::auth::oauth::SqlOAuthIdentityStore::migrate_with_tables(
                        &db,
                        &oauth_tables,
                    )
                    .await
                    .map_err(|err| PluginError::context("oauth identity table migration", err))?;
                    let sql_store = crate::auth::oauth::SqlOAuthIdentityStore::new_with_tables(
                        (*db).clone(),
                        oauth_tables,
                    )
                    .await
                    .map_err(|err| PluginError::context("oauth identity store", err))?;
                    ctx.provide::<crate::auth::oauth::SqlOAuthIdentityStore>(sql_store.clone())?;
                    Arc::new(sql_store)
                } else {
                    Arc::new(crate::auth::oauth::MemoryOAuthIdentityStore::new())
                }
            }
            #[cfg(not(any(
                feature = "auth-sql",
                all(feature = "auth-oauth", feature = "seaorm")
            )))]
            {
                Arc::new(crate::auth::oauth::MemoryOAuthIdentityStore::new())
            }
        };
        ctx.provide::<Arc<dyn crate::auth::oauth::OAuthIdentityStore>>(oauth_store)?;
        Ok(())
    }

    #[cfg(feature = "mesh")]
    pub(super) fn spawn_sync_reconcile(ctx: &PluginRun, config: &AuthConfig) -> PluginResult {
        if config.sync.mode != AuthSyncMode::Spoke {
            return Ok(());
        }
        let Some(spoke) = ctx.app_state().get::<AuthSyncSpoke>() else {
            return Ok(());
        };
        if !spoke.has_mesh() {
            return Ok(());
        }
        let spoke = Arc::clone(&spoke);
        let stop = ctx.stop_token();
        let interval_secs = config.sync.reconcile_interval_secs.max(1);
        ctx.spawn("auth-sync-reconcile", async move {
            let mut registered = false;
            let mut failures: u32 = 0;
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok(()),
                    _ = ticker.tick() => {}
                }
                if !registered {
                    match spoke.register_manifest_via_mesh().await {
                        Ok(_) => registered = true,
                        Err(err) => {
                            tracing::debug!(
                                target: "kxed::auth::sync",
                                error = %err,
                                "spoke manifest registration pending hub availability"
                            );
                        }
                    }
                }
                match spoke.sync_once_via_mesh().await {
                    Ok(_) if failures >= RECONCILE_WARN_AFTER => {
                        tracing::info!(target: "kxed::auth::sync", failures, "spoke authz reconciliation recovered");
                        failures = 0;
                    }
                    Ok(_) => failures = 0,
                    Err(err) => {
                        failures += 1;
                        // 启动时 Hub 可能还没连上，第一次失败不算异常；连续失败说明本地授权数据在变旧，要让线上看得见。
                        if failures == RECONCILE_WARN_AFTER {
                            tracing::warn!(target: "kxed::auth::sync", error = %err, failures, "spoke authz reconciliation keeps failing; local grants may be stale");
                        } else {
                            tracing::debug!(target: "kxed::auth::sync", error = %err, failures, "spoke periodic authz reconciliation failed");
                        }
                    }
                }
            }
        })
    }
}
