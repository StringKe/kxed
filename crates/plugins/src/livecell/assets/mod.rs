use super::config::AssetConfig;
use super::{Layout, LivecellRuntime, STYLE_CSS};
use kxed_core::AppErr;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, HeaderValue, StatusCode, header};
use kxed_core::plugin::{PluginBuild, PluginResult};
use std::sync::OnceLock;

/// 资产交付的三层解析，优先级是 local path > binary：先用本地目录覆盖，再按覆盖后的内容导出，最后把引用前缀交给 Layout。
/// 三步都在 build 期完成一次，页面里的 hash 与后续资产请求始终同源，修改本地文件需重启进程生效。
pub(super) fn install(layout: &mut Layout, settings: &AssetConfig) -> Result<(), String> {
    check(settings)?;
    if let Some(dir) = settings.local_dir() {
        let report = layout
            .override_assets_from(dir)
            .map_err(|error| format!("livecell.assets.local_dir is unusable: {error}"))?;
        tracing::info!(
            target: "kxed::livecell",
            scanned = report.scanned(),
            overridden = report.overridden().len(),
            "livecell asset overrides resolved"
        );
    }
    if let Some(dir) = settings.publish_dir() {
        let report = layout
            .publish_assets_to(dir)
            .map_err(|error| format!("livecell.assets.publish_dir is unusable: {error}"))?;
        tracing::info!(
            target: "kxed::livecell",
            published = report.written().len(),
            "livecell assets published"
        );
    }
    if let Some(base_url) = settings.base_url() {
        *layout = std::mem::take(layout).with_asset_base_url(base_url);
    }
    Ok(())
}

/// `install` 之后按生效的 Layout（endpoint、本地覆盖、资产前缀、`with_head` 与 `title_suffix`）发布完整 `StaticLayout`，
/// 供账户中心、Fly 导入页与首屏失败页通过 `Layout::static_document` 共享同一份文档底座。
pub(super) fn install_with_head(
    ctx: &mut PluginBuild,
    layout: &mut Layout,
    endpoint: &str,
    settings: &AssetConfig,
) -> PluginResult {
    install(layout, settings)?;
    let layout = layout.clone().with_endpoint(endpoint);
    ctx.provide(StaticLayout(layout))?;
    Ok(())
}

/// 已完成资产覆盖与 endpoint 绑定的完整 `Layout`，供所有无 WebSocket 连接的静态 SSR 页面复用。
#[derive(Clone)]
pub(crate) struct StaticLayout(pub(crate) Layout);

/// 只看配置就能判定的部分：两个目录存在且是目录。文件内容与写权限要真正读写才知道，留在 `install`。
pub(super) fn check(settings: &AssetConfig) -> Result<(), String> {
    let usable = |key: &str, dir: Option<&std::path::Path>| match dir {
        Some(dir) => kxed_livecell::check_asset_directory(dir)
            .map_err(|error| format!("livecell.assets.{key} is unusable: {error}")),
        None => Ok(()),
    };
    usable("local_dir", settings.local_dir())?;
    usable("publish_dir", settings.publish_dir())
}

pub(super) async fn layout(
    layout: Layout,
    runtime: std::sync::Arc<LivecellRuntime>,
    asset: String,
) -> kxed_core::http::response::Response {
    let Some(content) = layout.file(&asset).or_else(|| runtime.asset(&asset)) else {
        return AppErr::not_found()
            .with_code("livecell_asset_not_found")
            .into_response();
    };
    let content_type = if asset.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if asset.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if asset.ends_with(".svg") {
        "image/svg+xml; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    immutable(content, content_type)
}

/// URL 不带内容 hash，发布新构建后内容可能变化：带 ETag 并要求每次重新验证，命中 `If-None-Match` 返回 304。
pub(super) async fn runtime(headers: HeaderMap) -> kxed_core::http::response::Response {
    static ETAG: OnceLock<HeaderValue> = OnceLock::new();
    let etag = ETAG.get_or_init(|| static_etag(kxed_livecell::RUNTIME_JS));
    revalidated(
        &headers,
        kxed_livecell::RUNTIME_JS,
        "text/javascript; charset=utf-8",
        etag,
    )
}

pub(super) async fn style(headers: HeaderMap) -> kxed_core::http::response::Response {
    static ETAG: OnceLock<HeaderValue> = OnceLock::new();
    let etag = ETAG.get_or_init(|| static_etag(STYLE_CSS));
    revalidated(&headers, STYLE_CSS, "text/css; charset=utf-8", etag)
}

pub(super) async fn favicon(headers: HeaderMap) -> kxed_core::http::response::Response {
    static ETAG: OnceLock<HeaderValue> = OnceLock::new();
    let etag = ETAG.get_or_init(|| static_etag(kxed_livecell::FAVICON_SVG));
    revalidated(
        &headers,
        kxed_livecell::FAVICON_SVG,
        "image/svg+xml; charset=utf-8",
        etag,
    )
}

fn static_etag(content: &str) -> HeaderValue {
    let tag = format!("\"{:016x}\"", kxed_livecell::content_hash(content));
    HeaderValue::from_str(&tag).expect("hex ETag is valid header value")
}

fn if_none_match_hit(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(expected) = etag.to_str() else {
        return false;
    };
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|raw| raw.split(','))
        .map(str::trim)
        .any(|candidate| {
            candidate == "*"
                || candidate == expected
                || candidate.strip_prefix("W/") == Some(expected)
        })
}

fn revalidated(
    headers: &HeaderMap,
    body: &'static str,
    content_type: &'static str,
    etag: &HeaderValue,
) -> kxed_core::http::response::Response {
    if if_none_match_hit(headers, etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        response.headers_mut().insert(header::ETAG, etag.clone());
        return response;
    }
    let mut response = cached(body, content_type, "no-cache");
    response.headers_mut().insert(header::ETAG, etag.clone());
    response
}

fn immutable(
    body: impl IntoResponse,
    content_type: &'static str,
) -> kxed_core::http::response::Response {
    cached(body, content_type, "public, max-age=31536000, immutable")
}

fn cached(
    body: impl IntoResponse,
    content_type: &'static str,
    cache_control: &'static str,
) -> kxed_core::http::response::Response {
    let mut response = body.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response
}

#[cfg(test)]
mod tests;
