use super::*;
use crate::{LiveError, UploadHandler, UploadedFile};

fn credentials(name: &str) -> UploadCredentials {
    UploadCredentials {
        page: "owned-elsewhere".to_string(),
        connection: "connection".to_string(),
        csrf: "csrf".to_string(),
        revision: 0,
        field: "field:file".to_string(),
        name: name.to_string(),
        content_type: "text/plain".to_string(),
    }
}

#[test]
fn upload_reservations_share_one_process_byte_budget() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_upload_bytes: 8192,
        max_in_flight_upload_bytes: 12288,
        ..LivecellLimits::default()
    })
    .unwrap();
    let first = runtime.upload_reserve(8192).unwrap();
    assert_eq!(
        runtime.upload_reserve(8192).unwrap_err(),
        RuntimeError::Busy {
            resource: "upload byte budget"
        }
    );
    let second = runtime.upload_reserve(4096).unwrap();
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 12288);
    assert_eq!(runtime.metrics_snapshot().upload_budget_reject_total, 1);
    drop(first);
    let third = runtime.upload_reserve(8192).unwrap();
    drop((second, third));
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 0);
}

/// 申报 0 字节的上传同样占预算与在途名额：否则在途条数只剩宿主 task 名额约束。
#[test]
fn empty_uploads_are_charged_a_fixed_overhead_and_an_in_flight_slot() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_upload_bytes: 8192,
        max_in_flight_upload_bytes: 12288,
        max_in_flight_uploads: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    let first = runtime.upload_reserve(0).unwrap();
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 4096);
    let second = runtime.upload_reserve(0).unwrap();
    assert_eq!(
        runtime.upload_reserve(0).unwrap_err(),
        RuntimeError::Busy {
            resource: "upload byte budget"
        }
    );
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 8192);
    drop(first);
    let third = runtime.upload_reserve(1).unwrap();
    drop((second, third));
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 0);
    assert_eq!(runtime.metrics_snapshot().upload_budget_reject_total, 1);
}

/// 小于固定开销的 `max_upload_bytes` 仍能放行一次满额上传。
#[test]
fn the_fixed_overhead_never_exceeds_one_full_upload() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_upload_bytes: 4,
        max_in_flight_upload_bytes: 4,
        ..LivecellLimits::default()
    })
    .unwrap();
    let only = runtime.upload_reserve(0).unwrap();
    assert_eq!(runtime.metrics_snapshot().upload_in_flight_bytes, 4);
    drop(only);
}

#[test]
fn the_in_flight_budget_must_admit_one_full_upload() {
    let error = LivecellRuntime::with_limits(LivecellLimits {
        max_upload_bytes: 8,
        max_in_flight_upload_bytes: 7,
        ..LivecellLimits::default()
    })
    .err()
    .expect("a budget below one upload is rejected");
    assert!(error.contains("max_in_flight_upload_bytes"), "{error}");
}

#[tokio::test]
async fn handler_and_discard_outcomes_are_counted() {
    let runtime = LivecellRuntime::default();
    runtime.set_upload_handler(
        UploadHandler::new(|request| async move {
            match request.name.as_str() {
                "broken.txt" => Err(LiveError::internal("disk full")),
                "busy.txt" => Err(LiveError::unavailable("writer slots full")),
                "offline.txt" => Err(LiveError::unavailable("bucket offline")),
                "nameless.txt" => Ok(UploadedFile {
                    token: "stored/nameless".to_string(),
                    name: String::new(),
                    content_type: request.content_type,
                    size: 1,
                }),
                _ => Ok(UploadedFile {
                    token: format!("stored/{}", request.name),
                    name: request.name,
                    content_type: request.content_type,
                    size: 1,
                }),
            }
        })
        .on_discard(|_file, _viewer| async { Err(LiveError::unavailable("bucket offline")) }),
    );
    let viewer = Viewer::anonymous();
    for name in ["ok.txt", "broken.txt", "nameless.txt"] {
        let _ = runtime
            .upload_via_handler(credentials(name), b"a".to_vec(), &viewer)
            .await;
    }
    // 暂时不可用回可重试的 Busy，不计入 failed，告警与失败告警分开。
    for name in ["busy.txt", "offline.txt"] {
        let error = runtime
            .upload_via_handler(credentials(name), b"a".to_vec(), &viewer)
            .await
            .unwrap_err();
        assert_eq!(
            error,
            RuntimeError::Busy {
                resource: "upload storage"
            }
        );
    }
    let stats = runtime.metrics_snapshot();
    assert_eq!(
        (
            stats.upload_handler_ok,
            stats.upload_handler_failed,
            stats.upload_handler_invalid,
            stats.upload_handler_unavailable
        ),
        (1, 1, 1, 2)
    );
    assert_eq!(
        (stats.upload_discard_ok, stats.upload_discard_failed),
        (0, 1)
    );

    runtime.record_upload_cleanup_fallback();
    assert_eq!(runtime.metrics_snapshot().upload_cleanup_fallback_total, 1);
}
