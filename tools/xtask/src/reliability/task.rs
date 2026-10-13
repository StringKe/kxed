use super::resident::{build, run_release};
use crate::support::evidence::Evidence;
use anyhow::{bail, Result};

const DATABASE: &str = "KXED_TASK_BENCH_DATABASE_URL";
/// Fabric 分区与数据源分区共用同一 binary 与数据源，依次运行；任一 SKIP 记 UNKNOWN，任一失败即失败。
const MODES: [(&str, &str); 2] = [
    ("--partition", "TASK_PARTITION"),
    ("--datasource-partition", "TASK_DATASOURCE_PARTITION"),
];

/// 数据源与分区注入的 launcher 变量都由调用者设置；缺数据源或 launcher 不支持分区时记 UNKNOWN。
pub fn evidence() -> Result<Evidence> {
    if std::env::var_os(DATABASE).is_none_or(|value| value.is_empty()) {
        return Ok(Evidence::Unknown(format!(
            "task partition needs {DATABASE}"
        )));
    }
    build(&["kxed-task-orchestrator"])?;
    let mut unknown = Vec::new();
    for (flag, label) in MODES {
        let (success, output) = run_release("kxed-task-orchestrator", &[flag], &[])?;
        if let Evidence::Unknown(reason) = task_evidence(label, success, &output)? {
            unknown.push(reason);
        }
    }
    Ok(if unknown.is_empty() {
        Evidence::Pass
    } else {
        Evidence::Unknown(unknown.join("; "))
    })
}

pub(super) fn task_evidence(label: &str, success: bool, output: &str) -> Result<Evidence> {
    if !success {
        bail!("kxed-task-orchestrator {label} exited with a failure");
    }
    let skip = format!("{label}=SKIP");
    if let Some(line) = output
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(&skip))
    {
        return Ok(Evidence::Unknown(format!("{label} did not run: {line}")));
    }
    let pass = format!("{label} PASS");
    if !output.lines().any(|line| line.trim() == pass) {
        bail!("kxed-task-orchestrator exited without {pass}");
    }
    Ok(Evidence::Pass)
}
