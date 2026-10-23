use crate::support::{recording, request, statement};
use std::time::Duration;

#[tokio::test]
async fn a_request_keeps_its_route_status_statements_and_warnings() {
    let recording = recording(10).await;
    request("/orders/{id}", Some(201), || {
        let lookup = "SELECT \"id\" FROM \"orders\" WHERE \"id\" = $1";
        statement(lookup, Duration::from_micros(300), false);
        statement(lookup, Duration::from_micros(500), false);
        statement(
            "UPDATE stock SET n = n - 1 WHERE sku = 'secret-sku'",
            Duration::from_micros(200),
            true,
        );
        tracing::info!("not kept: below WARN");
        tracing::warn!(sku = 7, "stock below threshold");
        tracing::error!("payment provider timed out");
    });
    let recorded = recording.requests.page(None, 10);
    assert_eq!(recorded.len(), 1);
    let order = &recorded[0];
    assert_eq!((order.id, order.status), (1, 201));
    assert_eq!(
        (order.method.as_str(), order.route.as_str()),
        ("GET", "/orders/{id}")
    );
    assert_eq!(order.request_id, "req");
    assert_eq!(order.elapsed, Duration::from_micros(1500));
    assert_eq!(order.statement_count, 3);
    assert_eq!(order.statement_elapsed, Duration::from_micros(1000));
    let shapes: Vec<(&str, u64, u64)> = order
        .statements
        .iter()
        .map(|shape| (shape.sql.as_str(), shape.count, shape.failures))
        .collect();
    assert_eq!(
        shapes,
        [
            ("SELECT \"id\" FROM \"orders\" WHERE \"id\" = $1", 2, 0),
            ("UPDATE stock SET n = n - ? WHERE sku = ?", 1, 1),
        ]
    );
    let logs: Vec<(&str, &str)> = order
        .logs
        .iter()
        .map(|log| (log.level.as_str(), log.message.as_str()))
        .collect();
    assert_eq!(
        logs,
        [
            ("WARN", "stock below threshold sku=7"),
            ("ERROR", "payment provider timed out"),
        ]
    );
    assert_eq!(recording.requests.get(1).as_ref(), Some(order));
    recording.finish().await;
}

/// sqlx 慢语句告警带 SQL 原文，记下的 `summary` 与 `db.statement` 只有语句形状，内联字面量不进记录。
#[tokio::test]
async fn slow_statement_warnings_keep_only_the_statement_shape() {
    let recording = recording(10).await;
    request("/slow", Some(200), || {
        let elapsed = Duration::from_millis(250);
        let summary = String::from("SELECT 'secret-name', id FROM …");
        let sql = String::from(
            "\n\nSELECT 'secret-name', id FROM users WHERE token = 'secret-token' AND n = 42\n",
        );
        tracing::warn!(
            target: "sqlx::query",
            summary,
            db.statement = sql,
            rows_affected = 0u64,
            rows_returned = 1u64,
            ?elapsed,
            elapsed_secs = elapsed.as_secs_f64(),
            "slow statement: execution time exceeded alert threshold"
        );
    });
    let slow = &recording.requests.page(None, 1)[0];
    let log = &slow.logs[0];
    assert_eq!(log.target, "sqlx::query");
    assert!(
        log.message.starts_with(
            "slow statement: execution time exceeded alert threshold summary=SELECT ?, id FROM … \
             db.statement=SELECT ?, id FROM users WHERE token = ? AND n = ? rows_affected=0"
        ),
        "{}",
        log.message
    );
    assert!(!log.message.contains("secret"), "{}", log.message);
    assert!(!log.message.contains("42"), "{}", log.message);
    recording.finish().await;
}

/// 探针、运维端口上的请求与没等到响应头就被取消的请求都没有响应事件，不进缓冲；请求 span 之外的告警也不记。
#[tokio::test]
async fn spans_without_a_business_response_are_not_recorded() {
    let recording = recording(10).await;
    request("/healthz", None, || tracing::warn!("inside a probe"));
    tracing::warn!("outside any request");
    assert!(recording.requests.is_empty());
    recording.finish().await;
}

#[tokio::test]
async fn the_ring_keeps_the_newest_max_entries_requests() {
    let recording = recording(2).await;
    for route in ["/a", "/b", "/c"] {
        request(route, Some(200), || {});
    }
    let routes: Vec<(u64, String)> = recording
        .requests
        .page(None, 10)
        .into_iter()
        .map(|request| (request.id, request.route))
        .collect();
    assert_eq!(routes, [(3, "/c".to_owned()), (2, "/b".to_owned())]);
    assert_eq!(recording.requests.capacity(), 2);
    assert!(recording.requests.get(1).is_none());
    let older = recording.requests.page(Some(3), 10);
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].id, 2);
    recording.finish().await;
}

/// 一个请求里的语句形状至多 32 种、日志至多 16 条，总数与总耗时仍按全部语句计。
#[tokio::test]
async fn one_request_cannot_grow_its_summary_without_bound() {
    let recording = recording(10).await;
    request("/bulk", Some(200), || {
        for table in 0..40 {
            statement(
                &format!("SELECT * FROM t_{table}"),
                Duration::from_micros(10),
                false,
            );
        }
        tracing::warn!("{}", "x".repeat(4096));
        for line in 0..20 {
            tracing::warn!(line, "slow downstream");
        }
    });
    let bulk = &recording.requests.page(None, 1)[0];
    assert_eq!(bulk.statement_count, 40);
    assert_eq!(bulk.statement_elapsed, Duration::from_micros(400));
    assert_eq!(bulk.statements.len(), 32);
    assert_eq!(bulk.logs.len(), 16);
    assert_eq!(bulk.logs_omitted, 5);
    assert_eq!(bulk.logs[0].message.len(), 512);
    let long = "x".repeat(2048);
    let huge_sql = format!("SELECT '{long}', {long}_col FROM t");
    request("/huge", Some(200), || {
        statement(&huge_sql, Duration::ZERO, false)
    });
    let huge = &recording.requests.page(None, 1)[0];
    assert!(
        huge.statements[0].sql.len() <= 1028,
        "{}",
        huge.statements[0].sql.len()
    );
    assert!(huge.statements[0].sql.ends_with(" ..."));
    recording.finish().await;
}

/// 停机后 Layer 不再写进这份缓冲。
#[tokio::test]
async fn nothing_is_recorded_after_shutdown() {
    let mut recording = recording(10).await;
    request("/before", Some(200), || {});
    recording.running.shutdown().await.unwrap();
    request("/after", Some(200), || {});
    let routes: Vec<String> = recording
        .requests
        .page(None, 10)
        .into_iter()
        .map(|request| request.route)
        .collect();
    assert_eq!(routes, ["/before"]);
}
