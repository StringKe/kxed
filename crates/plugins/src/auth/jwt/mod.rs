mod config;
pub(crate) mod crypto;
mod key;

use crate::auth::AuthConfig;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
pub use config::{IdentityClaimConfig, JwtConfig};
use jsonwebtoken::{decode, decode_header, Algorithm, AlgorithmFamily, DecodingKey, Validation};
pub use key::{JwtAlgorithm, JwtKeyConfig, JwtKeyMaterial};
use kxed_core::audit::ActorIdKind;
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{ExposeSecret, GuardName, Identity};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use zeroize::Zeroizing;

pub(crate) struct JwtVerifier {
    keys: Arc<[CompiledKey]>,
    keyed: HashMap<Arc<str>, usize>,
    require_type: bool,
    identity: IdentityMapping,
}

struct CompiledKey {
    kid: Option<Arc<str>>,
    guard: GuardName,
    algorithm: Algorithm,
    key: DecodingKey,
    validation: Validation,
    validate_nbf: bool,
}

struct IdentityMapping {
    actor_id: ActorIdKind,
    tenant: Option<Arc<str>>,
    metadata: Arc<[MetadataMapping]>,
}

struct MetadataMapping {
    name: Arc<str>,
    claim: Arc<str>,
    required: bool,
}

impl JwtVerifier {
    pub(crate) fn compile(auth: &AuthConfig, actor_id: ActorIdKind) -> PluginResult<Option<Self>> {
        crypto::install_crypto_provider();
        let config = &auth.jwt;
        let secret_key = config.secret_key();
        let mut keys = Vec::with_capacity(config.keys.len() + 1);
        let mut keyed = HashMap::with_capacity(config.keys.len());
        for source in config.keys.iter().chain(&secret_key) {
            let index = keys.len();
            let key = compile_key(source, config, auth.jwt_key_guard(source).clone())?;
            if let Some(kid) = &key.kid {
                keyed.insert(kid.clone(), index);
            }
            keys.push(key);
        }
        if !config.enabled {
            return Ok(None);
        }
        let metadata = config
            .metadata_claims
            .iter()
            .map(|mapping| MetadataMapping {
                name: Arc::from(mapping.name.as_str()),
                claim: Arc::from(mapping.claim.as_str()),
                required: mapping.required,
            })
            .collect::<Vec<_>>()
            .into();
        Ok(Some(Self {
            keys: keys.into(),
            keyed,
            require_type: config.require_type,
            identity: IdentityMapping {
                actor_id,
                tenant: config.tenant_claim.as_deref().map(Arc::from),
                metadata,
            },
        }))
    }

    pub(crate) fn authenticate(&self, token: &str) -> Result<Arc<Identity>, ()> {
        let header = decode_header(token).map_err(|_| ())?;
        if self.require_type && header.typ.as_deref() != Some("JWT") {
            return Err(());
        }
        if header.crit.as_ref().is_some_and(|items| !items.is_empty())
            || header.jku.is_some()
            || header.jwk.is_some()
            || header.x5u.is_some()
            || header.x5c.is_some()
        {
            return Err(());
        }
        let key = self.select_key(header.kid.as_deref()).ok_or(())?;
        if header.alg != key.algorithm {
            return Err(());
        }
        let data = decode::<Value>(token, &key.key, &key.validation).map_err(|_| ())?;
        let now = kxed_core::clock::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| ())?
            .as_secs();
        key.check_time(&data.claims, now)?;
        // 与 HTTP 校验同一接受窗口：exp + leeway - reject 之后拒绝这张 JWT。
        let expires_at = match data.claims.get("exp") {
            Some(exp) => {
                let exp = numeric_date(exp).ok_or(())?;
                let accepted = exp
                    .saturating_add(key.validation.leeway)
                    .saturating_sub(key.validation.reject_tokens_expiring_in_less_than);
                let accepted = Duration::from_secs(accepted);
                Some(UNIX_EPOCH.checked_add(accepted).ok_or(())?)
            }
            None => None,
        };
        let jti = data
            .claims
            .get("jti")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut identity = self.identity.build_identity(&key.guard, data.claims)?;
        // 非字符串、空或超长的 jti 不拒绝这张 JWT，确认密码退回按到期时刻绑定。
        if let Some(bound) = jti.and_then(|jti| identity.clone().with_credential_id(jti).ok()) {
            identity = bound;
        }
        Ok(Arc::new(match expires_at {
            Some(expires_at) => identity.with_expires_at(expires_at),
            None => identity,
        }))
    }

    fn select_key(&self, kid: Option<&str>) -> Option<&CompiledKey> {
        match kid {
            Some(kid) if kid.len() <= 128 => {
                self.keyed.get(kid).and_then(|index| self.keys.get(*index))
            }
            Some(_) => None,
            None if self.keys.len() == 1 && self.keys[0].kid.is_none() => self.keys.first(),
            None => None,
        }
    }
}

