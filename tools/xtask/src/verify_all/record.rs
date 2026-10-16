//! verify-all 的验收记录：每次运行写一份 `docs/verification/<日期>-<rev8>-verify-all.md`，附 perf-smoke 与 bench 明细，
//! 并在 `docs/verification/README.md` 的「verify-all 运行」节表头之后插入一行；README 的其余部分不由代码改动。

use super::Phase;
use crate::doctor;
use crate::support::evidence::{StepRecord, Verdict};
use anyhow::{bail, Context, Result};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const DIRECTORY: &str = "docs/verification";
/// 索引按记录种类分节，verify-all 只往自己那一节的表里登记。
pub(super) const INDEX_SECTION: &str = "## verify-all 运行";
const TOOLS: &[(&str, &[&str])] = &[
    ("rustc", &["rustc", "--version"]),
    ("cargo", &["cargo", "--version"]),
    ("cargo-nextest", &["cargo", "nextest", "--version"]),
    ("cargo-audit", &["cargo", "audit", "--version"]),
    ("cargo-deny", &["cargo", "deny", "--version"]),
    ("cargo-fuzz", &["cargo", "fuzz", "--version"]),
    ("vp", &["vp", "--version"]),
    (
        "docker",
        &["docker", "version", "--format", "{{.Server.Version}}"],
    ),
    ("uname", &["uname", "-srm"]),
];
const PROFILES: [&str; 8] = [
    "--profile",
    "tools",
    "--profile",
    "storage",
    "--profile",
    "tidb",
    "--profile",
    "task",
];

pub(super) struct Run {
    pub date: String,
    pub revision: String,
    pub dirty: bool,
    pub seconds: f64,
    pub command: String,
    pub tools: Vec<(String, String)>,
    pub images: Vec<(String, String)>,
    pub scope: Vec<Phase>,
    pub pending: Vec<Phase>,
    pub results: Vec<(Phase, Vec<StepRecord>)>,
    /// release 阶段 perf-smoke 的逐项比值、预算与 gates 运行结局；没跑到判定时为 None。
    pub perf_smoke: Option<crate::perf_smoke::Report>,
    /// bench 阶段每个 binary 的判定行。
    pub bench: Vec<(String, Vec<String>)>,
}

impl Run {
    /// 局部运行的文件名带上阶段名，不覆盖同一 revision 的完整记录。
    pub(super) fn file_name(&self) -> String {
        match self.partial() {
            true => format!(
                "{}-{}-verify-all-{}.md",
                self.date,
                self.short(),
                names(&self.scope, "-")
            ),
            false => format!("{}-{}-verify-all.md", self.date, self.short()),
        }
    }

    fn short(&self) -> &str {
        &self.revision[..self.revision.len().min(8)]
    }

    pub(super) fn partial(&self) -> bool {
        self.scope.len() < Phase::ALL.len()
    }

    pub(super) fn scope_names(&self) -> String {
        names(&self.scope, "、")
    }

    /// 结论前缀：未完成与局部运行都写在 tally 之前，引用时不会被当成整体通过。
    fn summary(&self) -> String {
        let mut summary = String::new();
        if !self.pending.is_empty() {
            let _ = write!(
                summary,
                "未完成（{} 尚未结束，记为 UNKNOWN）；",
                names(&self.pending, "、")
            );
        }
        if self.partial() {
            let _ = write!(
                summary,
                "局部运行（只含 {}，其余阶段 SKIP，不是完整 verify-all）：",
                self.scope_names()
            );
        }
        summary.push_str(&self.tally());
        summary
    }

    pub(super) fn count(&self, verdict: Verdict) -> usize {
        self.results
            .iter()
            .flat_map(|(_, records)| records)
            .filter(|record| record.verdict == verdict)
            .count()
    }

    fn tally(&self) -> String {
        format!(
            "PASS {}，FAIL {}，UNKNOWN {}，SKIP {}",
            self.count(Verdict::Pass),
            self.count(Verdict::Fail),
            self.count(Verdict::Unknown),
            self.count(Verdict::Skip)
        )
    }
}

fn names(phases: &[Phase], separator: &str) -> String {
    let names: Vec<&str> = phases.iter().map(|phase| phase.name()).collect();
    names.join(separator)
}

pub(super) fn tool_versions() -> Vec<(String, String)> {
    TOOLS
        .iter()
        .map(|(name, command)| {
            let version = doctor::probe(&[*command]).unwrap_or_else(|| "absent".to_owned());
            ((*name).to_owned(), version)
        })
        .collect()
}

/// 本地构建的辅助镜像没有 registry digest，记镜像 ID；没拉取或没构建的镜像记为 absent。
pub(super) fn image_digests() -> Vec<(String, String)> {
    let listed = Command::new("docker")
        .current_dir(crate::support::workspace_root())
        .arg("compose")
        .args(PROFILES)
        .args(["config", "--images"])
        .output();
    let Ok(listed) = listed else {
        return Vec::new();
    };
    let mut images: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .map(str::to_owned)
        .collect();
    images.sort();
    images.dedup();
    images
        .into_iter()
        .map(|image| {
            let inspect: &[&str] = &["docker", "image", "inspect", "--format", "{{.Id}}", &image];
            let id = doctor::probe(&[inspect]).unwrap_or_else(|| "absent".to_owned());
            (image, id)
        })
        .collect()
}

