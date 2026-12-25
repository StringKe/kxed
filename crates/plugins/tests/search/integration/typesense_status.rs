//! Typesense 的别名切换缺口与缺失 collection 的分类，用本地 stub 回包与记录请求，不需要真实服务。

use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Method, Router, StatusCode, Uri};
use kxed_plugins::search::{
    IndexOperation, IndexSchema, IndexWriter, Scope, SearchEngine, SearchError, SearchRequest,
    TypesenseEngine,
};
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `aliased` 决定别名是否已存在；PUT 别名先以 503 失败 `put_failures` 次；导入一律 404；`exhausted` 时非 GET 请求一律以资源耗尽的 422 拒绝；检索回两个 hit，`missing_id` 时第二个缺 `id`；每个请求记为 `方法 路径?查询串`。
#[derive(Clone)]
struct Stub {
    aliased: bool,
    exhausted: bool,
    missing_id: bool,
    put_failures: Arc<AtomicU32>,
    log: Arc<Mutex<Vec<String>>>,
}

async fn reply(State(stub): State<Stub>, method: Method, uri: Uri) -> Response {
    let path = uri.path().to_owned();
    let target = uri
        .path_and_query()
        .map_or(path.as_str(), |target| target.as_str());
    stub.log.lock().unwrap().push(format!("{method} {target}"));
    let alias = json!({"name": "docs", "collection_name": "docs__1"});
    let (status, body) = if path.ends_with("/documents/search") {
        let second = if stub.missing_id {
            json!({"title": "b"})
        } else {
            json!({"id": "2"})
        };
        let hits = json!([{"document": {"id": "1"}}, {"document": second}]);
        (StatusCode::OK, json!({"found": 2, "hits": hits}))
    } else if stub.exhausted && method != Method::GET {
        let message = "Rejecting write: running out of resource type: OUT_OF_DISK";
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"message": message}),
        )
    } else if path.starts_with("/aliases/") && method == Method::GET {
        if stub.aliased {
            (StatusCode::OK, alias)
        } else {
            (StatusCode::NOT_FOUND, json!({"message": "Not Found"}))
        }
    } else if path.starts_with("/aliases/") {
        let mut left = stub.put_failures.load(Ordering::SeqCst);
        let failing = loop {
            let Some(next) = left.checked_sub(1) else {
                break false;
            };
            match stub.put_failures.compare_exchange_weak(
                left,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break true,
                Err(observed) => left = observed,
            }
        };
        if failing {
            (StatusCode::SERVICE_UNAVAILABLE, json!({"message": "busy"}))
        } else {
            (StatusCode::OK, alias)
        }
    } else if path.ends_with("/documents/import") || path.ends_with("/documents") {
        (StatusCode::NOT_FOUND, json!({"message": "Not Found"}))
    } else {
        (StatusCode::OK, json!({"name": "docs"}))
    };
    (
        status,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn serve(aliased: bool, put_failures: u32) -> (TypesenseEngine, Stub) {
    serve_with(aliased, put_failures, false).await
}

async fn serve_with(aliased: bool, put_failures: u32, exhausted: bool) -> (TypesenseEngine, Stub) {
    start(Stub {
        aliased,
        exhausted,
        missing_id: false,
        put_failures: Arc::new(AtomicU32::new(put_failures)),
        log: Arc::default(),
    })
    .await
}

async fn start(stub: Stub) -> (TypesenseEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = TypesenseEngine::new(&url, "key", Duration::from_secs(5)).unwrap();
    (engine, stub)
}

fn requests(stub: &Stub, prefix: &str) -> usize {
    let log = stub.log.lock().unwrap();
    log.iter().filter(|line| line.starts_with(prefix)).count()
}

/// 首次重建删除同名 collection 后 PUT 别名暂时失败：切换在期限内重试，不把缺口留给检索与 relay。
#[tokio::test]
async fn a_failed_alias_put_after_dropping_the_collection_is_retried() {
    let (engine, stub) = serve(false, 1).await;
    let previous = engine.swap_alias("docs", "docs__1").await.unwrap();
    assert_eq!(previous.as_deref(), Some("docs"));
    assert_eq!(requests(&stub, "DELETE /collections/docs"), 1);
    assert_eq!(requests(&stub, "PUT /aliases/docs"), 2);
}

/// 写入缺失的 collection 按不可达返回：relay 退避并重新 ensure，不计 attempts，不进 dead letter。
#[tokio::test]
async fn writes_to_a_missing_collection_are_unavailable() {
    let (engine, _) = serve(false, 0).await;
    let upsert = vec![IndexOperation::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }];
    assert_eq!(
        engine.upsert_batch("docs", upsert).await,
        Err(SearchError::Unavailable)
    );
    let delete = vec![IndexOperation::Delete {
        key: "1".into(),
        version: 1,
    }];
    assert_eq!(
        engine.upsert_batch("docs", delete).await,
        Err(SearchError::Unavailable)
    );
}

