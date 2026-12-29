//! OAuth / OIDC / Telegram 因子：PKCE S256、一次性 state CAS、Login CSRF 浏览器 Cookie 绑定与防抢号判定。

#[cfg(feature = "auth-oauth")]
use super::oauth_verifier::OAuthProviderProfile;
use super::oauth_verifier::identity_type_for_provider;
use crate::identity::compat::{
    UtcTimestamp, generate_opaque_token, hash_token, is_constant_time_str_eq,
};
use crate::identity::config::OAuthRuleConfig;
use crate::identity::error::IdentityError;
#[cfg(feature = "auth-oauth")]
use crate::identity::model::IdentityType;
use kxed_core::ExposeSecret;
#[cfg(feature = "auth-oauth")]
use kxed_core::SecretString;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// OAuth 发起登录时写入浏览器的 HttpOnly 一次性 Login CSRF Cookie 载荷。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthLoginCsrfCookie {
    pub name: String,
    pub value: String,
    pub max_age_secs: u64,
}

/// 发起外部 OAuth 授权的结果（含 `state`、`pkce_challenge` 与浏览器绑定的 CSRF Cookie）。
#[derive(Clone, Debug)]
pub struct OAuthStartOutput {
    pub provider: String,
    pub state: String,
    pub nonce: String,
    pub code_challenge: String,
    pub csrf_cookie: OAuthLoginCsrfCookie,
    pub expires_at: UtcTimestamp,
}

/// 提供商跳回时带来的原始参数，外加浏览器 Cookie 里的 Login CSRF 值。身份由 `OAuthVerifier` 用 `code` 换取。
#[derive(Clone, Debug)]
pub struct OAuthCallbackInput {
    pub code: String,
    pub state: String,
    pub csrf_cookie_value: Option<String>,
}

/// Telegram Login Widget 或 Mini App `initData` 验签输入。
#[cfg(feature = "auth-oauth")]
#[derive(Clone, Debug)]
pub enum TelegramVerifyInput {
    LoginWidget {
        bot_token: SecretString,
        payload: crate::auth::TelegramLoginPayload,
    },
    MiniApp {
        bot_token: SecretString,
        init_data: String,
    },
}

#[derive(Clone)]
struct PendingOAuthState {
    provider: String,
    realm_id: String,
    scope_override: Option<String>,
    nonce: String,
    code_verifier: String,
    csrf_hash: String,
    redirect_uri: Option<String>,
    expires_at: UtcTimestamp,
}

/// 已消费的 OAuth 状态上下文（原子 CAS 后返回，不会二次消费）。
#[derive(Clone, Debug)]
pub struct ConsumedOAuthState {
    pub provider: String,
    pub realm_id: String,
    pub scope_override: Option<String>,
    pub nonce: String,
    pub code_verifier: String,
    pub redirect_uri: Option<String>,
}

/// OAuth / OIDC / Telegram 因子核心实现：管理一次性 state CAS 与浏览器 Login CSRF 绑定。
#[derive(Clone)]
pub struct OAuthFactor {
    config: OAuthRuleConfig,
    states: Arc<Mutex<HashMap<String, PendingOAuthState>>>,
}

