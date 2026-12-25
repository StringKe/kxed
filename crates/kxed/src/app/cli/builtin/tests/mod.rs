use super::about::ABOUT;
use super::config::CHECK;
use super::routes::ROUTES;
use super::{Builtin, BuiltinOutcome};
use crate::app::cli::exit::{CONFIG as EX_CONFIG, CONFIG_CODE};
use crate::app::config_check_tests::runtime_with;
use crate::protocol::{Ws, get, post};
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs};
use kxed_core::http::Method;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::middleware::{Next, from_fn};
use serde_json::{Value, json};
use std::net::SocketAddr;

mod ai;
mod builder_overrides;
mod credentials;
mod doctor;
mod group;
#[cfg(feature = "grpc")]
mod grpc;
mod host;
mod ingress;
mod ops;
mod resource;
mod routes_exposure;
mod secret_paths;
mod section_defaults;
mod show;

pub(super) async fn call(builtin: &Builtin, app: App, args: ParsedArgs) -> BuiltinOutcome {
    match (builtin.run)(app, args).await {
        Ok(outcome) => outcome,
        Err(error) => panic!("{} failed: {error:?}", builtin.path.join(" ")),
    }
}

pub(super) async fn json_of(builtin: &Builtin, app: App, args: ParsedArgs) -> Value {
    let outcome = call(builtin, app, args).await;
    assert_eq!(outcome.code, 0);
    outcome.output.to_json()
}

fn rows_at<'a>(rows: &'a Value, path: &str) -> Vec<&'a Value> {
    rows.as_array()
        .expect("table rows")
        .iter()
        .filter(|row| row["path"] == path)
        .collect()
}

#[tokio::test]
async fn config_check_reports_text_or_json_and_exits_78_on_failure() {
    let passing = call(
        &CHECK,
        App::new().config(runtime_with(&[])),
        ParsedArgs::new(),
    )
    .await;
    assert_eq!(passing.code, 0);
    let Output::Text(text) = passing.output else {
        panic!("text report expected");
    };
    assert!(text.starts_with("config check: PASS"), "{text}");

    let mut json = ParsedArgs::new();
    json.set_flag("json");
    let broken = App::new().config(runtime_with(&[(
        "server.http.bind",
        json!("not an address"),
    )]));
    let failing = call(&CHECK, broken, json).await;
    assert_eq!(failing.code, EX_CONFIG);
    let report = failing.output.to_json();
    assert_eq!(report["status"], "FAIL", "{report}");
    assert!(
        !report["errors"].as_array().expect("errors").is_empty(),
        "{report}"
    );
}

#[tokio::test]
async fn offline_commands_report_config_errors_with_the_config_code() {
    let broken = App::new().config(runtime_with(&[(
        "server.http.bind",
        json!("not an address"),
    )]));
    let error = (ABOUT.run)(broken, ParsedArgs::new())
        .await
        .err()
        .expect("about fails on an invalid bind");
    assert_eq!(error.code(), Some(CONFIG_CODE));
}

#[tokio::test]
async fn routes_lists_methods_kinds_and_listeners() {
    let management: SocketAddr = "127.0.0.1:0".parse().expect("addr");
    let app = App::new()
        .config(runtime_with(&[]))
        .management_bind(management)
        .routes(|router| {
            router
                .get("/a", || async { "a" })
                .route(
                    "/b",
                    get(|| async { "b" }).post(|| async { "b" }).name("b.index"),
                )
                .nest_http(
                    "/admin",
                    kxed_core::http::Router::new()
                        .route("/users", kxed_core::http::get(|| async { "users" })),
                )
                .ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
        });
    let table = json_of(&ROUTES, app, ParsedArgs::new()).await;
    assert_eq!(rows_at(&table, "/a")[0]["method"], json!(["GET"]));
    assert_eq!(rows_at(&table, "/b")[0]["method"], json!(["GET", "POST"]));
    assert_eq!(
        (
            &rows_at(&table, "/a")[0]["name"],
            &rows_at(&table, "/b")[0]["name"]
        ),
        (&Value::Null, &json!("b.index"))
    );
    assert_eq!(rows_at(&table, "/admin")[0]["kind"], "mount");
    assert_eq!(rows_at(&table, "/admin")[0]["method"], json!(["*"]));
    let live = rows_at(&table, "/live");
    assert_eq!(
        (&live[0]["kind"], &live[0]["source"]),
        (&json!("ws"), &json!("app"))
    );
    let probe = rows_at(&table, "/healthz");
    assert_eq!(probe.len(), 1, "{table}");
    assert_eq!(probe[0]["listener"], "management");
    assert_eq!(rows_at(&table, "/stat")[0]["listener"], "management");

    let mut prefix = ParsedArgs::new();
    prefix.push("path", "/b");
    let filtered = json_of(&ROUTES, App::new().config(runtime_with(&[])), prefix).await;
    assert!(rows_at(&filtered, "/healthz").is_empty(), "{filtered}");
}

