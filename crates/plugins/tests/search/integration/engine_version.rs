//! 建索引前核对引擎版本：确认低于下限的集群被拒绝且不建索引，回包里认不出版本时照常建索引。

use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Method, Router, StatusCode};
use kxed_plugins::search::{
    ElasticsearchEngine, ElasticsearchOptions, IndexSchema, IndexWriter, SearchError,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Cluster {
    root: &'static str,
    creates: AtomicUsize,
}

async fn reply(State(cluster): State<Arc<Cluster>>, method: Method) -> Response {
    match method {
        Method::GET => (StatusCode::OK, cluster.root).into_response(),
        Method::HEAD => StatusCode::NOT_FOUND.into_response(),
        _ => {
            cluster.creates.fetch_add(1, Ordering::SeqCst);
            (StatusCode::OK, r#"{"acknowledged":true}"#).into_response()
        }
    }
}

async fn ensure_against(root: &'static str) -> (Result<(), SearchError>, usize) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let cluster = Arc::new(Cluster {
        root,
        creates: AtomicUsize::new(0),
    });
    let app = Router::new().fallback(reply).with_state(cluster.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ElasticsearchEngine::new(&url, ElasticsearchOptions::new()).unwrap();
    let result = engine
        .ensure_index(&IndexSchema::new("docs", "docs", "id"))
        .await;
    (result, cluster.creates.load(Ordering::SeqCst))
}

#[tokio::test]
async fn an_elasticsearch_cluster_below_the_floor_is_refused_before_any_index_is_created() {
    let (refused, creates) = ensure_against(r#"{"version":{"number":"7.17.9"}}"#).await;
    assert!(
        matches!(refused, Err(SearchError::Unsupported(_))),
        "{refused:?}"
    );
    assert_eq!(creates, 0);
}

#[tokio::test]
async fn an_unrecognized_version_reply_still_creates_the_index() {
    for root in [
        r#"{"version":{"number":"serverless"}}"#,
        r#"{"tagline":"no version"}"#,
    ] {
        let (created, creates) = ensure_against(root).await;
        assert_eq!(created, Ok(()), "{root}");
        assert_eq!(creates, 1, "{root}");
    }
}
