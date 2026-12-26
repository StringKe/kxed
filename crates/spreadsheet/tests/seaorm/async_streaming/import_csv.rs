use super::{item_schema, map_item};
use bytes::Bytes;
use kxed_core::http::StatusCode;
use kxed_plugins::object_store::ObjectStoreClient;
use kxed_spreadsheet::{
    AsyncImportRequest, AsyncSpreadsheetRunner, BatchApplyOutcome, ImportMode, ImportOptions,
    SpreadsheetConfig, SpreadsheetError, SpreadsheetJobProgress, TabularFormat,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn async_csv_import_streams_chunks_and_enforces_limits() {
    let store = ObjectStoreClient::memory();
    let runner = AsyncSpreadsheetRunner::new(store, SpreadsheetConfig::default());
    let schema = item_schema();

    let csv_body =
        "\u{feff}Code,Title\nI-1,\"First\nLine\"\nI-2,Second\nI-3,\nI-4,Fourth\nI-5,Fifth\n";
    let path = runner
        .stage_source_file("imports", "csv-1", "items.csv", Bytes::from(csv_body))
        .await
        .unwrap();
    let req = AsyncImportRequest {
        job_id: "csv-1".to_owned(),
        source_key: path.to_string(),
        filename: "items.csv".to_owned(),
        format: TabularFormat::Csv,
        mode: ImportMode::PartialCommit,
        receipt_prefix: "receipts".to_owned(),
        tenant: None,
        actor_id: None,
    };

    let snapshots = Arc::new(Mutex::new(Vec::<SpreadsheetJobProgress>::new()));
    let capture = snapshots.clone();
    let imported = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let sink = imported.clone();
    let outcome = runner
        .execute_import(
            &req,
            &schema,
            &ImportOptions::default()
                .with_mode(ImportMode::PartialCommit)
                .with_batch_size(2),
            &map_item,
            move |chunk| {
                let sink = sink.clone();
                async move {
                    let count = chunk.len();
                    let mut guard = sink.lock().unwrap();
                    for row in chunk {
                        guard.push(row.value);
                    }
                    Ok(BatchApplyOutcome {
                        succeeded: count,
                        errors: Vec::new(),
                    })
                }
            },
            move |progress| capture.lock().unwrap().push(progress),
        )
        .await
        .unwrap();
    assert_eq!(outcome.total_rows, 5);
    assert_eq!(outcome.succeeded_rows, 4);
    assert_eq!(outcome.failed_rows, 1);
    assert!(!outcome.rolled_back);
    assert_eq!(imported.lock().unwrap()[0].1, "First\nLine");
    assert!(snapshots.lock().unwrap().len() >= 2);
    assert_eq!(
        snapshots.lock().unwrap().last().copied(),
        Some(SpreadsheetJobProgress {
            processed_rows: 5,
            succeeded_rows: 4,
            failed_rows: 1,
        })
    );

    let mut req_all = req.clone();
    req_all.mode = ImportMode::AllOrNothing;
    let batch_calls = Arc::new(AtomicUsize::new(0));
    let calls = batch_calls.clone();
    let rolled = runner
        .execute_import(
            &req_all,
            &schema,
            &ImportOptions::default(),
            &map_item,
            move |chunk| {
                calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    Ok(BatchApplyOutcome {
                        succeeded: chunk.len(),
                        errors: Vec::new(),
                    })
                }
            },
            |_| {},
        )
        .await
        .unwrap();
    assert!(rolled.rolled_back);
    assert_eq!(rolled.succeeded_rows, 0);
    assert_eq!(rolled.failed_rows, 1);
    assert_eq!(batch_calls.load(Ordering::SeqCst), 0);

    let too_big = runner
        .execute_import(
            &req,
            &schema,
            &ImportOptions::default().with_max_bytes(16),
            &map_item,
            |_| async { Ok(BatchApplyOutcome::default()) },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(
        too_big,
        SpreadsheetError::SyncLimitExceeded { max_bytes: 16, .. }
    ));
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let too_many_rows = runner
        .execute_import(
            &req,
            &schema,
            &ImportOptions::default().with_max_rows(2),
            &map_item,
            |_| async { Ok(BatchApplyOutcome::default()) },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(
        too_many_rows,
        SpreadsheetError::TooManyRows { max: 2 }
    ));
}

#[tokio::test]
async fn async_import_obeys_request_mode_over_options_mode() {
    let store = ObjectStoreClient::memory();
    let runner = AsyncSpreadsheetRunner::new(store, SpreadsheetConfig::default());
    let schema = item_schema();

    let csv_body =
        "\u{feff}Code,Title\nI-1,\"First\nLine\"\nI-2,Second\nI-3,\nI-4,Fourth\nI-5,Fifth\n";
    let path = runner
        .stage_source_file("imports", "csv-mode", "items.csv", Bytes::from(csv_body))
        .await
        .unwrap();

    // 任务声明 AllOrNothing，即便 options 保持默认 PartialCommit 也必须整批回滚且回调收到 0 行。
    let req_all = AsyncImportRequest {
        job_id: "csv-mode-all".to_owned(),
        source_key: path.to_string(),
        filename: "items.csv".to_owned(),
        format: TabularFormat::Csv,
        mode: ImportMode::AllOrNothing,
        receipt_prefix: "receipts".to_owned(),
        tenant: None,
        actor_id: None,
    };
    let rows_seen = Arc::new(AtomicUsize::new(0));
    let counter = rows_seen.clone();
    let outcome = runner
        .execute_import(
            &req_all,
            &schema,
            &ImportOptions::default(),
            &map_item,
            move |chunk| {
                counter.fetch_add(chunk.len(), Ordering::SeqCst);
                async move {
                    Ok(BatchApplyOutcome {
                        succeeded: chunk.len(),
                        errors: Vec::new(),
                    })
                }
            },
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(rows_seen.load(Ordering::SeqCst), 0);
    assert_eq!(outcome.succeeded_rows, 0);
    assert_eq!(outcome.failed_rows, 1);
    assert!(outcome.rolled_back);

    // 反向校验：任务声明 PartialCommit，即便 options 设为 AllOrNothing 也必须按任务声明分批提交。
    let mut req_partial = req_all;
    req_partial.job_id = "csv-mode-partial".to_owned();
    req_partial.mode = ImportMode::PartialCommit;
    let partial_rows = Arc::new(AtomicUsize::new(0));
    let counter = partial_rows.clone();
    let outcome = runner
        .execute_import(
            &req_partial,
            &schema,
            &ImportOptions::default().with_mode(ImportMode::AllOrNothing),
            &map_item,
            move |chunk| {
                counter.fetch_add(chunk.len(), Ordering::SeqCst);
                async move {
                    Ok(BatchApplyOutcome {
                        succeeded: chunk.len(),
                        errors: Vec::new(),
                    })
                }
            },
            |_| {},
        )
        .await
        .unwrap();
    assert_eq!(partial_rows.load(Ordering::SeqCst), 4);
    assert_eq!(outcome.succeeded_rows, 4);
    assert_eq!(outcome.failed_rows, 1);
    assert!(!outcome.rolled_back);
}
