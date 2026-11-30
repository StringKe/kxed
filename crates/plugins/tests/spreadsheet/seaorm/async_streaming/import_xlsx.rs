use super::{item_schema, map_item};
use bytes::Bytes;
use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient};
use kxed_plugins::spreadsheet::{
    AsyncImportRequest, AsyncSpreadsheetRunner, BatchApplyOutcome, CellValue, ImportMode,
    ImportOptions, SpreadsheetConfig, SpreadsheetError, SpreadsheetJobProgress, TabularFormat,
    TabularReadOptions, TabularReader, TabularWriteOptions, TabularWriter,
};
use std::sync::{Arc, Mutex};

fn forged_zip_bomb(declared_uncompressed: u32, declared_compressed: u32) -> Vec<u8> {
    let name = b"xl/worksheets/sheet1.xml";
    let payload = vec![0_u8; declared_compressed as usize];
    let mut buf = Vec::new();
    buf.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&8_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&declared_compressed.to_le_bytes());
    buf.extend_from_slice(&declared_uncompressed.to_le_bytes());
    buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(name);
    buf.extend_from_slice(&payload);

    let cd_offset = buf.len() as u32;
    buf.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&20_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&8_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&declared_compressed.to_le_bytes());
    buf.extend_from_slice(&declared_uncompressed.to_le_bytes());
    buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(&0_u32.to_le_bytes());
    buf.extend_from_slice(name);
    let cd_size = (buf.len() as u32) - cd_offset;

    buf.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes());
    buf
}

#[tokio::test]
async fn async_xlsx_import_streams_to_tempfile_and_guards_size_and_zip_bomb() {
    let store = ObjectStoreClient::memory();
    let runner = AsyncSpreadsheetRunner::new(store.clone(), SpreadsheetConfig::default());
    let schema = item_schema();

    let mut writer =
        TabularWriter::new(TabularFormat::Xlsx, &schema, TabularWriteOptions::default()).unwrap();
    for index in 1..=5 {
        writer
            .write_row(&[
                CellValue::Text(format!("X-{index}")),
                CellValue::Text(format!("Title {index}")),
            ])
            .unwrap();
    }
    writer
        .write_row(&[CellValue::Text("X-BAD".to_owned()), CellValue::Empty])
        .unwrap();
    let xlsx_bytes = writer.finish_bytes().unwrap();

    let path = runner
        .stage_source_file(
            "imports",
            "xlsx-1",
            "items.xlsx",
            Bytes::from(xlsx_bytes.clone()),
        )
        .await
        .unwrap();
    let req = AsyncImportRequest {
        job_id: "xlsx-1".to_owned(),
        source_key: path.to_string(),
        filename: "items.xlsx".to_owned(),
        format: TabularFormat::Xlsx,
        mode: ImportMode::PartialCommit,
        receipt_prefix: "receipts".to_owned(),
        tenant: None,
        actor_id: None,
    };

    let snapshots = Arc::new(Mutex::new(Vec::<SpreadsheetJobProgress>::new()));
    let capture = snapshots.clone();
    let outcome = runner
        .execute_import(
            &req,
            &schema,
            &ImportOptions::default()
                .with_mode(ImportMode::PartialCommit)
                .with_batch_size(2),
            &map_item,
            |chunk| async move {
                Ok(BatchApplyOutcome {
                    succeeded: chunk.len(),
                    errors: Vec::new(),
                })
            },
            move |progress| capture.lock().unwrap().push(progress),
        )
        .await
        .unwrap();
    assert_eq!(outcome.total_rows, 6);
    assert_eq!(outcome.succeeded_rows, 5);
    assert_eq!(outcome.failed_rows, 1);
    assert!(snapshots.lock().unwrap().len() >= 2);
    let receipt_key = outcome.receipt_key.as_ref().unwrap();
    let receipt = store
        .get(&ObjectPath::from(receipt_key.as_str()))
        .await
        .unwrap();
    let parsed_receipt =
        TabularReader::read_bytes(Some("errors.xlsx"), &receipt, TabularReadOptions::default())
            .unwrap();
    assert_eq!(parsed_receipt.rows.len(), 1);
    assert_eq!(parsed_receipt.rows[0].to_text_cells()[2], "X-BAD");

    let byte_limit = runner
        .execute_import(
            &req,
            &schema,
            &ImportOptions::default().with_max_bytes(xlsx_bytes.len() - 1),
            &map_item,
            |_| async { Ok(BatchApplyOutcome::default()) },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(
        byte_limit,
        SpreadsheetError::SyncLimitExceeded { .. }
    ));

    let row_limit = runner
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
        row_limit,
        SpreadsheetError::TooManyRows { max: 2 }
    ));

    let spoofed_req = AsyncImportRequest {
        job_id: "spoof-1".to_owned(),
        source_key: path.to_string(),
        filename: "disguised.csv".to_owned(),
        format: TabularFormat::Csv,
        mode: ImportMode::PartialCommit,
        receipt_prefix: "receipts".to_owned(),
        tenant: None,
        actor_id: None,
    };
    let spoofed = runner
        .execute_import(
            &spoofed_req,
            &schema,
            &ImportOptions::default(),
            &map_item,
            |_| async { Ok(BatchApplyOutcome::default()) },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(
        spoofed,
        SpreadsheetError::FormatMismatch {
            expected: TabularFormat::Csv,
            detected: Some(TabularFormat::Xlsx),
        }
    ));

    let bomb_path = runner
        .stage_source_file(
            "imports",
            "bomb-1",
            "bomb.xlsx",
            Bytes::from(forged_zip_bomb(80 * 1024 * 1024, 256)),
        )
        .await
        .unwrap();
    let bomb_req = AsyncImportRequest {
        job_id: "bomb-1".to_owned(),
        source_key: bomb_path.to_string(),
        filename: "bomb.xlsx".to_owned(),
        format: TabularFormat::Xlsx,
        mode: ImportMode::PartialCommit,
        receipt_prefix: "receipts".to_owned(),
        tenant: None,
        actor_id: None,
    };
    let bomb_err = runner
        .execute_import(
            &bomb_req,
            &schema,
            &ImportOptions::default(),
            &map_item,
            |_| async { Ok(BatchApplyOutcome::default()) },
            |_| {},
        )
        .await
        .unwrap_err();
    assert!(matches!(bomb_err, SpreadsheetError::ZipBomb { .. }));
}
