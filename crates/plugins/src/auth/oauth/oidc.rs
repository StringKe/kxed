use super::config::validate_http_url;
use super::jwks::{is_allowed_oidc_algorithm, JwksCache};
use super::pkce::now_unix_secs;
use super::{OAuthError, OAuthProviderConfig, OidcClaims, OidcDiscoveryDocument};
use crate::auth::jwt::crypto::{install_crypto_provider, jsonwebtoken as jwt};
use crate::http_client::HttpClient;
use arc_swap::ArcSwap;
use jsonwebtoken::{decode_header, Validation};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_ID_TOKEN_BYTES: usize = 16 * 1024;
const MAX_CACHED_ISSUERS: usize = 64;

type DiscoveryMap = HashMap<String, Arc<CachedDiscovery>>;

pub(crate) struct DiscoveryCache {
    entries: ArcSwap<DiscoveryMap>,
    refresh_lock: tokio::sync::Mutex<()>,
    ttl: Duration,
    allow_insecure_http: bool,
}

struct CachedDiscovery {
    document: OidcDiscoveryDocument,
    fetched_at: Instant,
}

impl DiscoveryCache {
    pub(crate) fn new(ttl: Duration, allow_insecure_http: bool) -> Self {
        Self {
            entries: ArcSwap::from_pointee(HashMap::new()),
            refresh_lock: tokio::sync::Mutex::new(()),
            ttl,
            allow_insecure_http,
        }
    }

    pub(crate) async fn discover(
        &self,
        http: &HttpClient,
        issuer: &str,
    ) -> Result<OidcDiscoveryDocument, OAuthError> {
        let issuer = issuer.trim();
        validate_http_url("issuer", issuer, self.allow_insecure_http)?;
        let now = kxed_core::clock::instant();
        if let Some(cached) = self.entries.load().get(issuer) {
            if now.saturating_duration_since(cached.fetched_at) < self.ttl {
                return Ok(cached.document.clone());
            }
        }
        let _guard = self.refresh_lock.lock().await;
        let now = kxed_core::clock::instant();
        if let Some(cached) = self.entries.load().get(issuer) {
            if now.saturating_duration_since(cached.fetched_at) < self.ttl {
                return Ok(cached.document.clone());
            }
        }
        let discovery_url = format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        );
        let document: OidcDiscoveryDocument = http
            .get(&discovery_url)
            .header("accept", "application/json")
            .receive_json()
            .await?;
        if document.issuer.trim_end_matches('/') != issuer.trim_end_matches('/') {
            return Err(OAuthError::invalid_config(
                "OIDC discovery document issuer does not match requested issuer",
            ));
        }
        validate_http_url("jwks_uri", &document.jwks_uri, self.allow_insecure_http)?;
        if let Some(ref endpoint) = document.authorization_endpoint {
            validate_http_url("authorization_endpoint", endpoint, self.allow_insecure_http)?;
        }
        if let Some(ref endpoint) = document.token_endpoint {
            validate_http_url("token_endpoint", endpoint, self.allow_insecure_http)?;
        }
        if let Some(ref endpoint) = document.userinfo_endpoint {
            validate_http_url("userinfo_endpoint", endpoint, self.allow_insecure_http)?;
        }
        let cached = Arc::new(CachedDiscovery {
            document: document.clone(),
            fetched_at: kxed_core::clock::instant(),
        });
        self.store(issuer, cached);
        Ok(document)
    }

    fn store(&self, issuer: &str, entry: Arc<CachedDiscovery>) {
        let now = entry.fetched_at;
        let current = self.entries.load();
        let mut next = (**current).clone();
        if next.len() >= MAX_CACHED_ISSUERS && !next.contains_key(issuer) {
            next.retain(|_, cached| now.saturating_duration_since(cached.fetched_at) < self.ttl);
        }
        next.insert(issuer.to_owned(), entry);
        self.entries.store(Arc::new(next));
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn verify_id_token(
    http: &HttpClient,
    jwks: &JwksCache,
    discovery: &DiscoveryCache,
    provider: &OAuthProviderConfig,
    id_token: &str,
    expected_nonce: Option<&str>,
    clock_skew: Duration,
    allow_insecure_http: bool,
) -> Result<OidcClaims, OAuthError> {
    install_crypto_provider();
    provider.check_provider_identity()?;
    let accepted_issuers = provider.accepted_issuers()?;
    if id_token.is_empty() || id_token.len() > MAX_ID_TOKEN_BYTES {
        return Err(OAuthError::invalid_token(
            "ID token is empty or exceeds size limit",
        ));
    }
    let header = decode_header(id_token)
        .map_err(|_| OAuthError::invalid_token("ID token header is malformed"))?;
    if header.crit.as_ref().is_some_and(|items| !items.is_empty())
        || header.jku.is_some()
        || header.jwk.is_some()
        || header.x5u.is_some()
        || header.x5c.is_some()
    {
        return Err(OAuthError::invalid_token(
            "ID token contains disallowed header key parameters",
        ));
    }
    if !is_allowed_oidc_algorithm(header.alg) {
        return Err(OAuthError::invalid_token(
            "ID token algorithm is not an allowed asymmetric signing algorithm",
        ));
    }
    if header.kid.as_deref().is_some_and(|kid| kid.len() > 128) {
        return Err(OAuthError::invalid_token(
            "ID token kid exceeds length limit",
        ));
    }
    let jwks_uri = match provider
        .jwks_uri
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(uri) => {
            validate_http_url("jwks_uri", uri, allow_insecure_http)?;
            uri.to_owned()
        }
        None => {
            discovery
                .discover(http, accepted_issuers[0])
                .await?
                .jwks_uri
        }
    };
    let decoding_key = jwks
        .decoding_key(http, &jwks_uri, header.kid.as_deref(), header.alg)
        .await?;
    let mut validation = Validation::new(header.alg);
    // 禁用库内系统时钟校验，改用框架统一时钟检验 exp 与 nbf，确保 TestClock 与线上口径一致。
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = true;
    validation.set_audience(&[provider.client_id.as_str()]);
    validation.set_issuer(&accepted_issuers);
    validation.set_required_spec_claims(&["sub", "iss", "aud", "exp"]);
    let decoded = jwt::decode::<Value>(id_token, &decoding_key, &validation).map_err(|error| {
        OAuthError::invalid_token(format!("ID token verification failed: {error}"))
    })?;
    extract_and_validate_claims(
        decoded.claims,
        &provider.client_id,
        expected_nonce,
        clock_skew,
    )
}

