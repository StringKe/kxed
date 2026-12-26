use crate::web_ssr::cookie::SsrSetCookie;
use kxed_core::AppCtx;
use kxed_core::http::HeaderMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const SAFE_REQUEST_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "user-agent",
    "referer",
    "host",
    "x-forwarded-host",
    "x-forwarded-proto",
    "dnt",
    "save-data",
    "sec-ch-prefers-color-scheme",
    "sec-ch-ua",
    "sec-ch-ua-mobile",
    "sec-ch-ua-platform",
];

/// 脱敏后的当前访客公开摘要（绝不含会话密钥、密码哈希或 Bearer Token）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrViewer {
    pub authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
}

/// 仅 SSR 服务端可见的安全凭证（绝不序列化进 `__KXED_DATA__` 脱水 JSON）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrServerOnly {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csp_nonce: Option<String>,
}

/// 注入 `render(req).context` 的默认上下文契约。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrContext {
    pub locale: String,
    pub fallback_locale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub viewer: KxedSsrViewer,
    pub flags: BTreeMap<String, bool>,
    pub trace_id: String,
    pub build_id: String,
    pub api_version: u32,
    pub server_only: KxedSsrServerOnly,
    pub plugins: BTreeMap<String, Value>,
}

/// 脱水下发给浏览器的脱敏上下文（移除 `serverOnly` 与非脱水插件字段）。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrHydrateContext {
    pub locale: String,
    pub fallback_locale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub viewer: KxedSsrViewer,
    pub flags: BTreeMap<String, bool>,
    pub trace_id: String,
    pub build_id: String,
    pub api_version: u32,
    pub plugins: Map<String, Value>,
}

impl KxedSsrContext {
    /// 按脱水策略生成不含 `serverOnly` 的客户端安全上下文。
    pub fn to_dehydrated(&self, hydrated_namespaces: &[String]) -> KxedSsrHydrateContext {
        let mut plugins = Map::new();
        for ns in hydrated_namespaces {
            if let Some(val) = self.plugins.get(ns) {
                plugins.insert(ns.clone(), val.clone());
            }
        }
        KxedSsrHydrateContext {
            locale: self.locale.clone(),
            fallback_locale: self.fallback_locale.clone(),
            tenant: self.tenant.clone(),
            viewer: self.viewer.clone(),
            flags: self.flags.clone(),
            trace_id: self.trace_id.clone(),
            build_id: self.build_id.clone(),
            api_version: self.api_version,
            plugins,
        }
    }
}

/// 传入 `server/ssr.js` `render(req)` 的标准请求负载。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrRequest {
    pub url: String,
    pub method: String,
    pub headers: BTreeMap<String, String>,
    pub cookies: BTreeMap<String, String>,
    pub context: KxedSsrContext,
}

/// `server/ssr.js` `render(req)` 返回的标准渲染结果。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KxedSsrResult {
    #[serde(default)]
    pub html: String,
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub html_attrs: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub redirect: Option<String>,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub set_cookies: Option<Vec<SsrSetCookie>>,
    #[serde(default)]
    pub dehydrated: Option<Map<String, Value>>,
}

/// 生成单次请求随机 `cspNonce`（128 位 CSPRNG -> hex）。
pub fn generate_csp_nonce() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| format!("csprng failed: {err}"))?;
    Ok(const_hex::encode(bytes))
}

/// 仅透传已白名单过滤的非敏感协商头，绝不向 JS 暴露 `Authorization`、`Cookie` 等敏感头。
pub fn extract_safe_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        if SAFE_REQUEST_HEADERS.contains(&lower.as_str())
            && let Ok(text) = value.to_str()
        {
            out.insert(lower, text.to_owned());
        }
    }
    out
}

