use crate::support;

use kxed_task::{
    IdempotencyKey, InstanceTrigger, MapReport, TaskOptions, TaskOutcome, TaskService, TaskSettings,
};
use std::sync::atomic::Ordering;
use support::graph::{
    ChildBehavior, GraphChild, MapPlan, ReducePlan, ReduceSummary, REDUCE_CALLS, REDUCE_TEST,
};

fn options(key: &str, limit: usize) -> TaskOptions {
    TaskOptions::default()
        .with_max_result(limit)
        .with_idempotency_key(IdempotencyKey::new(key).unwrap())
}

#[tokio::test(start_paused = true)]
async fn map_and_map_reduce_duplicates_share_their_root() {
    let _reduce = REDUCE_TEST.lock().await;
    REDUCE_CALLS.store(0, Ordering::Release);
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<GraphChild>().unwrap();
    service.register_map::<MapPlan>().unwrap();
    service.register_map_reduce::<ReducePlan>().unwrap();
    let map = MapPlan {
        children: vec![("map-child".to_owned(), ChildBehavior::Ok(1))],
        seal: true,
        fail_mapper: false,
    };
    let first_map = service
        .submit(map.clone(), InstanceTrigger::Now, options("shared", 512))
        .await
        .unwrap();
    let duplicate_map = service
        .submit(map, InstanceTrigger::Now, options("shared", 512))
        .await
        .unwrap();
    assert_eq!(duplicate_map.id(), first_map.id());
    assert_eq!(
        first_map.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport {
            accepted: 1,
            succeeded: 1,
            attempts: 1,
            ..MapReport::default()
        })
    );

    let reduce = ReducePlan {
        children: vec![("reduce-child".to_owned(), ChildBehavior::Err)],
        seal: true,
        fail_mapper: false,
    };
    let first_reduce = service
        .submit(
            reduce.clone(),
            InstanceTrigger::Now,
            options("shared", 4_096),
        )
        .await
        .unwrap();
    let duplicate_reduce = service
        .submit(reduce, InstanceTrigger::Now, options("shared", 4_096))
        .await
        .unwrap();
    assert_eq!(duplicate_reduce.id(), first_reduce.id());
    assert_eq!(
        first_reduce.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(ReduceSummary {
            keys: vec!["reduce-child".to_owned()],
            states: vec!["failed".to_owned()],
        })
    );
    assert_eq!(REDUCE_CALLS.load(Ordering::Acquire), 1);
    service.shutdown().await.unwrap();
}
