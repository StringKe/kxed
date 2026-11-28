//! 编进 binary 的静态资源：mermaid 的浏览器构建，以及文档里相对路径引用的 `docs/images/` 图片。
//! 同源响应满足站点的 CSP（`script-src 'self'`、`img-src 'self'`），镜像里也不需要额外复制这些文件。

use kxed::axum::extract::Path;
use kxed::axum::http::{header, StatusCode};
use kxed::axum::response::{IntoResponse, Response};
use kxed::http::Router;
use kxed::prelude::*;

const CACHE_DAY: &str = "public, max-age=86400";

/// 上游发布的 mermaid 浏览器构建，版本与校验值见 `assets/vendor/README.md`；只有含图示的页面才会请求它。
const MERMAID: &[u8] = include_bytes!("../assets/vendor/mermaid.min.js");

include!(concat!(env!("OUT_DIR"), "/doc_images.rs"));

pub fn routes(router: &mut Router) {
    router
        .route(
            "/vendor/mermaid.min.js",
            get(|| async { served("text/javascript; charset=utf-8", MERMAID) }),
        )
        .route("/images/{*file}", get(doc_image));
}

async fn doc_image(Path(file): Path<String>) -> Response {
    let found = DOC_IMAGES.iter().find(|(name, _)| *name == file);
    match found.and_then(|(name, body)| Some((content_type(name)?, *body))) {
        Some((content_type, body)) => served(content_type, body),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn served(content_type: &'static str, body: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, CACHE_DAY),
        ],
        body,
    )
        .into_response()
}

/// 与 `build.rs` 收集的扩展名一致。
fn content_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1 {
        "svg" => Some("image/svg+xml"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::content_type;

    #[test]
    fn image_names_map_to_content_types() {
        assert_eq!(content_type("model/run.svg"), Some("image/svg+xml"));
        assert_eq!(content_type("a.jpeg"), Some("image/jpeg"));
        assert_eq!(content_type("a.txt"), None);
    }
}
