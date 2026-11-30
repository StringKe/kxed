use super::FcmError;
use crate::http_client::{HttpClient, HttpClientError};
use arc_swap::ArcSwap;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use jsonwebtoken::{Algorithm, Header};
use kxed_core::{ExposeSecret, SecretString};
use reqwest::StatusCode;
use ring::rand::SystemRandom;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

const FCM_OAUTH_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const JWT_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
const ASSERTION_LIFETIME_SECS: u64 = 3_600;
/// 提前 60 秒视为过期，防止在途请求到达 FCM 时刚好过期触发 401。
const REFRESH_LEAD: Duration = Duration::from_secs(60);

struct CachedFcmToken {
    access_token: SecretString,
    expires_at: Instant,
}

impl CachedFcmToken {
    fn is_fresh(&self, now: Instant) -> bool {
        now.checked_add(REFRESH_LEAD)
            .is_some_and(|threshold| threshold < self.expires_at)
    }
}

#[derive(Serialize)]
struct ServiceAccountClaims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: u64,
    exp: u64,
}

#[derive(Deserialize)]
struct OAuthTokenReply {
    access_token: SecretString,
    #[serde(default = "default_expires_in")]
    expires_in: u64,
}

fn default_expires_in() -> u64 {
    ASSERTION_LIFETIME_SECS
}

pub(super) enum TokenOutcome {
    Token(SecretString),
    RetryAfter { delay: Duration, reason: String },
}

pub(super) struct FcmTokenCache {
    client_email: String,
    token_uri: String,
    key_pair: RsaKeyPair,
    cached: ArcSwap<Option<CachedFcmToken>>,
    refresh_lock: Mutex<()>,
}

impl FcmTokenCache {
    pub(super) fn new(client_email: String, token_uri: String, key_pair: RsaKeyPair) -> Self {
        Self {
            client_email,
            token_uri,
            key_pair,
            cached: ArcSwap::from_pointee(None),
            refresh_lock: Mutex::new(()),
        }
    }

    /// 优先无锁命中 `ArcSwap` 缓存，未命中或临期时经异步互斥锁单飞刷新。
    pub(super) async fn access_token(&self, client: &HttpClient) -> Result<TokenOutcome, FcmError> {
        let now = Instant::now();
        if let Some(entry) = self.cached.load().as_ref() {
            if entry.is_fresh(now) {
                return Ok(TokenOutcome::Token(entry.access_token.clone()));
            }
        }
        let _guard = self.refresh_lock.lock().await;
        let now = Instant::now();
        if let Some(entry) = self.cached.load().as_ref() {
            if entry.is_fresh(now) {
                return Ok(TokenOutcome::Token(entry.access_token.clone()));
            }
        }
        self.fetch_and_store(client).await
    }

    /// 收到 401 后清空旧令牌并单飞重刷；若并发期间已有新令牌写入缓存则直接复用。
    pub(super) async fn refresh_after_unauthorized(
        &self,
        client: &HttpClient,
        stale_token: &SecretString,
    ) -> Result<TokenOutcome, FcmError> {
        let _guard = self.refresh_lock.lock().await;
        let now = Instant::now();
        if let Some(entry) = self.cached.load().as_ref() {
            if entry.access_token.expose_secret() != stale_token.expose_secret()
                && entry.is_fresh(now)
            {
                return Ok(TokenOutcome::Token(entry.access_token.clone()));
            }
        }
        self.cached.store(Arc::new(None));
        self.fetch_and_store(client).await
    }

    pub(super) fn sign_assertion(&self, now_unix_secs: u64) -> Result<String, FcmError> {
        let header = Header::new(Algorithm::RS256);
        let header_json = serde_json::to_vec(&header)
            .map_err(|error| FcmError::CryptoFailed(format!("serialize JWT header: {error}")))?;
        let claims = ServiceAccountClaims {
            iss: &self.client_email,
            scope: FCM_OAUTH_SCOPE,
            aud: &self.token_uri,
            iat: now_unix_secs,
            exp: now_unix_secs.saturating_add(ASSERTION_LIFETIME_SECS),
        };
        let claims_json = serde_json::to_vec(&claims)
            .map_err(|error| FcmError::CryptoFailed(format!("serialize JWT claims: {error}")))?;
        let signing_input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header_json),
            URL_SAFE_NO_PAD.encode(claims_json)
        );
        let mut signature = vec![0u8; self.key_pair.public().modulus_len()];
        self.key_pair
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signing_input.as_bytes(),
                &mut signature,
            )
            .map_err(|_| {
                FcmError::CryptoFailed("RS256 service account signing failed".to_owned())
            })?;
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    async fn fetch_and_store(&self, client: &HttpClient) -> Result<TokenOutcome, FcmError> {
        let assertion = self.sign_assertion(current_unix_secs())?;
        let response = client
            .post(&self.token_uri)
            .form(&[("grant_type", JWT_GRANT_TYPE), ("assertion", &assertion)])
            .send()
            .await
            .map_err(map_oauth_http_error)?;

        let status = response.status();
        if !status.is_success() {
            if matches!(
                status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
            ) {
                if let Some(delay) = response.retry_after() {
                    return Ok(TokenOutcome::RetryAfter {
                        delay,
                        reason: format!("oauth2 token endpoint requested retry after ({status})"),
                    });
                }
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                return Err(FcmError::RateLimited {
                    reason: format!("oauth2 token endpoint returned {status}"),
                });
            }
            if status == StatusCode::REQUEST_TIMEOUT || status.is_server_error() {
                return Err(FcmError::Unavailable {
                    reason: format!("oauth2 token endpoint returned {status}"),
                });
            }
            return Err(FcmError::Denied {
                reason: format!("oauth2 token exchange rejected with {status}"),
            });
        }

        let reply: OAuthTokenReply = response.json().map_err(|_| FcmError::Unavailable {
            reason: "oauth2 token response was not valid JSON".to_owned(),
        })?;
        if reply.access_token.expose_secret().trim().is_empty() {
            return Err(FcmError::Unavailable {
                reason: "oauth2 token response contained an empty access_token".to_owned(),
            });
        }
        let expires_at = Instant::now() + Duration::from_secs(reply.expires_in.max(1));
        let token = reply.access_token;
        self.cached.store(Arc::new(Some(CachedFcmToken {
            access_token: token.clone(),
            expires_at,
        })));
        Ok(TokenOutcome::Token(token))
    }
}

fn map_oauth_http_error(error: HttpClientError) -> FcmError {
    match error {
        HttpClientError::Timeout { .. } => FcmError::Timeout {
            reason: error.to_string(),
        },
        HttpClientError::Connect { .. }
        | HttpClientError::DeadlineExceeded { .. }
        | HttpClientError::Busy { .. }
        | HttpClientError::Transfer { .. } => FcmError::Unavailable {
            reason: error.to_string(),
        },
        other => FcmError::Denied {
            reason: other.to_string(),
        },
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
