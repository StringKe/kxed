//! 场景 A（`web` + `worker` 协同共享 SQL Task/Cron）与场景 B（`web + worker` <-> `all` 无缝角色切换）。

use crate::support::{
    ADDR_FILE_ENV, EVENT_LIMIT, POLL_INTERVAL, ProcessGuard, QUIET_WINDOW, append_event,
    http_request, metric_sum, read_events, spawn_service_process, sqlite_url, wait_until,
};
use kxed::prelude::*;
use kxed::task::{TaskId, TaskService};
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::OnceLock;

const CHILD_ENTRY: &str = "tasks_and_cron::child_entry";
const ROLE_ENV: &str = "KXED_TEST_TASKS_ROLE";
const DB_ENV: &str = "KXED_TEST_TASKS_DB_URL";
const NAMESPACE_ENV: &str = "KXED_TEST_TASKS_NAMESPACE";
const LOG_ENV: &str = "KXED_TEST_TASKS_EVENT_LOG";

static EVENT_LOG: OnceLock<PathBuf> = OnceLock::new();

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WorkItem {
    label: String,
}

#[task(max_input = 128, max_result = 128, name = "test.role_split.work_item")]
impl NormalTask for WorkItem {
    async fn run(self, _ctx: &TaskCtx) -> Result<String, String> {
        let pid = std::process::id();
        if let Some(log) = EVENT_LOG.get() {
            append_event(log, &format!("task {} {pid}", self.label));
        }
        Ok(format!("done:{}:{pid}", self.label))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HeartbeatCron;

#[task(
    max_input = 64,
    max_result = 64,
    name = "test.role_split.heartbeat_cron"
)]
impl NormalTask for HeartbeatCron {
    async fn run(self, ctx: &TaskCtx) -> Result<(), String> {
        let pid = std::process::id();
        if let Some(log) = EVENT_LOG.get() {
            append_event(log, &format!("cron {} {pid}", ctx.id()));
        }
        Ok(())
    }
}

async fn submit_work(ctx: AppCtx, Path(label): Path<String>) -> Result<String, AppErr> {
    let handle = ctx.submit(WorkItem { label }).await?;
    Ok(handle.id().to_string())
}

async fn task_status(ctx: AppCtx, Path(raw_id): Path<String>) -> Result<String, AppErr> {
    let id: TaskId = raw_id
        .parse()
        .map_err(|_| AppErr::bad_request("invalid task id"))?;
    let service = ctx
        .state::<TaskService>()
        .ok_or_else(|| AppErr::internal("TaskService missing"))?;
    let handle = service.lookup_task::<WorkItem>(id).await?;
    let status = handle.status().await?;
    Ok(status.to_string())
}

