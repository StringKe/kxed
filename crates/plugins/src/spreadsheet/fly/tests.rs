use super::{fly_transfer_formats, ooxml, MultiSheetExport, XlsxExportFormat};
use crate::spreadsheet::SpreadsheetConfig;
use kxed_livecell::fly::resource::transfer::{
    CsvExportFormat, ExportColumn, ExportFormat, ExportSheetPayload, ImportErrorRow, TemplateColumn,
};

#[test]
fn xlsx_export_format_writes_single_sheet_zip_archive() {
    let format = XlsxExportFormat::new();
    assert_eq!(format.id(), "xlsx");
    assert_eq!(format.extension(), "xlsx");
    assert!(format.supports_multi_sheet());

    let cols = vec![
        ExportColumn {
            name: "id".to_owned(),
            label: "ID".to_owned(),
        },
        ExportColumn {
            name: "title".to_owned(),
            label: "Title".to_owned(),
        },
    ];
    let (head, mut session) = format.begin("Orders", &cols).unwrap();
    assert!(head.is_empty());
    let chunk = session
        .write_rows(vec![vec!["1".to_owned(), "=SUM(A1:A2)".to_owned()]])
        .unwrap();
    assert!(chunk.is_empty());
    let bytes = session.finish().unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));
    assert!(bytes.len() > 200);
}

#[test]
fn multi_sheet_export_renders_multiple_worksheets_and_sanitizes_formulas() {
    let export = MultiSheetExport::new()
        .sheet_from_headers(
            "Summary",
            &["metric", "value"],
            vec![vec!["total_orders".to_owned(), "42".to_owned()]],
        )
        .sheet_from_headers(
            "Orders",
            &["id", "note"],
            vec![
                vec!["1".to_owned(), "=CMD|' /C calc'!A0".to_owned()],
                vec!["2".to_owned(), "Normal <note> & ok".to_owned()],
            ],
        )
        .sheet_from_headers("Orders", &["id"], vec![vec!["3".to_owned()]]);

    let format = XlsxExportFormat::new();
    let bytes = export.render(&format).unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));

    let ooxml_bytes = ooxml::encode_xlsx_workbook(export.sheets(), true).unwrap();
    let text = String::from_utf8_lossy(&ooxml_bytes);
    assert!(text.contains(r#"name="Summary""#));
    assert!(text.contains(r#"name="Orders""#));
    assert!(text.contains(r#"name="Orders_2""#));
    assert!(text.contains("xl/worksheets/sheet1.xml"));
    assert!(text.contains("xl/worksheets/sheet2.xml"));
    assert!(text.contains("xl/worksheets/sheet3.xml"));
    assert!(text.contains("&apos;=CMD|&apos; /C calc&apos;!A0"));
    assert!(text.contains("Normal &lt;note&gt; &amp; ok"));
}

#[test]
fn multi_sheet_export_rejects_empty_and_csv_multi_sheet() {
    let empty = MultiSheetExport::new();
    let xlsx = XlsxExportFormat::new();
    assert!(empty.render_xlsx(&xlsx).is_err());

    let two_sheets = MultiSheetExport::new()
        .sheet_from_headers("A", &["id"], vec![vec!["1".to_owned()]])
        .sheet_from_headers("B", &["id"], vec![vec!["2".to_owned()]]);
    assert!(two_sheets.render(&CsvExportFormat).is_err());

    let one_sheet =
        MultiSheetExport::new().sheet_from_headers("A", &["id"], vec![vec!["1".to_owned()]]);
    let csv = one_sheet.render(&CsvExportFormat).unwrap();
    assert!(String::from_utf8_lossy(&csv).contains("id"));
}

#[test]
fn template_error_receipt_and_transfer_formats_registration_work() {
    let format = XlsxExportFormat::new();
    let tpl = format
        .render_template(
            "Users",
            &[TemplateColumn {
                name: "email".to_owned(),
                label: "Email".to_owned(),
                required: true,
            }],
        )
        .unwrap();
    assert!(tpl.starts_with(b"PK\x03\x04"));

    let receipt = format
        .render_error_receipt(
            "Users",
            &["email".to_owned()],
            &[ImportErrorRow {
                line: 2,
                reason: "invalid email".to_owned(),
                cells: vec!["bad@".to_owned()],
            }],
        )
        .unwrap();
    assert!(receipt.starts_with(b"PK\x03\x04"));

    let formats = fly_transfer_formats(&SpreadsheetConfig::default());
    assert!(formats.find_export("csv").is_some());
    assert!(formats.find_export("xlsx").is_some());
    assert!(formats.find_export("xlsx").unwrap().supports_multi_sheet());
}

#[cfg(feature = "spreadsheet-xlsx")]
#[test]
fn multi_sheet_xlsx_round_trips_through_calamine_reader() {
    use crate::spreadsheet::xlsx::{XlsxOptions, XlsxReader};

    let export = MultiSheetExport::new()
        .sheet_from_headers(
            "Overview",
            &["k", "v"],
            vec![vec!["rows".into(), "2".into()]],
        )
        .sheet_from_headers(
            "Items",
            &["id", "title"],
            vec![
                vec!["10".into(), "Alpha".into()],
                vec!["20".into(), "Beta".into()],
            ],
        );
    let bytes = export.render_xlsx(&XlsxExportFormat::new()).unwrap();
    let mut reader = XlsxReader::from_bytes(&bytes, XlsxOptions::default()).unwrap();
    assert_eq!(reader.sheet_names(), vec!["Overview", "Items"]);
    let (headers, rows) = reader.read_sheet("Items").unwrap();
    assert_eq!(headers, vec!["id", "title"]);
    assert_eq!(rows.len(), 2);
}

#[test]
fn ooxml_encoder_produces_valid_empty_sheet_error() {
    let err = ooxml::encode_xlsx_workbook(&[], true).unwrap_err();
    assert!(err.contains("at least one sheet"));
    let _ = ExportSheetPayload::new("Solo", vec![], vec![]);
}
