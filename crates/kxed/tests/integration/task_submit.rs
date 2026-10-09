//! Task 的提交与取结果：`submit` builder 的选项都可省略，`output()` 的错误直接 `?` 成带 code 的 `AppErr`，
//! 字符串 id 回查非法时是 400，状态以 snake_case 文本输出，at_least_once 不要求幂等键，投递键跨 attempt 不变。

use crate::transport_limits::{http_get, split_response};
use kxed::prelude::*;
use kxed::task::TaskOutputError;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Reserve {
    seat: u32,
}

#[task]
impl NormalTask for Reserve {
    async fn run(self, _: &TaskCtx) -> Result<u32, AppErr> {
        if self.seat == 0 {
            return Err(AppErr::new(StatusCode::CONFLICT, "seat is taken").with_code("seat_taken"));
        }
        Ok(self.seat)
    }
}

static DELIVERIES: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

#[derive(Serialize, Deserialize)]
struct Deliver {
    order: u32,
}

/// 第一次 attempt 以结果未知失败，at_least_once 档重试；每次 attempt 记下看到的投递键。
#[task(retry = "at_least_once")]
impl NormalTask for Deliver {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let attempts = {
            let mut deliveries = DELIVERIES.lock().unwrap();
            deliveries.push((self.order, ctx.delivery_key().to_string()));
            deliveries
                .iter()
                .filter(|(order, _)| *order == self.order)
                .count()
        };
        if attempts == 1 {
            return Err(AppErr::internal("mail relay timed out"));
        }
        Ok(())
    }
}

fn keys_of(order: u32) -> Vec<String> {
    DELIVERIES
        .lock()
        .unwrap()
        .iter()
        .filter(|(seen, _)| *seen == order)
        .map(|(_, key)| key.clone())
        .collect()
}

async fn reserve(ctx: AppCtx, Path(seat): Path<u32>) -> Result<String, AppErr> {
    let seat = ctx.submit(Reserve { seat }).await?.output().await?;
    Ok(seat.to_string())
}

async fn status(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let handle = ctx.lookup_task::<Reserve>(&id).await?;
    Ok(handle.status().await?.to_string())
}

async fn start() -> kxed::app::Running {
    App::new()
        .config(crate::ephemeral::config())
        .routes(|router| {
            router.get("/reserve/{seat}", reserve);
            router.get("/status/{id}", status);
        })
        .start()
        .await
        .expect("start")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn output_errors_convert_to_app_errors_with_their_codes() {
    let running = start().await;

    let ok = http_get(running.http, "/reserve/7", "").await;
    assert_eq!(split_response(&ok), (200, "7"), "{ok}");

    let taken = http_get(running.http, "/reserve/0", "").await;
    let (code, body) = split_response(&taken);
    assert_eq!(code, 409, "{taken}");
    assert!(body.contains("seat_taken"), "{taken}");

    let malformed = http_get(running.http, "/status/not-a-task-id", "").await;
    let (code, body) = split_response(&malformed);
    assert_eq!(code, 400, "{malformed}");
    assert!(body.contains("task_invalid_id"), "{malformed}");

    let parked = running
        .submit(Reserve { seat: 3 })
        .after(Duration::from_secs(3600))
        .await
        .expect("submit");
    let status = http_get(running.http, &format!("/status/{}", parked.id()), "").await;
    assert_eq!(split_response(&status), (200, "scheduled"), "{status}");
    parked.cancel().await.expect("cancel");
    let cancelled = parked.output().await.unwrap_err();
    assert_eq!(cancelled, TaskOutputError::Cancelled);
    let cancelled = AppErr::from(cancelled);
    assert_eq!(cancelled.status(), StatusCode::CONFLICT);
    assert_eq!(cancelled.code(), Some("task_cancelled"));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_key_is_rejected_when_the_submit_is_awaited() {
    let running = start().await;
    let error = running
        .submit(Reserve { seat: 1 })
        .key("")
        .await
        .err()
        .expect("an empty key must be rejected");
    let error = AppErr::from(error);
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some("task_invalid_idempotency_key"));
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_least_once_runs_without_a_key_and_every_attempt_sees_the_same_delivery_key() {
    let running = start().await;

    let unkeyed = running.submit(Deliver { order: 1 }).await.expect("submit");
    unkeyed
        .output()
        .await
        .expect("the retried attempt succeeds");
    assert_eq!(
        keys_of(1),
        vec![format!("task-{}", unkeyed.id()); 2],
        "without a key the delivery key is derived from the Task id"
    );

    let keyed = running
        .submit(Deliver { order: 2 })
        .key("order-2")
        .await
        .expect("submit");
    keyed.output().await.expect("the retried attempt succeeds");
    assert_eq!(keys_of(2), vec!["order-2".to_owned(); 2]);
    running.shutdown().await.expect("shutdown");
}
