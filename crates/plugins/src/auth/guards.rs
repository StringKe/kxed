use crate::auth::layer::StatelessCookieFallback;
use crate::auth::layer::anonymous::Registered;
use crate::auth::layer::path_policy::{PathAuthMode, PathPolicy};
use crate::auth::pat::{AlwaysValidSession, PersonalAccessTokens};
use crate::auth::plugin::LoginPage;
use crate::auth::plugin::store_select::GuardStore;
use crate::auth::stateful::SharedValidator;
use crate::auth::{AuthConfig, AuthSessionValidator, AuthSessions, AuthStore, SharedAuthStore};
use kxed_core::auth::{IdentityRevalidation, Initiator};
use kxed_core::{GuardName, GuardNameError, PathPrefixTable, canonical_path};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 独立用户身份体系守卫声明：定义守卫名称、认证记录存储、账户状态校验器、Cookie 会话支持与登录页。
#[derive(Clone, Default)]
pub struct AuthGuard {
    pub(crate) name: Option<GuardName>,
    pub(crate) store: Option<(GuardStore, SharedValidator)>,
    pub(crate) login_page: Option<String>,
    pub(crate) account_routes: Vec<String>,
    pub(crate) token_only: bool,
    #[cfg(feature = "auth-session")]
    pub(crate) sessions: bool,
}

impl From<GuardName> for AuthGuard {
    fn from(name: GuardName) -> Self {
        Self {
            name: Some(name),
            ..Self::default()
        }
    }
}

impl AuthGuard {
    /// 创建名为 `name` 的身份守卫声明。
    pub fn new(name: impl AsRef<str>) -> Result<Self, GuardNameError> {
        Ok(Self {
            name: Some(GuardName::new(name.as_ref())?),
            ..Self::default()
        })
    }

    /// 创建仅接受 Personal Access Token（Bearer）的身份守卫，默认使用 [`AlwaysValidSession`] 并禁用 Cookie 会话。
    pub fn personal_access_token(name: impl AsRef<str>) -> Result<Self, GuardNameError> {
        Ok(Self::new(name)?
            .with_backend(AlwaysValidSession)
            .mark_token_only())
    }

    fn mark_token_only(mut self) -> Self {
        self.token_only = true;
        self
    }

    /// 绑定认证记录存储与账户状态校验器，确保停用或删除账户后已签发的记录立即失效。
    pub fn with_store(
        mut self,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
    ) -> Self {
        let store = GuardStore::Ready(SharedAuthStore::new(store));
        self.store = Some((store, crate::auth::stateful::share(validator)));
        self
    }

    /// 按配置 `auth.backend`（`memory`、`redis`/`valkey`、`database`/`sql`）自动装配认证记录存储。
    pub fn with_backend(mut self, validator: impl AuthSessionValidator) -> Self {
        self.store = Some((
            GuardStore::Configured,
            crate::auth::stateful::share(validator),
        ));
        self
    }

    /// 将认证记录存入 `RedisPlugin` 连接的 Redis / Valkey 实例，按应用前缀与 guard 名隔离命名空间。
    #[cfg(feature = "auth-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-redis")))]
    pub fn with_redis(mut self, validator: impl AuthSessionValidator) -> Self {
        self.store = Some((GuardStore::Redis, crate::auth::stateful::share(validator)));
        self
    }

