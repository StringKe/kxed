use crate::{
    code_shape, default_process_smoke, docs_check, fuzz, guide_check, livecell_cluster_smoke,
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

const NO_ENV: &[(&str, &str)] = &[];
/// HTML 只是 lint 的副产物，不发布；stable rustdoc 没有不产 HTML 的 lint 方式。
const RUSTDOC_LINT: &[(&str, &str)] = &[("RUSTDOCFLAGS", "-D warnings")];
const LIVECELL_WEB: Option<&str> = Some("crates/livecell/web");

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

/// 每个 example 单独一次 cargo 调用，与各 smoke 自己的构建命令相同：合成一次调用会统一 feature，产出与 smoke 实际运行的不同的二进制。
fn smoke_build() -> Result<()> {
    default_process_smoke::build_examples()?;
    task_cluster_smoke::spawn::build_example()?;
    livecell_cluster_smoke::build_example()?;
    super::browser::build()?;
    Ok(())
}

pub(crate) fn fmt_step() -> Step {
    spawn(
        "fmt",
        "cargo",
        &["fmt", "--all", "--", "--check"],
        None,
        NO_ENV,
    )
}

pub(crate) fn xtask_test_step() -> Step {
    spawn(
        "xtask-test",
        "cargo",
        &["test", "--locked", "-p", "xtask"],
        None,
        NO_ENV,
    )
}

pub(crate) fn code_shape_step() -> Step {
    in_process("code-shape", || code_shape::run(Vec::new()))
}

pub(crate) fn manifest_check_step() -> Step {
    in_process("manifest-check", manifest_check::run)
}

pub(crate) fn docs_check_step() -> Step {
    in_process("docs-check", || docs_check::run(Vec::new()))
}

pub(crate) fn procedure_integration_step() -> Step {
    spawn(
        "procedure-integration",
        "cargo",
        &[
            "nextest",
            "run",
            "--locked",
            "-p",
            "kxed-runtime",
            "--features",
            "procedure,procedure-host,testing",
            "--test",
            "procedure_integration",
        ],
        None,
        NO_ENV,
    )
}

pub(crate) fn clippy_step() -> Step {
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
        NO_ENV,
    )
}

pub(crate) fn clippy_default_step() -> Step {
    // feature 门控的代码在 default features 下会变成未用或缺符号，只有 all-features 编译时拦不住。
    spawn(
        "clippy-default",
        "cargo",
        &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        None,
        NO_ENV,
    )
}

pub(crate) fn clippy_backends_step() -> Step {
    in_process("clippy-backends", super::backend_clippy::run)
}

/// 顺序与 `CONTRIBUTING.md` 一致：两组 feature 的中间产物按哈希共存于同一 `target/`，只有不带哈希的最终二进制会被另一组重新链接，所以 `smoke-build` 与 smoke 之间不插入 all-features 构建；Livecell example 经 `include_str!` 内嵌 `assets/`，`smoke-build` 排在 bundle 之后。
pub fn all() -> Vec<Step> {
    vec![
        in_process("msrv", super::msrv::run),
        fmt_step(),
        xtask_test_step(),
        code_shape_step(),
        manifest_check_step(),
        docs_check_step(),
        in_process("advisory", super::advisory::run),
        in_process("fuzz-check", fuzz::check),
        in_process("windows-check", super::windows::run),
        in_process("loom", super::loom::run),
        clippy_step(),
        clippy_default_step(),
        clippy_backends_step(),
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
            NO_ENV,
        ),
        // nextest 跨测试 binary 并行；doctest 由下一步覆盖，xtask 的测试已由 xtask-test 步运行。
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
            NO_ENV,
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
                        "kxed-renamed-event",
                        "-p",
                        "kxed-renamed-facade",
                        "-p",
                        "kxed-renamed-procedure",
                        "-p",
                        "kxed-renamed-resident",
                        "-p",
                        "kxed-renamed-task",
                    ],
                    None,
                    NO_ENV,
                ),
                in_process("guide-check", guide_check::run_all),
            ],
        ),
        spawn("browser-check", "vp", &["check"], LIVECELL_WEB, NO_ENV),
        spawn("browser-test", "vp", &["test"], LIVECELL_WEB, NO_ENV),
        spawn(
            "browser-bundle",
            "vp",
            &["run", "bundle"],
            LIVECELL_WEB,
            NO_ENV,
        ),
        in_process("browser-assets-clean", super::assets::browser_assets_clean),
        in_process("vite-plugin-check", super::vite::plugin_check),
        in_process("rpc-targets", super::rpc_targets::run),
        in_process("vite-emit", super::vite::emit),
        in_process("vite-integration", super::vite::integration),
        in_process("smoke-build", smoke_build),
        // 三者固定端口互不相交（8080 等默认端口、181xx、182xx），各自的构建在 smoke-build 之后是 no-op。
        concurrent(
            "cluster-smokes",
            vec![
                in_process("default-process-smoke", default_process_smoke::run),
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
            NO_ENV,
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
        spawn("compose", "deploy/compose/validate.sh", &[], None, NO_ENV),
        in_process("deploy-static", super::deploy_static::run),
        in_process("deploy-template", super::deploy_template::run),
        in_process("k8s-runtime", crate::k8s_runtime::run_all),
        in_process("perf-smoke", perf_smoke::run_host),
    ]
}
