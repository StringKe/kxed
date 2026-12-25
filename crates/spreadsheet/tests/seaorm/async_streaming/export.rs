use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient};
use kxed_spreadsheet::{
    AsyncExportRequest, AsyncSpreadsheetRunner, CellValue, ColumnSpec, CursorPage, ExportOptions,
    ExportSheet, SpreadsheetConfig, SpreadsheetError, StreamingExport, TabularFormat,
    TabularReadOptions, TabularReader, TabularSchema,
};

const XLSX_EXPORT_ROWS: usize = 2_400;

fn export_schema() -> TabularSchema {
    TabularSchema::new("Orders")
        .column(ColumnSpec::new("id", "ID"))
        .column(ColumnSpec::new("code", "Code"))
        .column(ColumnSpec::new("note", "Note"))
}

fn synthetic_order(index: usize) -> (i64, String, String) {
    let hash_a = (index as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let hash_b = hash_a.rotate_left(23) ^ 0x9e37_79b9_7f4a_7c15;
    let note = if index == 0 {
        "=SUM(A1:A2),\"quoted\"\nline2".to_owned()
    } else {
        format!("NOTE-{:016x}-{:016x}", hash_a, hash_b)
    };
    (
        index as i64,
        format!("ORD-{index:05}-{:012x}", hash_a),
        note,
    )
}

#[tokio::test]
async fn async_csv_export_streams_to_object_store_and_matches_to_bytes() {
    let store = ObjectStoreClient::memory();
    let runner = AsyncSpreadsheetRunner::new(store.clone(), SpreadsheetConfig::default());
    let schema = export_schema();
    let total_rows = 60_usize;
    let options = ExportOptions::default()
        .with_format(TabularFormat::Csv)
        .with_filename("orders.csv")
        .with_page_size(15)
        .with_max_rows(100);

    let (expected_bytes, expected_count) = StreamingExport::to_bytes(
        options.clone(),
        schema.clone(),
        None,
        move |cursor, limit| async move {
            let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
            if start >= total_rows {
                return Ok(CursorPage::default());
            }
            let end = (start + limit).min(total_rows);
            let items: Vec<_> = (start..end).map(synthetic_order).collect();
            let next_cursor = (end < total_rows).then(|| end.to_string());
            Ok(CursorPage { items, next_cursor })
        },
        |(id, code, note)| {
            vec![
                CellValue::Integer(*id),
                CellValue::Text(code.clone()),
                CellValue::Text(note.clone()),
            ]
        },
    )
    .await
    .unwrap();
    assert_eq!(expected_count, total_rows as u64);

    let req = AsyncExportRequest {
        job_id: "csv-exp-1".to_owned(),
        filename: "orders.csv".to_owned(),
        format: TabularFormat::Csv,
        output_key: "exports/csv-exp-1/orders.csv".to_owned(),
        tenant: Some("acme".to_owned()),
        actor_id: Some("alice".to_owned()),
    };
    let outcome = runner
        .execute_export(
            &req,
            options,
            schema.clone(),
            None,
            move |cursor, limit| async move {
                let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
                if start >= total_rows {
                    return Ok(CursorPage::default());
                }
                let end = (start + limit).min(total_rows);
                let items: Vec<_> = (start..end).map(synthetic_order).collect();
                let next_cursor = (end < total_rows).then(|| end.to_string());
                Ok(CursorPage { items, next_cursor })
            },
            |(id, code, note)| {
                vec![
                    CellValue::Integer(*id),
                    CellValue::Text(code.clone()),
                    CellValue::Text(note.clone()),
                ]
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome.row_count, total_rows as u64);
    assert_eq!(outcome.byte_len, expected_bytes.len());

    let saved = store
        .get(&ObjectPath::from(req.output_key.as_str()))
        .await
        .unwrap();
    assert_eq!(saved.as_ref(), expected_bytes.as_slice());

    let limited_req = AsyncExportRequest {
        job_id: "csv-exp-limit".to_owned(),
        filename: "orders.csv".to_owned(),
        format: TabularFormat::Csv,
        output_key: "exports/csv-exp-limit/orders.csv".to_owned(),
        tenant: None,
        actor_id: None,
    };
    let err = runner
        .execute_export(
            &limited_req,
            ExportOptions::default()
                .with_format(TabularFormat::Csv)
                .with_page_size(6)
                .with_max_rows(10),
            schema,
            None,
            |cursor, limit| async move {
                let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
                let end = (start + limit).min(20);
                let items: Vec<_> = (start..end).map(synthetic_order).collect();
                let next_cursor = (end < 20).then(|| end.to_string());
                Ok(CursorPage { items, next_cursor })
            },
            |(id, code, note)| {
                vec![
                    CellValue::Integer(*id),
                    CellValue::Text(code.clone()),
                    CellValue::Text(note.clone()),
                ]
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        SpreadsheetError::ExportLimitExceeded { max_rows: 10 }
    ));
    assert!(
        !store
            .exists(&ObjectPath::from(limited_req.output_key.as_str()))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn async_xlsx_export_streams_tempfile_chunks_and_aborts_on_error() {
    let store = ObjectStoreClient::memory();
    let runner = AsyncSpreadsheetRunner::new(store.clone(), SpreadsheetConfig::default());
    let schema = export_schema();
    let summary = ExportSheet::new(
        TabularSchema::new("Summary")
            .column(ColumnSpec::new("metric", "Metric"))
            .column(ColumnSpec::new("value", "Value")),
        vec![vec![
            CellValue::Text("Rows".to_owned()),
            CellValue::Integer(XLSX_EXPORT_ROWS as i64),
        ]],
    );
    let req = AsyncExportRequest {
        job_id: "xlsx-exp-1".to_owned(),
        filename: "orders.xlsx".to_owned(),
        format: TabularFormat::Xlsx,
        output_key: "exports/xlsx-exp-1/orders.xlsx".to_owned(),
        tenant: Some("acme".to_owned()),
        actor_id: Some("bob".to_owned()),
    };
    let outcome = runner
        .execute_export(
            &req,
            ExportOptions::default()
                .with_format(TabularFormat::Xlsx)
                .with_page_size(400)
                .with_max_rows(XLSX_EXPORT_ROWS as u64)
                .with_leading_sheet(summary),
            schema.clone(),
            None,
            |cursor, limit| async move {
                let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
                if start >= XLSX_EXPORT_ROWS {
                    return Ok(CursorPage::default());
                }
                let end = (start + limit).min(XLSX_EXPORT_ROWS);
                let items: Vec<_> = (start..end).map(synthetic_order).collect();
                let next_cursor = (end < XLSX_EXPORT_ROWS).then(|| end.to_string());
                Ok(CursorPage { items, next_cursor })
            },
            |(id, code, note)| {
                vec![
                    CellValue::Integer(*id),
                    CellValue::Text(code.clone()),
                    CellValue::Text(note.clone()),
                ]
            },
        )
        .await
        .unwrap();

    let saved = store
        .get(&ObjectPath::from(req.output_key.as_str()))
        .await
        .unwrap();
    assert_eq!(outcome.row_count, XLSX_EXPORT_ROWS as u64);
    assert_eq!(outcome.byte_len, saved.len());
    assert!(
        saved.len() > 64 * 1024,
        "expected multi-chunk XLSX > 64 KiB, got {} bytes",
        saved.len()
    );

    let read_options = TabularReadOptions::default()
        .with_max_bytes(8 * 1024 * 1024)
        .with_max_rows(XLSX_EXPORT_ROWS + 10);
    let sheets =
        TabularReader::list_sheets(Some("orders.xlsx"), &saved, read_options.clone()).unwrap();
    assert_eq!(sheets, vec!["Summary", "Orders"]);
    let orders =
        TabularReader::read_sheet_by_name(Some("orders.xlsx"), &saved, "Orders", read_options)
            .unwrap();
    assert_eq!(orders.rows.len(), XLSX_EXPORT_ROWS);
    assert_eq!(orders.rows[0].cells[0], CellValue::Integer(0));
    assert_eq!(
        orders.rows[XLSX_EXPORT_ROWS - 1].cells[0],
        CellValue::Integer((XLSX_EXPORT_ROWS - 1) as i64)
    );

    let fail_req = AsyncExportRequest {
        job_id: "xlsx-exp-fail".to_owned(),
        filename: "orders.xlsx".to_owned(),
        format: TabularFormat::Xlsx,
        output_key: "exports/xlsx-exp-fail/orders.xlsx".to_owned(),
        tenant: None,
        actor_id: None,
    };
    let err = runner
        .execute_export(
            &fail_req,
            ExportOptions::default()
                .with_format(TabularFormat::Xlsx)
                .with_max_rows(5),
            schema,
            None,
            |_, _| async {
                Ok(CursorPage {
                    items: (0..6).map(synthetic_order).collect(),
                    next_cursor: None,
                })
            },
            |(id, code, note)| {
                vec![
                    CellValue::Integer(*id),
                    CellValue::Text(code.clone()),
                    CellValue::Text(note.clone()),
                ]
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        SpreadsheetError::ExportLimitExceeded { max_rows: 5 }
    ));
    assert!(
        !store
            .exists(&ObjectPath::from(fail_req.output_key.as_str()))
            .await
            .unwrap()
    );
}
