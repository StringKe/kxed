mod builder;
mod cleanup;
mod login_pages;
pub(crate) mod store_select;
mod topology;

use cleanup::Janitor;
pub(crate) use login_pages::LoginPage;
pub use login_pages::LoginPageRegistration;

use crate::auth::engine::{
    now_utc_us, AuthzAuditSink, CedarAuthorizer, EntityStore, MemoryEntityStore, StoredEntity,
};
use crate::auth::layer::{transform, AuthRuntime};
use crate::auth::sync::{
    AppAuthzManifest, AuthSyncHub, AuthSyncMode, AuthSyncSpoke, AuthzInvalidationEvent,
};
use crate::auth::{
    AnonymousPaths, AuthConfig, AuthGuard, AuthGuards, AuthMetrics, AuthSessions, AuthStore,
    PasswordVerifier, RevokeScope,
};
use kxed_core::audit::{within_actor, Actor, AuditConfig};
use kxed_core::auth::{
    AttrValue, Authorizer, AuthzError, EntityUid, SchemaFragment, SchemaRegistry,
};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{GuardName, ProcessLocalUse, ProcessTopology};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 认证能力标记，供下游插件在 `Plugin::declare` 中声明启动与构建依赖。
pub struct AuthCapability;

impl PluginCapability for AuthCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("AuthPlugin::new(...) or FlyAccountPlugin", "auth"),
    );
}

/// 统一安全插件入口（单段 `[auth]` 配置）：
/// 整合认证（`authn`）、进程内 Cedar 授权引擎与 TPE 过滤（`engine`）、可选 Mesh 同步（`sync`）与 OTP（`otp`）。
#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
    pub(crate) default: AuthGuard,
    guards: Vec<AuthGuard>,
    observers: Vec<crate::auth::observer::SharedObserver>,
    pub(crate) schema_fragments: Vec<SchemaFragment>,
    pub(crate) inline_policies: Vec<String>,
    pub(crate) entity_store: Option<Arc<dyn EntityStore>>,
    pub(crate) authz_audit_sink: Option<Arc<dyn AuthzAuditSink>>,
    pub(crate) custom_cedar: Option<Arc<CedarAuthorizer>>,
    pub(crate) custom_authorizer: Option<Arc<dyn Authorizer>>,
    pub(crate) sync_manifest: Option<AppAuthzManifest>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    audit_log: bool,
    #[cfg(any(
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm"),
        feature = "auth-oauth"
    ))]
    pub(super) table_prefix: Option<String>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) auth_tables: Option<crate::auth::stateful::AuthTables>,
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(super) authz_tables: Option<crate::auth::engine::store_sql::AuthzTables>,
    #[cfg(feature = "auth-oauth")]
    pub(crate) oauth_store: Option<Arc<dyn crate::auth::oauth::OAuthIdentityStore>>,
    #[cfg(feature = "auth-oauth")]
    pub(crate) oauth_tables: Option<crate::auth::oauth::OAuthTables>,
}

/// 主体停用结果汇总（会话/PAT 撤销总数与可选 Mesh 失效广播事件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeactivatePrincipalReport {
    pub principal: EntityUid,
    pub revoked_sessions: u64,
    pub invalidation: Option<AuthzInvalidationEvent>,
}

impl AuthPlugin {
    /// 停用主体：串联全部守卫的会话撤销与 PAT 令牌吊销、`EntityStore` 停用标记（`active = false`），
    /// 并在启用 `auth::sync`（Hub 模式）时构造并经 Mesh 广播版本化失效通知。
    pub async fn deactivate_principal(
        state: &kxed_core::plugin::AppState,
        principal: &EntityUid,
        actor: &Actor,
        reason: &str,
    ) -> Result<DeactivatePrincipalReport, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }

        let mut revoked_sessions = 0u64;
        if let Some(guards) = state.get::<AuthGuards>() {
            revoked_sessions = within_actor(actor.clone(), async {
                let mut total = 0u64;
                for sessions in guards.iter() {
                    let count = sessions
                        .revoke(principal.id(), RevokeScope::All)
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!(
                                "failed to revoke sessions for {principal}: {err}"
                            ))
                        })?;
                    total = total.saturating_add(count);
                }
                Ok::<u64, AuthzError>(total)
            })
            .await?;
        }

        let mut invalidation = None;
        let cedar: Option<Arc<CedarAuthorizer>> = state
            .get::<Arc<CedarAuthorizer>>()
            .map(|c| Arc::clone(&*c))
            .or_else(|| state.get::<CedarAuthorizer>());
        if let Some(cedar) = cedar {
            let store = cedar.store();
            let mut entity = store
                .load_closure(std::slice::from_ref(principal), now_utc_us())
                .await?
                .into_iter()
                .find(|e| &e.uid == principal)
                .unwrap_or_else(|| StoredEntity::new(principal.clone()));
            entity
                .attrs
                .insert("active".to_owned(), AttrValue::Bool(false));
            store.upsert_entity(entity, actor, reason).await?;

            if let Some(hub) = state.get::<AuthSyncHub>() {
                let event = hub
                    .build_invalidation(vec![principal.clone()], false)
                    .await?;
                #[cfg(feature = "mesh")]
                {
                    let _ = hub.broadcast_invalidation(&event).await;
                }
                invalidation = Some(event);
            }
        }

        Ok(DeactivatePrincipalReport {
            principal: principal.clone(),
            revoked_sessions,
            invalidation,
        })
    }
}