async fn ping() -> String {
    format!("ok:{}", std::process::id())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry for role_split_processes tasks_and_cron scenarios"]
async fn child_entry() {
    let role = std::env::var(ROLE_ENV).expect("ROLE_ENV");
    let db_url = std::env::var(DB_ENV).expect("DB_ENV");
    let addr_file = std::env::var(ADDR_FILE_ENV).expect("ADDR_FILE_ENV");
    let log_path = PathBuf::from(std::env::var(LOG_ENV).expect("LOG_ENV"));
    let _ = EVENT_LOG.set(log_path);

    let mut loader = ConfigLoader::testing()
        .with_override("server.role", role.as_str())
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.management.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.addr_file", addr_file.as_str())
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap()
        .with_override("tasks.storage.url", db_url.as_str())
        .unwrap()
        .with_override("tasks.storage.lease_duration", "3s")
        .unwrap()
        .with_override("tasks.storage.poll_interval", "50ms")
        .unwrap()
        .with_override("tasks.results.ttl", "100ms")
        .unwrap();
    if let Ok(namespace) = std::env::var(NAMESPACE_ENV) {
        if !namespace.is_empty() {
            loader = loader
                .with_override("tasks.storage.namespace", namespace.as_str())
                .unwrap();
        }
    }

    let schedule = CronSchedule::parse("* * * * * * *").unwrap();
    App::new()
        .without_logging()
        .config(loader)
        .cron(schedule, HeartbeatCron)
        .routes(|router| {
            router
                .get("/ping", ping)
                .post("/submit/{label}", submit_work)
                .get("/task-status/{id}", task_status);
        })
        .run()
        .await
        .expect("child tasks node run");
}

async fn spawn_node_with_url(
    dir: &FsPath,
    name: &str,
    role: &str,
    storage_url: &str,
    namespace: Option<&str>,
    log: &FsPath,
) -> ProcessGuard {
    let mut envs = vec![
        (ROLE_ENV, role.to_owned()),
        (DB_ENV, storage_url.to_owned()),
        (LOG_ENV, log.display().to_string()),
    ];
    if let Some(ns) = namespace {
        envs.push((NAMESPACE_ENV, ns.to_owned()));
    }
    spawn_service_process(CHILD_ENTRY, name, dir, &envs).await
}

async fn spawn_node(
    dir: &FsPath,
    name: &str,
    role: &str,
    db: &FsPath,
    log: &FsPath,
) -> ProcessGuard {
    spawn_node_with_url(dir, name, role, &sqlite_url(db), None, log).await
}

async fn submit_via_http(addr: SocketAddr, label: &str) -> String {
    let resp = http_request(addr, "POST", &format!("/submit/{label}"), None, None).await;
    assert_eq!(resp.status, 200, "submit {label}: {}", resp.body);
    resp.body.trim().to_owned()
}

async fn wait_task_succeeded(addr: SocketAddr, id: &str) {
    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let resp = http_request(addr, "GET", &format!("/task-status/{id}"), None, None).await;
            if resp.status == 200 && resp.body.trim() == "succeeded" {
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("task {id} did not reach succeeded"));
}

struct ParsedEvents {
    tasks: Vec<(String, u32)>,
    crons: Vec<(String, u32)>,
}

/// 解析共享事件日志：`task <label> <pid>` 与 `cron <task_id> <pid>`。
fn parsed_events(log: &FsPath) -> ParsedEvents {
    let mut tasks = Vec::new();
    let mut crons = Vec::new();
    for line in read_events(log) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() != 3 {
            continue;
        }
        let Ok(pid) = parts[2].parse::<u32>() else {
            continue;
        };
        match parts[0] {
            "task" => tasks.push((parts[1].to_owned(), pid)),
            "cron" => crons.push((parts[1].to_owned(), pid)),
            _ => {}
        }
    }
    ParsedEvents { tasks, crons }
}

async fn assert_web_never_ran_background_ops(web: &ProcessGuard) {
    let mgmt = web.management().expect("web management port");
    let metrics = http_request(mgmt, "GET", "/metrics", None, None).await;
    assert_eq!(metrics.status, 200, "web /metrics failed");
    for op in ["claim", "cron", "prune"] {
        let count = metric_sum(
            &metrics.body,
            "kxed_task_storage_operation_total{",
            &format!("operation=\"{op}\""),
        );
        assert_eq!(
            count, 0,
            "role=web must NEVER execute storage operation `{op}` (observed {count})"
        );
    }
}

/// 场景 A：真实 `web` + `worker` 双 OS 进程共享 SQLite Task/Cron。
/// 依赖 `role-tasks` 修复后，`web` 绝不推进 Cron、绝不执行普通 Task、绝不跑 prune；
/// 任务与 Cron 仅在 `worker` 进程执行且每次触发不重复。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenario_a_web_and_worker_share_sql_tasks_and_cron_strictly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("shared_tasks.sqlite");
    run_web_and_worker_collaboration(dir.path(), &sqlite_url(&db), None).await;
}

/// 场景 A（真实 Redis 后端，供 `cargo xtask ci-redis` 自动发现并运行）：
/// 缺 `KXED_TEST_TASK_REDIS_URL` 时直接失败，不静默跳过。
#[cfg(feature = "task-redis")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn scenario_a_redis_web_and_worker_share_tasks_and_cron() {
    let redis_url = std::env::var("KXED_TEST_TASK_REDIS_URL")
        .expect("KXED_TEST_TASK_REDIS_URL must be set for redis role_split_processes test");
    let dir = tempfile::tempdir().expect("tempdir");
    let ns = format!(
        "role-split-{}-{}",
        std::process::id(),
        kxed::utils::time::now_unix_ms_i64()
    );
    run_web_and_worker_collaboration(dir.path(), &redis_url, Some(&ns)).await;
}

