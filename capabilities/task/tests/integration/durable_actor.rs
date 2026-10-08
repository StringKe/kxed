use crate::support;

use kxed_core::audit::{as_actor, Actor};
use kxed_task::storage::TaskStoreError;
use kxed_task::{
    CronOccurrence, CronOccurrenceCursor, CronReadError, CronSchedule, InstanceTrigger,
    TaskOptions, TaskOutcome, TaskSpec, TaskSubmitError,
};
use std::time::Duration;
use support::actor::{
    admin, mapped_as, view, ActorTree, ActorView, MapScope, WhoRuns, ACTOR_TREE_VIEWS,
};
use support::durable::{durable, settled};

async fn first_occurrence<T: TaskSpec>(handle: &kxed_task::CronHandle<T>) -> CronOccurrence<T> {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            match handle.occurrences(CronOccurrenceCursor::Start, 32).await {
                Ok(mut records) if !records.is_empty() => return records.remove(0),
                Ok(_)
                | Err(CronReadError::Storage(
                    TaskStoreError::Unavailable | TaskStoreError::Overloaded,
                )) => {}
                Err(error) => panic!("{error:?}"),
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

fn both(actor: &Actor) -> TaskOutcome<(ActorView, ActorView), String> {
    TaskOutcome::Succeeded((view(actor), view(actor)))
}

#[tokio::test]
async fn a_claimed_task_and_its_stored_graph_run_as_the_submitter() {
    let durable = durable().await;
    let service = &durable.service;

    let normal = as_actor(
        admin(),
        service.submit(
            WhoRuns,
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(1_024),
        ),
    )
    .await
    .unwrap();
    let tree = as_actor(
        admin(),
        service.submit(
            ActorTree::default(),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(4_096),
        ),
    )
    .await
    .unwrap();

    assert_eq!(settled(&normal).await.unwrap().as_ref(), &both(&admin()));
    assert_eq!(
        settled(&tree).await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![view(&admin()); ACTOR_TREE_VIEWS])
    );
    service.shutdown().await.unwrap();
}

/// 持久 dispatcher 在 `scheduler` 作用域里领取；mapper 看到提交者只能来自 Map runner 自己的包装。
#[tokio::test]
async fn a_claimed_map_mapper_runs_as_the_submitter() {
    let durable = durable().await;
    let service = &durable.service;

    let handle = as_actor(
        admin(),
        service.submit(
            MapScope,
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(1_024),
        ),
    )
    .await
    .unwrap();

    assert_eq!(
        settled(&handle).await.unwrap().as_ref(),
        &mapped_as(&admin())
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_stored_cron_occurrence_runs_as_cron_rather_than_its_registrant() {
    let durable = durable().await;
    let service = &durable.service;
    let schedule = as_actor(
        admin(),
        service.schedule_cron(
            WhoRuns,
            CronSchedule::parse("* * * * * *").unwrap(),
            TaskOptions::default().with_max_result(1_024),
        ),
    )
    .await
    .unwrap();

    let occurrence = first_occurrence(&schedule).await;

    assert_eq!(
        settled(occurrence.handle()).await.unwrap().as_ref(),
        &both(&Actor::cron())
    );
    schedule.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// 默认 actor id 列是 BIGINT：不能无损写入的 subject 在提交时拒绝，不静默记成零值。
#[tokio::test]
async fn a_submitter_that_does_not_fit_the_actor_id_column_is_rejected() {
    let durable = durable().await;
    let service = &durable.service;
    let named = Actor::new("admin", "alice").unwrap();

    let submitted = as_actor(
        named,
        service.submit(
            WhoRuns,
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(1_024),
        ),
    )
    .await;

    assert!(matches!(
        submitted,
        Err(TaskSubmitError::Storage(TaskStoreError::InvalidRecord))
    ));
    service.shutdown().await.unwrap();
}
