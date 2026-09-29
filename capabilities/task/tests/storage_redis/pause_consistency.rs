use super::support::{admission, claim, Fixture};
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated KXED_TEST_TASK_REDIS_CONTAINER and KXED_TEST_TASK_REDIS_URL"]
async fn cancelled_calls_during_pause_do_not_hide_terminal_records() {
    let container =
        super::pause_scenario::container("KXED_TEST_TASK_REDIS_CONTAINER", "kxed-task-");
    let fixture = Fixture::new().await;
    super::pause_scenario::run(
        Arc::new(fixture.store.clone()),
        Arc::new(fixture.reconnect().await),
        admission,
        claim(1),
        &container,
    )
    .await;
    fixture.close().await;
}