/// 磁盘或内存越过阈值时的 422 写入拒绝是暂时的：导入、删除、建 collection 与别名切换都按不可达返回，不进 dead letter。
#[tokio::test]
async fn resource_exhaustion_rejections_are_unavailable() {
    let (engine, stub) = serve_with(true, 0, true).await;
    let upsert = vec![IndexOperation::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }];
    assert_eq!(
        engine.upsert_batch("docs", upsert).await,
        Err(SearchError::Unavailable)
    );
    let delete = vec![IndexOperation::Delete {
        key: "1".into(),
        version: 1,
    }];
    assert_eq!(
        engine.upsert_batch("docs", delete).await,
        Err(SearchError::Unavailable)
    );
    assert_eq!(
        engine.swap_alias("docs", "docs__2").await,
        Err(SearchError::Unavailable)
    );
    assert_eq!(requests(&stub, "PUT /aliases/docs"), 1);

    let (engine, _) = serve_with(false, 0, true).await;
    let schema = IndexSchema::new("docs", "docs", "id").searchable(["title"]);
    assert_eq!(
        engine.ensure_index(&schema).await,
        Err(SearchError::Unavailable)
    );
}

/// 同名 collection 优先于别名解析：目标别名已存在时 `ensure_index` 跳过创建同名 collection，避免遮蔽别名指向的数据。
#[tokio::test]
async fn ensure_index_does_not_shadow_an_existing_alias() {
    let (engine, stub) = serve(true, 0).await;
    let schema = IndexSchema::new("docs", "docs", "id").searchable(["title"]);
    engine.ensure_index(&schema).await.unwrap();
    assert_eq!(requests(&stub, "POST /collections"), 0);

    let (engine, stub) = serve(false, 0).await;
    engine.ensure_index(&schema).await.unwrap();
    assert_eq!(requests(&stub, "POST /collections"), 1);
}

/// 每个请求都在客户端超时以内回包，导入与删除两个请求合计越过它。
async fn slow(uri: Uri) -> Response {
    tokio::time::sleep(Duration::from_millis(300)).await;
    let body = if uri.path().ends_with("/documents/import") {
        r#"{"success":true}"#
    } else {
        r#"{"num_deleted":1}"#
    };
    (StatusCode::OK, [("content-type", "application/json")], body).into_response()
}

/// 整次写入以 `timeout` 为界，多个请求合计越过它时返回 `Unavailable`，不越过同步配置校验过的单次写入期限。
#[tokio::test]
async fn a_batch_whose_requests_together_outlast_the_timeout_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(slow);
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = TypesenseEngine::new(&url, "key", Duration::from_millis(500)).unwrap();
    let ops = vec![
        IndexOperation::Upsert {
            key: "1".into(),
            version: 1,
            document: json!({"title": "a"}),
        },
        IndexOperation::Delete {
            key: "2".into(),
            version: 1,
        },
    ];
    assert_eq!(
        engine.upsert_batch("docs", ops).await,
        Err(SearchError::Unavailable)
    );
}

async fn search_stub(missing_id: bool) -> (TypesenseEngine, Stub) {
    start(Stub {
        aliased: false,
        exhausted: false,
        missing_id,
        put_failures: Arc::default(),
        log: Arc::default(),
    })
    .await
}

/// 检索只取 `id` 字段，不把整篇文档拉回；缺 `id` 的 hit 让检索按引擎错误失败，不静默少一条。
#[tokio::test]
async fn search_fetches_only_ids_and_rejects_hits_without_one() {
    let schema = IndexSchema::new("docs", "docs", "id").searchable(["title"]);
    let request = SearchRequest::new(Scope::global()).text("a");
    let (engine, stub) = search_stub(false).await;
    let hits = engine.search(&schema, &request).await.unwrap();
    assert_eq!(hits.keys, vec!["1".to_owned(), "2".to_owned()]);
    let log = stub.log.lock().unwrap().clone();
    assert!(
        log.iter()
            .any(|line| line.contains("/documents/search?") && line.contains("include_fields=id")),
        "{log:?}"
    );

    let (engine, _) = search_stub(true).await;
    let error = engine.search(&schema, &request).await.unwrap_err();
    assert!(matches!(error, SearchError::Engine(_)), "{error:?}");
}

/// 重定向不跟随：跨主机的 3xx 按引擎错误返回，API key 不会随请求发到另一台主机。
#[tokio::test]
async fn a_cross_host_redirect_is_not_followed() {
    let other = Stub {
        aliased: false,
        exhausted: false,
        missing_id: false,
        put_failures: Arc::default(),
        log: Arc::default(),
    };
    let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other_url = format!("http://{}", target.local_addr().unwrap());
    let app = Router::new().fallback(reply).with_state(other.clone());
    tokio::spawn(async move { crate::serve_router(target, app).await });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(move |uri: Uri| {
        let location = format!("{other_url}{uri}");
        async move { (StatusCode::FOUND, [("location", location)]).into_response() }
    });
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = TypesenseEngine::new(&url, "key", Duration::from_secs(5)).unwrap();
    let schema = IndexSchema::new("docs", "docs", "id").searchable(["title"]);
    let request = SearchRequest::new(Scope::global()).text("a");
    let error = engine.search(&schema, &request).await.unwrap_err();
    assert!(matches!(error, SearchError::Engine(_)), "{error:?}");
    assert!(other.log.lock().unwrap().is_empty());
}
