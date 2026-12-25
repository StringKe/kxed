//! 身份开箱即用标准路由装配（`IdentityRoutes`）：按 `IdentityPolicy` 自动开关端点并支持单点路由覆写。

mod account;
mod auth;
mod credentials;
pub mod dto;
pub(crate) mod http;
mod oauth_otp;
mod tenancy;
#[cfg(test)]
mod tests;

pub use dto::RouteSlot;

use crate::identity::middleware::IdentitySessionMiddleware;
use crate::identity::service::IdentityHandle;
use crate::identity::tenancy::TenancyService;
use http::{join_prefix, normalize_prefix};
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Method, MethodRoute, Request, Router, delete, get, patch, post};
use std::collections::HashMap;

#[derive(Clone)]
pub(crate) struct IdentityRoutesState {
    pub(crate) handle: IdentityHandle,
    pub(crate) realm_id: String,
    pub(crate) tenancy: Option<TenancyService>,
}

/// 开箱即用统一身份 HTTP 路由构建器（支持前缀配置、策略自动开关、单点覆写与多租户扩展）。
pub struct IdentityRoutes {
    handle: IdentityHandle,
    prefix: String,
    realm_id: String,
    overrides: HashMap<RouteSlot, MethodRoute>,
    custom_routers: Vec<Router>,
    tenancy: Option<TenancyService>,
    allow_self_service_identities: bool,
}

impl IdentityRoutes {
    pub fn new(handle: IdentityHandle) -> Self {
        let realm_id = handle.config().default_realm.clone();
        Self {
            handle,
            prefix: "/api/auth".to_owned(),
            realm_id,
            overrides: HashMap::new(),
            custom_routers: Vec::new(),
            tenancy: None,
            allow_self_service_identities: false,
        }
    }

