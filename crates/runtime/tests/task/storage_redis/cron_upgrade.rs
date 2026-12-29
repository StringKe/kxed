use super::support::Fixture;
use std::sync::Arc;

/// 待认领的 format 2 计划记录在 Redis/Valkey 上的认领、取消落空判定与取消后重建，在两个进程的全部可达交错下按 crates/runtime/docs/TASK-STORAGE.md 的状态机线性化。
#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn every_interleaving_of_format_2_claims_matches_the_schedule_state_machine() {
    let fixture = Fixture::new().await;
    crate::cron_model::check_legacy_claims(Arc::new(fixture.store.clone())).await;
    fixture.close().await;
}
