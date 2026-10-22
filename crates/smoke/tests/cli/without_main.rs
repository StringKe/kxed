//! 不经 `#[kxed::main]` 的 binary 带本 App 的命令词启动：命令没有被分发，服务也没有启动，进程以 64 结束并在 stderr 指向 `#[kxed::main]`。

use crate::support::{run_bin, Workdir};

const EXE: &str = env!("CARGO_BIN_EXE_without_main");

#[test]
fn without_main_a_command_word_is_refused_and_the_server_is_not_started() {
    let work = Workdir::create();
    let refused = run_bin(&work, EXE, &["about"]);
    refused.expect_code(64);
    assert!(refused.stdout.is_empty(), "{refused}");
    assert!(
        refused
            .stderr
            .contains("\"about\" is a command of this app"),
        "{refused}"
    );
    assert!(refused.stderr.contains("#[kxed::main]"), "{refused}");
    assert!(!work.addr_file().exists(), "the server was started");
}
