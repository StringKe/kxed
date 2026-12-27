use kxed_spreadsheet::{
    BatchApplyOutcome, CellValue, ColumnSpec, ImportOptions, MappedRow, SpreadsheetError,
    TabularFormat, TabularSchema, TabularWriteOptions, TabularWriter, normalize_header_token,
    run_import,
};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "xlsx")]
mod k027_xlsx_dates {
    use super::*;
    use kxed_spreadsheet::TabularReader;
    use time::{Date, Duration, Month};

    const EXCEL_1900_TO_1904_DAYS: i64 = 1462;
    const MAX_1904_SERIAL: i64 = 2_958_465 - EXCEL_1900_TO_1904_DAYS;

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
        let (mut out, mut central) = (Vec::new(), Vec::new());
        let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_le_bytes());
        let push_u32 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_le_bytes());
        for &(name, data) in entries {
            let (offset, len, checksum, name_bytes) = (
                out.len() as u32,
                data.len() as u32,
                crc32(data),
                name.as_bytes(),
            );
            push_u32(&mut out, 0x0403_4b50);
            for v in [20_u16, 0, 0, 0, 0] {
                push_u16(&mut out, v);
            }
            for v in [checksum, len, len] {
                push_u32(&mut out, v);
            }
            push_u16(&mut out, name_bytes.len() as u16);
            push_u16(&mut out, 0);
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            push_u32(&mut central, 0x0201_4b50);
            for v in [20_u16, 20, 0, 0, 0, 0] {
                push_u16(&mut central, v);
            }
            for v in [checksum, len, len] {
                push_u32(&mut central, v);
            }
            for v in [name_bytes.len() as u16, 0, 0, 0, 0] {
                push_u16(&mut central, v);
            }
            push_u32(&mut central, 0);
            push_u32(&mut central, offset);
            central.extend_from_slice(name_bytes);
        }
        let (cd_offset, cd_size, count) =
            (out.len() as u32, central.len() as u32, entries.len() as u16);
        out.extend_from_slice(&central);
        push_u32(&mut out, 0x0605_4b50);
        for v in [0_u16, 0, count, count] {
            push_u16(&mut out, v);
        }
        push_u32(&mut out, cd_size);
        push_u32(&mut out, cd_offset);
        push_u16(&mut out, 0);
        out
    }

    fn build_date_workbook(is_1904: bool, serials: &[i64]) -> Vec<u8> {
        let workbook_pr = if is_1904 {
            r#"<workbookPr date1904="1"/>"#
        } else {
            r#"<workbookPr/>"#
        };
        let workbook_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">{workbook_pr}<sheets><sheet name="Dates" sheetId="1" r:id="rId1"/></sheets></workbook>"#
        );
        let mut sheet_rows =
            String::from(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>Date</t></is></c></row>"#);
        for (idx, serial) in serials.iter().enumerate() {
            let r = idx + 2;
            sheet_rows.push_str(&format!(
                r#"<row r="{r}"><c r="A{r}" s="1"><v>{serial}</v></c></row>"#
            ));
        }
        let sheet_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows}</sheetData></worksheet>"#
        );
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>"#;
        let content_types = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;

        let root_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
        let wb_rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
        build_stored_zip(&[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", workbook_xml.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/styles.xml", styles_xml.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
        ])
    }

    fn read_date_strings(is_1904: bool, serials: &[i64]) -> Vec<String> {
        let bytes = build_date_workbook(is_1904, serials);
        let sheet =
            TabularReader::read_bytes(Some("dates.xlsx"), &bytes, Default::default()).unwrap();
        sheet
            .rows
            .into_iter()
            .map(|row| match row.cells.into_iter().next() {
                Some(CellValue::Date(text)) => text,
                other => panic!("expected CellValue::Date, got {other:?}"),
            })
            .collect()
    }

    fn parse_iso_date(text: &str) -> Date {
        let mut parts = text.split('-');
        let year: i32 = parts.next().unwrap().parse().unwrap();
        let month: u8 = parts.next().unwrap().parse().unwrap();
        let day: u8 = parts.next().unwrap().parse().unwrap();
        Date::from_calendar_date(year, Month::try_from(month).unwrap(), day).unwrap()
    }

    /// 模拟 K-027 修复前旧逻辑：忽略 `date1904="1"`，统一按 1900 制（1899-12-30 起算）解释。
    fn legacy_1900_only_date(serial: i64) -> String {
        let epoch_1900 = Date::from_calendar_date(1899, Month::December, 30).unwrap();
        let d = epoch_1900 + Duration::days(serial);
        format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        #[test]
        fn k027_1900_and_1904_epochs_are_strictly_monotonic_with_constant_1462_day_offset(
            s1 in 61_i64..=(MAX_1904_SERIAL - 10_000),
            delta in 1_i64..=10_000,
        ) {
            let s2 = s1 + delta;
            let d1900 = read_date_strings(false, &[s1, s2, s1 + EXCEL_1900_TO_1904_DAYS]);
            let d1904 = read_date_strings(true, &[s1, s2]);

            let p1900_1 = parse_iso_date(&d1900[0]);
            let p1900_2 = parse_iso_date(&d1900[1]);
            let p1900_shifted = parse_iso_date(&d1900[2]);
            let p1904_1 = parse_iso_date(&d1904[0]);
            let p1904_2 = parse_iso_date(&d1904[1]);

            prop_assert!(p1900_1 < p1900_2);
            prop_assert!(p1904_1 < p1904_2);
            prop_assert_eq!((p1900_2 - p1900_1).whole_days(), delta);
            prop_assert_eq!((p1904_2 - p1904_1).whole_days(), delta);
            prop_assert_eq!((p1904_1 - p1900_1).whole_days(), EXCEL_1900_TO_1904_DAYS);
            prop_assert_eq!((p1904_2 - p1900_2).whole_days(), EXCEL_1900_TO_1904_DAYS);
            prop_assert_eq!(p1904_1, p1900_shifted);
        }

        #[test]
        fn k027_early_1900_range_and_fictional_leap_day_are_monotonic(
            a in 1_i64..=60,
            b in 2_i64..=61,
        ) {
            prop_assume!(a < b);
            let d1900 = read_date_strings(
                false,
                &[a, b, a + EXCEL_1900_TO_1904_DAYS, b + EXCEL_1900_TO_1904_DAYS],
            );
            let d1904 = read_date_strings(true, &[a, b]);

            prop_assert!(d1900[0] < d1900[1]);
            prop_assert!(d1904[0] < d1904[1]);
            if a == 60 {
                prop_assert_eq!(&d1900[0], "1900-02-29");
            }
            if b == 60 {
                prop_assert_eq!(&d1900[1], "1900-02-29");
            }
            prop_assert_eq!(&d1904[0], &d1900[2]);
            prop_assert_eq!(&d1904[1], &d1900[3]);

            let p1904_a = parse_iso_date(&d1904[0]);
            let p1904_b = parse_iso_date(&d1904[1]);
            prop_assert_eq!((p1904_b - p1904_a).whole_days(), b - a);
        }

        #[test]
        fn k027_legacy_1900_only_logic_always_fails_on_1904_workbook(
            serial in 0_i64..=MAX_1904_SERIAL,
        ) {
            let actual_1904 = read_date_strings(true, &[serial]);
            let expected_1904 =
                Date::from_calendar_date(1904, Month::January, 1).unwrap() + Duration::days(serial);
            let actual_date = parse_iso_date(&actual_1904[0]);
            prop_assert_eq!(actual_date, expected_1904);

            let legacy = legacy_1900_only_date(serial);
            prop_assert_ne!(
                actual_1904[0].as_str(),
                legacy.as_str(),
                "1900-only legacy logic must diverge from 1904 workbook on serial {}",
                serial
            );
        }
    }
}

