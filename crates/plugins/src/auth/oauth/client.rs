use super::oidc::{self, DiscoveryCache};
use super::pkce::{
    now_unix_secs, pkce_s256_challenge, random_urlsafe_token, validate_pending_state,
};
use super::userinfo;
use super::{
    JwksCache, OAuthAuthorizationOptions, OAuthAuthorizationStart, OAuthClientConfig, OAuthError,
    OAuthPendingState, OAuthProviderConfig, OAuthTokenResponse, OAuthUserInfo, OidcClaims,
    OidcDiscoveryDocument,
};
use crate::http_client::HttpClient;
use kxed_core::{ExposeSecret, SecretString};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

const MAX_STATE_LIFETIME: Duration = Duration::from_secs(24 * 3600);
const RESERVED_AUTH_QUERY_KEYS: &[&str] = &[
    "response_type",
    "client_id",
    "redirect_uri",
    "scope",
    "state",
    "nonce",
    "code_challenge",
    "code_challenge_method",
];

/// OAuth2 / OIDC 协议客户端：依托 [`HttpClient`] 完成授权跳转构建、PKCE 令牌交换、OIDC Discovery、JWKS 缓存验签与 UserInfo 拉取。
#[derive(Clone)]
pub struct OAuthClient {
    http: HttpClient,
    config: OAuthClientConfig,
    jwks: Arc<JwksCache>,
    discovery: Arc<DiscoveryCache>,
}

#[derive(Deserialize)]
struct RawTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct RawProviderError {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

impl OAuthClient {
    /// 使用默认运行期配置创建 [`OAuthClient`]。
    pub fn new(http: HttpClient) -> Self {
        Self::with_config(http, OAuthClientConfig::default())
    }

    /// 使用自定义缓存 TTL、限频窗口与时钟偏移配置创建 [`OAuthClient`]。
    /// 默认自动对底层 [`HttpClient`] 启用 `only_public_targets()` 防 SSRF，除非显式设置 `config.allow_private_targets = true`。
    pub fn with_config(http: HttpClient, config: OAuthClientConfig) -> Self {
        let http = if config.allow_private_targets {
            http
        } else {
            http.only_public_targets()
        };
        let jwks = Arc::new(
            JwksCache::new(config.jwks_ttl, config.jwks_min_refresh_interval)
                .with_allow_insecure_http(config.allow_insecure_http),
        );
        let discovery = Arc::new(DiscoveryCache::new(
            config.discovery_ttl,
            config.allow_insecure_http,
        ));
        Self {
            http,
            config,
            jwks,
            discovery,
        }
    }

    /// 访问底层共享的 [`JwksCache`]，供运行期主动失效或跨实例复用。
    pub fn jwks_cache(&self) -> &Arc<JwksCache> {
        &self.jwks
    }

    /// 拉取并缓存 OIDC Discovery 文档，同时校验文档 `issuer` 与请求目标一致。
    pub async fn discover(&self, issuer: &str) -> Result<OidcDiscoveryDocument, OAuthError> {
        self.discovery.discover(&self.http, issuer).await
    }

