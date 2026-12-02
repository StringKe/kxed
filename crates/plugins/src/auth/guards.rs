use crate::auth::layer::anonymous::Registered;
use crate::auth::layer::path_policy::PathPolicy;
use crate::auth::plugin::LoginPage;
use crate::auth::stateful::SharedValidator;
use crate::auth::{AuthConfig, AuthSessionValidator, AuthSessions, AuthStore, SharedAuthStore};
use kxed_core::access::{GuardAccess, IdentityRevalidation, Initiator, SharedGuardAccess};
use kxed_core::audit::ActorIdKind;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
use kxed_core::plugin::PluginError;
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{canonical_path, GuardName, GuardNameError, PathPrefixTable};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 认证记录存储：构造时给出的实例，或 start 时在 `SeaOrmPlugin` 的库上建表并构造的 `SqlAuthStore`。
#[derive(Clone)]
pub(crate) enum GuardStore {
    Ready(SharedAuthStore),
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    Database,
    /// 同 `Database`，另在同一个库上建账户表并把账户句柄填进 validator。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    Accounts(crate::auth::accounts::AccountSlot),
}

#[cfg_attr(
    not(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))),
    allow(unused_variables)
)]
impl GuardStore {
    pub(crate) fn is_process_local(&self, probe: &ProcessLocalProbe) -> PluginResult<bool> {
        match self {
            Self::Ready(store) => Ok(store.is_process_local()),
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Database | Self::Accounts(_) => Ok(probe
                .config::<crate::seaorm::DatabaseConfig>()?
                .is_process_local()),
        }
    }

    pub(crate) async fn resolve(
        &self,
        ctx: &PluginRun,
        guard: &GuardName,
        actor_id: ActorIdKind,
    ) -> PluginResult<SharedAuthStore> {
        match self {
            Self::Ready(store) => Ok(store.clone()),
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Database => database_store(ctx, guard, actor_id).await,
            #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
            Self::Accounts(slot) => {
                let store = database_store(ctx, guard, actor_id).await?;
                slot.install(ctx, guard).await?;
                Ok(store)
            }
        }
    }
}

#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
async fn database_store(
    ctx: &PluginRun,
    guard: &GuardName,
    actor_id: ActorIdKind,
) -> PluginResult<SharedAuthStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    crate::auth::SqlAuthStore::migrate_explained(&database, actor_id)
        .await
        .map_err(|error| PluginError::context("authentication table migration", error))?;
    let store = crate::auth::SqlAuthStore::new((*database).clone(), guard.as_str())
        .await
        .map_err(|error| PluginError::context("authentication store", error))?;
    Ok(SharedAuthStore::new(store))
}

/// 独立用户身份体系守卫声明：定义守卫名称、认证记录存储、账户状态校验器、角色权限来源、Cookie 会话支持与登录页。
#[derive(Clone, Default)]
pub struct AuthGuard {
    pub(crate) name: Option<GuardName>,
    pub(crate) store: Option<(GuardStore, SharedValidator)>,
    pub(crate) access: Option<SharedGuardAccess>,
    pub(crate) login_page: Option<String>,
    pub(crate) account_routes: Vec<String>,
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

    /// 仅用于默认 guard（`AuthPlugin::with_accounts`）：在数据库上创建账户表并将账户句柄注册到应用状态。
    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(crate) fn with_accounts(mut self) -> Self {
        let slot = crate::auth::accounts::AccountSlot::default();
        self.store = Some((
            GuardStore::Accounts(slot.clone()),
            crate::auth::stateful::share(slot),
        ));
        self
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(crate) fn uses_accounts(&self) -> bool {
        matches!(self.store, Some((GuardStore::Accounts(_), _)))
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
    pub(crate) fn uses_database(&self) -> bool {
        matches!(
            self.store,
            Some((GuardStore::Database | GuardStore::Accounts(_), _))
        )
    }

    /// 配置角色与权限提供方，`require_role`、`require_permission` 与路径 RBAC 策略均通过该入口查询授权集合。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.access = Some(SharedGuardAccess::new(access));
        self
    }

    /// 允许该 guard 使用 HTTP-only 会话 Cookie 承载有状态登录记录。
    #[cfg(feature = "auth-session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "auth-session")))]
    pub fn with_sessions(mut self) -> Self {
        self.sessions = true;
        self
    }

    /// 声明该 guard 的登录页路径：受保护路由收到未登录的 HTML GET/HEAD 页面导航（不携带 Bearer 令牌）时 302 重定向至 `login?return_to=<原路径与查询串>`，`login` 自动按精确路径开放匿名访问；启用 `session` 特性时在登录页 GET 请求上暂存 `return_to`，供登录后调用 `take_intended` 取回。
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
        self.store.is_none() && self.access.is_none() && self.login_page.is_none()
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
        }
    }

    /// 查询指定 `guard` 登记的登录页路径；未登记时返回 `None`，带回跳参数的完整地址可通过 [`crate::auth::login_url`] 拼接。
    pub fn login_page(&self, guard: impl AsRef<str>) -> Option<&str> {
        self.login_pages
            .get(guard.as_ref())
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
                &axum::http::Method::GET,
                raw_path,
                &canonical,
            ) && !(wire.as_deref() == Some(canonical.as_ref())
                && kxed_runtime::procedure::matches_public_rpc_or_asset(&canonical))
        })
    }

    pub(crate) fn requires_identity_for_request(
        &self,
        method: &axum::http::Method,
        raw_path: &str,
        canonical_path: &str,
    ) -> bool {
        self.policy
            .requires_identity_for_request(method, raw_path, canonical_path)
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
    pub(crate) fn revalidation(guards: &Arc<Self>) -> IdentityRevalidation {
        let guards = guards.clone();
        IdentityRevalidation::new(move |identity, initiator| {
            let guards = guards.clone();
            async move {
                let sessions = guards.get(identity.guard().as_str())?;
                match initiator {
                    Initiator::Client => sessions.record_activity(&identity).await.ok(),
                    Initiator::Server => sessions.revalidate_for_server(&identity).await,
                }
            }
        })
    }
}
