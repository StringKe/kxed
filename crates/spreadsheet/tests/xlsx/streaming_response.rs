use http_body_util::BodyExt;
use kxed_core::http::header;
use kxed_spreadsheet::{
    CellValue, ColumnSpec, CursorPage, ExportAuditEvent, ExportOptions, ExportSheet,
    StreamingExport, TabularFormat, TabularReadOptions, TabularReader, TabularSchema,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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

#[tokio::test(flavor = "current_thread")]
async fn xlsx_export_offloads_pages_and_finish_without_starving_current_thread_worker() {
    let schema = payload_schema();
    let leading = ExportSheet::new(
        TabularSchema::new("Overview").column(ColumnSpec::new("k", "Key")),
        vec![vec![CellValue::Text("lead".to_owned())]],
    );
    let trailing = ExportSheet::new(
        TabularSchema::new("Notes").column(ColumnSpec::new("n", "Note")),
        vec![vec![CellValue::Text("tail".to_owned())]],
    );

    let done = Arc::new(AtomicBool::new(false));
    let ticks = Arc::new(AtomicUsize::new(0));
    let done_bg = done.clone();
    let ticks_bg = ticks.clone();
    let heartbeat = tokio::spawn(async move {
        while !done_bg.load(Ordering::Relaxed) {
            ticks_bg.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
        }
    });

    let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
    let capture = audits.clone();
    let response = StreamingExport::response(
        ExportOptions::default()
            .with_format(TabularFormat::Xlsx)
            .with_filename("offloaded.xlsx")
            .with_page_size(200)
            .with_leading_sheet(leading)
            .with_trailing_sheet(trailing),
        schema,
        None,
        |cursor, _| async move {
            match cursor.as_deref() {
                None => Ok(CursorPage {
                    items: (0..200).map(synthetic_row).collect(),
                    next_cursor: Some("empty".to_owned()),
                }),
                Some("empty") => Ok(CursorPage {
                    items: Vec::new(),
                    next_cursor: Some("tail".to_owned()),
                }),
                Some("tail") => Ok(CursorPage {
                    items: (200..400).map(synthetic_row).collect(),
                    next_cursor: None,
                }),
                other => panic!("unexpected cursor: {other:?}"),
            }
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

    done.store(true, Ordering::Relaxed);
    heartbeat.await.unwrap();
    assert!(
        ticks.load(Ordering::Relaxed) >= 4,
        "expected concurrent async task to make progress during blocking xlsx offload"
    );

    let mut body = response.into_body();
    let mut bytes = Vec::new();
    while let Some(frame) = body.frame().await {
        bytes.extend_from_slice(&frame.unwrap().into_data().unwrap());
    }
    let sheets = TabularReader::list_sheets(
        Some("offloaded.xlsx"),
        &bytes,
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(sheets, vec!["Overview", "LargeExport", "Notes"]);
    let data = TabularReader::read_sheet_by_name(
        Some("offloaded.xlsx"),
        &bytes,
        "LargeExport",
        TabularReadOptions::default(),
    )
    .unwrap();
    assert_eq!(data.rows.len(), 400);
    let recorded = audits.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert!(recorded[0].succeeded);
    assert_eq!(recorded[0].row_count, 400);
}
