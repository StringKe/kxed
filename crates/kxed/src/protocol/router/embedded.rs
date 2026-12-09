//! `Router` 尾斜杠归一化策略与编译期内嵌静态资产挂载方法。

use super::{Router, TopLevel};
use crate::protocol::http::{EmbeddedAsset, EmbeddedAssets, TrailingSlashPolicy};
use axum::extract::Path;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::IntoResponse;

impl Router<TopLevel> {
    /// 设置公网 HTTP 监听器的尾斜杠归一化策略；默认 [`TrailingSlashPolicy::Strict`]。
    /// 运行时装配在最终 HTTP `Service` 外侧（路由匹配与 `AuthLayer` 之前），显式放行 `/healthz`、`/readyz`、`/metrics`。
    pub fn trailing_slash(&mut self, policy: TrailingSlashPolicy) -> &mut Self {
        self.trailing_slash = policy;
        self
    }

    pub(crate) fn trailing_slash_policy(&self) -> TrailingSlashPolicy {
        self.trailing_slash
    }
}

impl<Scope> Router<Scope> {
    /// 在 `path` 注册单个编译期内嵌静态资产（自动支持 `GET` 与 `HEAD` 及 ETag 304）。
    pub fn embedded_asset(&mut self, path: &str, asset: EmbeddedAsset) -> &mut Self {
        let handler = move |method: Method, headers: HeaderMap| {
            let asset = asset.clone();
            async move { asset.response_for(&method, &headers) }
        };
        self.route(
            path,
            crate::protocol::methods::get(handler.clone()).head(handler),
        )
    }

    /// 在 `prefix` 下挂载一组编译期内嵌静态资产（如 `router.embedded_assets("/assets", assets)`）。
    pub fn embedded_assets(&mut self, prefix: &str, assets: EmbeddedAssets) -> &mut Self {
        let prefix = prefix.trim_end_matches('/');
        if prefix.is_empty() || !prefix.starts_with('/') {
            self.startup_errors.push(format!(
                "embedded_assets prefix {prefix:?} must start with '/' and not be root \"/\""
            ));
            self.last_auth_decl_count = 0;
            return self;
        }
        let before = self.auth_decls.len();
        let wildcard = format!("{prefix}/{{*path}}");
        let assets_wild = assets.clone();
        let wild_handler = move |method: Method, headers: HeaderMap, Path(rel): Path<String>| {
            let assets = assets_wild.clone();
            async move {
                match assets.resolve_with_fallback(&rel) {
                    Some(asset) => asset.response_for(&method, &headers),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
        };
        self.route(
            &wildcard,
            crate::protocol::methods::get(wild_handler.clone()).head(wild_handler),
        );
        let root_handler = move |method: Method, headers: HeaderMap| {
            let assets = assets.clone();
            async move {
                match assets.get("") {
                    Some(asset) => asset.response_for(&method, &headers),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
        };
        self.route(
            prefix,
            crate::protocol::methods::get(root_handler.clone()).head(root_handler),
        );
        self.last_auth_decl_count = self.auth_decls.len().saturating_sub(before);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{header::ETAG, Request};
    use tower_service::Service;

    async fn call_router(mut app: axum::Router, uri: &str) -> axum::response::Response {
        std::future::poll_fn(|cx| {
            <axum::Router as Service<Request<Body>>>::poll_ready(&mut app, cx)
        })
        .await
        .unwrap();
        <axum::Router as Service<Request<Body>>>::call(
            &mut app,
            Request::builder().uri(uri).body(Body::empty()).unwrap(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn router_serves_single_and_prefixed_embedded_assets() {
        let mut router = Router::new();
        router
            .trailing_slash(TrailingSlashPolicy::Trim)
            .embedded_asset(
                "/robots.txt",
                EmbeddedAsset::from_path("robots.txt", b"User-agent: *"),
            )
            .embedded_assets(
                "/assets",
                EmbeddedAssets::new()
                    .file("app.css", b"body{color:red}")
                    .file("index.html", b"<html>ok</html>")
                    .with_index_fallback("index.html"),
            );
        assert_eq!(router.trailing_slash_policy(), TrailingSlashPolicy::Trim);
        let app = router.into_axum().unwrap();

        let resp = call_router(app.clone(), "/robots.txt").await;
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().contains_key(ETAG));
        assert_eq!(
            &to_bytes(resp.into_body(), 1024).await.unwrap()[..],
            b"User-agent: *"
        );

        let css = call_router(app.clone(), "/assets/app.css").await;
        assert_eq!(css.status(), StatusCode::OK);
        assert_eq!(
            &to_bytes(css.into_body(), 1024).await.unwrap()[..],
            b"body{color:red}"
        );

        let root = call_router(app, "/assets").await;
        assert_eq!(root.status(), StatusCode::OK);
        assert_eq!(
            &to_bytes(root.into_body(), 1024).await.unwrap()[..],
            b"<html>ok</html>"
        );
    }

    #[test]
    fn embedded_assets_public_decl_applies_to_both_routes() {
        let mut router = Router::new();
        router
            .require_route_auth_decls()
            .embedded_asset(
                "/robots.txt",
                EmbeddedAsset::from_path("robots.txt", b"User-agent: *"),
            )
            .public("public_robots")
            .embedded_assets(
                "/assets",
                EmbeddedAssets::new()
                    .file("app.css", b"body{color:red}")
                    .file("index.html", b"<html>ok</html>")
                    .with_index_fallback("index.html"),
            )
            .public("public_static_assets");

        assert!(
            router.validate_route_auth_decls().is_ok(),
            "both /assets/{{*path}} and /assets must inherit .public(...): {:?}",
            router.validate_route_auth_decls()
        );
        let decls = router.route_auth_decls();
        assert_eq!(decls.len(), 3);
        assert_eq!(decls[1].0, "/assets/{*path}");
        assert_eq!(
            decls[1].2,
            Some(kxed_core::auth::RouteAuthDecl::Public {
                reason: "public_static_assets".to_owned(),
            })
        );
        assert_eq!(decls[2].0, "/assets");
        assert_eq!(
            decls[2].2,
            Some(kxed_core::auth::RouteAuthDecl::Public {
                reason: "public_static_assets".to_owned(),
            })
        );
        assert!(router.into_axum().is_ok());
    }
}
