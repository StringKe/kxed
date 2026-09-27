use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_pipeline_orders_layers_and_operations_bypass_them() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let retained = Arc::new(Mutex::new(None));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes({
            let retained = retained.clone();
            move |router| {
                router.get("/identity", move |request: RequestContext, ctx: AppCtx| {
                    let retained = retained.clone();
                    async move {
                        assert_eq!(
                            request.request_id(),
                            ctx.request_context().unwrap().request_id()
                        );
                        *retained.lock().unwrap() = Some(request.clone());
                        let actor = kxed::audit::current_actor();
                        format!(
                            "{}|{}|{}:{}",
                            request.request_id(),
                            ctx.identity().unwrap().subject(),
                            actor.actor_type(),
                            actor.id().unwrap_or("")
                        )
                    }
                });
                router.ws("/socket", |socket, _ctx| async move {
                    let actor = kxed::audit::current_actor();
                    let id = actor.id().unwrap_or("");
                    socket
                        .send_text_wait(format!("{}:{id}", actor.actor_type()))
                        .await?;
                    socket.close()?;
                    Ok(())
                });
                // 流式响应体在 handler 返回之后才被 poll。
                router.get("/stream", || async {
                    kxed::axum::body::Body::from_stream(futures_util::stream::once(async {
                        let actor = kxed::audit::current_actor();
                        let id = actor.id().unwrap_or("").to_owned();
                        Ok::<_, std::io::Error>(format!("stream:{}:{id}", actor.actor_type()))
                    }))
                });
            }
        })
        .plugin(AuthPipeline(log.clone()))
        .start()
        .await
        .unwrap();

    assert_eq!(
        http_with_allow(running.http, "/identity", false)
            .await
            .status,
        401
    );
    log.lock().unwrap().clear();
    let response = http_with_allow(running.http, "/identity", true).await;
    assert_eq!(response.status, 200);
    let request_id = response.header("x-request-id").unwrap();
    // 认证 middleware 晚于 admission 写入身份，handler 里的操作者仍是该身份。
    assert!(response
        .body
        .contains(&format!("{request_id}|user-7|user:user-7")));
    assert_eq!(
        *log.lock().unwrap(),
        [
            "security.in",
            "auth.in",
            "hook.in",
            "hook.out",
            "auth.out",
            "security.out"
        ]
    );
    let streamed = http_with_allow(running.http, "/stream", true).await;
    assert!(
        streamed.body.contains("stream:user:user-7"),
        "{}",
        streamed.body
    );

    log.lock().unwrap().clear();
    let rejected = tokio_tungstenite::connect_async(format!("ws://{}/socket", running.http))
        .await
        .unwrap_err();
    assert!(matches!(
        rejected,
        tokio_tungstenite::tungstenite::Error::Http(response)
            if response.status() == kxed::axum::http::StatusCode::UNAUTHORIZED
    ));
    let mut websocket_request = format!("ws://{}/socket", running.http)
        .into_client_request()
        .unwrap();
    websocket_request
        .headers_mut()
        .insert("x-allow", "yes".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(websocket_request)
        .await
        .unwrap();
    let actor = socket.next().await.unwrap().unwrap();
    assert_eq!(actor.to_text().unwrap(), "user:user-7");
    let _ = socket.close(None).await;
    assert!(log.lock().unwrap().contains(&"auth.in"));

    log.lock().unwrap().clear();
    for path in ["/healthz", "/readyz", "/metrics"] {
        let operation = http_with_allow(running.http, path, false).await;
        assert_eq!(operation.status, 200, "{path}");
        assert!(operation.header("x-request-id").is_some(), "{path}");
    }
    assert!(log.lock().unwrap().is_empty());

    let request = retained.lock().unwrap().take().unwrap();
    assert!(request.cancellation().unwrap().is_cancelled());
    assert!(request.state::<ConfigRepository>().is_some());
    running.shutdown().await.unwrap();
    assert!(request.state::<ConfigRepository>().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn readiness_blocks_exactly_public_paths_and_recovers() {
    let health = Arc::new(Mutex::new(None));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/public", || async { "public" });
            router.get("/healthz/extra", || async { "not an operation" });
        })
        .plugin(AuthPipeline(Arc::new(Mutex::new(Vec::new()))))
        .plugin(HealthControl(health.clone()))
        .start()
        .await
        .unwrap();
    let control = health.lock().unwrap().clone().unwrap();
    control.not_ready("dependency unavailable");
    assert_eq!(
        http_with_allow(running.http, "/public", true).await.status,
        503
    );
    assert_eq!(
        http_with_allow(running.http, "/healthz/extra", false)
            .await
            .status,
        503
    );
    assert_eq!(
        http_with_allow(running.http, "/healthz", false)
            .await
            .status,
        200
    );
    assert_eq!(
        http_with_allow(running.http, "/readyz", false).await.status,
        503
    );
    assert_eq!(
        http_with_allow(running.http, "/metrics", false)
            .await
            .status,
        200
    );
    control.ready();
    assert_eq!(
        http_with_allow(running.http, "/public", true).await.status,
        200
    );
    assert_eq!(
        http_with_allow(running.http, "/healthz/extra", false)
            .await
            .status,
        401
    );
    assert_eq!(
        http_with_allow(running.http, "/readyz", false).await.status,
        200
    );
    running.shutdown().await.unwrap();
}

