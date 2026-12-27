use crate::{CellValue, TabularReader};
use calamine::{ExcelDateTime, ExcelDateTimeType};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn build_stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let len = data.len() as u32;
        let checksum = crc32(data);
        let name_bytes = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&checksum.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

fn build_date_workbook(is_1904: bool, rows: &[(f64, f64, i64, &str)]) -> Vec<u8> {
    let workbook_pr = if is_1904 {
        r#"<workbookPr date1904="1"/>"#
    } else {
        r#"<workbookPr/>"#
    };
    let workbook_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  {workbook_pr}
  <sheets><sheet name="Dates" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
    );
    let mut sheet_rows = String::from(
        r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Date</t></is></c><c r="B1" t="inlineStr"><is><t>DateTime</t></is></c><c r="C1" t="inlineStr"><is><t>Serial</t></is></c><c r="D1" t="inlineStr"><is><t>Text</t></is></c></row>"#,
    );
    for (idx, (d, dt, num, text)) in rows.iter().enumerate() {
        let r = idx + 2;
        sheet_rows.push_str(&format!(
            r#"<row r="{r}"><c r="A{r}" s="1"><v>{d}</v></c><c r="B{r}" s="2"><v>{dt}</v></c><c r="C{r}"><v>{num}</v></c><c r="D{r}" t="inlineStr"><is><t>{text}</t></is></c></row>"#
        ));
    }
    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>{sheet_rows}</sheetData>
</worksheet>"#
    );
    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cellXfs count="3">
    <xf numFmtId="0"/>
    <xf numFmtId="14" applyNumberFormat="1"/>
    <xf numFmtId="22" applyNumberFormat="1"/>
  </cellXfs>
</styleSheet>"#;
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
    build_stored_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
        ("xl/styles.xml", styles_xml.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
    ])
}

#[test]
fn xlsx_reader_respects_1900_and_1904_date_epochs_and_early_boundaries() {
    let book_1900 = build_date_workbook(
        false,
        &[
            (45292.0, 45292.5, 45292, "2024-01-01"),
            (45351.0, 45351.5, 45292, "2024-02-29"),
            (1.0, 1.5, 45292, "early1"),
            (59.0, 59.5, 45292, "early59"),
            (60.0, 60.5, 45292, "fictional60"),
            (61.0, 61.5, 45292, "early61"),
        ],
    );
    let book_1904 = build_date_workbook(
        true,
        &[
            (43830.0, 43830.5, 45292, "2024-01-01"),
            (43889.0, 43889.5, 45292, "2024-02-29"),
            (0.0, 0.5, 45292, "epoch1904"),
            (1.0, 1.5, 45292, "early1"),
            (59.0, 59.5, 45292, "early59"),
            (61.0, 61.5, 45292, "early61"),
        ],
    );
    let raw_43830 = build_date_workbook(
        false,
        &[
            (43830.0, 43830.5, 45292, "2024-01-01"),
            (43889.0, 43889.5, 45292, "2024-02-29"),
        ],
    );

    let expected_1900 = [
        ("2024-01-01", "2024-01-01T12:00:00", "2024-01-01"),
        ("2024-02-29", "2024-02-29T12:00:00", "2024-02-29"),
        ("1900-01-01", "1900-01-01T12:00:00", "early1"),
        ("1900-02-28", "1900-02-28T12:00:00", "early59"),
        ("1900-02-29", "1900-02-29T12:00:00", "fictional60"),
        ("1900-03-01", "1900-03-01T12:00:00", "early61"),
    ];
    let expected_1904 = [
        ("2024-01-01", "2024-01-01T12:00:00", "2024-01-01"),
        ("2024-02-29", "2024-02-29T12:00:00", "2024-02-29"),
        ("1904-01-01", "1904-01-01T12:00:00", "epoch1904"),
        ("1904-01-02", "1904-01-02T12:00:00", "early1"),
        ("1904-02-29", "1904-02-29T12:00:00", "early59"),
        ("1904-03-02", "1904-03-02T12:00:00", "early61"),
    ];
    let expected_raw = [
        ("2019-12-31", "2019-12-31T12:00:00", "2024-01-01"),
        ("2020-02-28", "2020-02-28T12:00:00", "2024-02-29"),
    ];

    for (name, bytes, expected) in [
        ("1900.xlsx", &book_1900, expected_1900.as_slice()),
        ("1904.xlsx", &book_1904, expected_1904.as_slice()),
        ("raw43830.xlsx", &raw_43830, expected_raw.as_slice()),
    ] {
        let first = TabularReader::read_bytes(Some(name), bytes, Default::default()).unwrap();
        let named =
            TabularReader::read_sheet_by_name(Some(name), bytes, "Dates", Default::default())
                .unwrap();
        assert_eq!(first.rows.len(), expected.len(), "row count for {name}");
        for ((row, nrow), (exp_d, exp_dt, exp_txt)) in
            first.rows.iter().zip(named.rows.iter()).zip(expected)
        {
            assert_eq!(row.cells, nrow.cells, "both read entrypoints for {name}");
            assert_eq!(row.cells[0], CellValue::Date((*exp_d).to_owned()), "{name}");
            assert_eq!(
                row.cells[1],
                CellValue::DateTime((*exp_dt).to_owned()),
                "{name}"
            );
            assert_eq!(row.cells[2], CellValue::Integer(45292), "{name}");
            assert_eq!(
                row.cells[3],
                CellValue::Text((*exp_txt).to_owned()),
                "{name}"
            );
        }
    }

    let out_of_range = super::reader::format_excel_datetime(ExcelDateTime::new(
        -1.0,
        ExcelDateTimeType::DateTime,
        false,
    ));
    assert_eq!(out_of_range, CellValue::Float(-1.0));
}
