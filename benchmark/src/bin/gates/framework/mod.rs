mod http;
mod jobs;
mod map_reduce;
mod metrics;
mod plugins;

use kxed::{App, ConfigLoader, Running, RuntimeConfig};
use kxed_bench::baseline::Metric;
use std::time::Duration;

pub(super) struct Measurement {
    memory_immediate_per_second: f64,
    jobs: jobs::JobMeasurement,
    map_reduce: map_reduce::MapReduceMeasurement,
    metrics: metrics::Metrics,
    plugins: plugins::PluginMeasurement,
}

pub(super) async fn run() -> Result<Measurement, String> {
    let memory_immediate_per_second = jobs::run_memory().await?;
    let storage = tempfile::tempdir().map_err(|error| error.to_string())?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        storage.path().join("tasks.sqlite").display()
    );
    let running = start(&url).await?;
    let http_addr = running.http_addr();
    let service = running
        .state::<kxed::TaskService>()
        .ok_or_else(|| "TaskService missing from default assembly".to_string())?;
    let measured = match tokio::time::timeout(Duration::from_secs(120), async {
        let plugins = plugins::run(&running, http_addr).await?;
        let jobs = jobs::run(&service).await?;
        let map_reduce = map_reduce::run(&service).await?;
        let metrics = metrics::settled(http_addr, Duration::from_secs(2)).await?;
        Ok(Measurement {
            memory_immediate_per_second,
            jobs,
            map_reduce,
            metrics,
            plugins,
        })
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err("durable framework measurement exceeded 120s".into()),
    };
    let shutdown = running
        .shutdown()
        .await
        .map_err(|error| format!("framework shutdown: {error}"));
    match (measured, shutdown) {
        (Ok(measurement), Ok(())) => Ok(measurement),
        (Err(measurement), Err(shutdown)) => Err(format!("{measurement}; {shutdown}")),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error),
    }
}

async fn start(storage_url: &str) -> Result<Running, String> {
    let runtime = runtime_config(storage_url)?;
    plugins::verify_config(runtime.repository())?;
    App::new()
        .runtime_config(runtime)
        .task_concurrency(16)
        .routes(plugins::configure_routes)
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .plugin(kxed::plugins::session::SessionPlugin::new())
        .plugin(plugins::build_auth_plugin()?)
        .plugin(kxed::plugins::authz::AuthorizationPlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())
}

fn runtime_config(storage_url: &str) -> Result<RuntimeConfig, String> {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.concurrency", 16))
        .and_then(|loader| loader.with_override("tasks.map.per_root_in_flight", 8))
        .and_then(|loader| loader.with_override("tasks.results.items", 16_384))
        .and_then(|loader| loader.with_override("tasks.storage.url", storage_url))
        .and_then(|loader| loader.with_override("auth.default_policy", "required"))
        .and_then(|loader| {
            loader.with_override("auth.anonymous_paths", ["/session", plugins::USER_PATH])
        })
        .and_then(|loader| loader.with_override("auth.jwt.enabled", true))
        .and_then(|loader| loader.with_override("auth.jwt.guard", "admin"))
        .and_then(|loader| loader.with_override("auth.jwt.issuers", ["https://issuer.example"]))
        .and_then(|loader| loader.with_override("auth.jwt.audiences", ["kxed-bench"]))
        .and_then(|loader| {
            loader.with_override(
                "auth.jwt.keys",
                [kxed::serde_json::json!({
                    "kid": "bench",
                    "algorithm": "HS256",
                    "material": {
                        "format": "hmac_base64",
                        "value": plugins::JWT_KEY_BASE64
                    }
                })],
            )
        })
        .and_then(|loader| {
            loader.with_override(
                "auth.guard_paths",
                [
                    kxed::serde_json::json!({ "prefix": "/admin", "guard": "admin" }),
                    kxed::serde_json::json!({ "prefix": "/private", "guard": "admin" }),
                ],
            )
        })
        .and_then(|loader| {
            loader.with_override("authorization.public_paths", ["/session", "/private"])
        })
        .and_then(|loader| {
            loader.with_override(
                "authorization.policies",
                [
                    kxed::serde_json::json!({
                        "guard": "admin",
                        "principal": { "kind": "permission", "name": plugins::ADMIN_PERMISSION },
                        "domain": "*",
                        "object": plugins::ADMIN_PATH,
                        "action": "GET",
                        "effect": "allow"
                    }),
                    kxed::serde_json::json!({
                        "principal": { "kind": "permission", "name": plugins::USER_PERMISSION },
                        "domain": "*",
                        "object": plugins::USER_PATH,
                        "action": "GET",
                        "effect": "allow"
                    }),
                ],
            )
        })
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())
}

pub(super) fn print(measurement: &Measurement) {
    plugins::print(&measurement.plugins);
    jobs::print(&measurement.jobs, measurement.memory_immediate_per_second);
    map_reduce::print(&measurement.map_reduce);
    println!(
        "FRAMEWORK storage=sqlite-file synchronous=FULL metrics delayed_started={} cancel_requests={} local_routes={} remote_routes={}",
        measurement.metrics.delayed_started,
        measurement.metrics.cancel_requests,
        measurement.metrics.local_routes,
        measurement.metrics.remote_routes,
    );
    println!(
        "FRAMEWORK CONTRACT memory-immediate>=2e4/s durable-immediate>=1e3/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s global-inflight=2..16 per-root<=8"
    );
}

/// 到期延迟受定时器粒度与调度抖动支配，只记录不判定。
pub(super) fn metrics(measurement: &Measurement) -> Vec<Metric> {
    let jobs = &measurement.jobs;
    vec![
        Metric::higher(
            "F1 memory_immediate",
            "tasks/s",
            measurement.memory_immediate_per_second,
        ),
        Metric::higher(
            "F1d durable_immediate",
            "tasks/s",
            jobs.immediate_per_second,
        ),
        Metric::higher("F2 delayed_admit", "tasks/s", jobs.delayed_admit_per_second),
        Metric::higher(
            "F2 delayed_cancel",
            "tasks/s",
            jobs.delayed_cancel_per_second,
        ),
        Metric::info("F2 due_latency", "us", jobs.due_latency_us),
        Metric::higher(
            "F3 partitions",
            "partitions/s",
            measurement.map_reduce.partitions_per_second,
        ),
    ]
}

pub(super) fn failures(measurement: &Measurement) -> crate::Failures {
    let mut failures = crate::Failures {
        rate: jobs::failures(&measurement.jobs, measurement.memory_immediate_per_second),
        contract: metrics::failures(&measurement.metrics),
    };
    failures.extend(map_reduce::failures(&measurement.map_reduce));
    failures
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn framework_config_starts_every_plugin() {
        let storage = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            storage.path().join("tasks.sqlite").display()
        );
        let running = super::start(&url).await.unwrap();
        let measured = super::plugins::run(&running, running.http_addr()).await;
        running.shutdown().await.unwrap();
        measured.unwrap();
    }
}
