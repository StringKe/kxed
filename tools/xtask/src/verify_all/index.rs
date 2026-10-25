//! 在 `docs/verification/README.md` 里登记 verify-all 记录：按运行范围选节，在该节表头分隔行之后插入一行，README 的其余部分不由代码改动。
//! 一行只写 revision 与 PASS、FAIL、UNKNOWN 计数，未通过的步骤与原因留在记录里。

use super::record::Run;
use super::Phase;
use anyhow::{bail, Result};

pub(super) const FULL_SECTION: &str = "## verify-all 运行";
pub(super) const OTHER_SECTION: &str = "## 其他 verify-all 局部运行";
pub(super) const CONSUMER_SECTION: &str = "## readme-consumer 局部运行";

/// 含 gate 或 release 的运行进「verify-all 运行」，只跑 readme-consumer 的进它自己的节，其余局部运行进「其他」。
pub(super) fn section(run: &Run) -> &'static str {
    let staged = run
        .scope
        .iter()
        .any(|phase| matches!(phase, Phase::Gate | Phase::Release));
    match run.scope.as_slice() {
        [Phase::ReadmeConsumer] => CONSUMER_SECTION,
        _ if staged => FULL_SECTION,
        _ => OTHER_SECTION,
    }
}

/// 同一份记录再次写入时原地更新那一行，不重复登记。
pub(super) fn insert(readme: &str, run: &Run) -> Result<String> {
    let file = run.file_name();
    let short = run.short();
    let row = format!(
        "| [{} 本机 {short} verify-all]({file}) | `{short}` | {} |",
        run.date,
        run.counts()
    );
    let mut lines: Vec<&str> = readme.lines().collect();
    let link = format!("]({file})");
    if let Some(existing) = lines.iter().position(|line| line.contains(&link)) {
        lines[existing] = &row;
    } else {
        let section = section(run);
        let Some(heading) = lines.iter().position(|line| *line == section) else {
            bail!("docs/verification/README.md has no `{section}` section");
        };
        let Some(separator) = lines[heading + 1..]
            .iter()
            .take_while(|line| !line.starts_with('#'))
            .position(|line| line.starts_with("| --- |"))
        else {
            bail!("the `{section}` section of docs/verification/README.md has no index table");
        };
        lines.insert(heading + separator + 2, &row);
    }
    let mut updated = lines.join("\n");
    if readme.ends_with('\n') {
        updated.push('\n');
    }
    Ok(updated)
}
