use crate::{
    code_shape, default_smoke, guide_check, livecell_cluster_smoke, package, task_cluster_smoke,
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
}

pub struct Step {
    pub name: &'static str,
    pub action: Action,
}

const ALL_FEATURES: &[(&str, &str)] = &[("CARGO_TARGET_DIR", "target/all-features")];
const ALL_FEATURES_DOC: &[(&str, &str)] = &[
    ("CARGO_TARGET_DIR", "target/all-features"),
    ("RUSTDOCFLAGS", "-D warnings"),
];
const DEFAULT_FEATURES: &[(&str, &str)] = &[];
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

/// 顺序与 `CONTRIBUTING.md` 一致。`--all-features` 各步用独立 `CARGO_TARGET_DIR`，
/// 其余 default features 的步骤必须连续，中间插入 all-features 会互相失效缓存。
pub fn all() -> Vec<Step> {
    vec![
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
        in_process("advisory", super::advisory::run),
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
        // `cargo test` 逐个串行运行四百多个测试 binary；nextest 跨 binary 并行。doctest 由下一步覆盖。
        spawn(
            "test",
            "cargo",
            &[
                "nextest",
                "run",
                "--locked",
                "--no-fail-fast",
                "--workspace",
                "--all-targets",
                "--all-features",
            ],
            None,
            ALL_FEATURES,
        ),
        in_process("doctest", super::doctest::run),
        spawn(
            "doc",
            "cargo",
            &[
                "doc",
                "--locked",
                "--workspace",
                "--all-features",
                "--no-deps",
            ],
            None,
            ALL_FEATURES_DOC,
        ),
        spawn(
            "examples",
            "cargo",
            &[
                "check",
                "--locked",
                "-p",
                "kxed-example-hello",
                "-p",
                "kxed-example-full-backend",
                "-p",
                "kxed-example-custom-tcp-framer",
                "-p",
                "kxed-example-plugin-lifecycle",
                "-p",
                "kxed-example-livecell-cluster",
                "-p",
                "kxed-example-livecell-custom-field",
                "-p",
                "kxed-example-livecell-foundation",
                "-p",
                "kxed-example-fly-tenant",
            ],
            None,
            DEFAULT_FEATURES,
        ),
        in_process("guide-check", guide_check::run),
        spawn(
            "plugin-stack",
            "cargo",
            &["test", "--locked", "-p", "kxed-example-plugin-stack"],
            None,
            DEFAULT_FEATURES,
        ),
        in_process("default-process-smoke", default_smoke::run),
        in_process("livecell-cluster-smoke", livecell_cluster_smoke::run),
        in_process("task-cluster-smoke", task_cluster_smoke::run),
        in_process("package", package::run),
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
        in_process("browser-regression", super::browser::run),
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
            DEFAULT_FEATURES,
        ),
    ]
}
