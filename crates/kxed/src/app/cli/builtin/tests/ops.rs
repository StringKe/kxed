use super::super::drain::DRAIN;
use super::super::probe::{LIVE, READY};
use super::call;
use crate::app::cli::exit::{code_of, UNAVAILABLE, USAGE};
use crate::App;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Router;
use kxed_core::command::ParsedArgs;
use kxed_core::ConfigLoader;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_util::task::AbortOnDropHandle;

async fn spawn_mock_ops(router: Router) -> (SocketAddr, AbortOnDropHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (addr, AbortOnDropHandle::new(handle))
}

#[tokio::test]
async fn probe_ready_and_live_succeed_against_running_app_via_addr_file() {
    let dir = tempfile::tempdir().unwrap();
    let addr_file = dir.path().join("addrs.json");
    let loader = ConfigLoader::testing()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.addr_file", addr_file.display().to_string())
        .unwrap();
    let running = App::new().config(loader.clone()).start().await.unwrap();

    let ready = call(&READY, App::new().config(loader.clone()), ParsedArgs::new()).await;
    assert_eq!(ready.code, 0);
    let json = ready.output.to_json();
    assert_eq!(json["ready"], true);
    assert_eq!(json["status"], 200);
    assert_eq!(json["path"], "/readyz");

    let live = call(&LIVE, App::new().config(loader.clone()), ParsedArgs::new()).await;
    assert_eq!(live.code, 0);
    assert_eq!(live.output.to_json()["path"], "/healthz");

    let drain = call(&DRAIN, App::new().config(loader), ParsedArgs::new()).await;
    assert_eq!(drain.code, 0);
    assert_eq!(drain.output.to_json()["settled"], true);

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn probe_ready_exits_unavailable_on_503_and_wait_recovers() {
    let healthy = Arc::new(AtomicBool::new(false));
    let state = healthy.clone();
    let router = Router::new().route(
        "/readyz",
        get(move || {
            let healthy = state.clone();
            async move {
                if healthy.load(Ordering::Acquire) {
                    (StatusCode::OK, "ready".to_owned())
                } else {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "not ready\nreason: database warming up\n".to_owned(),
                    )
                }
            }
        }),
    );
    let (addr, _server) = spawn_mock_ops(router).await;

    let mut args = ParsedArgs::new();
    args.push("addr", addr.to_string());
    let err = match (READY.run)(App::new().config(ConfigLoader::testing()), args).await {
        Ok(_) => panic!("503 must fail"),
        Err(error) => error,
    };
    assert_eq!(code_of(&err), UNAVAILABLE);
    assert!(err.to_string().contains("database warming up"), "{err}");

    let flipper = healthy.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        flipper.store(true, Ordering::Release);
    });

    let mut wait_args = ParsedArgs::new();
    wait_args.push("addr", addr.to_string());
    wait_args.set_flag("wait");
    wait_args.push("timeout", "2s");
    wait_args.push("interval", "20ms");
    let recovered = call(
        &READY,
        App::new().config(ConfigLoader::testing()),
        wait_args,
    )
    .await;
    assert_eq!(recovered.code, 0);
}

#[tokio::test]
async fn drain_wait_polls_until_in_flight_reaches_zero_and_errors_without_management_bind() {
    let draining = Arc::new(AtomicBool::new(false));
    let in_flight = Arc::new(AtomicUsize::new(2));
    let d_post = draining.clone();
    let f_post = in_flight.clone();
    let d_get = draining.clone();
    let f_get = in_flight.clone();
    let router = Router::new().route(
        "/drain/tasks",
        post(move || {
            let draining = d_post.clone();
            let in_flight = f_post.clone();
            async move {
                draining.store(true, Ordering::Release);
                axum::Json(serde_json::json!({
                    "draining": true,
                    "in_flight": in_flight.load(Ordering::Acquire)
                }))
            }
        })
        .get(move || {
            let draining = d_get.clone();
            let in_flight = f_get.clone();
            async move {
                let current = in_flight.load(Ordering::Acquire);
                if current > 0 {
                    in_flight.fetch_sub(1, Ordering::AcqRel);
                }
                axum::Json(serde_json::json!({
                    "draining": draining.load(Ordering::Acquire),
                    "in_flight": current.saturating_sub(1)
                }))
            }
        }),
    );
    let (addr, _server) = spawn_mock_ops(router).await;

    let mut wait_args = ParsedArgs::new();
    wait_args.push("addr", addr.to_string());
    wait_args.set_flag("wait");
    wait_args.push("timeout", "2s");
    wait_args.push("interval", "15ms");
    let settled = call(
        &DRAIN,
        App::new().config(ConfigLoader::testing()),
        wait_args,
    )
    .await;
    assert_eq!(settled.code, 0);
    let json = settled.output.to_json();
    assert_eq!(json["draining"], true);
    assert_eq!(json["in_flight"], 0);
    assert_eq!(json["settled"], true);

    let err = match (DRAIN.run)(
        App::new().config(ConfigLoader::testing()),
        ParsedArgs::new(),
    )
    .await
    {
        Ok(_) => panic!("missing management bind must error"),
        Err(error) => error,
    };
    assert_eq!(code_of(&err), USAGE);
}
