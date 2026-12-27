mod integers;
mod streaming_response;
mod support;

use kxed_core::http::{StatusCode, header, to_bytes};
use kxed_spreadsheet::{
    BatchApplyOutcome, CellValue, ColumnFormat, ColumnSpec, CursorPage, ExportAuditEvent,
    ExportOptions, ExportSheet, FieldIssue, ImportMode, ImportOptions, MappedRow, ReceiptColumns,
    SpreadsheetError, StreamingExport, TabularFormat, TabularReadOptions, TabularReader,
    TabularSchema, TabularWriteOptions, TabularWriter, XlsxOptions, XlsxReader, XlsxWriter,
    inspect_zip_bytes, run_import,
};
use std::sync::{Arc, Mutex};
use support::{forged_zip_bomb, ledger_schema};

#[test]
fn xlsx_round_trip_supports_multiple_sheets_formats_and_formula_protection() {
    let summary = TabularSchema::new("汇总概览")
        .column(ColumnSpec::new("metric", "指标"))
        .column(ColumnSpec::new("value", "数值").format(ColumnFormat::Integer));
    let details = ledger_schema();

    let mut writer = TabularWriter::new(
        TabularFormat::Xlsx,
        &summary,
        TabularWriteOptions::default().with_constant_memory(true),
    )
    .unwrap();
    writer
        .write_row(&[CellValue::Text("总笔数".to_owned()), CellValue::Integer(2)])
        .unwrap();
    writer.add_sheet(&details).unwrap();
    writer
        .write_row(&[
            CellValue::Text("=HYPERLINK(\"http://evil\")".to_owned()),
            CellValue::Text("active".to_owned()),
            CellValue::Float(128.5),
            CellValue::Float(0.35),
            CellValue::Date("2026-11-29".to_owned()),
        ])
        .unwrap();
    writer
        .write_row(&[
            CellValue::Text("SKU-200".to_owned()),
            CellValue::Text("paused".to_owned()),
            CellValue::Float(-12.5),
            CellValue::Float(0.12),
            CellValue::Date("2026-11-30".to_owned()),
        ])
        .unwrap();
    let bytes = writer.finish_bytes().unwrap();

    let sheets =
        TabularReader::list_sheets(Some("report.xlsx"), &bytes, TabularReadOptions::default())
            .unwrap();
    assert_eq!(sheets, vec!["汇总概览", "财务明细"]);

    let sheet1 = TabularReader::read_sheet_by_name(
        Some("report.xlsx"),
        &bytes,
        "汇总概览",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(sheet1.headers, vec!["指标", "数值"]);
    assert_eq!(sheet1.rows.len(), 1);
    assert_eq!(sheet1.rows[0].cells[1], CellValue::Integer(2));

    let sheet2 = TabularReader::read_sheet_by_name(
        Some("report.xlsx"),
        &bytes,
        "财务明细",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(sheet2.rows.len(), 2);
    assert_eq!(
        sheet2.rows[0].cells[0],
        CellValue::Text("'=HYPERLINK(\"http://evil\")".to_owned())
    );
    assert_eq!(sheet2.rows[1].cells[2], CellValue::Float(-12.5));
}

#[test]
fn magic_number_detection_rejects_spoofed_extensions() {
    let schema = TabularSchema::new("Simple").column(ColumnSpec::new("a", "A"));
    let mut writer =
        TabularWriter::new(TabularFormat::Xlsx, &schema, TabularWriteOptions::default()).unwrap();
    writer
        .write_row(&[CellValue::Text("ok".to_owned())])
        .unwrap();
    let xlsx_bytes = writer.finish_bytes().unwrap();

    let spoofed_csv = TabularFormat::detect(Some("fake.csv"), &xlsx_bytes).unwrap_err();
    assert!(matches!(
        spoofed_csv,
        SpreadsheetError::FormatMismatch {
            expected: TabularFormat::Csv,
            detected: Some(TabularFormat::Xlsx),
        }
    ));
    assert_eq!(spoofed_csv.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let spoofed_xlsx = TabularFormat::detect(Some("fake.xlsx"), b"a,b\n1,2\n").unwrap_err();
    assert!(matches!(
        spoofed_xlsx,
        SpreadsheetError::FormatMismatch {
            expected: TabularFormat::Xlsx,
            detected: Some(TabularFormat::Csv),
        }
    ));
    assert_eq!(spoofed_xlsx.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn zip_bomb_precheck_rejects_oversized_uncompressed_headers_and_high_ratios_with_422() {
    let huge_header = forged_zip_bomb(80 * 1024 * 1024, 256);
    let err = inspect_zip_bytes(&huge_header, 64 * 1024 * 1024, 100).unwrap_err();
    assert!(matches!(err, SpreadsheetError::ZipBomb { .. }));
    assert_eq!(err.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let reader_err = XlsxReader::from_bytes(&huge_header, XlsxOptions::default())
        .err()
        .expect("zip bomb rejected");
    assert!(matches!(reader_err, SpreadsheetError::ZipBomb { .. }));
    assert_eq!(reader_err.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let high_ratio = forged_zip_bomb(10 * 1024 * 1024, 1024);
    let ratio_err = inspect_zip_bytes(&high_ratio, 64 * 1024 * 1024, 100).unwrap_err();
    assert!(matches!(ratio_err, SpreadsheetError::ZipBomb { .. }));
    assert_eq!(ratio_err.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn xlsx_reader_enforces_column_and_row_limits_with_422() {
    let mut wide = XlsxWriter::new(XlsxOptions::default());
    let headers: Vec<String> = (1..=260).map(|i| format!("c{i}")).collect();
    let formats = vec![ColumnFormat::General; headers.len()];
    let widths = vec![12.0; headers.len()];
    wide.begin_raw_sheet("Wide", &headers, &formats, &widths)
        .unwrap();
    let row = vec![CellValue::Integer(1); headers.len()];
    wide.write_row(&row).unwrap();
    let bytes = wide.finish_bytes().unwrap();

    let col_err = XlsxReader::from_bytes(&bytes, XlsxOptions::default())
        .unwrap()
        .read_first_sheet()
        .unwrap_err();
    assert!(matches!(
        col_err,
        SpreadsheetError::TooManyColumns {
            count: 260,
            max: 256
        }
    ));
    assert_eq!(col_err.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let mut tall = XlsxWriter::new(XlsxOptions::default());
    tall.begin_raw_sheet(
        "Tall",
        &["id".to_owned()],
        &[ColumnFormat::Integer],
        &[12.0],
    )
    .unwrap();
    for i in 0..5 {
        tall.write_row(&[CellValue::Integer(i)]).unwrap();
    }
    let tall_bytes = tall.finish_bytes().unwrap();
    let row_err = XlsxReader::from_bytes(&tall_bytes, XlsxOptions::default().with_max_rows(3))
        .unwrap()
        .read_first_sheet()
        .unwrap_err();
    assert!(matches!(row_err, SpreadsheetError::TooManyRows { max: 3 }));
    assert_eq!(row_err.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[test]
fn xlsx_template_includes_required_markers_example_row_and_guide_sheet() {
    let schema = ledger_schema();
    let bytes = schema.render_template(TabularFormat::Xlsx).unwrap();
    let names =
        TabularReader::list_sheets(Some("template.xlsx"), &bytes, TabularReadOptions::default())
            .unwrap();
    assert_eq!(names, vec!["财务明细", "填写说明"]);

    let data_sheet = TabularReader::read_sheet_by_name(
        Some("template.xlsx"),
        &bytes,
        "财务明细",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(data_sheet.headers[0], "商品编码 *");
    assert_eq!(data_sheet.headers[2], "含税金额 *");
    assert_eq!(data_sheet.rows.len(), 1);
    assert_eq!(data_sheet.rows[0].to_text_cells()[0], "SKU-100");
    let resolved = schema.resolve_headers(&data_sheet.headers).unwrap();
    assert_eq!(resolved.key_indices.len(), 5);

    let guide_sheet = TabularReader::read_sheet_by_name(
        Some("template.xlsx"),
        &bytes,
        "填写说明",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert!(guide_sheet.rows.len() >= 6);
}

#[tokio::test]
async fn xlsx_error_receipt_and_streaming_multi_sheet_export_round_trip() {
    let schema = ledger_schema();
    let summary_sheet = ExportSheet::new(
        TabularSchema::new("汇总")
            .column(ColumnSpec::new("k", "指标"))
            .column(ColumnSpec::new("v", "值")),
        vec![vec![
            CellValue::Text("行数".to_owned()),
            CellValue::Integer(2),
        ]],
    );
    let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
    let capture = audits.clone();
    let response = StreamingExport::response(
        ExportOptions::default()
            .with_format(TabularFormat::Xlsx)
            .with_filename("ledger.xlsx")
            .with_page_size(1)
            .with_leading_sheet(summary_sheet),
        schema.clone(),
        None,
        |cursor, _| async move {
            let idx = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
            let rows = [("SKU-1", "active", 99.5), ("SKU-2", "paused", -10.0)];
            if idx >= rows.len() {
                return Ok(CursorPage::default());
            }
            let next = (idx + 1 < rows.len()).then(|| (idx + 1).to_string());
            Ok(CursorPage {
                items: vec![rows[idx]],
                next_cursor: next,
            })
        },
        |(sku, status, amount)| {
            vec![
                CellValue::Text((*sku).to_owned()),
                CellValue::Text((*status).to_owned()),
                CellValue::Float(*amount),
                CellValue::Float(0.25),
                CellValue::Date("2026-11-29".to_owned()),
            ]
        },
        move |event| capture.lock().unwrap().push(event),
    )
    .await
    .unwrap();

    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        TabularFormat::Xlsx.content_type()
    );
    let bytes = to_bytes(response.into_body(), 4 << 20).await.unwrap();
    assert_eq!(
        TabularReader::list_sheets(Some("ledger.xlsx"), &bytes, TabularReadOptions::default())
            .unwrap(),
        vec!["汇总", "财务明细"]
    );
    assert_eq!(audits.lock().unwrap()[0].row_count, 2);

    let details_bytes =
        TabularWriter::new(TabularFormat::Xlsx, &schema, TabularWriteOptions::default())
            .and_then(|mut writer| {
                writer.write_row(&[
                    CellValue::Text("SKU-OK".to_owned()),
                    CellValue::Text("active".to_owned()),
                    CellValue::Float(10.0),
                    CellValue::Float(0.2),
                    CellValue::Date("2026-11-29".to_owned()),
                ])?;
                writer.write_row(&[
                    CellValue::Text("SKU-BAD".to_owned()),
                    CellValue::Text("active".to_owned()),
                    CellValue::Text("bad".to_owned()),
                    CellValue::Float(0.2),
                    CellValue::Date("2026-11-29".to_owned()),
                ])?;
                writer.finish_bytes()
            })
            .unwrap();

    let report = run_import(
        Some("details.xlsx"),
        &details_bytes,
        &schema,
        &ImportOptions::default().with_mode(ImportMode::PartialCommit),
        &|row: &MappedRow<'_>| -> Result<String, Vec<FieldIssue>> {
            let sku = row.required_text("sku").map_err(|e| vec![e])?;
            let _ = row.parse_f64("amount").map_err(|e| vec![e])?;
            Ok(sku)
        },
        |batch| async move {
            Ok(BatchApplyOutcome {
                succeeded: batch.len(),
                errors: Vec::new(),
            })
        },
    )
    .await
    .unwrap();
    assert_eq!(report.succeeded_rows, 1);
    assert_eq!(report.failed_rows, 1);

    let receipt = report.render_error_receipt(TabularFormat::Xlsx).unwrap();
    let parsed = TabularReader::read_bytes(
        Some("receipt.xlsx"),
        &receipt,
        TabularReadOptions::default(),
    )
    .unwrap();
    let defaults = ReceiptColumns::default();
    assert_eq!(parsed.headers[0], defaults.line_header);
    assert_eq!(parsed.headers[1], defaults.error_header);
    assert_eq!(parsed.rows.len(), 1);
    assert_eq!(parsed.rows[0].cells[0], CellValue::Integer(3));
    assert_eq!(parsed.rows[0].to_text_cells()[2], "SKU-BAD");
}
