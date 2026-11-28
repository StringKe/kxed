//! 内置账户 JSON 接口插件：将 `AuthPlugin::with_accounts()` 的账户表挂载为一组标准 HTTP POST 路由，覆盖注册、登录、两步登录、登出、密码确认与 TOTP 绑定。

mod handlers;

use crate::auth::account_api::handlers as h;
use crate::auth::accounts::AccountTable;
use crate::auth::{require_recent_auth, AnonymousPaths, AuthCapability};
use axum::http::Method;
use axum::routing::post;
use axum::Router;
use kxed_core::command::RouteInfo;
use kxed_core::is_path_rule;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::ConfigRepository;
use std::sync::Arc;
use std::time::Duration;

/// TOTP 绑定接口要求近期密码确认的最大有效时长（15 分钟）。
pub const ACCOUNT_API_CONFIRMATION_AGE: Duration = Duration::from_secs(900);

const DEFAULT_ISSUER: &str = "kxed";

/// 在指定 `prefix` 下挂载内置账户表的 JSON POST 路由：`/login`、`/login/two-factor`、`/logout`、`/confirm-password`、`/totp`、`/totp/confirm` 以及可选的 `/register`（未开启时返回匿名 404）。
/// 依赖 `AuthPlugin::with_accounts()`；`/register`、`/login` 与 `/login/two-factor` 自动登记为精确匿名路径，两条 `/totp*` 路由要求 [`ACCOUNT_API_CONFIRMATION_AGE`] 内完成密码确认。
pub struct AccountApiPlugin {
    prefix: String,
    issuer: String,
    registration: bool,
}

impl AccountApiPlugin {
    /// `prefix` 与 `kxed_core::is_path_rule` 同一规则，例如 `/api/auth`；`/` 把路由直接挂在根下。
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            issuer: DEFAULT_ISSUER.to_owned(),
            registration: false,
        }
    }

    /// 验证器 App 里显示的服务名，缺省 `kxed`。
    #[must_use]
    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = issuer.into();
        self
    }

    /// 开放自助注册，缺省关闭；注册成功即登录。邮箱验证不做。
    #[must_use]
    pub fn with_registration(mut self) -> Self {
        self.registration = true;
        self
    }

    fn path(&self, tail: &str) -> String {
        format!("{}{tail}", self.prefix.trim_end_matches('/'))
    }

    fn anonymous_paths(&self) -> Vec<String> {
        ["/register", "/login", "/login/two-factor"]
            .map(|tail| self.path(tail))
            .to_vec()
    }

    fn router(&self) -> Router {
        let confirmed = require_recent_auth(ACCOUNT_API_CONFIRMATION_AGE);
        let mut router = Router::new()
            .route(&self.path("/login"), post(h::login))
            .route(&self.path("/login/two-factor"), post(h::two_factor))
            .route(&self.path("/logout"), post(h::logout))
            .route(&self.path("/confirm-password"), post(h::confirm_password))
            .route(&self.path("/totp"), post(h::begin_totp).layer(confirmed))
            .route(
                &self.path("/totp/confirm"),
                post(h::confirm_totp).layer(confirmed),
            );
        if self.registration {
            router = router.route(&self.path("/register"), post(h::register));
        } else {
            router = router.route(
                &self.path("/register"),
                axum::routing::any(|| async { kxed_core::AppErr::not_found() }),
            );
        }
        router.with_state(Arc::<str>::from(self.issuer.as_str()))
    }
}

impl Plugin for AccountApiPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<AuthCapability>();
    }

    fn check_config(&self, _probe: &ProcessLocalProbe) -> PluginResult {
        if !is_path_rule(&self.prefix) {
            return Err(PluginError::config(format!(
                "AccountApiPlugin prefix {:?} is not a path rule accepted by kxed_core::is_path_rule",
                self.prefix
            )));
        }
        if self.issuer.trim().is_empty() || self.issuer.chars().any(char::is_control) {
            return Err(PluginError::config(
                "AccountApiPlugin issuer must be a non-empty name without control characters",
            ));
        }
        Ok(())
    }

    fn routes(&self, _config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let mut tails = vec![
            "/login",
            "/login/two-factor",
            "/logout",
            "/confirm-password",
            "/totp",
            "/totp/confirm",
        ];
        if self.registration {
            tails.push("/register");
        }
        Ok(tails
            .into_iter()
            .map(|tail| RouteInfo::http([Method::POST], self.path(tail)))
            .collect())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let paths = ctx
            .require_state::<AnonymousPaths>()
            .map_err(|_| "AccountApiPlugin requires AuthPlugin to provide AuthCapability")?;
        self.anonymous_paths()
            .iter()
            .try_for_each(|path| paths.register_exact(path))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.require_state::<AccountTable>().map_err(|_| {
            PluginError::config("AccountApiPlugin requires AuthPlugin::new().with_accounts()")
        })?;
        let router = self.router();
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(router)
        })
    }
}
