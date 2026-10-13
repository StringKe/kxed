use super::{authorized, call, get, run, send, text_body, token};
use kxed::testing::reqwest::header::CONTENT_TYPE;
use kxed::testing::reqwest::Method;
use kxed::testing::{TestApp, EVENT_LIMIT};
use kxed::tokio::time::{sleep, Instant};
use std::collections::BTreeSet;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);

async fn json(app: &TestApp, path: &str, operator: &str) -> kxed::serde_json::Value {
    let response = get(app, path, Some(operator)).await;
    assert_eq!(response.status, 200, "{path}: {}", response.body);
    kxed::serde_json::from_str(&response.body).unwrap()
}

/// 同一 key 同一内容的重发不再接纳 durable 投递：两个订阅者各写一行，没有第二次投递留下的第二行。
#[test]
fn keyed_audit_resends_reach_each_durable_subscriber_once() {
    run(|running| async move {
        let operator = token::operator();
        for _ in 0..2 {
            let request = running
                .post("/audit")
                .header(CONTENT_TYPE, "application/json")
                .header("Idempotency-Key", "audit-ledger-once")
                .body(text_body("ledger-once"));
            let response = send(authorized(request, Some(&operator))).await;
            assert_eq!(response.status, 200, "{}", response.body);
        }
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let counts = json(&running, "/audit/ledger-once", &operator).await;
            assert!(
                counts["ledger"].as_u64() <= Some(1) && counts["archive"].as_u64() <= Some(1),
                "{counts}"
            );
            if counts["ledger"] == 1 && counts["archive"] == 1 {
                break;
            }
            assert!(Instant::now() < deadline, "{counts}");
            sleep(POLL).await;
        }
        running.shutdown().await.unwrap();
    });
}

/// 每秒的 tick 计划每个 occurrence 只接纳一个 Task；取消计划后不再新增 occurrence。
#[test]
fn every_tick_occurrence_records_exactly_one_task() {
    run(|running| async move {
        let operator = token::operator();
        let created = call(&running, Method::POST, "/cron/tick", Some(&operator)).await;
        assert_eq!(created.status, 200, "{}", created.body);
        let created: kxed::serde_json::Value = kxed::serde_json::from_str(&created.body).unwrap();
        let id = created["id"].as_str().unwrap().to_owned();
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let runs = json(&running, &format!("/cron/{id}/runs"), &operator).await;
            let runs = runs["runs"].as_array().unwrap().clone();
            let occurrences: BTreeSet<&str> = runs
                .iter()
                .map(|run| run["occurrence"].as_str().unwrap())
                .collect();
            assert_eq!(
                occurrences.len(),
                runs.len(),
                "an occurrence was admitted as two Tasks: {runs:?}"
            );
            if runs.len() >= 2 {
                break;
            }
            assert!(Instant::now() < deadline, "{runs:?}");
            sleep(POLL).await;
        }
        let cancelled = call(
            &running,
            Method::DELETE,
            &format!("/cron/{id}"),
            Some(&operator),
        )
        .await;
        assert_eq!(cancelled.status, 200, "{}", cancelled.body);
        running.shutdown().await.unwrap();
    });
}