impl OAuthFactor {
    pub fn new(config: OAuthRuleConfig) -> Self {
        Self {
            config,
            states: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn config(&self) -> &OAuthRuleConfig {
        &self.config
    }

    /// 生成一次性 `state`、`nonce`、PKCE S256 挑战与绑定的 HttpOnly Login CSRF Cookie。
    pub fn begin_authorization(
        &self,
        provider: &str,
        realm_id: &str,
        scope_override: Option<String>,
        redirect_uri: Option<String>,
    ) -> Result<OAuthStartOutput, IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("oauth".to_owned()));
        }
        identity_type_for_provider(provider)?;
        let (state_secret, state_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let (nonce_secret, _) = generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let (verifier_secret, _) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let (csrf_secret, csrf_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;

        let verifier = verifier_secret.expose_secret().to_owned();
        let code_challenge = pkce_s256(&verifier);
        let now = UtcTimestamp::now();
        let expires_at = now.checked_add(Duration::from_secs(self.config.state_ttl_secs));

        let mut guard = self.states.lock();
        guard.retain(|_, v| v.expires_at > now);
        guard.insert(
            state_hash,
            PendingOAuthState {
                provider: provider.to_owned(),
                realm_id: realm_id.to_owned(),
                scope_override,
                nonce: nonce_secret.expose_secret().to_owned(),
                code_verifier: verifier,
                csrf_hash,
                redirect_uri,
                expires_at,
            },
        );
        Ok(OAuthStartOutput {
            provider: provider.to_owned(),
            state: state_secret.expose_secret().to_owned(),
            nonce: nonce_secret.expose_secret().to_owned(),
            code_challenge,
            csrf_cookie: OAuthLoginCsrfCookie {
                name: format!("kxed_oauth_csrf_{realm_id}"),
                value: csrf_secret.expose_secret().to_owned(),
                max_age_secs: self.config.state_ttl_secs,
            },
            expires_at,
        })
    }

    /// 原子消费 `state` 并强制核对浏览器 Login CSRF Cookie，防重放与 Login CSRF 绑号攻击。
    pub fn consume_state(
        &self,
        expected_provider: &str,
        state: &str,
        csrf_cookie_value: Option<&str>,
    ) -> Result<ConsumedOAuthState, IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("oauth".to_owned()));
        }
        let state_hash = hash_token(state.trim());
        let now = UtcTimestamp::now();
        // 先核对 CSRF 与 provider 再或同时一次性原子移除，任何重放或篡改均 401。
        let entry = {
            let mut guard = self.states.lock();
            guard.remove(&state_hash)
        };
        let Some(pending) = entry else {
            return Err(IdentityError::InvalidChallenge);
        };
        if now >= pending.expires_at || pending.provider != expected_provider {
            return Err(IdentityError::InvalidChallenge);
        }
        if self.config.enforce_login_csrf_cookie {
            let Some(raw_csrf) = csrf_cookie_value.map(str::trim).filter(|s| !s.is_empty()) else {
                return Err(IdentityError::Unauthenticated(
                    "missing oauth login csrf cookie".to_owned(),
                ));
            };
            let provided_hash = hash_token(raw_csrf);
            if !is_constant_time_str_eq(&pending.csrf_hash, &provided_hash) {
                return Err(IdentityError::Unauthenticated(
                    "oauth login csrf cookie mismatch".to_owned(),
                ));
            }
        }
        Ok(ConsumedOAuthState {
            provider: pending.provider,
            realm_id: pending.realm_id,
            scope_override: pending.scope_override,
            nonce: pending.nonce,
            code_verifier: pending.code_verifier,
            redirect_uri: pending.redirect_uri,
        })
    }

    /// 校验 Telegram Login Widget / Mini App `initData` 并产出已验证画像。
    #[cfg(feature = "auth-oauth")]
    pub(in crate::identity) fn verify_telegram(
        &self,
        input: &TelegramVerifyInput,
    ) -> Result<OAuthProviderProfile, IdentityError> {
        if !self.config.enabled {
            return Err(IdentityError::FeatureDisabled("oauth".to_owned()));
        }
        let max_age = Duration::from_secs(self.config.telegram_max_age_secs);
        let now_unix = UtcTimestamp::now().as_unix_secs();
        let verified = match input {
            TelegramVerifyInput::LoginWidget { bot_token, payload } => {
                crate::auth::verify_telegram_login(bot_token, payload, max_age, now_unix)
            }
            TelegramVerifyInput::MiniApp {
                bot_token,
                init_data,
            } => crate::auth::verify_telegram_mini_app_init_data(
                bot_token, init_data, max_age, now_unix,
            ),
        }
        .map_err(|err| IdentityError::Unauthenticated(err.to_string()))?;
        let mut profile = OAuthProviderProfile::new(IdentityType::Telegram, verified.external_sub);
        profile.display_name = verified.display_name;
        Ok(profile)
    }
}

fn pkce_s256(verifier: &str) -> String {
    use base64::Engine;
    let digest = kxed_utils::crypto::sha256_bytes(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}
