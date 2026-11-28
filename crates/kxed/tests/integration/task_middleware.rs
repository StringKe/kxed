//! `App::task_middleware` 按登记顺序包住每次 attempt；中间件以 `NotExecuted` 拒绝时 handler 不运行，按 `RetryPolicy` 重试下一次 attempt。

use kxed::prelude::*;
use kxed::task::{TaskFuture, TaskMiddleware, TaskNext};
use std::collections::HashSet;
use std::sync::Mutex;

static TRAIL: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn record(entry: String) {
    TRAIL.lock().unwrap().push(entry);
}

struct Trace(&'static str);

impl TaskMiddleware for Trace {
    fn handle<'a>(
        &'a self,
        ctx: &'a TaskCtx,
        next: TaskNext<'a>,
    ) -> TaskFuture<'a, Result<(), AppErr>> {
        Box::pin(async move {
            record(format!("{} in {}", self.0, ctx.attempt()));
            next.run().await?;
            record(format!("{} out {}", self.0, ctx.attempt()));
            Ok(())
        })
    }
}

/// 每条记录的第一次 attempt 以 503 拒绝，模拟依赖暂不可用。
#[derive(Default)]
struct Gate(Mutex<HashSet<String>>);

impl TaskMiddleware for Gate {
    fn handle<'a>(
        &'a self,
        ctx: &'a TaskCtx,
        next: TaskNext<'a>,
    ) -> TaskFuture<'a, Result<(), AppErr>> {
        Box::pin(async move {
            if self.0.lock().unwrap().insert(ctx.id().to_string()) {
                record(format!("gate refused {}", ctx.attempt()));
                return Err(AppErr::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "tenant database is warming up",
                ));
            }
            next.run().await
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Invoice {
    number: u32,
}

#[task(retry = "at_least_once", name = "middleware.Invoice")]
impl NormalTask for Invoice {
    async fn run(self, ctx: &TaskCtx) -> Result<u32, AppErr> {
        record(format!("handler {}", ctx.attempt()));
        Ok(self.number)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn task_middleware_runs_in_order_and_a_not_executed_refusal_retries_the_attempt() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .task_middleware(Trace("outer"))
        .task_middleware(Gate::default())
        .task_middleware(Trace("inner"))
        .start()
        .await
        .expect("start");
    let handle = running
        .submit(Invoice { number: 42 })
        .await
        .expect("submit");
    let number = handle.output().await.expect("the retried attempt succeeds");
    running.shutdown().await.expect("shutdown");
    assert_eq!(number, 42);
    assert_eq!(
        *TRAIL.lock().unwrap(),
        [
            "outer in 0",
            "gate refused 0",
            "outer in 1",
            "inner in 1",
            "handler 1",
            "inner out 1",
            "outer out 1"
        ]
    );
}
