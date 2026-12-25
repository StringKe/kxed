//! `fly_import_csv` 的入口：任意字节经导入用的同一个解析器，只能得到上限之内的表或一种文件级错误。

use super::sheet::{MAX_IMPORT_BYTES, MAX_IMPORT_ROWS, parse};
use std::collections::BTreeSet;

pub fn import_csv(data: &[u8]) -> bool {
    let Ok(sheet) = parse(data) else {
        return false;
    };
    assert!(data.len() <= MAX_IMPORT_BYTES);
    assert!(sheet.rows.len() <= MAX_IMPORT_ROWS);
    let names: BTreeSet<&str> = sheet.header.iter().map(String::as_str).collect();
    assert_eq!(names.len(), sheet.header.len(), "column names are unique");
    assert!(
        sheet
            .header
            .iter()
            .all(|name| !name.trim().is_empty() && name.trim() == name)
    );
    assert!(sheet.header_line >= 1);
    let lines = 1
        + data.iter().filter(|byte| **byte == b'\n').count() as u64
        + data
            .windows(2)
            .filter(|pair| pair[0] == b'\r' && pair[1] != b'\n')
            .count() as u64
        + u64::from(data.last() == Some(&b'\r'));
    let mut previous = sheet.header_line;
    for row in &sheet.rows {
        assert!(
            row.line > previous && row.line <= lines,
            "data rows start after the header, keep file order and stay inside the file"
        );
        previous = row.line;
    }
    true
}

pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    [
        "reference,title,amount\r\nA-1,First,12\r\nA-2,\"Quoted, title\",30\r\n",
        "\u{feff}reference,title\nB-1,\"multi\nline\"\nB-2,=SUM(1)\n",
        "title\n",
    ]
    .into_iter()
    .map(|seed| ("fly_import_csv", seed.as_bytes().to_vec()))
    .collect()
}
