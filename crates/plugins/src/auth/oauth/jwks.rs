use super::config::validate_http_url;
use super::OAuthError;
use crate::http_client::HttpClient;
use arc_swap::ArcSwap;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use jsonwebtoken::{Algorithm, DecodingKey};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_JWKS_KEYS: usize = 256;
const MAX_CACHED_URIS: usize = 128;
const MIN_RSA_MODULUS_BYTES: usize = 256;
const MAX_RSA_MODULUS_BYTES: usize = 1024;
const P256_COORD_BYTES: usize = 32;
const P384_COORD_BYTES: usize = 48;
const ED25519_KEY_BYTES: usize = 32;

type JwksMap = HashMap<String, Arc<CachedJwks>>;

/// 基于 `ArcSwap` 的无锁读 JWKS 缓存：按 `jwks_uri` 缓存预解析的验签公钥，支持 TTL 过期与 `kid` 未命中限频强制刷新。
pub struct JwksCache {
    entries: ArcSwap<JwksMap>,
    refresh_lock: tokio::sync::Mutex<()>,
    ttl: Duration,
    min_refresh_interval: Duration,
    allow_insecure_http: bool,
}

struct CachedJwks {
    keys: Vec<ParsedJwk>,
    fetched_at: Instant,
}

struct ParsedJwk {
    kid: Option<String>,
    algorithms: Vec<Algorithm>,
    key: DecodingKey,
}

#[derive(Deserialize)]
struct RawJwkSet {
    keys: Vec<RawJwk>,
}

#[derive(Deserialize)]
struct RawJwk {
    kty: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(default, rename = "use")]
    public_key_use: Option<String>,
    #[serde(default)]
    key_ops: Option<Vec<String>>,
    #[serde(default)]
    alg: Option<String>,
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
}

impl JwksCache {
    /// 创建按 `ttl` 缓存并限制强制刷新最小间隔为 `min_refresh_interval` 的 JWKS 缓存。
    pub fn new(ttl: Duration, min_refresh_interval: Duration) -> Self {
        Self {
            entries: ArcSwap::from_pointee(HashMap::new()),
            refresh_lock: tokio::sync::Mutex::new(()),
            ttl,
            min_refresh_interval,
            allow_insecure_http: false,
        }
    }

    pub(crate) fn with_allow_insecure_http(mut self, allow: bool) -> Self {
        self.allow_insecure_http = allow;
        self
    }

    /// 按 `jwks_uri`、`kid` 与 `algorithm` 获取匹配的 `DecodingKey`；缓存命中走无锁读，未命中或过期时单次刷新。
    pub async fn decoding_key(
        &self,
        http: &HttpClient,
        jwks_uri: &str,
        kid: Option<&str>,
        algorithm: Algorithm,
    ) -> Result<DecodingKey, OAuthError> {
        validate_http_url("jwks_uri", jwks_uri, self.allow_insecure_http)?;
        let now = kxed_core::clock::instant();
        if let Some(cached) = self.entries.load().get(jwks_uri) {
            if now.saturating_duration_since(cached.fetched_at) < self.ttl {
                if let Some(key) = select_key(&cached.keys, kid, algorithm) {
                    return Ok(key);
                }
            }
        }
        // 并发请求共用一次拉取，避免密钥轮换瞬间放大成上游惊群。
        let _guard = self.refresh_lock.lock().await;
        let now = kxed_core::clock::instant();
        if let Some(cached) = self.entries.load().get(jwks_uri) {
            let elapsed = now.saturating_duration_since(cached.fetched_at);
            if elapsed < self.ttl {
                if let Some(key) = select_key(&cached.keys, kid, algorithm) {
                    return Ok(key);
                }
                if elapsed < self.min_refresh_interval {
                    return Err(OAuthError::JwksRateLimited);
                }
            }
        }
        let fetched = fetch_jwks(http, jwks_uri).await?;
        let selected = select_key(&fetched, kid, algorithm);
        let refreshed = Arc::new(CachedJwks {
            keys: fetched,
            fetched_at: kxed_core::clock::instant(),
        });
        self.store_entry(jwks_uri, refreshed);
        selected.ok_or_else(|| {
            OAuthError::invalid_token("no matching JWK found for token kid and algorithm")
        })
    }

    /// 主动移除指定 `jwks_uri` 的缓存条目。
    pub fn invalidate(&self, jwks_uri: &str) {
        let current = self.entries.load();
        if !current.contains_key(jwks_uri) {
            return;
        }
        let mut next = (**current).clone();
        next.remove(jwks_uri);
        self.entries.store(Arc::new(next));
    }

    /// 清空全部已缓存的 JWKS 条目。
    pub fn clear(&self) {
        self.entries.store(Arc::new(HashMap::new()));
    }

    fn store_entry(&self, jwks_uri: &str, entry: Arc<CachedJwks>) {
        let now = entry.fetched_at;
        let current = self.entries.load();
        let mut next = (**current).clone();
        if next.len() >= MAX_CACHED_URIS && !next.contains_key(jwks_uri) {
            next.retain(|_, cached| now.saturating_duration_since(cached.fetched_at) < self.ttl);
            if next.len() >= MAX_CACHED_URIS {
                if let Some(oldest) = next
                    .iter()
                    .min_by_key(|(_, cached)| cached.fetched_at)
                    .map(|(uri, _)| uri.clone())
                {
                    next.remove(&oldest);
                }
            }
        }
        next.insert(jwks_uri.to_owned(), entry);
        self.entries.store(Arc::new(next));
    }
}

