use super::resident::{build, run_release};
use crate::support::evidence::Evidence;
use anyhow::{bail, Result};

const DATABASE: &str = "KXED_TASK_BENCH_DATABASE_URL";
const PASS_LINE: &str = "TASK_PARTITION PASS";
const SKIP_PREFIX: &str = "TASK_PARTITION=SKIP";

/// 数据源与分区注入的 launcher 变量都由调用者设置；缺数据源或 launcher 不支持分区时记 UNKNOWN。
pub fn evidence() -> Result<Evidence> {
    if std::env::var_os(DATABASE).is_none_or(|value| value.is_empty()) {
        return Ok(Evidence::Unknown(format!(
            "task partition needs {DATABASE}"
        )));
    }
    build(&["kxed-task-orchestrator"])?;
    let (success, output) = run_release("kxed-task-orchestrator", &["--partition"], &[])?;
    task_evidence(success, &output)
}

pub(super) fn task_evidence(success: bool, output: &str) -> Result<Evidence> {
    if !success {
        bail!("kxed-task-orchestrator --partition exited with a failure");
    }
    if let Some(line) = output
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(SKIP_PREFIX))
    {
        return Ok(Evidence::Unknown(format!(
            "task partition did not run: {line}"
        )));
    }
    if !output.lines().any(|line| line.trim() == PASS_LINE) {
        bail!("kxed-task-orchestrator --partition exited without {PASS_LINE}");
    }
    Ok(Evidence::Pass)
}