    /// 将认证记录存入 `SeaOrmPlugin` 连接的数据库，启动时按 `audit.actor_id_type` 自动建表并以 guard 名隔离命名空间。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    #[cfg_attr(
        docsrs,
        doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
    )]
    pub fn with_database(mut self, validator: impl AuthSessionValidator) -> Self {
        self.store = Some((
            GuardStore::Database,
            crate::auth::stateful::share(validator),
        ));
        self
    }

    #[cfg(feature = "auth-redis")]
    pub(crate) fn uses_configured_backend(&self) -> bool {
        matches!(self.store, Some((GuardStore::Configured, _)))
    }

    #[cfg(feature = "auth-redis")]
    pub(crate) fn uses_redis(&self) -> bool {
        matches!(self.store, Some((GuardStore::Redis, _)))
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(crate) fn uses_database(&self) -> bool {
        matches!(self.store, Some((GuardStore::Database, _)))
    }

    /// 允许该 guard 使用 HTTP-only 会话 Cookie 承载有状态登录记录。
    #[cfg(feature = "auth-session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-session")))]
    pub fn with_sessions(mut self) -> Self {
        self.sessions = true;
        self
    }

    /// 声明该 guard 的登录页路径：受保护路由收到未登录的 HTML GET/HEAD 页面导航（不携带 Bearer 令牌）时 302 重定向至 `login?return_to=<原路径与查询串>`。
    /// `login` 自动按精确路径开放匿名访问。
    /// 启用 `auth-session` 特性时在登录页 GET 请求上暂存 `return_to`，供登录后调用 `take_intended` 取回。
    pub fn with_login_page(mut self, login: impl Into<String>) -> Self {
        self.login_page = Some(login.into());
        self
    }

    /// 声明登录后禁止作为 `return_to` 回跳目标的账户路由（如退出、注册等）及其子路径；登录页自身已自动排除。
    pub fn with_account_routes<I: IntoIterator<Item = S>, S: Into<String>>(
        mut self,
        routes: I,
    ) -> Self {
        self.account_routes
            .extend(routes.into_iter().map(Into::into));
        self
    }

    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(feature = "auth-session")]
        if self.sessions {
            return false;
        }
        self.store.is_none() && self.login_page.is_none()
    }
}

/// 应用已声明的全部身份守卫注册表及各守卫对应的 [`AuthSessions`] 句柄集合。
pub struct AuthGuards {
    default: GuardName,
    declared: BTreeSet<GuardName>,
    guards: BTreeMap<GuardName, Arc<AuthSessions>>,
    paths: PathPrefixTable<GuardName>,
    policy: PathPolicy,
    login_pages: BTreeMap<GuardName, LoginPage>,
    principal_type: Option<String>,
}

impl AuthGuards {
    pub(crate) fn new(
        default: GuardName,
        declared: BTreeSet<GuardName>,
        guards: BTreeMap<GuardName, Arc<AuthSessions>>,
        config: &AuthConfig,
        registered: &Registered,
        transports: Vec<kxed_runtime::procedure::ProcedureTransportEndpoint>,
    ) -> Self {
        Self {
            default,
            declared,
            guards,
            paths: PathPrefixTable::new(
                config
                    .guard_paths
                    .iter()
                    .map(|rule| (rule.prefix.as_str(), rule.guard.clone())),
            ),
            policy: PathPolicy::compile(config, &registered.rules(), transports),
            login_pages: registered.login_pages.clone(),
            principal_type: config.principal_type.clone(),
        }
    }

    /// 返回 `auth.principal_type` 配置的 Cedar 主体实体类型；未配置时返回 `None`。
    pub fn principal_type(&self) -> Option<&str> {
        self.principal_type.as_deref()
    }

    /// 查询指定 `guard` 登记的登录页路径；未登记时返回 `None`，带回跳参数的完整地址可通过 [`crate::auth::login_url`] 拼接。
    pub fn login_page(&self, guard: impl AsRef<str>) -> Option<&str> {
        self.login_pages
            .get(guard.as_ref())
            .map(|page| page.login.as_str())
    }

    /// 按请求主机查询登录页：登录页只挂在后台主机上时，其余主机返回 `None`，未登录导航改回 401。
    pub(crate) fn login_page_at(
        &self,
        guard: impl AsRef<str>,
        request: &kxed_core::http::Request,
    ) -> Option<&str> {
        self.login_pages
            .get(guard.as_ref())
            .filter(|page| page.serves(request))
            .map(|page| page.login.as_str())
    }

    #[cfg(feature = "auth-session")]
    pub(crate) fn login_page_guard(&self, path: &str) -> Option<&GuardName> {
        self.login_pages
            .iter()
            .find_map(|(guard, page)| (page.login == path).then_some(guard))
    }

    /// 返回配置的默认守卫名称（`auth.default_guard`）。
    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// 判定原始请求路径是否要求认证身份（含 [`crate::auth::AnonymousPaths`] 登记规则与 `auth.default_policy`）；路径存在歧义无法规范化时返回 `None`。
    /// 该纯路径入口仅覆盖 `GET` 与基础 RPC/资源前缀；非 `GET` 公开 REST mutation 及 `POST`-only 桥接端点（如 `/jsonrpc`、`/mcp`）以请求期 `requires_identity_for_request` 为准。
    pub fn requires_identity(&self, raw_path: &str) -> Option<bool> {
        canonical_path(raw_path).map(|canonical| {
            let wire = kxed_core::decode_non_ascii_path(raw_path);
            self.policy.requires_identity_for_request(
                &kxed_core::http::Method::GET,
                raw_path,
                &canonical,
            ) && !(wire.as_deref() == Some(canonical.as_ref())
                && kxed_runtime::procedure::matches_public_rpc_or_asset(&canonical))
        })
    }

