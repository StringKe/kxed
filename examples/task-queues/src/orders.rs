//! 下单与扣款同成同败：订单行、`ChargeCard` 与 `OrderPlaced` 写在同一个 `begin_write` 事务里，回滚则扣款与事件都不存在。
//! 没写 `tasks.storage.url`，Task 存储沿用 `database.url` 指向的业务库，`.within(&txn)` 因此能加入这个事务。

use crate::jobs::ChargeCard;
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::MigrationLock;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

pub(crate) mod entity {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "orders")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[event]
pub(crate) struct OrderPlaced {
    pub(crate) order: u64,
}

pub(crate) async fn place_order(
    ctx: AppCtx,
    Path(order): Path<u64>,
) -> Result<(StatusCode, Json<Value>), AppErr> {
    let id = i64::try_from(order).map_err(|_| AppErr::bad_request("order id is out of range"))?;
    let txn = ctx.db()?.begin_write().await?;
    entity::ActiveModel { id: Set(id) }.insert(&txn).await?;
    let charge = ctx.submit(ChargeCard { order }).within(&txn).await?;
    ctx.emit(OrderPlaced { order }).within(&txn).await?;
    txn.commit().await?;
    Ok((StatusCode::CREATED, Json(json!({ "task_id": charge.id() }))))
}

/// 多个进程同时首启时只有取得锁的进程建表。
pub(crate) fn lock() -> MigrationLock {
    MigrationLock::new("task_queues.migrations")
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateOrders)]
    }
}

struct CreateOrders;

impl MigrationName for CreateOrders {
    fn name(&self) -> &str {
        "m20261013_000001_create_orders"
    }
}

#[async_trait]
impl MigrationTrait for CreateOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager
            .create_table(schema.create_table_from_entity(entity::Entity))
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(entity::Entity).to_owned())
            .await
    }
}
