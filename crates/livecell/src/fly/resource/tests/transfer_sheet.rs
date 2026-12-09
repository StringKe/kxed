//! 导出的列与列表页同一个可见性判定，按 viewer 隐藏的列与 `.hidden()` 的列不导出，URL 的列选择也选不出它们；
//! 导入文件里未闭合或落单的引号按文件级错误拒绝，导出单元格的公式开头补 `'`。

use crate::fly::resource::transfer::sheet::{cell, parse, SheetError};
use crate::fly::resource::transfer::{
    PanelGate, ResourceTransfer, Transfer, TransferFormats, TransferRequest,
};
use crate::fly::{ResourceAccess, ResourceContract, ResourceError};
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, Table, TableQuery, TableState};
use crate::sdui::{Closure, Language, Schema, TextColumn, TextInput, Viewer};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone)]
struct Payroll;

impl ResourceContract for Payroll {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Payroll".to_owned()
    }

    fn table(state: &TableState) -> Table {
        let boss = Closure::new(|ctx| ctx.viewer().and_then(Viewer::subject) == Some("boss"));
        Table::make(state)
            .column(TextColumn::make("name"))
            .column(TextColumn::make("salary").visible(boss))
            .column(TextColumn::make("internal").hidden())
            .column(TextColumn::make("note").toggleable())
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let row = json!({"id": 1, "name": "Ada", "salary": 900, "internal": "x-1", "note": "ok"});
        Ok(MemoryRecords::new([row]).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Payroll row not found"))
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }
}

async fn exported(subject: &str, query: Option<&str>) -> String {
    let gate: PanelGate = Arc::new(|_, _, _| Box::pin(async { Ok(true) }));
    let transfer = ResourceTransfer::new(Arc::new(|| Payroll), Payroll::routes(), gate);
    let request = TransferRequest {
        viewer: Viewer::authenticated(subject),
        params: BTreeMap::new(),
        query: query.map(str::to_owned),
        language: Language::default(),
        csrf: String::new(),
    };
    let Ok(download) = transfer
        .export(request, Default::default(), TransferFormats::csv_only())
        .await
    else {
        panic!("export failed");
    };
    let chunks: Vec<Vec<u8>> = download
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect()
        .await;
    String::from_utf8(chunks.concat()).unwrap()
}

#[tokio::test]
async fn export_leaves_out_the_columns_hidden_from_this_viewer_even_when_the_url_names_them() {
    assert_eq!(exported("clerk", None).await, "\u{feff}Name,Note\nAda,ok\n");
    assert_eq!(
        exported("boss", None).await,
        "\u{feff}Name,Salary,Note\nAda,900,ok\n"
    );
    let named = Some("payroll_cols=name,salary,internal");
    assert_eq!(exported("clerk", named).await, "\u{feff}Name\nAda\n");
    assert_eq!(
        exported("boss", named).await,
        "\u{feff}Name,Salary\nAda,900\n"
    );
}

#[test]
fn row_lines_count_every_line_break_style_and_skipped_blank_lines() {
    let lines = |bytes: &[u8]| {
        let sheet = parse(bytes).unwrap();
        let rows: Vec<u64> = sheet.rows.iter().map(|row| row.line).collect();
        (sheet.header_line, rows)
    };
    assert_eq!(lines(b"title\r\nA\r\nB\r\n"), (1, vec![2, 3]));
    assert_eq!(lines(b"title\rA\rB"), (1, vec![2, 3]));
    assert_eq!(
        lines(b"\n\ntitle\n\nA\r\n\"two\r\nlines\"\nC\n"),
        (3, vec![5, 6, 8])
    );
    assert_eq!(
        parse(b"title\r\nok\r\n\"open\r\nmore\r\n").unwrap_err(),
        SheetError::Malformed(3)
    );
}

#[test]
fn an_unclosed_or_stray_quote_rejects_the_whole_file_at_its_line() {
    let unclosed = parse(b"title,note\nFirst,ok\n\"Second,never closed\nThird,x\n").unwrap_err();
    assert_eq!(unclosed, SheetError::Malformed(3));
    assert_eq!(
        parse(b"title\nab\"c\n").unwrap_err(),
        SheetError::Malformed(2)
    );
    assert_eq!(
        parse(b"\"title\nnext\n").unwrap_err(),
        SheetError::Malformed(1)
    );
    let sheet = parse(b"title,note\n\"two\nlines\",\"say \"\"hi\"\"\"\nlast,x\n").unwrap();
    let lines: Vec<u64> = sheet.rows.iter().map(|row| row.line).collect();
    assert_eq!(lines, [2, 4]);
    assert_eq!(sheet.rows[0].cells, ["two\nlines", "say \"hi\""]);
}

#[test]
fn exported_cells_that_start_like_a_formula_are_prefixed() {
    for (value, written) in [
        (json!("=SUM(A1:A3)"), "'=SUM(A1:A3)"),
        (json!("+cmd"), "'+cmd"),
        (json!("@user"), "'@user"),
        (json!("-12.5"), "-12.5"),
        (json!(-3), "-3"),
        (json!("plain"), "plain"),
        (Value::Null, ""),
    ] {
        assert_eq!(cell(Some(&value)), written, "{value}");
    }
}
