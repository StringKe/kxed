use super::{CursorPage, ExportAuditEvent, ExportOptions, StreamingExport};
use crate::{CellValue, ColumnSpec, SpreadsheetError, TabularFormat, TabularReader, TabularSchema};
use http_body_util::BodyExt;
use std::sync::{Arc, Mutex};

fn data_schema() -> TabularSchema {
    TabularSchema::new("Data").column(ColumnSpec::new("id", "ID"))
}

fn large_text(id: i64) -> String {
    (0..3000)
        .map(|j| {
            format!(
                "{:08x}",
                ((j + id * 3000) as u32).wrapping_mul(2_654_435_761)
            )
        })
        .collect()
}

#[tokio::test]
async fn export_continues_across_empty_pages_and_stops_on_stalled_cursor() {
    let formats: &[TabularFormat] = {
        #[cfg(feature = "xlsx")]
        {
            &[TabularFormat::Csv, TabularFormat::Xlsx]
        }
        #[cfg(not(feature = "xlsx"))]
        {
            &[TabularFormat::Csv]
        }
    };

    for &format in formats {
        for (case, expected_ids) in [
            ("full", vec![1_i64, 2, 3]),
            ("first", vec![2, 3]),
            ("middle", vec![1, 3]),
            ("last", vec![1, 2]),
        ] {
            let options = ExportOptions::default()
                .with_format(format)
                .with_filename(format!("{case}.{}", format.extension()))
                .with_page_size(1);

            let (bytes, count) = StreamingExport::to_bytes(
                options.clone(),
                data_schema(),
                None,
                move |cursor, _| async move {
                    let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                    let skip = matches!((case, i), ("first", 1) | ("middle", 2) | ("last", 3));
                    Ok(CursorPage {
                        items: if skip { vec![] } else { vec![i] },
                        next_cursor: (i < 3).then(|| (i + 1).to_string()),
                    })
                },
                |id| vec![CellValue::Integer(*id)],
            )
            .await
            .unwrap();
            assert_eq!(count, expected_ids.len() as u64, "{format:?} {case} bytes");
            let parsed =
                TabularReader::read_bytes(Some(&options.filename), &bytes, Default::default())
                    .unwrap();
            let got: Vec<i64> = parsed
                .rows
                .iter()
                .map(|r| r.cells[0].to_plain_text().parse::<i64>().unwrap())
                .collect();
            assert_eq!(got, expected_ids, "{format:?} {case} bytes rows");

            let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
            let capture = audits.clone();
            let response = StreamingExport::response(
                options.clone(),
                data_schema(),
                None,
                move |cursor, _| async move {
                    let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                    let skip = matches!((case, i), ("first", 1) | ("middle", 2) | ("last", 3));
                    Ok(CursorPage {
                        items: if skip { vec![] } else { vec![i] },
                        next_cursor: (i < 3).then(|| (i + 1).to_string()),
                    })
                },
                |id| vec![CellValue::Integer(*id)],
                move |event| capture.lock().unwrap().push(event),
            )
            .await
            .unwrap();
            let mut body = response.into_body();
            let mut body_bytes = Vec::new();
            while let Some(frame) = body.frame().await {
                let data = frame.unwrap().into_data().unwrap();
                body_bytes.extend_from_slice(&data);
            }
            drop(body);
            let parsed_http =
                TabularReader::read_bytes(Some(&options.filename), &body_bytes, Default::default())
                    .unwrap();
            let got_http: Vec<i64> = parsed_http
                .rows
                .iter()
                .map(|r| r.cells[0].to_plain_text().parse::<i64>().unwrap())
                .collect();
            assert_eq!(got_http, expected_ids, "{format:?} {case} http rows");
            let recorded = audits.lock().unwrap();
            assert_eq!(recorded.len(), 1, "{format:?} {case} audit count");
            assert!(recorded[0].succeeded, "{format:?} {case} audit ok");
            assert_eq!(
                recorded[0].row_count,
                expected_ids.len() as u64,
                "{format:?} {case} audit rows"
            );
        }

        // 游标不前进（原地踏步）
        let err = StreamingExport::to_bytes(
            ExportOptions::default()
                .with_format(format)
                .with_filename(format!("stalled.{}", format.extension()))
                .with_page_size(1),
            data_schema(),
            Some("c1".to_owned()),
            |cursor, _| async move {
                Ok(CursorPage {
                    items: Vec::<i64>::new(),
                    next_cursor: cursor,
                })
            },
            |id| vec![CellValue::Integer(*id)],
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, SpreadsheetError::InvalidInput(_)),
            "{format:?} stalled cursor must fail, got {err:?}"
        );

        // 游标成环（a -> b -> a）在 HTTP 响应中必须报错且审计为失败
        let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
        let capture = audits.clone();
        let res = StreamingExport::response(
            ExportOptions::default()
                .with_format(format)
                .with_filename(format!("cycle.{}", format.extension()))
                .with_page_size(1),
            data_schema(),
            None,
            |cursor, _| async move {
                match cursor.as_deref() {
                    None => Ok(CursorPage {
                        items: vec![1_i64],
                        next_cursor: Some("a".to_owned()),
                    }),
                    Some("a") => Ok(CursorPage {
                        items: vec![],
                        next_cursor: Some("b".to_owned()),
                    }),
                    Some("b") => Ok(CursorPage {
                        items: vec![],
                        next_cursor: Some("a".to_owned()),
                    }),
                    other => panic!("unexpected cursor {other:?}"),
                }
            },
            |id| vec![CellValue::Integer(*id)],
            move |event| capture.lock().unwrap().push(event),
        )
        .await;
        match res {
            Err(err) => {
                assert!(matches!(err, SpreadsheetError::InvalidInput(_)));
            }
            Ok(response) => {
                let mut body = response.into_body();
                let mut saw_err = false;
                while let Some(frame) = body.frame().await {
                    if frame.is_err() {
                        saw_err = true;
                        break;
                    }
                }
                drop(body);
                assert!(saw_err, "{format:?} cycle cursor stream must return error");
            }
        }
        let recorded = audits.lock().unwrap();
        assert_eq!(recorded.len(), 1, "{format:?} cycle audit count");
        assert!(!recorded[0].succeeded, "{format:?} cycle audit must fail");
    }
}

