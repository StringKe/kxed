//! 表格的形状：只在最外层，行列封顶，每行格子数相同，格子里只有段落，表、行、格都不带属性。

use super::{doc, paragraph, parsed, rejected, table, text, Kind};
use crate::sdui::rich_text::RichTextRules;
use serde_json::{json, Value};

const TABLE: &str = "content.0";
const ROWS: &str = "content.0.content";
const CELL: &str = "content.0.content.0.content.0";

fn grid(rows: usize, columns: usize) -> Value {
    let row = vec![paragraph(json!([])); columns];
    table(json!(vec![row; rows]))
}

/// 一行一格的表格，那一格由调用方给。
fn single(cell: Value) -> Value {
    json!({"type": "table", "content": [{"type": "tableRow", "content": [cell]}]})
}

#[track_caller]
fn assert_rejected(node: Value, kind: Kind, path: &str) {
    let value = doc(json!([node]));
    let found = rejected(&value, &RichTextRules::all());
    assert_eq!(found, (kind, path.to_owned()), "{value}");
}

#[test]
fn rows_and_columns_stop_at_the_limits() {
    parsed(&doc(json!([grid(1, 1), grid(50, 10)])));
    let first_row = "content.0.content.0.content";
    assert_rejected(grid(51, 1), Kind::InvalidContent, ROWS);
    assert_rejected(grid(1, 11), Kind::InvalidContent, first_row);
    assert_rejected(json!({"type": "table"}), Kind::InvalidContent, ROWS);
    assert_rejected(grid(1, 0), Kind::InvalidContent, first_row);
    let line = || paragraph(json!([]));
    let uneven = table(json!([[line(), line()], [line()]]));
    assert_rejected(uneven, Kind::InvalidContent, "content.0.content.1.content");
}

#[test]
fn tables_stay_outermost_and_cells_hold_only_paragraphs() {
    let quoted = json!({"type": "blockquote", "content": [grid(1, 1)]});
    assert_rejected(quoted, Kind::InvalidContent, "content.0.content.0");
    let item = json!({"type": "listItem", "content": [paragraph(json!([])), grid(1, 1)]});
    let listed = json!({"type": "bulletList", "content": [item]});
    assert_rejected(
        listed,
        Kind::InvalidContent,
        "content.0.content.0.content.1",
    );

    let block = format!("{CELL}.content.0");
    let heading = json!({"type": "heading", "attrs": {"level": 2}});
    for inner in [heading, grid(1, 1), text("x")] {
        let cell = json!({"type": "tableCell", "content": [inner]});
        assert_rejected(single(cell), Kind::InvalidContent, &block);
    }
    let empty = json!({"type": "tableHeader", "content": []});
    assert_rejected(
        single(empty),
        Kind::InvalidContent,
        &format!("{CELL}.content"),
    );
    assert_rejected(single(paragraph(json!([]))), Kind::InvalidContent, CELL);
    let loose = json!({"type": "table", "content": [paragraph(json!([]))]});
    assert_rejected(loose, Kind::InvalidContent, "content.0.content.0");
    let bare_row = json!({"type": "tableRow", "content": []});
    assert_rejected(bare_row, Kind::InvalidContent, TABLE);
}

#[test]
fn tables_rows_and_cells_carry_no_attributes() {
    let cell = |attrs: Value| {
        single(json!({"type": "tableCell", "attrs": attrs, "content": [paragraph(json!([]))]}))
    };
    for key in ["colspan", "rowspan", "colwidth"] {
        let path = format!("{CELL}.attrs.{key}");
        assert_rejected(cell(json!({key: 1})), Kind::UnknownAttribute, &path);
    }
    parsed(&doc(json!([cell(json!({}))])));

    let mut sized = grid(1, 1);
    sized["attrs"] = json!({"width": 1});
    assert_rejected(sized, Kind::UnknownAttribute, "content.0.attrs.width");
    let mut aligned = grid(1, 1);
    aligned["content"][0]["attrs"] = json!({"textAlign": "left"});
    let path = "content.0.content.0.attrs.textAlign";
    assert_rejected(aligned, Kind::UnknownAttribute, path);
}