impl Plugin for AuthPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<AuthCapability>();
        #[cfg(feature = "auth-session")]
        if self.uses_sessions() {
            dependencies.require_capability::<crate::session::SessionCapability>();
        }
        // 缺少 RedisPlugin 或 SeaOrmPlugin 时由 check_config 输出含 feature 指引的明确报错，此处仅声明拓扑顺序。
        #[cfg(feature = "auth-redis")]
        if self.uses_redis() || self.uses_configured_backend() {
            dependencies.after::<crate::redis::RedisPlugin>();
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        dependencies.after::<crate::seaorm::SeaOrmPlugin>();
        #[cfg(feature = "mesh")]
        dependencies.after::<crate::mesh::MeshPlugin>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(AnonymousPaths::default())?;
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<AuthConfig>()?;
        topology::process_local_uses(&self.declared(&config)?, &config.default_guard, probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        #[cfg(feature = "auth-oauth")]
        self.resolved_oauth_tables()?;
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        {
            self.resolved_auth_tables()?;
            self.resolved_authz_tables()?;
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        if self.uses_database() && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            return Err(PluginError::message(if self.uses_database_records() {
                "AuthPlugin::with_database requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            } else {
                "AuthPlugin::with_audit_log requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs any `seaorm-*` feature, because `auth-sqlite`, `auth-postgres` and `auth-mysql` alone do not export kxed::plugins::seaorm"
            }));
        }
        let config = probe.config::<AuthConfig>()?;
        let declared = self.declared(&config)?;
        for guard in declared.values() {
            if let Some((store, _)) = &guard.store {
                store.check_config(probe)?;
            }
        }
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        self.resolve_login_pages(&config, &names, probe)?;
        if !self.uses_sessions() {
            return Ok(());
        }
        #[cfg(feature = "auth-session")]
        {
            if let Some((name, _)) = declared
                .iter()
                .find(|(_, guard)| guard.token_only && guard.sessions)
            {
                return Err(PluginError::config(format!(
                    "personal access token guard {name} does not allow Cookie sessions; remove with_sessions()"
                )));
            }
            let session = probe.config::<crate::session::SessionConfig>()?;
            if !session.cookie.http_only || session.cookie.path != "/" {
                return Err(
                    "authentication requires an HTTP-only session cookie with path=/".into(),
                );
            }
            let storeless = declared
                .iter()
                .find(|(_, guard)| guard.sessions && guard.store.is_none());
            if let Some((name, _)) = storeless {
                return Err(format!(
                    "session authentication for guard {name} requires an AuthStore"
                )
                .into());
            }
        }
        #[cfg(not(feature = "auth-session"))]
        let _ = declared;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<AuthConfig>()?;
        let actor_id = ctx.config::<AuditConfig>()?.actor_id_kind();
        let probe = ctx.process_local_probe()?;
        let process_local = self.process_local_surfaces(&probe)?;
        let topology = if process_local.is_empty() {
            None
        } else {
            Some(ctx.require_state::<ProcessTopology>()?)
        };
        topology::provide_two_factor_counter(&ctx, &probe, &process_local, topology.as_deref())?;
        let declared = self.declared(&config)?;
        #[cfg(feature = "auth-session")]
        let peers = crate::auth::stateful::CookiePeers::default();
        #[cfg(feature = "auth-session")]
        let retries = crate::auth::stateful::RetrySlots::default();
        let names: BTreeSet<GuardName> = declared.keys().cloned().collect();
        let login_pages = self.resolve_login_pages(&config, &names, &probe)?;
        let observers = self.observers(&ctx).await?;
        let (events, queue) = crate::auth::observer::channel(&observers);
        if let Some(queue) = queue {
            let dispatch = crate::auth::observer::dispatch(observers, queue, ctx.stop_token());
            ctx.spawn("auth-observer", dispatch)?;
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        let auth_tables = self.resolved_auth_tables()?;
        let mut built = BTreeMap::new();
        for (name, guard) in declared {
            let Some((store, validator)) = &guard.store else {
                continue;
            };
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            let store = store.resolve(&ctx, &name, actor_id, &auth_tables).await?;
            #[cfg(not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))]
            let store = store.resolve(&ctx, &name, actor_id).await?;
            if let Some(topology) = topology.as_ref().filter(|_| store.is_process_local()) {
                topology::warn_when_clustered(topology, &name);
            }
            let mut sessions = AuthSessions::with_shared(
                name.clone(),
                store.clone(),
                validator.clone(),
                config.stateful_of(&name),
                actor_id,
            )
            .map_err(|error| error.to_string())?;
            sessions = sessions.with_connections(ctx.app_state());
            sessions.events = events.clone();
            #[cfg(feature = "auth-session")]
            if let Some(page) = login_pages.get(&name) {
                sessions = sessions.with_account_routes(page.excluded());
            }
            #[cfg(feature = "auth-session")]
            if guard.sessions {
                if guard.token_only {
                    return Err(PluginError::config(format!(
                        "personal access token guard {name} does not allow Cookie sessions; remove with_sessions()"
                    )));
                }
                sessions = sessions.with_cookie_store(
                    ctx.require_state::<crate::session::SessionReader>()?,
                    peers.clone(),
                    ctx.tasks()?,
                    retries.clone(),
                );
            }
            sessions.health().await.map_err(|error| error.to_string())?;
            built.insert(name, sessions);
        }
        #[cfg(feature = "auth-session")]
        let _ = peers.set(
            built
                .values()
                .filter_map(AuthSessions::cookie_peer)
                .collect(),
        );
        let mut guards = BTreeMap::new();
        if let Some(default) = built.remove(&config.default_guard) {
            guards.insert(config.default_guard.clone(), ctx.provide(default)?);
        }
        guards.extend(
            built
                .into_iter()
                .map(|(name, sessions)| (name, Arc::new(sessions))),
        );
        // 装配唯一 Cedar 授权引擎并注册 `Arc<dyn Authorizer>` 到 `AppState`。
        let resolved_cedar: Option<Arc<CedarAuthorizer>> = if let Some(custom) =
            self.custom_authorizer.clone()
        {
            ctx.provide::<Arc<dyn Authorizer>>(custom)?;
            None
        } else if let Some(cedar) = self.custom_cedar.clone() {
            let dyn_authz: Arc<dyn Authorizer> = cedar.clone();
            ctx.provide(cedar.clone())?;
            ctx.provide::<Arc<dyn Authorizer>>(dyn_authz)?;
            Some(cedar)
        } else {
            let mut registry = SchemaRegistry::new();
            for fragment in &self.schema_fragments {
                registry
                    .register_fragment(fragment.clone())
                    .map_err(|err| PluginError::config(err.to_string()))?;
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
            let initial_sink: Option<Arc<dyn AuthzAuditSink>> = self.authz_audit_sink.clone();
            let (store, effective_sink): (Arc<dyn EntityStore>, Option<Arc<dyn AuthzAuditSink>>) =
                match self.entity_store.clone() {
                    Some(s) => {
                        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
                        let sink = if initial_sink.is_none() {
                            if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                                let sql_sink = Arc::new(
                                    crate::auth::engine::SqlAuthzAuditSink::new((*db).clone()),
                                );
                                sql_sink
                                    .ensure_schema()
                                    .await
                                    .map_err(|err| PluginError::context("authz audit schema", err))?;
                                Some(sql_sink as Arc<dyn AuthzAuditSink>)
                            } else {
                                None
                            }
                        } else {
                            initial_sink
                        };
                        #[cfg(not(any(
                            feature = "auth-sql",
                            all(feature = "auth", feature = "seaorm")
                        )))]
                        let sink = initial_sink;
                        (s, sink)
                    }
                    None => {
                        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
                        {
                            if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                                let authz_tables = self.resolved_authz_tables()?;
                                let mut sql_store =
                                    crate::auth::engine::SqlEntityStore::new_with_tables(
                                        (*db).clone(),
                                        authz_tables,
                                    )
                                    .map_err(|err| {
                                        PluginError::config(format!(
                                            "invalid authz table configuration: {err}"
                                        ))
                                    })?;
                                sql_store.ensure_schema().await.map_err(|err| {
                                    PluginError::context("authz entity schema", err)
                                })?;
                                let sink = if let Some(custom_sink) = initial_sink {
                                    sql_store = sql_store.with_audit_sink(custom_sink.clone());
                                    Some(custom_sink)
                                } else {
                                    let sql_sink = Arc::new(
                                        crate::auth::engine::SqlAuthzAuditSink::new((*db).clone()),
                                    );
                                    sql_sink.ensure_schema().await.map_err(|err| {
                                        PluginError::context("authz audit schema", err)
                                    })?;
                                    sql_store = sql_store.with_sql_audit_sink(sql_sink.clone());
                                    Some(sql_sink as Arc<dyn AuthzAuditSink>)
                                };
                                (Arc::new(sql_store), sink)
                            } else {
                                (Arc::new(MemoryEntityStore::new()), initial_sink)
                            }
                        }
                        #[cfg(not(any(
                            feature = "auth-sql",
                            all(feature = "auth", feature = "seaorm")
                        )))]
                        {
                            (Arc::new(MemoryEntityStore::new()), initial_sink)
                        }
                    }
                };
            let mut cedar = CedarAuthorizer::build(&registry, &policy_src, store)
                .map_err(|err| PluginError::config(err.to_string()))?
                .with_audit_decisions(config.audit_decisions);
            if let Some(sink) = effective_sink {
                cedar = cedar.with_audit_sink(sink);
            }
            let cedar = Arc::new(cedar);
            let dyn_authz: Arc<dyn Authorizer> = cedar.clone();
            ctx.provide(cedar.clone())?;
            ctx.provide::<Arc<dyn Authorizer>>(dyn_authz)?;
            Some(cedar)
        };

        // 启用 `[auth.sync]`（Hub / Spoke）时自动注册同步协调器，并在 Mesh 可用时自动接线 RPC 与失效监听。
        if let Some(cedar) = resolved_cedar {
            match config.sync.mode {
                AuthSyncMode::Standalone => {}
                AuthSyncMode::Hub => {
                    let hub = ctx.provide(AuthSyncHub::new(cedar))?;
                    #[cfg(not(feature = "mesh"))]
                    let _ = hub;
                    #[cfg(feature = "mesh")]
                    {
                        use crate::mesh::AppCtxMesh;
                        let mesh_client = kxed_core::AppCtx::new(ctx.app_state()).mesh();
                        if mesh_client.local_instance_id().is_some() {
                            hub.attach_mesh(mesh_client);
                        }
                        if let Some(registrar) =
                            ctx.app_state().get::<crate::mesh::plugin::MeshHandlerRegistrar>()
                        {
                            AuthSyncHub::install_mesh_handlers(&hub, &registrar);
                        }
                    }
                }
                AuthSyncMode::Spoke => {
                    let manifest = self.sync_manifest.clone().unwrap_or_else(|| {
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
                    let spoke = ctx.provide(
                        AuthSyncSpoke::new(manifest, cedar).with_hub_peer(hub_peer),
                    )?;
                    #[cfg(not(feature = "mesh"))]
                    let _ = spoke;
                    #[cfg(feature = "mesh")]
                    {
                        use crate::mesh::AppCtxMesh;
                        let mesh_client = kxed_core::AppCtx::new(ctx.app_state()).mesh();
                        if mesh_client.local_instance_id().is_some() {
                            spoke.attach_mesh(mesh_client);
                        }
                        if let Some(registrar) =
                            ctx.app_state().get::<crate::mesh::plugin::MeshHandlerRegistrar>()
                        {
                            AuthSyncSpoke::install_mesh_handlers(&spoke, &registrar);
                        }
                    }
                }
            }
        }
        ctx.provide(kxed_runtime::procedure::DelegationLifetimes::new(
            guards
                .keys()
                .map(|name| (name.clone(), config.stateful_of(name).session_lifetime)),
        ))?;
        let anonymous = ctx.require_state::<AnonymousPaths>()?;
        #[cfg(feature = "mesh")]
        if let Some(mesh_path) = ctx.app_state().get::<crate::mesh::MeshEndpointPath>() {
            anonymous.register_exact(&mesh_path.0)?;
        }
        let registered = anonymous.seal(&config, login_pages)?;
        let transports: Vec<kxed_runtime::procedure::ProcedureTransportEndpoint> = probe
            .published::<kxed_runtime::procedure::ProcedureTransportEndpoint>()
            .cloned()
            .collect();
        let default = config.default_guard.clone();
        let guards = ctx.provide(AuthGuards::new(
            default,
            names,
            guards,
            &config,
            &registered,
            transports,
        ))?;
        let metrics = AuthMetrics::new(guards.default_guard().clone(), guards.declared().cloned())
            .with_store_timeouts(&guards);
        let metrics = ctx.provide(metrics)?;
        ctx.provide(AuthGuards::revalidation(&guards))?;
        ctx.provide(AuthGuards::resolution(&guards))?;
        ctx.provide::<std::sync::Arc<dyn kxed_runtime::procedure::RecentAuthVerifier>>(
            std::sync::Arc::new(crate::auth::recent_auth::ProcedureRecentAuth),
        )?;
        let cookie_fallback = ctx.provide(crate::auth::layer::StatelessCookieFallback::default())?;
        // JWT 密钥与签发方编译只依赖配置，失败按配置错误上报以对齐预检。
        let runtime =
            AuthRuntime::compile(config.as_ref(), guards, metrics, actor_id, cookie_fallback)
                .map_err(PluginError::into_config)?;
        let bearer = runtime.clone();
        ctx.provide(kxed_runtime::procedure::BearerResolution::new(
            move |token: std::sync::Arc<str>| {
                let runtime = bearer.clone();
                async move { runtime.bearer_identity(&token).await }
            },
        ))?;
        let password = ctx.provide(PasswordVerifier::new(config.password, ctx.tasks()?)?)?;
        #[cfg(feature = "auth-oauth")]
        {
            let oauth_store: Arc<dyn crate::auth::oauth::OAuthIdentityStore> =
                if let Some(custom) = self.oauth_store.clone() {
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
                            .map_err(|err| {
                                PluginError::context("oauth identity table migration", err)
                            })?;
                            let sql_store =
                                crate::auth::oauth::SqlOAuthIdentityStore::new_with_tables(
                                    (*db).clone(),
                                    oauth_tables,
                                )
                                .await
                                .map_err(|err| PluginError::context("oauth identity store", err))?;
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
        }
        if let Err(error) = ctx.http_transform(HttpStage::Authentication, transform(runtime)) {
            password.close();
            return Err(error);
        }
        self.password = Some(password);
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(password) = self.password.take() {
            password.close();
        }
        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let guards = ctx.require_state::<AuthGuards>()?;
        let config = ctx.config::<AuthConfig>()?;

        #[cfg(feature = "mesh")]
        if config.sync.mode == AuthSyncMode::Spoke {
            if let Some(spoke) = ctx.app_state().get::<AuthSyncSpoke>() {
                if spoke.has_mesh() {
                    let spoke = Arc::clone(&spoke);
                    let stop = ctx.stop_token();
                    let interval_secs = config.sync.reconcile_interval_secs.max(1);
                    ctx.spawn("auth-sync-reconcile", async move {
                        let mut registered = false;
                        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(
                            interval_secs,
                        ));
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
                            if let Err(err) = spoke.sync_once_via_mesh().await {
                                tracing::debug!(
                                    target: "kxed::auth::sync",
                                    error = %err,
                                    "spoke periodic authz reconciliation failed"
                                );
                            }
                        }
                    })?;
                }
            }
        }

        let Some(mut janitor) = Janitor::new(&guards, &config) else {
            return Ok(());
        };
        let health = ctx.health();
        let stop = ctx.stop_token();
        ctx.spawn(
            "auth-session-cleanup",
            within_actor(Actor::janitor(), async move {
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        _ = tokio::time::sleep_until(janitor.next_due()) => {}
                    }
                    // 停机信号到达时立即中断慢存储清理，避免挤占后续 Resident 停用预算；未完清理在下一次启动时继续。
                    let healthy = tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        healthy = janitor.run_due() => healthy,
                    };
                    if healthy {
                        health.ready();
                    } else {
                        health.not_ready_soft("authentication store unavailable");
                    }
                }
            }),
        )
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(password) = &self.password {
            password.close();
        }
        Ok(())
    }
}

impl Drop for AuthPlugin {
    fn drop(&mut self) {
        if let Some(password) = &self.password {
            password.close();
        }
    }
}
