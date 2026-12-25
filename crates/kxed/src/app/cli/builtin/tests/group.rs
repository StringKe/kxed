//! 路由分组：组内路由逐条进路由表，组级中间件只包组内匹配到的 HTTP 路由，`routes` 对挂载行说明它没有展开。

use super::super::routes::ROUTES;
use super::{call, json_of};
use crate::app::config_check_tests::runtime_with;
use crate::http::Router;
use crate::protocol::{Ws, get};
use crate::{App, AppErr};
use kxed_core::command::{Output, ParsedArgs, RouteKind};
use kxed_core::http::Body;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::middleware::{Next, from_fn};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde_json::json;

async fn deny(_request: Request, _next: Next) -> Response {
    StatusCode::IM_A_TEAPOT.into_response()
}

async fn mark(name: &'static str, mut request: Request, next: Next) -> Response {
    request
        .headers_mut()
        .append("x-seen", HeaderValue::from_static(name));
    next.run(request).await
}

async fn first(request: Request, next: Next) -> Response {
    mark("first", request, next).await
}

async fn second(request: Request, next: Next) -> Response {
    mark("second", request, next).await
}

async fn seen(headers: HeaderMap) -> String {
    let marks: Vec<&str> = headers
        .get_all("x-seen")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    marks.join(",")
}

async fn accept(_socket: Ws) -> Result<(), AppErr> {
    Ok(())
}

