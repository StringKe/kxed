//! 纯 Rust 轻量行级 Diff 算法实现：有界裁剪防 DoS、公共前后缀快路径、有界 LCS 矩阵对齐、上下文折叠与 Split 并排行映射。

use super::line_diff::{
    DiffHunk, DiffLine, DiffSummary, LineDiffKind, LineDiffOptions, LineDiffResult, SplitDiffRow,
};

/// DP 矩阵单元上限；超过后退化为线性逐行配对，避免大文本消耗过多内存或 CPU。
const MAX_LCS_CELLS: usize = 250_000;

pub(super) fn compute(before: &str, after: &str, options: LineDiffOptions) -> LineDiffResult {
    let (old_lines, old_trunc) = bounded_lines(before, options.max_bytes, options.max_lines);
    let (new_lines, new_trunc) = bounded_lines(after, options.max_bytes, options.max_lines);
    let truncated = old_trunc || new_trunc;

    let raw = diff_slices(&old_lines, &new_lines);
    let mut stats = DiffSummary::default();
    for line in &raw {
        match line.kind {
            LineDiffKind::Added => stats.added += 1,
            LineDiffKind::Removed => stats.removed += 1,
            LineDiffKind::Context => stats.unchanged += 1,
        }
    }
    let (hunks, collapsed_lines) = build_hunks(&raw, options.context_lines);
    LineDiffResult {
        hunks,
        collapsed_lines,
        stats,
        truncated,
    }
}

pub(super) fn split_rows(lines: &[DiffLine]) -> Vec<SplitDiffRow> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut index = 0;
    while index < lines.len() {
        match lines[index].kind {
            LineDiffKind::Context => {
                let line = lines[index].clone();
                rows.push(SplitDiffRow {
                    left: Some(line.clone()),
                    right: Some(line),
                });
                index += 1;
            }
            LineDiffKind::Removed | LineDiffKind::Added => {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                while index < lines.len() && lines[index].kind != LineDiffKind::Context {
                    match lines[index].kind {
                        LineDiffKind::Removed => removed.push(lines[index].clone()),
                        LineDiffKind::Added => added.push(lines[index].clone()),
                        LineDiffKind::Context => break,
                    }
                    index += 1;
                }
                let pairs = removed.len().max(added.len());
                for pos in 0..pairs {
                    rows.push(SplitDiffRow {
                        left: removed.get(pos).cloned(),
                        right: added.get(pos).cloned(),
                    });
                }
            }
        }
    }
    rows
}

fn bounded_lines(input: &str, max_bytes: usize, max_lines: usize) -> (Vec<&str>, bool) {
    let mut truncated = false;
    let slice = if input.len() > max_bytes {
        truncated = true;
        let mut end = max_bytes;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        &input[..end]
    } else {
        input
    };
    let mut lines = Vec::new();
    for line in slice.lines() {
        if lines.len() >= max_lines {
            truncated = true;
            break;
        }
        lines.push(line);
    }
    (lines, truncated)
}

fn diff_slices(old: &[&str], new: &[&str]) -> Vec<DiffLine> {
    let mut prefix = 0;
    let common_min = old.len().min(new.len());
    while prefix < common_min && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < (old.len() - prefix).min(new.len() - prefix)
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut out = Vec::with_capacity(old.len().max(new.len()));
    for (idx, line) in old.iter().take(prefix).enumerate() {
        out.push(DiffLine {
            kind: LineDiffKind::Context,
            old_line: Some(idx + 1),
            new_line: Some(idx + 1),
            text: (*line).to_owned(),
        });
    }

    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    if !old_mid.is_empty() || !new_mid.is_empty() {
        if old_mid.len().saturating_mul(new_mid.len()) <= MAX_LCS_CELLS {
            lcs_diff_mid(old_mid, new_mid, prefix, &mut out);
        } else {
            linear_fallback_mid(old_mid, new_mid, prefix, &mut out);
        }
    }

    let old_tail_start = old.len() - suffix;
    let new_tail_start = new.len() - suffix;
    for offset in 0..suffix {
        out.push(DiffLine {
            kind: LineDiffKind::Context,
            old_line: Some(old_tail_start + offset + 1),
            new_line: Some(new_tail_start + offset + 1),
            text: old[old_tail_start + offset].to_owned(),
        });
    }
    out
}

