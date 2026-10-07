use crate::{
    code_shape, default_smoke, docs_check, fuzz, guide_check, livecell_cluster_smoke,
    manifest_check, package, perf_smoke, task_cluster_smoke,
};
use anyhow::Result;

pub enum Action {
    /// 在当前进程里直接跑，避免嵌套 cargo 重新构建 xtask 自己。
    InProcess(fn() -> Result<()>),
    Spawn {
        program: &'static str,
        args: &'static [&'static str],
        cwd: Option<&'static str>,
        env: &'static [(&'static str, &'static str)],
    },
    /// 子步骤同时运行并汇总全部失败；子步骤名仍可用 `--only` 单独选择。
    Concurrent(Vec<Step>),
}

pub struct Step {
    pub name: &'static str,
    pub action: Action,
}

const ALL_FEATURES: &[(&str, &str)] = &[("CARGO_TARGET_DIR", "target/all-features")];
const DEFAULT_FEATURES: &[(&str, &str)] = &[];
/// HTML 只是 lint 的副产物，不发布；stable rustdoc 没有不产 HTML 的 lint 方式。
const RUSTDOC_LINT: &[(&str, &str)] = &[
    ("CARGO_TARGET_DIR", "target/all-features"),
    ("RUSTDOCFLAGS", "-D warnings"),
];
/// release 已要求 docker；本机缺 promtool、kubeconform、systemd-analyze、Caddy、NGINX 时改用固定 digest 的容器，不留 SKIP。
const DEPLOY_DOCKER: &[(&str, &str)] = &[("KXED_DEPLOY_DOCKER", "1")];
const ENGINE: Option<&str> = Some("plugins/livecell/engine");

fn spawn(
    name: &'static str,
    program: &'static str,
    args: &'static [&'static str],
    cwd: Option<&'static str>,
    env: &'static [(&'static str, &'static str)],
) -> Step {
    Step {
        name,
        action: Action::Spawn {
            program,
            args,
            cwd,
            env,
        },
    }
}

fn in_process(name: &'static str, run: fn() -> Result<()>) -> Step {
    Step {
        name,
        action: Action::InProcess(run),
    }
}

fn concurrent(name: &'static str, parts: Vec<Step>) -> Step {
    Step {
        name,
        action: Action::Concurrent(parts),
    }
}

/// 每个 example 单独一次 cargo 调用，与各 smoke 自己的构建命令相同：
/// 合成一次调用会统一 feature，产出与 smoke 实际运行的不同的二进制。
fn smoke_build() -> Result<()> {
    default_smoke::build_examples()?;
    task_cluster_smoke::spawn::build_example()?;
    livecell_cluster_smoke::build_example()?;
    super::browser::build()?;
    Ok(())
}

/// 顺序与 `CONTRIBUTING.md` 一致。`--all-features` 各步用独立 `CARGO_TARGET_DIR`，
/// 其余 default features 的步骤必须连续，中间插入 all-features 会互相失效缓存。
/// `smoke-build` 排在 bundle 之后：Livecell example 经 `include_str!` 内嵌 `assets/`。
pub fn all() -> Vec<Step> {
    vec![
        in_process("msrv", super::msrv::run),
        spawn(
            "fmt",
            "cargo",
            &["fmt", "--all", "--", "--check"],
            None,
            DEFAULT_FEATURES,
        ),
        spawn(
            "xtask-test",
            "cargo",
            &["test", "--locked", "-p", "xtask"],
            None,
            DEFAULT_FEATURES,
        ),
        in_process("code-shape", || code_shape::run(Vec::new())),
        in_process("manifest-check", manifest_check::run),
        in_process("docs-check", docs_check::run),
        in_process("advisory", super::advisory::run),
        in_process("fuzz-check", fuzz::check),
        spawn(
            "clippy",
            "cargo",
            &[
                "clippy",
                "--locked",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--",
                "-D",
                "warnings",
            ],
            None,
            ALL_FEATURES,
        ),
        // 构建与运行分两步计时，`test` 复用 `test-build` 的产物。
        spawn(
            "test-build",
            "cargo",
            &[
                "nextest",
                "run",
                "--locked",
                "--workspace",
                "--exclude",
                "xtask",
                "--all-targets",
                "--all-features",
                "--no-run",
            ],
            None,
            ALL_FEATURES,
        ),
        // `cargo test` 逐个串行运行约一百个测试 binary；nextest 跨 binary 并行。doctest 由下一步覆盖。
        // xtask 的测试已由 xtask-test 步运行。
        spawn(
            "test",
            "cargo",
            &[
                "nextest",
                "run",
                "--locked",
                "--no-fail-fast",
                "--workspace",
                "--exclude",
                "xtask",
                "--all-targets",
                "--all-features",
            ],
            None,
            ALL_FEATURES,
        ),
        in_process("doctest", super::doctest::run),
        // 两者用不同的 target 目录，互不等 cargo 锁。
        concurrent(
            "examples-and-guides",
            vec![
                spawn(
                    "examples",
                    "cargo",
                    &[
                        "check",
                        "--locked",
                        "-p",
                        "kxed-example-*",
                        "-p",
                        "renamed-event-consumer",
                        "-p",
                        "renamed-facade-consumer",
                        "-p",
                        "renamed-resident-consumer",
                        "-p",
                        "renamed-task-consumer",
                    ],
                    None,
                    DEFAULT_FEATURES,
                ),
                in_process("guide-check", guide_check::run),
            ],
        ),
        spawn("browser-check", "vp", &["check"], ENGINE, DEFAULT_FEATURES),
        spawn("browser-test", "vp", &["test"], ENGINE, DEFAULT_FEATURES),
        spawn(
            "browser-bundle",
            "vp",
            &["run", "bundle"],
            ENGINE,
            DEFAULT_FEATURES,
        ),
        in_process("browser-assets-clean", super::assets::browser_assets_clean),
        in_process("smoke-build", smoke_build),
        // 三者固定端口互不相交（8080 等默认端口、181xx、182xx），各自的构建在 smoke-build 之后是 no-op。
        concurrent(
            "cluster-smokes",
            vec![
                in_process("default-process-smoke", default_smoke::run),
                in_process("livecell-cluster-smoke", livecell_cluster_smoke::run),
                in_process("task-cluster-smoke", task_cluster_smoke::run),
            ],
        ),
        in_process("browser-regression", super::browser::run),
    ]
}

/// 只保护发布产物与部署配置的检查，发布或部署前运行，不进入日常 gate。
pub fn release() -> Vec<Step> {
    vec![
        in_process("package", package::run),
        spawn(
            "license",
            "cargo",
            &["deny", "--locked", "check", "licenses"],
            None,
            DEFAULT_FEATURES,
        ),
        spawn(
            "rustdoc",
            "cargo",
            &[
                "doc",
                "--locked",
                "--workspace",
                "--exclude",
                "xtask",
                "--no-deps",
                "--all-features",
                "--lib",
            ],
            None,
            RUSTDOC_LINT,
        ),
        spawn(
            "compose",
            "deploy/compose/validate.sh",
            &[],
            None,
            DEFAULT_FEATURES,
        ),
        spawn(
            "deploy-static",
            "tests/deploy/static.sh",
            &[],
            None,
            DEPLOY_DOCKER,
        ),
        in_process("perf-smoke", perf_smoke::run),
    ]
}
