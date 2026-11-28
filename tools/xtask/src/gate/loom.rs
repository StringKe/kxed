//! `loom`：在 `cfg(kxed_loom)` 下运行各 crate 的 `loom_model` 用例，检查自写同步结构的线程交错；包清单取自 manifest 里 `[target.'cfg(kxed_loom)'.dependencies]` 声明了 loom 的成员，每个成员按 `BASELINE` 的用例数逐个核对，少跑、漏跑与被 `#[ignore]` 屏蔽都判 FAIL。

use crate::support;
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CFG: &str = "kxed_loom";
/// `RUSTFLAGS` 不同的构建会让共用目录里的依赖产物失效，与默认 `target/` 共用就要来回全量重编。
const TARGET_DIR: &str = "target/loom";
const MAX_PREEMPTIONS: &str = "3";
const FILTER: &str = "loom_model";
/// 单成员上限。最慢的成员首次 release 建依赖约 3 分钟，其余秒级。
const DEADLINE: Duration = Duration::from_secs(900);

/// 每个成员的 `loom_model` 用例数，增删模型时同步改这里：数字对不上说明某个模型没被选中、被整体注释掉或被改名。
const BASELINE: &[(&str, usize)] = &[
    ("kxed", 9),
    ("kxed-core", 6),
    ("kxed-fabric", 12),
    ("kxed-livecell", 5),
    ("kxed-plugin-auth", 2),
    ("kxed-plugin-inspect", 2),
    ("kxed-plugin-livecell", 2),
    ("kxed-plugin-security", 1),
    ("kxed-plugin-session", 1),
    ("kxed-plugin-templates", 2),
    ("kxed-presence", 4),
    ("kxed-resident", 1),
    ("kxed-task", 7),
];

pub fn run() -> Result<()> {
    let root = support::workspace_root();
    let packages = packages(&support::cargo_metadata(&root)?)?;
    if packages.is_empty() {
        bail!("no workspace member declares loom under cfg({CFG})");
    }
    let expected: Vec<&str> = BASELINE.iter().map(|(name, _)| *name).collect();
    ensure!(
        packages == expected,
        "loom packages {packages:?} differ from the baseline {expected:?}"
    );
    let mut failures = Vec::new();
    for (package, tests) in BASELINE {
        let log = match run_package(&root, package) {
            Ok(log) => log,
            Err(error) => {
                failures.push(format!("{error:#}"));
                continue;
            }
        };
        let totals = totals(&log);
        if totals.empty > 0 {
            failures.push(format!("{package} ran a test binary with no {FILTER} test"));
        }
        if totals.ignored > 0 {
            failures.push(format!(
                "{package} ignored {} of its loom models",
                totals.ignored
            ));
        }
        if totals.passed != *tests {
            failures.push(format!(
                "{package} ran {} {FILTER} tests, baseline is {tests}",
                totals.passed
            ));
        }
        println!("{package}: {} {FILTER} tests passed", totals.passed);
    }
    if !failures.is_empty() {
        bail!(
            "loom models do not match the baseline:\n{}",
            failures.join("\n")
        );
    }
    Ok(())
}

/// 单独跑一个成员，输出落到 `target/loom` 下的日志：边跑边读管道会在输出填满缓冲时把子进程卡住。
fn run_package(root: &Path, package: &str) -> Result<String> {
    let log = root.join(TARGET_DIR).join(format!("gate-{package}.log"));
    std::fs::create_dir_all(log.parent().context("loom log has no parent")?)?;
    let file = std::fs::File::create(&log)?;
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("RUSTFLAGS", format!("--cfg {CFG}"))
        .env("CARGO_TARGET_DIR", root.join(TARGET_DIR))
        .env("LOOM_MAX_PREEMPTIONS", MAX_PREEMPTIONS)
        .args([
            "test",
            "--locked",
            "--release",
            "--lib",
            "-p",
            package,
            FILTER,
        ])
        .stdout(Stdio::from(file.try_clone()?))
        .stderr(Stdio::from(file));
    println!("+ {}", support::command_display(&command));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("could not run cargo test for {package}"))?;
    let deadline = Instant::now() + DEADLINE;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            terminate(&mut child);
            bail!(
                "loom models for {package} did not finish within {}s",
                DEADLINE.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let output = std::fs::read_to_string(&log).unwrap_or_default();
    print!("{output}");
    ensure!(
        status.success(),
        "loom models for {package} failed: {status}"
    );
    Ok(output)
}