/// 依赖探测降级只摘 LB 流量：`/readyz` 与 `kxed_ready` fail closed，admission 与放置成员身份不变。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_soft_unready_plugin_fails_readiness_but_keeps_admission_open() {
    let health = Arc::new(Mutex::new(None));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/public", || async { "public" });
        })
        .plugin(HealthControl(health.clone()))
        .start()
        .await
        .unwrap();
    let fabric = running.state::<kxed_fabric::FabricHandle>().unwrap();
    let control = health.lock().unwrap().clone().unwrap();
    let kxed_ready = |metrics: &str| {
        metrics
            .lines()
            .find(|line| line.starts_with("kxed_ready "))
            .map(str::to_owned)
    };

    control.not_ready_soft("dependency probe failed");
    let degraded_readyz = http_with_allow(running.http, "/readyz", false).await.status;
    let degraded_metrics = http_with_allow(running.http, "/metrics", false).await.body;
    let degraded_public = http_with_allow(running.http, "/public", false).await.status;
    let degraded_accepting = fabric.is_accepting();
    control.ready();
    let recovered_readyz = http_with_allow(running.http, "/readyz", false).await.status;
    let recovered_metrics = http_with_allow(running.http, "/metrics", false).await.body;
    running.shutdown().await.unwrap();

    assert_eq!(degraded_readyz, 503);
    assert_eq!(
        kxed_ready(&degraded_metrics).as_deref(),
        Some("kxed_ready 0")
    );
    assert_eq!(degraded_public, 200);
    assert!(degraded_accepting);
    assert_eq!(recovered_readyz, 200);
    assert_eq!(
        kxed_ready(&recovered_metrics).as_deref(),
        Some("kxed_ready 1")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn separate_websocket_graph_is_secured_without_main_route_leakage() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().unwrap())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .ws_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/public", || async { "public" });
            router.ws("/socket", |socket, _ctx| async move {
                socket.close()?;
                Ok(())
            });
        })
        .plugin(AuthPipeline(log.clone()))
        .plugin(MainRoutePlugin)
        .start()
        .await
        .unwrap();
    let websocket = running.ws.unwrap();
    assert_eq!(
        http_with_allow(running.http, "/plugin-only", true)
            .await
            .status,
        200
    );
    assert_eq!(
        http_with_allow(websocket, "/plugin-only", true)
            .await
            .status,
        404
    );

    let rejected = tokio_tungstenite::connect_async(format!("ws://{websocket}/socket"))
        .await
        .unwrap_err();
    assert!(matches!(
        rejected,
        tokio_tungstenite::tungstenite::Error::Http(response)
            if response.status() == kxed::axum::http::StatusCode::UNAUTHORIZED
    ));
    log.lock().unwrap().clear();
    let mut request = format!("ws://{websocket}/socket")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("x-allow", "yes".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let _ = socket.close(None).await;
    assert!(log.lock().unwrap().contains(&"auth.in"));
    running.shutdown().await.unwrap();
}
