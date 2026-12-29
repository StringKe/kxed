//! OAuth 回调的验证接口：换码与验签由应用注册的 [`OAuthVerifier`] 完成，登录流程只认它产出的画像。

use super::oauth::ConsumedOAuthState;
use crate::identity::error::IdentityError;
use crate::identity::model::IdentityType;
use kxed_core::auth::BoxFuture;
use std::sync::Arc;

/// 用授权码向提供商换取并验证外部身份。经 `IdentityPlugin::with_oauth_verifier` 注册后，标准路由才挂载 OAuth 登录。
pub trait OAuthVerifier: Send + Sync + 'static {
    /// 通过时用 [`OAuthVerification::verified`] 产出画像；换码、验签任一步不通过都必须返回错误。
    fn verify<'a>(
        &'a self,
        callback: &'a OAuthVerification,
    ) -> BoxFuture<'a, Result<OAuthProviderProfile, IdentityError>>;
}

pub type SharedOAuthVerifier = Arc<dyn OAuthVerifier>;

/// 一次待验证的回调。`code` 与 `state` 来自浏览器，不可信；`authorization` 是发起时存在服务端的上下文。
/// 只有框架在核销 `state` 之后才会构造它。
pub struct OAuthVerification {
    pub code: String,
    pub state: String,
    pub authorization: ConsumedOAuthState,
    identity_type: IdentityType,
}

impl OAuthVerification {
    pub(in crate::identity) fn new(
        code: String,
        state: String,
        authorization: ConsumedOAuthState,
    ) -> Result<Self, IdentityError> {
        let identity_type = identity_type_for_provider(&authorization.provider)?;
        Ok(Self {
            code,
            state,
            authorization,
            identity_type,
        })
    }

    /// 以验证得到的外部主体产出画像。标识类型取自发起时记录的提供商，验证器和请求都改不了。
    pub fn verified(&self, external_sub: impl Into<String>) -> OAuthProviderProfile {
        OAuthProviderProfile::new(self.identity_type.clone(), external_sub.into())
    }
}

/// 已验证的外部身份画像。应用只能在 [`OAuthVerifier`] 里经 [`OAuthVerification::verified`] 得到它。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthProviderProfile {
    pub(in crate::identity) identity_type: IdentityType,
    pub(in crate::identity) external_sub: String,
    pub(in crate::identity) trusted_email: Option<String>,
    pub(in crate::identity) display_name: Option<String>,
}

impl OAuthProviderProfile {
    pub(in crate::identity) fn new(identity_type: IdentityType, external_sub: String) -> Self {
        Self {
            identity_type,
            external_sub,
            trusted_email: None,
            display_name: None,
        }
    }

    /// 附上可用于自动并号的邮箱。只能传提供商已确认归属、且应用信任其确认结果的邮箱：同邮箱的已有账号会被直接登录。
    #[must_use]
    pub fn with_trusted_email(mut self, email: impl Into<String>) -> Self {
        self.trusted_email = Some(email.into());
        self
    }

    #[must_use]
    pub fn with_display_name(mut self, name: impl Into<String>) -> Self {
        self.display_name = Some(name.into());
        self
    }
}

/// 提供商名就是它的标识类型名（`google`、`oidc:<name>` 等）。邮箱、手机号这类本地标识不能当提供商。
pub(super) fn identity_type_for_provider(provider: &str) -> Result<IdentityType, IdentityError> {
    match IdentityType::parse(provider) {
        Some(
            third_party @ (IdentityType::Google
            | IdentityType::Apple
            | IdentityType::Facebook
            | IdentityType::Telegram
            | IdentityType::Oidc(_)
            | IdentityType::External { .. }),
        ) => Ok(third_party),
        Some(
            IdentityType::Phone
            | IdentityType::Email
            | IdentityType::Username
            | IdentityType::EmployeeNo,
        )
        | None => Err(IdentityError::invalid_input(
            "provider",
            "provider is not a third-party identity type",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_third_party_types_can_be_providers() {
        for name in ["google", "apple", "facebook", "telegram", "oidc:okta"] {
            assert_eq!(identity_type_for_provider(name).unwrap().as_db_str(), name);
        }
        for name in ["email", "phone", "username", "employee_no", "okta", ""] {
            assert!(identity_type_for_provider(name).is_err(), "{name}");
        }
    }
}