async fn send(router: &Router, method: Method, path: &str) -> (u16, String) {
    let request = kxed_core::http::Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    let mut service = router.inner.clone();
    let response = service.call_oneshot(request).await;
    let status = response.status().as_u16();
    let body = kxed_core::http::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn listed(router: &Router) -> Vec<(&str, Vec<Method>, RouteKind)> {
    router
        .route_table()
        .iter()
        .map(|info| (info.path.as_str(), info.methods.clone(), info.kind))
        .collect()
}

#[tokio::test]
async fn grouped_routes_are_listed_one_by_one_and_served_under_the_prefix() {
    let mut router = Router::new();
    router
        .get("/", || async { "index" })
        .group("/admin", |admin| {
            admin
                .get("/", || async { "dashboard" })
                .route(
                    "/users",
                    get(|| async { "users" }).post(|| async { "created" }),
                )
                .group("/reports", |reports| {
                    reports.get("/{id}", || async { "report" });
                })
                .ws("/live", accept);
        })
        .group("/v1", |v1| {
            v1.get("/healthz", || async { "v1" });
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    assert_eq!(
        listed(&router),
        [
            ("/", vec![Method::GET], RouteKind::Http),
            ("/admin", vec![Method::GET], RouteKind::Http),
            (
                "/admin/users",
                vec![Method::GET, Method::POST],
                RouteKind::Http
            ),
            ("/admin/reports/{id}", vec![Method::GET], RouteKind::Http),
            ("/admin/live", vec![Method::GET], RouteKind::Ws),
            ("/v1/healthz", vec![Method::GET], RouteKind::Http),
        ]
    );
    let sockets: Vec<&str> = router.ws.iter().map(|route| route.path.as_str()).collect();
    assert_eq!(sockets, ["/admin/live"]);
    for (method, path, status, body) in [
        (Method::GET, "/admin", 200, "dashboard"),
        (Method::POST, "/admin/users", 200, "created"),
        (Method::GET, "/admin/reports/7", 200, "report"),
        (Method::GET, "/v1/healthz", 200, "v1"),
        (Method::PUT, "/admin/users", 405, ""),
        (Method::GET, "/users", 404, ""),
    ] {
        assert_eq!(
            send(&router, method.clone(), path).await,
            (status, body.to_owned()),
            "{method} {path}"
        );
    }
}

/// 中间件写在路由之前也包住整组，嵌套的组一并包住；组外路由与未匹配的路径不经过它。
#[tokio::test]
async fn a_group_layer_wraps_only_the_matched_routes_of_its_group() {
    let mut router = Router::new();
    router
        .get("/open", || async { "open" })
        .group("/admin", |admin| {
            admin
                .layer(from_fn(deny))
                .get("/users", || async { "users" })
                .group("/deep", |deep| {
                    deep.get("/x", || async { "x" });
                });
        })
        .group("", |marked| {
            marked
                .layer(from_fn(first))
                .get("/order", seen)
                .layer(from_fn(second));
        });
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    for (path, status) in [
        ("/open", 200),
        ("/admin/users", 418),
        ("/admin/deep/x", 418),
        ("/admin/missing", 404),
    ] {
        assert_eq!(send(&router, Method::GET, path).await.0, status, "{path}");
    }
    assert_eq!(
        send(&router, Method::GET, "/order").await,
        (200, "first,second".to_owned()),
        "layers run in the order they are written"
    );
}

type InvalidGroup = (&'static str, fn(&mut Router));

#[test]
fn invalid_groups_become_startup_errors_instead_of_panics() {
    let cases: [InvalidGroup; 12] = [
        ("must be empty or start with '/'", |router| {
            router.group("admin", |_| {});
        }),
        ("must be empty or start with '/'", |router| {
            router.group("/admin/", |_| {});
        }),
        (
            "route group /admin: path \"users\" must start with '/'",
            |router| {
                router.group("/admin", |admin| {
                    admin.get("users", || async {});
                });
            },
        ),
        (
            "route group /admin: path \"live\" must start with '/'",
            |router| {
                router.group("/admin", |admin| {
                    admin.ws("live", accept);
                });
            },
        ),
        (
            "route group /admin: path \"api\" must start with '/'",
            |router| {
                router.group("/admin", |admin| {
                    admin.nest_http("api", kxed_core::http::Router::new());
                });
            },
        ),
        ("conflicting HTTP route /admin/users", |router| {
            router.group("/admin", |admin| {
                admin.get("/users", || async {}).get("/users", || async {});
            });
        }),
        ("conflicting route group /admin", |router| {
            router
                .get("/admin/users", || async {})
                .group("/admin", |admin| {
                    admin.get("/users", || async {});
                });
        }),
        ("route group /empty has a layer but no routes", |router| {
            router.group("/empty", |empty| {
                empty.layer(from_fn(deny));
            });
        }),
        ("route group /admin panicked", |router| {
            router.group("/admin", |admin| {
                admin.route("/users", get(|| async {}).get(|| async {}));
            });
        }),
        ("never runs on a WebSocket route", |router| {
            router.group("/admin", |admin| {
                admin.layer(from_fn(deny)).ws("/live", accept);
            });
        }),
        ("/healthz is reserved by kxed", |router| {
            router.group("", |root| {
                root.get("/healthz", || async {});
            });
        }),
        ("duplicate WebSocket route /live", |router| {
            router.ws("/live", accept).group("", |root| {
                root.ws("/live", accept);
            });
        }),
    ];
    for (expected, register) in cases {
        let mut router = Router::new();
        register(&mut router);
        assert_eq!(
            router.startup_errors.len(),
            1,
            "{expected}: {:?}",
            router.startup_errors
        );
        assert!(
            router.startup_errors[0].contains(expected),
            "{expected}: {:?}",
            router.startup_errors
        );
    }
}

/// 漏写前导 `/` 在顶层、空前缀的组与带前缀的组里是同一句报错，不借用路由冲突的说法；出错的登记都不生效。
#[test]
fn a_path_without_a_leading_slash_reads_the_same_everywhere() {
    let mut router = Router::new();
    router
        .get("users", || async {})
        .ws("live", accept)
        .nest_http("api", kxed_core::http::Router::new())
        .get("", || async {})
        .group("", |root| {
            root.get("orders", || async {});
        })
        .group("/admin", |admin| {
            admin.get("roles", || async {});
        });
    assert_eq!(
        router.startup_errors,
        [
            "path \"users\" must start with '/', for example \"/users\"",
            "path \"live\" must start with '/', for example \"/live\"",
            "path \"api\" must start with '/', for example \"/api\"",
            "path \"\" must start with '/', for example \"/\"",
            "path \"orders\" must start with '/', for example \"/orders\"",
            "route group /admin: path \"roles\" must start with '/', for example \"/roles\"",
        ]
    );
    assert!(listed(&router).is_empty());
}

/// `--path` 落在挂载之下时保留那一行挂载：其下的路由没有展开，要找的可能正在里面。
#[tokio::test]
async fn routes_keeps_the_mount_that_may_serve_a_path_and_says_it_is_not_expanded() {
    let app = || {
        App::new().config(runtime_with(&[])).routes(|router| {
            router
                .group("/admin", |admin| {
                    admin.get("/users", || async { "users" });
                })
                .nest_http(
                    "/legacy",
                    kxed_core::http::Router::new()
                        .route("/orders", kxed_core::http::get(|| async { "orders" })),
                );
        })
    };
    let mut legacy = ParsedArgs::new();
    legacy.push("path", "/legacy/orders");
    let Output::Table(table) = call(&ROUTES, app(), legacy.clone()).await.output else {
        panic!("routes renders a table in text mode");
    };
    let paths: Vec<String> = table
        .rows()
        .iter()
        .map(|row| row[1].text().to_string())
        .collect();
    assert_eq!(paths, ["/legacy"]);
    assert_eq!(table.notes().len(), 1, "{:?}", table.notes());
    assert!(
        table.notes()[0].contains("(/legacy) are not listed"),
        "{:?}",
        table.notes()
    );
    legacy.set_flag("json");
    let document = json_of(&ROUTES, app(), legacy).await;
    assert_eq!(document["unexpanded_mounts"], json!(["/legacy"]));

    let mut grouped = ParsedArgs::new();
    grouped.push("path", "/admin/users");
    grouped.set_flag("json");
    let document = json_of(&ROUTES, app(), grouped).await;
    assert_eq!(document["unexpanded_mounts"], json!([]));
    assert_eq!(
        document["items"],
        json!([{"method": ["GET"], "path": "/admin/users", "name": null, "kind": "http", "source": "app", "listener": "http"}])
    );
}
