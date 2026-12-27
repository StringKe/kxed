mod export;

use kxed_core::http::StatusCode;
use kxed_spreadsheet::{
    BatchApplyOutcome, CellValue, ColumnFormat, ColumnSpec, CsvOptions, CsvReader, CsvWriter,
    FieldIssue, ImportMode, ImportOptions, ImportRowError, MappedRow, ReceiptColumns,
    SpreadsheetError, TabularFormat, TabularReadOptions, TabularReader, TabularSchema,
    TabularWriteOptions, TabularWriter, run_import,
};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn order_schema() -> TabularSchema {
    TabularSchema::new("Orders")
        .column(
            ColumnSpec::new("code", "订单编号")
                .alias("Order Code")
                .required()
                .example("ORD-001"),
        )
        .column(
            ColumnSpec::new("amount", "金额")
                .alias("Amount")
                .format(ColumnFormat::Currency("¥".to_owned()))
                .required()
                .example("199.50"),
        )
        .column(
            ColumnSpec::new("note", "备注")
                .alias("Notes")
                .example("普通订单"),
        )
}

#[test]
fn csv_round_trip_preserves_bom_custom_delimiter_and_multiline_quotes() {
    let options = CsvOptions::default()
        .with_delimiter(b';')
        .with_bom(true)
        .with_formula_sanitization(true);
    let mut writer = CsvWriter::new(Vec::new(), options.clone());
    writer.write_header(&["code", "note"]).unwrap();
    writer
        .write_row(&[
            CellValue::Text("A-1".to_owned()),
            CellValue::Text("line1\nline2;\"quoted\"".to_owned()),
        ])
        .unwrap();
    writer
        .write_row(&[
            CellValue::Text("A-2".to_owned()),
            CellValue::Text("plain".to_owned()),
        ])
        .unwrap();
    let bytes = writer.into_inner().unwrap();
    assert!(bytes.starts_with(b"\xEF\xBB\xBF"));

    let (headers, rows) = CsvReader::from_bytes(&bytes, options)
        .unwrap()
        .read_all()
        .unwrap();
    assert_eq!(headers, vec!["code", "note"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].line, 2);
    assert_eq!(
        rows[0].to_text_cells(),
        vec!["A-1", "line1\nline2;\"quoted\""]
    );
    assert_eq!(rows[1].line, 4);
    assert_eq!(rows[1].to_text_cells(), vec!["A-2", "plain"]);
}

#[test]
fn csv_sanitizes_dangerous_formula_prefixes_while_preserving_signed_decimals() {
    let schema = TabularSchema::new("Safe")
        .column(ColumnSpec::new("raw", "raw"))
        .column(ColumnSpec::new("num", "num"));
    let mut writer =
        TabularWriter::new(TabularFormat::Csv, &schema, TabularWriteOptions::default()).unwrap();
    writer
        .write_json_row(&json!({"raw": "=CMD|' /C calc'!A0", "num": "-42.5"}))
        .unwrap();
    writer
        .write_json_row(&json!({"raw": "+1+1", "num": "+99"}))
        .unwrap();
    writer
        .write_json_row(&json!({"raw": "@SUM(A1:A2)", "num": -12.25}))
        .unwrap();
    let bytes = writer.finish_bytes().unwrap();
    let sheet =
        TabularReader::read_bytes(Some("safe.csv"), &bytes, TabularReadOptions::default()).unwrap();
    assert_eq!(
        sheet.rows[0].to_text_cells(),
        vec!["'=CMD|' /C calc'!A0", "-42.5"]
    );
    assert_eq!(sheet.rows[1].to_text_cells(), vec!["'+1+1", "+99"]);
    assert_eq!(
        sheet.rows[2].to_text_cells(),
        vec!["'@SUM(A1:A2)", "-12.25"]
    );
}

