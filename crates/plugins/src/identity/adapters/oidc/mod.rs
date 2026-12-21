//! OAuth 2.1 / OIDC Provider 宿主主体适配器：桥接四表统一身份与 [`OAuthSubjectSource`]。

mod auth_session;

use crate::auth::provider::{
    AuthenticatedSubject, ClientAccessDecision, LogoutOutcome, OAuthProviderError,
    OAuthSubjectSource, SubjectClaims, SubjectFuture, SubjectRevocationStatus,
};
use crate::identity::error::IdentityError;
use crate::identity::middleware::{
    authenticate_headers, format_clear_session_cookie, CurrentIdentity,
};
use crate::identity::model::IdentityType;
use crate::identity::service::IdentityHandle;
use crate::identity::tenancy::TenancyService;
use auth_session::{map_identity_to_oauth_err, user_revocation_extra};
use axum::http::header::SET_COOKIE;
use axum::http::{Extensions, HeaderMap, HeaderValue};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

type ClientAccessFn = Arc<dyn Fn(i64, &str) -> bool + Send + Sync>;
type AppRolesFn = Arc<dyn Fn(i64, &str) -> Option<Vec<String>> + Send + Sync>;

/// 面向 [`OAuthSubjectSource`] 的统一身份宿主适配器。
#[derive(Clone)]
pub struct IdentityOidcSubjects {
    pub(super) handle: IdentityHandle,
    pub(super) realm_id: String,
    login_path: String,
    pub(super) auth_guard: Option<String>,
    pub(super) tenancy: Option<TenancyService>,
    client_access: Option<ClientAccessFn>,
    app_roles: Option<AppRolesFn>,
}

/// 与 OAuth Provider 集成约定的类型别名。
pub type IdentityOAuthSubjectSource = IdentityOidcSubjects;

impl IdentityOidcSubjects {
    pub fn new(handle: IdentityHandle, login_path: impl Into<String>) -> Self {
        let realm_id = handle.config().default_realm.clone();
        Self {
            handle,
            realm_id,
            login_path: login_path.into(),
            auth_guard: None,
            tenancy: None,
            client_access: None,
            app_roles: None,
        }
    }

    #[must_use]
    pub fn with_realm(mut self, realm_id: impl Into<String>) -> Self {
        self.realm_id = realm_id.into();
        self
    }

    /// 指定用于解析框架 `SessionPlugin` / `AuthPlugin` 会话的守卫名称；省略时使用当前请求主守卫。
    #[must_use]
    pub fn with_auth_guard(mut self, guard: impl Into<String>) -> Self {
        self.auth_guard = Some(guard.into());
        self
    }

    /// 绑定租户服务以实时核验多租户活性与成员资格（启用 `enable_tenancy_tables` 时也会自动核验）。
    #[must_use]
    pub fn with_tenancy(mut self, tenancy: TenancyService) -> Self {
        self.tenancy = Some(tenancy);
        self
    }

    #[must_use]
    pub fn with_client_access_check(
        mut self,
        check: impl Fn(i64, &str) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.client_access = Some(Arc::new(check));
        self
    }

    #[must_use]
    pub fn with_app_roles_resolver(
        mut self,
        resolver: impl Fn(i64, &str) -> Option<Vec<String>> + Send + Sync + 'static,
    ) -> Self {
        self.app_roles = Some(Arc::new(resolver));
        self
    }

    async fn load_user(
        &self,
        subject: &str,
    ) -> Result<Option<crate::identity::model::User>, OAuthProviderError> {
        let Ok(user_id) = subject.trim().parse::<i64>() else {
            return Ok(None);
        };
        self.handle
            .store()
            .find_user_by_id(user_id)
            .await
            .map_err(map_identity_to_oauth_err)
    }