async fn fetch_jwks(http: &HttpClient, jwks_uri: &str) -> Result<Vec<ParsedJwk>, OAuthError> {
    let raw: RawJwkSet = http
        .get(jwks_uri)
        .header("accept", "application/json")
        .receive_json()
        .await?;
    if raw.keys.len() > MAX_JWKS_KEYS {
        return Err(OAuthError::invalid_token(
            "JWKS response exceeds maximum supported key count",
        ));
    }
    let keys: Vec<ParsedJwk> = raw.keys.into_iter().filter_map(parse_jwk).collect();
    if keys.is_empty() {
        return Err(OAuthError::invalid_token(
            "JWKS contains no supported asymmetric signing keys",
        ));
    }
    Ok(keys)
}

fn select_key(keys: &[ParsedJwk], kid: Option<&str>, algorithm: Algorithm) -> Option<DecodingKey> {
    match kid {
        Some(kid) => keys
            .iter()
            .find(|item| item.kid.as_deref() == Some(kid) && item.algorithms.contains(&algorithm))
            .map(|item| item.key.clone()),
        None => {
            // 令牌未带 kid 时只接受唯一匹配的候选公钥，避免多密钥并存时产生归属歧义。
            let mut matched = keys
                .iter()
                .filter(|item| item.algorithms.contains(&algorithm));
            let first = matched.next()?;
            matched.next().is_none().then(|| first.key.clone())
        }
    }
}

fn parse_jwk(raw: RawJwk) -> Option<ParsedJwk> {
    if raw
        .public_key_use
        .as_deref()
        .is_some_and(|usage| usage != "sig")
    {
        return None;
    }
    if raw
        .key_ops
        .as_ref()
        .is_some_and(|ops| !ops.iter().any(|op| op == "verify"))
    {
        return None;
    }
    let declared_alg = match raw.alg.as_deref() {
        Some(value) => Some(parse_asymmetric_alg(value)?),
        None => None,
    };
    let (key, allowed) = match raw.kty.as_str() {
        "RSA" => parse_rsa_key(raw.n.as_deref()?, raw.e.as_deref()?)?,
        "EC" => parse_ec_key(raw.crv.as_deref()?, raw.x.as_deref()?, raw.y.as_deref()?)?,
        "OKP" => parse_okp_key(raw.crv.as_deref()?, raw.x.as_deref()?)?,
        // 绝不接受 `oct` 对称密钥进入 OIDC JWKS 验签，防止算法混淆。
        _ => return None,
    };
    let algorithms = match declared_alg {
        Some(alg) if allowed.contains(&alg) => vec![alg],
        Some(_) => return None,
        None => allowed,
    };
    Some(ParsedJwk {
        kid: raw.kid.filter(|kid| !kid.is_empty() && kid.len() <= 128),
        algorithms,
        key,
    })
}

fn parse_rsa_key(n: &str, e: &str) -> Option<(DecodingKey, Vec<Algorithm>)> {
    let n = decode_b64u(n)?;
    let e = decode_b64u(e)?;
    if !(MIN_RSA_MODULUS_BYTES..=MAX_RSA_MODULUS_BYTES).contains(&n.len()) || e.is_empty() {
        return None;
    }
    Some((
        DecodingKey::from_rsa_raw_components(&n, &e),
        vec![
            Algorithm::RS256,
            Algorithm::RS384,
            Algorithm::RS512,
            Algorithm::PS256,
            Algorithm::PS384,
            Algorithm::PS512,
        ],
    ))
}

fn parse_ec_key(crv: &str, x: &str, y: &str) -> Option<(DecodingKey, Vec<Algorithm>)> {
    let (coord_len, algorithm) = match crv {
        "P-256" => (P256_COORD_BYTES, Algorithm::ES256),
        "P-384" => (P384_COORD_BYTES, Algorithm::ES384),
        _ => return None,
    };
    let x = decode_b64u(x)?;
    let y = decode_b64u(y)?;
    if x.len() != coord_len || y.len() != coord_len {
        return None;
    }
    // ring 的 ECDSA 验签接收 SEC1 未压缩点格式：0x04 || x || y。
    let mut point = Vec::with_capacity(1 + coord_len * 2);
    point.push(0x04);
    point.extend_from_slice(&x);
    point.extend_from_slice(&y);
    Some((DecodingKey::from_ec_der(&point), vec![algorithm]))
}

fn parse_okp_key(crv: &str, x: &str) -> Option<(DecodingKey, Vec<Algorithm>)> {
    if crv != "Ed25519" {
        return None;
    }
    let x = decode_b64u(x)?;
    if x.len() != ED25519_KEY_BYTES {
        return None;
    }
    Some((DecodingKey::from_ed_der(&x), vec![Algorithm::EdDSA]))
}

fn decode_b64u(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim_end_matches('=');
    (!trimmed.is_empty())
        .then(|| URL_SAFE_NO_PAD.decode(trimmed).ok())
        .flatten()
}

pub(crate) fn is_allowed_oidc_algorithm(algorithm: Algorithm) -> bool {
    matches!(
        algorithm,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::PS256
            | Algorithm::PS384
            | Algorithm::PS512
            | Algorithm::ES256
            | Algorithm::ES384
            | Algorithm::EdDSA
    )
}

fn parse_asymmetric_alg(value: &str) -> Option<Algorithm> {
    match value {
        "RS256" => Some(Algorithm::RS256),
        "RS384" => Some(Algorithm::RS384),
        "RS512" => Some(Algorithm::RS512),
        "PS256" => Some(Algorithm::PS256),
        "PS384" => Some(Algorithm::PS384),
        "PS512" => Some(Algorithm::PS512),
        "ES256" => Some(Algorithm::ES256),
        "ES384" => Some(Algorithm::ES384),
        "EdDSA" => Some(Algorithm::EdDSA),
        _ => None,
    }
}
