//! verify-all 的验收记录：运行中每个阶段结束后写到 `target/verify-all/`，全部阶段结束后写一份 `docs/verification/<日期>-<rev8>-<kind>.md`，
//! 附 perf-smoke 与 bench 明细，并由 `index` 在索引里按运行范围选节登记；docs 树里因此不会出现 docs-check 拦下的半成品。

use super::Phase;
use crate::doctor;
use crate::support::evidence::{StepRecord, Verdict};
use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) const DIRECTORY: &str = "docs/verification";
const PROGRESS: &str = "target/verify-all";
/// 记录里的 FAIL、UNKNOWN 等行必须链到 KNOWN-ISSUES 的行锚点；verify-all 的未通过项统一登记在这一行。
pub(super) const KNOWN_ISSUE: &str = "../KNOWN-ISSUES.md#release-and-verify-all";
/// 出现这些词的行由 docs-check 要求链到已知问题行。
const OPEN_WORDS: &[&str] = &["FAIL", "UNKNOWN", "LEAK", "来源未定", "预算", "上限"];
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
    /// 局部运行的文件名带上阶段名，不覆盖同一 revision 的完整记录；多阶段的局部运行按跳过的阶段命名，
    /// 文件名以 `-skipped.md` 结尾，不会被当成只跑 readme-consumer 的记录。
    pub(super) fn file_name(&self) -> String {
        let kind = match self.scope.as_slice() {
            _ if !self.partial() => "verify-all".to_owned(),
            [only] => format!("verify-all-{}", only.name()),
            _ => format!("verify-all-{}-skipped", names(&self.excluded(), "-")),
        };
        format!("{}-{}-{kind}.md", self.date, self.short())
    }

    fn excluded(&self) -> Vec<Phase> {
        Phase::ALL
            .into_iter()
            .filter(|phase| !self.scope.contains(phase))
            .collect()
    }

    pub(super) fn short(&self) -> &str {
        &self.revision[..self.revision.len().min(8)]
    }

    pub(super) fn partial(&self) -> bool {
        self.scope.len() < Phase::ALL.len()
    }

    pub(super) fn scope_names(&self) -> String {
        names(&self.scope, "、")
    }

    /// 结论前缀：未完成与局部运行都写在 tally 之前，引用时不会被当成整体通过；
    /// 格子不以状态词开头，docs-check 按第二列数状态时不会把这一格算进去。
    fn summary(&self) -> String {
        let mut summary = String::new();
        if !self.pending.is_empty() {
            let _ = write!(
                summary,
                "未完成（{} 尚未结束，记为 UNKNOWN）；",
                names(&self.pending, "、")
            );
        }
        match self.partial() {
            true => {
                let _ = write!(
                    summary,
                    "局部运行（只含 {}，其余阶段 SKIP，不是完整 verify-all）：",
                    self.scope_names()
                );
            }
            false => summary.push_str("完整运行："),
        }
        summary.push_str(&self.tally());
        summary
    }

    /// 索引「结果计数」列的写法，与 docs-check 按记录各表第二列数出的结果一致。
    pub(super) fn counts(&self) -> String {
        format!(
            "PASS {}，FAIL {}，UNKNOWN {}",
            self.count(Verdict::Pass),
            self.count(Verdict::Fail),
            self.count(Verdict::Unknown)
        )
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

/// 运行中的记录：每个阶段结束后覆盖一次，中断时这份文件保留已完成阶段的结论。
pub(super) fn write_progress(root: &Path, run: &Run) -> Result<PathBuf> {
    let directory = root.join(PROGRESS);
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let path = directory.join(run.file_name());
    std::fs::write(&path, render(run))
        .with_context(|| format!("could not write {}", path.display()))?;
    Ok(path)
}

/// 全部阶段结束后写进 `docs/verification/` 并登记索引。
pub(super) fn publish(root: &Path, run: &Run) -> Result<PathBuf> {
    let directory = root.join(DIRECTORY);
    let path = directory.join(run.file_name());
    std::fs::write(&path, render(run))
        .with_context(|| format!("could not write {}", path.display()))?;
    let index = directory.join("README.md");
    let readme = std::fs::read_to_string(&index)
        .with_context(|| format!("could not read {}", index.display()))?;
    std::fs::write(&index, super::index::insert(&readme, run)?)?;
    Ok(path)
}

fn cell(text: &str) -> String {
    let flat = text.replace('|', "\\|").replace('\n', " ");
    match flat.char_indices().nth(400) {
        Some((cut, _)) => format!("{}...", &flat[..cut]),
        None => flat,
    }
}

/// 行里出现 docs-check 要求登记的词时，在末格后附上已知问题行的链接。
fn noted(texts: &[&str], last: String) -> String {
    match texts
        .iter()
        .any(|text| OPEN_WORDS.iter().any(|word| text.contains(word)))
    {
        true => format!("{last} [已知问题]({KNOWN_ISSUE})"),
        false => last,
    }
}

pub(super) fn render(run: &Run) -> String {
    let mut out = format!("# {} 本机 {} verify-all\n\n", run.date, run.short());
    let identity = if run.dirty {
        format!("`{}`，工作区有未提交改动（`--allow-dirty`）", run.revision)
    } else {
        format!("`{}`", run.revision)
    };
    let mut summary = run.summary();
    if run.count(Verdict::Fail) + run.count(Verdict::Unknown) > 0 {
        let _ = write!(summary, " [已知问题]({KNOWN_ISSUE})");
    }
    let _ = write!(
        out,
        "| 项 | 值 |\n| --- | --- |\n| 代码身份 | {identity} |\n| 命令 | `{}` |\n| 总耗时 | {:.0}s |\n| 结论 | {summary} |\n\n",
        run.command, run.seconds,
    );
    out.push_str("## 工具版本\n\n| 工具 | 版本 |\n| --- | --- |\n");
    for (name, version) in &run.tools {
        let _ = writeln!(out, "| {name} | {} |", cell(version));
    }
    out.push_str("\n## 镜像\n\n| 镜像 | 本机 ID |\n| --- | --- |\n");
    for (image, id) in &run.images {
        let _ = writeln!(out, "| `{image}` | `{id}` |");
    }
    let (selected, excluded): (Vec<_>, Vec<_>) = run
        .results
        .iter()
        .partition(|(phase, _)| run.scope.contains(phase));
    for (phase, records) in selected {
        let _ = write!(
            out,
            "\n## {}\n\n| 步骤 | 结论 | 耗时 | 说明 | 复现 |\n| --- | --- | --- | --- | --- |\n",
            phase.name()
        );
        for record in records {
            let (name, detail) = (cell(&record.name), cell(&record.detail));
            let verdict = record.verdict.label();
            let detail = noted(&[&name, verdict, &detail], detail.clone());
            let _ = writeln!(
                out,
                "| {name} | {verdict} | {:.0}s | {detail} | `{}` |",
                record.seconds, record.command
            );
        }
    }
    render_excluded(&mut out, &excluded);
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

/// 没选中的阶段不各开一节，记录的阶段标题因此只列实际运行的阶段，索引按它判断该登记在哪一节。
fn render_excluded(out: &mut String, excluded: &[&(Phase, Vec<StepRecord>)]) {
    if excluded.is_empty() {
        return;
    }
    out.push_str("\n## 未选中的阶段\n\n| 阶段 | 结论 | 说明 | 复现 |\n| --- | --- | --- | --- |\n");
    for (phase, records) in excluded {
        for record in records {
            let _ = writeln!(
                out,
                "| {} | {} | {} | `{}` |",
                phase.name(),
                record.verdict.label(),
                cell(&record.detail),
                record.command
            );
        }
    }
}

/// 比值与预算逐项写出，跨 revision 能看趋势，失败时不必重跑就能定位是哪一项；
/// 结论在第一列，索引的结果计数只数阶段步骤，不重复计入这些明细。
fn render_perf_smoke(out: &mut String, report: Option<&crate::perf_smoke::Report>) {
    let Some(report) = report else {
        return;
    };
    out.push_str("\n## perf-smoke 明细\n\n| 结论 | 项 | 实测 | 上限 | 口径 |\n| --- | --- | ---: | ---: | --- |\n");
    for check in &report.checks {
        let texts = [
            cell(&check.name),
            cell(&check.measured),
            cell(&check.limit),
            cell(&check.basis),
        ];
        let [name, measured, limit, basis] = &texts;
        let all = [check.verdict, name, measured, limit, basis];
        let basis = noted(&all, basis.clone());
        let _ = writeln!(
            out,
            "| {} | {name} | {measured} | {limit} | {basis} |",
            check.verdict
        );
    }
    if !report.failures.is_empty() {
        out.push('\n');
    }
    for failure in &report.failures {
        let _ = writeln!(out, "- FAIL：{}", cell(failure));
    }
}
