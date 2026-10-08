use crate::support;
use kxed_example_plugin_stack::admin;

/// 管理命令在服务进程的同一份配置上启动整套 plugin，提交 Task 后停机返回。
#[test]
fn the_touch_note_command_submits_a_task_and_exits() {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let loader = support::ephemeral_binds(support::loader("test"));
            admin::touch_note(loader, 1).await.unwrap();
        });
}

#[test]
fn unknown_arguments_leave_main_to_start_the_service() {
    kxed::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            assert!(admin::dispatch(std::iter::empty()).await.is_none());
            let serve = ["--help".to_owned()].into_iter();
            assert!(admin::dispatch(serve).await.is_none());
            let missing = ["touch-note".to_owned()].into_iter();
            let error = admin::dispatch(missing).await.unwrap().unwrap_err();
            assert!(
                error.to_string().contains("usage: touch-note <id>"),
                "{error}"
            );
        });
}
