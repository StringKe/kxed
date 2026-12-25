//! 带尾斜杠的页面地址永久重定向到无斜杠的规范地址：书签与手输地址常带 `/`，不接住会落进 Panel 的通配 404 或站点根 404。

use kxed_core::http::Router;
use kxed_core::http::extract::OriginalUri;
use kxed_core::http::response::Redirect;
use kxed_core::http::router::get;

/// 给 GET 路由 `path` 登记同名带 `/` 的兄弟路由。根路径与通配路径没有无歧义的斜杠形式，原样返回。
pub(crate) fn canonical<S>(router: Router<S>, path: &str) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    if path == "/" || path.ends_with('/') || path.contains("{*") {
        return router;
    }
    router.route(&format!("{path}/"), get(redirect))
}

async fn redirect(OriginalUri(uri): OriginalUri) -> Redirect {
    // 开头的多个 `/` 收成一个，Location 不会变成协议相对地址。
    let path = format!("/{}", uri.path().trim_matches('/'));
    match uri.query() {
        Some(query) => Redirect::permanent(&format!("{path}?{query}")),
        None => Redirect::permanent(&path),
    }
}