    #[cfg(test)]
    pub(crate) fn requires_identity_for_request(
        &self,
        method: &kxed_core::http::Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        self.policy
            .requires_identity_for_request(method, raw_path, canonical_path)
    }

    pub(crate) fn path_mode_for_request(
        &self,
        site_auth: kxed_web_site::SiteAuthPolicy,
        method: &kxed_core::http::Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> PathAuthMode {
        self.policy
            .mode_for_site_request(site_auth, method, raw_path, canonical_path)
    }

    /// 获取具名 `guard` 的 Personal Access Token 管理句柄。
    pub fn pat(&self, guard: impl AsRef<str>) -> Option<PersonalAccessTokens> {
        self.get(guard).cloned().map(PersonalAccessTokens::new)
    }

    /// 解析原始请求路径归属的主守卫；路径存在歧义无法规范化时返回 `None`。
    pub fn guard_for_path(&self, path: &str) -> Option<&GuardName> {
        canonical_path(path).map(|path| self.guard_for_canonical(&path))
    }

    pub(crate) fn guard_for_canonical(&self, path: &str) -> &GuardName {
        self.paths.get(path).unwrap_or(&self.default)
    }

    /// 判断 `guard` 是否已声明（包含仅接受无状态 JWT、未绑定认证存储的守卫）。
    pub fn is_declared(&self, guard: impl AsRef<str>) -> bool {
        self.declared.contains(guard.as_ref())
    }

    /// 遍历全部已声明的守卫名称。
    pub fn declared(&self) -> impl Iterator<Item = &GuardName> {
        self.declared.iter()
    }

    /// 获取具名 `guard` 的有状态认证会话管理器。
    pub fn get(&self, guard: impl AsRef<str>) -> Option<&Arc<AuthSessions>> {
        self.guards.get(guard.as_ref())
    }

    /// 遍历全部拥有认证记录存储的守卫会话管理器。
    pub fn iter(&self) -> impl Iterator<Item = &Arc<AuthSessions>> {
        self.guards.values()
    }

    /// 构造供长连接周期复查的身份校验回调：客户端主动触发的复查推进活动时间，服务端推送触发的复查不延长闲置期限。
    pub(crate) fn revalidation(
        guards: &Arc<Self>,
        cookie_fallback: &Arc<StatelessCookieFallback>,
    ) -> IdentityRevalidation {
        let guards = guards.clone();
        let cookie_fallback = cookie_fallback.clone();
        #[cfg(feature = "auth-session")]
        let cookie_guards = guards.clone();
        let check = IdentityRevalidation::new(move |identity, initiator| {
            let guards = guards.clone();
            let cookie_fallback = cookie_fallback.clone();
            async move {
                if identity.auth_session().is_none() {
                    if identity.is_expired_at(kxed_core::clock::now()) {
                        return Some(false);
                    }
                    return cookie_fallback.revalidate(&identity).await;
                }
                let sessions = guards.get(identity.guard().as_str())?;
                match initiator {
                    Initiator::Client => sessions.record_activity(&identity).await.ok(),
                    Initiator::Server => sessions.revalidate_for_server(&identity).await,
                }
            }
        });
        #[cfg(feature = "auth-session")]
        let check = check.with_request_binding(move |request, identity| {
            let cookie = request.attachment::<crate::session::VerifiedCookie>()?;
            let guard = identity.guard().as_str();
            if !identity.is_cookie_session()
                || identity.auth_session().is_none()
                || request.identities()?.get(guard)?.as_ref() != identity
            {
                return None;
            }
            let sessions = cookie_guards.get(guard)?.clone();
            Some(IdentityRevalidation::new(move |identity, initiator| {
                let sessions = sessions.clone();
                let cookie = cookie.clone();
                async move {
                    sessions
                        .recheck_cookie(&identity, &cookie, initiator == Initiator::Client)
                        .await
                        .ok()
                }
            }))
        });
        check
    }
}
