use axum::http::header;
use http_body_util::BodyExt;
use kxed_plugins::spreadsheet::{
    CellValue, ColumnSpec, CursorPage, ExportAuditEvent, ExportOptions, StreamingExport,
    TabularFormat, TabularReadOptions, TabularReader, TabularSchema,
};
use std::sync::{Arc, Mutex};

const CHUNK_LIMIT: usize = 64 * 1024;
const LARGE_ROW_COUNT: usize = 2_400;

fn payload_schema() -> TabularSchema {
    TabularSchema::new("LargeExport")
        .column(ColumnSpec::new("id", "ID"))
        .column(ColumnSpec::new("code", "Code"))
        .column(ColumnSpec::new("digest", "Digest"))
}

fn synthetic_row(index: usize) -> (i64, String, String) {
    let hash_a = (index as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let hash_b = hash_a.rotate_left(27) ^ 0x9e37_79b9_7f4a_7c15;
    (
        index as i64,
        format!("SKU-{index:05}-{:016x}", hash_a),
        format!("SIG-{:016x}-{:016x}", hash_b, hash_a ^ hash_b),
    )
}

#[tokio::test]
async fn sync_xlsx_response_streams_multiple_async_chunks() {
    let schema = payload_schema();
    let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
    let capture = audits.clone();

    let response = StreamingExport::response(
        ExportOptions::default()
            .with_format(TabularFormat::Xlsx)
            .with_filename("large.xlsx")
            .with_page_size(400)
            .with_max_rows(LARGE_ROW_COUNT as u64),
        schema,
        None,
        |cursor, limit| async move {
            let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
            if start >= LARGE_ROW_COUNT {
                return Ok(CursorPage::default());
            }
            let end = (start + limit).min(LARGE_ROW_COUNT);
            let items: Vec<_> = (start..end).map(synthetic_row).collect();
            let next_cursor = (end < LARGE_ROW_COUNT).then(|| end.to_string());
            Ok(CursorPage { items, next_cursor })
        },
        |(id, code, digest)| {
            vec![
                CellValue::Integer(*id),
                CellValue::Text(code.clone()),
                CellValue::Text(digest.clone()),
            ]
        },
        move |event| capture.lock().unwrap().push(event),
    )
    .await
    .unwrap();

    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        TabularFormat::Xlsx.content_type()
    );

    let mut body = response.into_body();
    let mut chunk_count = 0_usize;
    let mut collected = Vec::new();
    while let Some(frame) = body.frame().await {
        let data = frame.unwrap().into_data().unwrap();
        assert!(!data.is_empty());
        assert!(data.len() <= CHUNK_LIMIT);
        chunk_count += 1;
        collected.extend_from_slice(&data);
    }
    assert!(
        chunk_count >= 2,
        "expected multiple 64 KiB chunks, got {chunk_count} (total {} bytes)",
        collected.len()
    );

    let parsed = TabularReader::read_bytes(
        Some("large.xlsx"),
        &collected,
        TabularReadOptions::default()
            .with_max_bytes(8 * 1024 * 1024)
            .with_max_rows(LARGE_ROW_COUNT + 10),
    )
    .unwrap();
    assert_eq!(parsed.headers, vec!["ID", "Code", "Digest"]);
    assert_eq!(parsed.rows.len(), LARGE_ROW_COUNT);
    assert_eq!(parsed.rows[0].cells[0], CellValue::Integer(0));
    assert_eq!(
        parsed.rows[LARGE_ROW_COUNT - 1].cells[0],
        CellValue::Integer((LARGE_ROW_COUNT - 1) as i64)
    );

    let recorded = audits.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert!(recorded[0].succeeded);
    assert_eq!(recorded[0].row_count, LARGE_ROW_COUNT as u64);
}

#[tokio::test]
async fn sync_xlsx_response_supports_early_drop_after_first_chunk() {
    let schema = payload_schema();
    let response = StreamingExport::response(
        ExportOptions::default()
            .with_format(TabularFormat::Xlsx)
            .with_filename("early-drop.xlsx")
            .with_page_size(500)
            .with_max_rows(LARGE_ROW_COUNT as u64),
        schema,
        None,
        |cursor, limit| async move {
            let start = cursor.and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
            if start >= LARGE_ROW_COUNT {
                return Ok(CursorPage::default());
            }
            let end = (start + limit).min(LARGE_ROW_COUNT);
            let items: Vec<_> = (start..end).map(synthetic_row).collect();
            let next_cursor = (end < LARGE_ROW_COUNT).then(|| end.to_string());
            Ok(CursorPage { items, next_cursor })
        },
        |(id, code, digest)| {
            vec![
                CellValue::Integer(*id),
                CellValue::Text(code.clone()),
                CellValue::Text(digest.clone()),
            ]
        },
        |_| {},
    )
    .await
    .unwrap();

    assert_eq!(
        response.headers().get(header::CONTENT_DISPOSITION).unwrap(),
        "attachment; filename=\"early-drop.xlsx\""
    );
    let mut body = response.into_body();
    let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert!(!first.is_empty());
    assert!(first.len() <= CHUNK_LIMIT);
    drop(body);
}
