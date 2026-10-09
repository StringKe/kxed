//! full-backend 的受保护路由只认部署密钥签发的 HS256 JWT；smoke 用同一把密钥现场签发
//! operator 与普通用户 token，issuer、audience 和 role claim 与 `examples/full-backend/src/access.rs` 一致。

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use hmac::{Hmac, Mac};
use serde_json::json;
use sha2::Sha256;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const ISSUER: &str = "kxed-full-backend";
const AUDIENCE: &str = "kxed-full-backend";
const OPERATOR_SUBJECT: &str = "1";
const TOKEN_LIFETIME_SECS: u64 = 3_600;
const MIN_KEY_BYTES: usize = 32;
const LOCAL_AUTH_CONFIG: &str = "examples/full-backend/config/environments/local/auth.toml";

/// `cargo xtask full-backend-token [--jwt-key-file <path>] [--user <subject>]`：
/// 缺省用 local overlay 的演示密钥签发 operator token，`--user` 签发只能绑定该 uid 的普通 token。
pub fn run_cli(args: Vec<String>) -> Result<()> {
    let mut key_file = None;
    let mut user = None;
    let mut arguments = args.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .with_context(|| format!("{argument} requires a value"))
        };
        match argument.as_str() {
            "--jwt-key-file" => key_file = Some(std::path::PathBuf::from(value()?)),
            "--user" => user = Some(value()?),
            _ => bail!("unknown full-backend-token option: {argument}"),
        }
    }
    let signer = match key_file {
        Some(path) => Signer::from_file(&path)?,
        None => Signer::local_example()?,
    };
    let token = match user {
        Some(subject) => signer.user(&subject)?,
        None => signer.operator()?,
    };
    println!("{token}");
    Ok(())
}

#[derive(Clone)]
pub struct Signer {
    key: Vec<u8>,
}

impl Signer {
    pub fn from_base64(encoded: &str) -> Result<Self> {
        let key = STANDARD
            .decode(encoded.trim())
            .context("JWT key is not standard base64")?;
        if key.len() < MIN_KEY_BYTES {
            bail!("JWT key must decode to at least {MIN_KEY_BYTES} bytes");
        }
        Ok(Self { key })
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let encoded = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read JWT key file {}", path.display()))?;
        Self::from_base64(&encoded)
    }

    /// 零环境进程只加载 local overlay，这把演示密钥只用于本机，部署环境不加载它。
    pub fn local_example() -> Result<Self> {
        let path = super::workspace_root().join(LOCAL_AUTH_CONFIG);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Self::from_auth_config(&text)
            .with_context(|| format!("{} lacks jwt.secret", path.display()))
    }

    /// `auth.toml` 的 `[jwt] secret`，即 `auth.jwt.secret`。
    pub fn from_auth_config(text: &str) -> Result<Self> {
        let table: toml::Table = text.parse().context("auth.toml is not valid TOML")?;
        let secret = table
            .get("jwt")
            .and_then(|jwt| jwt.get("secret"))
            .and_then(toml::Value::as_str)
            .context("auth.toml lacks [jwt] secret")?;
        Self::from_base64(secret)
    }

    /// 每次运行一把新的随机密钥，本地进程 smoke 不依赖仓库里的演示密钥。
    pub fn random() -> Result<(Self, String)> {
        let mut key = vec![0; 48];
        getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("system randomness unavailable"))?;
        let encoded = STANDARD.encode(&key);
        Ok((Self { key }, encoded))
    }

    pub fn operator(&self) -> Result<String> {
        self.sign(OPERATOR_SUBJECT, Some("operator"))
    }

    pub fn user(&self, subject: &str) -> Result<String> {
        self.sign(subject, None)
    }

    fn sign(&self, subject: &str, role: Option<&str>) -> Result<String> {
        let expires = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + TOKEN_LIFETIME_SECS;
        let mut claims = json!({"iss": ISSUER, "aud": AUDIENCE, "sub": subject, "exp": expires});
        if let Some(role) = role {
            claims["role"] = role.into();
        }
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let signing_input = format!("{header}.{payload}");
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).context("invalid HMAC key")?;
        mac.update(signing_input.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Ok(format!("{signing_input}.{signature}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_or_malformed_keys() {
        assert!(Signer::from_base64("c2hvcnQ=").is_err());
        assert!(Signer::from_base64("not base64!").is_err());
    }

    #[test]
    fn signs_a_verifiable_hs256_token_with_the_role_claim() {
        let (signer, encoded) = Signer::random().unwrap();
        let token = Signer::from_base64(&encoded).unwrap().operator().unwrap();
        let (signing_input, signature) = token.rsplit_once('.').unwrap();
        let mut mac = Hmac::<Sha256>::new_from_slice(&signer.key).unwrap();
        mac.update(signing_input.as_bytes());
        mac.verify_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap())
            .unwrap();
        let operator = claims(&token);
        assert_eq!(
            (
                operator["sub"].as_str(),
                operator["role"].as_str(),
                operator["aud"].as_str()
            ),
            (Some("1"), Some("operator"), Some(AUDIENCE))
        );
        let user = claims(&signer.user("7").unwrap());
        assert_eq!((user["sub"].as_str(), user.get("role")), (Some("7"), None));
    }

    fn claims(token: &str) -> serde_json::Value {
        let payload = token.split('.').nth(1).unwrap();
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap()
    }
}
