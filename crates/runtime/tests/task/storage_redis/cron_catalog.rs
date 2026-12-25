use crate::cron_catalog_scenario::{self as scenario, Second};
use crate::service_support::Probe;
use crate::support::Fixture;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{MAX_CRON_SCHEDULE_PAGE, TaskSpec};
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn pages_follow_one_id_order_across_declarations() {
    let fixture = Fixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::pages_follow_one_id_order_across_declarations(store).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn schedules_of_a_removed_declaration_are_listed_as_undeclared() {
    let fixture = Fixture::new().await;
    let writer = Arc::new(fixture.reconnect().await);
    let reader = Arc::new(fixture.reconnect().await);
    scenario::schedules_of_a_removed_declaration(writer, reader).await;
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn schedules_stored_under_an_alias_belong_to_the_renamed_declaration() {
    let fixture = Fixture::new().await;
    let writer = Arc::new(fixture.reconnect().await);
    let reader = Arc::new(fixture.reconnect().await);
    crate::cron_catalog_alias::schedules_stored_under_an_alias_belong_to_the_renamed_declaration(
        writer, reader,
    )
    .await;
    fixture.close().await;
}

/// 按名字筛选时一次脚本只看有限个成员：索引超过一批时多次重发才读完，命中的计划不论排在哪里都列出，没有计划的名字读到末尾得到空页。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_name_filter_reads_past_one_script_batch() {
    let fixture = Fixture::new().await;
    let store: Arc<dyn TaskStore> = Arc::new(fixture.reconnect().await);
    let host = scenario::idle_host(store.clone(), 1).await;
    host.service.register_normal::<Second>().unwrap();
    let probes = scenario::declare(&host.service, 0..600, scenario::probe()).await;
    let seconds = scenario::declare(&host.service, 0..2, Second(1)).await;
    let only = |task: &str| scenario::catalog(Some(&[task]), None, MAX_CRON_SCHEDULE_PAGE);
    assert_eq!(
        scenario::catalog_ids(&store, only(Second::NAME)).await,
        seconds
    );
    assert!(
        scenario::catalog_ids(&store, only("nobody"))
            .await
            .is_empty()
    );
    let first = scenario::catalog_ids(&store, only(Probe::NAME)).await;
    assert_eq!(first, probes[..MAX_CRON_SCHEDULE_PAGE]);
    host.service.shutdown().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn limits_and_cursors_outside_the_data_have_defined_outcomes() {
    let fixture = Fixture::new().await;
    let store = Arc::new(fixture.reconnect().await);
    scenario::limits_and_cursors_outside_the_data_have_defined_outcomes(store).await;
    fixture.close().await;
}
