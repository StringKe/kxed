//! 冻结前确认进程已停住在 Linux 上读 `/proc/<pid>/stat`，写锁探测在 Linux 上跑的是另一套 `fcntl` 常量，macOS 开发机都验证不到；后面的场景经 `TestCluster::stop` 与 xtask 的冻结依赖它，所以可靠性阶段先在 Linux 上编译并运行它的用例。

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
