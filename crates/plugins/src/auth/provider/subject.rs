use super::OAuthProviderError;
use kxed_core::http::{Extensions, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

/// 宿主异步回调返回类型别名（避免泄漏具体 Future 类型）。
pub type SubjectFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, OAuthProviderError>> + Send + 'a>>;

/// 从当前宿主浏览器会话识别出的已认证主体。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticatedSubject {
    pub subject: String,
    pub auth_time: i64,
    pub sid: Option<String>,
    pub acr: Option<String>,
    pub amr: Vec<String>,
    pub tenant: Option<String>,
    pub requires_reauth: bool,
    /// 本次请求是否刚完成宿主登录页的显式重新认证（一次性消费标记，用于闭合 `prompt=login` 与 `max_age=0` 回跳）。
    #[serde(default)]
    pub reauthenticated: bool,
}

impl AuthenticatedSubject {
    /// 构造已认证主体（最小必填字段：`subject` 与登录时间戳 `auth_time`）。
    pub fn new(subject: impl Into<String>, auth_time: i64) -> Self {
        Self {
            subject: subject.into(),
            auth_time,
            sid: None,
            acr: None,
            amr: Vec::new(),
            tenant: None,
            requires_reauth: false,
            reauthenticated: false,
        }
    }

    value_builders! {
        /// 绑定宿主会话 ID（用于精准单会话 Back-Channel Logout）。
        #[must_use]
        with_sid(sid: impl Into<String>) => sid = Some(sid.into());
        /// 设置 OIDC `acr`（Authentication Context Class Reference）。
        #[must_use]
        with_acr(acr: impl Into<String>) => acr = Some(acr.into());
        /// 设置 OIDC `amr`（Authentication Methods References，如 `["pwd", "mfa"]`）。
        #[must_use]
        with_amr(amr: Vec<String>) => amr = amr;
        /// 绑定租户标识（将作为 `tid` 声明签入令牌）。
        #[must_use]
        with_tenant(tenant: impl Into<String>) => tenant = Some(tenant.into());
        /// 标记当前账户处于强制改密或未完成必选 MFA 等须重认证状态。
        #[must_use]
        with_requires_reauth(requires_reauth: bool) => requires_reauth = requires_reauth;
        /// 标记本次授权请求刚经登录页完成显式重新认证（一次性满足当前 `prompt=login` 或 `max_age=0`）。
        #[must_use]
        with_reauthenticated(reauthenticated: bool) => reauthenticated = reauthenticated;
    }
}

/// OIDC 标准与扩展用户声明（由宿主按实时账户状态与授予 scope 生成）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectClaims {
    pub sub: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email_verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_number_verified: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl SubjectClaims {
    /// 以稳定唯一主键 `sub` 构造声明集。
    pub fn new(sub: impl Into<String>) -> Self {
        Self {
            sub: sub.into(),
            ..Self::default()
        }
    }

    /// 按已授予的 OIDC scope 裁剪标准声明（`sub` 始终保留，`extra` 保留由宿主决定）。
    pub fn filtered_by_scopes(&self, scopes: &[String]) -> Self {
        let has_profile = scopes.iter().any(|s| s == "profile");
        let has_email = scopes.iter().any(|s| s == "email");
        let has_phone = scopes.iter().any(|s| s == "phone");
        Self {
            sub: self.sub.clone(),
            name: has_profile.then(|| self.name.clone()).flatten(),
            preferred_username: has_profile
                .then(|| self.preferred_username.clone())
                .flatten(),
            picture: has_profile.then(|| self.picture.clone()).flatten(),
            updated_at: has_profile.then_some(self.updated_at).flatten(),
            email: has_email.then(|| self.email.clone()).flatten(),
            email_verified: has_email.then_some(self.email_verified).flatten(),
            phone_number: has_phone.then(|| self.phone_number.clone()).flatten(),
            phone_number_verified: has_phone.then_some(self.phone_number_verified).flatten(),
            extra: self.extra.clone(),
        }
    }

    /// 按客户端允许的 claims 白名单裁剪声明；白名单为空时原样返回，`sub` 始终保留。
    pub fn filtered_by_allowed_claims(&self, allowed_claims: &[String]) -> Self {
        if allowed_claims.is_empty() {
            return self.clone();
        }
        let allow = |name: &str| allowed_claims.iter().any(|c| c == name);
        let mut extra = Map::new();
        for (k, v) in &self.extra {
            if allow(k) {
                extra.insert(k.clone(), v.clone());
            }
        }
        Self {
            sub: self.sub.clone(),
            name: allow("name").then(|| self.name.clone()).flatten(),
            preferred_username: allow("preferred_username")
                .then(|| self.preferred_username.clone())
                .flatten(),
            email: allow("email").then(|| self.email.clone()).flatten(),
            email_verified: allow("email_verified")
                .then_some(self.email_verified)
                .flatten(),
            phone_number: allow("phone_number")
                .then(|| self.phone_number.clone())
                .flatten(),
            phone_number_verified: allow("phone_number_verified")
                .then_some(self.phone_number_verified)
                .flatten(),
            picture: allow("picture").then(|| self.picture.clone()).flatten(),
            updated_at: allow("updated_at").then_some(self.updated_at).flatten(),
            extra,
        }
    }
}

