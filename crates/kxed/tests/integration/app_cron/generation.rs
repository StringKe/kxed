use super::{every_second, hourly, names, Digest};
use kxed::prelude::*;
use kxed::{RuntimeConfig, TaskSpec};

/// 代次只来自部署配置 `tasks.cron.generation`，同一个 binary 换代次不需要重新构建。
pub(super) fn storage(directory: &tempfile::TempDir, generation: u64) -> RuntimeConfig {
    let tasks = directory.path().join("tasks.sqlite");
    let mut loader = ConfigLoader::testing()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .unwrap()
        .with_override("tasks.cron.generation", generation.to_string())
        .unwrap();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader.with_override(key, "127.0.0.1:0").unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap()).unwrap()
}

/// 第 2 版把 `Digest` 改成每秒一次并新加 `weekly`，其余版本每小时一次。
async fn start(directory: &tempfile::TempDir, generation: u64, release: u8) -> kxed::Running {
    let schedule = if release == 2 {
        every_second()
    } else {
        hourly()
    };
    let mut app = App::new()
        .runtime_config(storage(directory, generation))
        .cron(Digest, schedule, TaskOptions::default());
    if release == 2 {
        app = app.cron_named("weekly", Digest, hourly(), TaskOptions::default());
    }
    app.start().await.unwrap()
}

async fn digest_expression(running: &kxed::Running) -> String {
    running
        .app()
        .cron_schedules::<Digest>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .find(|schedule| schedule.name.as_deref() == Some(Digest::IDENTITY))
        .expect("App::cron(Digest) is declared by every release")
        .expression
}

/// 滚动发布中旧代次的进程重启既不撤掉、也不改写新版本的 `App::cron`；回退时给旧产物配更高的代次，旧声明才重新生效。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_older_cron_generation_keeps_plans_added_by_a_newer_one() {
    let directory = tempfile::tempdir().unwrap();
    let identity = Some(Digest::IDENTITY.to_owned());
    let mut both = vec![identity.clone(), Some("weekly".to_owned())];
    both.sort();

    let v1 = start(&directory, 1, 1).await;
    let v1_expression = digest_expression(&v1).await;
    v1.shutdown().await.unwrap();
    let v2 = start(&directory, 2, 2).await;
    assert_eq!(names(&v2).await, both);
    let v2_expression = digest_expression(&v2).await;
    assert_ne!(v2_expression, v1_expression);
    v2.shutdown().await.unwrap();

    let restarted = start(&directory, 1, 1).await;
    assert_eq!(
        names(&restarted).await,
        both,
        "generation 1 must not retire a plan declared by generation 2"
    );
    assert_eq!(
        digest_expression(&restarted).await,
        v2_expression,
        "generation 1 must not overwrite a plan declared by generation 2"
    );
    restarted.shutdown().await.unwrap();

    let rollback = start(&directory, 3, 1).await;
    assert_eq!(names(&rollback).await, vec![identity]);
    assert_eq!(digest_expression(&rollback).await, v1_expression);
    rollback.shutdown().await.unwrap();
}

/// 代次不是 u64、宽限期为零时在读配置时 fail-closed，错误指名公开键且不回显输入值。
#[test]
fn invalid_cron_config_fails_closed_by_public_key() {
    for (key, value, named) in [
        ("tasks.cron.generation", "release-7", "generation"),
        ("tasks.cron.misfire_grace", "0s", "cron.misfire_grace"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        let error = RuntimeConfig::from_repository(repository)
            .err()
            .unwrap_or_else(|| panic!("{key}={value} must fail closed"))
            .to_string();
        assert!(error.contains(named), "{key}: {error}");
        assert!(!error.contains("release-7"), "{key}: {error}");
    }
}