/// 模拟 K-033 修复前旧逻辑：按列声明顺序写入单表，同名标题/别名由后声明者静默覆盖。
fn legacy_last_write_wins_resolve(
    columns: &[ColumnSpec],
    raw_headers: &[String],
) -> Vec<Option<String>> {
    let mut table = BTreeMap::new();
    for column in columns {
        table.insert(normalize_header_token(&column.key), column.key.clone());
        table.insert(normalize_header_token(&column.title), column.key.clone());
        for alias in &column.aliases {
            table.insert(normalize_header_token(alias), column.key.clone());
        }
    }
    raw_headers
        .iter()
        .map(|raw| table.get(&normalize_header_token(raw)).cloned())
        .collect()
}

fn token_strategy() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{1,8}".prop_filter("avoid receipt prefix", |s| {
        !s.starts_with("__kxed_receipt_")
    })
}

fn header_variant(token: &str, variant: u8) -> String {
    match variant % 4 {
        0 => token.to_owned(),
        1 => token.to_uppercase(),
        2 => format!("  {token} * "),
        _ => format!("\u{feff}{token}(必填)"),
    }
}

fn unique_columns_strategy() -> impl Strategy<Value = Vec<ColumnSpec>> {
    (2_usize..=6).prop_flat_map(|count| {
        prop::collection::vec(token_strategy(), count * 3..=count * 3).prop_map(move |pool| {
            let mut used = BTreeSet::new();
            let mut next_tok = |idx: usize, fallback: &str| {
                let candidate = pool
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| fallback.to_owned());
                if used.insert(normalize_header_token(&candidate)) {
                    candidate
                } else {
                    let unique = format!("{fallback}_{idx}");
                    used.insert(normalize_header_token(&unique));
                    unique
                }
            };
            (0..count)
                .map(|i| {
                    let key = next_tok(i * 3, &format!("k{i}"));
                    let title = next_tok(i * 3 + 1, &format!("t{i}"));
                    let alias = next_tok(i * 3 + 2, &format!("a{i}"));
                    ColumnSpec::new(key, title).alias(alias)
                })
                .collect::<Vec<_>>()
        })
    })
}