    /// 当提供商仅配置了 `issuer` 而省略部分端点时，通过 Discovery 自动补齐缺失端点并返回完整副本。
    pub async fn resolve_provider(
        &self,
        provider: &OAuthProviderConfig,
    ) -> Result<OAuthProviderConfig, OAuthError> {
        provider.check_provider_identity()?;
        let mut resolved = provider.clone();
        let needs_discovery = resolved.authorize_url.is_none()
            || resolved.token_url.is_none()
            || resolved.jwks_uri.is_none();
        if !needs_discovery {
            return Ok(resolved);
        }
        let issuer = resolved
            .issuer
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                OAuthError::invalid_config(
                    "issuer is required to auto-discover missing OAuth/OIDC endpoints",
                )
            })?;
        let document = self.discover(issuer).await?;
        if resolved.authorize_url.is_none() {
            resolved.authorize_url = document.authorization_endpoint;
        }
        if resolved.token_url.is_none() {
            resolved.token_url = document.token_endpoint;
        }
        if resolved.userinfo_url.is_none() {
            resolved.userinfo_url = document.userinfo_endpoint;
        }
        if resolved.jwks_uri.is_none() {
            resolved.jwks_uri = Some(document.jwks_uri);
        }
        Ok(resolved)
    }

    /// 发起授权码流：使用系统 CSPRNG 生成 `state`、可选 `nonce` 与 PKCE S256 `code_verifier`，返回授权跳转 URL 与须单次暂存的 [`OAuthPendingState`]。
    pub fn begin_authorization(
        &self,
        provider: &OAuthProviderConfig,
        options: OAuthAuthorizationOptions,
    ) -> Result<OAuthAuthorizationStart, OAuthError> {
        provider.check_provider_identity()?;
        let mut authorize_url = provider.require_http_url(
            "authorize_url",
            provider.authorize_url.as_deref(),
            self.config.allow_insecure_http,
        )?;
        let redirect_uri = provider
            .require_http_url(
                "redirect_uri",
                provider.redirect_uri.as_deref(),
                self.config.allow_insecure_http,
            )?
            .to_string();
        let lifetime = options.state_lifetime.unwrap_or(self.config.state_lifetime);
        if lifetime.is_zero() || lifetime > MAX_STATE_LIFETIME {
            return Err(OAuthError::invalid_input(
                "state_lifetime must be between 1 second and 24 hours",
            ));
        }
        let scopes = options.scopes.as_deref().unwrap_or(&provider.scopes);
        let scope_text = scopes
            .iter()
            .map(|scope| scope.trim())
            .filter(|scope| !scope.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let include_nonce = options
            .include_nonce
            .unwrap_or_else(|| scopes.iter().any(|scope| scope.trim() == "openid"));
        let state = random_urlsafe_token()?;
        let nonce = if include_nonce {
            Some(random_urlsafe_token()?)
        } else {
            None
        };
        let code_verifier = if provider.use_pkce {
            Some(random_urlsafe_token()?)
        } else {
            None
        };
        for (key, _) in &options.extra_query {
            if RESERVED_AUTH_QUERY_KEYS
                .iter()
                .any(|reserved| reserved.eq_ignore_ascii_case(key))
            {
                return Err(OAuthError::invalid_input(format!(
                    "extra_query must not override reserved parameter `{key}`"
                )));
            }
        }
        {
            let mut query = authorize_url.query_pairs_mut();
            query.append_pair("response_type", "code");
            query.append_pair("client_id", &provider.client_id);
            query.append_pair("redirect_uri", &redirect_uri);
            query.append_pair("state", &state);
            if !scope_text.is_empty() {
                query.append_pair("scope", &scope_text);
            }
            if let Some(nonce) = &nonce {
                query.append_pair("nonce", nonce);
            }
            if let Some(verifier) = &code_verifier {
                let challenge = pkce_s256_challenge(verifier);
                query.append_pair("code_challenge", &challenge);
                query.append_pair("code_challenge_method", "S256");
            }
            for (key, value) in &options.extra_query {
                query.append_pair(key, value);
            }
        }
        let created_at = now_unix_secs()?;
        let expires_at = created_at.saturating_add(lifetime.as_secs() as i64);
        Ok(OAuthAuthorizationStart {
            authorization_url: authorize_url.into(),
            pending: OAuthPendingState {
                provider: provider.provider.clone(),
                state,
                nonce,
                code_verifier,
                redirect_uri,
                created_at,
                expires_at,
            },
        })
    }

    /// 消费单次暂存态，常量时间校验 `state` 与有效期后向 `token_url` 发起授权码换令牌请求（自动附带 PKCE `code_verifier`）。
    pub async fn exchange_code(
        &self,
        provider: &OAuthProviderConfig,
        code: &str,
        returned_state: &str,
        pending: OAuthPendingState,
    ) -> Result<OAuthTokenResponse, OAuthError> {
        provider.check_provider_identity()?;
        if code.trim().is_empty() {
            return Err(OAuthError::invalid_input(
                "authorization code must not be empty",
            ));
        }
        let token_url = provider.require_http_url(
            "token_url",
            provider.token_url.as_deref(),
            self.config.allow_insecure_http,
        )?;
        let now_unix = now_unix_secs()?;
        validate_pending_state(&provider.provider, returned_state, &pending, now_unix)?;
        // 使用发起阶段锁定的 redirect_uri，防止回调参数篡改导致授权码重定向泄露。
        let mut form = form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code");
        form.append_pair("code", code);
        form.append_pair("redirect_uri", &pending.redirect_uri);
        form.append_pair("client_id", &provider.client_id);
        if let Some(secret) = &provider.client_secret {
            form.append_pair("client_secret", secret.expose_secret());
        }
        if let Some(verifier) = &pending.code_verifier {
            form.append_pair("code_verifier", verifier);
        }
        let response = self
            .http
            .post(token_url.as_str())
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json")
            .body(form.finish())
            .send()
            .await?;
        let response = if response.is_success() {
            response
        } else {
            if let Ok(provider_error) = response.json::<RawProviderError>() {
                return Err(OAuthError::ProviderError {
                    error: provider_error.error,
                    description: provider_error.error_description,
                });
            }
            response.require_success()?
        };
        let parsed: RawTokenResponse = response.json()?;
        if let Some(error) = parsed.error {
            return Err(OAuthError::ProviderError {
                error,
                description: parsed.error_description,
            });
        }
        let access_token = parsed
            .access_token
            .filter(|token| !token.is_empty())
            .ok_or_else(|| OAuthError::invalid_token("token response missing access_token"))?;
        Ok(OAuthTokenResponse {
            access_token: SecretString::from(access_token),
            token_type: parsed.token_type.unwrap_or_else(|| "Bearer".to_owned()),
            expires_in: parsed.expires_in,
            refresh_token: parsed
                .refresh_token
                .filter(|token| !token.is_empty())
                .map(SecretString::from),
            id_token: parsed
                .id_token
                .filter(|token| !token.is_empty())
                .map(SecretString::from),
            scope: parsed.scope.filter(|scope| !scope.is_empty()),
        })
    }

    /// 校验 OIDC ID Token 签名与标准声明（`iss`、`aud`、`azp`、`exp`、`nbf`、`nonce`），可直接复用于 Web OIDC 回调与 Android/iOS 原生 Google Sign-In ID Token 直换登录。
    pub async fn verify_id_token(
        &self,
        provider: &OAuthProviderConfig,
        id_token: &str,
        expected_nonce: Option<&str>,
    ) -> Result<OidcClaims, OAuthError> {
        oidc::verify_id_token(
            &self.http,
            &self.jwks,
            &self.discovery,
            provider,
            id_token,
            expected_nonce,
            self.config.clock_skew,
            self.config.allow_insecure_http,
        )
        .await
    }

    /// 对仅返回 `access_token` 的纯 OAuth2 提供商调用 `userinfo_url` 拉取用户画像。
    pub async fn fetch_userinfo(
        &self,
        provider: &OAuthProviderConfig,
        access_token: &SecretString,
    ) -> Result<OAuthUserInfo, OAuthError> {
        userinfo::fetch_userinfo(
            &self.http,
            provider,
            access_token,
            self.config.allow_insecure_http,
        )
        .await
    }
}
