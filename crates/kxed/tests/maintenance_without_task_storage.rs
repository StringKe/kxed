#![cfg(feature = "testing")]
//! 本文件没有 Task 声明，Task 存储不打开：`down` 与 `up` 写工作目录的维护文件。单进程部署照常执行并写明只作用于本机，
//! 部署配置按多进程写时拒绝执行并给出改法，不写文件。

use kxed::config::ConfigLoader;
use kxed::prelude::*;
use kxed::serde_json::{self, json, Value};
use kxed::testing::CommandOutcome;

async fn call(loader: ConfigLoader, argv: &[&str]) -> CommandOutcome {
    App::new()
        .without_logging()
        .config(loader)
        .call(argv.iter().copied())
        .await
}

fn document(outcome: &CommandOutcome) -> Value {
    assert_eq!(outcome.code, 0, "{}\n{}", outcome.stdout, outcome.stderr);
    serde_json::from_str(&outcome.stdout).expect("one JSON document")
}

/// 维护文件相对工作目录，用例切到临时目录；同一进程只有这一个用例，切换工作目录不影响别的用例。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_local_maintenance_file_is_used_only_by_a_single_process_configuration() {
    let directory = tempfile::tempdir().unwrap();
    std::env::set_current_dir(directory.path()).unwrap();
    let file = std::env::current_dir().unwrap().join("kxed-maintenance");

    let clustered = [
        ("fabric.seeds", json!(["10.0.0.2:7946"])),
        ("fabric.placement.expected_nodes", json!(3)),
    ];
    for (key, value) in clustered {
        let loader = ConfigLoader::testing().with_override(key, value).unwrap();
        for argv in [&["down", "--force"][..], &["up"][..]] {
            let refused = call(loader.clone(), argv).await;
            assert_eq!(refused.code, 69, "{key} {argv:?}: {}", refused.stderr);
            assert!(
                refused.stderr.contains("tasks.storage.url"),
                "{key} {argv:?}: {}",
                refused.stderr
            );
            assert!(!file.exists(), "{key} {argv:?} wrote the local file");
        }
    }

    let down = call(ConfigLoader::testing(), &["down", "--force", "--json"]).await;
    let shown = document(&down);
    assert_eq!(shown["maintenance"], true, "{shown}");
    assert_eq!(shown["scope"], "local", "{shown}");
    assert_eq!(shown["file"], file.display().to_string(), "{shown}");
    assert!(file.is_file());
    let text = call(ConfigLoader::testing(), &["down", "--force"]).await;
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert!(
        text.stderr
            .contains("only to serving processes on this machine"),
        "{}",
        text.stderr
    );

    let up = document(&call(ConfigLoader::testing(), &["up", "--json"]).await);
    assert_eq!(up["maintenance"], false, "{up}");
    assert_eq!(up["scope"], "local", "{up}");
}
