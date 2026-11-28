use super::support::{config_values, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, StopFuture, Target};
use kxed::error::Reject;
use kxed::event::EmitError;
use kxed::prelude::*;
use kxed::serde_json::json;
use kxed::task::storage::TaskStoreError;
use kxed::task::TaskSubmitError;
use kxed_bench::histogram::Histogram;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

const FANOUT: usize = 4;

#[event]
struct S26Single {
    client: u64,
    sequence: u64,
}

#[event]
struct S26Fanout {
    client: u64,
    sequence: u64,
}

/// 订阅者按序号把 (序号, 订阅者下标) 交回发起的客户端；durable 订阅者由 inventory 全局注册，按 client id 路由。
type Waiters = Mutex<HashMap<u64, mpsc::UnboundedSender<(u64, usize)>>>;
static WAITERS: LazyLock<Waiters> = LazyLock::new(Waiters::default);
static NEXT_CLIENT: AtomicU64 = AtomicU64::new(0);
/// 事件 key 与 namespace 带的运行标识：容器里 worker 的 pid 每次都一样，用 pid 会让新一轮的同 key 事件被保留期内的存量记录判成重发而不执行。
static RUN: LazyLock<String> = LazyLock::new(|| uuid::Uuid::new_v4().simple().to_string());

fn deliver(client: u64, sequence: u64, subscriber: usize) {
    let waiters = WAITERS.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(sender) = waiters.get(&client) {
        let _ = sender.send((sequence, subscriber));
    }
}

#[on(S26Single, durable)]
async fn single(event: S26Single) {
    deliver(event.client, event.sequence, 0);
}

#[on(S26Fanout, durable)]
async fn fanout_0(event: S26Fanout) {
    deliver(event.client, event.sequence, 0);
}

#[on(S26Fanout, durable)]
async fn fanout_1(event: S26Fanout) {
    deliver(event.client, event.sequence, 1);
}

#[on(S26Fanout, durable)]
async fn fanout_2(event: S26Fanout) {
    deliver(event.client, event.sequence, 2);
}

#[on(S26Fanout, durable)]
async fn fanout_3(event: S26Fanout) {
    deliver(event.client, event.sequence, 3);
}

/// S26 用 SQLite 临时文件，S26b 用 `KXED_BENCH_SURFACES_TASK_PG_URL` 的 PostgreSQL（每进程独立 namespace）；
/// kxed 模式一次发布 1 个 durable 订阅者，fanout4 模式 4 个，差值是每多一个订阅者的发布与执行成本。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let storage = tempfile::tempdir().map_err(text)?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        storage.path().join("tasks.sqlite").display()
    );
    start(mode, &url, None, Some(storage)).await
}

pub(super) async fn setup_shared(mode: String) -> Result<Target, String> {
    let variable = "KXED_BENCH_SURFACES_TASK_PG_URL";
    let url = std::env::var(variable).map_err(|_| format!("{variable} is not set"))?;
    let namespace = format!("s26b-{}", *RUN);
    start(mode, &url, Some(namespace), None).await
}

async fn start(
    mode: String,
    url: &str,
    namespace: Option<String>,
    storage: Option<tempfile::TempDir>,
) -> Result<Target, String> {
    let fanout = match mode.as_str() {
        "kxed" => false,
        "fanout4" => true,
        other => return Err(format!("S26 has no mode {other}")),
    };
    let mut overrides = vec![
        ("tasks.storage.url", json!(url)),
        ("tasks.concurrency", json!(64)),
        ("tasks.map.per_root_in_flight", json!(8)),
        ("tasks.results.items", json!(16_384)),
    ];
    if let Some(namespace) = namespace {
        overrides.push(("tasks.storage.namespace", json!(namespace)));
    }
    let running = App::new()
        .config(config_values(&overrides)?)
        .task_concurrency(64)
        .start()
        .await
        .map_err(text)?;
    let ctx = running.app().clone();
    let stop: StopFuture = Box::pin(async move {
        let stopped = running.shutdown().await.map_err(text);
        drop(storage);
        stopped
    });
    let phases = Arc::new(Phases::default());
    let reported = phases.clone();
    Ok(Target::new(
        move || {
            let (ctx, phases) = (ctx.clone(), phases.clone());
            Box::pin(async move {
                Ok(Box::new(Emitter::register(ctx, fanout, phases)) as Box<dyn Client>)
            })
        },
        stop,
    )
    .with_extras(move || reported.report()))
}

