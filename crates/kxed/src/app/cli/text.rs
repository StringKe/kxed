//! 文本输出的字符清理与表格排版。`--json` 由 serde_json 转义，不经过这里。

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

fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// kubectl 风格：无边框，列间两个空格，不按终端宽度截断；comfy-table 按显示宽度对齐中日韩字符。
pub(super) fn grid(header: Option<Vec<String>>, rows: Vec<Vec<String>>) -> String {
    let mut grid = comfy_table::Table::new();
    grid.load_style(comfy_table::presets::NOTHING);
    let width = header
        .as_ref()
        .map(Vec::len)
        .or_else(|| rows.first().map(Vec::len))
        .unwrap_or(0);
    if let Some(header) = header {
        grid.set_header(header);
    }
    for row in rows {
        grid.add_row(row);
    }
    for index in 0..width {
        let right = if index + 1 == width { 0 } else { 2 };
        if let Some(column) = grid.column_mut(index) {
            column.set_padding((0, right));
        }
    }
    grid.trim_fmt()
}
