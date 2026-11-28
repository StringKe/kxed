//! 没经过 `#[kxed::main]` 的进程带着本 App 的命令运行：不启动服务、不写地址文件，以 64 结束并说明要用 `#[kxed::main]`。
//! 测试进程本身就没经过 `#[kxed::main]`，所以在子进程里把命令词放在 argv 首位重跑本用例。

use kxed::app::Exit;
use kxed::prelude::*;

const CHILD: &str = "KXED_TEST_APP_CHILD_UNDISPATCHED";
const TEST: &str = "undispatched_command::a_command_without_kxed_main_exits_64_without_serving";

async fn child(addr_file: String) {
    let config = crate::ephemeral::config()
        .with_override("server.addr_file", addr_file)
        .expect("addr_file override");
    let error = match App::new()
        .without_logging()
        .config(config)
        .supervise()
        .await
    {
        Ok(_) => panic!("the server started for a command that was not dispatched"),
        Err(error) => error,
    };
    assert_eq!(
        error.downcast_ref::<Exit>(),
        Some(&Exit { code: 64 }),
        "{error}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_without_kxed_main_exits_64_without_serving() {
    if let Ok(addr_file) = std::env::var(CHILD) {
        child(addr_file).await;
        return;
    }
    let directory = tempfile::tempdir().expect("tempdir");
    let addr_file = directory.path().join("addr.json");
    // libtest 把 `task dead list` 三个词也当作精确过滤条件，没有同名用例，只有本用例运行。
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["task", "dead", "list", TEST, "--exact", "--nocapture"])
        .env(CHILD, &addr_file)
        .output()
        .expect("spawn the child process");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("1 passed"), "{stdout}");
    assert!(
        stderr.contains("\"task\" is a command of this app") && stderr.contains("#[kxed::main]"),
        "{stderr}"
    );
    assert!(
        !addr_file.exists(),
        "the process wrote its address file, so the server started"
    );
}
