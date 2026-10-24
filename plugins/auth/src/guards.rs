use crate::anonymous::Registered;
use crate::plugin::LoginPage;
use crate::stateful::SharedValidator;
use crate::{
    AnonymousRule, AuthConfig, AuthPolicy, AuthSessionValidator, AuthSessions, AuthStore,
    SharedAuthStore,
};
use kxed_core::access::{GuardAccess, IdentityRevalidation, Initiator, SharedGuardAccess};
use kxed_core::audit::ActorIdKind;
#[cfg(feature = "storage-sql")]
use kxed_core::plugin::PluginError;
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{canonical_path, GuardName, GuardNameError, PathPrefixTable};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// 认证记录存储：构造时给出的实例，或 start 时在 `SeaOrmPlugin` 的库上建表并构造的 `SqlAuthStore`。
#[derive(Clone)]
pub(crate) enum GuardStore {
    Ready(SharedAuthStore),
    #[cfg(feature = "storage-sql")]
    Database,
    /// 同 `Database`，另在同一个库上建账户表并把账户句柄填进 validator。
    #[cfg(feature = "storage-sql")]
    Accounts(crate::accounts::AccountSlot),
}

#[cfg_attr(not(feature = "storage-sql"), allow(unused_variables))]
impl GuardStore {
    pub(crate) fn is_process_local(&self, probe: &ProcessLocalProbe) -> PluginResult<bool> {
        match self {
            Self::Ready(store) => Ok(store.is_process_local()),
            #[cfg(feature = "storage-sql")]
            Self::Database | Self::Accounts(_) => Ok(probe
                .config::<kxed_plugin_seaorm::DatabaseConfig>()?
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
            #[cfg(feature = "storage-sql")]
            Self::Database => database_store(ctx, guard, actor_id).await,
            #[cfg(feature = "storage-sql")]
            Self::Accounts(slot) => {
                let store = database_store(ctx, guard, actor_id).await?;
                slot.install(ctx, guard).await?;
                Ok(store)
            }
        }
    }
}

#[cfg(feature = "storage-sql")]
async fn database_store(
    ctx: &PluginRun,
    guard: &GuardName,
    actor_id: ActorIdKind,
) -> PluginResult<SharedAuthStore> {
    let database = ctx.require_state::<sea_orm::DatabaseConnection>()?;
    crate::SqlAuthStore::migrate_explained(&database, actor_id)
        .await
        .map_err(|error| PluginError::context("authentication table migration", error))?;
    let store = crate::SqlAuthStore::new((*database).clone(), guard.as_str())
        .await
        .map_err(|error| PluginError::context("authentication store", error))?;
    Ok(SharedAuthStore::new(store))
}

/// 一套用户体系的声明：名字、认证记录存储、账户 validator、角色权限来源与是否接受 cookie 登录。
#[derive(Clone, Default)]
pub struct AuthGuard {
    pub(crate) name: Option<GuardName>,
    pub(crate) store: Option<(GuardStore, SharedValidator)>,
    pub(crate) access: Option<SharedGuardAccess>,
    pub(crate) login_page: Option<String>,
    pub(crate) account_routes: Vec<String>,
    #[cfg(feature = "session")]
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
    pub fn new(name: impl AsRef<str>) -> Result<Self, GuardNameError> {
        Ok(Self {
            name: Some(GuardName::new(name.as_ref())?),
            ..Self::default()
        })
    }

    /// 认证记录存储总是与账户 validator 一起声明，停用或删除账户才能让已签发的记录失效。
    pub fn with_store(
        mut self,
        store: impl AuthStore,
        validator: impl AuthSessionValidator,
    ) -> Self {
        let store = GuardStore::Ready(SharedAuthStore::new(store));
        self.store = Some((store, crate::stateful::share(validator)));
        self
    }

    /// 认证记录存进 `SeaOrmPlugin` 连接的库：start 时按 `audit.actor_id_type` 建表，guard 名作为记录的 namespace。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn with_database(mut self, validator: impl AuthSessionValidator) -> Self {
        self.store = Some((GuardStore::Database, crate::stateful::share(validator)));
        self
    }

