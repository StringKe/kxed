// `map_axum`、`merge_axum` 与 `fallback` 改写整张 axum graph，只在顶层的 `Router` 上；写进 `group` 的闭包是编译错误。
// 中间件在顶层与组里都写 `layer`，改写 graph 的调用移到 `group` 之外。
use kxed::http::Router;

fn routes(router: &mut Router) {
    router.group("/admin", |admin| {
        admin.map_axum(|routes| routes);
    });
}

fn main() {}