struct Ghost;

impl crate::plugin::Plugin for Ghost {}

/// 只按类型声明的 plugin 没有实例，给不出路由：文本模式在表后说明，`--json` 把它们列在 `unlisted_plugins`。
#[tokio::test]
async fn routes_names_the_declared_plugins_it_cannot_list() {
    let declared = || {
        App::new()
            .config(runtime_with(&[]))
            .declare_plugin::<Ghost>()
    };
    let Output::Table(table) = call(&ROUTES, declared(), ParsedArgs::new()).await.output else {
        panic!("routes renders a table in text mode");
    };
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
    assert!(table.notes()[0].contains("Ghost"), "{:?}", table.notes());

    let mut json = ParsedArgs::new();
    json.set_flag("json");
    let document = json_of(&ROUTES, declared(), json.clone()).await;
    assert_eq!(document["unlisted_plugins"], json!(["Ghost"]));
    assert_eq!(rows_at(&document["items"], "/healthz").len(), 1);

    let registered = || App::new().config(runtime_with(&[])).plugin(Ghost);
    let document = json_of(&ROUTES, registered(), json).await;
    assert_eq!(document["unlisted_plugins"], json!([]));
    let Output::Table(table) = call(&ROUTES, registered(), ParsedArgs::new()).await.output else {
        panic!("routes renders a table in text mode");
    };
    assert!(table.notes().is_empty(), "{:?}", table.notes());
}

/// `ws` 只在会单独绑定时给出地址：要有应用登记的 WebSocket 路由，还要开着公开连接。
#[tokio::test]
async fn about_shows_a_ws_address_only_when_it_is_bound_separately() {
    let ws: SocketAddr = "127.0.0.1:0".parse().expect("addr");
    let live = |router: &mut crate::http::Router| {
        router.ws("/live", |_: Ws| async { Ok::<(), AppErr>(()) });
    };
    let without_routes = App::new().config(runtime_with(&[])).ws_bind(ws);
    let about = json_of(&ABOUT, without_routes, ParsedArgs::new()).await;
    assert_eq!(about["ws"], Value::Null, "{about}");

    let bound = App::new()
        .config(runtime_with(&[]))
        .ws_bind(ws)
        .routes(live);
    let about = json_of(&ABOUT, bound, ParsedArgs::new()).await;
    assert_eq!(about["ws"], "127.0.0.1:0", "{about}");

    let private = App::new()
        .config(runtime_with(&[("server.public.enabled", json!(false))]))
        .ws_bind(ws)
        .routes(live);
    let about = json_of(&ABOUT, private, ParsedArgs::new()).await;
    assert_eq!(about["ws"], Value::Null, "{about}");
}

/// 只在 `start` 里经 `WsRoutes` 登记 WebSocket 路由的 plugin（Livecell 这类），`Plugin::routes` 报出它。
struct Socket;

impl crate::plugin::Plugin for Socket {
    fn routes(
        &self,
        _: &kxed_core::ConfigRepository,
    ) -> crate::plugin::PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(vec![kxed_core::command::RouteInfo::ws("/socket")])
    }
}

/// plugin 的 WebSocket 路由与应用自己的一样决定是否单独绑定：配了 `server.websocket.bind` 时在 ws 监听上，否则在 http 上。
#[tokio::test]
async fn a_plugin_websocket_route_is_bound_like_an_app_route() {
    let separate = || {
        App::new()
            .config(runtime_with(&[(
                "server.websocket.bind",
                json!("127.0.0.1:0"),
            )]))
            .plugin(Socket)
    };
    let about = json_of(&ABOUT, separate(), ParsedArgs::new()).await;
    assert_eq!(about["ws"], "127.0.0.1:0", "{about}");
    let table = json_of(&ROUTES, separate(), ParsedArgs::new()).await;
    assert_eq!(rows_at(&table, "/socket")[0]["listener"], "ws", "{table}");

    let shared = App::new().config(runtime_with(&[])).plugin(Socket);
    let table = json_of(&ROUTES, shared, ParsedArgs::new()).await;
    assert_eq!(rows_at(&table, "/socket")[0]["listener"], "http", "{table}");
}

