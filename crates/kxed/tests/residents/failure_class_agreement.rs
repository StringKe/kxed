//! 同一个业务错误经 Task 的 `output()`、`outcome()`、Resident 调用与 `?` 转出的 `AppErr` 得到同一个失败分类。

use kxed::error::FailureClass;
use kxed::http::StatusCode;
use kxed::prelude::*;
use kxed::task::TaskOutcome;

#[derive(Serialize, Deserialize)]
struct FailWith(u16);

fn business(status: u16) -> AppErr {
    AppErr::new(
        StatusCode::from_u16(status).expect("status"),
        "quota service",
    )
    .with_code("quota")
}

#[task(max_input = 64, max_result = 256)]
impl NormalTask for FailWith {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Err(business(self.0))
    }
}

struct Quota;

#[kxed::resident(
    name = "kxed.tests.failure-class-quota",
    max_call = 64,
    max_reply = 256,
    idle = "0s"
)]
impl Resident for Quota {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Quota)
    }
}

#[derive(Serialize, Deserialize)]
struct Reserve(u16);

#[handles]
impl Handles<Reserve> for Quota {
    type Reply = ();

    async fn handle(&mut self, Reserve(status): Reserve, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        Err(business(status))
    }
}

/// 两个状态码证明分类来自业务错误本身，而不是某个入口的固定值。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_business_error_has_one_class_on_every_entry() {
    let running = App::new()
        .config(crate::support::ephemeral())
        .start()
        .await
        .unwrap();
    for (status, expected) in [
        (503, FailureClass::NotExecuted),
        (409, FailureClass::Settled),
    ] {
        let handle = running.submit(FailWith(status)).await.expect("submit");
        let output = handle.output().await.expect_err("the task fails");
        let outcome = handle.outcome().await.expect("outcome");
        let TaskOutcome::Failed(failure) = outcome.as_ref().clone() else {
            panic!("{outcome:?}");
        };
        let call = running
            .resident::<Quota>("quota")
            .call(Reserve(status))
            .await
            .expect_err("the call fails");
        let classes = [
            (output.class(), output.may_have_executed()),
            (failure.class(), failure.may_have_executed()),
            (call.class(), call.may_have_executed()),
        ];
        let converted = [
            AppErr::from(output),
            AppErr::from(failure),
            AppErr::from(call),
        ];
        for ((class, executed), app) in classes.into_iter().zip(converted) {
            assert_eq!(class, expected, "{status}");
            assert_eq!(app.class(), class, "{status}");
            assert_eq!(app.may_have_executed(), executed, "{status}");
            assert_eq!(app.status().as_u16(), status);
            assert_eq!(app.code(), Some("quota"));
        }
    }
    running.shutdown().await.unwrap();
}