/// 超时后结束整棵子进程树：子进程以 `process_group(0)` 起步，负 pid 覆盖 cargo 与它派生的全部进程，避免测试二进制在 cargo 退出后被 reparent 继续运行。
fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg(format!("-{}", child.id()))
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 声明了 `cfg(kxed_loom)` 下 loom 普通依赖（lib 被别的 crate 编译时也要解析 `loom::sync`）的 workspace 成员，按名字排序。
fn packages(metadata: &Value) -> Result<Vec<String>> {
    let members = metadata["packages"]
        .as_array()
        .context("cargo metadata has no packages")?;
    let mut names: Vec<String> = members
        .iter()
        .filter(|package| {
            package["dependencies"]
                .as_array()
                .is_some_and(|dependencies| {
                    dependencies.iter().any(|dependency| {
                        dependency["name"] == "loom"
                            && dependency["target"] == format!("cfg({CFG})").as_str()
                    })
                })
        })
        .filter_map(|package| package["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    Ok(names)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Totals {
    passed: usize,
    ignored: usize,
    empty: usize,
}

/// 从 cargo test 的输出里取 `running N tests` 与 `test result:` 行；被 `#[ignore]` 的用例仍计入 `running`，只体现在 `ignored` 上，因此两者都要看。
fn totals(stdout: &str) -> Totals {
    let mut totals = Totals::default();
    for line in stdout.lines() {
        let line = line.trim();
        if line == "running 0 tests" {
            totals.empty += 1;
        } else if let Some(rest) = line.strip_prefix("test result: ") {
            for field in rest.split(';') {
                let field = field.trim();
                // 首个字段是 `ok. 3 passed` 或 `FAILED. 2 passed`，数字取 `passed` 前最后一个词。
                if let Some(head) = field.strip_suffix(" passed") {
                    totals.passed += count(head);
                } else if let Some(head) = field.strip_suffix(" ignored") {
                    totals.ignored += count(head);
                }
            }
        }
    }
    totals
}

fn count(head: &str) -> usize {
    head.split_whitespace()
        .last()
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn packages_come_from_the_cfg_gated_loom_dependency() {
        let metadata = serde_json::json!({"packages": [
            {"name": "b", "dependencies": [{"name": "loom", "kind": null, "target": "cfg(kxed_loom)"}]},
            {"name": "a", "dependencies": [{"name": "loom", "kind": null, "target": "cfg(kxed_loom)"}]},
            {"name": "plain", "dependencies": [{"name": "loom", "kind": null, "target": null}]},
            {"name": "other", "dependencies": [{"name": "tokio", "kind": null, "target": "cfg(kxed_loom)"}]},
            {"name": "none", "dependencies": []}
        ]});
        assert_eq!(super::packages(&metadata).unwrap(), ["a", "b"]);
    }

    #[test]
    fn the_baseline_lists_every_member_that_declares_loom() {
        let root = crate::support::workspace_root();
        let packages = super::packages(&crate::support::cargo_metadata(&root).unwrap()).unwrap();
        let expected: Vec<String> = super::BASELINE
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .collect();
        assert_eq!(packages, expected);
    }

    #[test]
    fn ignored_models_are_counted_even_though_they_are_discovered() {
        let stdout = "\nrunning 4 tests\ntest a::loom_model::x ... ok\ntest b::loom_model::y ... ignored\n\ntest result: ok. 2 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(
            super::totals(stdout),
            super::Totals {
                passed: 2,
                ignored: 2,
                empty: 0
            }
        );
    }

    #[test]
    fn a_binary_that_filtered_out_every_test_is_counted() {
        let stdout = "running 1 test\ntest x::loom_model::y ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(super::totals(stdout).empty, 1);
        assert_eq!(super::totals("running 2 tests\n").passed, 0);
    }
}