    /// 只开放给缺省 guard（`AuthPlugin::with_accounts`）：账户句柄按类型发布到 AppState，每个进程只有一份。
    #[cfg(feature = "storage-sql")]
    pub(crate) fn with_accounts(mut self) -> Self {
        let slot = crate::accounts::AccountSlot::default();
        self.store = Some((
            GuardStore::Accounts(slot.clone()),
            crate::stateful::share(slot),
        ));
        self
    }

    #[cfg(feature = "storage-sql")]
    pub(crate) fn uses_accounts(&self) -> bool {
        matches!(self.store, Some((GuardStore::Accounts(_), _)))
    }

    #[cfg(feature = "storage-sql")]
    pub(crate) fn uses_database(&self) -> bool {
        matches!(
            self.store,
            Some((GuardStore::Database | GuardStore::Accounts(_), _))
        )
    }

    /// 角色与权限来源，`require_role`、`require_permission` 与 authz 的角色策略都经它取 `Grants`。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.access = Some(SharedGuardAccess::new(access));
        self
    }

    #[cfg(feature = "session")]
    #[cfg_attr(docsrs, doc(cfg(feature = "session")))]
    pub fn with_sessions(mut self) -> Self {
        self.sessions = true;
        self
    }

    /// 这个 guard 的 `required` 路径收到未登录的 GET 或 HEAD 页面导航（`Accept` 含 `text/html`、不带 bearer token）时，
    /// 认证层 302 到 `login?return_to=<原路径与查询串>`，其余请求仍是 401；`login` 自动按精确路径匿名，其他 guard 的路径不受影响。
    /// 未登录的浏览器 GET 登录页时认证层把 `return_to` 存为本 guard 的原地址，登录后用 `take_intended` 取回（`session` feature）。
    pub fn with_login_page(mut self, login: impl Into<String>) -> Self {
        self.login_page = Some(login.into());
        self
    }

    /// 登录后不能回到的账户路由（退出、注册等）与段边界下的子路径，登录页本身不必写；存入与 `take_intended` 都按它排除。
    pub fn with_account_routes<I: IntoIterator<Item = S>, S: Into<String>>(
        mut self,
        routes: I,
    ) -> Self {
        self.account_routes
            .extend(routes.into_iter().map(Into::into));
        self
    }

    pub(crate) fn is_empty(&self) -> bool {
        #[cfg(feature = "session")]
        if self.sessions {
            return false;
        }
        self.store.is_none() && self.access.is_none() && self.login_page.is_none()
    }
}

/// 已声明的 guard 与其中启用认证记录的 `AuthSessions`，对应 sa-token 的多账号体系管理。
pub struct AuthGuards {
    default: GuardName,
    declared: BTreeSet<GuardName>,
    guards: BTreeMap<GuardName, Arc<AuthSessions>>,
    paths: PathPrefixTable<GuardName>,
    policy: PathPolicy,
    login_pages: BTreeMap<GuardName, LoginPage>,
}

struct PathPolicy {
    default: AuthPolicy,
    rules: PathPrefixTable<AuthPolicy>,
    exact: BTreeSet<Box<str>>,
}

