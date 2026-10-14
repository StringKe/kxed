//! 子进程上的 `GET /task-state`：共享存储里未结束的记录数与本进程执行过的 durable 记录数，
//! 用作「全部接纳过的投递都已执行」的因果屏障，不依赖 worker 的领取顺序。

use kxed::prelude::*;
use kxed::task::TaskService;
use std::net::SocketAddr;
use std::time::Duration;

const DURABLE_RUNS: &str = "kxed_task_duration_seconds_count{";
const DURABLE_NAME: &str = "name=\"kxed.event.durable\"";

pub(super) fn routes(router: &mut kxed::http::Router) {
    super::after_commit::ship_routes(router);
    router.get("/task-state", task_state);
}

async fn task_state(ctx: AppCtx) -> String {
    let tasks = ctx
        .state::<TaskService>()
        .expect("the default assembly installs TaskService");
    let unfinished: u64 = match tasks.backlog().await {
        Ok(backlog) => backlog.iter().map(|row| row.unfinished).sum(),
        Err(_) => u64::MAX,
    };
    let runs: f64 = tasks
        .render_metrics()
        .lines()
        .filter(|line| line.starts_with(DURABLE_RUNS) && line.contains(DURABLE_NAME))
        .filter_map(|line| line.rsplit(' ').next()?.parse::<f64>().ok())
        .sum();
    format!("{unfinished} {runs}")
}

async fn read(http: SocketAddr) -> (u64, u64) {
    let body = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{http}/task-state"))
        .send()
        .await
        .expect("request")
        .text()
        .await
        .expect("body");
    let (unfinished, runs) = body.split_once(' ').expect("two numbers");
    (
        unfinished.parse().expect("unfinished"),
        runs.parse::<f64>().expect("runs") as u64,
    )
}

/// 等到共享存储里没有未结束的记录、且各进程执行过的 durable 记录数之和至少 `at_least`，返回这个和。
pub(super) async fn drained(nodes: &[SocketAddr], at_least: u64) -> u64 {
    tokio::time::timeout(super::EVENT_LIMIT, async {
        loop {
            let mut runs = 0;
            let mut unfinished = 0;
            for node in nodes {
                let (left, ran) = read(*node).await;
                unfinished = unfinished.max(left);
                runs += ran;
            }
            if unfinished == 0 && runs >= at_least {
                return runs;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("every admitted durable record finishes")
}
