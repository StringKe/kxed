//! `App::axum_router(GrpcRoutes)` 让 `routes` 为每个 gRPC service 列出一行，合入的路由不接管未匹配的 HTTP 路径。

use super::{json_of, rows_at};
use crate::app::cli::builtin::routes::ROUTES;
use crate::app::config_check_tests::runtime_with;
use crate::grpc::GrpcRoutes;
use crate::protocol::get;
use crate::App;
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::command::ParsedArgs;
use serde_json::json;
use std::convert::Infallible;
use std::future::{ready, Ready};
use std::task::{Context, Poll};
use tonic::body::Body;

macro_rules! service {
    ($name:ident, $full:literal) => {
        #[derive(Clone)]
        struct $name;

        impl tonic::server::NamedService for $name {
            const NAME: &'static str = $full;
        }

        impl tower_service::Service<Request<Body>> for $name {
            type Response = Response;
            type Error = Infallible;
            type Future = Ready<Result<Response, Infallible>>;

            fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
                Poll::Ready(Ok(()))
            }

            fn call(&mut self, _: Request<Body>) -> Self::Future {
                ready(Ok($full.into_response()))
            }
        }
    };
}

service!(Greeter, "kxed.test.Greeter");
service!(Archive, "kxed.test.Archive");

fn app() -> App {
    App::new()
        .config(runtime_with(&[]))
        .routes(|router| {
            router.route("/", get(|| async { "home" }));
        })
        .axum_router(GrpcRoutes::new(Greeter).add_service(Archive))
}

#[tokio::test]
async fn routes_lists_one_grpc_row_per_service() {
    let mut json = ParsedArgs::new();
    json.set_flag("json");
    let document = json_of(&ROUTES, app(), json.clone()).await;
    for service in ["kxed.test.Greeter", "kxed.test.Archive"] {
        let rows = rows_at(&document["items"], &format!("/{service}/*"));
        assert_eq!(rows.len(), 1, "{document}");
        assert_eq!(
            (&rows[0]["method"], &rows[0]["kind"], &rows[0]["listener"]),
            (&json!(["POST"]), &json!("grpc"), &json!("http"))
        );
    }
    assert_eq!(document["unexpanded_mounts"], json!([]), "{document}");

    let mut method = json;
    method.push("path", "/kxed.test.Greeter/SayHello");
    let filtered = json_of(&ROUTES, app(), method).await;
    let paths: Vec<&serde_json::Value> = filtered["items"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| &row["path"])
        .collect();
    assert_eq!(paths, [&json!("/kxed.test.Greeter/*")], "{filtered}");
}

async fn call(app: &App, method: Method, path: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .body(axum::body::Body::empty())
        .expect("request");
    let mut service = app.router.inner.clone();
    let response = tower_service::Service::call(&mut service, request)
        .await
        .expect("infallible");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn grpc_routes_serve_their_services_and_leave_other_paths_404() {
    let app = app();
    assert!(
        app.router.startup_errors.is_empty(),
        "{:?}",
        app.router.startup_errors
    );
    assert_eq!(
        call(&app, Method::POST, "/kxed.test.Archive/Store").await,
        (StatusCode::OK, "kxed.test.Archive".to_owned())
    );
    assert_eq!(call(&app, Method::GET, "/").await.1, "home");
    assert_eq!(
        call(&app, Method::POST, "/kxed.test.Missing/Call").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Method::GET, "/missing").await.0,
        StatusCode::NOT_FOUND
    );
}

/// tonic 对同一路径登记两次会 panic；`GrpcRoutes` 在构造时挡下第二次，交给应用后成为启动错误。
#[tokio::test]
async fn grpc_routes_report_a_service_added_twice_as_a_startup_error() {
    let app = App::new().config(runtime_with(&[])).axum_router(
        GrpcRoutes::new(Greeter)
            .add_service(Archive)
            .add_service(Greeter),
    );
    assert_eq!(
        app.router.startup_errors.len(),
        1,
        "{:?}",
        app.router.startup_errors
    );
    assert!(
        app.router.startup_errors[0].contains("gRPC service kxed.test.Greeter more than once"),
        "{:?}",
        app.router.startup_errors
    );
    let error = app
        .start()
        .await
        .err()
        .expect("a duplicate gRPC service fails start");
    assert!(error.to_string().contains("more than once"), "{error}");
}
