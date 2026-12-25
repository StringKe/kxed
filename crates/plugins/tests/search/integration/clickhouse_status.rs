//! ClickHouse 的请求设置、URL 参数个数与过载分类，用本地 stub 回包与记录请求，不需要真实服务器。

use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Router, StatusCode, Uri};
use kxed_plugins::analytics::{AnalyticsEngine, ClickHouseEngine, ClickHouseOptions, RawQuery};
use kxed_plugins::search::{
    FieldType, Filter, IndexOperation, IndexSchema, IndexWriter, Scope, SearchEngine, SearchError,
    SearchRequest,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Log = Arc<Mutex<Vec<String>>>;

const COLUMNS: &str = r#"{"meta":[{"name":"name","type":"String"},{"name":"type","type":"String"}],"data":[["_key","String"],["_version","UInt64"],["_deleted","UInt8"],["title","String"]]}"#;
const EMPTY: &str = r#"{"meta":[{"name":"x","type":"String"}],"data":[]}"#;
/// 已发出 200 与部分行之后服务端失败：异常以文本追加在截断的结果之后。
const TRUNCATED: &str = "{\"meta\":[{\"name\":\"x\",\"type\":\"String\"}],\"data\":[[\"a\"],\nCode: 241. DB::Exception: Memory limit exceeded";

/// INSERT 按 `insert` 给出的状态与异常码失败，其余查询按正文返回列信息或空结果；查询串与正文分别记入日志。
#[derive(Clone)]
struct Stub {
    queries: Log,
    bodies: Log,
    insert: (StatusCode, &'static str),
}

async fn reply(State(stub): State<Stub>, uri: Uri, body: String) -> Response {
    let query = uri.query().unwrap_or_default().to_owned();
    stub.queries.lock().unwrap().push(query.clone());
    stub.bodies.lock().unwrap().push(body.clone());
    if query.contains("INSERT") {
        let (status, code) = stub.insert;
        let text = format!("Code: {code}. DB::Exception: scripted");
        return (status, [("x-clickhouse-exception-code", code)], text).into_response();
    }
    let text = if body.contains("system.columns") {
        COLUMNS
    } else if body.contains("midstream") {
        TRUNCATED
    } else {
        EMPTY
    };
    text.to_owned().into_response()
}

async fn engine_with(insert: (StatusCode, &'static str)) -> (ClickHouseEngine, Stub) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = Stub {
        queries: Log::default(),
        bodies: Log::default(),
        insert,
    };
    let app = Router::new().fallback(reply).with_state(stub.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    (
        ClickHouseEngine::new(ClickHouseOptions::new(url)).unwrap(),
        stub,
    )
}

async fn engine() -> (ClickHouseEngine, Log) {
    let (engine, stub) = engine_with((StatusCode::INTERNAL_SERVER_ERROR, "252")).await;
    (engine, stub.queries)
}

fn ops() -> Vec<IndexOperation> {
    vec![IndexOperation::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }]
}

/// 节点过载的异常码是整批不可达：relay 按 `Unavailable` 退避，不把正常变更推进 dead letter。
#[tokio::test]
async fn an_overloaded_insert_is_unavailable_for_the_whole_batch() {
    let (engine, _) = engine().await;
    assert_eq!(
        engine.upsert_batch("docs", ops()).await.unwrap_err(),
        SearchError::Unavailable
    );
}

/// 磁盘写满（243 NOT_ENOUGH_SPACE）与写盘 IO 失败同样整批不可达，写满窗口内的变更与导入页不进 dead letter。
#[tokio::test]
async fn a_full_disk_insert_is_unavailable_for_the_whole_batch() {
    for code in ["243", "75", "204", "275", "294"] {
        let (engine, _) = engine_with((StatusCode::INSUFFICIENT_STORAGE, code)).await;
        let written = engine.upsert_batch("docs", ops()).await;
        assert_eq!(written, Err(SearchError::Unavailable), "{code}");
    }
}

/// CPU 过载（745）、配额超限（201）、只读（164）及凭据或授权错误需等配置更新、配额窗口重置或副本就绪后恢复；INSERT 被拒时按整批不可达处理，不进 dead letter。
#[tokio::test]
async fn quota_and_credential_rejections_of_the_insert_are_unavailable() {
    for code in [
        "745", "201", "164", "192", "193", "194", "195", "291", "497", "516",
    ] {
        let (engine, _) = engine_with((StatusCode::FORBIDDEN, code)).await;
        let written = engine.upsert_batch("docs", ops()).await;
        assert_eq!(written, Err(SearchError::Unavailable), "{code}");
    }
}

/// 版本预查先撞上过载、配额或凭据错误时同样整批不可达，relay 不计 attempts。
#[tokio::test]
async fn quota_and_credential_rejections_of_the_version_lookup_are_unavailable() {
    for (status, code) in [
        (StatusCode::SERVICE_UNAVAILABLE, Some("745")),
        (StatusCode::INTERNAL_SERVER_ERROR, Some("201")),
        (StatusCode::INTERNAL_SERVER_ERROR, Some("164")),
        (StatusCode::UNAUTHORIZED, Some("516")),
        (StatusCode::UNAUTHORIZED, None),
        (StatusCode::FORBIDDEN, None),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(move |body: String| async move {
            if body.contains("system.columns") {
                return COLUMNS.to_owned().into_response();
            }
            match code {
                Some(code) => {
                    (status, [("x-clickhouse-exception-code", code)], "rejected").into_response()
                }
                None => (status, "rejected").into_response(),
            }
        });
        tokio::spawn(async move { crate::serve_router(listener, app).await });
        let engine = ClickHouseEngine::new(ClickHouseOptions::new(url)).unwrap();
        let written = engine.upsert_batch("docs", ops()).await;
        assert_eq!(written, Err(SearchError::Unavailable), "{status} {code:?}");
    }
}

/// 原生 SQL 以 `readonly=1` 执行，它的 164 是调用方语句要写，属于请求错误而不是不可达。
#[tokio::test]
async fn a_readonly_rejection_of_raw_sql_is_an_invalid_request() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(|| async {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            [("x-clickhouse-exception-code", "164")],
            "readonly",
        )
            .into_response()
    });
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ClickHouseEngine::new(ClickHouseOptions::new(url)).unwrap();
    let error = engine
        .raw(&RawQuery::new("INSERT INTO t VALUES (1)"))
        .await
        .unwrap_err();
    assert!(matches!(error, SearchError::InvalidRequest(_)), "{error:?}");
}

