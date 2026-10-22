//! 运维命令：`feature enable` 与 `feature disable` 在命令进程里写覆盖，服务进程重读后读到；
//! 没有声明的名字与越界的 scope 按用法错误拒绝，内存库以 503 拒绝。

use crate::support::{args, command_process, run, serving, sqlite, until_async};
use kxed_core::command::ParsedArgs;
use kxed_core::StatusCode;
use kxed_plugin_features::AppCtxFeatures;
use serde_json::json;

#[tokio::test]
async fn commands_write_overrides_that_serving_processes_pick_up() {
    let db = sqlite();
    let mut command = command_process(&db.url).await;
    let mut server = serving(&db.url).boot().await.unwrap();
    let watching = server.app().features().unwrap();
    assert!(!watching.is_active("dark", "user:7").await.unwrap());

    let enable = ["feature", "enable"];
    let one = run(
        command.app(),
        &enable,
        &args(&[("feature", "dark"), ("scope", "user:7")]),
    )
    .await
    .unwrap();
    assert_eq!(
        one.to_json(),
        json!({ "feature": "dark", "scope": "user:7", "active": true })
    );
    until_async(
        "the serving process to read the scope override",
        async || watching.is_active("dark", "user:7").await.unwrap(),
    )
    .await;

    let disable = ["feature", "disable"];
    let all = run(command.app(), &disable, &args(&[("feature", "launched")]))
        .await
        .unwrap();
    assert_eq!(
        all.to_json(),
        json!({ "feature": "launched", "scope": null, "active": false })
    );
    until_async(
        "the serving process to read the global override",
        async || !watching.is_active("launched", "user:1").await.unwrap(),
    )
    .await;
    assert!(command
        .app()
        .features()
        .unwrap()
        .is_active("dark", "user:7")
        .await
        .unwrap());

    let unknown = run(command.app(), &enable, &args(&[("feature", "nope")]))
        .await
        .unwrap_err();
    assert_eq!(
        (unknown.status(), unknown.code()),
        (StatusCode::BAD_REQUEST, Some("usage"))
    );
    let long = "s".repeat(256);
    let scoped = args(&[("feature", "dark"), ("scope", long.as_str())]);
    let invalid = run(command.app(), &enable, &scoped).await.unwrap_err();
    assert_eq!(invalid.code(), Some("usage"));
    drop(watching);
    server.shutdown().await.unwrap();
    command.shutdown().await.unwrap();
}

/// 内存库上命令进程写的是自己的表，服务进程读不到：命令以 503 拒绝，不报「已写入」。
#[tokio::test]
async fn an_in_memory_database_refuses_the_feature_commands() {
    let mut running = command_process("sqlite::memory:").await;
    for path in [["feature", "enable"], ["feature", "disable"]] {
        let mut parsed = ParsedArgs::new();
        parsed.push("feature", "dark");
        let error = run(running.app(), &path, &parsed)
            .await
            .expect_err("a process-local database is refused");
        assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
    }
    running.shutdown().await.unwrap();
}
