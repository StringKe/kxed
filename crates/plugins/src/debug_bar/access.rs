//! 调试条访问控制（Cedar `Debug::Action::"Inspect"` / 自定义策略）、签名 `HttpOnly` Cookie 激活与同源 CSRF 校验。

use crate::debug_bar::config::{DebugBarActivation, DebugBarConfig};
use axum::http::{header, HeaderMap};
use kxed_core::auth::{AuthzRequest, EntityUid};
use kxed_core::request::RequestContext;
use std::sync::Arc;
use subtle::ConstantTimeEq;

/// 默认对接 Cedar 的授权动作名。
pub const DEBUG_ACTION: &str = r#"Debug::Action::"Inspect""#;
/// 响应头与 Livecell 交互携带的当前 trace 标识头。
pub const DEBUG_HEADER: &str = "x-kxed-debug-id";
/// `activation = "cookie"` 模式下受权管理员持有的签名 `HttpOnly` Cookie 名。
pub const DEBUG_COOKIE: &str = "kxed_debug";

const DEV_ANON_SUBJECT: &str = "dev:anonymous";

/// 宿主自定义只读访问控制回调：传入请求上下文，返回 `Some(owner_subject)` 表示放行，`None` 表示拒绝。
pub type DebugAccessCheck = Arc<dyn Fn(&RequestContext) -> Option<String> + Send + Sync>;

/// 权限与激活判定结果。
#[derive(Clone, Debug)]
pub(crate) struct AuthorizedViewer {
    pub(crate) owner_subject: String,
    pub(crate) cookie_active: bool,
}

/// 评估当前请求查看者是否具备访问调试条的权限（fail-closed）。
pub(crate) async fn evaluate_access(
    ctx: &RequestContext,
    headers: &HeaderMap,
    config: &DebugBarConfig,
    is_dev: bool,
    custom_check: Option<&DebugAccessCheck>,
    cookie_key: &[u8; 32],
) -> Option<AuthorizedViewer> {
    let owner_subject = resolve_authorized_subject(ctx, config, is_dev, custom_check).await?;
    let cookie_active = match config.activation {
        DebugBarActivation::Always => true,
        DebugBarActivation::Cookie => verify_activation_cookie(headers, &owner_subject, cookie_key),
    };
    Some(AuthorizedViewer {
        owner_subject,
        cookie_active,
    })
}

async fn resolve_authorized_subject(
    ctx: &RequestContext,
    config: &DebugBarConfig,
    is_dev: bool,
    custom_check: Option<&DebugAccessCheck>,
) -> Option<String> {
    if let Some(check) = custom_check {
        return check(ctx);
    }

    if let Some(identity) = ctx.identity() {
        let subject = format!("{}:{}", identity.guard(), identity.subject());
        if let Some(authorizer) = ctx.authorizer() {
            if let Some(principal) = ctx.principal() {
                if let Ok(resource) = EntityUid::new("Debug", "bar") {
                    let request = AuthzRequest::new(principal, DEBUG_ACTION)
                        .with_resource(resource, std::collections::BTreeMap::new())
                        .with_context(ctx.auth_context());
                    if let Ok(decision) = authorizer.inspect(&request).await {
                        if decision.allowed {
                            return Some(subject);
                        }
                    }
                }
            }
            return (is_dev && config.allow_anonymous_in_dev).then_some(subject);
        }
        return is_dev.then_some(subject);
    }

    if is_dev && config.allow_anonymous_in_dev {
        return Some(DEV_ANON_SUBJECT.to_owned());
    }

    None
}

/// 生成绑定 `owner_subject` 的签名激活 Cookie 值（`1.<hex-mac>`），不可跨用户伪造。
pub(crate) fn sign_activation_cookie(owner_subject: &str, key: &[u8; 32]) -> String {
    let mac = compute_mac(owner_subject, key);
    format!("1.{}", const_hex::encode(mac))
}

/// 常量时间校验请求中携带的 `kxed_debug` Cookie 是否与当前 `owner_subject` 匹配。
pub(crate) fn verify_activation_cookie(
    headers: &HeaderMap,
    owner_subject: &str,
    key: &[u8; 32],
) -> bool {
    let Some(raw_cookie) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let expected = compute_mac(owner_subject, key);
    for part in raw_cookie.split(';') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        if name.trim() != DEBUG_COOKIE {
            continue;
        }
        let Some(hex_mac) = value.trim().strip_prefix("1.") else {
            continue;
        };
        let Ok(bytes) = const_hex::decode(hex_mac) else {
            continue;
        };
        if bytes.len() == expected.len() && bool::from(bytes.ct_eq(&expected)) {
            return true;
        }
    }
    false
}

fn compute_mac(owner_subject: &str, key: &[u8; 32]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(key);
    hasher.update(b"kxed.debug_bar.cookie.v1:");
    hasher.update(owner_subject.as_bytes());
    *hasher.finalize().as_bytes()
}

/// 构造 `Set-Cookie` 响应头，开启或关闭调试激活 Cookie。
pub(crate) fn build_cookie_header(
    owner_subject: &str,
    key: &[u8; 32],
    activate: bool,
    secure: bool,
) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    if activate {
        let value = sign_activation_cookie(owner_subject, key);
        format!(
            "{DEBUG_COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age=28800{secure_attr}"
        )
    } else {
        format!("{DEBUG_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_attr}")
    }
}

/// 写操作（DELETE/POST）执行同源 CSRF 校验：拒绝跨站站点发起的请求。
pub(crate) fn is_same_origin_mutation(headers: &HeaderMap) -> bool {
    if let Some(site) = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
    {
        return matches!(site, "same-origin" | "none");
    }
    if let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        let host = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if host.is_empty() {
            return false;
        }
        if let Some(origin_host) = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))
        {
            return origin_host == host;
        }
        return false;
    }
    // 非浏览器客户端（如测试/curl）无 Sec-Fetch-Site 与 Origin 时要求显式自定义请求头。
    headers.contains_key("x-kxed-debug-action") || headers.contains_key("x-requested-with")
}

/// 从 `app.key` 派生固定签名密钥；未配 `app.key` 时在进程内生成随机密钥。
pub(crate) fn derive_cookie_key(state: &kxed_core::plugin::AppState) -> [u8; 32] {
    if let Some(keyring) = state.get::<kxed_core::crypto::AppKeyRing>() {
        let mut out = [0_u8; 32];
        keyring
            .current()
            .derive("kxed.debug_bar.cookie.v1", &mut out);
        return out;
    }
    let id = uuid::Uuid::new_v4();
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"kxed.debug_bar.ephemeral:");
    hasher.update(id.as_bytes());
    *hasher.finalize().as_bytes()
}
