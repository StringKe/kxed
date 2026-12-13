use kxed::config::ConfigLoader;
use kxed::fabric::{ProcessCapabilities, ProcessRole};
use kxed::plugin::{Plugin, PluginResult, PluginRun};
use kxed::App;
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
        "worker must expose management port for probes & drain"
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
