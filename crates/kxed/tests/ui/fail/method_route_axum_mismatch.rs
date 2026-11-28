// `kxed::http::Router::route` 收 kxed 的 `MethodRoute`；axum 的 `get` 返回 `MethodRouter`，两个名字只差一个字母。
// 改法写在报错的 note 里：用 prelude 的 `get`，或把现成的 `MethodRouter` 交给 `MethodRoute::from_axum`。
use kxed::axum::routing::get;
use kxed::http::Router;

async fn list() -> &'static str {
    "notes"
}

fn routes(router: &mut Router) {
    router.route("/notes", get(list));
}

fn main() {}
