use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_only_exposes_probe_http() {
    let runtime = test_runtime_config(false, true, true);
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/context", with_context);
            router.ws("/socket", websocket);
        })
        .on_tcp(tcp)
        .on_udp(udp)
        .start()
        .await
        .expect("background start");

    assert_eq!(running.ws, None);
    assert_eq!(running.tcp, None);
    assert_eq!(running.udp, None);
    assert_eq!(http_get(running.http, "/healthz").await.0, 200);
    assert_eq!(http_get(running.http, "/context").await.0, 404);
    running.shutdown().await.expect("background shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_only_exposes_transports_and_task_service() {
    let runtime = test_runtime_config(true, false, false);
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp(tcp)
        .on_udp(udp)
        .start()
        .await
        .expect("public start");

    assert!(running.tcp.is_some());
    assert!(running.udp.is_some());
    running.state::<TaskService>().expect("TaskService");
    running.shutdown().await.expect("public shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_and_udp_listeners_need_a_registered_handler() {
    let runtime = test_runtime_config(true, false, false);
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("public start");

    assert_eq!(running.tcp, None);
    assert_eq!(running.udp, None);
    running.shutdown().await.expect("public shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_context_does_not_cross_app_lifetimes() {
    let (context_tx, context_rx) = tokio::sync::oneshot::channel();
    let context_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(context_tx)));
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let first = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .on_tcp({
            let context_tx = context_tx.clone();
            move |mut socket: Tcp, context: ConnCtx| {
                if let Some(sender) = context_tx.lock().unwrap().take() {
                    let _ = sender.send(context.clone());
                }
                async move {
                    while socket.recv().await?.is_some() {}
                    Ok(())
                }
            }
        })
        .start()
        .await
        .expect("first app");
    let _client = tokio::net::TcpStream::connect(first.tcp.unwrap())
        .await
        .expect("first TCP connect");
    let old_context = context_rx.await.expect("connection context");
    first.shutdown().await.expect("first shutdown");

    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let second = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("second app");
    assert_eq!(
        old_context
            .push(Uid(Bytes::from_static(b"next-app")), Notice { value: 10 })
            .await,
        Err(kxed::PushError::Rejected(Reject::Closed))
    );
    second.shutdown().await.expect("second shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reserved_routes_return_startup_errors_and_release_the_runtime() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let tracked = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/healthz", || async { "user health" });
        })
        .start()
        .await;
    let error = match tracked {
        Ok(running) => {
            running.shutdown().await.expect("unexpected app shutdown");
            panic!("reserved route unexpectedly started")
        }
        Err(error) => error,
    };
    assert!(error.to_string().contains("/healthz is reserved by kxed"));

    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let opaque = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .axum_router(kxed::AxumRouter::new().route("/metrics", get(|| async { "user metrics" })))
        .start()
        .await;
    let error = match opaque {
        Ok(running) => {
            running.shutdown().await.expect("unexpected app shutdown");
            panic!("opaque reserved route unexpectedly started")
        }
        Err(error) => error,
    };
    assert!(error.to_string().contains("reserved by kxed"));

    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("valid app starts after route errors");
    running.shutdown().await.expect("valid app shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn axum_router_merges_with_routes_in_either_order() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/before", || async { "before" });
        })
        .axum_router(kxed::AxumRouter::new().route("/native", get(|| async { "native" })))
        .routes(|router| {
            router.get("/after", || async { "after" });
        })
        .start()
        .await
        .expect("merged routes start");

    assert_eq!(
        http_get(running.http, "/before").await,
        (200, "before".to_owned())
    );
    assert_eq!(
        http_get(running.http, "/native").await,
        (200, "native".to_owned())
    );
    assert_eq!(
        http_get(running.http, "/after").await,
        (200, "after".to_owned())
    );
    running.shutdown().await.expect("merged routes shutdown");
}
