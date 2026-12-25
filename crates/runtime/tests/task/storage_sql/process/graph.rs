use super::super::service_support::{settled, until};
use super::super::support::DatabaseFixture;
use super::graph_task::{Pause, ProcessFold, STAGE_PAUSE, WAIT_FOR_JOINER};
use super::worker::{HOLD, ProcessTask, Worker};
use kxed_runtime::task::{TaskHandle, TaskOutcome, TaskService, TaskSettings};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

async fn submit(fixture: &DatabaseFixture, pause: Pause, children: u8) -> TaskHandle<ProcessFold> {
    let producer = TaskService::with_storage(
        TaskSettings::default(),
        Default::default(),
        Arc::new(fixture.store.clone()),
    )
    .await
    .unwrap();
    producer.register_normal::<ProcessTask>().unwrap();
    producer.register_map_reduce::<ProcessFold>().unwrap();
    let task = producer
        .submit(ProcessFold {
            children,
            offset: 10,
            pause,
        })
        .max_result(1024)
        .after(Duration::from_millis(300))
        .await
        .unwrap();
    producer.shutdown().await.unwrap();
    task
}

async fn recover(pause: Pause, signal: &str) {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let task = submit(&fixture, pause, 3).await;
    let mut first = Worker::start(&fixture, directory.path(), 1).await;
    let marker = format!("{}-paused:{}", pause.label(), task.id());
    until(|| first.log().contains(&marker)).await;
    let paused_at = tokio::time::Instant::now();
    if signal == "-STOP" {
        first.pause(&fixture).await;
    } else {
        first.signal(signal);
    }
    let second = Worker::start_survivor(&fixture, directory.path(), 2).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap_or_else(|error| {
            panic!(
                "{} {signal}: {error}; first={} second={}",
                pause.label(),
                first.log(),
                second.log()
            )
        })
        .unwrap();
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!(
            "{} {signal}: {outcome:?}; first={} second={}",
            pause.label(),
            first.log(),
            second.log()
        )
    };
    assert_eq!(summary.offset, 110);
    assert_eq!(
        summary
            .children
            .iter()
            .map(|child| child.0.as_str())
            .collect::<Vec<_>>(),
        vec!["0", "1", "2"]
    );
    if matches!(pause, Pause::Reduce) {
        assert!(!second.log().contains(&format!("map:{}", task.id())));
        assert_eq!(
            summary
                .children
                .iter()
                .map(|child| child.1)
                .collect::<Vec<_>>(),
            vec![1, 1, 1]
        );
    } else {
        assert!(second.log().contains(&format!("map:{}", task.id())));
    }
    if signal == "-STOP" {
        // 业务 sleep 已到期后再恢复：恢复后的进程若还 poll 这一阶段，它必定写下 continued。
        tokio::time::sleep_until(paused_at + STAGE_PAUSE).await;
        first.resume().await;
        assert!(first.child.try_wait().unwrap().is_none());
    }
    assert!(
        !first
            .log()
            .contains(&format!("{}-continued:{}", pause.label(), task.id())),
        "expired graph owner polled a business stage after takeover"
    );
}

#[tokio::test]
async fn killed_mapper_replays_accepted_children_before_and_after_seal() {
    for pause in [Pause::Map, Pause::Sealed] {
        recover(pause, "-KILL").await;
    }
}

#[tokio::test]
async fn killed_reducer_restores_mapper_state_and_the_complete_child_sequence() {
    recover(Pause::Reduce, "-KILL").await;
}

#[tokio::test]
async fn resumed_mapper_and_reducer_are_fenced_before_their_next_business_poll() {
    for pause in [Pause::Sealed, Pause::Reduce] {
        recover(pause, "-STOP").await;
    }
}

/// mapper 每次运行均导致 owner 进程崩溃时，root 至多接管 2 次后结算为 `Lost`，后续进程跳过 mapper。
#[tokio::test]
async fn a_mapper_that_keeps_killing_its_owner_settles_lost_after_bounded_takeovers() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let task = submit(&fixture, Pause::Hang, 1).await;
    let mapped = format!("map:{}", task.id());
    for host in 1..=3 {
        let mut owner = Worker::start(&fixture, directory.path(), host).await;
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !owner.log().contains(&mapped) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        owner.signal("-KILL");
    }
    let last = Worker::start(&fixture, directory.path(), 4).await;
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(outcome.as_ref(), TaskOutcome::Lost), "{outcome:?}");
    assert!(
        !last.log().contains(&mapped),
        "takeovers beyond the bound kept running the mapper"
    );
}

#[tokio::test]
async fn joining_process_executes_children_while_the_mapper_holds_its_local_slot() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let task = submit(&fixture, Pause::Sealed, 12).await;
    let waiting = directory.path().join(WAIT_FOR_JOINER);
    std::fs::write(&waiting, []).unwrap();
    let hold = directory.path().join(HOLD);
    std::fs::write(&hold, []).unwrap();
    let first = Worker::start_survivor(&fixture, directory.path(), 1).await;
    until(|| {
        first
            .log()
            .contains(&format!("sealed-paused:{}", task.id()))
    })
    .await;
    let second = Worker::start_survivor(&fixture, directory.path(), 2).await;
    until(|| first.log().contains("started:") && second.log().contains("started:")).await;
    std::fs::remove_file(hold).unwrap();
    until(|| second.log().contains("finished:")).await;
    assert!(!first.log().contains("sealed-continued:"));
    std::fs::remove_file(waiting).unwrap();
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
        .await
        .unwrap()
        .unwrap();
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!(summary.offset, 110);
    assert_eq!(summary.children.len(), 12);
    for (ordinal, (key, _)) in summary.children.iter().enumerate() {
        assert_eq!(*key, ordinal.to_string());
    }
    assert_eq!(
        summary
            .children
            .iter()
            .map(|child| child.1)
            .collect::<HashSet<_>>(),
        HashSet::from([1, 2])
    );
    let logs = [first.log(), second.log()];
    let ids = |prefix: &str| {
        let ids: Vec<_> = logs
            .iter()
            .flat_map(|log| log.lines())
            .filter_map(|line| line.strip_prefix(prefix))
            .collect();
        assert_eq!(ids.len(), 12, "{logs:?}");
        ids.into_iter().collect::<HashSet<_>>()
    };
    let completed = ids("finished:");
    assert_eq!(completed.len(), 12);
    assert_eq!(completed, ids("started:"));
}
