use super::support::Counter;
use super::upload::credentials;
use super::*;
use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn one_page_cannot_hold_more_tickets_than_its_own_cap() {
    let runtime = LivecellRuntime::with_limits(LivecellLimits {
        max_pending_uploads_per_page: 2,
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
    let greedy = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let other = runtime
        .mount("/upload", None, viewer.clone())
        .await
        .unwrap();
    let first = runtime
        .upload_authorize(&credentials(&greedy), &viewer, 3)
        .await
        .unwrap();
    runtime
        .upload_authorize(&credentials(&greedy), &viewer, 3)
        .await
        .unwrap();
    assert_eq!(
        runtime
            .upload_authorize(&credentials(&greedy), &viewer, 3)
            .await,
        Err(RuntimeError::Busy {
            resource: "pending uploads per page"
        })
    );
    runtime
        .upload_authorize(&credentials(&other), &viewer, 3)
        .await
        .expect("another page still has its own tickets");

    runtime.upload_release(first);
    runtime
        .upload_authorize(&credentials(&greedy), &viewer, 3)
        .await
        .expect("a released ticket frees the page's quota");
}
