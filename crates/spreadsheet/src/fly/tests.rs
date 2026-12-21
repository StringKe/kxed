use super::{fly_transfer_formats, ooxml, MultiSheetExport, XlsxExportFormat};
use crate::SpreadsheetConfig;
use kxed_livecell::fly::resource::transfer::{
    CsvExportFormat, ExportColumn, ExportFormat, ExportSheetPayload, ImportErrorRow, TemplateColumn,
};

#[cfg(feature = "xlsx")]
#[test]
fn receipt_keeps_every_digit_of_custom_row_numbers() {
    use calamine::{Data, Reader, Xlsx};
    use std::io::Cursor;

    let lines = [
        1,
        100_000,
        (1 << 53) - 1,
        1 << 53,
        (1 << 53) + 1,
        (1 << 53) + 2,
        i64::MAX as u64,
        1 << 63,
        u64::MAX,
    ];
    let rows = lines.map(|line| ImportErrorRow {
        line,
        reason: "必填".into(),
        cells: vec!["原值".into()],
    });
    let bytes = XlsxExportFormat::new()
        .render_error_receipt("Items", &["Name".to_owned()], &rows)
        .unwrap();
    let mut book = Xlsx::new(Cursor::new(bytes)).unwrap();
    let range = book.worksheet_range_at(0).unwrap().unwrap();
    for (offset, line) in lines.into_iter().enumerate() {
        let cell = range.get((offset + 1, 0)).unwrap();
        match cell {
            Data::Float(n) => assert_eq!(*n as i128, i128::from(line)),
            Data::Int(n) => assert_eq!(i128::from(*n), i128::from(line)),
            Data::String(text) if line > 1 << 53 => assert_eq!(text, &line.to_string()),
            other => panic!("{line}: {other:?}"),
        }
        assert_eq!(
            range.get((offset + 1, 1)),
            Some(&Data::String("必填".into()))
        );
    }
}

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

#[cfg(feature = "xlsx")]
#[test]
fn multi_sheet_xlsx_round_trips_through_calamine_reader() {
    use crate::xlsx::{XlsxOptions, XlsxReader};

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

#[cfg(feature = "xlsx")]
#[test]
fn sheet_names_survive_truncation_and_suffix_collisions() {
    use crate::{XlsxOptions, XlsxReader};

    let prefix = "账".repeat(30);
    let mut export = MultiSheetExport::new()
        .sheet_from_headers("📒".repeat(16), &["id"], vec![])
        .sheet_from_headers(format!("{prefix}'明细"), &["id"], vec![])
        .sheet_from_headers("Plan_2", &["id"], vec![])
        .sheet_from_headers("pLan", &["id"], vec![])
        .sheet_from_headers("Plan", &["id"], vec![]);
    for i in [0, 14, 15, 16, 28, 29, 30, 31, 32] {
        for ending in ["", "A", "a", "/*[]?:\\", "'收支'", "\0", "📒"] {
            export =
                export.sheet_from_headers(format!("{}{ending}", "账".repeat(i)), &["id"], vec![]);
        }
    }
    for bytes in [
        export.render_xlsx(&XlsxExportFormat::new()).unwrap(),
        ooxml::encode_xlsx_workbook(export.sheets(), true).unwrap(),
    ] {
        let names = XlsxReader::from_bytes(&bytes, XlsxOptions::default())
            .unwrap()
            .sheet_names();
        assert_eq!(names[0], "📒".repeat(15));
        assert_eq!(&names[1..5], &[prefix.as_str(), "Plan_2", "pLan", "Plan_3"]);
        assert_eq!(names.len(), export.sheets().len());
        let mut used = std::collections::BTreeSet::new();
        for name in names {
            assert!((1..=31).contains(&name.encode_utf16().count()), "{name}");
            assert!(!name.starts_with('\'') && !name.ends_with('\''), "{name}");
            assert!(
                !name.contains(['/', '\\', '?', '*', '[', ']', ':', '\0']),
                "{name}"
            );
            assert!(used.insert(name.to_lowercase()), "{name}");
        }
    }
}

#[cfg(feature = "xlsx")]
#[test]
fn sheet_names_are_unique_after_one_thousand_repeats() {
    use crate::{XlsxOptions, XlsxReader, XlsxWriter};

    let mut writer = XlsxWriter::new(XlsxOptions::default().with_constant_memory(false));
    let mut export = MultiSheetExport::new();
    for _ in 0..1001 {
        writer
            .begin_raw_sheet("Sheet", &["id".into()], &[], &[])
            .unwrap();
        export = export.sheet_from_headers("Sheet", &["id"], vec![]);
    }
    for bytes in [
        writer.finish_bytes().unwrap(),
        ooxml::encode_xlsx_workbook(export.sheets(), true).unwrap(),
    ] {
        let names = XlsxReader::from_bytes(&bytes, XlsxOptions::default())
            .unwrap()
            .sheet_names();
        assert_eq!(names.len(), 1001);
        assert_eq!(names[0], "Sheet");
        for (suffix, name) in (2..).zip(&names[1..]) {
            assert_eq!(name, &format!("Sheet_{suffix}"));
        }
    }
}
