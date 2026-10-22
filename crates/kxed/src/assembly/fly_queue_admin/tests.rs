//! 应用 start 之后 AppState 里有 `Arc<dyn QueueAdmin>`，它对真实 Task 存储暂停与恢复队列、列出、重放与清除死信。

use super::merge;
use crate::prelude::*;
use crate::testing::{config, TestApp};
use kxed_core::testing::EVENT_LIMIT;
use kxed_livecell_fly::ops::QueueAdmin;
use kxed_livecell_fly::ResourceErrorKind;
use kxed_task::{QueueState, TaskBacklog, TaskSpec as _};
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
    let ctx: &AppCtx = app.as_ref();
    for order in [1, 2] {
        let handle = ctx.submit(Declined { order }).await.expect("admit");
        let settled = tokio::time::timeout(EVENT_LIMIT, handle.outcome()).await;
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
    assert!(declined
        .failure
        .as_deref()
        .is_some_and(|text| text.contains("declined")));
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

/// 积压按声明所在的队列合计，没有声明认领的名字不计入；声明了却不在队列状态里的队列补一行。
#[test]
fn backlog_is_summed_per_queue_of_the_declaration() {
    let counts = |name: &str, queued: u64, waiting_children: u64| TaskBacklog {
        name: name.to_owned(),
        queued,
        waiting_children,
        unfinished: queued + waiting_children,
        ..TaskBacklog::default()
    };
    let queue_of = |name: &str| match name {
        "mail.send" | "mail.digest" => Some("mail"),
        "report" => Some("reports"),
        _ => None,
    };
    let states = Vec::<QueueState>::new();
    let backlog = vec![
        counts("mail.send", 3, 0),
        counts("mail.digest", 1, 2),
        counts("report", 4, 0),
        counts("renamed.long.ago", 9, 0),
    ];
    let queues = merge(states, backlog, queue_of);
    let summary: Vec<(&str, u64, u64)> = queues
        .iter()
        .map(|queue| (queue.name.as_str(), queue.queued, queue.waiting))
        .collect();
    assert_eq!(summary, [("mail", 4, 2), ("reports", 4, 0)]);
    assert_eq!(queues[0].unfinished(), 6);
}