/// 一次操作拆成「发布到全部记录被接纳」与「接纳之后到全部订阅者执行完」两段，定位延迟落在哪一段。
#[derive(Default)]
struct Phases {
    admit: Histogram,
    execute: Histogram,
}

impl Phases {
    fn report(&self) -> BTreeMap<String, f64> {
        let micros =
            |histogram: &Histogram, quantile: f64| histogram.quantile(quantile).as_micros() as f64;
        BTreeMap::from([
            ("admit_p50_us".to_owned(), micros(&self.admit, 0.5)),
            ("admit_p99_us".to_owned(), micros(&self.admit, 0.99)),
            ("execute_p50_us".to_owned(), micros(&self.execute, 0.5)),
            ("execute_p99_us".to_owned(), micros(&self.execute, 0.99)),
        ])
    }
}

struct Emitter {
    ctx: AppCtx,
    fanout: bool,
    client: u64,
    sequence: u64,
    delivered: mpsc::UnboundedReceiver<(u64, usize)>,
    phases: Arc<Phases>,
}

impl Emitter {
    fn register(ctx: AppCtx, fanout: bool, phases: Arc<Phases>) -> Self {
        let client = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
        let (sender, delivered) = mpsc::unbounded_channel();
        WAITERS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(client, sender);
        Self {
            ctx,
            fanout,
            client,
            sequence: 0,
            delivered,
            phases,
        }
    }

    /// `CommitUnknown` 用同一个 key 重发，收敛到同一批记录；其余接纳失败都是确定的有界拒绝。
    async fn emit(&self, sequence: u64) -> Result<bool, String> {
        let key = format!("s26-{}-{}-{sequence}", *RUN, self.client);
        let publish = async {
            loop {
                let client = self.client;
                let result = if self.fanout {
                    self.ctx
                        .emit(S26Fanout { client, sequence })
                        .key(key.as_str())
                        .await
                } else {
                    self.ctx
                        .emit(S26Single { client, sequence })
                        .key(key.as_str())
                        .await
                };
                return match result {
                    Ok(()) => Ok(true),
                    Err(EmitError::PartiallyAdmitted { .. }) => Ok(false),
                    Err(EmitError::Submit(TaskSubmitError::Storage(
                        TaskStoreError::CommitUnknown(_),
                    ))) => continue,
                    Err(EmitError::Submit(
                        TaskSubmitError::AdmissionTimeout
                        | TaskSubmitError::ResultsFull
                        | TaskSubmitError::Storage(TaskStoreError::Overloaded),
                    )) => Ok(false),
                    Err(error) if error.reject() == Some(Reject::Busy) => Ok(false),
                    Err(error) => Err(format!("emit {sequence}: {error:?}")),
                };
            }
        };
        tokio::time::timeout(IO_LIMIT, publish)
            .await
            .map_err(|_| format!("emit {sequence} stayed CommitUnknown for {IO_LIMIT:?}"))?
    }

    /// 等本序号的全部订阅者执行；更早的序号来自部分接纳后补投的记录，忽略。
    async fn executed(&mut self, sequence: u64) -> Result<(), String> {
        let expected = if self.fanout { FANOUT } else { 1 };
        let mut seen = 0_u32;
        let wait = async {
            while seen.count_ones() < expected as u32 {
                let (received, subscriber) = self
                    .delivered
                    .recv()
                    .await
                    .ok_or("delivery channel closed")?;
                if received == sequence {
                    seen |= 1 << subscriber;
                }
            }
            Ok::<_, String>(())
        };
        tokio::time::timeout(IO_LIMIT, wait).await.map_err(|_| {
            format!(
                "delivery {sequence} reached {} subscribers",
                seen.count_ones()
            )
        })?
    }
}

impl Drop for Emitter {
    fn drop(&mut self) {
        WAITERS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.client);
    }
}

impl Client for Emitter {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let started = Instant::now();
            if !self.emit(sequence).await? {
                return Ok(Outcome::Rejected);
            }
            let admitted = Instant::now();
            self.executed(sequence).await?;
            self.phases.admit.record(admitted - started);
            self.phases.execute.record(admitted.elapsed());
            Ok(Outcome::Accepted)
        })
    }
}
