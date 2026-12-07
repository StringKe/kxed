use crate::support;
use anyhow::{bail, Result};
use std::process::Command;

/// 带后端 feature 的包与各自的后端，按 `(目录, package, 后端 feature)` 列出；workspace 里别的成员会打开 sqlite 等后端，feature 合并后只在单后端下出现的 cfg 告警，`clippy` 与 `clippy-default` 都看不到。
pub(super) const BACKENDS: &[(&str, &str, &[&str])] = &[
    (
        "crates/plugins",
        "kxed-plugins",
        &[
            "seaorm-postgres",
            "seaorm-mysql",
            "seaorm-sqlite",
            "auth-postgres",
            "auth-mysql",
            "auth-sqlite",
            "session-sql",
            "session-redis",
            "state-machine-postgres",
            "state-machine-mysql",
            "state-machine-sqlite",
            "state-machine-redis",
        ],
    ),
    (
        "crates/runtime",
        "kxed-runtime",
        &["task-postgres", "task-mysql", "task-sqlite", "task-redis"],
    ),
    (
        "crates/livecell",
        "kxed-livecell",
        &["fly-postgres", "fly-mysql", "fly-sqlite"],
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
            "livecell-sdui",
            "cache-http",
            "redis",
            "i18n",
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
            command
                .current_dir(&root)
                .env("CARGO_INCREMENTAL", "0")
                .args(args(package, feature));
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
