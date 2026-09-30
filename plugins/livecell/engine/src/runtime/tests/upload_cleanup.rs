use super::support::Counter;
use super::*;
use crate::{UploadHandler, UploadedFile};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

fn credentials(mounted: &MountedPage) -> UploadCredentials {
    UploadCredentials {
        page: mounted.page.clone(),
        connection: mounted.connection.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        field: "field:avatar".to_string(),
        name: "a.png".to_string(),
        content_type: "image/png".to_string(),
    }
}

fn stored(request: &crate::UploadRequest) -> UploadedFile {
    UploadedFile {
        token: format!("stored/{}", request.page),
        name: request.name.clone(),
        content_type: request.content_type.clone(),
        size: request.bytes.len() as u64,
    }
}

async fn mounted(runtime: &LivecellRuntime, viewer: &Viewer) -> MountedPage {
    runtime
        .page("/upload", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_released_ticket_frees_its_pending_upload_slot() {
    let runtime = LivecellRuntime::default();
    runtime.host_limits(256 * 1024, 1).unwrap();
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;
    let ticket = runtime
        .upload_authorize(&credentials(&page), &viewer, 3)
        .await
        .unwrap();
    runtime.upload_release(ticket);
    let next = runtime
        .upload_authorize(&credentials(&page), &viewer, 3)
        .await
        .expect("released ticket no longer counts against max_pending_uploads");
    let uploaded = UploadedFile {
        token: "stored/a".to_string(),
        name: "a.png".to_string(),
        content_type: "image/png".to_string(),
        size: 3,
    };
    assert_eq!(
        runtime.upload_commit(ticket, &uploaded, &viewer).await,
        Err(RuntimeError::PageNotFound)
    );
    runtime
        .upload_commit(next, &uploaded, &viewer)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_file_written_before_the_page_vanished_is_handed_back_for_deletion() {
    let runtime = LivecellRuntime::default();
    let discarded: Arc<Mutex<Vec<(String, Viewer)>>> = Arc::default();
    let racer = runtime.clone();
    let sink = discarded.clone();
    runtime.upload_handler(
        UploadHandler::new(move |request| {
            let racer = racer.clone();
            async move {
                let _ = racer.drop_page(&request.page).await;
                Ok(stored(&request))
            }
        })
        .on_discard(move |file, viewer| {
            sink.lock().unwrap().push((file.token, viewer));
            async { Ok(()) }
        }),
    );
    let viewer = Viewer::authenticated("alice");
    let page = mounted(&runtime, &viewer).await;
    assert_eq!(
        runtime
            .upload(credentials(&page), b"png".to_vec(), &viewer)
            .await,
        Err(RuntimeError::UploadRaced)
    );
    assert_eq!(
        *discarded.lock().unwrap(),
        vec![(format!("stored/{}", page.page), viewer)]
    );
}

#[tokio::test]
async fn an_invalid_descriptor_from_the_handler_is_handed_back_for_deletion() {
    let runtime = LivecellRuntime::default();
    let discarded: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = discarded.clone();
    runtime.upload_handler(
        UploadHandler::new(|request| async move {
            Ok(UploadedFile {
                name: String::new(),
                ..stored(&request)
            })
        })
        .on_discard(move |file, _viewer| {
            sink.lock().unwrap().push(file.token);
            async { Ok(()) }
        }),
    );
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;
    assert_eq!(
        runtime
            .upload(credentials(&page), b"png".to_vec(), &viewer)
            .await,
        Err(RuntimeError::InvalidUpload)
    );
    assert_eq!(
        runtime
            .upload_via_handler(credentials(&page), b"png".to_vec(), &viewer)
            .await,
        Err(RuntimeError::InvalidUpload)
    );
    let token = format!("stored/{}", page.page);
    assert_eq!(*discarded.lock().unwrap(), vec![token.clone(), token]);
}

#[tokio::test]
async fn upload_discard_reports_handler_failures_and_is_a_no_op_without_a_hook() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();
    let file = UploadedFile {
        token: "stored/a".to_string(),
        name: "a.png".to_string(),
        content_type: "image/png".to_string(),
        size: 3,
    };
    assert_eq!(
        runtime.upload_discard(file.clone(), &viewer).await,
        Err(RuntimeError::UploadUnavailable)
    );
    runtime.upload_handler(UploadHandler::new(
        |request| async move { Ok(stored(&request)) },
    ));
    assert_eq!(runtime.upload_discard(file.clone(), &viewer).await, Ok(()));
    runtime.upload_handler(
        UploadHandler::new(|request| async move { Ok(stored(&request)) })
            .on_discard(|_file, _viewer| async { Err("bucket offline".to_string()) }),
    );
    assert_eq!(
        runtime.upload_discard(file, &viewer).await,
        Err(RuntimeError::Upload("bucket offline".to_string()))
    );
}
