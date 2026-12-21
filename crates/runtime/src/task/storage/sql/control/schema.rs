use crate::task::storage::sql::driver::Driver;
use crate::task::storage::sql::schema::comments::{inline_comment, table_options};
use crate::task::storage::sql::TaskTables;
use crate::task::storage::TaskStoreError;
use sea_orm::{ConnectionTrait, DatabaseConnection};

pub(in crate::task::storage::sql) fn create_table_ddl(
    driver: &dyn Driver,
    control: &str,
) -> String {
    let dialect = driver.dialect();
    let options = table_options(dialect, "任务队列共享控制与互斥状态表");
    let c = |text: &str| inline_comment(dialect.audit, text);
    format!(
        "CREATE TABLE IF NOT EXISTS {control} (
            namespace VARCHAR(128) NOT NULL{c_ns},
            kind BIGINT NOT NULL{c_kind},
            name VARCHAR(128) NOT NULL{c_name},
            state BIGINT NOT NULL{c_state},
            until_unix_ms BIGINT NOT NULL{c_until},
            payload VARCHAR(2048) NOT NULL{c_payload},
            PRIMARY KEY (namespace, kind, name)
        ){options}",
        c_ns = c("任务存储隔离命名空间"),
        c_kind = c("控制项类型编码（队列暂停、并发覆盖、维护、互斥、限速或唯一键）"),
        c_name = c("控制项名称或资源键"),
        c_state = c("控制项数值状态或计数"),
        c_until = c("控制项过期时间（Unix 毫秒，0 表示永不过期）"),
        c_payload = c("控制项附加配置或序列化载荷"),
    )
}

/// 确保共享控制表存在；表已存在时仅读取系统目录，不执行 DDL。
pub(in crate::task::storage::sql) async fn ensure(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    tables: &TaskTables,
) -> Result<(), TaskStoreError> {
    let control = tables.control.as_str();
    if exists(database, driver, control).await? {
        return Ok(());
    }
    let statement = create_table_ddl(driver, control);
    if let Err(error) = database.execute_unprepared(&statement).await {
        // IF NOT EXISTS 不排除并发首次创建时的系统目录冲突，复查到表已存在即视为成功。
        if !exists(database, driver, control).await? {
            return Err(crate::task::storage::backend::unavailable(error));
        }
    }
    Ok(())
}

async fn exists(
    database: &DatabaseConnection,
    driver: &dyn Driver,
    control: &str,
) -> Result<bool, TaskStoreError> {
    super::super::schema::catalog::objects_complete(
        database,
        driver,
        &[control],
        std::iter::empty(),
    )
    .await
}
