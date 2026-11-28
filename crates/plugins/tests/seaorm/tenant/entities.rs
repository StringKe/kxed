use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, StatusCode};
use kxed_plugins::seaorm::audit::{self, ActorIdKind};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use kxed_plugins::seaorm::tenant::TenantId;
use std::sync::Arc;

/// 字符串租户列。
pub mod order {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::tenant(column = "tenant_id")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_tenant_orders")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    pub fn draft(id: i64, title: &str) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            ..Default::default()
        }
    }
}

/// 整数租户列：身份里的租户字符串按规范写法转成 `i64`。
pub mod invoice {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::tenant(column = "tenant_id")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_tenant_invoices")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    pub fn draft(id: i64) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set("invoice".to_owned()),
            ..Default::default()
        }
    }
}

/// `#[tenant]` 与 `#[audit]` 叠加：写入同时盖租户与审计章，删除走软删除，`Found` 取 `{ledger}` 参数。
pub mod ledger {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::tenant(column = "tenant_id", param = "ledger")]
    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_tenant_ledgers")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    pub fn draft(id: i64) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set("ledger".to_owned()),
            ..Default::default()
        }
    }
}

/// `#[tenant]` 与 `#[lock_version]` 叠加：版本冲突与跨租户都不写入。
pub mod document {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};

    #[kxed_plugins::seaorm::tenant(column = "tenant_id")]
    #[kxed_plugins::seaorm::lock_version]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_tenant_documents")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
        pub lock_version: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    pub fn draft(id: i64) -> ActiveModel {
        ActiveModel {
            id: Set(id),
            title: Set("draft".to_owned()),
            lock_version: Set(0),
            ..Default::default()
        }
    }
}

const TABLES: [&str; 4] = [
    "kxed_tenant_orders",
    "kxed_tenant_invoices",
    "kxed_tenant_ledgers",
    "kxed_tenant_documents",
];

pub fn tenant(name: &str) -> TenantId {
    TenantId::trusted(name).unwrap()
}

/// 一次请求里的 `AppCtx`：`tenant` 是身份带的租户，`None` 是登录了但不属于任何租户。
pub fn request(tenant: Option<&str>) -> AppCtx {
    let identity = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
    let identity = match tenant {
        Some(tenant) => identity.with_tenant(tenant).unwrap(),
        None => identity,
    };
    let context = RequestContext::new("request", AppState::default());
    context.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(context)
}

pub fn anonymous() -> AppCtx {
    AppCtx::with_request(RequestContext::new("request", AppState::default()))
}

pub fn refusal(error: &AppErr) -> (StatusCode, Option<&str>) {
    (error.status(), error.code())
}

pub const NOT_FOUND: (StatusCode, Option<&str>) = (StatusCode::NOT_FOUND, Some("not_found"));
pub const TENANT_REQUIRED: (StatusCode, Option<&str>) =
    (StatusCode::FORBIDDEN, Some("tenant_required"));

#[cfg(feature = "seaorm-sqlite")]
pub async fn sqlite() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    create(&db).await;
    db
}

#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
pub async fn shared() -> DatabaseConnection {
    let url =
        std::env::var("KXED_TEST_SEAORM_DATABASE_URL").expect("set KXED_TEST_SEAORM_DATABASE_URL");
    assert!(
        url.starts_with("postgres://")
            || url.starts_with("postgresql://")
            || url.starts_with("mysql://")
    );
    Database::connect(url).await.unwrap()
}

pub async fn create(db: &DatabaseConnection) {
    drop_tables(db).await;
    let dialect = kxed_plugins::seaorm::dialect(db).await.unwrap();
    for table in TABLES {
        let mut statement = Table::create();
        statement
            .table(table)
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(64).not_null());
        if table == "kxed_tenant_invoices" {
            statement.col(ColumnDef::new("tenant_id").big_integer().not_null());
        } else {
            statement.col(ColumnDef::new("tenant_id").string_len(64).not_null());
        }
        if table == "kxed_tenant_ledgers" {
            for column in audit::columns(dialect, ActorIdKind::BigInt) {
                statement.col(column);
            }
        }
        if table == "kxed_tenant_documents" {
            statement.col(ColumnDef::new("lock_version").big_integer().not_null());
        }
        db.execute(&statement).await.unwrap();
    }
}

pub async fn drop_tables(db: &DatabaseConnection) {
    for table in TABLES {
        let statement = Table::drop().table(table).if_exists().to_owned();
        db.execute(&statement).await.unwrap();
    }
}