impl PathPolicy {
    /// 登记的前缀排在 `required_paths` 之后：同一前缀两边都有时显式配置的 required 生效。
    /// 精确路径是它能有的最长命中，先于前缀表判定；与 `required_paths` 同名的登记已在封存时拒绝。
    fn compile(config: &AuthConfig, registered: &[AnonymousRule<'_>]) -> Self {
        let anonymous = config
            .anonymous_paths
            .iter()
            .map(|prefix| (prefix.as_str(), AuthPolicy::Anonymous));
        let required = config
            .required_paths
            .iter()
            .map(|prefix| (prefix.as_str(), AuthPolicy::Required));
        let prefixes = registered.iter().filter_map(|rule| match rule {
            AnonymousRule::Prefix(prefix) => Some((*prefix, AuthPolicy::Anonymous)),
            AnonymousRule::Exact(_) => None,
        });
        let exact = registered
            .iter()
            .filter_map(|rule| match rule {
                AnonymousRule::Exact(path) => Some(Box::from(*path)),
                AnonymousRule::Prefix(_) => None,
            })
            .collect();
        Self {
            default: config.default_policy,
            rules: PathPrefixTable::new(anonymous.chain(required).chain(prefixes)),
            exact,
        }
    }

    fn requires_identity(&self, path: &str) -> bool {
        if self.exact.contains(path) {
            return false;
        }
        self.rules.get(path).copied().unwrap_or(self.default) == AuthPolicy::Required
    }
}

impl AuthConfig {
    /// 与 [`AuthGuards::requires_identity`] 同一判定，`registered` 是其他 plugin 经 [`AnonymousPaths`](crate::AnonymousPaths)
    /// 登记的规则；只读配置，供 `config check` 预检在 AuthPlugin 启动前得出与运行期相同的结论。
    pub fn requires_identity(&self, path: &str, registered: &[AnonymousRule<'_>]) -> Option<bool> {
        canonical_path(path)
            .map(|path| PathPolicy::compile(self, registered).requires_identity(&path))
    }
}

impl AuthGuards {
    pub(crate) fn new(
        default: GuardName,
        declared: BTreeSet<GuardName>,
        guards: BTreeMap<GuardName, Arc<AuthSessions>>,
        config: &AuthConfig,
        registered: &Registered,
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
            policy: PathPolicy::compile(config, &registered.rules()),
            login_pages: registered.login_pages.clone(),
        }
    }

    /// `guard` 登记的登录页（应用的 `with_login_page` 或 plugin 发布的 `LoginPageRegistration`）；没有时这个 guard 的页面导航回 401，
    /// 结果页也不给登录出口。地址与原页拼接用 [`login_url`](crate::login_url)。
    pub fn login_page(&self, guard: impl AsRef<str>) -> Option<&str> {
        self.login_pages
            .get(guard.as_ref())
            .map(|page| page.login.as_str())
    }

    /// 登录页恰好是 `path`（已 canonical）的 guard；每个 guard 至多一个登录页。
    #[cfg(feature = "session")]
    pub(crate) fn login_page_guard(&self, path: &str) -> Option<&GuardName> {
        self.login_pages
            .iter()
            .find_map(|(guard, page)| (page.login == path).then_some(guard))
    }

    pub fn default_guard(&self) -> &GuardName {
        &self.default
    }

    /// 原始请求路径是否按路径规则（含 [`AnonymousPaths`](crate::AnonymousPaths) 登记的前缀与精确路径）与 `auth.default_policy` 要求身份；
    /// 与 HTTP layer 同样先 `canonical_path`，无法唯一解码的路径返回 `None`。
    pub fn requires_identity(&self, path: &str) -> Option<bool> {
        canonical_path(path).map(|path| self.requires_identity_canonical(&path))
    }

    /// `path` 须已 canonical。
    pub(crate) fn requires_identity_canonical(&self, path: &str) -> bool {
        self.policy.requires_identity(path)
    }

    /// 原始请求路径的 primary guard，与 HTTP layer 同样先 `canonical_path`；
    /// 无法唯一解码的路径返回 `None`，HTTP layer 对它回 400。
    pub fn guard_for_path(&self, path: &str) -> Option<&GuardName> {
        canonical_path(path).map(|path| self.guard_for_canonical(&path))
    }

    /// `auth.guard_paths` 最长前缀优先，未匹配时为默认 guard；`path` 须已 canonical。
    pub(crate) fn guard_for_canonical(&self, path: &str) -> &GuardName {
        self.paths.get(path).unwrap_or(&self.default)
    }

    /// 包括没有认证记录、只接受 JWT 的 guard。
    pub fn is_declared(&self, guard: impl AsRef<str>) -> bool {
        self.declared.contains(guard.as_ref())
    }

    pub fn declared(&self) -> impl Iterator<Item = &GuardName> {
        self.declared.iter()
    }

    pub fn get(&self, guard: impl AsRef<str>) -> Option<&Arc<AuthSessions>> {
        self.guards.get(guard.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<AuthSessions>> {
        self.guards.values()
    }

    /// 发布给长连接的复查入口，按身份所属 guard 的认证记录判定；没有这个 guard 按存储不可用处理。
    /// 客户端发起的检查与 Livecell 客户端命令一样记录活动，服务端推送与 Livecell 推送一样不延长闲置期限；
    /// 服务端复查按认证会话在进程内合并，见 `stateful/server_checks.rs`。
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