/// 从 `AppCtx`、`RequestContext` 与已注册官方插件装配默认 `KxedSsrContext`。
#[allow(clippy::too_many_arguments)]
pub async fn assemble_default_context(
    ctx: &AppCtx,
    headers: &HeaderMap,
    request_path: Option<&str>,
    query: Option<&str>,
    cookies: &BTreeMap<String, String>,
    csrf_token: Option<String>,
    build_id: &str,
    api_version: u32,
) -> Result<KxedSsrContext, String> {
    let csp_nonce = Some(generate_csp_nonce()?);
    let trace_id = ctx
        .request_context()
        .map(|req| req.request_id().to_owned())
        .unwrap_or_default();

    let (locale, fallback_locale) = resolve_locales(ctx, headers, request_path, query, cookies);
    let identity = ctx.identity();
    let tenant = ctx
        .explicit_tenant()
        .map(|t| t.as_str().to_owned())
        .or_else(|| {
            identity
                .as_ref()
                .and_then(|id| id.tenant().map(str::to_owned))
        });

    let viewer = match &identity {
        Some(id) => {
            let mut roles = Vec::new();
            if let Some(raw) = id.metadata("roles").or_else(|| id.metadata("role")) {
                roles.extend(
                    raw.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                );
            }
            KxedSsrViewer {
                authenticated: true,
                id: Some(id.subject().to_owned()),
                roles,
            }
        }
        None => KxedSsrViewer::default(),
    };

    let flags = resolve_feature_flags(ctx, identity.as_deref(), tenant.as_deref()).await;

    let effective_api = ctx
        .state::<std::sync::Arc<kxed_runtime::procedure::RpcState>>()
        .map(|state| state.api_version())
        .unwrap_or(api_version);

    Ok(KxedSsrContext {
        locale,
        fallback_locale,
        tenant,
        viewer,
        flags,
        trace_id,
        build_id: build_id.to_owned(),
        api_version: effective_api,
        server_only: KxedSsrServerOnly {
            csrf_token,
            csp_nonce,
        },
        plugins: BTreeMap::new(),
    })
}

fn resolve_locales(
    ctx: &AppCtx,
    headers: &HeaderMap,
    request_path: Option<&str>,
    query: Option<&str>,
    cookies: &BTreeMap<String, String>,
) -> (String, String) {
    #[cfg(feature = "i18n")]
    if let Some(setup) = ctx.state::<crate::i18n::LanguageSetup>() {
        let policy = ctx.request_attachment::<kxed_web_site::SitePolicy>();
        let viewer = ctx
            .request_context()
            .and_then(crate::i18n::PreferredLocale::from_request_context);
        let lang = crate::i18n::RequestLanguage::negotiate_for_ssr(
            setup,
            headers,
            request_path,
            query,
            policy.as_deref(),
            viewer.as_deref(),
        );
        return (
            lang.locale().as_str().to_owned(),
            lang.effective_default_locale().as_str().to_owned(),
        );
    }

    let _ = (ctx, request_path, query);
    let cookie_locale = cookies
        .get("locale")
        .or_else(|| cookies.get("kxed_locale"))
        .cloned();
    let header_locale = headers
        .get(kxed_core::http::header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.split([',', ';']).next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let locale = cookie_locale
        .or(header_locale)
        .unwrap_or_else(|| "en".to_owned());
    (locale, "en".to_owned())
}

async fn resolve_feature_flags(
    ctx: &AppCtx,
    identity: Option<&kxed_core::Identity>,
    tenant: Option<&str>,
) -> BTreeMap<String, bool> {
    let flags = BTreeMap::new();
    #[cfg(feature = "settings")]
    let mut flags = flags;
    #[cfg(feature = "settings")]
    if let Some(features) = ctx.state::<crate::settings::Features>() {
        let scope = identity
            .map(|id| format!("{}:{}", id.guard().as_str(), id.subject()))
            .or_else(|| tenant.map(|t| format!("tenant:{t}")));
        if let Ok(entries) = features.list().await {
            for entry in entries {
                let active = match &scope {
                    Some(s) => features
                        .is_active(&entry.name, s)
                        .await
                        .unwrap_or_else(|_| features.is_enabled_sync(&entry.name)),
                    None => features.is_enabled_sync(&entry.name),
                };
                flags.insert(entry.name, active);
            }
        }
        return flags;
    }
    let _ = (ctx, identity, tenant);
    flags
}
