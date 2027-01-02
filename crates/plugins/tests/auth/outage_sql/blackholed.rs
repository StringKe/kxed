//! 网络黑洞的一组用例，`auth-sql-blackhole` 轮次按模块路径 `blackholed::` 选中。

use super::Fault;

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE of a PostgreSQL, MySQL or TiDB round"]
async fn auth_database_fails_closed_and_recovers_without_reopening() {
    Box::pin(super::scenario(Fault::Blackhole)).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL, KXED_TEST_TASK_DATABASE_CONTAINER and KXED_TEST_NETFILTER_IMAGE of a PostgreSQL, MySQL or TiDB round"]
async fn link_of_one_instance_keeps_a_revocation_made_by_another() {
    Box::pin(super::partition::scenario()).await;
}
