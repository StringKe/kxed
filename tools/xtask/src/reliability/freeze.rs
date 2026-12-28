//! 发出 SIGSTOP 后确认进程已停住，在 Linux 上读的是 `/proc/<pid>/stat`，写锁探测在 Linux 上用另一套 `fcntl` 常量，
//! 这两处在 macOS 开发机上都验证不到。后面的场景经 `TestCluster::stop` 与 xtask 的冻结依赖这套代码，所以可靠性阶段先在 Linux 上编译并运行它的用例。

use crate::support::{self, evidence::Evidence};
use anyhow::Result;
use std::process::Command;

pub(super) const CHECKS: &[&[&str]] = &[
    &[
        "clippy",
        "--locked",
        "-p",
        "kxed-utils",
        "--lib",
        "--tests",
        "--",
        "-D",
        "warnings",
    ],
    &[
        "nextest",
        "run",
        "--locked",
        "-p",
        "kxed-utils",
        "--lib",
        "-E",
        "test(/freeze/)",
    ],
];

pub fn evidence() -> Result<Evidence> {
    if !cfg!(target_os = "linux") {
        return Ok(Evidence::Unknown(
            "the Linux branch of the freeze check only runs on Linux".into(),
        ));
    }
    let root = support::workspace_root();
    for args in CHECKS {
        support::run(Command::new("cargo").current_dir(&root).args(*args))?;
    }
    Ok(Evidence::Pass)
}
