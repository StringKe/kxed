use crate::web_ssr::cookie::SsrSetCookie;
use kxed_core::AppCtx;
use kxed_runtime::procedure::{
    find as find_procedure, CallMeta, CallRequest, Capabilities, Origin, Session, WireOutput,
};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use url::Url;

const FORBIDDEN_RESPONSE_HEADERS: &[&str] = &[
    "set-cookie",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "host",
    "upgrade",
    "te",
    "trailer",
];

/// 请求作用域内 Procedure 调用可附加的 `Set-Cookie` 收集器（挂在 `RequestContext` 附件上）。
#[derive(Default)]
pub struct SsrResponseCookies {
    cookies: Mutex<Vec<SsrSetCookie>>,
}

impl SsrResponseCookies {
    pub fn push(&self, cookie: SsrSetCookie) {
        self.cookies.lock().push(cookie);
    }

    pub fn take_all(&self) -> Vec<SsrSetCookie> {
        std::mem::take(&mut *self.cookies.lock())
    }
}

/// 供 `Procedure` 或请求钩子在 SSR 调用链路中追加 `Set-Cookie` 响应头。
pub fn push_response_cookie(ctx: &AppCtx, cookie: SsrSetCookie) {
    if let Some(collector) = ctx.request_attachment::<SsrResponseCookies>() {
        collector.push(cookie);
    }
}

