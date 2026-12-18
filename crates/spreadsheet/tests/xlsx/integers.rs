use super::*;
use kxed_spreadsheet::RawRow;

fn schema() -> TabularSchema {
    TabularSchema::new("整数").column(ColumnSpec::new("id", "编号").format(ColumnFormat::Integer))
}

fn round_trip(cells: &[CellValue], streaming: bool) -> Vec<RawRow> {
    let mut writer = TabularWriter::new(
        TabularFormat::Xlsx,
        &schema(),
        TabularWriteOptions::default().with_constant_memory(streaming),
    )
    .unwrap();
    for cell in cells {
        writer.write_row(std::slice::from_ref(cell)).unwrap();
    }
    let bytes = writer.finish_bytes().unwrap();
    let sheet = TabularReader::read_sheet_by_name(
        Some("id.xlsx"),
        &bytes,
        "整数",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(sheet.rows.len(), cells.len());
    sheet.rows
}

#[test]
fn integers_at_each_binary_precision_boundary_round_trip_exactly() {
    let mut numbers = vec![i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
    for bit in 52..=62 {
        for delta in -2..=2 {
            let n = (1_i64 << bit) + delta;
            numbers.extend([n, -n]);
        }
    }
    let cells: Vec<_> = numbers.iter().copied().map(CellValue::Integer).collect();
    let headers = schema().resolve_headers(&["编号".into()]).unwrap();
    for streaming in [false, true] {
        for (row, &expected) in round_trip(&cells, streaming).iter().zip(&numbers) {
            assert_eq!(
                MappedRow::new(row, &headers).parse_i64("id").unwrap(),
                Some(expected)
            );
            let bits = 64 - expected.unsigned_abs().leading_zeros();
            if bits <= 53 + expected.trailing_zeros() {
                assert_eq!(row.cells[0], CellValue::Integer(expected));
            } else {
                assert_eq!(row.cells[0], CellValue::Text(expected.to_string()));
            }
        }
    }
}

#[test]
fn out_of_range_floats_are_not_clamped_into_integer_ids() {
    let headers = schema().resolve_headers(&["编号".into()]).unwrap();
    let upper = 2_f64.powi(63);
    let cells = [
        upper,
        upper.next_up(),
        (-upper).next_down(),
        2_f64.powi(90),
        -2_f64.powi(90),
    ]
    .map(CellValue::Float);
    for (original, row) in cells.iter().zip(round_trip(&cells, false)) {
        let raw = RawRow {
            line: row.line,
            cells: vec![original.clone()],
        };
        assert!(MappedRow::new(&raw, &headers).parse_i64("id").is_err());
        assert_eq!(row.cells[0], *original);
        assert!(MappedRow::new(&row, &headers).parse_i64("id").is_err());
    }
}

#[test]
fn unsigned_json_ids_above_the_signed_limit_keep_all_decimal_digits() {
    for value in [1_u64 << 63, (1_u64 << 63) + 1, u64::MAX - 1, u64::MAX] {
        let cell = CellValue::from_json(&serde_json::json!(value));
        assert_eq!(cell.to_plain_text(), value.to_string());
        let rows = round_trip(&[cell], true);
        assert_eq!(rows[0].cells[0].to_plain_text(), value.to_string());
    }
}
