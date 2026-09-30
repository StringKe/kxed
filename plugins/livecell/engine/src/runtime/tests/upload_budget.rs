use super::*;
use crate::{UploadHandler, UploadedFile};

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
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        max_upload_bytes: 4,
        max_inflight_upload_bytes: 6,
        ..LivecellLimits::default()
    })
    .unwrap();
    let first = runtime.upload_reserve(4).unwrap();
    assert_eq!(
        runtime.upload_reserve(4).unwrap_err(),
        RuntimeError::Busy {
            resource: "upload byte budget"
        }
    );
    let second = runtime.upload_reserve(2).unwrap();
    assert_eq!(runtime.stats().upload_inflight_bytes, 6);
    assert_eq!(runtime.stats().upload_budget_rejected, 1);
    drop(first);
    let third = runtime.upload_reserve(4).unwrap();
    drop((second, third));
    assert_eq!(runtime.stats().upload_inflight_bytes, 0);
}

#[test]
fn the_inflight_budget_must_admit_one_full_upload() {
    let error = LivecellRuntime::try_new(LivecellLimits {
        max_upload_bytes: 8,
        max_inflight_upload_bytes: 7,
        ..LivecellLimits::default()
    })
    .err()
    .expect("a budget below one upload is rejected");
    assert!(error.contains("max_inflight_upload_bytes"), "{error}");
}

#[tokio::test]
async fn handler_and_discard_outcomes_are_counted() {
    let runtime = LivecellRuntime::default();
    runtime.upload_handler(
        UploadHandler::new(|request| async move {
            match request.name.as_str() {
                "broken.txt" => Err("disk full".to_string()),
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
        .on_discard(|_file, _viewer| async { Err("bucket offline".to_string()) }),
    );
    let viewer = Viewer::anonymous();
    for name in ["ok.txt", "broken.txt", "nameless.txt"] {
        let _ = runtime
            .upload_via_handler(credentials(name), b"a".to_vec(), &viewer)
            .await;
    }
    let stats = runtime.stats();
    assert_eq!(
        (
            stats.upload_handler_ok,
            stats.upload_handler_failed,
            stats.upload_handler_invalid
        ),
        (1, 1, 1)
    );
    assert_eq!(
        (stats.upload_discard_ok, stats.upload_discard_failed),
        (0, 1)
    );

    runtime.record_upload_cleanup_fallback();
    assert_eq!(runtime.stats().upload_cleanup_fallback, 1);
}
