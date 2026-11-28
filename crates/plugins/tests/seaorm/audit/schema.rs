use crate::entities::{actor, existing};
use kxed_plugins::seaorm::audit::{self, within_actor, ActorIdKind};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Query, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel,
};

const TABLE: &str = "kxed_audit_existing";

/// 含有存量数据的业务表追加审计列：存量行写入统一时刻与零值操作者，后续写入正常盖章。
pub async fn add_columns_backfill_an_existing_table(db: &DatabaseConnection) {
    let drop = Table::drop().table(TABLE).if_exists().to_owned();
    db.execute(&drop).await.unwrap();
    let create = Table::create()
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .to_owned();
    db.execute(&create).await.unwrap();
    let insert = Query::insert()
        .into_table(TABLE)
        .columns(["id", "title"])
        .values_panic([1_i64.into(), "seeded".into()])
        .to_owned();
    db.execute(&insert).await.unwrap();

    audit::add_columns(db, TABLE, ActorIdKind::BigInt)
        .await
        .unwrap();

    let row = existing::Entity::find_by_id(1_i64)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.created_at, row.updated_at);
    assert_eq!((row.created_by_id, row.created_by_type.as_str()), (0, ""));
    assert_eq!((row.updated_by_id, row.updated_by_type.as_str()), (0, ""));
    assert_eq!(
        (
            row.deleted_at,
            row.deleted_by_id,
            row.deleted_by_type.as_deref()
        ),
        (None, None, None)
    );

    let mut model = row.into_active_model();
    model.title = Set("renamed".to_owned());
    let updated = within_actor(actor("admin", "42"), model.update(db))
        .await
        .unwrap();
    assert_eq!((updated.created_by_id, updated.updated_by_id), (0, 42));
    db.execute(&drop).await.unwrap();
}

/// 中途有一列冲突时一列都不留，修正冲突后重跑能完整补上。
pub async fn add_columns_is_all_or_nothing(db: &DatabaseConnection) {
    let drop = Table::drop().table(TABLE).if_exists().to_owned();
    db.execute(&drop).await.unwrap();
    let create = Table::create()
        .table(TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .col(ColumnDef::new("updated_at").string_len(64).null())
        .to_owned();
    db.execute(&create).await.unwrap();

    assert!(audit::add_columns(db, TABLE, ActorIdKind::BigInt)
        .await
        .is_err());
    // 带表名限定：SQLite 会把解析不到的裸双引号标识符当成字符串字面量，列不存在也能查询成功。
    let probe = Query::select()
        .column((TABLE, "created_at"))
        .from(TABLE)
        .to_owned();
    assert!(db.query_all(&probe).await.is_err());

    let rename = Table::alter()
        .table(TABLE)
        .rename_column("updated_at", "prior_updated_at")
        .to_owned();
    db.execute(&rename).await.unwrap();
    audit::add_columns(db, TABLE, ActorIdKind::BigInt)
        .await
        .unwrap();
    assert!(db.query_all(&probe).await.is_ok());
    db.execute(&drop).await.unwrap();
}
