//! 行级 Diff 公开数据类型与选项：定义 `DiffViewMode`、`LineDiffKind`、`DiffLine`、`DiffHunk`、`DiffSummary`、`LineDiffOptions` 与 `LineDiffResult`。

use super::line_diff_algo;
use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_DIFF_LINES: usize = 2_000;
pub const DEFAULT_MAX_DIFF_BYTES: usize = 256 * 1024;
pub const DEFAULT_CONTEXT_LINES: usize = 3;

/// 文本行级 Diff 的排版模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffViewMode {
    #[default]
    Unified,
    Split,
}

impl DiffViewMode {
    pub const fn token(self) -> &'static str {
        match self {
            Self::Unified => "unified",
            Self::Split => "split",
        }
    }

    pub fn parse_token(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "unified" => Some(Self::Unified),
            "split" => Some(Self::Split),
            _ => None,
        }
    }
}

/// 单行差异语义类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineDiffKind {
    Context,
    Added,
    Removed,
}

/// 行级 Diff 的单行记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineDiffKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

/// Split 并排视图的一行左右配对。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitDiffRow {
    pub left: Option<DiffLine>,
    pub right: Option<DiffLine>,
}

/// 折叠上下文后的差异区块。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_count: usize,
    pub new_start: usize,
    pub new_count: usize,
    pub collapsed_before: usize,
    pub lines: Vec<DiffLine>,
}

/// 差异统计摘要（`+N / ~M / -K`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub redacted: usize,
}

impl DiffSummary {
    pub const fn has_changes(self) -> bool {
        self.added > 0 || self.changed > 0 || self.removed > 0
    }

    pub const fn total_rows(self) -> usize {
        self.added + self.changed + self.removed + self.unchanged + self.redacted
    }
}

/// 行级 Diff 计算参数，默认启用安全上限防止大文本 DoS。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDiffOptions {
    pub context_lines: usize,
    pub max_lines: usize,
    pub max_bytes: usize,
}

impl Default for LineDiffOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl LineDiffOptions {
    pub const fn new() -> Self {
        Self {
            context_lines: DEFAULT_CONTEXT_LINES,
            max_lines: DEFAULT_MAX_DIFF_LINES,
            max_bytes: DEFAULT_MAX_DIFF_BYTES,
        }
    }

    pub const fn with_context_lines(mut self, lines: usize) -> Self {
        self.context_lines = lines;
        self
    }

    pub const fn with_max_lines(mut self, max_lines: usize) -> Self {
        self.max_lines = max_lines;
        self
    }

    pub const fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }
}

/// 行级 Diff 的完整结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineDiffResult {
    pub hunks: Vec<DiffHunk>,
    pub collapsed_lines: usize,
    pub stats: DiffSummary,
    pub truncated: bool,
}

/// 计算两段文本的有界行级 Diff，并按 `options.context_lines` 折叠连续无变更上下文。
pub fn compute_line_diff(before: &str, after: &str, options: LineDiffOptions) -> LineDiffResult {
    line_diff_algo::compute(before, after, options)
}

/// 将单个 Hunk 的统一差异行配对成 Split 并排视图行。
pub fn split_diff_rows(lines: &[DiffLine]) -> Vec<SplitDiffRow> {
    line_diff_algo::split_rows(lines)
}
