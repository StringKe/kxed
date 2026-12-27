use crate::{
    CellValue, ColumnSpec, TabularFormat, TabularReader, TabularSchema, TabularWriteOptions,
    TabularWriter,
};
use serde_json::json;

#[test]
fn add_sheet_failure_preserves_previous_columns_and_sheets() {
    let schema = TabularSchema::new("Rows")
        .column(ColumnSpec::new("id", "ID"))
        .column(ColumnSpec::new("qty", "Qty"));
    let payload = json!({"id": "A", "qty": 11, "other": "B", "stock": 99});

    // CSV 拒切后继续按旧列写入
    let mut csv_writer =
        TabularWriter::new(TabularFormat::Csv, &schema, TabularWriteOptions::default()).unwrap();
    csv_writer.write_json_row(&payload).unwrap();
    let alt_csv = TabularSchema::new("Alt")
        .column(ColumnSpec::new("other", "Other"))
        .column(ColumnSpec::new("stock", "Stock"));
    assert!(csv_writer.add_sheet(&alt_csv).is_err());
    csv_writer.write_json_row(&payload).unwrap();
    let csv_bytes = csv_writer.finish_bytes().unwrap();
    let csv_sheet =
        TabularReader::read_bytes(Some("rows.csv"), &csv_bytes, Default::default()).unwrap();
    assert_eq!(csv_sheet.headers, vec!["ID", "Qty"]);
    assert_eq!(csv_sheet.rows.len(), 2);
    for row in &csv_sheet.rows {
        assert_eq!(
            row.cells,
            vec![
                CellValue::Text("A".to_owned()),
                CellValue::Text("11".to_owned())
            ]
        );
    }

    #[cfg(feature = "xlsx")]
    for constant_memory in [false, true] {
        let mut xlsx_writer = TabularWriter::new(
            TabularFormat::Xlsx,
            &schema,
            TabularWriteOptions::default().with_constant_memory(constant_memory),
        )
        .unwrap();
        xlsx_writer.write_json_row(&payload).unwrap();
        let bad_alt = TabularSchema::new("Alt")
            .column(ColumnSpec::new("other", "x".repeat(32_768)))
            .column(ColumnSpec::new("stock", "Stock"));
        assert!(xlsx_writer.add_sheet(&bad_alt).is_err());
        xlsx_writer.write_json_row(&payload).unwrap();
        let bytes = xlsx_writer.finish_bytes().unwrap();
        let sheets =
            TabularReader::list_sheets(Some("rows.xlsx"), &bytes, Default::default()).unwrap();
        assert_eq!(
            sheets,
            vec!["Rows"],
            "cm={constant_memory} failed add_sheet must not leave empty Alt sheet"
        );
        let sheet =
            TabularReader::read_bytes(Some("rows.xlsx"), &bytes, Default::default()).unwrap();
        assert_eq!(sheet.headers, vec!["ID", "Qty"]);
        assert_eq!(sheet.rows.len(), 2);
        for row in &sheet.rows {
            assert_eq!(
                row.cells,
                vec![CellValue::Text("A".to_owned()), CellValue::Integer(11)]
            );
        }

        // 正常切表对照：切到新表后按新列写入
        let mut ok_writer = TabularWriter::new(
            TabularFormat::Xlsx,
            &schema,
            TabularWriteOptions::default().with_constant_memory(constant_memory),
        )
        .unwrap();
        ok_writer.write_json_row(&payload).unwrap();
        let ok_alt = TabularSchema::new("Alt")
            .column(ColumnSpec::new("other", "Other"))
            .column(ColumnSpec::new("stock", "Stock"));
        ok_writer.add_sheet(&ok_alt).unwrap();
        ok_writer.write_json_row(&payload).unwrap();
        let ok_bytes = ok_writer.finish_bytes().unwrap();
        let ok_sheets =
            TabularReader::list_sheets(Some("rows.xlsx"), &ok_bytes, Default::default()).unwrap();
        assert_eq!(ok_sheets, vec!["Rows", "Alt"]);
        let alt_read = TabularReader::read_sheet_by_name(
            Some("rows.xlsx"),
            &ok_bytes,
            "Alt",
            Default::default(),
        )
        .unwrap();
        assert_eq!(alt_read.headers, vec!["Other", "Stock"]);
        assert_eq!(alt_read.rows.len(), 1);
        assert_eq!(
            alt_read.rows[0].cells,
            vec![CellValue::Text("B".to_owned()), CellValue::Integer(99)]
        );
    }
}
