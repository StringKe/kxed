use crate::storage_contract::{contract_cases, Store};
use crate::support::DatabaseFixture;
use std::future::Future;
use std::sync::Arc;

async fn run<Case, Run>(case: Case)
where
    Case: FnOnce(Store, Store) -> Run,
    Run: Future<Output = ()>,
{
    let fixture = DatabaseFixture::new().await;
    let other = fixture.reconnect().await;
    case(Arc::new(fixture.store.clone()), Arc::new(other)).await;
}

contract_cases!(run);
