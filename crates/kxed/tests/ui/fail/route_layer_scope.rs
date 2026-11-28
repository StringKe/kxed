// `map_axum`、`merge_axum` 与 `fallback` 作用于整张 axum 路由图，仅在顶层 `Router` 提供；在 `group` 闭包内调用报编译错误。
// 路由组内仅开放 `layer` 等局部中间件挂载，整图变换需在顶层 `Router` 上调用。
use kxed::http::Router;

fn routes(router: &mut Router) {
    router.group("/admin", |admin| {
        admin.map_axum(|routes| routes);
    });
}

fn main() {}
