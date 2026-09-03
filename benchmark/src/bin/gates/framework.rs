#[path = "framework/http.rs"]
mod http;
#[path = "framework/jobs.rs"]
mod jobs;
#[path = "framework/map_reduce.rs"]
mod map_reduce;
#[path = "framework/metrics.rs"]
mod metrics;
#[path = "framework/plugins.rs"]
mod plugins;

use kxed::{App, ConfigLoader, RuntimeConfig};
use std::time::Duration;

pub(super) struct Measurement {
    jobs: jobs::JobMeasurement,
    map_reduce: map_reduce::MapReduceMeasurement,
    metrics: metrics::Metrics,
    plugins: plugins::PluginMeasurement,
}

pub(super) async fn run() -> Result<Measurement, String> {
    let runtime = runtime_config()?;
    plugins::verify_config(runtime.repository())?;
    let running = App::new()
        .runtime_config(runtime)
        .task_concurrency(16)
        .routes(plugins::configure_routes)
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .plugin(kxed::plugins::session::SessionPlugin::new())
        .plugin(kxed::plugins::auth::AuthPlugin::new())
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let http_addr = running.http_addr();
    let service = running
        .state::<kxed::TaskService>()
        .ok_or_else(|| "TaskService missing from default assembly".to_string())?;
    let measured = match tokio::time::timeout(Duration::from_secs(30), async {
        let plugins = plugins::run(&running, http_addr).await?;
        let jobs = jobs::run(&service).await?;
        let map_reduce = map_reduce::run().await?;
        let metrics = metrics::settled(http_addr, Duration::from_secs(2)).await?;
        Ok(Measurement {
            jobs,
            map_reduce,
            metrics,
            plugins,
        })
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err("framework measurement exceeded 30s".into()),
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

fn runtime_config() -> Result<RuntimeConfig, String> {
    let repository = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.concurrency", 16))
        .and_then(|loader| loader.with_override("tasks.map.per_root_in_flight", 12))
        .and_then(|loader| loader.with_override("tasks.results.items", 16_384))
        .and_then(|loader| loader.with_override("auth.default_policy", "required"))
        .and_then(|loader| loader.with_override("auth.anonymous_paths", ["/session"]))
        .and_then(|loader| loader.with_override("auth.jwt.enabled", true))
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
        .and_then(ConfigLoader::load)
        .map_err(|error| error.to_string())?;
    RuntimeConfig::from_repository(repository).map_err(|error| error.to_string())
}

pub(super) fn print(measurement: &Measurement) {
    plugins::print(&measurement.plugins);
    jobs::print(&measurement.jobs);
    map_reduce::print(&measurement.map_reduce);
    println!(
        "FRAMEWORK metrics delayed_admitted={} delayed_cancelled={} map_local={} map_remote={}",
        measurement.metrics.delayed_admitted,
        measurement.metrics.delayed_cancelled,
        measurement.metrics.map_local,
        measurement.metrics.map_remote,
    );
    println!(
        "FRAMEWORK CONTRACT immediate>=2e4/s delayed-admit/cancel>=1e3/s due<=250000us MapReduce>=2e2 partitions/s max-inflight=9..12 zero-local-serialization"
    );
}

pub(super) fn failures(measurement: &Measurement) -> Vec<String> {
    let mut failures = jobs::failures(&measurement.jobs);
    failures.extend(map_reduce::failures(&measurement.map_reduce));
    failures.extend(metrics::failures(&measurement.metrics));
    failures
}
