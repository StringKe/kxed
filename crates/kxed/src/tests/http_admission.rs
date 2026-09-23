use super::*;

#[tokio::test]
async fn shutdown_closes_http_request_admission() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    drop(
        runtime
            .try_admit_http_request()
            .expect("request admission before shutdown"),
    );

    runtime.begin_shutdown();
    assert!(matches!(
        runtime.try_admit_http_request(),
        Err(Reject::Closed)
    ));
    assert!(runtime
        .render_metrics()
        .contains("kxed_http_request_admission_reject_total{reason=\"closed\"} 1"));
    drop(
        runtime
            .try_admit_http_operations()
            .expect("operations remain available during graceful shutdown"),
    );
    runtime.shutdown().await.expect("shutdown");
    assert!(matches!(
        runtime.try_admit_http_operations(),
        Err(Reject::Closed)
    ));
}

#[tokio::test]
async fn http_operations_admission_has_independent_capacity() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    let permits = (0..HTTP_OPERATIONS_CAPACITY)
        .map(|_| {
            runtime
                .try_admit_http_operations()
                .expect("operations capacity")
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        runtime.try_admit_http_operations(),
        Err(Reject::Busy)
    ));
    drop(
        runtime
            .try_admit_http_request()
            .expect("business capacity is independent"),
    );
    let metrics = runtime.render_metrics();
    assert!(metrics.contains("kxed_http_operations_in_flight 64"));
    assert!(metrics.contains("kxed_http_operations_admission_reject_total{reason=\"busy\"} 1"));

    drop(permits);
    runtime.shutdown().await.expect("shutdown");
}