fn encode_csv_single_row(headers: &[String], values: &[&str]) -> Vec<u8> {
    let mut raw = TabularSchema::new("Raw");
    for (idx, header) in headers.iter().enumerate() {
        raw = raw.column(ColumnSpec::new(format!("c{idx}"), header.clone()));
    }
    let mut writer =
        TabularWriter::new(TabularFormat::Csv, &raw, TabularWriteOptions::default()).unwrap();
    let cells: Vec<CellValue> = values
        .iter()
        .map(|v| CellValue::Text((*v).to_owned()))
        .collect();
    writer.write_row(&cells).unwrap();
    writer.finish_bytes().unwrap()
}

fn permute_columns(cols: &[ColumnSpec], swaps: &[usize]) -> Vec<ColumnSpec> {
    let mut out = cols.to_vec();
    for i in (1..out.len()).rev() {
        let j = swaps[i % swaps.len()] % (i + 1);
        out.swap(i, j);
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn k033_resolve_headers_is_independent_of_column_declaration_order(
        cols in unique_columns_strategy(),
        swaps in prop::collection::vec(any::<usize>(), 6..=6),
        variants in prop::collection::vec(0_u8..12, 6..=6),
    ) {
        let mut raw_headers = Vec::with_capacity(cols.len());
        for (i, col) in cols.iter().enumerate() {
            let pick = variants[i % variants.len()];
            let base = match pick % 3 {
                0 => col.key.as_str(),
                1 => col.title.as_str(),
                _ => col.aliases[0].as_str(),
            };
            raw_headers.push(header_variant(base, pick / 3));
        }

        let permuted = permute_columns(&cols, &swaps);

        let res_orig = TabularSchema::new("Orig")
            .columns(cols)
            .resolve_headers(&raw_headers)
            .unwrap();
        let res_perm = TabularSchema::new("Perm")
            .columns(permuted)
            .resolve_headers(&raw_headers)
            .unwrap();

        prop_assert_eq!(res_orig, res_perm);
    }

    #[test]
    fn k033_shared_title_or_alias_rejected_before_write_while_legacy_depends_on_order(
        mut cols in unique_columns_strategy(),
        shared_raw in token_strategy(),
        conflict_mode in 0_u8..3,
        variant in 0_u8..4,
    ) {
        let shared = format!("shared_dup_{shared_raw}");
        match conflict_mode {
            0 => {
                cols[0].title = shared.clone();
                cols[1].title = shared.clone();
            }
            1 => {
                cols[0].title = shared.clone();
                cols[1].aliases.push(shared.clone());
            }
            _ => {
                cols[0].aliases.push(shared.clone());
                cols[1].aliases.push(shared.clone());
            }
        }

        let mut reversed = cols.clone();
        reversed.reverse();
        let header = header_variant(&shared, variant);
        let raw_headers = vec![header.clone()];

        let err_orig = TabularSchema::new("Orig")
            .columns(cols.clone())
            .resolve_headers(&raw_headers)
            .unwrap_err();
        let err_rev = TabularSchema::new("Rev")
            .columns(reversed.clone())
            .resolve_headers(&raw_headers)
            .unwrap_err();
        prop_assert!(matches!(err_orig, SpreadsheetError::InvalidInput(_)));
        prop_assert!(matches!(err_rev, SpreadsheetError::InvalidInput(_)));

        // 旧逻辑（后写覆盖）在不同声明顺序下静默映射到不同字段，违背顺序无关性。
        let legacy_orig = legacy_last_write_wins_resolve(&cols, &raw_headers);
        let legacy_rev = legacy_last_write_wins_resolve(&reversed, &raw_headers);
        prop_assert_ne!(legacy_orig, legacy_rev);
    }

    #[test]
    fn k034_receipt_prefixed_headers_always_ignored_and_never_mapped(
        cols in unique_columns_strategy(),
        receipt_suffixes in prop::collection::vec("[a-z0-9_()]{1,12}", 1..=4),
        omit_mask in any::<u8>(),
        receipt_variants in prop::collection::vec(0_u8..4, 4..=4),
    ) {
        let mut schema_cols = Vec::with_capacity(cols.len());
        for (idx, mut col) in cols.into_iter().enumerate() {
            if idx == 0 {
                col = col.required();
            }
            schema_cols.push(col);
        }

        let mut unique_receipts = Vec::new();
        let mut seen_receipt_norm = BTreeSet::new();
        for (idx, suffix) in receipt_suffixes.iter().enumerate() {
            let base = format!("__kxed_receipt_{suffix}");
            let norm = normalize_header_token(&base);
            if seen_receipt_norm.insert(norm) {
                unique_receipts.push(header_variant(&base, receipt_variants[idx % 4]));
            }
        }
        prop_assume!(!unique_receipts.is_empty());

        // 刻意给某个业务列加上同名的回执别名，验证仍不得被回执列映射。
        if let Some(last) = schema_cols.last_mut() {
            last.aliases.push(unique_receipts[0].clone());
        }

        let mut raw_headers = Vec::new();
        let mut expected_keys = BTreeSet::new();
        for (idx, col) in schema_cols.iter().enumerate() {
            let keep = idx == 0 || ((omit_mask >> (idx % 8)) & 1 == 1);
            if keep {
                raw_headers.push(col.title.clone());
                expected_keys.insert(col.key.clone());
            }
        }
        let mut receipt_positions = Vec::new();
        for (i, receipt) in unique_receipts.iter().enumerate() {
            let pos = (i * 2).min(raw_headers.len());
            raw_headers.insert(pos, receipt.clone());
            receipt_positions.push((pos, receipt.trim_start_matches('\u{feff}').trim().to_owned()));
        }

        let resolved = TabularSchema::new("ReceiptProp")
            .columns(schema_cols)
            .resolve_headers(&raw_headers)
            .unwrap();

        let actual_keys: BTreeSet<String> = resolved.key_indices.keys().cloned().collect();
        prop_assert_eq!(actual_keys, expected_keys);

        let mapped_indices: BTreeSet<usize> = resolved.key_indices.values().copied().collect();
        for (idx, raw) in raw_headers.iter().enumerate() {
            let trimmed = raw.trim_start_matches('\u{feff}').trim();
            if normalize_header_token(trimmed).starts_with("__kxed_receipt_") {
                prop_assert_eq!(&resolved.mapped[idx], &None);
                prop_assert!(!mapped_indices.contains(&idx));
                prop_assert!(resolved.ignored.iter().any(|ignored| ignored == trimmed));
            }
        }
        prop_assert_eq!(resolved.ignored.len(), receipt_positions.len());
    }
}

#[tokio::test]
async fn k033_ambiguous_header_rejects_in_run_import_before_any_write() {
    let schema = TabularSchema::new("Orders")
        .column(ColumnSpec::new("primary_id", "主编号").alias("编号"))
        .column(ColumnSpec::new("backup_id", "备用编号").alias("编号"));
    let bytes = encode_csv_single_row(&["编号".to_owned()], &["ORD-1"]);
    let write_calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = write_calls.clone();

    let err = run_import(
        Some("orders.csv"),
        &bytes,
        &schema,
        &ImportOptions::default(),
        &|row: &MappedRow<'_>| Ok(row.text("primary_id").unwrap_or_default()),
        |batch| {
            calls_ref.fetch_add(batch.len(), Ordering::SeqCst);
            async { Ok(BatchApplyOutcome::default()) }
        },
    )
    .await
    .unwrap_err();

    assert!(matches!(err, SpreadsheetError::InvalidInput(_)));
    assert_eq!(write_calls.load(Ordering::SeqCst), 0);
}
