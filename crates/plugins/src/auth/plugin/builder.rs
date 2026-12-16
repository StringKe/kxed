use super::AuthPlugin;
use crate::auth::engine::{AuthzAuditSink, CedarAuthorizer, EntityStore, TokenAbilityMap};
use crate::auth::sync::{AppAuthzManifest, HubPatVerifier, ManifestMaterializer};
use crate::auth::{AuthGuard, AuthObserver, AuthSessionValidator, AuthStore};
use kxed_core::auth::{Authorizer, SchemaFragment};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct AuthSyncSetup {
    pub(crate) manifest: Option<AppAuthzManifest>,
    pub(crate) materializer: Option<Arc<dyn ManifestMaterializer>>,
    pub(crate) pat_verifier: Option<Arc<dyn HubPatVerifier>>,
    pub(crate) allowed_peers: Option<Vec<String>>,
    pub(crate) ability_map: Option<TokenAbilityMap>,
}

impl AuthPlugin {
    /// 创建默认认证插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 为默认 guard 配置认证记录存储与账户状态校验器，详见 [`AuthGuard::with_store`]。
    pub fn with_store(
        mut self,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
    ) -> Self {
        self.default = std::mem::take(&mut self.default).with_store(store, validator);
        self
    }

    /// 按配置 `auth.backend`（`memory`、`redis`/`valkey`、`database`/`sql`）为默认 guard 自动装配认证记录存储，详见 [`AuthGuard::with_backend`]。
    pub fn with_backend(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_backend(validator);
        self
    }

    /// 将默认 guard 的认证记录存入 `RedisPlugin` 连接的 Redis / Valkey 实例，详见 [`AuthGuard::with_redis`]。
    #[cfg(feature = "auth-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
    pub fn with_redis(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_redis(validator);
        self
    }

