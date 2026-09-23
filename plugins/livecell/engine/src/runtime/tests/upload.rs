use super::support::Counter;
use super::*;
use crate::{UploadHandler, UploadedFile};
use std::sync::atomic::AtomicBool;

fn credentials(mounted: &MountedPage) -> UploadCredentials {
    UploadCredentials {
        page: mounted.page.clone(),
        connection: mounted.connection.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        field: "field:avatar".to_string(),
        name: "头像.png".to_string(),
        content_type: "image/png".to_string(),
    }
}

#[tokio::test]
async fn upload_authenticates_page_and_delegates_storage() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    runtime.upload_handler(UploadHandler::new(|request| async move {
        assert_eq!(request.field, "field:avatar");
        assert_eq!(request.name, "头像.png");
        assert_eq!(request.bytes, b"png");
        assert_eq!(request.viewer.subject(), Some("alice"));
        Ok(UploadedFile {
            token: "stored/avatar".to_string(),
            name: request.name,
            content_type: request.content_type,
            size: request.bytes.len() as u64,
        })
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let uploaded = runtime
        .upload(credentials(&mounted), b"png".to_vec(), &viewer)
        .await
        .unwrap();
    assert_eq!(uploaded.token, "stored/avatar");
    assert_eq!(uploaded.size, 3);

    let mut stale = credentials(&mounted);
    stale.revision = 1;
    assert_eq!(
        runtime.upload(stale, Vec::new(), &viewer).await,
        Err(RuntimeError::Revision {
            expected: 0,
            actual: 1
        })
    );
}

#[tokio::test]
async fn upload_rejects_unconfigured_storage_and_oversized_bodies() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        max_upload_bytes: 2,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"abc".to_vec(), &viewer)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit: 2
        })
    );
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"a".to_vec(), &viewer)
            .await,
        Err(RuntimeError::UploadUnavailable)
    );
}

#[tokio::test]
async fn upload_after_the_handler_wrote_bytes_reports_a_race_not_a_missing_page() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let racer = runtime.clone();
    runtime.upload_handler(UploadHandler::new(move |request| {
        let racer = racer.clone();
        let page = request.page.clone();
        async move {
            // handler 运行期间 page 被回收：字节已写出，副作用已发生。
            let _ = racer.drop_page(&page).await;
            Ok(UploadedFile {
                token: "stored/avatar".to_string(),
                name: request.name,
                content_type: request.content_type,
                size: request.bytes.len() as u64,
            })
        }
    }));
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload(credentials(&mounted), b"png".to_vec(), &viewer)
            .await,
        Err(RuntimeError::UploadRaced)
    );
}

#[tokio::test]
async fn upload_authorize_and_commit_round_trip_through_the_pending_ticket_table() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let ticket = runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    let uploaded = UploadedFile {
        token: "stored/avatar".to_string(),
        name: "头像.png".to_string(),
        content_type: "image/png".to_string(),
        size: 3,
    };
    runtime
        .upload_commit(ticket, &uploaded, &viewer)
        .await
        .unwrap();
    // 票据一次性：重放或未知票据都是 PageNotFound，供宿主走重挂路径。
    assert_eq!(
        runtime.upload_commit(ticket, &uploaded, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
    assert_eq!(
        runtime.upload_commit(42, &uploaded, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
    // viewer 与 session 归属不一致时 authorize 拒绝。
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &Viewer::authenticated("mallory"), 3)
            .await,
        Err(RuntimeError::Unauthorized)
    );
}

#[tokio::test]
async fn upload_authorize_refuses_new_tickets_when_the_pending_table_is_full() {
    let runtime = LivecellRuntime::try_new(LivecellLimits {
        max_pending_uploads: 1,
        ..LivecellLimits::default()
    })
    .unwrap();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &viewer, 3)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "pending uploads",
            limit: 1
        })
    );
}

#[tokio::test]
async fn upload_via_handler_runs_storage_without_a_local_page() {
    let runtime = LivecellRuntime::default();
    runtime.upload_handler(UploadHandler::new(|request| async move {
        assert_eq!(request.field, "field:avatar");
        assert_eq!(request.viewer.subject(), Some("alice"));
        Ok(UploadedFile {
            token: "shared/object".to_string(),
            name: request.name,
            content_type: request.content_type,
            size: request.bytes.len() as u64,
        })
    }));
    let viewer = Viewer::authenticated("alice");
    let credentials = UploadCredentials {
        page: "tagged-token-owned-elsewhere".to_string(),
        connection: "conn".to_string(),
        csrf: "csrf".to_string(),
        revision: 3,
        field: "field:avatar".to_string(),
        name: "avatar.png".to_string(),
        content_type: "image/png".to_string(),
    };
    let uploaded = runtime
        .upload_via_handler(credentials, b"png".to_vec(), &viewer)
        .await
        .unwrap();
    assert_eq!(uploaded.token, "shared/object");
    assert_eq!(uploaded.size, 3);
}

#[tokio::test]
async fn upload_via_handler_requires_a_handler_and_respects_the_byte_limit() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::authenticated("alice");
    let credentials = UploadCredentials {
        page: "p".to_string(),
        connection: "c".to_string(),
        csrf: "s".to_string(),
        revision: 0,
        field: "field:a".to_string(),
        name: "a.bin".to_string(),
        content_type: "application/octet-stream".to_string(),
    };
    assert_eq!(
        runtime
            .upload_via_handler(credentials.clone(), Vec::new(), &viewer)
            .await,
        Err(RuntimeError::UploadUnavailable)
    );
    runtime.upload_handler(UploadHandler::new(|_request| async move {
        Ok(UploadedFile {
            token: "t".to_string(),
            name: "n".to_string(),
            content_type: "text/plain".to_string(),
            size: 0,
        })
    }));
    let limit = runtime.config().max_upload_bytes;
    assert_eq!(
        runtime
            .upload_via_handler(credentials, vec![0u8; limit + 1], &viewer)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit
        })
    );
}

#[tokio::test]
async fn host_limits_replace_the_construction_time_pending_upload_ceiling() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    // 宿主注入前用的是构造期默认 256，两张票都发得出。
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    runtime
        .upload_authorize(&credentials(&mounted), &viewer, 3)
        .await
        .unwrap();
    runtime.host_limits(256 * 1024, 1);
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&mounted), &viewer, 3)
            .await,
        Err(RuntimeError::ResourceLimit {
            resource: "pending uploads",
            limit: 1
        })
    );
}
