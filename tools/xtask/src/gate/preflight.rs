use super::parts;
use super::steps::Step;
use std::ffi::OsString;

const TEST_SERVICE_PREFIX: &str = "KXED_TEST_";
const CLUSTER_SMOKES: &str = "cluster-smokes";
const GIT_REPO_ENV_VARS: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_GRAFT_FILE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
    "GIT_REPLACE_REF_BASE",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// 选出由 git hook 等外层调用注入的仓库定位变量，避免子进程临时仓库误改宿主仓库。
pub(crate) fn git_repo_vars(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<OsString> {
    let mut names: Vec<OsString> = vars
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            name.to_str()
                .is_some_and(|name| GIT_REPO_ENV_VARS.contains(&name))
        })
        .collect();
    names.sort();
    names
}

/// 在创建任何线程与子进程前清除宿主仓库的 git 定位变量，保证 xtask 与临时仓库测试互不串扰。
#[allow(unsafe_code)]
pub(crate) fn scrub_git_repo_env() {
    let names = git_repo_vars(std::env::vars_os());
    // SAFETY: 仅在进程启动初期、任何线程与子进程创建前调用，无并发环境读写。
    unsafe {
        for name in &names {
            std::env::remove_var(name);
        }
    }
}

/// 选出会把用例切到真实后端的变量名；只看前缀，新增的测试变量不必在这里登记。
pub(super) fn test_service_vars(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<OsString> {
    let mut names: Vec<OsString> = vars
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| {
            name.to_str()
                .is_some_and(|name| name.starts_with(TEST_SERVICE_PREFIX))
        })
        .collect();
    names.sort();
    names
}

/// gate 的结论只对 SQLite 临时文件成立，父 shell 残留的真实库变量会让同一 HEAD 得出不同结果；在创建任何线程与子进程之前调用，env 修改不会与读取并发。
#[allow(unsafe_code)]
pub(crate) fn scrub_test_services() {
    let names = test_service_vars(std::env::vars_os());
    if names.is_empty() {
        println!(
            "gate: no test service variables set; Task storage tests run on SQLite temp files"
        );
        return;
    }
    // SAFETY: 仅在创建任何线程与子进程之前调用，无并发环境读写。
    unsafe {
        for name in &names {
            std::env::remove_var(name);
        }
    }
    let listed: Vec<_> = names.iter().map(|name| name.to_string_lossy()).collect();
    println!(
        "gate: cleared {}; Task storage tests run on SQLite temp files",
        listed.join(", ")
    );
}

/// smoke 用固定端口，被占用时在 clippy 与 test 之前失败，不必等半小时后才发现。
pub(super) fn needs_smoke_ports(plan: &[&Step]) -> bool {
    let smokes: Vec<&str> = std::iter::once(CLUSTER_SMOKES)
        .chain(cluster_smoke_parts())
        .collect();
    plan.iter().any(|step| smokes.contains(&step.name))
}

fn cluster_smoke_parts() -> Vec<&'static str> {
    super::steps::all()
        .iter()
        .find(|step| step.name == CLUSTER_SMOKES)
        .map(|step| parts(step).iter().map(|part| part.name).collect())
        .unwrap_or_default()
}
