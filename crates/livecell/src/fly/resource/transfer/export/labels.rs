//! 从已渲染的表格 `<thead>` 中提取可见列的展示标题，供 CSV/XLSX 导出表头使用。

use crate::fly::panel::ViewerTimezone;
use crate::fly::resource::transfer::sheet;
use crate::sdui::table::Table;
use crate::sdui::temporal::{normalize_temporal_value, split_date, TemporalColumnKind};
use crate::sdui::{cell_text, ClosureCtx, Language, RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// 为时区感知的 `Instant` 导出列在表头标注时区（如 `创建时间 (Asia/Dubai)`）；`CalendarDate` 与普通列原样保留。
pub(super) fn annotate_export_header(
    label: &str,
    kind: Option<TemporalColumnKind>,
    tz: &ViewerTimezone,
) -> String {
    match kind {
        Some(TemporalColumnKind::Instant { .. }) => {
            let suffix = format!("({})", tz.as_str());
            if label.ends_with(&suffix) {
                label.to_owned()
            } else {
                format!("{label} {suffix}")
            }
        }
        Some(TemporalColumnKind::CalendarDate) | None => label.to_owned(),
    }
}

/// 服务端导出单元格格式化：`Instant` 按目标时区转墙钟，`CalendarDate` 保留纯 `YYYY-MM-DD` 不换算。
pub(super) fn format_export_cell(
    value: Option<&Value>,
    kind: Option<TemporalColumnKind>,
    tz: &ViewerTimezone,
) -> String {
    match kind {
        Some(TemporalColumnKind::Instant { date_only, unit }) => {
            let raw_state = cell_text(value);
            if raw_state.is_empty() {
                return String::new();
            }
            let normalized = normalize_temporal_value(value, &raw_state, unit);
            match tz.format_iso(&normalized) {
                Ok(formatted) => {
                    let out = if date_only {
                        split_date(&formatted)
                    } else {
                        formatted.as_str()
                    };
                    kxed_utils::text::sanitize_spreadsheet_cell(out)
                }
                Err(_) => sheet::cell(value),
            }
        }
        Some(TemporalColumnKind::CalendarDate) => {
            let raw_state = cell_text(value);
            if raw_state.is_empty() {
                return String::new();
            }
            kxed_utils::text::sanitize_spreadsheet_cell(split_date(&raw_state))
        }
        None => sheet::cell(value),
    }
}

pub(super) fn visible_column_labels(
    table: &Table,
    viewer: &Viewer,
    language: &Language,
    expected: usize,
) -> Vec<String> {
    let errors = BTreeMap::new();
    let empty = Value::Object(Map::new());
    let ctx = ClosureCtx::for_render(&errors, &empty, viewer, RenderOperation::Direct, false)
        .with_language(language.locale(), language.catalog());
    let html = crate::sdui::render_to_string(|sink| {
        crate::sdui::SchemaComponent::render_schema(table, &ctx, sink);
    });
    let Some(thead_start) = html.find("<thead") else {
        return Vec::new();
    };
    let rest = &html[thead_start..];
    let Some(thead_end) = rest.find("</thead>") else {
        return Vec::new();
    };
    let rows = split_elements(&rest[..thead_end], "<tr", "</tr>");
    let Some(first_row) = rows.first() else {
        return Vec::new();
    };
    let mut leaves = rows
        .get(1)
        .map(|row| extract_col_labels(row))
        .unwrap_or_default()
        .into_iter();
    let mut labels = Vec::new();
    for cell in split_elements(first_row, "<th", "</th>") {
        let Some((open, inner)) = split_tag_open_inner(cell) else {
            continue;
        };
        if open.contains("data-kxed-table-actions")
            || inner.contains("kxed-sr-only")
            || inner.contains("<button")
            || inner.contains("<input")
        {
            continue;
        }
        if open.contains("scope=\"colgroup\"") {
            let span = parse_attr_usize(open, "colspan").unwrap_or(1);
            for _ in 0..span {
                if let Some(leaf) = leaves.next() {
                    labels.push(leaf);
                }
            }
        } else if open.contains("scope=\"col\"") {
            labels.push(decode_html_text(inner));
        }
    }
    labels.truncate(expected);
    labels
}

fn extract_col_labels(row: &str) -> Vec<String> {
    split_elements(row, "<th", "</th>")
        .into_iter()
        .filter_map(|cell| {
            let (open, inner) = split_tag_open_inner(cell)?;
            (open.contains("scope=\"col\"") && !open.contains("data-kxed-table-actions"))
                .then(|| decode_html_text(inner))
        })
        .collect()
}

fn split_elements<'a>(mut input: &'a str, open: &str, close: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    while let Some(start) = input.find(open) {
        let after = &input[start..];
        let Some(end) = after.find(close) else {
            break;
        };
        out.push(&after[..end]);
        input = &after[end + close.len()..];
    }
    out
}

fn split_tag_open_inner(cell: &str) -> Option<(&str, &str)> {
    let gt = cell.find('>')?;
    Some((&cell[..gt], &cell[gt + 1..]))
}

fn parse_attr_usize(open: &str, attr: &str) -> Option<usize> {
    let needle = format!("{attr}=\"");
    let start = open.find(&needle)? + needle.len();
    let end = open[start..].find('"')?;
    open[start..start + end].parse().ok()
}

fn decode_html_text(inner: &str) -> String {
    let mut plain = String::with_capacity(inner.len());
    let mut in_tag = false;
    for ch in inner.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }
    plain
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{annotate_export_header, format_export_cell};
    use crate::fly::panel::ViewerTimezone;
    use crate::sdui::temporal::{TemporalColumnKind, TimestampUnit};
    use serde_json::json;

    #[test]
    fn export_annotates_instant_headers_and_preserves_calendar_dates() {
        let dubai = ViewerTimezone::new("Asia/Dubai").unwrap();
        let instant = Some(TemporalColumnKind::Instant {
            date_only: false,
            unit: TimestampUnit::Auto,
        });
        let cal = Some(TemporalColumnKind::CalendarDate);

        assert_eq!(
            annotate_export_header("创建时间", instant, &dubai),
            "创建时间 (Asia/Dubai)"
        );
        assert_eq!(
            annotate_export_header("创建时间 (Asia/Dubai)", instant, &dubai),
            "创建时间 (Asia/Dubai)"
        );
        assert_eq!(annotate_export_header("账单日", cal, &dubai), "账单日");

        // Instant（ISO 与 Unix 秒）按迪拜 UTC+4 格式化
        assert_eq!(
            format_export_cell(Some(&json!("2026-09-05T11:22:33Z")), instant, &dubai),
            "2026-09-05 15:22:33"
        );
        assert_eq!(
            format_export_cell(Some(&json!(1_788_607_353_i64)), instant, &dubai),
            "2026-09-05 15:22:33"
        );
        // CalendarDate 保持纯 YYYY-MM-DD，即使在负偏移美洲时区也不倒退一天
        let sp = ViewerTimezone::new("America/Sao_Paulo").unwrap();
        assert_eq!(
            format_export_cell(Some(&json!("2026-09-05")), cal, &sp),
            "2026-09-05"
        );
    }
}
