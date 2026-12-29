//! 基于 [`OAuthClient`] 的默认 [`OAuthVerifier`]：授权码换令牌，再验 ID Token，没有 ID Token 时取 UserInfo。

use super::oauth_verifier::{OAuthProviderProfile, OAuthVerification, OAuthVerifier};
use crate::auth::{
    OAuthClient, OAuthError, OAuthIdentityProfile, OAuthPendingState, OAuthProviderConfig,
};
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use kxed_core::ExposeSecret;
use kxed_core::auth::BoxFuture;
use std::collections::HashMap;

/// `state` 的有效期在核销时已经查过，这里只够完成一次换码。
const EXCHANGE_WINDOW_SECS: i64 = 60;

struct RegisteredProvider {
    config: OAuthProviderConfig,
    is_email_trusted: bool,
}

/// 默认 OAuth 验证器。每个提供商登记一次，`OAuthProviderConfig::provider` 要与路由里的提供商名一致，例如 `google`、`oidc:okta`。
pub struct OAuthClientVerifier {
    client: OAuthClient,
    providers: HashMap<String, RegisteredProvider>,
}

impl OAuthClientVerifier {
    pub fn new(client: OAuthClient) -> Self {
        Self {
            client,
            providers: HashMap::new(),
        }
    }

    /// 登记提供商。它返回的邮箱不参与自动并号。
    #[must_use]
    pub fn with_provider(self, config: OAuthProviderConfig) -> Self {
        self.register(config, false)
    }

    /// 登记提供商，并信任它确认过的邮箱：`email_verified` 为真时可自动并到同邮箱账号。
    /// 只用于不会让用户自填邮箱并标成已验证的提供商。
    #[must_use]
    pub fn with_email_trusted_provider(self, config: OAuthProviderConfig) -> Self {
        self.register(config, true)
    }

    fn register(mut self, config: OAuthProviderConfig, is_email_trusted: bool) -> Self {
        self.providers.insert(
            config.provider.clone(),
            RegisteredProvider {
                config,
                is_email_trusted,
            },
        );
        self
    }

    async fn fetch_identity(
        &self,
        config: &OAuthProviderConfig,
        callback: &OAuthVerification,
    ) -> Result<OAuthIdentityProfile, OAuthError> {
        let authorization = &callback.authorization;
        // 没有 issuer 的纯 OAuth2 提供商无从做 Discovery，端点以配置为准。
        let provider = if config.issuer.is_some() {
            self.client.resolve_provider(config).await?
        } else {
            config.clone()
        };
        let redirect_uri = authorization
            .redirect_uri
            .as_deref()
            .or(provider.redirect_uri.as_deref())
            .ok_or_else(|| OAuthError::invalid_config("redirect_uri is required"))?;
        let now = UtcTimestamp::now().as_unix_secs();
        let pending = OAuthPendingState {
            provider: provider.provider.clone(),
            state: callback.state.clone(),
            nonce: Some(authorization.nonce.clone()),
            code_verifier: provider
                .use_pkce
                .then(|| authorization.code_verifier.clone()),
            redirect_uri: self.client.validate_redirect_uri(&provider, redirect_uri)?,
            created_at: now,
            expires_at: now + EXCHANGE_WINDOW_SECS,
        };
        let tokens = self
            .client
            .exchange_code(&provider, &callback.code, &callback.state, pending)
            .await?;
        if provider.issuer.is_some()
            && let Some(id_token) = &tokens.id_token
        {
            let claims = self
                .client
                .verify_id_token(
                    &provider,
                    id_token.expose_secret(),
                    Some(&authorization.nonce),
                )
                .await?;
            return Ok(claims.into_identity_profile(provider.provider));
        }
        let info = self
            .client
            .fetch_userinfo(&provider, &tokens.access_token)
            .await?;
        Ok(info.into_identity_profile(provider.provider))
    }
}

impl OAuthVerifier for OAuthClientVerifier {
    fn verify<'a>(
        &'a self,
        callback: &'a OAuthVerification,
    ) -> BoxFuture<'a, Result<OAuthProviderProfile, IdentityError>> {
        Box::pin(async move {
            let name = &callback.authorization.provider;
            let provider = self
                .providers
                .get(name)
                .ok_or_else(|| IdentityError::FeatureDisabled(name.clone()))?;
            let identity = self
                .fetch_identity(&provider.config, callback)
                .await
                .map_err(|err| reject(name, err))?;
            let mut profile = callback.verified(identity.external_sub);
            if provider.is_email_trusted
                && identity.email_verified
                && let Some(email) = identity.email
            {
                profile = profile.with_trusted_email(email);
            }
            if let Some(display_name) = identity.display_name {
                profile = profile.with_display_name(display_name);
            }
            Ok(profile)
        })
    }
}

fn reject(provider: &str, err: OAuthError) -> IdentityError {
    tracing::warn!(error = %err, provider, "OAuth callback verification failed");
    match err {
        OAuthError::InvalidConfig { reason } => IdentityError::Configuration(reason),
        OAuthError::Http(_)
        | OAuthError::JwksRateLimited
        | OAuthError::EntropyUnavailable
        | OAuthError::StorageUnavailable { .. } => {
            IdentityError::unavailable("identity provider is unavailable")
        }
        _ => IdentityError::Unauthenticated("oauth verification failed".to_owned()),
    }
}