impl CompiledKey {
    /// jsonwebtoken 读系统时钟判定 exp 与 nbf，`TestClock` 前移后 token 仍不过期；库内的时间校验关掉，这里按应用时钟用同一套规则判定。
    fn check_time(&self, claims: &Value, now: u64) -> Result<(), ()> {
        let validation = &self.validation;
        if let Some(exp) = claims.get("exp") {
            let exp = numeric_date(exp).ok_or(())?;
            let reject = validation.reject_tokens_expiring_in_less_than;
            if exp < reject || exp - reject < now.saturating_sub(validation.leeway) {
                return Err(());
            }
        }
        if self.validate_nbf {
            if let Some(nbf) = claims.get("nbf") {
                let nbf = numeric_date(nbf).ok_or(())?;
                if nbf > now.saturating_add(validation.leeway) {
                    return Err(());
                }
            }
        }
        Ok(())
    }
}

impl IdentityMapping {
    fn build_identity(&self, guard: &GuardName, claims: Value) -> Result<Identity, ()> {
        let mut claims = match claims {
            Value::Object(claims) => claims,
            _ => return Err(()),
        };
        let subject = take_string(&mut claims, "sub", true)?.ok_or(())?;
        self.actor_id.parse(&subject).map_err(|_| ())?;
        let mut identity = Identity::new(guard.clone(), subject, "bearer").map_err(|_| ())?;
        if let Some(claim) = &self.tenant {
            if let Some(tenant) = take_string(&mut claims, claim, false)? {
                identity = identity.with_tenant(tenant).map_err(|_| ())?;
            }
        }
        let mut metadata = Vec::with_capacity(self.metadata.len());
        for mapping in self.metadata.iter() {
            if let Some(value) = take_string(&mut claims, &mapping.claim, mapping.required)? {
                metadata.push((mapping.name.clone(), Arc::<str>::from(value)));
            }
        }
        identity.with_metadata(metadata).map_err(|_| ())
    }
}

/// 与 jsonwebtoken 的 NumericDate 解析一致：浮点 exp 同样被它接受，这里必须得到同一个到期时刻。
fn numeric_date(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        let value = value.as_f64()?;
        (value.is_finite() && value >= 0.0 && value < u64::MAX as f64).then(|| value.round() as u64)
    })
}

fn take_string(
    claims: &mut Map<String, Value>,
    name: &str,
    required: bool,
) -> Result<Option<String>, ()> {
    match claims.remove(name) {
        Some(Value::String(value)) if !value.is_empty() => Ok(Some(value)),
        Some(_) => Err(()),
        None if required => Err(()),
        None => Ok(None),
    }
}

fn compile_key(
    source: &JwtKeyConfig,
    config: &JwtConfig,
    guard: GuardName,
) -> PluginResult<CompiledKey> {
    let algorithm = source.algorithm.into_jsonwebtoken();
    let key = match (&source.material, source.algorithm.family()) {
        (JwtKeyMaterial::HmacBase64 { value }, AlgorithmFamily::Hmac) => {
            let bytes = STANDARD
                .decode(value.expose_secret())
                .map(Zeroizing::new)
                .map_err(|_| invalid_key())?;
            if bytes.len() < source.algorithm.minimum_hmac_bytes() {
                return Err(invalid_key());
            }
            DecodingKey::from_secret(bytes.as_slice()).map_err(|_| invalid_key())?
        }
        (JwtKeyMaterial::Pem { value }, AlgorithmFamily::Rsa) => {
            DecodingKey::from_rsa_pem(value.expose_secret().as_bytes())
                .map_err(|_| invalid_key())?
        }
        (JwtKeyMaterial::Pem { value }, AlgorithmFamily::Ec) => {
            DecodingKey::from_ec_pem(value.expose_secret().as_bytes()).map_err(|_| invalid_key())?
        }
        (JwtKeyMaterial::Pem { value }, AlgorithmFamily::Ed) => {
            DecodingKey::from_ed_pem(value.expose_secret().as_bytes()).map_err(|_| invalid_key())?
        }
        _ => return Err(invalid_key()),
    };
    let mut validation = Validation::new(algorithm);
    validation.leeway = config.clock_skew.as_secs();
    validation.reject_tokens_expiring_in_less_than = config.reject_expiring_in_less_than.as_secs();
    validation.validate_exp = false;
    validation.validate_nbf = false;
    match &source.issuer {
        Some(issuer) => validation.set_issuer(&[issuer]),
        None => validation.set_issuer(&config.issuers),
    }
    validation.set_audience(&config.audiences);
    let mut required = vec!["sub", "iss", "aud"];
    if config.require_expiration {
        required.push("exp");
    }
    if config.require_not_before {
        required.push("nbf");
    }
    validation.set_required_spec_claims(&required);
    Ok(CompiledKey {
        kid: source.kid.as_deref().map(Arc::from),
        guard,
        algorithm,
        key,
        validation,
        validate_nbf: config.validate_not_before,
    })
}

fn invalid_key() -> PluginError {
    PluginError::message("JWT verification key is invalid for its configured algorithm")
}
