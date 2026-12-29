//! 授权声明清单：组、域名组与挂载进来的底层路由树都进清单，声明只标记紧前面那一次注册。

use super::super::{ResourceRoutes, RouteGroup, Router};
use kxed_core::http::Router as CoreRouter;

async fn ok() -> &'static str {
    "ok"
}

/// 清单里的路径与是否已声明。
fn listed(router: &Router) -> Vec<(&str, bool)> {
    router
        .route_auth_decls()
        .iter()
        .map(|(path, _, decl)| (path.as_str(), decl.is_some()))
        .collect()
}

fn scoped_routes(declare: fn(&mut RouteGroup)) -> Router {
    let mut router = Router::new();
    router
        .require_route_auth_decls()
        .group("/admin", |admin| {
            declare(admin.get("/users", ok));
            admin.group("/reports", |reports| declare(reports.get("/daily", ok)));
        })
        .host("A.example.com", |site| declare(site.get("/home", ok)))
        .hosts(&["b.example.com", "c.example.com"], |site| {
            site.group("/api", |api| declare(api.get("/items", ok)));
        })
        .host_from_config("routing.ingest_host", |site| {
            declare(site.post("/ingest", ok));
        })
        .host_pattern("{slug}.example.com", |site| declare(site.get("/shop", ok)));
    router
}

#[test]
fn routes_in_groups_and_hosts_are_listed_and_required() {
    let undeclared = scoped_routes(|_| {});
    let errors = undeclared
        .validate_route_auth_decls()
        .expect_err("undeclared routes in groups must fail");
    let expected = [
        "GET /admin/users",
        "GET /admin/reports/daily",
        "GET host \"a.example.com\" /home",
        "GET hosts [\"b.example.com\", \"c.example.com\"] /api/items",
        "POST host_from_config(\"routing.ingest_host\") /ingest",
        "GET host_pattern \"{slug}.example.com\" /shop",
    ];
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
    for route in expected {
        let label = format!("`{route}` is missing RouteAuthDecl");
        assert!(
            errors.iter().any(|error| error.contains(&label)),
            "{label}: {errors:?}"
        );
    }

    let declared = scoped_routes(|router| {
        router.public("demo");
    });
    assert_eq!(declared.validate_route_auth_decls(), Ok(()));
    assert!(
        declared.startup_errors.is_empty(),
        "{:?}",
        declared.startup_errors
    );
}

/// 写在组、域名组、WebSocket 或 fallback 后面的声明是启动错误，不会悄悄标到更早的那条路由上。
#[test]
fn a_declaration_after_something_other_than_a_route_is_a_startup_error() {
    type Register = fn(&mut Router);
    let cases: [(&str, Register); 4] = [
        ("group", |router| {
            router.group("/admin", |admin| {
                admin.get("/users", ok);
            });
        }),
        ("host", |router| {
            router.host("a.example.com", |site| {
                site.get("/home", ok);
            });
        }),
        ("ws", |router| {
            router.ws("/ws", |_ws| async { Ok(()) });
        }),
        ("fallback", |router| {
            router.fallback(ok);
        }),
    ];
    for (name, register) in cases {
        let mut router = Router::new();
        router.get("/first", ok);
        register(&mut router);
        router.public("misplaced");
        assert!(
            listed(&router).iter().all(|(_, declared)| !declared),
            "{name}: {:?}",
            router.route_auth_decls()
        );
        assert!(
            router
                .startup_errors
                .iter()
                .any(|error| error.contains("must directly follow an HTTP route")),
            "{name}: {:?}",
            router.startup_errors
        );
    }
}

/// 底层路由树按挂载后的完整路径逐条进清单，紧跟的一条声明覆盖这次挂进来的全部路径。
#[test]
fn mounted_core_routers_are_listed_by_path_and_share_one_declaration() {
    let core = || {
        CoreRouter::new()
            .route("/", kxed_core::http::get(ok))
            .route("/daily", kxed_core::http::get(ok))
    };
    let mut router = Router::new();
    router
        .require_route_auth_decls()
        .get("/first", ok)
        .group("/admin", |admin| {
            admin.nest_http("/reports", core()).public("demo");
        })
        .merge_http(CoreRouter::new().route("/merged", kxed_core::http::get(ok)))
        .map_http(|inner| inner.route("/mapped", kxed_core::http::get(ok)))
        .public("demo");
    assert_eq!(
        listed(&router),
        [
            ("/first", false),
            ("/admin/reports", true),
            ("/admin/reports/daily", true),
            ("/merged", false),
            ("/mapped", true),
        ]
    );
    let error = router.into_http().expect_err("undeclared routes must fail");
    for route in ["GET /first", "* /merged"] {
        assert!(error.contains(&format!("`{route}` is missing")), "{error}");
    }
}

#[test]
fn a_declaration_after_a_resource_covers_every_action() {
    let mut router = Router::new();
    router
        .resource("posts", ResourceRoutes::new().index(ok).store(ok).show(ok))
        .public("demo");
    assert_eq!(
        listed(&router),
        [("/posts", true), ("/posts", true), ("/posts/{id}", true)]
    );
}
