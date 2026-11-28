use super::{message, run, token};
use kxed::serde_json::Value;
use kxed::testing::{TestClient, EVENT_LIMIT};
use kxed::tokio::time::{sleep, Instant};
use std::collections::BTreeSet;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(50);

async fn json(operator: &TestClient, path: &str) -> Value {
    operator.get_json(path).await.assert_status(200).json()
}

/// 同一 key 同一内容的重发不再接纳 durable 投递：两个订阅者各写一行，没有第二次投递留下的第二行。
#[test]
fn keyed_audit_resends_reach_each_durable_subscriber_once() {
    run(|running| async move {
        let operator = running.client().with_token(token::operator());
        for _ in 0..2 {
            operator
                .post_json("/audit", &message("ledger-once"))
                .header("Idempotency-Key", "audit-ledger-once")
                .await
                .assert_status(200);
        }
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let counts = json(&operator, "/audit/ledger-once").await;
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
        let operator = running.client().with_token(token::operator());
        let created: Value = operator.post("/cron/tick").await.assert_status(200).json();
        let id = created["id"].as_str().unwrap().to_owned();
        let deadline = Instant::now() + EVENT_LIMIT;
        loop {
            let runs = json(&operator, &format!("/cron/{id}/runs")).await;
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
        operator
            .delete(&format!("/cron/{id}"))
            .await
            .assert_status(200);
        running.shutdown().await.unwrap();
    });
}
