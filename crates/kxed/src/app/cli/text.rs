//! 文本输出的字符清理与表格排版。`--json` 的文档不经过这里：serde_json 只转义引号、反斜杠与 U+0000 到 U+001F，其余字符原样输出，由读它的脚本负责；文本模式下的 `Output::Value` 给人看，字符串先在这里清理。

use serde_json::Value;

const REPLACEMENT: &str = "\u{fffd}";

/// 文本输出里的值可能来自远端节点或存储：控制字符与双向控制符换成 U+FFFD，转义序列与方向翻转到不了操作者的终端。
/// 换行与制表符保留，整段文本照原样分行。
pub(super) fn printable(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\n' | '\t' => character,
            other if other.is_control() || is_bidi_control(other) => char::REPLACEMENT_CHARACTER,
            other => other,
        })
        .collect()
}

/// 表格与键值结果的一个单元格只占一行一列：换行与制表符同样换掉，存储里的值伪造不出另一行记录。
pub(super) fn cell(text: &str) -> String {
    printable(text).replace(['\n', '\t'], REPLACEMENT)
}

/// 文本模式下的 `Output::Value`：serde_json 不转义 C1 控制符、DEL 与双向控制符，键与字符串值先过 [`printable`]。
pub(super) fn printable_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(printable(text)),
        Value::Array(items) => Value::Array(items.iter().map(printable_value).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (printable(key), printable_value(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// 按终端列宽计算字符串显示宽度：覆盖 CJK 统一表意文字与全角标点双列宽。
pub(super) fn display_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

fn char_width(character: char) -> usize {
    let code = character as u32;
    if character.is_control()
        || matches!(
            code,
            0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x200B..=0x200F
                | 0x20D0..=0x20FF
                | 0xFE00..=0xFE0F
                | 0xFE20..=0xFE2F
                | 0xFEFF
        )
    {
        return 0;
    }
    if is_wide_east_asian(code) {
        2
    } else {
        1
    }
}

fn is_wide_east_asian(code: u32) -> bool {
    matches!(
        code,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

/// 计算每列的最大显示宽度（基于未着色的纯文本单元格）。
pub(super) fn column_widths(header: Option<&[String]>, rows: &[Vec<String>]) -> Vec<usize> {
    let cols = header
        .map(<[String]>::len)
        .into_iter()
        .chain(rows.iter().map(Vec::len))
        .max()
        .unwrap_or(0);
    let mut widths = vec![0; cols];
    for row in header.into_iter().chain(rows.iter().map(Vec::as_slice)) {
        for (index, value) in row.iter().enumerate() {
            widths[index] = widths[index].max(display_width(value));
        }
    }
    widths
}

/// 整行表格的显示总宽度（列宽之和加列间两个空格）。
pub(super) fn table_width(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + widths.len().saturating_sub(1) * 2
}

/// 按列宽渲染单行，列间留两个空格，不输出行尾多余空白；单元格文本由 `paint_cell` 决定是否着色。
pub(super) fn format_row<F>(cells: &[String], widths: &[usize], mut paint_cell: F) -> String
where
    F: FnMut(usize, &str) -> String,
{
    let Some(last) = cells.iter().rposition(|value| !value.is_empty()) else {
        return String::new();
    };
    let mut line = String::new();
    for (index, value) in cells.iter().enumerate().take(last + 1) {
        line.push_str(&paint_cell(index, value));
        if index < last {
            let col_width = widths.get(index).copied().unwrap_or(0);
            let pad = col_width.saturating_sub(display_width(value)) + 2;
            for _ in 0..pad {
                line.push(' ');
            }
        }
    }
    line
}

/// kubectl 风格：无边框，列间两个空格，不按终端宽度截断，按显示宽度对齐中日韩字符。
pub(super) fn grid(header: Option<Vec<String>>, rows: Vec<Vec<String>>) -> String {
    let widths = column_widths(header.as_deref(), &rows);
    let mut lines = Vec::with_capacity(rows.len() + usize::from(header.is_some()));
    if let Some(header) = &header {
        lines.push(format_row(header, &widths, |_, value| value.to_owned()));
    }
    for row in &rows {
        lines.push(format_row(row, &widths, |_, value| value.to_owned()));
    }
    lines.join("\n")
}
