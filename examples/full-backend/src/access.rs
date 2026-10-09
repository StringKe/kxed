//! 推送、广播、Task 与 WebSocket uid 绑定只接受部署密钥签发的 HS256 JWT。
//! 校验规则写成最高优先级 override：只挂载部分文件的配置目录也无法关闭保护。

use kxed::axum::extract::FromRequestParts;
use kxed::axum::http::request::Parts;
use kxed::plugins::auth::AuthPlugin;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::{ConfigError, ConfigRepository};
use kxed::{RequestContext, SecretString};
use std::net::SocketAddr;

pub(super) const ISSUER: &str = "kxed-full-backend";
pub(super) const AUDIENCE: &str = "kxed-full-backend";
pub(super) const ROLE_CLAIM: &str = "role";
pub(super) const OPERATOR_ROLE: &str = "operator";
/// 未列出的路由按 `auth.default_policy = "required"` 要求 JWT，新增路由默认受保护。
const PUBLIC_PATHS: [&str; 2] = ["/plugins", super::openapi::PATH];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccessConfig {
    jwt_key_base64: SecretString,
}

impl ConfigSection for AccessConfig {
    const NAMESPACE: &'static str = "access";

    fn validate(&self) -> Result<(), ConfigError> {
        if self.jwt_key_base64.expose_secret().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "jwt_key_base64 must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// 两次加载同一组来源：第一次只取签名密钥，第二次把 JWT 校验与路径策略作为 override 写入。
pub(super) fn runtime(
    loader: impl Fn() -> Result<ConfigLoader, ConfigError>,
) -> kxed::Result<RuntimeConfig> {
    let key = loader()?
        .load()?
        .section::<AccessConfig>()?
        .jwt_key_base64
        .expose_secret()
        .to_owned();
    let overrides = [
        ("auth.default_policy", json!("required")),
        ("auth.anonymous_paths", json!(PUBLIC_PATHS)),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
        (
            "auth.jwt.metadata_claims",
            json!([{ "name": ROLE_CLAIM, "claim": ROLE_CLAIM, "required": false }]),
        ),
        (
            "auth.jwt.keys",
            json!([{ "algorithm": "HS256", "material": { "format": "hmac_base64", "value": key } }]),
        ),
    ];
    let mut loader = loader()?;
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    let repository = loader.load()?;
    reject_local_beyond_loopback(&repository)?;
    let runtime = RuntimeConfig::from_repository(repository)?;
    runtime.repository().section::<AccessConfig>()?;
    Ok(runtime)
}

/// local overlay 的 JWT 与 cookie 密钥公开在仓库里，任何人都能用它们伪造身份，只允许绑在回环地址上。
pub(super) fn reject_local_beyond_loopback(
    repository: &ConfigRepository,
) -> Result<(), ConfigError> {
    if repository.environment() != "local" {
        return Ok(());
    }
    let bind: String = repository.get("server.http.bind")?;
    if bind
        .parse::<SocketAddr>()
        .is_ok_and(|address| address.ip().is_loopback())
    {
        return Ok(());
    }
    Err(ConfigError::Section {
        namespace: AccessConfig::NAMESPACE,
        message: "the local environment carries the repository's public demo keys; bind server.http.bind to loopback or select KXED_ENV=production with injected keys".to_owned(),
    })
}

pub(super) fn install(app: App) -> App {
    app.plugin(AuthPlugin::new())
}

/// 推送、广播和 Task 入口只接受带 `role=operator` claim 的身份；普通用户 token 只能绑定自己的 uid。
pub(super) struct Operator;

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let identity = parts
            .extensions
            .get::<RequestContext>()
            .and_then(RequestContext::identity);
        match identity {
            None => Err(AppErr::unauthorized()),
            Some(identity) if identity.metadata(ROLE_CLAIM) == Some(OPERATOR_ROLE) => Ok(Self),
            Some(_) => Err(AppErr::new(StatusCode::FORBIDDEN, "operator role required")),
        }
    }
}
