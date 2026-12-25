// `kxed::http::Router::route` 收 kxed 的 `MethodRoute`；底层 `kxed_core::http::get` 返回 core `MethodRoute`。
// 改法写在报错的 note 里：用 prelude 的 `get`，或把底层路由交给 `MethodRoute::from_core`。
use kxed::http::Router;
use kxed_core::http::get;

async fn list() -> &'static str {
    "notes"
}

fn routes(router: &mut Router) {
    router.route("/notes", get(list));
}

fn main() {}
