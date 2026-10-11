use crate::support;
use kxed_example_plugin_stack::build_app;

/// `notes touch` 在服务进程的同一份配置上启动整套 plugin，提交 Task 后停机返回。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_notes_touch_command_submits_a_task_and_exits() {
    let outcome = build_app(support::ephemeral("test"))
        .call(["notes", "touch", "1", "--json"])
        .await;
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    let submitted: kxed::serde_json::Value =
        kxed::serde_json::from_str(&outcome.stdout).expect("one JSON document");
    assert_eq!(submitted["note"], 1, "{}", outcome.stdout);
    assert!(submitted["task_id"].is_string(), "{}", outcome.stdout);
}

/// 参数类型不符与未知命令都是用法错误，不启动 plugin。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn malformed_arguments_and_unknown_commands_exit_with_usage_errors() {
    let malformed = build_app(support::ephemeral("test"))
        .call(["notes", "touch", "first"])
        .await;
    assert_eq!(malformed.code, 64, "{}", malformed.stderr);
    assert!(malformed.stderr.contains("first"), "{}", malformed.stderr);
    assert!(malformed.stdout.is_empty(), "{}", malformed.stdout);

    let unknown = build_app(support::ephemeral("test"))
        .call(["notes", "tuch", "1"])
        .await;
    assert_eq!(unknown.code, 64, "{}", unknown.stderr);
    assert!(unknown.stderr.contains("touch"), "{}", unknown.stderr);
}