#[test]
fn csv_reader_rejects_unclosed_quotes_blank_and_duplicate_headers_and_column_limit() {
    let unclosed = b"a,b\n1,\"never closed\n2,3\n";
    let err = CsvReader::from_bytes(unclosed, CsvOptions::default())
        .unwrap()
        .read_all()
        .unwrap_err();
    assert!(matches!(
        err,
        SpreadsheetError::MalformedCsv { line: 2, .. }
    ));
    assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let schema = order_schema();
    assert!(matches!(
        schema.resolve_headers(&["code".to_owned(), " ".to_owned()]),
        Err(SpreadsheetError::BlankHeaderColumn { index: 2 })
    ));
    assert!(matches!(
        schema.resolve_headers(&["code".to_owned(), "Order Code".to_owned()]),
        Err(SpreadsheetError::DuplicateHeaderColumn { .. })
    ));
    let wide = "c1,c2,c3,c4\n1,2,3,4\n";
    let too_wide =
        CsvReader::from_bytes(wide.as_bytes(), CsvOptions::default().with_max_columns(3))
            .unwrap()
            .read_all()
            .unwrap_err();
    assert!(matches!(
        too_wide,
        SpreadsheetError::TooManyColumns { count: 4, max: 3 }
    ));
    assert_eq!(too_wide.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn header_resolution_maps_nfkc_aliases_and_strips_required_markers() {
    let schema = order_schema();
    let raw = vec![
        "\u{feff}订单编号 *".to_owned(),
        "ＡＭＯＵＮＴ（必填）".to_owned(),
        "Notes".to_owned(),
        "行号".to_owned(),
        "错误原因".to_owned(),
    ];
    let resolved = schema.resolve_headers(&raw).unwrap();
    assert_eq!(resolved.key_indices.get("code"), Some(&0));
    assert_eq!(resolved.key_indices.get("amount"), Some(&1));
    assert_eq!(resolved.key_indices.get("note"), Some(&2));
    assert_eq!(resolved.ignored, vec!["行号", "错误原因"]);
}

#[test]
fn csv_template_can_be_re_uploaded_without_header_mismatch() {
    let schema = order_schema();
    let template = schema.render_template(TabularFormat::Csv).unwrap();
    assert!(template.starts_with(b"\xEF\xBB\xBF"));
    let parsed = TabularReader::read_bytes(
        Some("orders-template.csv"),
        &template,
        TabularReadOptions::default(),
    )
    .unwrap();
    let resolved = schema.resolve_headers(&parsed.headers).unwrap();
    assert_eq!(resolved.key_indices.len(), 3);
    assert_eq!(parsed.rows.len(), 1);
    assert_eq!(
        parsed.rows[0].to_text_cells(),
        vec!["ORD-001", "199.50", "普通订单"]
    );
}

#[tokio::test]
async fn import_all_or_nothing_and_partial_commit_produce_reuploadable_error_receipts() {
    let schema = order_schema();
    let csv = "Order Code,Amount,Notes\nORD-1,100,ok\nORD-2,not-a-num,=evil\nORD-3,250,good\n";
    let mapper = |row: &MappedRow<'_>| -> Result<(String, f64, String), Vec<FieldIssue>> {
        let mut issues = Vec::new();
        let code = match row.required_text("code") {
            Ok(v) => v,
            Err(issue) => {
                issues.push(issue);
                String::new()
            }
        };
        let amount = match row.parse_f64("amount") {
            Ok(Some(v)) if v > 0.0 => v,
            Ok(_) => {
                issues.push(FieldIssue::field("amount", "must be positive"));
                0.0
            }
            Err(issue) => {
                issues.push(issue);
                0.0
            }
        };
        if !issues.is_empty() {
            return Err(issues);
        }
        Ok((code, amount, row.text("note").unwrap_or_default()))
    };

    let committed = Arc::new(Mutex::new(Vec::<String>::new()));
    let c1 = committed.clone();
    let report = run_import(
        Some("orders.csv"),
        csv.as_bytes(),
        &schema,
        &ImportOptions::default().with_mode(ImportMode::AllOrNothing),
        &mapper,
        move |batch| {
            let c1 = c1.clone();
            async move {
                for row in &batch {
                    c1.lock().unwrap().push(row.value.0.clone());
                }
                Ok(BatchApplyOutcome {
                    succeeded: batch.len(),
                    errors: Vec::new(),
                })
            }
        },
    )
    .await
    .unwrap();
    assert!(report.rolled_back);
    assert_eq!(report.succeeded_rows, 0);
    assert_eq!(report.failed_rows, 1);
    assert!(committed.lock().unwrap().is_empty());

    let c2 = committed.clone();
    let partial = run_import(
        Some("orders.csv"),
        csv.as_bytes(),
        &schema,
        &ImportOptions::default()
            .with_mode(ImportMode::PartialCommit)
            .with_batch_size(1),
        &mapper,
        move |batch| {
            let c2 = c2.clone();
            async move {
                let mut errors = Vec::new();
                let mut succeeded = 0;
                for row in batch {
                    if row.value.0 == "ORD-3" {
                        errors.push(ImportRowError {
                            line: row.line,
                            field: Some("code".to_owned()),
                            message: "duplicate order".to_owned(),
                            raw_values: row.raw_values,
                        });
                    } else {
                        c2.lock().unwrap().push(row.value.0);
                        succeeded += 1;
                    }
                }
                Ok(BatchApplyOutcome { succeeded, errors })
            }
        },
    )
    .await
    .unwrap();
    assert!(!partial.rolled_back);
    assert_eq!(partial.succeeded_rows, 1);
    assert_eq!(partial.failed_rows, 2);
    assert_eq!(*committed.lock().unwrap(), vec!["ORD-1"]);

    let receipt = partial.render_error_receipt(TabularFormat::Csv).unwrap();
    let parsed_receipt =
        TabularReader::read_bytes(Some("errors.csv"), &receipt, TabularReadOptions::default())
            .unwrap();
    let defaults = ReceiptColumns::default();
    assert_eq!(
        parsed_receipt.headers,
        vec![
            defaults.line_header.clone(),
            defaults.error_header.clone(),
            "Order Code".to_owned(),
            "Amount".to_owned(),
            "Notes".to_owned(),
        ]
    );
    assert_eq!(parsed_receipt.rows.len(), 2);
    assert_eq!(parsed_receipt.rows[0].to_text_cells()[0], "3");
    assert_eq!(parsed_receipt.rows[0].to_text_cells()[4], "'=evil");
    assert_eq!(parsed_receipt.rows[1].to_text_cells()[0], "4");

    let resolved = schema.resolve_headers(&parsed_receipt.headers).unwrap();
    assert_eq!(
        resolved.ignored,
        vec![defaults.line_header, defaults.error_header]
    );
}

#[test]
fn csv_reader_chunked_scan_handles_small_buffers_utf8_and_max_bytes_boundary() {
    use std::io::{BufReader, Cursor};

    // 极小缓冲区强制跨块扫描普通字段、多字节 UTF-8、引号转义与 CRLF
    let csv = "name,note\r\n\"张三\",\"第一行\r\n含\"\"引号\"\"与逗号,完\"\r\n李四,普通文本内容很长跨越多个小块\r\n";
    let reader = BufReader::with_capacity(5, Cursor::new(csv.as_bytes()));
    let (headers, rows) = CsvReader::new(reader, CsvOptions::default())
        .read_all()
        .unwrap();
    assert_eq!(headers, vec!["name", "note"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].line, 2);
    assert_eq!(
        rows[0].to_text_cells(),
        vec!["张三", "第一行\r\n含\"引号\"与逗号,完"]
    );
    assert_eq!(rows[1].line, 4);
    assert_eq!(
        rows[1].to_text_cells(),
        vec!["李四", "普通文本内容很长跨越多个小块"]
    );

    // 精确等于 max_bytes 应通过，少 1 字节在普通字段中间触发 SyncLimitExceeded
    let payload = b"a,b\nhello,world";
    let exact_reader = BufReader::with_capacity(4, Cursor::new(&payload[..]));
    let (_, exact_rows) = CsvReader::new(
        exact_reader,
        CsvOptions::default().with_max_bytes(payload.len()),
    )
    .read_all()
    .unwrap();
    assert_eq!(exact_rows.len(), 1);
    assert_eq!(exact_rows[0].to_text_cells(), vec!["hello", "world"]);

    let over_reader = BufReader::with_capacity(4, Cursor::new(&payload[..]));
    let err = CsvReader::new(
        over_reader,
        CsvOptions::default().with_max_bytes(payload.len() - 1),
    )
    .read_all()
    .unwrap_err();
    assert!(matches!(
        err,
        SpreadsheetError::SyncLimitExceeded {
            bytes,
            max_bytes,
            ..
        } if bytes == payload.len() && max_bytes == payload.len() - 1
    ));
}