#[derive(Clone, Debug, Default)]
pub struct SsrResponseMeta {
    pub status: Option<u16>,
    pub redirect: Option<String>,
    pub head: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub set_cookies: Vec<SsrSetCookie>,
    pub html_attrs: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSsrResponseMeta {
    status: Option<u16>,
    redirect: Option<String>,
    head: Option<String>,
    headers: Option<BTreeMap<String, String>>,
    set_cookies: Option<Vec<SsrSetCookie>>,
    html_attrs: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SsrCallMeta {
    idempotency_key: Option<String>,
    confirmation: Option<String>,
    api_version: Option<u32>,
}

/// 单次 SSR 请求对应的 Rust-JS 四原语桥接状态。
#[derive(Clone)]
pub struct SsrRequestBridge {
    inner: Arc<SsrRequestBridgeInner>,
}

struct SsrRequestBridgeInner {
    app_ctx: AppCtx,
    tokio_handle: tokio::runtime::Handle,
    site_origin: Url,
    trace_id: String,
    default_api_version: u32,
    max_calls: usize,
    call_count: AtomicUsize,
    requires_private_no_store: AtomicBool,
    dehydrated_calls: Mutex<Map<String, Value>>,
    response_meta: Mutex<SsrResponseMeta>,
    cookies_collector: Arc<SsrResponseCookies>,
}

impl SsrRequestBridge {
    pub fn new(
        app_ctx: AppCtx,
        tokio_handle: tokio::runtime::Handle,
        site_origin: Url,
        trace_id: String,
        default_api_version: u32,
        max_calls: usize,
    ) -> Self {
        let cookies_collector = app_ctx
            .request_attachment::<SsrResponseCookies>()
            .unwrap_or_else(|| Arc::new(SsrResponseCookies::default()));
        let authenticated = app_ctx.identity().is_some();
        Self {
            inner: Arc::new(SsrRequestBridgeInner {
                app_ctx,
                tokio_handle,
                site_origin,
                trace_id,
                default_api_version,
                max_calls,
                call_count: AtomicUsize::new(0),
                requires_private_no_store: AtomicBool::new(authenticated),
                dehydrated_calls: Mutex::new(Map::new()),
                response_meta: Mutex::new(SsrResponseMeta::default()),
                cookies_collector,
            }),
        }
    }

    #[allow(dead_code)]
    pub fn trace_id(&self) -> &str {
        &self.inner.trace_id
    }

    pub fn requires_private_no_store(&self) -> bool {
        self.inner.requires_private_no_store.load(Ordering::Acquire)
    }

    pub fn take_dehydrated_calls(&self) -> Map<String, Value> {
        std::mem::take(&mut *self.inner.dehydrated_calls.lock())
    }

    pub fn take_response_meta(&self) -> SsrResponseMeta {
        std::mem::take(&mut *self.inner.response_meta.lock())
    }

    pub fn take_procedure_cookies(&self) -> Vec<SsrSetCookie> {
        self.inner.cookies_collector.take_all()
    }

    /// `__kxed_ssr_call(name, inputJson, metaJson)`：严格沿用当前请求身份经 `Session::open` 进程内调用。
    pub async fn ssr_call(
        &self,
        name: String,
        input_json: String,
        meta_json: String,
    ) -> Result<String, String> {
        let count = self.inner.call_count.fetch_add(1, Ordering::SeqCst) + 1;
        if count > self.inner.max_calls {
            return Err(json_error_string(
                429,
                "web_ssr_calls_exceeded",
                format!(
                    "__kxed_ssr_call exceeded budget of {} calls per render",
                    self.inner.max_calls
                ),
            ));
        }

        let trimmed_input = input_json.trim();
        let (input_val, input_omitted) = if trimmed_input.is_empty() || trimmed_input == "undefined"
        {
            (Value::Null, true)
        } else {
            let parsed: Value = serde_json::from_str(trimmed_input).map_err(|err| {
                json_error_string(400, "invalid_json", format!("invalid inputJson: {err}"))
            })?;
            (parsed, false)
        };
        let canonical_input = serde_json::to_string(&input_val).unwrap_or_else(|_| "null".into());
        let cache_key = format!("{name}:{canonical_input}");

        let call_meta: SsrCallMeta =
            if meta_json.trim().is_empty() || meta_json.trim() == "undefined" {
                SsrCallMeta::default()
            } else {
                serde_json::from_str(&meta_json).map_err(|err| {
                    json_error_string(400, "invalid_json", format!("invalid metaJson: {err}"))
                })?
            };

        if let Some(reg) = find_procedure(&name) {
            if !reg.descriptor.public {
                self.inner
                    .requires_private_no_store
                    .store(true, Ordering::Release);
            }
        }

        let app_ctx = self.inner.app_ctx.clone();
        let default_api_version = self.inner.default_api_version;
        let procedure_name = name.clone();
        let fut = async move {
            let origin = Origin::Remote {
                client_ip: app_ctx.client_ip(),
            };
            let session = Session::open(app_ctx, origin, None, Capabilities::HTTP)?;
            let request = CallRequest::new(procedure_name, input_val)
                .with_omitted_input(input_omitted)
                .with_meta(CallMeta {
                    idempotency_key: call_meta.idempotency_key.map(Into::into),
                    api_version: Some(call_meta.api_version.unwrap_or(default_api_version)),
                    confirmation: call_meta.confirmation.map(Into::into),
                    transport: "http",
                });
            session.call(request).await
        };

        let result = self.inner.tokio_handle.spawn(fut).await.map_err(|err| {
            json_error_string(500, "internal", format!("ssr call panicked: {err}"))
        })?;

        match result {
            Ok(WireOutput::Value(value)) => {
                let encoded = serde_json::to_string(&value).map_err(|err| {
                    json_error_string(
                        500,
                        "encode_failed",
                        format!("serialize output failed: {err}"),
                    )
                })?;
                self.inner.dehydrated_calls.lock().insert(cache_key, value);
                Ok(encoded)
            }
            Ok(WireOutput::Stream(_)) => Err(json_error_string(
                400,
                "rpc_stream_unsupported",
                "streaming procedures cannot be awaited via __kxed_ssr_call",
            )),
            Err(app_err) => {
                let status = app_err.status().as_u16();
                let code = app_err.code().unwrap_or("app_error");
                let msg = if app_err.status().is_server_error() {
                    "internal server error".to_owned()
                } else {
                    app_err.to_string()
                };
                Err(json_error_string(status, code, msg))
            }
        }
    }

    /// `__kxed_ssr_response(metaJson)`：设置状态、安全同源重定向、Head、响应头、Set-Cookie 与 `<html>` 属性。
    pub fn set_response_meta(&self, meta_json: &str) -> Result<(), String> {
        let raw: RawSsrResponseMeta =
            serde_json::from_str(meta_json).map_err(|err| format!("invalid metaJson: {err}"))?;
        let mut meta = self.inner.response_meta.lock();

        if let Some(redirect) = raw.redirect {
            let validated = validate_same_origin_redirect(&redirect, &self.inner.site_origin)?;
            meta.redirect = Some(validated);
            if raw.status.is_none() {
                meta.status = Some(302);
            }
        }
        if let Some(status) = raw.status {
            validate_ssr_status(status, meta.redirect.is_some())?;
            meta.status = Some(status);
        }
        if let Some(head) = raw.head {
            meta.head = Some(head);
        }
        if let Some(headers) = raw.headers {
            for (k, v) in headers {
                validate_safe_response_header(&k, &v)?;
                meta.headers.insert(k, v);
            }
        }
        if let Some(cookies) = raw.set_cookies {
            meta.set_cookies.extend(cookies);
        }
        if let Some(attrs) = raw.html_attrs {
            meta.html_attrs.extend(attrs);
        }
        Ok(())
    }

    pub fn log_console(&self, level: &str, message: &str) {
        let trace_id = &self.inner.trace_id;
        match level {
            "warn" => tracing::warn!(target: "kxed::web_ssr", trace_id = %trace_id, "{message}"),
            "error" => tracing::error!(target: "kxed::web_ssr", trace_id = %trace_id, "{message}"),
            "debug" => tracing::debug!(target: "kxed::web_ssr", trace_id = %trace_id, "{message}"),
            _ => tracing::info!(target: "kxed::web_ssr", trace_id = %trace_id, "{message}"),
        }
    }
}

pub fn validate_ssr_status(status: u16, has_redirect: bool) -> Result<(), String> {
    if matches!(status, 200 | 404 | 410) || (status == 302 && has_redirect) {
        Ok(())
    } else {
        Err(format!(
            "unsupported SSR status {status}; allowed: 200, 404, 410 (or 302 with redirect)"
        ))
    }
}

/// 校验同源安全重定向：仅接受以 `/` 开头的单斜杠相对路径或与站点同源的 HTTP(S) URL。
pub fn validate_same_origin_redirect(target: &str, site_origin: &Url) -> Result<String, String> {
    if target.is_empty() || target.contains(['\r', '\n', '\0']) {
        return Err("redirect target contains invalid characters".to_owned());
    }
    if target.starts_with('/') {
        if target.starts_with("//") || target.starts_with("/\\") {
            return Err("protocol-relative redirect is forbidden".to_owned());
        }
        return Ok(target.to_owned());
    }
    let parsed = Url::parse(target)
        .map_err(|_| "redirect must be relative or same-origin URL".to_owned())?;
    let same_origin = parsed.scheme() == site_origin.scheme()
        && parsed.host_str() == site_origin.host_str()
        && parsed.port_or_known_default() == site_origin.port_or_known_default()
        && parsed.username().is_empty()
        && parsed.password().is_none();
    if !same_origin {
        return Err("cross-origin redirect is forbidden in SSR".to_owned());
    }
    Ok(parsed.to_string())
}

fn validate_safe_response_header(name: &str, value: &str) -> Result<(), String> {
    if name.contains(['\r', '\n', '\0']) || value.contains(['\r', '\n', '\0']) {
        return Err("header contains control characters".to_owned());
    }
    let lower = name.trim().to_ascii_lowercase();
    if FORBIDDEN_RESPONSE_HEADERS.contains(&lower.as_str()) {
        return Err(format!(
            "header {lower} cannot be set via __kxed_ssr_response"
        ));
    }
    Ok(())
}

fn json_error_string(status: u16, code: &str, message: impl Into<String>) -> String {
    serde_json::json!({ "status": status, "error": code, "message": message.into() }).to_string()
}
