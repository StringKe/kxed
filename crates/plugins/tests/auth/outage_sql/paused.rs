//! 库进程冻结（`docker pause`）的一组用例，`auth-sql-pause` 轮次按模块路径 `paused::` 选中。

use super::Fault;

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL and KXED_TEST_TASK_DATABASE_CONTAINER of a PostgreSQL, MySQL or TiDB round"]
async fn auth_database_fails_closed_and_recovers_without_reopening() {
    Box::pin(super::scenario(Fault::Pause)).await;
}
