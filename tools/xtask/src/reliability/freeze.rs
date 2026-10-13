//! 冻结前的写锁检查在 Linux 上读 `/proc`，macOS 开发机编译不到这条分支；
//! 后面的场景经 `TestCluster::stop` 与 xtask 的冻结依赖它，所以可靠性阶段先在 Linux 上编译并运行它的用例。

use crate::support::{self, evidence::Evidence};
use anyhow::Result;
use std::process::Command;

pub(super) const CHECKS: &[&[&str]] = &[
    &[
        "clippy",
        "--locked",
        "-p",
        "kxed",
        "--features",
        "testing",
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
        "kxed",
        "--features",
        "testing",
        "--lib",
        "-E",
        "test(/testing::freeze/)",
    ],
    &["test", "--locked", "-p", "xtask", "freeze"],
];

pub fn evidence() -> Result<Evidence> {
    if !cfg!(target_os = "linux") {
        return Ok(Evidence::Unknown(
            "the /proc write-lock check before a freeze only compiles on Linux".into(),
        ));
    }
    let root = support::workspace_root();
    for args in CHECKS {
        support::run(Command::new("cargo").current_dir(&root).args(*args))?;
    }
    Ok(Evidence::Pass)
}
