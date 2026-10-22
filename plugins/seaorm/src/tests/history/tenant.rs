//! 带 `#[tenant]` 的历史实体：失败的写入不留日志行，读取只看当前租户。场景都在连接池上执行，不靠调用方的事务。

use crate::audit::{self, ActorIdKind, SqlDialect};
use kxed_core::{StatusCode, TenantId};
use sea_orm::sea_query::{ColumnDef, Expr, Table};
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseConnection, EntityTrait, IntoActiveModel,
};

/// `#[tenant]` 在上面时由它取走 `#[audit(history)]` 与 `#[lock_version]` 一起展开，脱敏列照样登记。
pub(super) mod ledger {
    use sea_orm::entity::prelude::*;

    #[crate::tenant]
    #[crate::audit(history)]
    #[crate::lock_version]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_history_ledgers")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        #[audit(redact)]
        pub account_number: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

pub(super) const LEDGERS: &str = "kxed_history_ledgers";

pub(super) async fn create(db: &DatabaseConnection, dialect: SqlDialect) {
    let mut ledgers = Table::create();
    ledgers
        .table(LEDGERS)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key());
    for name in ["tenant_id", "account_number"] {
        ledgers.col(ColumnDef::new(name).string_len(64).not_null());
    }
    ledgers.col(ColumnDef::new("lock_version").big_integer().not_null());
    for column in audit::columns(dialect, ActorIdKind::BigInt) {
        ledgers.col(column);
    }
    db.execute(&ledgers).await.unwrap();
}

fn tenant(name: &str) -> TenantId {
    TenantId::trusted(name).unwrap()
}

async fn opened(db: &DatabaseConnection, owner: &TenantId) -> ledger::Model {
    let draft = ledger::ActiveModel {
        id: Set(1),
        account_number: Set("0001".to_owned()),
        lock_version: Set(0),
        ..Default::default()
    };
    draft.insert(owner, db).await.unwrap()
}

async fn lines(db: &DatabaseConnection) -> usize {
    let all = crate::audit::history::row::Entity::find().all(db).await;
    all.unwrap().len()
}

/// 租户 B 拿 A 的主键更新：语句命中 0 行回 404，按主键读到的 A 的旧行与写下的日志一起回滚。
pub(super) async fn cross_tenant_update_leaves_no_line(db: &DatabaseConnection) {
    let (a, b) = (tenant("a"), tenant("b"));
    let mut forged = opened(db, &a).await.into_active_model();
    forged.account_number = Set("9999".to_owned());
    let error = forged.update(&b, db).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::NOT_FOUND, "{error}");
    assert_eq!(lines(db).await, 0);
    let history = audit::history_in::<ledger::Entity>(&a, db, 1)
        .await
        .unwrap();
    assert!(history.is_empty(), "{history:?}");
}

/// 版本已被别人改过：409，日志随 UPDATE 一起回滚。
pub(super) async fn version_conflict_leaves_no_line(db: &DatabaseConnection) {
    let a = tenant("a");
    let mut stale = opened(db, &a).await.into_active_model();
    <ledger::Entity as EntityTrait>::update_many()
        .col_expr(ledger::Column::LockVersion, Expr::val(5_i64))
        .exec(db)
        .await
        .unwrap();
    stale.account_number = Set("9999".to_owned());
    let error = stale.update_checked(&a, db).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT, "{error}");
    assert_eq!(lines(db).await, 0);
}

pub(super) async fn history_in_reads_only_the_current_tenant(db: &DatabaseConnection) {
    let (a, b) = (tenant("a"), tenant("b"));
    let mut renamed = opened(db, &a).await.into_active_model();
    renamed.account_number = Set("0002".to_owned());
    renamed.update_checked(&a, db).await.unwrap();

    let own = audit::history_in::<ledger::Entity>(&a, db, 1)
        .await
        .unwrap();
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!(own[0].tenant_id.as_deref(), Some("a"));
    assert_eq!(
        own[0].changes["redacted"],
        serde_json::json!(["account_number"])
    );
    let other = audit::history_in::<ledger::Entity>(&b, db, 1)
        .await
        .unwrap();
    assert!(other.is_empty(), "{other:?}");
}
