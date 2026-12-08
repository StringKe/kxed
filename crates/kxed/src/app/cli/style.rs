//! CLI 终端语义配色主题：仅基于 `anstyle`，在非 TTY 或关闭着色时退化为纯文本。

use super::super::text::{column_widths, format_row, grid, table_width};
use anstyle::{AnsiColor, Color, Style};

pub(super) const HEADING: Style = Style::new().bold();
pub(super) const RULE: Style = Style::new().dimmed();
pub(super) const RECORD_KEY: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Cyan)));
pub(super) const NOTE: Style = Style::new()
    .bold()
    .fg_color(Some(Color::Ansi(AnsiColor::Cyan)));
pub(super) const ERROR: Style = Style::new()
    .bold()
    .fg_color(Some(Color::Ansi(AnsiColor::Red)));
pub(super) const DRY_RUN: Style = Style::new()
    .bold()
    .fg_color(Some(Color::Ansi(AnsiColor::Yellow)));

const POSITIVE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Green)));
const PLANNED: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Yellow)));
const UPGRADED: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Cyan)));
const NEGATIVE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Red)));
const NEUTRAL: Style = Style::new().dimmed();

/// 按常见运维状态值返回语义样式，未识别的普通值返回 `None` 保持终端默认前景色。
pub(crate) fn style_value(text: &str) -> Option<Style> {
    let normalized = text.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "ok" | "active" | "running" | "enabled" | "created" | "applied" | "migrated"
        | "healthy" | "ready" | "true" => Some(POSITIVE),
        "dry-run" | "dry_run" | "dry run" | "pending" | "restarting" | "draining"
        | "rolled back" | "rolled_back" => Some(PLANNED),
        "upgraded" => Some(UPGRADED),
        "failed" | "error" | "conflict" | "inactive" | "disabled" | "stopped" | "unhealthy"
        | "false" | "corrupt" => Some(NEGATIVE),
        "exists" | "unchanged" | "skipped" | "none" | "-" => Some(NEUTRAL),
        other if other.starts_with("would_") || other.starts_with("would-") => Some(PLANNED),
        _ => None,
    }
}

/// 在 `ansi` 开启时为文本包裹 ANSI 样式，否则原样返回。
pub(super) fn paint(style: Style, text: &str, ansi: bool) -> String {
    if ansi {
        format!("{style}{text}{style:#}")
    } else {
        text.to_owned()
    }
}

/// 按语义状态为单元格或键值着色；未命中状态词或关闭着色时原样返回。
pub(super) fn paint_value(text: &str, ansi: bool) -> String {
    if !ansi {
        return text.to_owned();
    }
    match style_value(text) {
        Some(style) => paint(style, text, true),
        None => text.to_owned(),
    }
}

/// 演练模式的提示标识。
pub(super) fn dry_run_badge(ansi: bool) -> String {
    paint(DRY_RUN, "DRY RUN", ansi)
}

/// 渲染表格：关闭着色时与纯文本 `grid` 完全一致，开启着色时加粗表头、画细横线并按语义着色单元格。
pub(super) fn format_table(header: Vec<String>, rows: Vec<Vec<String>>, ansi: bool) -> String {
    if !ansi {
        return grid(Some(header), rows);
    }
    let widths = column_widths(Some(&header), &rows);
    let mut lines = Vec::with_capacity(rows.len() + 2);
    let header_line = format_row(&header, &widths, |_, value| value.to_owned());
    lines.push(paint(HEADING, &header_line, true));
    let rule = "─".repeat(table_width(&widths));
    lines.push(paint(RULE, &rule, true));
    for row in &rows {
        lines.push(format_row(row, &widths, |_, value| {
            paint_value(value, true)
        }));
    }
    lines.join("\n")
}

/// 渲染键值记录：关闭着色时与纯文本 `grid` 完全一致，开启着色时给键名与状态值着色。
pub(super) fn format_record(rows: Vec<Vec<String>>, ansi: bool) -> String {
    if !ansi {
        return grid(None, rows);
    }
    let widths = column_widths(None, &rows);
    rows.iter()
        .map(|row| {
            format_row(row, &widths, |index, value| {
                if index == 0 {
                    paint(RECORD_KEY, value, true)
                } else {
                    paint_value(value, true)
                }
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}