/// 表在写入之间被删除（UNKNOWN_TABLE）：整批 `Unavailable`，并丢弃列缓存，下一次写入重新读表结构。
#[tokio::test]
async fn a_dropped_table_is_unavailable_and_forgets_its_columns() {
    let (engine, stub) = engine_with((StatusCode::NOT_FOUND, "60")).await;
    for _ in 0..2 {
        assert_eq!(
            engine.upsert_batch("docs", ops()).await.unwrap_err(),
            SearchError::Unavailable
        );
    }
    let bodies = stub.bodies.lock().unwrap().clone();
    let lookups = bodies
        .iter()
        .filter(|body| body.contains("system.columns"))
        .count();
    assert_eq!(lookups, 2, "{bodies:?}");
}

/// 每个请求都在客户端超时以内回包，列信息、版本预查与 INSERT 三个请求合计越过它。
async fn slow(uri: Uri, body: String) -> Response {
    tokio::time::sleep(Duration::from_millis(300)).await;
    let text = if uri.query().unwrap_or_default().contains("INSERT") {
        ""
    } else if body.contains("system.columns") {
        COLUMNS
    } else {
        EMPTY
    };
    text.to_owned().into_response()
}

/// 整次写入以 `timeout` 为界，多个请求合计越过它时返回 `Unavailable`，不越过同步配置校验过的单次写入期限。
#[tokio::test]
async fn a_batch_whose_requests_together_outlast_the_timeout_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut options = ClickHouseOptions::new(url);
    options.timeout = Duration::from_millis(500);
    let app = Router::new().fallback(slow);
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = ClickHouseEngine::new(options).unwrap();
    assert_eq!(
        engine.upsert_batch("docs", ops()).await,
        Err(SearchError::Unavailable)
    );
}

/// ClickHouse HTTP 接口每个请求最多解析 1000 个 URL 参数，超出时以 code 1000 返回 500。
const FORM_FIELD_LIMIT: usize = 1_000;

fn decoded(query: &str) -> Vec<(String, String)> {
    let url = reqwest::Url::parse(&format!("http://stub/?{query}")).unwrap();
    url.query_pairs().into_owned().collect()
}

/// 服务端在 URL 解码前逐字符比较单个参数值与 `http_max_field_value_size` 的默认值。
const FIELD_VALUE_LIMIT: usize = 131_072;

