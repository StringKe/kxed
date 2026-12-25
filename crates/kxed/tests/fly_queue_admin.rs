#![cfg(all(feature = "testing", feature = "livecell-fly"))]
//! 应用 start 之后 AppState 里有 `Arc<dyn QueueAdmin>`，它对真实 Task 存储暂停与恢复队列、列出、重放与清除死信。
//! 带 `dead_letter` 的声明要求持久 Task 存储，独立成一个测试二进制，不进内存存储用例所在的全局声明表。

use kxed::plugins::livecell::fly::ResourceErrorKind;
use kxed::plugins::livecell::fly::ops::QueueAdmin;
use kxed::prelude::*;
use kxed::task::TaskSpec as _;
use kxed::testing::{EVENT_LIMIT, TestApp, config};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Debug)]
struct Declined {
    order: u64,
}

#[task(dead_letter, max_input = 64)]
impl NormalTask for Declined {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::bad_request(format!(
            "order {} was declined",
            self.order
        )))
    }
}

fn storage(directory: &std::path::Path) -> ConfigLoader {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("tasks.sqlite").display()
    );
    config()
        .with_override("tasks.storage.url", url.as_str())
        .expect("override")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_published_queue_admin_drives_the_task_storage() {
    let directory = tempfile::tempdir().expect("tempdir");
    let app = TestApp::start(App::new().config(storage(directory.path())))
        .await
        .expect("start");
    let ctx = app.app();
    for order in [1, 2] {
        let handle = ctx.submit(Declined { order }).await.expect("admit");
        let settled = tokio::time::timeout(EVENT_LIMIT, handle.output()).await;
        assert!(settled.expect("the Task settles").is_err());
    }
    let admin = ctx
        .state::<Arc<dyn QueueAdmin>>()
        .expect("published queue admin");

    let page = admin.dead_letters(None, 10).await.expect("dead letters");
    assert_eq!(page.letters.len(), 2);
    assert_eq!(page.next, None);
    let declined = &page.letters[0];
    assert_eq!(declined.name, Declined::NAME);
    assert!(
        declined
            .failure
            .as_deref()
            .is_some_and(|text| text.contains("declined"))
    );
    let first = admin.dead_letters(None, 1).await.expect("first page");
    let cursor = first.next.expect("a second page");
    let second = admin
        .dead_letters(Some(&cursor), 1)
        .await
        .expect("second page");
    assert_eq!(second.letters.len(), 1);
    assert_ne!(second.letters[0].id, first.letters[0].id);

    let replayed = admin.replay(&page.letters[0].id).await.expect("replay");
    assert_ne!(replayed, page.letters[0].id);
    let again = admin.replay(&page.letters[0].id).await.unwrap_err();
    assert_eq!(again.kind(), ResourceErrorKind::NotFound);
    let purged = admin
        .purge(&[page.letters[1].id.clone()])
        .await
        .expect("purge");
    assert_eq!(purged, 1);
    let invalid = admin.replay("not a task id").await.unwrap_err();
    assert_eq!(invalid.kind(), ResourceErrorKind::Invalid);
    let invalid = admin
        .dead_letters(Some("not a cursor"), 10)
        .await
        .unwrap_err();
    assert_eq!(invalid.kind(), ResourceErrorKind::Invalid);

    admin.pause("default").await.expect("pause");
    let queues = admin.queues().await.expect("queues");
    let default = queues.iter().find(|queue| queue.name == "default");
    assert!(default.expect("default queue").paused);
    admin.resume("default").await.expect("resume");
    let queues = admin.queues().await.expect("queues");
    assert!(queues.iter().all(|queue| !queue.paused));
    let missing = admin.pause("no-such-queue").await.unwrap_err();
    assert_eq!(missing.kind(), ResourceErrorKind::NotFound);

    app.shutdown().await.expect("shutdown");
}
