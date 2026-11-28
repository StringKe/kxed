use crate::storage_contract::{contract_cases, Store};
use crate::support::Fixture;
use std::future::Future;
use std::sync::Arc;

async fn run<Case, Run>(case: Case)
where
    Case: FnOnce(Store, Store) -> Run,
    Run: Future<Output = ()>,
{
    let fixture = Fixture::new().await;
    let other = fixture.reconnect().await;
    case(Arc::new(fixture.store.clone()), Arc::new(other.clone())).await;
    other.close().await.unwrap();
    fixture.close().await;
}

contract_cases!(
    #[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
    run
);
