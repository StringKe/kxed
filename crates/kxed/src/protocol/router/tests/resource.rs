//! 资源路由按约定登记 CRUD 路径与路由名，没给的动作不登记。

use crate::protocol::{ResourceRoutes, Router};
use axum::body::Body;
use axum::extract::Path;
use axum::http::{Method, StatusCode};

async fn call(router: &Router, method: Method, path: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .expect("request");
    let mut service = router.inner.clone();
    let response = tower_service::Service::call(&mut service, request)
        .await
        .expect("infallible");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn every_action() -> ResourceRoutes {
    ResourceRoutes::new()
        .index(|| async { "index" })
        .create(|| async { "create" })
        .store(|| async { "store" })
        .show(|Path(id): Path<String>| async move { format!("show {id}") })
        .edit(|Path(id): Path<String>| async move { format!("edit {id}") })
        .update(|Path(id): Path<String>| async move { format!("update {id}") })
        .destroy(|Path(id): Path<String>| async move { format!("destroy {id}") })
}

fn table(router: &Router) -> Vec<(Vec<Method>, &str, Option<&str>)> {
    router
        .route_table()
        .iter()
        .map(|info| {
            (
                info.methods.clone(),
                info.path.as_str(),
                info.name.as_deref(),
            )
        })
        .collect()
}

#[tokio::test]
async fn resource_routes_register_seven_conventional_paths_and_names() {
    let mut router = Router::new();
    router.resource("posts", every_action());
    assert!(
        router.startup_errors.is_empty(),
        "{:?}",
        router.startup_errors
    );
    assert_eq!(
        table(&router),
        [
            (vec![Method::GET], "/posts", Some("posts.index")),
            (vec![Method::GET], "/posts/create", Some("posts.create")),
            (vec![Method::POST], "/posts", Some("posts.store")),
            (vec![Method::GET], "/posts/{id}", Some("posts.show")),
            (vec![Method::GET], "/posts/{id}/edit", Some("posts.edit")),
            (
                vec![Method::PUT, Method::PATCH],
                "/posts/{id}",
                Some("posts.update")
            ),
            (vec![Method::DELETE], "/posts/{id}", Some("posts.destroy")),
        ]
    );
    for (method, path, body) in [
        (Method::GET, "/posts", "index"),
        (Method::GET, "/posts/create", "create"),
        (Method::POST, "/posts", "store"),
        (Method::GET, "/posts/7", "show 7"),
        (Method::GET, "/posts/7/edit", "edit 7"),
        (Method::PUT, "/posts/7", "update 7"),
        (Method::PATCH, "/posts/7", "update 7"),
        (Method::DELETE, "/posts/7", "destroy 7"),
    ] {
        assert_eq!(
            call(&router, method.clone(), path).await,
            (StatusCode::OK, body.to_owned()),
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn resource_routes_skip_actions_that_were_not_given() {
    let mut router = Router::new();
    router.resource(
        "posts",
        ResourceRoutes::new()
            .index(|| async { "index" })
            .show(|Path(id): Path<String>| async move { format!("show {id}") }),
    );
    assert_eq!(
        table(&router),
        [
            (vec![Method::GET], "/posts", Some("posts.index")),
            (vec![Method::GET], "/posts/{id}", Some("posts.show")),
        ]
    );
    assert_eq!(router.route_names().path("posts.destroy"), None);
    for (method, path, status) in [
        (Method::POST, "/posts", StatusCode::METHOD_NOT_ALLOWED),
        (Method::DELETE, "/posts/7", StatusCode::METHOD_NOT_ALLOWED),
        (Method::GET, "/posts/7/edit", StatusCode::NOT_FOUND),
    ] {
        assert_eq!(
            call(&router, method.clone(), path).await.0,
            status,
            "{method} {path}"
        );
    }
}

#[test]
fn resource_routes_in_a_group_take_its_prefix_but_not_into_the_name() {
    let mut router = Router::new();
    router.group("/admin", |admin| {
        admin.resource("posts", ResourceRoutes::new().index(|| async { "index" }));
    });
    assert_eq!(
        table(&router),
        [(vec![Method::GET], "/admin/posts", Some("posts.index"))]
    );
}

#[test]
fn resource_routes_reject_a_name_that_is_not_one_path_segment() {
    for name in ["", "posts/comments", "photos.comments", "{id}"] {
        let mut router = Router::new();
        router.resource(name, ResourceRoutes::new().index(|| async { "index" }));
        assert!(router.route_table().is_empty(), "{name:?}");
        assert!(
            router.startup_errors[0].contains("must be one path segment"),
            "{name:?}: {:?}",
            router.startup_errors
        );
    }
}
