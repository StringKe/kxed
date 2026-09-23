use super::support::{message, Counter};
use super::*;
use crate::ComponentUpdate;
use serde_json::json;
use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn query_is_read_only_and_keeps_the_revision() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 7,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut query = message(&mounted);
    query.kind = ClientKind::Query;
    query.target = "value".to_string();
    query.calls[0].method = "value".to_string();
    let response = runtime.handle(query.clone(), &viewer).await.unwrap();
    assert_eq!(response.revision, 0);
    assert_eq!(response.returns, vec![json!(7)]);
    assert!(response.effects.is_empty());
    query.event_id = "query-with-update".to_string();
    query.updates.push(ComponentUpdate {
        path: "value".to_string(),
        value: json!(9),
    });
    assert_eq!(
        runtime.handle(query, &viewer).await,
        Err(RuntimeError::InvalidMessage)
    );
}