    /// 将默认 guard 的认证记录存入 `SeaOrmPlugin` 连接的数据库并在启动时自动建表，详见 [`AuthGuard::with_database`]。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_database(mut self, validator: impl AuthSessionValidator) -> Self {
        self.default = std::mem::take(&mut self.default).with_database(validator);
        self
    }

    /// 注册 Cedar Schema 片段（主体、资源与动作声明），启动期汇总并严格校验。
    pub fn with_schema_fragment(mut self, fragment: SchemaFragment) -> Self {
        self.schema_fragments.push(fragment);
        self
    }

    /// 追加内联 Cedar 策略源码（与 `auth.policies_dir` 中的 `*.cedar` 文件合并编译）。
    pub fn with_policies(mut self, policies: impl Into<String>) -> Self {
        self.inline_policies.push(policies.into());
        self
    }

    /// 指定统一授权引擎使用的 `EntityStore`（默认按配置自动使用内存/SQL/Redis 后端）。
    pub fn with_entity_store(mut self, store: Arc<dyn EntityStore>) -> Self {
        self.entity_store = Some(store);
        self
    }

    /// 指定授权决策与变更审计接收器（默认全量写入 `TracingAuthzAuditSink`）。
    pub fn with_authz_audit_sink(mut self, sink: Arc<dyn AuthzAuditSink>) -> Self {
        self.authz_audit_sink = Some(sink);
        self
    }

    /// 直接注入外部预构建的 [`CedarAuthorizer`] 实例（覆盖默认自动构建流程）。
    pub fn with_cedar_authorizer(mut self, authorizer: Arc<CedarAuthorizer>) -> Self {
        self.custom_cedar = Some(authorizer);
        self
    }

    /// 直接注入自定义 [`Authorizer`] 实现（如测试双或自定义引擎）。
    pub fn with_authorizer(mut self, authorizer: Arc<dyn Authorizer>) -> Self {
        self.custom_authorizer = Some(authorizer);
        self
    }

    /// 在组合插件重建内嵌 `AuthPlugin` 的守卫配置时，保留已设置的 Cedar 授权引擎、策略、Schema、实体存储、审计与观察者扩展。
    #[cfg_attr(not(feature = "livecell-fly-seaorm"), allow(dead_code))]
    pub(crate) fn take_extensions_from(&mut self, prev: &mut Self) {
        self.observers.append(&mut prev.observers);
        self.schema_fragments.append(&mut prev.schema_fragments);
        self.inline_policies.append(&mut prev.inline_policies);
        if self.entity_store.is_none() {
            self.entity_store = prev.entity_store.take();
        }
        if self.authz_audit_sink.is_none() {
            self.authz_audit_sink = prev.authz_audit_sink.take();
        }
        if self.custom_cedar.is_none() {
            self.custom_cedar = prev.custom_cedar.take();
        }
        if self.custom_authorizer.is_none() {
            self.custom_authorizer = prev.custom_authorizer.take();
        }
        if self.sync_setup.manifest.is_none() {
            self.sync_setup.manifest = prev.sync_setup.manifest.take();
        }
        if self.sync_setup.materializer.is_none() {
            self.sync_setup.materializer = prev.sync_setup.materializer.take();
        }
        if self.sync_setup.pat_verifier.is_none() {
            self.sync_setup.pat_verifier = prev.sync_setup.pat_verifier.take();
        }
        if self.sync_setup.allowed_peers.is_none() {
            self.sync_setup.allowed_peers = prev.sync_setup.allowed_peers.take();
        }
        if self.sync_setup.ability_map.is_none() {
            self.sync_setup.ability_map = prev.sync_setup.ability_map.take();
        }
        #[cfg(any(
            feature = "auth-sql",
            all(feature = "auth", feature = "seaorm"),
            feature = "auth-oauth"
        ))]
        if self.table_prefix.is_none() {
            self.table_prefix = prev.table_prefix.take();
        }
        #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
        {
            self.audit_log = self.audit_log || prev.audit_log;
            if self.auth_tables.is_none() {
                self.auth_tables = prev.auth_tables.take();
            }
            if self.authz_tables.is_none() {
                self.authz_tables = prev.authz_tables.take();
            }
        }
        #[cfg(feature = "auth-oauth")]
        {
            if self.oauth_store.is_none() {
                self.oauth_store = prev.oauth_store.take();
            }
            if self.oauth_tables.is_none() {
                self.oauth_tables = prev.oauth_tables.take();
            }
        }
    }

    /// 为默认 guard 启用基于 HTTP-only 会话 Cookie 的有状态登录，详见 [`AuthGuard::with_sessions`]。
    #[cfg(feature = "auth-session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-session")))]
    pub fn with_sessions(mut self) -> Self {
        self.default.sessions = true;
        self
    }

    /// 为默认 guard 声明未登录 HTML 页面导航的 302 登录页路径，详见 [`AuthGuard::with_login_page`]。
    pub fn with_login_page(mut self, login: impl Into<String>) -> Self {
        self.default = std::mem::take(&mut self.default).with_login_page(login);
        self
    }

    /// 为默认 guard 声明登录后禁止回跳的账户路由集合，详见 [`AuthGuard::with_account_routes`]。
    pub fn with_account_routes<I, S>(mut self, routes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.default = std::mem::take(&mut self.default).with_account_routes(routes);
        self
    }

    /// 注册全局认证事件观察者，按注册顺序接收全部 guard 产生的 [`crate::auth::AuthEvent`]。
    pub fn with_observer(mut self, observer: impl AuthObserver) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    /// 将全部 guard 的认证事件写入 `SeaOrmPlugin` 数据库中的 `kxed_audit_log` 表（`kind = "auth"`）；该表须由应用迁移中的 `audit::history_migrations()` 先行创建。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 为 SQL 有状态认证表（`AuthTables`）、Cedar 授权表（`AuthzTables`）与 OAuth 绑定表（`OAuthTables`）统一设置表名前缀（如 `"app"` -> `app_auth_subjects` / `app_auth_records` / `app_auth_entities` / `app_auth_edges` / `app_auth_policies` / `app_oauth_identities`）。
    #[cfg(any(
        feature = "auth-sql",
        all(feature = "auth", feature = "seaorm"),
        feature = "auth-oauth"
    ))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(
            feature = "auth-sql",
            all(feature = "auth", feature = "seaorm"),
            feature = "auth-oauth"
        )))
    )]
    pub fn with_table_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.table_prefix = Some(prefix.into());
        self
    }

    /// 逐表覆写 SQL 有状态认证表名（优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_auth_tables(mut self, tables: crate::auth::stateful::AuthTables) -> Self {
        self.auth_tables = Some(tables);
        self
    }

    /// 逐表覆写 SQL Cedar 授权表名（优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_authz_tables(
        mut self,
        tables: crate::auth::engine::store_sql::AuthzTables,
    ) -> Self {
        self.authz_tables = Some(tables);
        self
    }

    /// 追加一套独立的用户身份体系守卫。
    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self
    }

    /// 追加一套仅接受 Personal Access Token（Bearer）的独立守卫，强制禁用 Cookie 会话。
    pub fn with_pat_guard(mut self, mut guard: AuthGuard) -> Self {
        guard.token_only = true;
        self.guards.push(guard);
        self
    }

    /// 声明 Spoke 启动时上报给 Hub 的 [`crate::auth::AppAuthzManifest`]。
    pub fn with_sync_manifest(mut self, manifest: crate::auth::AppAuthzManifest) -> Self {
        self.sync_setup.manifest = Some(manifest);
        self
    }

    /// 配置 Hub 侧收到或注册 `AppAuthzManifest` 时的实体物化钩子。
    pub fn with_manifest_materializer(
        mut self,
        materializer: Arc<dyn crate::auth::ManifestMaterializer>,
    ) -> Self {
        self.sync_setup.materializer = Some(materializer);
        self
    }

    /// 为 Hub 侧启用内置 `App` / `AppRole` 清单自动物化。
    pub fn with_app_role_manifest_materialization(self) -> Self {
        self.with_manifest_materializer(Arc::new(
            crate::auth::AppRoleManifestMaterializer::default(),
        ))
    }

    /// 配置受限令牌（PAT）产品级粗粒度 ability 到 Cedar 动作 ID 的策略映射表。
    pub fn with_token_ability_map(mut self, map: crate::auth::TokenAbilityMap) -> Self {
        self.sync_setup.ability_map = Some(map);
        self
    }

    /// 配置 Hub 侧处理 `auth.sync.verify_pat` 的远程 PAT 验签器（未显式设置时自动绑定默认守卫的 `AuthSessions`）。
    pub fn with_pat_verifier(mut self, verifier: Arc<dyn crate::auth::HubPatVerifier>) -> Self {
        self.sync_setup.pat_verifier = Some(verifier);
        self
    }

    /// 限定允许调用 Hub 授权同步与 PAT 验签 RPC 的已验签 Mesh peer 白名单（空列表 fail-closed 拒绝全部对端）。
    pub fn with_sync_allowed_peers<I, S>(mut self, peers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sync_setup.allowed_peers = Some(peers.into_iter().map(Into::into).collect());
        self
    }

    /// 直接注入自定义 OAuth 外部身份绑定存储（启动时优先使用，跳过默认 SQL/内存存储创建）。
    #[cfg(feature = "auth-oauth")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
    pub fn with_oauth_store(
        mut self,
        store: Arc<dyn crate::auth::oauth::OAuthIdentityStore>,
    ) -> Self {
        self.oauth_store = Some(store);
        self
    }

    /// 指定 OAuth 外部身份绑定 SQL 表名配置（默认 `kxed_oauth_identities`，优先级高于 [`Self::with_table_prefix`]）。
    #[cfg(feature = "auth-oauth")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-oauth")))]
    pub fn with_oauth_tables(mut self, tables: crate::auth::oauth::OAuthTables) -> Self {
        self.oauth_tables = Some(tables);
        self
    }
}
