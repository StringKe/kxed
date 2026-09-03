#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_listener_isolates_metrics_and_health_from_public_http() {
    let runtime = test_runtime_config(true, true, true);
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");
    let public_addr = running.http_addr();
    let mgmt_addr = running
        .management_addr()
        .expect("management listener should be bound");

    assert_eq!(http_get(public_addr, "/api/hello").await.0, 200);

    let (mgmt_health_code, mgmt_health_body) = http_get(mgmt_addr, "/healthz").await;
    assert_eq!(mgmt_health_code, 200);
    assert_eq!(mgmt_health_body, "ok");

    let (mgmt_ready_code, mgmt_ready_body) = http_get(mgmt_addr, "/readyz").await;
    assert_eq!(mgmt_ready_code, 200);
    assert_eq!(mgmt_ready_body, "ready");

    let (mgmt_metrics_code, mgmt_metrics_body) = http_get(mgmt_addr, "/metrics").await;
    assert_eq!(mgmt_metrics_code, 200);
    assert!(mgmt_metrics_body.contains("kxed_"));

    let (pub_health_code, _) = http_get(public_addr, "/healthz").await;
    assert_ne!(pub_health_code, 200);

    let (pub_ready_code, _) = http_get(public_addr, "/readyz").await;
    assert_ne!(pub_ready_code, 200);

    let (pub_metrics_code, _) = http_get(public_addr, "/metrics").await;
    assert_ne!(pub_metrics_code, 200);

    running.shutdown().await.expect("shutdown");
}