    /// 校验主体是否有权访问目标 OIDC 客户端。
    pub async fn check_client_access_for_identity(
        &self,
        subject: &str,
        client_id: &str,
    ) -> Result<bool, OAuthProviderError> {
        let Some(user) = self.load_user(subject).await? else {
            return Ok(false);
        };
        if !user.is_operable() || user.realm_id != self.realm_id {
            return Ok(false);
        }
        Ok(self
            .client_access
            .as_ref()
            .is_none_or(|check| check(user.id, client_id)))
    }

    /// 生成面向吊销状态端点的额外扩展声明（接入 `SubjectRevocationStatus.extra`）。
    pub async fn extra_revocation_claims(
        &self,
        subject: &str,
    ) -> Result<Map<String, Value>, OAuthProviderError> {
        let extra = match self.load_user(subject).await? {
            Some(user) => user_revocation_extra(&user).into_iter().collect(),
            None => Map::new(),
        };
        Ok(extra)
    }
}

impl OAuthSubjectSource for IdentityOidcSubjects {
    fn resolve_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
    ) -> SubjectFuture<'a, Option<AuthenticatedSubject>> {
        Box::pin(async move {
            let current = match extensions.get::<CurrentIdentity>().cloned() {
                Some(cur) if cur.user.realm_id == self.realm_id => Some(cur),
                _ => {
                    match authenticate_headers(&self.handle, &self.realm_id, headers, None).await {
                        Ok(Some((cur, _))) => Some(cur),
                        Ok(None) => None,
                        Err(err) if err.is_unavailable() => {
                            return Err(map_identity_to_oauth_err(err));
                        }
                        Err(_) => None,
                    }
                }
            };
            if let Some(current) = current {
                let summary = self
                    .handle
                    .account_summary(current.user.id)
                    .await
                    .map_err(map_identity_to_oauth_err)?;
                let mut auth_sub = AuthenticatedSubject::new(
                    current.user.id.to_string(),
                    current.session.created_at.as_unix_secs(),
                )
                .with_sid(current.session.id.to_string())
                .with_amr(current.session.amr)
                .with_requires_reauth(summary.is_must_rotate_password);
                if let Some(tid) = current.session.tenant_id {
                    auth_sub = auth_sub.with_tenant(tid);
                }
                return Ok(Some(auth_sub));
            }
            self.resolve_framework_session(extensions).await
        })
    }

    fn login_redirect_url(&self, authorize_return_to: &str, force_login: bool) -> String {
        let encoded = percent_encoding::utf8_percent_encode(
            authorize_return_to,
            percent_encoding::NON_ALPHANUMERIC,
        );
        let sep = if self.login_path.contains('?') {
            '&'
        } else {
            '?'
        };
        let tail = if force_login { "&prompt=login" } else { "" };
        format!("{}{sep}return_to={encoded}{tail}", self.login_path)
    }

    fn load_subject_claims<'a>(
        &'a self,
        subject: &'a str,
        scopes: &'a [String],
        client_id: &'a str,
    ) -> SubjectFuture<'a, Option<SubjectClaims>> {
        Box::pin(async move {
            let Ok(user_id) = subject.trim().parse::<i64>() else {
                return Ok(None);
            };
            let summary = match self.handle.account_summary(user_id).await {
                Ok(s) => s,
                Err(IdentityError::NotFound(_)) => return Ok(None),
                Err(err) => return Err(map_identity_to_oauth_err(err)),
            };
            if !summary.user.is_operable() || summary.user.realm_id != self.realm_id {
                return Ok(None);
            }
            if self
                .client_access
                .as_ref()
                .is_some_and(|c| !c(user_id, client_id))
            {
                return Ok(None);
            }
            let mut claims = SubjectClaims::new(summary.user.id.to_string());
            claims.updated_at = Some(summary.user.updated_at.as_unix_secs());
            for row in &summary.identities {
                match row.identity_type {
                    IdentityType::Username if claims.preferred_username.is_none() => {
                        claims.preferred_username = row.identifier_raw.clone();
                    }
                    IdentityType::Email if claims.email.is_none() => {
                        claims.email = row.identifier_raw.clone();
                        claims.email_verified = Some(row.verified_at.is_some());
                    }
                    IdentityType::Phone if claims.phone_number.is_none() => {
                        claims.phone_number = row.identifier_raw.clone();
                        claims.phone_number_verified = Some(row.verified_at.is_some());
                    }
                    _ => {}
                }
            }
            claims
                .extra
                .insert("public_id".into(), Value::String(summary.user.public_id));
            claims.extra.insert(
                "kind".into(),
                Value::String(summary.user.kind.as_str().into()),
            );
            if let Some(loc) = summary.user.preferred_locale {
                claims.extra.insert("locale".into(), Value::String(loc));
            }
            if let Some(tz) = summary.user.timezone {
                claims.extra.insert("zoneinfo".into(), Value::String(tz));
            }
            if let Some(roles) = self.app_roles.as_ref().and_then(|f| f(user_id, client_id)) {
                claims.extra.insert(
                    "app_roles".into(),
                    Value::Array(roles.into_iter().map(Value::String).collect()),
                );
            }
            Ok(Some(claims.filtered_by_scopes(scopes)))
        })
    }

    fn check_client_access<'a>(
        &'a self,
        subject: &'a AuthenticatedSubject,
        client_id: &'a str,
        _scopes: &'a [String],
    ) -> SubjectFuture<'a, ClientAccessDecision> {
        Box::pin(async move {
            let allowed = self
                .check_client_access_for_identity(&subject.subject, client_id)
                .await?;
            Ok(if allowed {
                ClientAccessDecision::Allow
            } else {
                ClientAccessDecision::deny_redirect(
                    "subject is not permitted to access this client",
                )
            })
        })
    }

    fn load_revocation_statuses<'a>(
        &'a self,
        subjects: &'a [String],
        client_id: &'a str,
        _allowed_scopes: &'a [String],
    ) -> SubjectFuture<'a, BTreeMap<String, SubjectRevocationStatus>> {
        Box::pin(async move {
            let mut out = BTreeMap::new();
            for sub in subjects {
                let status = match self.load_user(sub).await? {
                    Some(u) => {
                        let active = u.is_operable() && u.realm_id == self.realm_id;
                        SubjectRevocationStatus {
                            active,
                            sso_revoked_before: u.revoked_before_at.map(|t| t.as_unix_secs()),
                            app_roles: active
                                .then(|| self.app_roles.as_ref().and_then(|f| f(u.id, client_id)))
                                .flatten(),
                            extra: user_revocation_extra(&u),
                        }
                    }
                    None => SubjectRevocationStatus::default(),
                };
                out.insert(sub.clone(), status);
            }
            Ok(out)
        })
    }

    fn end_local_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> SubjectFuture<'a, LogoutOutcome> {
        Box::pin(async move {
            let uid = subject.trim().parse::<i64>().ok();
            if let (Some(u), Some(s)) = (uid, sid.and_then(|raw| raw.trim().parse::<i64>().ok())) {
                let _ = self.handle.logout_session(s, u, &self.realm_id).await;
            } else if let Some(cur) = extensions.get::<CurrentIdentity>() {
                let _ = self
                    .handle
                    .logout_session(cur.session.id, cur.user.id, &self.realm_id)
                    .await;
            } else if let Ok(Some((cur, _))) =
                authenticate_headers(&self.handle, &self.realm_id, headers, None).await
            {
                let _ = self
                    .handle
                    .logout_session(cur.session.id, cur.user.id, &self.realm_id)
                    .await;
            }
            self.end_framework_session(extensions, subject, sid).await;
            let cookie_policy = self
                .handle
                .session_policy_for_realm(&self.realm_id)
                .web
                .cookie;
            let clear = format_clear_session_cookie(&cookie_policy, &self.realm_id);
            let mut outcome = LogoutOutcome::default();
            if let Ok(val) = HeaderValue::from_str(&clear) {
                outcome.response_headers.push((SET_COOKIE, val));
            }
            Ok(outcome)
        })
    }
}
