#[cfg(feature = "static-files")]
mod assets;
mod inject;
#[cfg(feature = "static-files")]
mod serve_dir;
#[cfg(feature = "static-files")]
mod serve_dir_io;
#[cfg(feature = "static-files")]
mod spa;
#[cfg(feature = "static-files")]
mod spa_etag;
#[cfg(feature = "static-files")]
mod spa_match;
#[cfg(all(test, feature = "static-files"))]
mod spa_match_tests;
#[cfg(all(test, feature = "static-files"))]
mod spa_tests;
#[cfg(all(test, feature = "static-files"))]
mod tests;

pub use inject::{
    SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER, SpaHeadInjector, SpaInjection, inject_spa_html,
};
pub use kxed_web_site::AssetManifest;

use crate::server::{StaticMount, StaticSpa};
use kxed_core::http::Router;

/// 在 HTTP pipeline 套用之前挂进应用 router，静态响应与普通路由经过同一组 Security、Auth 层；
/// 挂载失败（目录不存在等）返回错误，由 Transport start 回滚。
#[cfg(not(feature = "static-files"))]
pub(crate) fn mount(
    router: Router,
    mounts: &[StaticMount],
    spas: &[StaticSpa],
) -> Result<(Router, AssetManifest), String> {
    debug_assert!(
        mounts.is_empty() && spas.is_empty(),
        "config rejects static_files without the feature"
    );
    Ok((router, AssetManifest::new()))
}

/// 在 HTTP pipeline 套用之前挂进应用 router，静态响应与普通路由经过同一组 Security、Auth 层；
/// 挂载失败（目录不存在、与业务路由或应用 fallback 冲突）返回错误，由 Transport start 回滚。
#[cfg(feature = "static-files")]
pub(crate) fn mount(
    mut router: Router,
    mounts: &[StaticMount],
    spas: &[StaticSpa],
) -> Result<(Router, AssetManifest), String> {
    use kxed_core::http::middleware::{BoxHttpService, Middleware};
    use kxed_core::http::{Request, any};
    use serve_dir::ServeDir;
    use std::sync::Arc;

    let mut combined_manifest = AssetManifest::new();
    for (index, mount) in mounts.iter().enumerate() {
        let root = std::fs::canonicalize(&mount.dir)
            .ok()
            .filter(|root| root.is_dir())
            .ok_or_else(|| {
                format!(
                    "static_files.mounts[{index}].dir {} is not a readable directory",
                    mount.dir.display()
                )
            })?;
        let mount_manifest = AssetManifest::scan_dir(&mount.route, &root).map_err(|error| {
            format!(
                "static_files.mounts[{index}].dir {} could not be fingerprinted: {error}",
                mount.dir.display()
            )
        })?;
        combined_manifest.merge(mount_manifest.clone());
        let mut serve = ServeDir::new(root)
            .append_index_html_on_directories(mount.index_html)
            .redirect_path_prefix(mount.route.clone());
        if mount.precompressed_gzip {
            serve = serve.precompressed_gzip();
        }
        if mount.precompressed_br {
            serve = serve.precompressed_br();
        }
        if mount.precompressed_zstd {
            serve = serve.precompressed_zstd();
        }
        let layer = assets::AssetCacheLayer::new(
            mount.route.clone(),
            Arc::new(mount_manifest),
            mount.cache_control.clone(),
        );
        let prefix = mount.route.clone();
        let inner = BoxHttpService::from_fn(move |req: Request| {
            let serve = serve.clone();
            async move { serve.serve_request(req).await }
        });
        let cached = layer.wrap(inner);
        let wrapped = BoxHttpService::from_fn(move |mut req: Request| {
            let cached = cached.clone();
            let prefix = prefix.clone();
            async move {
                if let Some(stripped) = strip_mount_prefix(req.uri(), &prefix) {
                    *req.uri_mut() = stripped;
                }
                cached.call(req).await
            }
        });
        let route_exact = mount.route.clone();
        let trimmed = mount.route.trim_end_matches('/');
        let route_slash = (!trimmed.is_empty()).then(|| format!("{trimmed}/"));
        let route_wild = format!("{trimmed}/{{*rest}}");
        let wrapped_exact = wrapped.clone();
        let wrapped_slash = wrapped.clone();
        router = kxed_core::catch_route_conflict(move || {
            let exact_svc = wrapped_exact;
            let exact_fallback = exact_svc.clone();
            let mut r = router.route(
                &route_exact,
                kxed_core::http::on(kxed_core::http::MethodFilter::all(), move |req: Request| {
                    let svc = exact_svc.clone();
                    async move { svc.call(req).await }
                })
                .fallback(move |req: Request| {
                    let svc = exact_fallback.clone();
                    async move { svc.call(req).await }
                }),
            );
            if let Some(slash) = route_slash {
                r = r.route(
                    &slash,
                    any(move |req: Request| {
                        let svc = wrapped_slash.clone();
                        async move { svc.call(req).await }
                    }),
                );
            }
            r.route(
                &route_wild,
                any(move |req: Request| {
                    let svc = wrapped.clone();
                    async move { svc.call(req).await }
                }),
            )
        })
        .map_err(|panic| {
            format!(
                "static_files.mounts[{index}].route conflicts with an application route: {panic}"
            )
        })?;
    }
    if !spas.is_empty() {
        router = spa::mount(router, spas)?;
    }
    Ok((router, combined_manifest))
}

#[cfg(feature = "static-files")]
fn strip_mount_prefix(uri: &kxed_core::http::Uri, prefix: &str) -> Option<kxed_core::http::Uri> {
    let prefix = prefix.trim_end_matches('/');
    let rest = if prefix.is_empty() {
        uri.path()
    } else {
        uri.path().strip_prefix(prefix).unwrap_or(uri.path())
    };
    let new_path = if rest.is_empty() { "/" } else { rest };
    let pq = match uri.query() {
        Some(q) => format!("{new_path}?{q}"),
        None => new_path.to_owned(),
    };
    let mut parts = uri.clone().into_parts();
    parts.path_and_query = Some(pq.parse().ok()?);
    kxed_core::http::Uri::from_parts(parts).ok()
}

#[cfg(feature = "static-files")]
pub(super) fn decode_path_segment(segment: &str) -> Option<String> {
    let decoded = kxed_utils::codec::decode_url_component_strict(segment).ok()?;
    if decoded.is_empty()
        || decoded == "."
        || decoded == ".."
        || decoded.contains(['/', '\\', '\0'])
    {
        return None;
    }
    Some(decoded)
}

/// 打开与取元数据前先解析出真实路径，落在根外按不存在处理（404），预压缩变体与目录 index 走同一判定。
#[cfg(feature = "static-files")]
#[derive(Clone)]
pub(super) struct ConfinedBackend;

#[cfg(feature = "static-files")]
impl ConfinedBackend {
    pub(super) async fn confine(
        root: &std::path::Path,
        path: std::path::PathBuf,
    ) -> std::io::Result<std::path::PathBuf> {
        let resolved = tokio::fs::canonicalize(&path).await?;
        if resolved.starts_with(root) {
            Ok(resolved)
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }
}