#[tokio::test]
async fn export_audit_fires_once_on_completion_drop_or_fetch_error() {
    let formats: &[TabularFormat] = {
        #[cfg(feature = "xlsx")]
        {
            &[TabularFormat::Csv, TabularFormat::Xlsx]
        }
        #[cfg(not(feature = "xlsx"))]
        {
            &[TabularFormat::Csv]
        }
    };

    for &format in formats {
        // 1. 首次取页出错 -> 记一次失败
        let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
        let capture = audits.clone();
        let err = StreamingExport::response(
            ExportOptions::default()
                .with_format(format)
                .with_filename(format!("err1.{}", format.extension()))
                .with_page_size(1),
            data_schema(),
            None,
            |_, _| async { Err(SpreadsheetError::InvalidInput("source".into())) },
            |id: &i64| vec![CellValue::Integer(*id)],
            move |event| capture.lock().unwrap().push(event),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, SpreadsheetError::InvalidInput(_)));
        {
            let recorded = audits.lock().unwrap();
            assert_eq!(recorded.len(), 1, "{format:?} error1 audit count");
            assert!(!recorded[0].succeeded, "{format:?} error1 audit failed");
        }

        // 2. 第二页出错 -> 记一次失败
        let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
        let capture = audits.clone();
        let res = StreamingExport::response(
            ExportOptions::default()
                .with_format(format)
                .with_filename(format!("err2.{}", format.extension()))
                .with_page_size(1),
            data_schema(),
            None,
            |cursor, _| async move {
                let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                if i == 2 {
                    return Err(SpreadsheetError::InvalidInput("page2".into()));
                }
                Ok(CursorPage {
                    items: vec![i],
                    next_cursor: Some("2".to_owned()),
                })
            },
            |id| vec![CellValue::Integer(*id)],
            move |event| capture.lock().unwrap().push(event),
        )
        .await;
        match res {
            Err(_) => {}
            Ok(response) => {
                let mut body = response.into_body();
                let mut saw_err = false;
                while let Some(frame) = body.frame().await {
                    if frame.is_err() {
                        saw_err = true;
                        break;
                    }
                }
                drop(body);
                assert!(saw_err, "{format:?} error2 must surface stream error");
            }
        }
        {
            let recorded = audits.lock().unwrap();
            assert_eq!(recorded.len(), 1, "{format:?} error2 audit count");
            assert!(!recorded[0].succeeded, "{format:?} error2 audit failed");
        }

        // 3. 创建响应后不读就释放 -> 创建后 0 条，释放后 1 条失败
        let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
        let capture = audits.clone();
        let response = StreamingExport::response(
            ExportOptions::default()
                .with_format(format)
                .with_filename(format!("drop.{}", format.extension()))
                .with_page_size(1),
            data_schema(),
            None,
            |cursor, _| async move {
                let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                Ok(CursorPage {
                    items: vec![i],
                    next_cursor: (i < 3).then(|| (i + 1).to_string()),
                })
            },
            |id| vec![CellValue::Integer(*id)],
            move |event| capture.lock().unwrap().push(event),
        )
        .await
        .unwrap();
        assert!(
            audits.lock().unwrap().is_empty(),
            "{format:?} must not emit audit before body is read"
        );
        drop(response);
        {
            let recorded = audits.lock().unwrap();
            assert_eq!(recorded.len(), 1, "{format:?} drop audit count");
            assert!(!recorded[0].succeeded, "{format:?} drop audit failed");
        }

        // 4. 仅读第一块就释放 -> 释放后 1 条失败；完整读完 -> 1 条成功
        for read_all in [false, true] {
            let audits = Arc::new(Mutex::new(Vec::<ExportAuditEvent>::new()));
            let capture = audits.clone();
            let response = StreamingExport::response(
                ExportOptions::default()
                    .with_format(format)
                    .with_filename(format!("multi-{read_all}.{}", format.extension()))
                    .with_page_size(1),
                data_schema(),
                None,
                |cursor, _| async move {
                    let i = cursor.map(|c| c.parse::<i64>().unwrap()).unwrap_or(1);
                    Ok(CursorPage {
                        items: vec![i],
                        next_cursor: (i < 9).then(|| (i + 1).to_string()),
                    })
                },
                |id| vec![CellValue::Text(large_text(*id))],
                move |event| capture.lock().unwrap().push(event),
            )
            .await
            .unwrap();
            assert!(audits.lock().unwrap().is_empty());
            let mut body = response.into_body();
            let mut frames = 0_usize;
            while let Some(frame) = body.frame().await {
                let data = frame.unwrap().into_data().unwrap();
                assert!(!data.is_empty());
                frames += 1;
                if !read_all {
                    break;
                }
            }
            drop(body);
            assert!(frames >= 1);
            if read_all {
                assert!(
                    frames >= 2,
                    "{format:?} large payload should be multi-chunk"
                );
            }
            let recorded = audits.lock().unwrap();
            assert_eq!(
                recorded.len(),
                1,
                "{format:?} read_all={read_all} audit count"
            );
            assert_eq!(
                recorded[0].succeeded, read_all,
                "{format:?} read_all={read_all} audit succeeded"
            );
            if read_all {
                assert_eq!(recorded[0].row_count, 9);
            }
        }
    }
}