fn lcs_diff_mid(old: &[&str], new: &[&str], offset: usize, out: &mut Vec<DiffLine>) {
    let (rows, cols) = (old.len(), new.len());
    let stride = cols + 1;
    let mut dp = vec![0u32; (rows + 1) * stride];
    for i in (0..rows).rev() {
        for j in (0..cols).rev() {
            dp[i * stride + j] = if old[i] == new[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < rows && j < cols {
        if old[i] == new[j] {
            out.push(DiffLine {
                kind: LineDiffKind::Context,
                old_line: Some(offset + i + 1),
                new_line: Some(offset + j + 1),
                text: old[i].to_owned(),
            });
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            out.push(DiffLine {
                kind: LineDiffKind::Removed,
                old_line: Some(offset + i + 1),
                new_line: None,
                text: old[i].to_owned(),
            });
            i += 1;
        } else {
            out.push(DiffLine {
                kind: LineDiffKind::Added,
                old_line: None,
                new_line: Some(offset + j + 1),
                text: new[j].to_owned(),
            });
            j += 1;
        }
    }
    while i < rows {
        out.push(DiffLine {
            kind: LineDiffKind::Removed,
            old_line: Some(offset + i + 1),
            new_line: None,
            text: old[i].to_owned(),
        });
        i += 1;
    }
    while j < cols {
        out.push(DiffLine {
            kind: LineDiffKind::Added,
            old_line: None,
            new_line: Some(offset + j + 1),
            text: new[j].to_owned(),
        });
        j += 1;
    }
}

fn linear_fallback_mid(old: &[&str], new: &[&str], offset: usize, out: &mut Vec<DiffLine>) {
    for (idx, line) in old.iter().enumerate() {
        out.push(DiffLine {
            kind: LineDiffKind::Removed,
            old_line: Some(offset + idx + 1),
            new_line: None,
            text: (*line).to_owned(),
        });
    }
    for (idx, line) in new.iter().enumerate() {
        out.push(DiffLine {
            kind: LineDiffKind::Added,
            old_line: None,
            new_line: Some(offset + idx + 1),
            text: (*line).to_owned(),
        });
    }
}

fn build_hunks(lines: &[DiffLine], context: usize) -> (Vec<DiffHunk>, usize) {
    let changed_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter_map(|(idx, line)| (line.kind != LineDiffKind::Context).then_some(idx))
        .collect();
    if changed_indices.is_empty() {
        return (Vec::new(), lines.len());
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for idx in changed_indices {
        let start = idx.saturating_sub(context);
        let end = (idx + context + 1).min(lines.len());
        if let Some(last) = ranges.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        ranges.push((start, end));
    }
    let mut hunks = Vec::with_capacity(ranges.len());
    let mut shown = 0usize;
    let mut prev_end = 0usize;
    for (start, end) in ranges {
        let slice = &lines[start..end];
        let old_start = slice.iter().find_map(|l| l.old_line).unwrap_or(1);
        let new_start = slice.iter().find_map(|l| l.new_line).unwrap_or(1);
        let old_count = slice.iter().filter(|l| l.old_line.is_some()).count();
        let new_count = slice.iter().filter(|l| l.new_line.is_some()).count();
        let collapsed_before = start.saturating_sub(prev_end);
        shown += slice.len();
        prev_end = end;
        hunks.push(DiffHunk {
            old_start,
            old_count,
            new_start,
            new_count,
            collapsed_before,
            lines: slice.to_vec(),
        });
    }
    (hunks, lines.len().saturating_sub(shown))
}
