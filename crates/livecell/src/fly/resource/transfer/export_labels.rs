//! 从已渲染的表格 `<thead>` 中提取可见列的展示标题，供 CSV/XLSX 导出表头使用。

use crate::sdui::table::Table;
use crate::sdui::{ClosureCtx, Language, RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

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
    let html = table.render_with_context(&ctx).into_string();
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
