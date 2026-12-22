use kxed::config::ConfigLoader;
use kxed::fabric::{ProcessCapabilities, ProcessRole};
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::task::AppCtxTasks as _;
use kxed::App;
use kxed_core::AppCtxAccess as _;
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct WorkerProbePlugin {
    started: Arc<AtomicUsize>,
    seen_role: Arc<std::sync::Mutex<Option<ProcessRole>>>,
    seen_bg: Arc<std::sync::Mutex<Option<bool>>>,
}

impl Plugin for WorkerProbePlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        *self.seen_role.lock().unwrap() = Some(ctx.process_role());
        *self.seen_bg.lock().unwrap() = Some(ctx.has_background_workers());
        let started = Arc::clone(&self.started);
        let stop = ctx.stop_token();
        ctx.spawn_worker("probe-background-timer", async move {
            started.fetch_add(1, Ordering::SeqCst);
            stop.cancelled().await;
            Ok(())
        })?;
        Ok(())
    }
}

#[tokio::test]
async fn web_role_disables_tasks_and_skips_spawn_worker() {
    let started = Arc::new(AtomicUsize::new(0));
    let seen_role = Arc::new(std::sync::Mutex::new(None));
    let seen_bg = Arc::new(std::sync::Mutex::new(None));

    let loader = ConfigLoader::new()
        .with_override("server.role", "web")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("tasks.execution.enabled", true)
        .unwrap()
        .with_override("tasks.scheduling.enabled", true)
        .unwrap()
        .with_override("fabric.allow_process_local", vec!["task_storage"])
        .unwrap();

    let running = App::new()
        .config(loader)
        .plugin(WorkerProbePlugin {
            started: Arc::clone(&started),
            seen_role: Arc::clone(&seen_role),
            seen_bg: Arc::clone(&seen_bg),
        })
        .start()
        .await
        .expect("start web role app");
    assert_eq!(*seen_role.lock().unwrap(), Some(ProcessRole::Web));
    assert_eq!(*seen_bg.lock().unwrap(), Some(false));
    assert_eq!(started.load(Ordering::SeqCst), 0);
    assert!(running.management_addr().is_some());
    running.shutdown().await.expect("shutdown web app");
}

#[tokio::test]
async fn worker_role_skips_http_bind_serves_management_and_runs_workers() {
    // 故意先占住一个端口填给 server.http.bind，验证 worker 角色不会尝试绑定它。
    let occupied = TcpListener::bind("127.0.0.1:0").expect("occupy port");
    let occupied_addr = occupied.local_addr().unwrap();

    let started = Arc::new(AtomicUsize::new(0));
    let seen_role = Arc::new(std::sync::Mutex::new(None));
    let seen_bg = Arc::new(std::sync::Mutex::new(None));

    let loader = ConfigLoader::new()
        .with_override("server.role", "worker")
        .unwrap()
        .with_override("server.http.bind", occupied_addr.to_string())
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.allow_process_local", vec!["task_storage"])
        .unwrap();

    let running = App::new()
        .config(loader)
        .plugin(WorkerProbePlugin {
            started: Arc::clone(&started),
            seen_role: Arc::clone(&seen_role),
            seen_bg: Arc::clone(&seen_bg),
        })
        .start()
        .await
        .expect("worker must start without binding occupied http port");
    assert_eq!(*seen_role.lock().unwrap(), Some(ProcessRole::Worker));
    assert_eq!(*seen_bg.lock().unwrap(), Some(true));
    assert!(
        running.management_addr().is_some(),
        "worker management port"
    );
    tokio::task::yield_now().await;
    assert_eq!(started.load(Ordering::SeqCst), 1);

    // 确认管理端口 /healthz 可探活
    let mgmt = running.management_addr().unwrap();
    let mut stream = tokio::net::TcpStream::connect(mgmt)
        .await
        .expect("connect mgmt");
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let reply = String::from_utf8_lossy(&buf);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");

    running.shutdown().await.expect("shutdown worker app");
    drop(occupied);
}