pub(super) fn write(root: &Path, run: &Run) -> Result<PathBuf> {
    let directory = root.join(DIRECTORY);
    let path = directory.join(run.file_name());
    std::fs::write(&path, render(run))
        .with_context(|| format!("could not write {}", path.display()))?;
    let index = directory.join("README.md");
    let readme = std::fs::read_to_string(&index)
        .with_context(|| format!("could not read {}", index.display()))?;
    std::fs::write(&index, insert_index(&readme, run)?)?;
    Ok(path)
}

fn cell(text: &str) -> String {
    let flat = text.replace('|', "\\|").replace('\n', " ");
    match flat.char_indices().nth(400) {
        Some((cut, _)) => format!("{}...", &flat[..cut]),
        None => flat,
    }
}

pub(super) fn render(run: &Run) -> String {
    let mut out = format!("# {} 本机 {} verify-all\n\n", run.date, run.short());
    let identity = if run.dirty {
        format!("`{}`，工作区有未提交改动（`--allow-dirty`）", run.revision)
    } else {
        format!("`{}`", run.revision)
    };
    let _ = write!(
        out,
        "| 项 | 值 |\n| --- | --- |\n| 代码身份 | {identity} |\n| 命令 | `{}` |\n| 总耗时 | {:.0}s |\n| 结论 | {} |\n\n",
        run.command,
        run.seconds,
        run.summary()
    );
    out.push_str("## 工具版本\n\n| 工具 | 版本 |\n| --- | --- |\n");
    for (name, version) in &run.tools {
        let _ = writeln!(out, "| {name} | {} |", cell(version));
    }
    out.push_str("\n## 镜像\n\n| 镜像 | 本机 ID |\n| --- | --- |\n");
    for (image, id) in &run.images {
        let _ = writeln!(out, "| `{image}` | `{id}` |");
    }
    for (phase, records) in &run.results {
        let _ = write!(
            out,
            "\n## {}\n\n| 结论 | 步骤 | 耗时 | 说明 | 复现 |\n| --- | --- | --- | --- | --- |\n",
            phase.name()
        );
        for record in records {
            let _ = writeln!(
                out,
                "| {} | {} | {:.0}s | {} | `{}` |",
                record.verdict.label(),
                cell(&record.name),
                record.seconds,
                cell(&record.detail),
                record.command
            );
        }
    }
    render_perf_smoke(&mut out, run.perf_smoke.as_ref());
    for (name, lines) in &run.bench {
        let _ = write!(out, "\n## bench 明细：{name}\n\n```text\n");
        for line in lines {
            let _ = writeln!(out, "{line}");
        }
        out.push_str("```\n");
    }
    out
}

/// 比值与预算逐项写出，跨 revision 能看趋势，失败时不必重跑就能定位是哪一项。
fn render_perf_smoke(out: &mut String, report: Option<&crate::perf_smoke::Report>) {
    let Some(report) = report else {
        return;
    };
    out.push_str("\n## perf-smoke 明细\n\n| 结论 | 项 | 实测 | 上限 | 口径 |\n| --- | --- | ---: | ---: | --- |\n");
    for check in &report.checks {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            check.verdict,
            cell(&check.name),
            cell(&check.measured),
            cell(&check.limit),
            cell(&check.basis)
        );
    }
    if !report.failures.is_empty() {
        out.push('\n');
    }
    for failure in &report.failures {
        let _ = writeln!(out, "- FAIL：{}", cell(failure));
    }
}

/// 只在「verify-all 运行」节的表头分隔行之后插入一行；同一份记录再次写入时原地更新那一行，不重复登记。
pub(super) fn insert_index(readme: &str, run: &Run) -> Result<String> {
    let file = run.file_name();
    let failed: Vec<String> = run
        .results
        .iter()
        .flat_map(|(phase, records)| records.iter().map(move |record| (phase, record)))
        .filter(|(_, record)| matches!(record.verdict, Verdict::Fail | Verdict::Unknown))
        .map(|(phase, record)| format!("{} {}", phase.name(), record.name))
        .collect();
    let lead = if run.partial() {
        "verify-all "
    } else {
        "verify-all 完整运行："
    };
    let mut summary = format!("{lead}{}", run.summary());
    if !failed.is_empty() {
        let _ = write!(summary, "；未通过：{}", failed.join("、"));
    }
    let row = format!(
        "| [{} 本机 {} verify-all]({file}) | `{}` | {} |",
        run.date,
        run.short(),
        run.short(),
        cell(&summary)
    );
    let mut lines: Vec<&str> = readme.lines().collect();
    let link = format!("]({file})");
    if let Some(existing) = lines.iter().position(|line| line.contains(&link)) {
        lines[existing] = &row;
    } else {
        let Some(heading) = lines.iter().position(|line| *line == INDEX_SECTION) else {
            bail!("docs/verification/README.md has no `{INDEX_SECTION}` section");
        };
        let Some(separator) = lines[heading + 1..]
            .iter()
            .take_while(|line| !line.starts_with('#'))
            .position(|line| line.starts_with("| --- |"))
        else {
            bail!(
                "the `{INDEX_SECTION}` section of docs/verification/README.md has no index table"
            );
        };
        lines.insert(heading + separator + 2, &row);
    }
    let mut updated = lines.join("\n");
    if readme.ends_with('\n') {
        updated.push('\n');
    }
    Ok(updated)
}
