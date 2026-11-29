use axum::http::header;
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigSection;
use kxed_plugins::spreadsheet::{
    classify_transfer_size, CellValue, ColumnSpec, CursorPage, ExportAuditEvent, ExportOptions,
    SpreadsheetConfig, SpreadsheetError, SpreadsheetPlugin, StreamingExport, TabularFormat,
    TransferDispatchMode,
};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn streaming_csv_export_paginates_by_cursor_enforces_limit_and_fires_audit() {
    let schema = kxed_plugins::spreadsheet::TabularSchema::new("Metrics")
        .column(ColumnSpec::new("id", "ID"))
        .column(ColumnSpec::new("name", "Name"));
    let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
    let audit_capture = audits.clone();
    let options = ExportOptions::default()
        .with_format(TabularFormat::Csv)
        .with_filename("metrics.csv")
        .with_page_size(2)
        .with_max_rows(10);
    let response = StreamingExport::response(
        options,
        schema.clone(),
        None,
        |cursor, limit| async move {
            let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
            let all = vec![(1, "Alpha"), (2, "=Beta"), (3, "Gamma")];
            let slice: Vec<(usize, &'static str)> =
                all.into_iter().skip(start).take(limit).collect();
            let next = (start + slice.len() < 3).then(|| (start + slice.len()).to_string());
            Ok(CursorPage {
                items: slice,
                next_cursor: next,
            })
        },
        |(id, name)| {
            vec![
                CellValue::Integer(*id as i64),
                CellValue::Text((*name).to_owned()),
            ]
        },
        move |event| audit_capture.lock().unwrap().push(event),
    )
    .await
    .unwrap();
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/csv; charset=utf-8"
    );
    assert_eq!(
        response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"metrics.csv\""
    );
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(
        text,
        "\u{feff}ID,Name\r\n1,Alpha\r\n2,'=Beta\r\n3,Gamma\r\n"
    );
    {
        let recorded = audits.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].succeeded);
        assert_eq!(recorded[0].row_count, 3);
    }

    let limited = StreamingExport::to_bytes(
        ExportOptions::default()
            .with_format(TabularFormat::Csv)
            .with_max_rows(1),
        schema,
        None,
        |_, _| async {
            Ok(CursorPage {
                items: vec![(1, "A"), (2, "B")],
                next_cursor: None,
            })
        },
        |(id, name)| vec![CellValue::Integer(*id), CellValue::Text((*name).to_owned())],
    )
    .await
    .unwrap_err();
    assert!(matches!(
        limited,
        SpreadsheetError::ExportLimitExceeded { max_rows: 1 }
    ));
}

#[tokio::test]
async fn spreadsheet_config_validates_defaults_and_plugin_injects_state() {
    let config: SpreadsheetConfig = serde_json::from_value(SpreadsheetConfig::defaults()).unwrap();
    assert!(config.validate().is_ok());
    assert_eq!(
        classify_transfer_size(1024, Some(500), &config),
        TransferDispatchMode::Sync
    );
    assert_eq!(
        classify_transfer_size(config.max_sync_bytes + 1, Some(10), &config),
        TransferDispatchMode::Async
    );
    assert_eq!(
        classify_transfer_size(1024, Some(config.max_sync_rows + 1), &config),
        TransferDispatchMode::Async
    );

    let mut running = PluginHarness::new()
        .plugin(SpreadsheetPlugin::new())
        .boot()
        .await
        .unwrap();
    let state = running.require_state::<SpreadsheetConfig>().unwrap();
    assert_eq!(state.max_columns, 256);
    assert_eq!(state.max_decompressed_bytes, 64 * 1024 * 1024);
    running.shutdown().await.unwrap();
}
