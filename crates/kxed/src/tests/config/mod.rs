use super::*;

mod http;
mod http_extras;
mod http_protocols;
mod livecell;
mod residents;
mod shutdown;
mod task_storage;
mod telemetry;
mod transport;

#[test]
fn config_switches_derive_internal_node_capabilities() {
    let repository = ConfigLoader::testing()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("tasks.execution.enabled", true)
        .unwrap()
        .with_override("tasks.scheduling.enabled", false)
        .unwrap()
        .load()
        .unwrap();
    let fabric = RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_inner();
    assert_eq!(
        fabric.capabilities,
        kxed_runtime::fabric::ProcessCapabilities::TASK_EXECUTION
    );
}

#[test]
fn zero_config_enables_every_backend_execution_surface() {
    let repository = ConfigLoader::testing().load().unwrap();
    let runtime = RuntimeConfig::from_repository(repository).unwrap();
    assert_eq!(
        runtime.clone().into_inner().capabilities,
        kxed_runtime::fabric::ProcessCapabilities::ALL
    );
    assert_eq!(runtime.into_parts().server.limits.http_max_in_flight, 4_096);
}

#[test]
fn task_limits_are_validated_by_the_typed_repository() {
    for (path, value) in [
        (
            "tasks.concurrency",
            serde_json::json!(MAX_TASK_CONCURRENCY_LIMIT + 1),
        ),
        ("server.http.max_in_flight", serde_json::json!(0)),
        ("server.udp.idle_timeout", serde_json::json!("0s")),
        ("tasks.ready.items", serde_json::json!(0)),
        ("tasks.results.ttl", serde_json::json!("25h")),
        ("server.udp.idle_timeout", serde_json::json!("3601s")),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            RuntimeConfig::from_repository(repository).is_err(),
            "{path}"
        );
    }

    let repository = ConfigLoader::testing()
        .with_override("server.http.max_in_flight", MAX_HTTP_IN_FLIGHT_LIMIT + 1)
        .unwrap()
        .load()
        .unwrap();
    assert!(RuntimeConfig::from_repository(repository).is_err());
}

#[test]
fn a_task_control_timeout_outside_the_clock_range_is_a_configuration_error() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.control_timeout", format!("{}s", u64::MAX))
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .expect("an unrepresentable control timeout must not reach Task shutdown");
    assert!(
        error
            .to_string()
            .contains("control_timeout must be non-zero and representable"),
        "{error}"
    );
}

#[test]
fn documented_task_capacity_boundaries_are_accepted() {
    let repository = ConfigLoader::testing()
        .with_override("tasks.concurrency", MAX_TASK_CONCURRENCY_LIMIT)
        .unwrap()
        .with_override("tasks.ready.items", 4_096)
        .unwrap()
        .with_override("server.udp.idle_timeout", "1h")
        .unwrap()
        .load()
        .unwrap();
    assert!(RuntimeConfig::from_repository(repository).is_ok());
}

#[tokio::test]
async fn builder_overrides_reject_invalid_runtime_limits() {
    for concurrency in [0, MAX_TASK_CONCURRENCY_LIMIT + 1] {
        let error = App::new()
            .config(RuntimeConfig::ephemeral().unwrap())
            .task_concurrency(concurrency)
            .start()
            .await
            .err()
            .expect("invalid task concurrency");
        assert!(error.to_string().contains("concurrency must be in"));
    }

    let error = App::new()
        .config(RuntimeConfig::ephemeral().unwrap())
        .task_concurrency(8)
        .start()
        .await
        .err()
        .expect("concurrency below map.per_root_in_flight");
    assert!(
        error
            .to_string()
            .contains("map.per_root_in_flight must not exceed concurrency"),
        "{error}"
    );

    for timeout in [
        Duration::ZERO,
        MAX_UDP_IDLE_TIMEOUT_LIMIT + Duration::from_nanos(1),
    ] {
        let error = App::new()
            .config(RuntimeConfig::ephemeral().unwrap())
            .udp_idle_timeout(timeout)
            .start()
            .await
            .err()
            .expect("invalid UDP idle timeout");
        assert!(
            error
                .to_string()
                .contains("udp.idle_timeout must be positive and at most")
        );
    }
}

#[test]
fn unknown_nested_runtime_field_is_rejected() {
    for (path, value) in [
        ("tasks.ready.itemss", serde_json::json!(1024)),
        ("tasks.scheduling.enabledd", serde_json::json!(false)),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(
            RuntimeConfig::from_repository(repository).is_err(),
            "{path}"
        );
    }
}
