use super::parts;
use super::steps::Step;
use crate::{default_smoke, livecell_cluster_smoke, task_cluster_smoke};
use anyhow::{Context, Result};
use std::ffi::OsString;

const TEST_SERVICE_PREFIX: &str = "KXED_TEST_";
const CLUSTER_SMOKES: &str = "cluster-smokes";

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

/// gate 的结论只对 SQLite 临时文件成立；父 shell 残留的真实库变量会让同一 HEAD 得出不同结果。
/// 在创建任何线程与子进程之前调用，env 修改不会与读取并发。
pub(super) fn scrub_test_services() {
    let names = test_service_vars(std::env::vars_os());
    if names.is_empty() {
        println!(
            "gate: no test service variables set; Task storage tests run on SQLite temp files"
        );
        return;
    }
    for name in &names {
        std::env::remove_var(name);
    }
    let listed: Vec<_> = names.iter().map(|name| name.to_string_lossy()).collect();
    println!(
        "gate: cleared {}; Task storage tests run on SQLite temp files",
        listed.join(", ")
    );
}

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

/// smoke 用固定端口，被占用时在 clippy 与 test 之前失败，不必等半小时后才发现。
pub(super) fn smoke_ports(plan: &[&Step]) -> Result<()> {
    if !needs_smoke_ports(plan) {
        return Ok(());
    }
    let hint = "the cluster-smokes step needs these ports; free them before running the gate";
    default_smoke::ports()?.require_available().context(hint)?;
    livecell_cluster_smoke::require_ports_available().context(hint)?;
    task_cluster_smoke::spawn::require_ports_available().context(hint)?;
    Ok(())
}
