use super::{app, count, record, use_log, wait_for};
use kxed::error::Reject;
use kxed::event::{EmitError, Event};
use kxed::limits::MAX_TASK_INPUT_BYTES;
use kxed::prelude::*;
use kxed_runtime::event::EventService;

const SHORT: &str = "kxed.tests.bulky.a";
const LONG: &str = "kxed.tests.bulky.subscriber-with-a-longer-name";

#[event]
pub struct Bulky {
    pub body: Vec<u8>,
}

#[on(Bulky, durable, name = "kxed.tests.bulky.a")]
async fn short_subscriber(event: Bulky) -> std::result::Result<(), AppErr> {
    record("bulky-short", event.body.len() as u64);
    Ok(())
}

#[on(
    Bulky,
    durable,
    name = "kxed.tests.bulky.subscriber-with-a-longer-name"
)]
async fn long_subscriber(event: Bulky) -> std::result::Result<(), AppErr> {
    record("bulky-long", event.body.len() as u64);
    Ok(())
}

/// CBOR 文本串的长度：头部 1 字节，长度 24 起再加 1 字节。
fn text_len(text: &str) -> usize {
    text.len() + if text.len() < 24 { 1 } else { 2 }
}

/// 投递记录是 CBOR map：map 头 1、三个键 `event`、`handler`、`payload` 共 22、payload 字节串头 3；
/// payload 是 `{body: [u8]}`，map 头 1、键 5、数组头 3，body 的每个 0 占 1 字节，所以这个长度下 `handler` 的记录正好等于 Task 输入上限。
fn body_filling(handler: &str) -> usize {
    MAX_TASK_INPUT_BYTES - 35 - text_len(<Bulky as Event>::NAME) - text_len(handler)
}

/// Event 帧上限比 durable 记录的 Task 输入上限大：落在两者之间的载荷能装进一帧，有 durable 订阅者的 `emit` 却整次拒收，两个订阅者都不接纳；载荷缩到最长的记录正好装满时两个订阅者都执行。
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
        .state::<EventService>()
        .expect("event service")
        .emit(Bulky {
            body: vec![0; over],
        })
        .expect("the same payload fits one Event frame");
    let error = running
        .app()
        .emit(Bulky {
            body: vec![0; over],
        })
        .await
        .expect_err("the longer subscriber's record exceeds the Task input limit");
    assert!(
        matches!(error, EmitError::Encode(Reject::TooLarge)),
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
        .emit(Bulky {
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
