use crate::entities::{actor, existing};
use kxed_plugins::seaorm::audit::{self, ActorIdKind, AuditSchemaOptions, within_actor};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Query, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection, EntityTrait,
    IntoActiveModel,
};

const TABLE: &str = "kxed_audit_existing";
const NULLABLE_TABLE: &str = "kxed_audit_nullable_opts";
const STRICT_TABLE: &str = "kxed_audit_strict_opts";

mod nullable_entity {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_nullable_opts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub created_at: DateTimeUtc,
        pub created_by_id: Option<i64>,
        pub created_by_type: Option<String>,
        pub updated_at: DateTimeUtc,
        pub updated_by_id: Option<i64>,
        pub updated_by_type: Option<String>,
        pub deleted_at: Option<DateTimeUtc>,
        pub deleted_by_id: Option<i64>,
        pub deleted_by_type: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

mod strict_entity {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_audit_strict_opts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub created_at: DateTimeUtc,
        pub created_by_id: Option<i64>,
        pub created_by_type: Option<String>,
        pub updated_at: DateTimeUtc,
        pub updated_by_id: Option<i64>,
        pub updated_by_type: Option<String>,
        pub deleted_at: Option<DateTimeUtc>,
        pub deleted_by_id: Option<i64>,
        pub deleted_by_type: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
}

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

    assert!(
        audit::add_columns(db, TABLE, ActorIdKind::BigInt)
            .await
            .is_err()
    );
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

/// 经 `AuditSchemaOptions` 启用可空操作者、自定义列宽与无时间默认后，SeaORM 实体 `Set(None)` 可正常落库；默认非空表仍拒绝 `Set(None)`。
pub async fn columns_with_options_support_nullable_actors(db: &DatabaseConnection) {
    let dialect = kxed_plugins::seaorm::dialect(db).await.unwrap();
    for table in [NULLABLE_TABLE, STRICT_TABLE] {
        let drop = Table::drop().table(table).if_exists().to_owned();
        db.execute(&drop).await.unwrap();
    }

    let options = AuditSchemaOptions::new()
        .with_nullable_actors(true)
        .with_actor_type_len(32)
        .with_timestamp_defaults(false);
    let mut create_nullable = Table::create();
    create_nullable
        .table(NULLABLE_TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null());
    for col in
        audit::columns_with_default_comments_and_options(dialect, ActorIdKind::BigInt, options)
    {
        create_nullable.col(col);
    }
    db.execute(&create_nullable).await.unwrap();

    let ts = audit::now();
    let inserted = nullable_entity::ActiveModel {
        id: Set(1),
        title: Set("system-seed".to_owned()),
        created_at: Set(ts),
        created_by_id: Set(None),
        created_by_type: Set(None),
        updated_at: Set(ts),
        updated_by_id: Set(None),
        updated_by_type: Set(None),
        deleted_at: Set(None),
        deleted_by_id: Set(None),
        deleted_by_type: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    assert_eq!(inserted.created_by_id, None);
    assert_eq!(inserted.created_by_type, None);
    assert_eq!(inserted.updated_by_id, None);
    assert_eq!(inserted.updated_by_type, None);

    let with_actor = nullable_entity::ActiveModel {
        id: Set(2),
        title: Set("actor-row".to_owned()),
        created_at: Set(ts),
        created_by_id: Set(Some(7)),
        created_by_type: Set(Some("admin".to_owned())),
        updated_at: Set(ts),
        updated_by_id: Set(Some(7)),
        updated_by_type: Set(Some("admin".to_owned())),
        deleted_at: Set(None),
        deleted_by_id: Set(None),
        deleted_by_type: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
    assert_eq!(with_actor.created_by_id, Some(7));
    assert_eq!(with_actor.created_by_type.as_deref(), Some("admin"));

    let mut create_strict = Table::create();
    create_strict
        .table(STRICT_TABLE)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null());
    for col in audit::columns(dialect, ActorIdKind::BigInt) {
        create_strict.col(col);
    }
    db.execute(&create_strict).await.unwrap();

    let rejected = strict_entity::ActiveModel {
        id: Set(1),
        title: Set("must-fail".to_owned()),
        created_at: Set(ts),
        created_by_id: Set(None),
        created_by_type: Set(None),
        updated_at: Set(ts),
        updated_by_id: Set(None),
        updated_by_type: Set(None),
        deleted_at: Set(None),
        deleted_by_id: Set(None),
        deleted_by_type: Set(None),
    }
    .insert(db)
    .await;
    assert!(rejected.is_err());

    for table in [NULLABLE_TABLE, STRICT_TABLE] {
        let drop = Table::drop().table(table).if_exists().to_owned();
        db.execute(&drop).await.unwrap();
    }
}
