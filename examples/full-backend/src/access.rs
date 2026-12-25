//! 推送、广播、Task 与 WebSocket uid 绑定只接受部署密钥 `auth.jwt.secret` 签发的 HS256 JWT。
//! 其余校验规则写成最高优先级 override：只挂载部分文件的配置目录也无法关闭保护。

use kxed::config::{ConfigError, ConfigRepository};
use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::auth::jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;

pub(super) const ISSUER: &str = "kxed-full-backend";
pub(super) const AUDIENCE: &str = "kxed-full-backend";
pub(super) const ROLE_CLAIM: &str = "role";
/// 推送、广播、Task 与 Resident 入口由 `main.rs` 的路由组 `require_role(OPERATOR_ROLE)` 保护，请求体解析之前就拒绝；普通用户 token 只能绑定自己的 uid。
pub(super) const OPERATOR_ROLE: &str = "operator";
/// 未列出的路由按 `auth.default_policy = "required"` 要求 JWT，新增路由默认受保护。
const PUBLIC_PATHS: [&str; 2] = ["/plugins", super::openapi::PATH];

/// 缺 `auth.jwt.secret`（环境变量 `KXED__AUTH__JWT__SECRET`）时 AuthPlugin 在预检与启动时拒绝。
pub(super) fn require_auth(mut loader: ConfigLoader) -> Result<ConfigLoader, ConfigError> {
    let overrides: [(&str, Value); 6] = [
        ("auth.default_policy", json!("required")),
        ("auth.anonymous_paths", json!(PUBLIC_PATHS)),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
        (
            "auth.jwt.metadata_claims",
            json!([{ "name": ROLE_CLAIM, "claim": ROLE_CLAIM, "required": false }]),
        ),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(loader)
}

/// local overlay 的 JWT 与 cookie 密钥公开在仓库中，HTTP、WebSocket 与业务 TCP/UDP 均信任该密钥，因此本地环境全部监听只允许绑定回环地址。
pub(super) fn local_keys_on_loopback(repository: &ConfigRepository) -> Result<(), ConfigError> {
    if repository.environment() != "local" {
        return Ok(());
    }
    let mut binds = vec![repository.get::<String>("server.http.bind")?];
    if repository.contains("server.websocket.bind")? {
        binds.extend(repository.get::<Option<String>>("server.websocket.bind")?);
    }
    for protocol in ["tcp", "udp"] {
        let default = format!("server.{protocol}.bind");
        if repository.contains(&default)? {
            binds.push(repository.get(&default)?);
        }
        let named = format!("server.{protocol}.listeners");
        if repository.contains(&named)? {
            let listeners: BTreeMap<String, NamedBind> = repository.get(&named)?;
            binds.extend(listeners.into_values().map(|listener| listener.bind));
        }
    }
    if binds.iter().map(String::as_str).all(loopback) {
        return Ok(());
    }
    Err(ConfigError::section(
        "auth",
        "the local environment carries the repository's public demo keys; bind every listener (server.http.bind, server.websocket.bind, server.tcp.bind, server.udp.bind, server.tcp.listeners.<name>.bind and server.udp.listeners.<name>.bind) to loopback or select KXED_ENV=production with injected keys",
    ))
}

#[derive(Deserialize)]
struct NamedBind {
    bind: String,
}

fn loopback(bind: &str) -> bool {
    let address = bind.parse::<SocketAddr>();
    address.is_ok_and(|address| address.ip().is_loopback())
}

pub(super) fn install(app: App) -> App {
    app.plugin(AuthPlugin::new())
        .config_rule(|config| Ok(local_keys_on_loopback(config)?))
}

pub(super) async fn require_operator(
    request: kxed::http::Request,
    next: kxed::http::middleware::Next,
) -> Result<kxed::http::Response, AppErr> {
    let identity = request
        .extensions()
        .get::<kxed::http::RequestContext>()
        .and_then(|ctx| ctx.identity())
        .ok_or_else(AppErr::unauthorized)?;
    if identity.metadata(ROLE_CLAIM) != Some(OPERATOR_ROLE) {
        return Err(AppErr::forbidden());
    }
    Ok(next.run(request).await)
}

#[derive(Deserialize)]
struct Claims {
    sub: String,
}

/// 业务 TCP 与 UDP 没有 HTTP 认证层，凭据是同一把部署密钥签发的 JWT：签名、issuer、audience 与到期都验过才返回 subject。
pub(super) fn verified_subject(ctx: &impl AsRef<AppCtx>, token: &[u8]) -> Option<String> {
    let repository = ctx.as_ref().state::<ConfigRepository>()?;
    let secret: String = repository.get("auth.jwt.secret").ok()?;
    let key = DecodingKey::from_base64_secret(&secret).ok()?;
    let mut validation = Validation::new(Algorithm::HS256);
    validation.set_issuer(&[ISSUER]);
    validation.set_audience(&[AUDIENCE]);
    let claims = decode::<Claims>(token, &key, &validation).ok()?.claims;
    Some(claims.sub)
}
