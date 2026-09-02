use super::tests::Counter;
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
    let runtime = LivewireRuntime::default();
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
    let runtime = LivewireRuntime::try_new(LivewireLimits {
        max_upload_bytes: 2,
        ..LivewireLimits::default()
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
