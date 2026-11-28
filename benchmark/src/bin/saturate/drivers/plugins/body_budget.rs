use super::config;
use super::http::Client;
use crate::run::{saturate_then, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::http::Router;
use kxed::serde_json::json;
use kxed::App;
use std::sync::Arc;
use std::time::Duration;

const BODY: usize = 1024 * 1024;
const BUDGET: usize = 8 * BODY;
const HOLD: Duration = Duration::from_millis(20);
/// 被拒的请求不复用连接；退避把窗口内新建连接留在回环临时端口容量之内。
const REJECT_BACKOFF: Duration = Duration::from_millis(100);

fn configure(router: &mut Router) {
    router.post("/hold", |body: kxed::axum::body::Bytes| async move {
        tokio::time::sleep(HOLD).await;
        body.len().to_string()
    });
}

pub(crate) async fn in_flight_body(window: Duration) -> Result<Report, String> {
    let loader = config(&[
        ("server.http.max_body_bytes", json!(BODY)),
        ("server.http.grpc.max_message_bytes", json!(BODY)),
        ("server.http.max_in_flight_body_bytes", json!(BUDGET)),
    ])?;
    let running = App::new()
        .config(loader)
        .routes(configure)
        .start()
        .await
        .map_err(|error| error.to_string())?;
    let client = Arc::new(Client::new(running.http_addr()));
    let body = Arc::new(vec![b'b'; BODY]);
    let load = {
        let (client, body) = (client.clone(), body.clone());
        move || -> LoadFuture {
            let (client, body) = (client.clone(), body.clone());
            Box::pin(async move {
                let reply = client.send("POST", "/hold", &[], Some(&body)).await?;
                match reply.status {
                    200 if reply.body == BODY.to_string().as_bytes() => Ok(Outcome::Accepted),
                    200 => Err("the handler saw a truncated body".into()),
                    503 => {
                        tokio::time::sleep(REJECT_BACKOFF).await;
                        Ok(Outcome::Rejected)
                    }
                    other => Err(format!("unexpected HTTP status {other}")),
                }
            })
        }
    };
    let probe = {
        let client = client.clone();
        async move {
            let reply = client
                .send("POST", "/hold", &[], Some(&vec![b'b'; BODY]))
                .await?;
            match reply.status {
                200 => Ok(()),
                other => Err(format!("recovered request answered {other}")),
            }
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(1_000),
        overflow: Overflow::Rejects,
    };
    let release = move || client.close_idle();
    let report = saturate_then(window, plan, load, release, probe).await;
    let shutdown = running.shutdown().await.map_err(|error| error.to_string());
    let report = report?;
    shutdown.map(|()| report)
}
