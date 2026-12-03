mod inject;
#[cfg(feature = "static-files")]
mod spa;
#[cfg(feature = "static-files")]
mod spa_etag;
#[cfg(feature = "static-files")]
mod spa_match;
#[cfg(all(test, feature = "static-files"))]
mod tests;

pub use inject::{
    inject_spa_html, SpaHeadInjector, SpaInjection, SPA_HEAD_PLACEHOLDER, SPA_STATE_PLACEHOLDER,
};

use crate::runtime::{StaticMount, StaticSpa};
use axum::Router as AxumRouter;

/// 在 HTTP pipeline 套用之前挂进应用 router，静态响应与普通路由经过同一组 Security、Auth 层；
/// 挂载失败（目录不存在等）返回错误，由 Transport start 回滚。
#[cfg(not(feature = "static-files"))]
pub(crate) fn mount(
    router: AxumRouter,
    mounts: &[StaticMount],
    spas: &[StaticSpa],
) -> Result<AxumRouter, String> {
    debug_assert!(
        mounts.is_empty() && spas.is_empty(),
        "config rejects static_files without the feature"
    );
    Ok(router)
}

/// 在 HTTP pipeline 套用之前挂进应用 router，静态响应与普通路由经过同一组 Security、Auth 层；
/// 挂载失败（目录不存在、与业务路由或应用 fallback 冲突）返回错误，由 Transport start 回滚。
#[cfg(feature = "static-files")]
pub(crate) fn mount(
    mut router: AxumRouter,
    mounts: &[StaticMount],
    spas: &[StaticSpa],
) -> Result<AxumRouter, String> {
    use axum::http::header::CACHE_CONTROL;
    use tower_http::services::ServeDir;
    use tower_http::set_header::SetResponseHeaderLayer;
    use tower_layer::Layer;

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
        let mut serve = ServeDir::with_backend(&root, ConfinedBackend::new(root.clone()))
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
        let service = match &mount.cache_control {
            Some(value) => axum::routing::any_service(
                SetResponseHeaderLayer::if_not_present(CACHE_CONTROL, value.clone()).layer(serve),
            ),
            None => axum::routing::any_service(serve),
        };
        router =
            kxed_core::catch_route_conflict(move || router.nest_service(&mount.route, service))
                .map_err(|panic| {
                    format!(
                "static_files.mounts[{index}].route conflicts with an application route: {panic}"
            )
                })?;
    }
    if !spas.is_empty() {
        router = spa::mount(router, spas)?;
    }
    Ok(router)
}

/// tower-http 只拒绝 `..` 等路径组件，不拦根目录内指向根外的符号链接；打开与取元数据前先解析出真实路径，落在根外按不存在处理（404），预压缩变体与目录 index 走同一判定。
#[cfg(feature = "static-files")]
#[derive(Clone)]
pub(super) struct ConfinedBackend {
    root: std::sync::Arc<std::path::Path>,
}

#[cfg(feature = "static-files")]
impl ConfinedBackend {
    pub(super) fn new(root: std::path::PathBuf) -> Self {
        Self { root: root.into() }
    }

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

#[cfg(feature = "static-files")]
impl tower_http::services::fs::Backend for ConfinedBackend {
    type File = tower_http::services::fs::TokioFile;
    type Metadata = std::fs::Metadata;
    type OpenFuture =
        std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<Self::File>> + Send>>;
    type MetadataFuture = std::pin::Pin<
        Box<dyn std::future::Future<Output = std::io::Result<Self::Metadata>> + Send>,
    >;

    fn open(&self, path: std::path::PathBuf) -> Self::OpenFuture {
        let root = self.root.clone();
        Box::pin(async move {
            let resolved = Self::confine(&root, path).await?;
            tower_http::services::fs::TokioBackend.open(resolved).await
        })
    }

    fn metadata(&self, path: std::path::PathBuf) -> Self::MetadataFuture {
        let root = self.root.clone();
        Box::pin(async move {
            let resolved = Self::confine(&root, path).await?;
            tokio::fs::metadata(resolved).await
        })
    }
}
