use super::super::drain::DRAIN;
use super::super::probe::{LIVE, READY};
use super::call;
use crate::App;
use crate::app::cli::exit::{UNAVAILABLE, USAGE, code_of};
use kxed_core::ConfigLoader;
use kxed_core::command::ParsedArgs;
use kxed_core::http::Router;
use kxed_core::http::StatusCode;
use kxed_core::http::{get, post};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::net::TcpListener;
use tokio_util::task::AbortOnDropHandle;

async fn spawn_mock_ops(router: Router) -> (SocketAddr, AbortOnDropHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = crate::protocol::http::serve_router(listener, router).await;
    });
    (addr, AbortOnDropHandle::new(handle))
}

#[tokio::test]
async fn probe_ready_and_live_succeed_against_running_app_via_addr_file() {
    let dir = tempfile::tempdir().unwrap();
    let addr_file = dir.path().join("addrs.json");
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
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

    let mut wait_args = ParsedArgs::new();
    wait_args.set_flag("wait");
    let drain = call(&DRAIN, App::new().config(loader), wait_args).await;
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
    let outcome = call(&READY, App::new().config(ConfigLoader::testing()), args).await;
    assert_eq!(outcome.code, UNAVAILABLE);
    let json = outcome.output.to_json();
    assert_eq!(json["ready"], false);
    assert_eq!(json["status"], 503);
    assert_eq!(json["reasons"], serde_json::json!(["database warming up"]));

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
    let recovered_json = recovered.output.to_json();
    assert_eq!(recovered_json["ready"], true);
    assert_eq!(recovered_json["status"], 200);
}

#[tokio::test]
async fn probe_requires_exact_http_200_and_reports_structured_failure_on_204_and_503() {
    for code in (200..=299).chain([301, 404, 503]) {
        let status = StatusCode::from_u16(code).unwrap();
        let body = match code {
            200 => "ready",
            503 => "not ready\nreason: dependency down\n",
            _ => "",
        };
        let reply = get(move || async move { (status, body) });
        let router = Router::new()
            .route("/readyz", reply.clone())
            .route("/healthz", reply);
        let (addr, _server) = spawn_mock_ops(router).await;
        for (probe, path) in [(&READY, "/readyz"), (&LIVE, "/healthz")] {
            let mut args = ParsedArgs::new();
            args.push("addr", addr.to_string());
            let outcome = call(probe, App::new().config(ConfigLoader::testing()), args).await;
            assert_eq!(
                outcome.code,
                if code == 200 { 0 } else { UNAVAILABLE },
                "{path} {status}"
            );
            let json = outcome.output.to_json();
            assert_eq!(json["path"], path, "{json}");
            assert_eq!(json["ready"], code == 200, "{json}");
            assert_eq!(json["status"], code, "{json}");
            match code {
                200 => assert_eq!(json["reasons"], serde_json::json!([])),
                503 => assert_eq!(json["reasons"], serde_json::json!(["dependency down"])),
                _ => assert!(
                    json["reasons"][0]
                        .as_str()
                        .unwrap()
                        .contains(&code.to_string()),
                    "{json}"
                ),
            }
        }
    }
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
                kxed_core::http::extract::Json(serde_json::json!({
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
                kxed_core::http::extract::Json(serde_json::json!({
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

#[tokio::test]
async fn drain_resume_409_keeps_default_69_and_allow_shutting_down_returns_zero() {
    use crate::app::cli::exit::UNAVAILABLE;
    use kxed_core::http::delete;

    let router = Router::new().route(
        "/drain/tasks",
        delete(|| async {
            (
                StatusCode::CONFLICT,
                kxed_core::http::extract::Json(serde_json::json!({
                    "draining": true,
                    "in_flight": 1
                })),
            )
        }),
    );
    let (addr, _server) = spawn_mock_ops(router).await;

    // 默认语义不变：HTTP 409 仍返回 UNAVAILABLE（69）。
    let mut default_args = ParsedArgs::new();
    default_args.push("addr", addr.to_string());
    default_args.set_flag("resume");
    let err = match (DRAIN.run)(App::new().config(ConfigLoader::testing()), default_args).await {
        Ok(_) => panic!("409 without --allow-shutting-down must fail"),
        Err(error) => error,
    };
    assert_eq!(code_of(&err), UNAVAILABLE);

    // 显式开启 --allow-shutting-down：HTTP 409 以 0 退出并标明 shutting_down=true。
    let mut allow_args = ParsedArgs::new();
    allow_args.push("addr", addr.to_string());
    allow_args.set_flag("resume");
    allow_args.set_flag("allow-shutting-down");
    let outcome = call(
        &DRAIN,
        App::new().config(ConfigLoader::testing()),
        allow_args,
    )
    .await;
    assert_eq!(outcome.code, 0);
    let json = outcome.output.to_json();
    assert_eq!(json["draining"], true);
    assert_eq!(json["in_flight"], 1);
    assert_eq!(json["shutting_down"], true);
    assert_eq!(json["resumed"], false);

    // 单独传 --allow-shutting-down 不带 --resume 必须报用法错误（64）。
    let mut bad_args = ParsedArgs::new();
    bad_args.push("addr", addr.to_string());
    bad_args.set_flag("allow-shutting-down");
    let usage = match (DRAIN.run)(App::new().config(ConfigLoader::testing()), bad_args).await {
        Ok(_) => panic!("--allow-shutting-down without --resume must fail"),
        Err(error) => error,
    };
    assert_eq!(code_of(&usage), USAGE);
}