fn extract_and_validate_claims(
    raw: Value,
    client_id: &str,
    expected_nonce: Option<&str>,
    clock_skew: Duration,
) -> Result<OidcClaims, OAuthError> {
    let object = raw
        .as_object()
        .ok_or_else(|| OAuthError::invalid_token("ID token claims must be a JSON object"))?;
    let now = now_unix_secs()? as u64;
    let leeway = clock_skew.as_secs();
    let exp = object
        .get("exp")
        .and_then(numeric_date)
        .ok_or_else(|| OAuthError::invalid_token("ID token missing numeric exp claim"))?;
    if exp.saturating_add(leeway) <= now {
        return Err(OAuthError::invalid_token("ID token has expired"));
    }
    let not_before = match object.get("nbf") {
        Some(value) => {
            let nbf = numeric_date(value)
                .ok_or_else(|| OAuthError::invalid_token("ID token nbf claim must be numeric"))?;
            if nbf > now.saturating_add(leeway) {
                return Err(OAuthError::invalid_token("ID token is not yet valid"));
            }
            Some(nbf as i64)
        }
        None => None,
    };
    let issued_at = match object.get("iat") {
        Some(value) => Some(
            numeric_date(value)
                .ok_or_else(|| OAuthError::invalid_token("ID token iat claim must be numeric"))?
                as i64,
        ),
        None => None,
    };
    let issuer = required_string(object, "iss")?;
    let subject = required_string(object, "sub")?;
    let audiences = extract_audiences(object)?;
    let authorized_party = optional_string(object, "azp")?;
    // OIDC Core 3.1.3.7：多受众令牌必须显式声明 azp 且指向本客户端；单受众带 azp 时也须一致。
    if audiences.len() > 1 && authorized_party.as_deref() != Some(client_id) {
        return Err(OAuthError::invalid_token(
            "multi-audience ID token must contain azp matching client_id",
        ));
    }
    if authorized_party
        .as_deref()
        .is_some_and(|azp| azp != client_id)
    {
        return Err(OAuthError::invalid_token(
            "ID token azp claim does not match client_id",
        ));
    }
    let nonce = optional_string(object, "nonce")?;
    if let Some(expected) = expected_nonce {
        let matched = nonce.as_deref().is_some_and(|actual| {
            !actual.is_empty()
                && !expected.is_empty()
                && kxed_utils::codec::is_constant_time_eq(actual.as_bytes(), expected.as_bytes())
        });
        if !matched {
            return Err(OAuthError::NonceMismatch);
        }
    }
    // 兼容 Apple ID Token 将 email_verified 以布尔或字符串 `"true"` 编码的格式，其他非布尔值一律视为未验证。
    let email_verified = parse_bool_claim(object.get("email_verified")) == Some(true);
    Ok(OidcClaims {
        issuer,
        subject,
        audiences,
        authorized_party,
        expires_at: exp as i64,
        issued_at,
        not_before,
        nonce,
        email: optional_string(object, "email")?,
        email_verified,
        name: optional_string(object, "name")?,
        given_name: optional_string(object, "given_name")?,
        family_name: optional_string(object, "family_name")?,
        picture: optional_string(object, "picture")?,
        locale: optional_string(object, "locale")?,
        raw,
    })
}

pub(crate) fn parse_bool_claim(value: Option<&Value>) -> Option<bool> {
    match value {
        Some(Value::Bool(flag)) => Some(*flag),
        Some(Value::String(text)) if text == "true" => Some(true),
        Some(Value::String(text)) if text == "false" => Some(false),
        _ => None,
    }
}

fn numeric_date(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let number = value.as_f64()?;
        (number.is_finite() && number >= 0.0 && number < u64::MAX as f64)
            .then(|| number.round() as u64)
    })
}

fn required_string(object: &Map<String, Value>, key: &str) -> Result<String, OAuthError> {
    match object.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        _ => Err(OAuthError::invalid_token(format!(
            "ID token missing non-empty string claim `{key}`"
        ))),
    }
}

fn optional_string(object: &Map<String, Value>, key: &str) -> Result<Option<String>, OAuthError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok((!value.is_empty()).then(|| value.clone())),
        Some(_) => Err(OAuthError::invalid_token(format!(
            "ID token claim `{key}` must be a string"
        ))),
    }
}

fn extract_audiences(object: &Map<String, Value>) -> Result<Vec<String>, OAuthError> {
    match object.get("aud") {
        Some(Value::String(single)) if !single.is_empty() => Ok(vec![single.clone()]),
        Some(Value::Array(items)) if !items.is_empty() => items
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        OAuthError::invalid_token("ID token aud array must contain strings")
                    })
            })
            .collect(),
        _ => Err(OAuthError::invalid_token(
            "ID token missing valid aud claim",
        )),
    }
}