async fn no_store(request: Request, next: Next) -> Response {
    next.run(request).await
}

#[test]
fn method_route_records_every_chained_method() {
    let route = get(|| async {}).post(|| async {}).layer(from_fn(no_store));
    assert_eq!(route.methods(), [Method::GET, Method::POST]);
    assert_eq!(post(|| async {}).methods(), [Method::POST]);
}

async fn status_of(router: &crate::http::Router, method: Method, path: &str) -> u16 {
    let request = kxed_core::http::Request::builder()
        .method(method)
        .uri(path)
        .body(kxed_core::http::Body::empty())
        .expect("request");
    let service = router.inner.clone();
    let response = service.call_oneshot(request).await;
    response.status().as_u16()
}

/// `any`、`on` 与包进来的底层 `MethodRoute` 都按路径登记：方法表已知时列出方法，否则是 `*`。
#[tokio::test]
async fn any_on_and_wrapped_core_routes_serve_and_are_listed() {
    use crate::protocol::{MethodRoute, any, on};
    use kxed_core::http::MethodFilter;

    let search = MethodFilter::GET.or(MethodFilter::POST);
    let chained = on(search, || async {}).delete(|| async {});
    assert_eq!(
        chained.methods(),
        [Method::GET, Method::POST, Method::DELETE]
    );
    assert!(any(|| async {}).methods().is_empty());
    assert!(any(|| async {}).post(|| async {}).methods().is_empty());

    let mut router = crate::http::Router::new();
    router
        .any("/hook", || async { "hook" })
        .route("/search", on(search, || async { "found" }))
        .route(
            "/file",
            MethodRoute::from_core(kxed_core::http::get(|| async { "file" })),
        );
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    let listed: Vec<(&str, Vec<Method>)> = router
        .route_table()
        .iter()
        .map(|info| (info.path.as_str(), info.methods.clone()))
        .collect();
    assert_eq!(
        listed,
        [
            ("/hook", vec![]),
            ("/search", vec![Method::GET, Method::POST]),
            ("/file", vec![]),
        ]
    );
    for (method, path, status) in [
        (Method::PUT, "/hook", 200),
        (Method::DELETE, "/hook", 200),
        (Method::POST, "/search", 200),
        (Method::PUT, "/search", 405),
        (Method::GET, "/file", 200),
        (Method::POST, "/file", 405),
    ] {
        assert_eq!(
            status_of(&router, method.clone(), path).await,
            status,
            "{method} {path}"
        );
    }
}

#[test]
fn rejected_registrations_are_not_listed() {
    let mut router = crate::http::Router::new();
    router
        .get("/a", || async { "first" })
        .get("/a", || async { "second" })
        .get("/healthz", || async { "shadowed" });
    let paths: Vec<(&str, kxed_core::command::RouteKind)> = router
        .route_table()
        .iter()
        .map(|info| (info.path.as_str(), info.kind))
        .collect();
    assert_eq!(paths, [("/a", kxed_core::command::RouteKind::Http)]);
    assert_eq!(
        router.startup_errors.len(),
        2,
        "{:?}",
        router.startup_errors
    );
}

#[tokio::test]
async fn about_describes_the_build_and_the_effective_configuration() {
    let app = App::new()
        .config(runtime_with(&[]))
        .version("1.2.3")
        .revision("app-0123456789ab");
    let about = json_of(&ABOUT, app, ParsedArgs::new()).await;
    assert_eq!(about["app_version"], "1.2.3");
    assert_eq!(about["revision"], "app-0123456789ab");
    let kxed_rev = about["kxed_revision"].as_str().expect("kxed_revision");
    assert_ne!(kxed_rev, "unknown");
    assert_ne!(kxed_rev, "app-0123456789ab");
    assert_eq!(about["task_storage"], "sqlite");
    assert_eq!(about["http"], "127.0.0.1:0");
    assert_eq!(about["management"], Value::Null);
    let plugins = about["plugins"].as_array().expect("plugins");
    assert!(plugins.iter().any(|name| name == "TaskPlugin"), "{about}");
    let features = about["features"].as_array().expect("features");
    assert_eq!(
        features.iter().any(|name| name == "tls"),
        cfg!(feature = "tls")
    );
}
