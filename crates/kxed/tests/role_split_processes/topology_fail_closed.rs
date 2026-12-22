//! 场景 E：`server.role = "web"` 与 `server.multi_process = true` 下进程内内存面 fail-closed（`config check` 与启动均退出 78）。

use crate::support::{run_child_exit_code, sqlite_url};
use kxed::prelude::*;
use std::path::Path;
use std::process::ExitCode;

const CHILD_ENTRY: &str = "topology_fail_closed::child_topology_guard";
const MODE_ENV: &str = "KXED_TEST_TOPO_MODE";
const ROLE_ENV: &str = "KXED_TEST_TOPO_ROLE";
const MULTI_ENV: &str = "KXED_TEST_TOPO_MULTI_PROCESS";
const SURFACE_ENV: &str = "KXED_TEST_TOPO_SURFACE";
const ALLOW_ENV: &str = "KXED_TEST_TOPO_ALLOW";
const TASKS_DB_ENV: &str = "KXED_TEST_TOPO_TASKS_DB";

const EX_CONFIG: i32 = 78;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "child process entry for role_split_processes topology_fail_closed scenario"]
async fn child_topology_guard() {
    let mode = std::env::var(MODE_ENV).expect("MODE_ENV");
    let role = std::env::var(ROLE_ENV).expect("ROLE_ENV");
    let multi_process = std::env::var(MULTI_ENV).expect("MULTI_ENV") == "true";
    let surface = std::env::var(SURFACE_ENV).expect("SURFACE_ENV");
    let allow = std::env::var(ALLOW_ENV).unwrap_or_default();
    let tasks_db = std::env::var(TASKS_DB_ENV).expect("TASKS_DB_ENV");

    let mut loader = ConfigLoader::testing()
        .with_override("server.role", role.as_str())
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.shutdown.drain_delay", "0s")
        .unwrap();

    if multi_process {
        loader = loader.with_override("server.multi_process", true).unwrap();
    }
    if surface == "task_storage" {
        loader = loader
            .with_override("tasks.storage.url", "sqlite::memory:")
            .unwrap();
    } else {
        loader = loader
            .with_override("tasks.storage.url", tasks_db.as_str())
            .unwrap();
    }
    if !allow.is_empty() {
        loader = loader
            .with_override("fabric.allow_process_local", vec![allow.as_str()])
            .unwrap();
    }

    let base_app = App::new().without_logging().config(loader);
    let app = match surface.as_str() {
        "task_storage" => base_app,
        #[cfg(feature = "session")]
        "session" => base_app.plugin(kxed::plugins::session::SessionPlugin::new()),
        #[cfg(feature = "cache")]
        "cache" => base_app.plugin(kxed::plugins::cache::CachePlugin::new()),
        #[cfg(feature = "security")]
        "rate_limit" => base_app.plugin(kxed::plugins::security::SecurityPlugin::new()),
        other => panic!("unsupported surface `{other}` under current feature set"),
    };

    match mode.as_str() {
        "config_check" => {
            let outcome = app.call(["config", "check"]).await;
            print!("{}", outcome.stdout);
            eprint!("{}", outcome.stderr);
            std::process::exit(i32::from(outcome.code));
        }
        "serve" => {
            let result = match app.start().await {
                Ok(running) => running.shutdown().await,
                Err(error) => Err(error),
            };
            let code = kxed::__private::exit_code(result);
            if code == ExitCode::SUCCESS {
                std::process::exit(0);
            } else if code == ExitCode::from(EX_CONFIG as u8) {
                std::process::exit(EX_CONFIG);
            } else {
                std::process::exit(1);
            }
        }
        other => panic!("unknown topology check mode: {other}"),
    }
}

async fn assert_fail_closed_and_allow_override(
    db: &Path,
    role: &str,
    multi_process: bool,
    surface: &str,
) {
    let base_envs = |mode: &str, allow: &str| {
        vec![
            (MODE_ENV, mode.to_owned()),
            (ROLE_ENV, role.to_owned()),
            (MULTI_ENV, multi_process.to_string()),
            (SURFACE_ENV, surface.to_owned()),
            (ALLOW_ENV, allow.to_owned()),
            (TASKS_DB_ENV, sqlite_url(db)),
        ]
    };

    // 1. 未声明 fabric.allow_process_local 时，config check 与启动期均必须以退出码 78 fail-closed。
    for mode in ["config_check", "serve"] {
        let (code, stdout, stderr) = run_child_exit_code(CHILD_ENTRY, &base_envs(mode, "")).await;
        assert_eq!(
            code,
            Some(EX_CONFIG),
            "expected exit 78 for role={role}, multi_process={multi_process}, surface={surface}, mode={mode};\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        let combined = format!("{stdout}\n{stderr}");
        assert!(
            combined.contains("fabric.allow_process_local") || combined.contains(surface),
            "diagnostic should mention fabric.allow_process_local or `{surface}` (role={role}, multi_process={multi_process}, mode={mode}):\n{combined}"
        );
    }

    // 2. 显式声明 fabric.allow_process_local 后，config check 与启动期均放行（退出码 0）。
    for mode in ["config_check", "serve"] {
        let (code, stdout, stderr) =
            run_child_exit_code(CHILD_ENTRY, &base_envs(mode, surface)).await;
        assert_eq!(
            code,
            Some(0),
            "expected exit 0 with allow_process_local=[{surface}] for role={role}, multi_process={multi_process}, mode={mode};\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
    }
}

/// 场景 E（核心面，默认特性即可运行）：`server.role=web` 与 `server.multi_process=true` 搭配内存 Task 存储。
/// 依赖 `topology-guard` 合入后，未声明 `fabric.allow_process_local` 时 `config check` 与启动期均退出 78。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_e_multi_process_and_web_role_fail_closed_for_memory_task_storage() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("unused.sqlite");
    assert_fail_closed_and_allow_override(&db, "web", false, "task_storage").await;
    assert_fail_closed_and_allow_override(&db, "all", true, "task_storage").await;
}

/// 场景 E（扩展面）：验证内存 Session / Cache / RateLimit 在 `role=web` 与 `multi_process=true` 下同样 fail-closed（退出码 78）。
#[cfg(all(feature = "session", feature = "cache", feature = "security"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_e_multi_process_and_web_role_fail_closed_for_memory_session_cache_rate_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("shared_tasks.sqlite");
    for surface in ["session", "cache", "rate_limit"] {
        assert_fail_closed_and_allow_override(&db, "web", false, surface).await;
        assert_fail_closed_and_allow_override(&db, "all", true, surface).await;
    }
}