#[tokio::test]
async fn disabling_task_execution_and_scheduling_also_disables_spawn_worker() {
    let started = Arc::new(AtomicUsize::new(0));
    let seen_bg = Arc::new(std::sync::Mutex::new(None));

    let loader = ConfigLoader::new()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("tasks.execution.enabled", false)
        .unwrap()
        .with_override("tasks.scheduling.enabled", false)
        .unwrap();

    let running = App::new()
        .config(loader)
        .plugin(WorkerProbePlugin {
            started: Arc::clone(&started),
            seen_role: Arc::new(std::sync::Mutex::new(None)),
            seen_bg: Arc::clone(&seen_bg),
        })
        .start()
        .await
        .expect("start app with tasks disabled");

    assert_eq!(*seen_bg.lock().unwrap(), Some(false));
    assert_eq!(started.load(Ordering::SeqCst), 0);
    assert!(!ProcessCapabilities::PUBLIC_CONNECTIONS.has_background_workers());
    assert!(ProcessCapabilities::TASK_EXECUTION.has_background_workers());

    running.shutdown().await.expect("shutdown");
}

#[test]
fn env_overrides_production_server_bind_and_config_check_validates_override() {
    let dir = tempfile::tempdir().expect("tempdir");
    let env_dir = dir.path().join("config/environments/production");
    std::fs::create_dir_all(&env_dir).unwrap();
    std::fs::write(
        env_dir.join("server.toml"),
        "[http]\nbind = \"127.0.0.1:8080\"\n[management]\nbind = \"127.0.0.1:9090\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join(".env.production"),
        "KXED__SERVER__HTTP__BIND=127.0.0.1:18080\nKXED__SERVER__MANAGEMENT__BIND=127.0.0.1:19090\n",
    )
    .unwrap();

    let ok_loader = ConfigLoader::new()
        .root(dir.path())
        .environment("production")
        .unwrap();
    let repo = ok_loader.clone().load().expect("load with bind overrides");
    assert_eq!(
        repo.get::<String>("server.http.bind").unwrap(),
        "127.0.0.1:18080"
    );
    assert_eq!(
        repo.get::<String>("server.management.bind").unwrap(),
        "127.0.0.1:19090"
    );
    let ok_report = App::new().config(ok_loader).check_config();
    assert!(ok_report.is_ok(), "valid override should pass config check");

    std::fs::write(
        dir.path().join(".env.production"),
        "KXED__SERVER__HTTP__BIND=not-a-socket-addr\n",
    )
    .unwrap();
    let bad_loader = ConfigLoader::new()
        .root(dir.path())
        .environment("production")
        .unwrap();
    let bad_report = App::new().config(bad_loader).check_config();
    assert!(
        !bad_report.is_ok(),
        "invalid KXED__SERVER__HTTP__BIND must fail config check"
    );
}

