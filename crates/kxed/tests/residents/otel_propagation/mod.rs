//! 两个真实进程组成集群并向进程内的 OTLP mock 导出：带 `traceparent` 的 HTTP 请求在 A 上发出 Event、
//! 调用 Resident 并提交带亲和的 Task，B 上的 `event.handle`、`resident.handle`、`task.run` 与日志都落在同一个 trace。

use kxed::prelude::*;
use kxed::{TaskAffinity, TaskOptions};
use std::path::PathBuf;

mod cluster;
mod collector;

const OTLP_ENV: &str = "KXED_TEST_OTEL_ENDPOINT";
const NAME_ENV: &str = "KXED_TEST_OTEL_NAME";
const SEED_ENV: &str = "KXED_TEST_OTEL_SEED";
const DB_ENV: &str = "KXED_TEST_OTEL_DB";
const ADDR_ENV: &str = "KXED_TEST_OTEL_ADDR";
const NAMESPACE: &str = "kxed.tests.otel_counter";
/// HRW 把 16 个 id 全部放在同一进程的概率是 2^-15，足以让 B 至少执行一次。
const ENTITIES: u32 = 16;

#[event]
pub struct Ping {
    pub sent: u32,
}

#[on(Ping)]
async fn observe(event: Ping) {
    tracing::info!(sent = event.sent, "otel ping observed");
}

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct Bump;

struct Counter(u64);

#[resident(
    namespace = "kxed.tests.otel_counter",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
    version = 1,
)]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Counter(0))
    }
}

#[kxed::handles]
impl kxed::Handles<Bump> for Counter {
    type Reply = u64;

    async fn handle(&mut self, _call: Bump, _ctx: &ResidentCtx) -> Result<u64, String> {
        self.0 += 1;
        tracing::info!(count = self.0, "otel counter bumped");
        Ok(self.0)
    }
}

#[task(output = (), max_input = 64, max_result = 64)]
struct OtelWork {
    entity: u32,
}

impl NormalTask for OtelWork {
    async fn run(self, _ctx: &TaskCtx) -> std::result::Result<(), AppErr> {
        tracing::info!(entity = self.entity, "otel work ran");
        Ok(())
    }
}

async fn chain(ctx: AppCtx) -> std::result::Result<&'static str, AppErr> {
    ctx.emit(Ping { sent: 1 })?;
    for entity in 0..ENTITIES {
        let id = ResidentId::new(format!("c{entity}")).map_err(AppErr::internal)?;
        ctx.resident::<Counter>(id)?.call(Bump).await?;
    }
    for entity in 0..ENTITIES {
        let affinity =
            TaskAffinity::new(NAMESPACE, format!("c{entity}")).map_err(AppErr::internal)?;
        ctx.submit(
            OtelWork { entity },
            TaskOptions::default().with_affinity(affinity),
        )
        .await?;
    }
    Ok("chained")
}

fn node_config() -> RuntimeConfig {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set"));
    let db = PathBuf::from(env(DB_ENV));
    let mut loader = ConfigLoader::testing();
    let overrides = [
        ("server.http.bind", "127.0.0.1:0".to_owned()),
        ("server.tcp.bind", "127.0.0.1:0".to_owned()),
        ("server.udp.bind", "127.0.0.1:0".to_owned()),
        ("fabric.cluster.bind", "127.0.0.1:0".to_owned()),
        ("fabric.gossip.bind", "127.0.0.1:0".to_owned()),
        (
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", db.display()),
        ),
        ("server.addr_file", env(ADDR_ENV)),
        ("telemetry.service_name", env(NAME_ENV)),
        ("telemetry.otlp.enabled", "true".to_owned()),
        ("telemetry.otlp.endpoint", env(OTLP_ENV)),
        ("telemetry.otlp.protocol", "http/json".to_owned()),
        ("telemetry.metrics.enabled", "false".to_owned()),
        ("telemetry.logs.enabled", "true".to_owned()),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value).expect("override");
    }
    if let Ok(seed) = std::env::var(SEED_ENV) {
        loader = loader
            .with_override("fabric.seeds", vec![seed])
            .and_then(|loader| loader.with_override("fabric.placement.expected_nodes", 2))
            .expect("cluster override");
    }
    RuntimeConfig::from_repository(loader.load().expect("load")).expect("runtime config")
}

/// 子进程入口：`run` 安装带 OTLP 导出的日志，收到 SIGTERM 正常退出时刷出 batch。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the otel_propagation test"]
async fn node() {
    let config = node_config();
    let logging = kxed::logging::Logging::new()
        .telemetry(config.repository())
        .expect("telemetry settings");
    App::new()
        .runtime_config(config)
        .logging(logging)
        .routes(|router| {
            router.post("/chain", chain);
        })
        .run()
        .await
        .expect("node run");
}
