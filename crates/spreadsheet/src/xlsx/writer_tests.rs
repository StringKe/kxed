use crate::{
    CellValue, ColumnFormat, ColumnSpec, TabularFormat, TabularReader, TabularSchema,
    TabularWriteOptions, TabularWriter,
};
use serde_json::json;

#[test]
fn xlsx_writer_failed_row_leaves_no_partial_cells_in_both_memory_modes() {
    let schema = TabularSchema::new("Rows")
        .column(ColumnSpec::new("id", "ID").format(ColumnFormat::Text))
        .column(ColumnSpec::new("qty", "Qty"));

    for constant_memory in [false, true] {
        for len in [32_767_usize, 32_768_usize] {
            for write_next in [false, true] {
                let mut writer = TabularWriter::new(
                    TabularFormat::Xlsx,
                    &schema,
                    TabularWriteOptions::default().with_constant_memory(constant_memory),
                )
                .unwrap();
                let first_res = writer.write_json_row(&json!({
                    "id": "A",
                    "qty": "x".repeat(len),
                }));
                assert_eq!(first_res.is_err(), len > 32_767);
                if write_next {
                    writer.write_json_row(&json!({ "qty": 22 })).unwrap();
                }
                let bytes = writer.finish_bytes().unwrap();
                let sheet =
                    TabularReader::read_bytes(Some("rows.xlsx"), &bytes, Default::default())
                        .unwrap();
                if len == 32_768 {
                    if write_next {
                        assert_eq!(
                            sheet.rows.len(),
                            1,
                            "cm={constant_memory} should have only next row"
                        );
                        assert_eq!(
                            sheet.rows[0].cells,
                            vec![CellValue::Empty, CellValue::Integer(22)],
                            "cm={constant_memory} missing id must stay empty"
                        );
                    } else {
                        assert!(
                            sheet.rows.is_empty(),
                            "cm={constant_memory} failed row must not leave partial cells"
                        );
                    }
                } else {
                    let expected_rows = if write_next { 2 } else { 1 };
                    assert_eq!(sheet.rows.len(), expected_rows);
                    assert_eq!(sheet.rows[0].cells[0], CellValue::Text("A".to_owned()));
                    if write_next {
                        assert_eq!(
                            sheet.rows[1].cells,
                            vec![CellValue::Empty, CellValue::Integer(22)]
                        );
                    }
                }
            }
        }
    }
}
