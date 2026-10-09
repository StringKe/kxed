use super::{app, count, record, use_log, wait_for};
use kxed::limits::MAX_TASK_INPUT_BYTES;
use kxed::prelude::*;

const SHORT: &str = "kxed.tests.bulky.a";
const LONG: &str = "kxed.tests.bulky.subscriber-with-a-longer-name";

#[event]
pub struct Bulky {
    pub body: Vec<u8>,
}

#[on(Bulky, durable, identity = "kxed.tests.bulky.a")]
async fn short_subscriber(event: Bulky) -> std::result::Result<(), AppErr> {
    record("bulky-short", event.body.len() as u64);
    Ok(())
}

#[on(
    Bulky,
    durable,
    identity = "kxed.tests.bulky.subscriber-with-a-longer-name"
)]
async fn long_subscriber(event: Bulky) -> std::result::Result<(), AppErr> {
    record("bulky-long", event.body.len() as u64);
    Ok(())
}

/// 投递记录是 postcard 编码的 identity、version、handler 与 payload；这几个长度下前缀分别占 1、1、1、3 字节，
/// payload 自身是 3 字节长度前缀加 body，所以 body 取这个长度时 `handler` 的记录正好等于 Task 输入上限。
fn body_filling(handler: &str) -> usize {
    MAX_TASK_INPUT_BYTES - <Bulky as Event>::IDENTITY.len() - handler.len() - 9
}

/// 普通 emit 的帧上限比 durable 记录的 Task 输入上限大：落在两者之间的载荷 emit 能过，emit_durable 整次拒收，
/// 两个订阅者都不接纳；载荷缩到最长的记录正好装满时两个订阅者都执行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_payload_over_the_durable_limit_is_rejected_for_every_subscriber() {
    let directory = tempfile::tempdir().expect("tempdir");
    let log = directory.path().join("durable.log");
    use_log(log.clone());
    let running = app(&directory.path().join("tasks.sqlite"), None)
        .start()
        .await
        .expect("start");
    let over = body_filling(SHORT);
    running
        .app()
        .emit(Bulky {
            body: vec![0; over],
        })
        .expect("a plain emit of the same payload fits one Event frame");
    let error = running
        .app()
        .emit_durable(Bulky {
            body: vec![0; over],
        })
        .await
        .expect_err("the longer subscriber's record exceeds the Task input limit");
    assert!(
        matches!(error, EmitDurableError::Encode(Reject::TooLarge)),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains(&MAX_TASK_INPUT_BYTES.to_string()),
        "{message}"
    );
    assert_eq!(
        AppErr::from(error).status(),
        kxed::axum::http::StatusCode::PAYLOAD_TOO_LARGE
    );

    let fits = body_filling(LONG);
    running
        .app()
        .emit_durable(Bulky {
            body: vec![0; fits],
        })
        .await
        .expect("both records fit the Task input limit");
    let fits = fits as u64;
    wait_for(&log, "both subscribers run the payload that fits", |log| {
        count(log, "bulky-short", fits) == 1 && count(log, "bulky-long", fits) == 1
    })
    .await;
    assert_eq!(count(&log, "bulky-short", over as u64), 0);
    assert_eq!(count(&log, "bulky-long", over as u64), 0);
    running.shutdown().await.expect("shutdown");
}
