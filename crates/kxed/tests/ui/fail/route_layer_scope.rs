// `layer` 只在 `group` 闭包拿到的 `RouteGroup` 上，`map_axum` 只在顶层的 `Router` 上：写错位置是编译错误。
// 改法是把 `layer` 写进 `group` 的闭包，包住全部路由用顶层的 `map_axum(|routes| routes.layer(..))`。
use kxed::axum::extract::Request;
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::Response;
use kxed::http::Router;

async fn audit(request: Request, next: Next) -> Response {
    next.run(request).await
}

fn routes(router: &mut Router) {
    router.layer(from_fn(audit));
    router.group("/admin", |admin| {
        admin.map_axum(|routes| routes);
    });
}

fn main() {}
