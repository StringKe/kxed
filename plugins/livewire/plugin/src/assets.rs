use super::config::AssetSettings;
use super::{Layout, LivewireRuntime, STYLE_CSS};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::IntoResponse;

/// 资产交付的三层解析，优先级是 local path > binary：先用本地目录覆盖，再按覆盖后
/// 的内容导出，最后把引用前缀交给 Layout。三步都在 build 期完成一次，页面里的 hash
/// 与后续资产请求因此始终同源，代价是改了本地文件要重启进程。
pub(super) fn install(layout: &mut Layout, settings: &AssetSettings) -> Result<(), String> {
    if let Some(dir) = settings.local_dir() {
        let report = layout
            .override_assets_from(dir)
            .map_err(|error| format!("livewire.assets.local_dir is unusable: {error}"))?;
        tracing::info!(
            target: "kxed::livewire",
            scanned = report.scanned(),
            overridden = report.overridden().len(),
            "livewire asset overrides resolved"
        );
    }
    if let Some(dir) = settings.publish_dir() {
        let report = layout
            .publish_assets_to(dir)
            .map_err(|error| format!("livewire.assets.publish_dir is unusable: {error}"))?;
        tracing::info!(
            target: "kxed::livewire",
            published = report.written().len(),
            "livewire assets published"
        );
    }
    if let Some(base_url) = settings.base_url() {
        *layout = std::mem::take(layout).asset_base_url(base_url);
    }
    Ok(())
}

pub(super) async fn layout(
    layout: Layout,
    runtime: std::sync::Arc<LivewireRuntime>,
    asset: String,
) -> axum::response::Response {
    let Some(content) = layout.file(&asset).or_else(|| runtime.asset(&asset)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = if asset.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if asset.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else {
        "application/octet-stream"
    };
    immutable(content, content_type)
}

pub(super) async fn runtime() -> axum::response::Response {
    immutable(kxed_livewire::RUNTIME_JS, "text/javascript; charset=utf-8")
}

pub(super) async fn style() -> axum::response::Response {
    immutable(STYLE_CSS, "text/css; charset=utf-8")
}

fn immutable(body: impl IntoResponse, content_type: &'static str) -> axum::response::Response {
    let mut response = body.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    response
}

#[cfg(test)]
#[path = "assets/tests.rs"]
mod tests;
