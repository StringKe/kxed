use crate::support;
use anyhow::{bail, Result};
use std::process::Command;

/// 带后端 feature 的包与各自的后端，按 `(目录, package, 后端 feature)` 列出；workspace 里别的成员会打开 sqlite 等后端，feature 合并后只在单后端下出现的 cfg 告警，`clippy` 与 `clippy-default` 都看不到。
pub(super) const BACKENDS: &[(&str, &str, &[&str])] = &[
    (
        "plugins/seaorm",
        "kxed-plugin-seaorm",
        &["postgres", "mysql", "sqlite"],
    ),
    (
        "plugins/auth",
        "kxed-plugin-auth",
        &["storage-postgres", "storage-mysql", "storage-sqlite"],
    ),
    (
        "plugins/session",
        "kxed-plugin-session",
        &[
            "storage-postgres",
            "storage-mysql",
            "storage-sqlite",
            "storage-redis",
        ],
    ),
    (
        "capabilities/task",
        "kxed-task",
        &[
            "storage-postgres",
            "storage-mysql",
            "storage-sqlite",
            "storage-redis",
        ],
    ),
    (
        "crates/kxed",
        "kxed",
        &[
            "seaorm-postgres",
            "seaorm-mysql",
            "seaorm-sqlite",
            "task-sqlite",
            "task-postgres",
            "task-mysql",
            "task-redis",
        ],
    ),
    (
        "plugins/livecell/fly",
        "kxed-livecell-fly",
        &["storage-postgres", "storage-mysql", "storage-sqlite"],
    ),
    (
        "plugins/state-machine",
        "kxed-plugin-state-machine",
        &[
            "storage-postgres",
            "storage-mysql",
            "storage-sqlite",
            "storage-redis",
        ],
    ),
];

pub(super) fn args(package: &str, feature: &str) -> Vec<String> {
    [
        "clippy",
        "--locked",
        "-p",
        package,
        "--no-default-features",
        "--features",
        feature,
        "--",
        "-D",
        "warnings",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// 逐个组合运行到底再汇总，一次给出全部失败的组合。
pub(super) fn run() -> Result<()> {
    let root = support::workspace_root();
    let mut failures = Vec::new();
    for (_, package, features) in BACKENDS {
        for feature in *features {
            let mut command = Command::new("cargo");
            command.current_dir(&root).args(args(package, feature));
            if let Err(error) = support::run(&mut command) {
                failures.push(format!("{package} --features {feature}: {error:#}"));
            }
        }
    }
    if !failures.is_empty() {
        bail!("{}", failures.join("\n"));
    }
    Ok(())
}
