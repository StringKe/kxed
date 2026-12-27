use super::{BatchApplyOutcome, ImportOptions, ReceiptColumns, run_import};
use crate::{
    CellValue, ColumnSpec, FieldIssue, MappedRow, SpreadsheetError, TabularFormat,
    TabularReadOptions, TabularReader, TabularSchema, TabularWriteOptions, TabularWriter,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

type ItemValues = [String; 4];

fn map_required(row: &MappedRow<'_>) -> Result<ItemValues, Vec<FieldIssue>> {
    Ok([
        row.required_text("sku").map_err(|e| vec![e])?,
        row.text("alt").unwrap_or_default(),
        row.text("line").unwrap_or_default(),
        row.text("reason").unwrap_or_default(),
    ])
}

fn map_optional(row: &MappedRow<'_>) -> Result<ItemValues, Vec<FieldIssue>> {
    Ok([
        row.text("sku").unwrap_or_default(),
        row.text("alt").unwrap_or_default(),
        row.text("line").unwrap_or_default(),
        row.text("reason").unwrap_or_default(),
    ])
}

fn encode_single_row(format: TabularFormat, headers: &[&str], cells: Vec<CellValue>) -> Vec<u8> {
    let mut raw = TabularSchema::new("Input");
    for (idx, header) in headers.iter().enumerate() {
        raw = raw.column(ColumnSpec::new(format!("c{idx}"), *header));
    }
    let mut writer = TabularWriter::new(format, &raw, TabularWriteOptions::default()).unwrap();
    writer.write_row(&cells).unwrap();
    writer.finish_bytes().unwrap()
}

fn rewrite_receipt_cell(
    format: TabularFormat,
    receipt_bytes: &[u8],
    target_header: &str,
    new_value: &str,
) -> Vec<u8> {
    let name = format!("receipt.{}", format.extension());
    let sheet =
        TabularReader::read_bytes(Some(&name), receipt_bytes, TabularReadOptions::default())
            .unwrap();
    let target_idx = sheet
        .headers
        .iter()
        .position(|h| h == target_header)
        .expect("target header present in receipt");
    let mut raw = TabularSchema::new("Retry");
    for (idx, header) in sheet.headers.iter().enumerate() {
        raw = raw.column(ColumnSpec::new(format!("c{idx}"), header.clone()));
    }
    let mut writer = TabularWriter::new(format, &raw, TabularWriteOptions::default()).unwrap();
    for row in &sheet.rows {
        let mut cells: Vec<CellValue> = row
            .to_text_cells()
            .into_iter()
            .map(|text| {
                if text.is_empty() {
                    CellValue::Empty
                } else {
                    CellValue::Text(text)
                }
            })
            .collect();
        if cells.len() <= target_idx {
            cells.resize(target_idx + 1, CellValue::Empty);
        }
        cells[target_idx] = CellValue::Text(new_value.to_owned());
        writer.write_row(&cells).unwrap();
    }
    writer.finish_bytes().unwrap()
}

fn formats() -> Vec<TabularFormat> {
    #[cfg(feature = "xlsx")]
    {
        vec![TabularFormat::Csv, TabularFormat::Xlsx]
    }
    #[cfg(not(feature = "xlsx"))]
    {
        vec![TabularFormat::Csv]
    }
}

#[tokio::test]
async fn header_resolution_matches_priority_and_rejects_ambiguous_independent_of_order() {
    for format in formats() {
        for reverse in [false, true] {
            for (case, header, expect_sku) in [
                ("normal", "sku", Some("sku")),
                ("key_over_alias", "sku", Some("sku")),
                ("norm_key_over_fullwidth_alias", "ＳＫＵ", Some("sku")),
                ("key_over_fullwidth_alias", "sku", Some("sku")),
                ("dup_alias", "编号", None),
                ("dup_title", "编号", None),
                ("title_vs_alias", "编号", None),
                ("fullwidth_alias_conflict", "ＳＫＵ", None),
            ] {
                let mut a = ColumnSpec::new("sku", "商品编号");
                let mut b = ColumnSpec::new("alt", "备用编号");
                match case {
                    "key_over_alias" => {
                        b = b.alias("sku");
                    }
                    "norm_key_over_fullwidth_alias" | "key_over_fullwidth_alias" => {
                        b = b.alias("ＳＫＵ");
                    }
                    "dup_alias" => {
                        a = a.alias("编号");
                        b = b.alias("编号");
                    }
                    "dup_title" => {
                        a = ColumnSpec::new("sku", "编号");
                        b = ColumnSpec::new("alt", "编号");
                    }
                    "title_vs_alias" => {
                        a = ColumnSpec::new("sku", "编号");
                        b = b.alias("编号");
                    }
                    "fullwidth_alias_conflict" => {
                        a = ColumnSpec::new("primary", "主编号").alias("sku");
                        b = ColumnSpec::new("alt", "备用编号").alias("ＳＫＵ");
                    }
                    _ => {}
                }
                let mut cols = vec![a, b];
                if reverse {
                    cols.reverse();
                }
                let schema = TabularSchema::new("Items").columns(cols);
                let bytes = encode_single_row(
                    format,
                    &[header, "Memo"],
                    vec![
                        CellValue::Text("P42".to_owned()),
                        CellValue::Text("ok".to_owned()),
                    ],
                );
                let filename = format!("{case}.{ext}", ext = format.extension());
                let calls = Arc::new(AtomicUsize::new(0));
                let calls_ref = calls.clone();
                let mut written = Vec::<ItemValues>::new();
                let result = run_import(
                    Some(&filename),
                    &bytes,
                    &schema,
                    &ImportOptions::default(),
                    &map_optional,
                    |batch| {
                        calls_ref.fetch_add(1, Ordering::SeqCst);
                        let count = batch.len();
                        for row in batch {
                            written.push(row.value);
                        }
                        async move {
                            Ok(BatchApplyOutcome {
                                succeeded: count,
                                errors: Vec::new(),
                            })
                        }
                    },
                )
                .await;
                match expect_sku {
                    Some(_) => {
                        let report = result.unwrap_or_else(|e| {
                            panic!("{case} reverse={reverse} fmt={format:?} failed: {e}")
                        });
                        assert!(report.is_clean(), "{case} reverse={reverse} fmt={format:?}");
                        assert_eq!(written.len(), 1);
                        assert_eq!(written[0][0], "P42");
                        assert_eq!(written[0][1], "");
                    }
                    None => {
                        let err = result.expect_err(&format!(
                            "{case} reverse={reverse} fmt={format:?} must fail"
                        ));
                        assert!(
                            matches!(err, SpreadsheetError::InvalidInput(_)),
                            "unexpected error: {err:?}"
                        );
                        assert!(
                            err.to_string().contains(header),
                            "error `{err}` must name header `{header}`"
                        );
                        assert_eq!(
                            calls.load(Ordering::SeqCst),
                            0,
                            "ambiguous header must reject before any write"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn same_field_redundant_aliases_and_case_distinct_keys() {
    let self_alias = TabularSchema::new("SelfAlias")
        .column(
            ColumnSpec::new("sku", "sku")
                .alias("sku")
                .alias("SKU")
                .alias("ＳＫＵ"),
        )
        .column(ColumnSpec::new("alt", "备用编号"));
    for header in ["sku", "SKU", "ＳＫＵ", "sku *"] {
        let resolved = self_alias.resolve_headers(&[header.to_owned()]).unwrap();
        assert_eq!(resolved.key_indices.get("sku"), Some(&0));
    }

    for reverse in [false, true] {
        let mut cols = vec![
            ColumnSpec::new("sku", "小写编号"),
            ColumnSpec::new("SKU", "大写编号"),
        ];
        if reverse {
            cols.reverse();
        }
        let schema = TabularSchema::new("CaseKeys").columns(cols);
        assert_eq!(
            schema
                .resolve_headers(&["sku".to_owned()])
                .unwrap()
                .key_indices
                .get("sku"),
            Some(&0)
        );
        assert_eq!(
            schema
                .resolve_headers(&["SKU".to_owned()])
                .unwrap()
                .key_indices
                .get("SKU"),
            Some(&0)
        );
        let err = schema.resolve_headers(&["Sku".to_owned()]).unwrap_err();
        assert!(err.to_string().contains("Sku"));
        let err_fw = schema.resolve_headers(&["Ｓｋｕ".to_owned()]).unwrap_err();
        assert!(err_fw.to_string().contains("Ｓｋｕ"));
    }
}

#[tokio::test]
async fn receipt_reupload_never_pollutes_business_columns_and_preserves_existing_values() {
    for format in formats() {
        for case in ["safe", "missing", "present"] {
            let mut schema = TabularSchema::new("Items")
                .column(ColumnSpec::new("sku", "商品编号"))
                .column(ColumnSpec::new("alt", "备用编号"));
            if matches!(case, "missing" | "present") {
                schema = schema
                    .column(ColumnSpec::new("line", "行号"))
                    .column(ColumnSpec::new("reason", "错误原因"));
            }
            let (headers, cells): (Vec<&str>, Vec<CellValue>) = if case == "present" {
                (
                    vec!["sku", "Memo", "行号"],
                    vec![
                        CellValue::Empty,
                        CellValue::Text("ok".to_owned()),
                        CellValue::Integer(88),
                    ],
                )
            } else {
                (
                    vec!["sku", "Memo"],
                    vec![CellValue::Empty, CellValue::Text("ok".to_owned())],
                )
            };
            let first_bytes = encode_single_row(format, &headers, cells);
            let filename = format!("{case}.{ext}", ext = format.extension());

            let first = run_import(
                Some(&filename),
                &first_bytes,
                &schema,
                &ImportOptions::default(),
                &map_required,
                |_| async { Ok(BatchApplyOutcome::default()) },
            )
            .await
            .unwrap();
            assert_eq!(first.failed_rows, 1);

            let receipt_bytes = first.render_error_receipt(format).unwrap();
            let parsed_receipt = TabularReader::read_bytes(
                Some(&filename),
                &receipt_bytes,
                TabularReadOptions::default(),
            )
            .unwrap();
            let defaults = ReceiptColumns::default();
            assert_eq!(parsed_receipt.headers[0], defaults.line_header);
            assert_eq!(parsed_receipt.headers[1], defaults.error_header);

            // Re-upload unfixed receipt -> still fails, and 2nd receipt must NOT duplicate receipt columns.
            let second_fail = run_import(
                Some(&filename),
                &receipt_bytes,
                &schema,
                &ImportOptions::default(),
                &map_required,
                |_| async { Ok(BatchApplyOutcome::default()) },
            )
            .await
            .unwrap();
            assert_eq!(second_fail.failed_rows, 1);
            let second_receipt = second_fail.render_error_receipt(format).unwrap();
            let parsed_second = TabularReader::read_bytes(
                Some(&filename),
                &second_receipt,
                TabularReadOptions::default(),
            )
            .unwrap();
            assert_eq!(parsed_second.headers, parsed_receipt.headers);

            // Fix sku in the 2nd receipt and re-upload -> succeeds without polluting line/reason.
            let fixed_bytes = rewrite_receipt_cell(format, &second_receipt, "sku", "P42");
            let mut written = Vec::<ItemValues>::new();
            let retry = run_import(
                Some(&filename),
                &fixed_bytes,
                &schema,
                &ImportOptions::default(),
                &map_required,
                |batch| {
                    let count = batch.len();
                    for row in batch {
                        written.push(row.value);
                    }
                    async move {
                        Ok(BatchApplyOutcome {
                            succeeded: count,
                            errors: Vec::new(),
                        })
                    }
                },
            )
            .await
            .unwrap();
            assert!(retry.is_clean(), "{case} fmt={format:?} retry failed");
            assert_eq!(written.len(), 1);
            assert_eq!(written[0][0], "P42");
            assert_eq!(written[0][1], "");
            if case == "present" {
                assert_eq!(written[0][2], "88");
            } else {
                assert_eq!(written[0][2], "");
            }
            assert_eq!(written[0][3], "");
        }
    }
}

#[tokio::test]
async fn english_and_custom_receipt_columns_avoid_duplicates_and_ignore_reserved_prefix() {
    let schema = TabularSchema::new("Items")
        .column(ColumnSpec::new("sku", "SKU"))
        .column(ColumnSpec::new("line", "Row"))
        .column(ColumnSpec::new("reason", "Error"))
        .column(ColumnSpec::new(
            ReceiptColumns::default().line_header,
            "ReservedAttempt",
        ));

    for format in formats() {
        let filename = format!("en.{ext}", ext = format.extension());
        let first_bytes = encode_single_row(
            format,
            &["sku", "Row"],
            vec![CellValue::Empty, CellValue::Integer(99)],
        );
        let first = run_import(
            Some(&filename),
            &first_bytes,
            &schema,
            &ImportOptions::default(),
            &map_required,
            |_| async { Ok(BatchApplyOutcome::default()) },
        )
        .await
        .unwrap();
        let receipt = first
            .render_error_receipt_with(format, &ReceiptColumns::english())
            .unwrap();
        let fixed = rewrite_receipt_cell(format, &receipt, "sku", "SKU-9");
        let mut written = Vec::<ItemValues>::new();
        let retry = run_import(
            Some(&filename),
            &fixed,
            &schema,
            &ImportOptions::default(),
            &map_required,
            |batch| {
                let count = batch.len();
                for row in batch {
                    written.push(row.value);
                }
                async move {
                    Ok(BatchApplyOutcome {
                        succeeded: count,
                        errors: Vec::new(),
                    })
                }
            },
        )
        .await
        .unwrap();
        assert!(retry.is_clean());
        assert_eq!(written, vec![["SKU-9", "", "99", ""]]);

        // Custom receipt columns matching an existing header in the file must not duplicate it or clobber its value.
        let custom = ReceiptColumns {
            line_header: "Row".to_owned(),
            error_header: "CustomErr".to_owned(),
            sheet_name: "Errs".to_owned(),
            sanitize_formulas: true,
        };
        let custom_receipt = first.render_error_receipt_with(format, &custom).unwrap();
        let parsed = TabularReader::read_bytes(
            Some(&filename),
            &custom_receipt,
            TabularReadOptions::default(),
        )
        .unwrap();
        assert_eq!(parsed.headers, vec!["CustomErr", "sku", "Row"]);
        assert_eq!(parsed.rows[0].to_text_cells()[2], "99");
    }
}