#[derive(Clone, Default)]
struct RoleTaskCounters {
    normal: Arc<AtomicUsize>,
    cron: Arc<AtomicUsize>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RoleNormalTask(u32);

#[kxed::task(max_input = 128, max_result = 128)]
impl kxed::task::NormalTask for RoleNormalTask {
    async fn run(self, ctx: &kxed::task::TaskCtx) -> Result<u32, String> {
        if let Some(counters) = ctx.state::<RoleTaskCounters>() {
            counters.normal.fetch_add(1, Ordering::SeqCst);
        }
        Ok(self.0 + 1)
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RoleCronTask;

#[kxed::task(max_input = 128, max_result = 128)]
impl kxed::task::NormalTask for RoleCronTask {
    async fn run(self, ctx: &kxed::task::TaskCtx) -> Result<(), String> {
        if let Some(counters) = ctx.state::<RoleTaskCounters>() {
            counters.cron.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

fn role_sqlite_loader(
    role: &str,
    url: &str,
    results_ttl: &str,
    scheduling_enabled: bool,
    cron_generation: u64,
) -> ConfigLoader {
    let mut loader = ConfigLoader::testing();
    for (k, v) in [
        ("server.role", role),
        ("server.http.bind", "127.0.0.1:0"),
        ("server.management.bind", "127.0.0.1:0"),
        ("tasks.storage.url", url),
        ("tasks.storage.poll_interval", "10ms"),
        ("tasks.results.ttl", results_ttl),
    ] {
        loader = loader.with_override(k, v).unwrap();
    }
    loader
        .with_override("tasks.execution.enabled", true)
        .unwrap()
        .with_override("tasks.scheduling.enabled", scheduling_enabled)
        .unwrap()
        .with_override("tasks.cron.generation", cron_generation)
        .unwrap()
}

async fn wait_until(mut check: impl FnMut() -> bool, message: &str) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !check() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect(message);
}

async fn wait_inspection(
    store: &kxed::task::storage::SqlTaskStore,
    id: kxed::task::TaskId,
    want_absent: bool,
    message: &str,
) {
    use kxed::task::storage::{Inspection, TaskStore};
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let hit = match store.inspect(id).await.unwrap() {
                Inspection::Absent => want_absent,
                Inspection::Expired { .. } => !want_absent,
                _ => false,
            };
            if hit {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect(message);
}

async fn list_role_crons(
    store: &kxed::task::storage::SqlTaskStore,
) -> Vec<kxed::task::storage::StoredCronSchedule> {
    use kxed::task::storage::{CronList, CronStore, StoredTaskType};
    use kxed::task::TaskSpec;
    let task_type = StoredTaskType {
        kind: RoleCronTask::KEY,
        name: RoleCronTask::NAME.to_owned(),
        version: RoleCronTask::VERSION,
    };
    store
        .list_cron(CronList {
            task_type,
            after: None,
            limit: 16,
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn role_web_never_runs_tasks_crons_or_prune_while_worker_executes_all() {
    use kxed::task::storage::{Inspection, SqlTaskStore, SqlTaskStoreConfig, TaskStore};
    use kxed::task::{CronSchedule, TaskService, TaskSpec, TaskStatus};
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("r.sqlite").display()
    );

    // 1. 先落盘一条很快过期的终态任务与两条代次 1 的托管 Cron（含一条稍后不再声明的 orphan）。
    let seed = App::new()
        .config(role_sqlite_loader("worker", &url, "400ms", false, 1))
        .provide(RoleTaskCounters::default())
        .start()
        .await
        .unwrap();
    let completed = seed.submit(RoleNormalTask(1)).await.unwrap();
    assert_eq!(completed.output().await.unwrap(), 2);
    let completed_id = completed.id();
    let seed_svc = seed.state::<TaskService>().unwrap();
    let sec = CronSchedule::every_seconds(1).unwrap();
    let tick_id = seed_svc
        .declare_app_cron("tick", sec.clone(), RoleCronTask, 1)
        .await
        .unwrap()
        .id();
    let orphan_id = seed_svc
        .declare_app_cron("orphan", sec, RoleCronTask, 1)
        .await
        .unwrap()
        .id();
    seed.shutdown().await.unwrap();

    let store = SqlTaskStore::connect(&SqlTaskStoreConfig::default().with_url(url.clone()))
        .await
        .unwrap();
    wait_inspection(&store, completed_id, false, "expired").await;
    // 等过 web/worker 使用的 100ms 宽限期，确保任何执行 prune 的进程立刻会删掉这条记录。
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(matches!(
        store.inspect(completed_id).await.unwrap(),
        Inspection::Expired { .. }
    ));

    let before = list_role_crons(&store).await;
    assert_eq!(before.len(), 2);
    let before_tick = before.iter().find(|r| r.admission.id == tick_id).unwrap();
    let cursor = (before_tick.incarnation, before_tick.next_due_unix_ms);

    // 2. role=web：即使配置 execution/scheduling=true、带 .crons(...)、更高 generation 与 task_concurrency 覆盖，
    //    也必须干净启动，且绝不执行普通 task、绝不触发/改写/对账 cron、绝不跑 prune。
    let web_c = RoleTaskCounters::default();
    let web = App::new()
        .config(role_sqlite_loader("web", &url, "100ms", true, 2))
        .task_concurrency(48)
        .provide(web_c.clone())
        .crons(|c| {
            c.every_seconds(1, RoleCronTask)
                .named("tick")
                .label("角色测试定时")
                .description("web 只读展示不改写游标");
        })
        .start()
        .await
        .unwrap();
    let web_svc = web.state::<TaskService>().unwrap();
    assert!(!web_svc.settings().scheduling_enabled);
    let page = web_svc
        .cron_schedule_page(Some(RoleCronTask::NAME), None, 10)
        .await
        .unwrap();
    let row = page.rows.iter().find(|r| r.info.id == tick_id).unwrap();
    assert_eq!(row.info.label.as_deref(), Some("角色测试定时"));
    assert_eq!(
        row.info.description.as_deref(),
        Some("web 只读展示不改写游标")
    );

    let queued_id = web.submit(RoleNormalTask(41)).await.unwrap().id();
    tokio::time::sleep(Duration::from_millis(1_350)).await;

    assert_eq!(web_c.normal.load(Ordering::SeqCst), 0);
    assert_eq!(web_c.cron.load(Ordering::SeqCst), 0);
    assert_eq!(
        store
            .inspect(queued_id)
            .await
            .unwrap()
            .found()
            .unwrap()
            .status,
        TaskStatus::Queued
    );
    assert!(matches!(
        store.inspect(completed_id).await.unwrap(),
        Inspection::Expired { .. }
    ));
    let after_web = list_role_crons(&store).await;
    assert_eq!(after_web.len(), 2);
    let web_tick = after_web
        .iter()
        .find(|r| r.admission.id == tick_id)
        .unwrap();
    assert_eq!((web_tick.incarnation, web_tick.next_due_unix_ms), cursor);
    assert!(after_web.iter().any(|r| r.admission.id == orphan_id));
    web.shutdown().await.unwrap();

    // 3. 切到 role=worker（同一份 SQLite 与 .crons）：正常执行排队任务、触发 cron、跑 prune 并对账清理 orphan。
    let worker_c = RoleTaskCounters::default();
    let worker = App::new()
        .config(role_sqlite_loader("worker", &url, "100ms", true, 2))
        .provide(worker_c.clone())
        .crons(|c| {
            c.every_seconds(1, RoleCronTask).named("tick");
        })
        .start()
        .await
        .unwrap();
    let worker_svc = worker.state::<TaskService>().unwrap();
    assert!(worker_svc.settings().scheduling_enabled);
    let queued = worker_svc
        .lookup_task::<RoleNormalTask>(queued_id)
        .await
        .unwrap();
    let out = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, queued.output())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out, 42);
    assert!(worker_c.normal.load(Ordering::SeqCst) >= 1);
    wait_until(|| worker_c.cron.load(Ordering::SeqCst) >= 1, "worker cron").await;
    wait_inspection(&store, completed_id, true, "worker prune").await;
    let after_worker = list_role_crons(&store).await;
    assert_eq!(after_worker.len(), 1);
    assert_eq!(after_worker[0].admission.id, tick_id);
    worker.shutdown().await.unwrap();
    store.close().await.unwrap();
}

#[tokio::test]
async fn role_all_executes_tasks_crons_and_prune_with_sqlite() {
    use kxed::task::storage::{SqlTaskStore, SqlTaskStoreConfig};
    use kxed::task::TaskService;

    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("all.sqlite").display()
    );
    let counters = RoleTaskCounters::default();
    let app = App::new()
        .config(role_sqlite_loader("all", &url, "100ms", true, 1))
        .provide(counters.clone())
        .crons(|c| {
            c.every_seconds(1, RoleCronTask).named("all_tick");
        })
        .start()
        .await
        .unwrap();
    assert!(
        app.state::<TaskService>()
            .unwrap()
            .settings()
            .scheduling_enabled
    );
    let handle = app.submit(RoleNormalTask(99)).await.unwrap();
    assert_eq!(handle.output().await.unwrap(), 100);
    assert!(counters.normal.load(Ordering::SeqCst) >= 1);
    wait_until(|| counters.cron.load(Ordering::SeqCst) >= 1, "all cron").await;
    let store = SqlTaskStore::connect(&SqlTaskStoreConfig::default().with_url(url))
        .await
        .unwrap();
    wait_inspection(&store, handle.id(), true, "all prune").await;
    app.shutdown().await.unwrap();
    store.close().await.unwrap();
}