fn array_params(query: &str) -> Vec<String> {
    let pairs = decoded(query);
    assert!(pairs.len() <= FORM_FIELD_LIMIT, "{} fields", pairs.len());
    for (name, raw) in query.split('&').filter_map(|pair| pair.split_once('=')) {
        assert!(
            raw.len() < FIELD_VALUE_LIMIT,
            "{name} is {} bytes encoded",
            raw.len()
        );
    }
    pairs
        .into_iter()
        .filter(|(name, _)| name.starts_with("param_"))
        .map(|(_, value)| value)
        .collect()
}

/// 版本预查的 key 列表每块只占一个数组参数，2500 个不同 key 不越过表单字段上限。
#[tokio::test]
async fn version_lookups_pass_keys_as_one_array_parameter() {
    let (engine, stub) = engine_with((StatusCode::INTERNAL_SERVER_ERROR, "252")).await;
    let mut ops: Vec<IndexOperation> = (0..2_500)
        .map(|n| IndexOperation::Delete {
            key: format!("k{n}"),
            version: 1,
        })
        .collect();
    ops.push(IndexOperation::Delete {
        key: "a'b\\c\td".into(),
        version: 1,
    });
    engine.upsert_batch("docs", ops).await.unwrap_err();

    let queries = stub.queries.lock().unwrap().clone();
    let bodies = stub.bodies.lock().unwrap().clone();
    let lookups: Vec<Vec<String>> = queries
        .iter()
        .zip(&bodies)
        .filter(|(_, body)| body.contains("max(`_version`)"))
        .map(|(query, body)| {
            assert!(body.contains("IN {p0:Array(String)}"), "{body}");
            array_params(query)
        })
        .collect();
    assert_eq!(lookups.len(), 3);
    assert!(lookups.iter().all(|params| params.len() == 1));
    assert!(lookups[0][0].starts_with(r"['a\'b\\c\td','k0','k1',"));
}

/// In 过滤的 1000 个值同类型时只占一个数组参数。
#[tokio::test]
async fn in_filters_pass_values_as_one_array_parameter() {
    let (engine, stub) = engine_with((StatusCode::INTERNAL_SERVER_ERROR, "252")).await;
    let schema = IndexSchema::new("docs", "unused", "id")
        .filterable(["tenant_id"])
        .types([("tenant_id", FieldType::Int)]);
    let tenants = Filter::any_of("tenant_id", 0..1_000);
    let request = SearchRequest::new(Scope::global()).filter(tenants);
    engine.search(&schema, &request).await.unwrap();

    let queries = stub.queries.lock().unwrap().clone();
    let bodies = stub.bodies.lock().unwrap().clone();
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert!(
        bodies[0].contains("(`tenant_id` IN {p0:Array(Int64)})"),
        "{}",
        bodies[0]
    );
    let params = array_params(&queries[0]);
    assert_eq!(params.len(), 1);
    assert!(params[0].starts_with("[0,1,2,"), "{}", params[0]);
}

#[tokio::test]
async fn a_result_truncated_by_a_midstream_failure_is_an_error() {
    let (engine, _) = engine().await;
    let raw = engine.raw(&RawQuery::new("SELECT 'midstream'")).await;
    assert!(raw.is_err(), "{raw:?}");
}

/// 查询带服务端执行上限，只读查询在客户端断开时由服务端取消；引擎生成的查询另以排在最前的 `max_result_bytes` 限制结果字节数。
#[tokio::test]
async fn queries_carry_a_server_side_time_limit_and_cancel_on_disconnect() {
    let (engine, log) = engine().await;
    let schema = IndexSchema::new("docs", "unused", "id").searchable(["title"]);
    let request = SearchRequest::new(Scope::global()).text("a");
    assert!(
        engine
            .search(&schema, &request)
            .await
            .unwrap()
            .keys
            .is_empty()
    );
    engine.raw(&RawQuery::new("SELECT 1")).await.unwrap();

    let queries = log.lock().unwrap().clone();
    assert_eq!(queries.len(), 2, "{queries:?}");
    for (query, readonly) in queries.iter().zip(["readonly=2", "readonly=1"]) {
        let pairs: Vec<&str> = query.split('&').collect();
        assert!(pairs.contains(&"max_execution_time=10"), "{query}");
        assert!(
            pairs.contains(&"http_write_exception_in_output_format=0"),
            "{query}"
        );
        assert!(
            pairs.contains(&"cancel_http_readonly_queries_on_client_close=1"),
            "{query}"
        );
        assert!(pairs.contains(&readonly), "{query}");
    }
    assert!(
        queries[0].starts_with("max_result_bytes=67108864&"),
        "{}",
        queries[0]
    );
    assert!(!queries[1].contains("max_result_bytes"), "{}", queries[1]);
}