/// 授权前主体对目标客户端的准入决策。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientAccessDecision {
    /// 允许继续授权流程。
    Allow,
    /// 拒绝该主体访问目标客户端；`direct_error = true` 时直接在 OP 页展示错误而不重定向回客户端。
    Deny {
        description: String,
        direct_error: bool,
    },
}

impl ClientAccessDecision {
    /// 构造拒绝访问决策，并重定向回客户端（带 `error=access_denied`）。
    pub fn deny_redirect(description: impl Into<String>) -> Self {
        Self::Deny {
            description: description.into(),
            direct_error: false,
        }
    }

    /// 构造拒绝访问决策，并直接在 OP 侧展示错误页。
    pub fn deny_direct(description: impl Into<String>) -> Self {
        Self::Deny {
            description: description.into(),
            direct_error: true,
        }
    }
}

/// 主体吊销状态条目（供 Back-Channel 兜底端点批量返回）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubjectRevocationStatus {
    /// 主体当前是否处于活跃状态（停用、锁定、离职或不存在时为 `false`）。
    pub active: bool,
    /// 会话撤销水位（Unix 秒）；客户端早于等于该时刻建立的会话须立即失效。
    pub sso_revoked_before: Option<i64>,
    /// 可选：该主体面向当前客户端的实时应用角色（仅当客户端允许角色声明时填充）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_roles: Option<Vec<String>>,
    /// 宿主按需扩展的额外声明字段（序列化时展平到顶层对象，空时不输出）。
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

/// 宿主本地登出结果（可返回 `Set-Cookie` 等响应头以清理浏览器会话）。
#[derive(Clone, Debug, Default)]
pub struct LogoutOutcome {
    pub response_headers: Vec<(HeaderName, HeaderValue)>,
}

/// 可插拔宿主用户与会话来源接口：解耦 OAuth/OIDC 协议层与应用自身的账号表及会话体系。
pub trait OAuthSubjectSource: Send + Sync + 'static {
    /// 解析当前浏览器请求的已登录主体；未登录返回 `Ok(None)`。
    fn resolve_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
    ) -> SubjectFuture<'a, Option<AuthenticatedSubject>>;

    /// 生成未登录或需重认证时跳转宿主登录页的地址（`authorize_return_to` 为完整授权回跳路径）。
    fn login_redirect_url(&self, authorize_return_to: &str, force_login: bool) -> String;

    /// 实时查询主体是否仍处于活跃状态并返回对应声明；账户已停用或不存在时返回 `Ok(None)`。
    fn load_subject_claims<'a>(
        &'a self,
        subject: &'a str,
        scopes: &'a [String],
        client_id: &'a str,
    ) -> SubjectFuture<'a, Option<SubjectClaims>>;

    /// 校验已认证主体是否有权访问目标客户端（覆盖 `/authorize`、`/consent` 与 `/device` 批准三条入口）。
    /// 默认放行；宿主可覆写以按应用角色、部门或客户端白名单拦截未授权主体。
    fn check_client_access<'a>(
        &'a self,
        _subject: &'a AuthenticatedSubject,
        _client_id: &'a str,
        _scopes: &'a [String],
    ) -> SubjectFuture<'a, ClientAccessDecision> {
        Box::pin(async { Ok(ClientAccessDecision::Allow) })
    }

    /// 批量查询主体的活跃状态、撤销水位与可选应用角色（供 Back-Channel 兜底状态端点调用）。
    /// 默认按 `load_subject_claims` 逐条回落检查是否活跃；宿主可覆写以提供单次批量查询与水位/角色。
    fn load_revocation_statuses<'a>(
        &'a self,
        subjects: &'a [String],
        client_id: &'a str,
        allowed_scopes: &'a [String],
    ) -> SubjectFuture<'a, BTreeMap<String, SubjectRevocationStatus>> {
        Box::pin(async move {
            let mut statuses = BTreeMap::new();
            for subject in subjects {
                let claims = self
                    .load_subject_claims(subject, allowed_scopes, client_id)
                    .await?;
                statuses.insert(
                    subject.clone(),
                    SubjectRevocationStatus {
                        active: claims.is_some(),
                        sso_revoked_before: None,
                        app_roles: None,
                        extra: BTreeMap::new(),
                    },
                );
            }
            Ok(statuses)
        })
    }

    /// 在 RP-Initiated Logout 时终止宿主本地会话并返回待附带的响应头。
    fn end_local_session<'a>(
        &'a self,
        headers: &'a HeaderMap,
        extensions: &'a Extensions,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> SubjectFuture<'a, LogoutOutcome>;
}