async fn run_web_and_worker_collaboration(
    dir: &FsPath,
    storage_url: &str,
    namespace: Option<&str>,
) {
    let log = dir.join("events.log");

    // 1. 先仅起 `web` 进程并提交一条任务，跨越 1 秒 Cron 边界与多轮轮询确认完全静默。
    let web = spawn_node_with_url(dir, "web", "web", storage_url, namespace, &log).await;
    let queued_id = submit_via_http(web.http(), "before-worker").await;
    tokio::time::sleep(QUIET_WINDOW).await;

    let before = parsed_events(&log);
    assert!(
        before.tasks.is_empty(),
        "role=web must not execute queued tasks: {:?}",
        before.tasks
    );
    assert!(
        before.crons.is_empty(),
        "role=web must not trigger Cron occurrences: {:?}",
        before.crons
    );
    let status = http_request(
        web.http(),
        "GET",
        &format!("/task-status/{queued_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status.status, 200);
    assert_eq!(status.body.trim(), "queued");
    assert_web_never_ran_background_ops(&web).await;

    // 2. 启动 `worker` 进程与 `web` 并行运行，再经 `web` 提交新任务。
    let worker = spawn_node_with_url(dir, "worker", "worker", storage_url, namespace, &log).await;
    let worker_pid = worker.pid();
    let web_pid = web.pid();
    assert_ne!(web_pid, worker_pid);

    let batch_ids = [
        submit_via_http(web.http(), "batch-0").await,
        submit_via_http(web.http(), "batch-1").await,
        submit_via_http(web.http(), "batch-2").await,
    ];
    wait_task_succeeded(web.http(), &queued_id).await;
    for id in &batch_ids {
        wait_task_succeeded(web.http(), id).await;
    }

    // 3. 等待 `worker` 触发至少 2 次 Cron，核对全部执行 PID 均归属 `worker` 且无重复触发。
    wait_until("worker fires at least 2 cron occurrences", || {
        parsed_events(&log).crons.len() >= 2
    })
    .await;

    let ParsedEvents { tasks, crons } = parsed_events(&log);
    let mut task_counts = BTreeMap::new();
    for (label, pid) in &tasks {
        assert_eq!(
            *pid, worker_pid,
            "task `{label}` must run on worker ({worker_pid}), not web ({web_pid})"
        );
        *task_counts.entry(label.as_str()).or_insert(0usize) += 1;
    }
    for expected in ["before-worker", "batch-0", "batch-1", "batch-2"] {
        assert_eq!(
            task_counts.get(expected).copied().unwrap_or(0),
            1,
            "task `{expected}` must execute strictly once: {tasks:?}"
        );
    }

    let mut unique_cron_ids = BTreeSet::new();
    for (task_id, pid) in &crons {
        assert_eq!(
            *pid, worker_pid,
            "cron `{task_id}` must run on worker ({worker_pid}), not web ({web_pid})"
        );
        assert!(
            unique_cron_ids.insert(task_id.clone()),
            "duplicate cron execution for task_id {task_id}: {crons:?}"
        );
    }

    // 4. 协同运行结束后再次核对 `web` 指标仍未发生任何 claim / cron / prune，而 `worker` 均有计数。
    assert_web_never_ran_background_ops(&web).await;
    let worker_metrics = http_request(
        worker.management().expect("worker mgmt"),
        "GET",
        "/metrics",
        None,
        None,
    )
    .await;
    assert_eq!(worker_metrics.status, 200);
    for op in ["claim", "cron", "prune"] {
        let count = metric_sum(
            &worker_metrics.body,
            "kxed_task_storage_operation_total{",
            &format!("operation=\"{op}\""),
        );
        assert!(
            count >= 1,
            "role=worker must execute storage operation `{op}` (observed {count})"
        );
    }

    worker.stop_gracefully().await;
    web.stop_gracefully().await;
}

/// 场景 B：角色无缝切换（`web + worker` -> 停机 -> `all` -> 停机 -> `web + worker`），
/// 持续认领未完成任务、延续 Cron 调度并响应 HTTP，无状态损坏或重复触发。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scenario_b_seamless_role_switch_between_split_and_all() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("switch_tasks.sqlite");
    let log = dir.path().join("switch_events.log");

    // 阶段 1：`web + worker` 协同完成首个任务与 Cron；停掉 `worker` 后由 `web` 写入待续任务，再停 `web`。
    let web1 = spawn_node(dir.path(), "web-1", "web", &db, &log).await;
    let worker1 = spawn_node(dir.path(), "worker-1", "worker", &db, &log).await;
    let worker1_pid = worker1.pid();

    let first_id = submit_via_http(web1.http(), "phase1-job").await;
    wait_task_succeeded(web1.http(), &first_id).await;
    wait_until("phase 1 worker cron fires", || {
        parsed_events(&log)
            .crons
            .iter()
            .any(|(_, pid)| *pid == worker1_pid)
    })
    .await;

    worker1.stop_gracefully().await;
    let carryover_to_all = submit_via_http(web1.http(), "carryover-to-all").await;
    web1.stop_gracefully().await;

    // 阶段 2：切为单个 `server.role=all` 进程，接手未完成任务、继续跑 Cron 并响应 HTTP。
    let all = spawn_node(dir.path(), "all-1", "all", &db, &log).await;
    let all_pid = all.pid();
    let ping_resp = http_request(all.http(), "GET", "/ping", None, None).await;
    assert_eq!(ping_resp.status, 200);
    assert_eq!(ping_resp.body.trim(), format!("ok:{all_pid}"));

    wait_task_succeeded(all.http(), &carryover_to_all).await;
    let all_job = submit_via_http(all.http(), "phase2-all-job").await;
    wait_task_succeeded(all.http(), &all_job).await;
    wait_until("phase 2 all cron fires", || {
        parsed_events(&log)
            .crons
            .iter()
            .any(|(_, pid)| *pid == all_pid)
    })
    .await;
    all.stop_gracefully().await;

    // 阶段 3：切回 `web + worker`，验证新任务与 Cron 无缝延续且全历史无重复执行。
    let web2 = spawn_node(dir.path(), "web-2", "web", &db, &log).await;
    let web2_pid = web2.pid();
    let carryover_back = submit_via_http(web2.http(), "phase3-back-to-split").await;
    let worker2 = spawn_node(dir.path(), "worker-2", "worker", &db, &log).await;
    let worker2_pid = worker2.pid();

    wait_task_succeeded(web2.http(), &carryover_back).await;
    wait_until("phase 3 worker2 cron fires", || {
        parsed_events(&log)
            .crons
            .iter()
            .any(|(_, pid)| *pid == worker2_pid)
    })
    .await;

    let ParsedEvents { tasks, crons } = parsed_events(&log);
    let expected_owners = [
        ("phase1-job", worker1_pid),
        ("carryover-to-all", all_pid),
        ("phase2-all-job", all_pid),
        ("phase3-back-to-split", worker2_pid),
    ];
    for (label, expected_pid) in expected_owners {
        let matched: Vec<u32> = tasks
            .iter()
            .filter(|(seen, _)| seen == label)
            .map(|(_, pid)| *pid)
            .collect();
        assert_eq!(
            matched,
            vec![expected_pid],
            "task `{label}` must run once on pid {expected_pid}; all tasks={tasks:?}"
        );
    }

    let mut seen_cron_ids = BTreeSet::new();
    for (task_id, pid) in &crons {
        assert_ne!(*pid, web2_pid, "web-2 must not execute cron");
        assert!(
            seen_cron_ids.insert(task_id.clone()),
            "duplicate cron execution across role switches for {task_id}: {crons:?}"
        );
    }
    assert_web_never_ran_background_ops(&web2).await;

    worker2.stop_gracefully().await;
    web2.stop_gracefully().await;
}
