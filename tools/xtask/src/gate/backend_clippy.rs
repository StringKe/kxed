use crate::support;
use anyhow::{Result, bail};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const PACKAGE_FILTER_ENV: &str = "KXED_CLIPPY_BACKENDS_PACKAGE";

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
            "batch-ingest",
            "nsh-sql",
            "rpc-mcp",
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

/// 按包名筛选要独立编译的特性，未设置或空字符串时返回全部组合。
pub(super) fn select_backends(
    filter: Option<&str>,
) -> Result<Vec<(&'static str, &'static str, &'static [&'static str])>> {
    let Some(raw) = filter else {
        return Ok(BACKENDS.to_vec());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(BACKENDS.to_vec());
    }
    let known: Vec<&str> = BACKENDS.iter().map(|(_, package, _)| *package).collect();
    let mut requested = HashSet::new();
    for item in trimmed.split(',') {
        let package = item.trim();
        if package.is_empty() {
            bail!(
                "{PACKAGE_FILTER_ENV} contains an empty package name: {raw:?}; valid packages: {}",
                known.join(", ")
            );
        }
        if !known.contains(&package) {
            bail!(
                "unknown package {package:?} in {PACKAGE_FILTER_ENV}; valid packages: {}",
                known.join(", ")
            );
        }
        if !requested.insert(package) {
            bail!("duplicate package {package:?} in {PACKAGE_FILTER_ENV}");
        }
    }
    Ok(BACKENDS
        .iter()
        .copied()
        .filter(|(_, package, _)| requested.contains(package))
        .collect())
}

/// 每个包一条并行通道、各用自己的 target 目录（共用一个会被 Cargo 的构建锁串行化），通道内逐个 feature 运行到底再汇总，一次给出全部失败的组合。
pub(super) fn run() -> Result<()> {
    let filter = std::env::var(PACKAGE_FILTER_ENV).ok();
    let selected = select_backends(filter.as_deref())?;
    let root = support::workspace_root();
    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("target"), PathBuf::from)
        .join("clippy-backends");
    let failures: Vec<String> = std::thread::scope(|scope| {
        let lanes: Vec<_> = selected
            .into_iter()
            .map(|(_, package, features)| {
                let root = &root;
                let target_dir = target_root.join(package);
                scope.spawn(move || lane(root, &target_dir, package, features))
            })
            .collect();
        lanes
            .into_iter()
            .flat_map(|lane| {
                lane.join()
                    .unwrap_or_else(|_| vec!["clippy-backends lane panicked".to_owned()])
            })
            .collect()
    });
    if !failures.is_empty() {
        bail!("{}", failures.join("\n"));
    }
    Ok(())
}

fn lane(root: &Path, target_dir: &Path, package: &str, features: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for feature in features {
        let mut command = Command::new("cargo");
        command
            .current_dir(root)
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_TARGET_DIR", target_dir)
            .args(args(package, feature));
        support::toolchain::prepend_toolchain_bin(&mut command);
        let started = std::time::Instant::now();
        let label = format!("{package} --features {feature}");
        match command.output() {
            Ok(output) if output.status.success() => {
                println!("= {:.1}s clippy {label}", started.elapsed().as_secs_f64());
            }
            Ok(output) => {
                eprintln!("{}", String::from_utf8_lossy(&output.stderr));
                failures.push(format!("{label}: {}", output.status));
            }
            Err(error) => failures.push(format!("{label}: could not run cargo: {error}")),
        }
    }
    failures
}