    /// 显式开启 `/identities/{bind,unbind,primary}` 自助路由（默认关闭，防止绕过应用自定义标识规则与审计）。
    #[must_use]
    pub fn allow_self_service_identities(mut self) -> Self {
        self.allow_self_service_identities = true;
        self
    }

    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = normalize_prefix(&prefix.into());
        self
    }

    #[must_use]
    pub fn realm(mut self, realm_id: impl Into<String>) -> Self {
        self.realm_id = realm_id.into();
        self
    }

    #[must_use]
    pub fn override_route(mut self, slot: RouteSlot, router: MethodRoute) -> Self {
        self.overrides.insert(slot, router);
        self
    }

    #[must_use]
    pub fn with_custom_router(mut self, router: Router) -> Self {
        self.custom_routers.push(router);
        self
    }

    #[must_use]
    pub fn with_tenancy(mut self, tenancy: TenancyService) -> Self {
        self.tenancy = Some(tenancy);
        self
    }

    /// 返回允许匿名访问的公开认证路径清单（绝不包含 `/me`、`/sessions`、`/api-keys` 等需鉴权端点）。
    pub fn public_anonymous_paths(&self) -> Vec<(Method, String)> {
        let policy = self.handle.policy();
        let sess = self.handle.session_policy_for_realm(&self.realm_id);
        let join = |tail: &str| join_prefix(&self.prefix, tail);
        let mut paths = vec![
            (Method::POST, join("/register")),
            (Method::POST, join("/login")),
            (Method::POST, join("/mfa/verify")),
            (Method::POST, join("/required-action/complete")),
            (Method::POST, join("/session/exchange")),
            (Method::POST, join("/password/reset")),
        ];
        if sess.guest.enabled {
            paths.push((Method::POST, join("/guest")));
        }
        if policy.credentials.passkey.enabled {
            paths.push((Method::POST, join("/passkey/login")));
        }
        if policy.credentials.otp.enabled {
            paths.push((Method::POST, join("/otp/send")));
            paths.push((Method::POST, join("/otp/verify")));
        }
        paths
    }

    /// 返回允许匿名访问的 OAuth 公开前缀（仅覆盖 `/oauth` 入口，绝不洞穿其他受保护路由）。
    pub fn public_oauth_prefix(&self) -> Option<String> {
        self.handle
            .policy()
            .credentials
            .oauth
            .enabled
            .then(|| join_prefix(&self.prefix, "/oauth"))
    }

    /// 构建完整 HTTP `Router`，自动挂载可选会话中间件、状态扩展与策略驱动端点。
    pub fn build(mut self) -> Router {
        let routes = self.collect_routes();
        let state = IdentityRoutesState {
            handle: self.handle.clone(),
            realm_id: self.realm_id.clone(),
            tenancy: self.tenancy.clone(),
        };
        let mut inner = Router::new();
        for (slot, path, default) in routes {
            let method_router = self.overrides.remove(&slot).unwrap_or(default);
            inner = inner.route(&join_prefix(&self.prefix, path), method_router);
        }
        for custom in self.custom_routers {
            inner = inner.merge(custom);
        }
        let handle = self.handle;
        inner
            .route_layer(IdentitySessionMiddleware::optional(
                handle.clone(),
                self.realm_id.clone(),
            ))
            .route_layer(map_request(move |mut req: Request| {
                let (state, handle) = (state.clone(), handle.clone());
                async move {
                    req.extensions_mut().insert(state);
                    req.extensions_mut().insert(handle);
                    req
                }
            }))
    }

    fn collect_routes(&self) -> Vec<(RouteSlot, &'static str, MethodRoute)> {
        use RouteSlot as S;
        let policy = self.handle.policy();
        let sess = self.handle.session_policy_for_realm(&self.realm_id);
        let mut r: Vec<(S, &'static str, MethodRoute)> = vec![
            (S::Register, "/register", post(auth::register)),
            (S::Login, "/login", post(auth::login)),
            (S::Logout, "/logout", post(auth::logout)),
            (S::LogoutAll, "/logout-all", post(auth::logout_all)),
            (S::MfaVerify, "/mfa/verify", post(auth::mfa_verify)),
            (
                S::RequiredActionComplete,
                "/required-action/complete",
                post(auth::complete_required_action),
            ),
            (
                S::SessionTicket,
                "/session/ticket",
                post(account::issue_session_ticket),
            ),
            (
                S::SessionExchange,
                "/session/exchange",
                post(account::exchange_session_ticket),
            ),
            (
                S::SessionCurrent,
                "/session/current",
                get(auth::current_session),
            ),
            (S::Me, "/me", get(account::me)),
            (S::MeProfile, "/me/profile", patch(account::update_profile)),
            (
                S::PasswordChange,
                "/password/change",
                post(account::change_password),
            ),
            (
                S::PasswordReset,
                "/password/reset",
                post(account::reset_password),
            ),
            (S::SessionsList, "/sessions", get(account::list_sessions)),
            (
                S::SessionRevoke,
                "/sessions/{id}",
                delete(account::revoke_session),
            ),
            (
                S::AccountDelete,
                "/account/delete",
                post(account::delete_account),
            ),
            (
                S::AccountExport,
                "/account/export",
                get(account::export_account),
            ),
            (
                S::RecentAuthConfirm,
                "/recent-auth/confirm",
                post(credentials::confirm_recent_auth),
            ),
        ];
        if self.allow_self_service_identities {
            r.extend([
                (
                    S::IdentitiesBind,
                    "/identities/bind",
                    post(account::bind_identity),
                ),
                (
                    S::IdentitiesUnbind,
                    "/identities/unbind",
                    post(account::unbind_identity),
                ),
                (
                    S::IdentitiesPrimary,
                    "/identities/primary",
                    post(account::set_primary_identity),
                ),
            ]);
        }
        if sess.guest.enabled {
            r.extend([
                (S::Guest, "/guest", post(auth::create_guest)),
                (S::GuestUpgrade, "/guest/upgrade", post(auth::upgrade_guest)),
            ]);
        }
        if policy.credentials.totp.enabled {
            r.extend([
                (S::TotpBegin, "/totp/begin", post(credentials::totp_begin)),
                (
                    S::TotpConfirm,
                    "/totp/confirm",
                    post(credentials::totp_confirm),
                ),
                (
                    S::DisableTotp,
                    "/totp/disable",
                    post(credentials::totp_disable),
                ),
                (
                    S::TotpRecoveryCodes,
                    "/totp/recovery-codes",
                    post(credentials::totp_recovery_codes),
                ),
            ]);
        }
        if policy.credentials.passkey.enabled {
            r.extend([
                (
                    S::PasskeyRegister,
                    "/passkey/register",
                    post(oauth_otp::passkey_register),
                ),
                (
                    S::PasskeyLogin,
                    "/passkey/login",
                    post(oauth_otp::passkey_login),
                ),
            ]);
        }
        if policy.credentials.otp.enabled {
            r.extend([
                (S::OtpSend, "/otp/send", post(oauth_otp::otp_send)),
                (S::OtpVerify, "/otp/verify", post(oauth_otp::otp_verify)),
            ]);
        }
        if policy.credentials.oauth.enabled {
            r.extend([
                (
                    S::OAuthStart,
                    "/oauth/{provider}/start",
                    get(oauth_otp::oauth_start),
                ),
                (
                    S::OAuthCallback,
                    "/oauth/{provider}/callback",
                    post(oauth_otp::oauth_callback),
                ),
            ]);
        }
        if policy.credentials.api_key.enabled {
            r.extend([
                (
                    S::ApiKeys,
                    "/api-keys",
                    get(credentials::list_api_keys).post(credentials::create_api_key),
                ),
                (
                    S::ApiKeyDelete,
                    "/api-keys/{id}",
                    delete(credentials::delete_api_key),
                ),
            ]);
        }
        if policy.credentials.withdrawal_pin.enabled {
            r.extend([
                (S::PinSet, "/pin/set", post(credentials::pin_set)),
                (S::PinVerify, "/pin/verify", post(credentials::pin_verify)),
            ]);
        }
        if self.tenancy.is_some() {
            r.extend([
                (S::TenantsList, "/tenants", get(tenancy::list_tenants)),
                (
                    S::TenantsSwitch,
                    "/tenants/switch",
                    post(tenancy::switch_tenant),
                ),
                (
                    S::TenantInvitations,
                    "/tenants/{id}/invitations",
                    post(tenancy::create_invitation),
                ),
                (
                    S::InvitationsAccept,
                    "/invitations/accept",
                    post(tenancy::accept_invitation),
                ),
            ]);
        }
        r
    }
}
