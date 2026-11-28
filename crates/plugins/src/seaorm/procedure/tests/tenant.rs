use super::{input, offset};
use crate::seaorm::procedure::{AppCtxList, ListSpec};
use crate::seaorm::tenant::insert_in;
use crate::seaorm::{Found, RouteBinding};
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use kxed_runtime::procedure::ProcedureBind;
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, QueryFilter, Select,
};
use std::sync::Arc;

mod tenant_only {
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::tenant(column = "tenant_id")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_procedure_tenant_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod manual_scoped {
    use super::*;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_procedure_manual_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    /// 只覆写 `binding_query`、不覆写 `list_query` 的手写实现，靠默认 `BATCH_BIND = false` 逐条绑定。
    impl RouteBinding for Entity {
        fn binding_query(ctx: &AppCtx, id: i64) -> Result<Select<Self>, AppErr> {
            let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
            let tenant = identity.tenant().ok_or_else(AppErr::forbidden)?;
            Ok(Entity::find_by_id(id).filter(Column::TenantId.eq(tenant)))
        }
    }
}

const TENANT_ITEMS: &str = "kxed_procedure_tenant_items";
const MANUAL_ITEMS: &str = "kxed_procedure_manual_items";
const ITEM_SPEC: ListSpec = ListSpec::new().sort(&["id"]).search(&["title"]);

fn scoped_ctx(state: AppState, tenant: Option<&str>) -> AppCtx {
    let context = RequestContext::new("request", state);
    let identity = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
    let identity = match tenant {
        Some(tenant) => identity.with_tenant(tenant).unwrap(),
        None => identity,
    };
    context.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(context)
}

async fn setup_tables(db: &DatabaseConnection) {
    for table in [TENANT_ITEMS, MANUAL_ITEMS] {
        let mut create = Table::create();
        create
            .table(table)
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("tenant_id").string_len(64).not_null())
            .col(ColumnDef::new("title").string_len(64).not_null());
        db.execute(&create).await.unwrap();
    }
}

/// 仅标 `#[tenant]`（无 `#[audit]`）的实体在 `ctx.list`、`list_query_with_trashed` 与 `Found::bind_many` 中均强制带当前租户条件。
#[tokio::test]
async fn tenant_without_audit_isolates_list_and_bind_many_across_tenants() {
    const { assert!(<tenant_only::Entity as RouteBinding>::BATCH_BIND) };
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    setup_tables(&db).await;

    let acme = crate::seaorm::tenant::TenantId::trusted("acme").unwrap();
    let globex = crate::seaorm::tenant::TenantId::trusted("globex").unwrap();
    for (id, owner, title) in [
        (1_i64, &acme, "acme-1"),
        (2, &acme, "acme-2"),
        (3, &globex, "globex-3"),
    ] {
        let row = tenant_only::ActiveModel {
            id: Set(id),
            title: Set(title.to_owned()),
            ..Default::default()
        };
        insert_in(owner, &*db, row).await.unwrap();
    }

    let acme_ctx = scoped_ctx(running.app_state(), Some("acme"));
    let globex_ctx = scoped_ctx(running.app_state(), Some("globex"));
    let no_tenant_ctx = scoped_ctx(running.app_state(), None);
    let anon_ctx = AppCtx::with_request(RequestContext::new("request", running.app_state()));

    let acme_list = acme_ctx
        .list::<tenant_only::Entity>(
            &input(serde_json::json!({ "sort": [{ "column": "id" }] })),
            &ITEM_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(
        acme_list.data.iter().map(|row| row.id).collect::<Vec<_>>(),
        [1, 2]
    );
    let _ = offset;

    let globex_list = globex_ctx
        .list::<tenant_only::Entity>(
            &input(serde_json::json!({ "sort": [{ "column": "id" }] })),
            &ITEM_SPEC,
        )
        .await
        .unwrap();
    assert_eq!(
        globex_list
            .data
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [3]
    );

    let bound =
        <Found<tenant_only::Entity> as ProcedureBind>::bind_many(&globex_ctx, vec![1, 2, 3])
            .await
            .unwrap();
    assert!(
        bound[0].is_none(),
        "acme row 1 must stay invisible to globex"
    );
    assert!(
        bound[1].is_none(),
        "acme row 2 must stay invisible to globex"
    );
    assert_eq!(bound[2].as_ref().unwrap().title, "globex-3");

    for (ctx, code) in [
        (&no_tenant_ctx, "tenant_required"),
        (&anon_ctx, "unauthorized"),
    ] {
        let list_err = ctx
            .list::<tenant_only::Entity>(&input(serde_json::json!({})), &ITEM_SPEC)
            .await
            .unwrap_err();
        assert_eq!(list_err.code(), Some(code));
        let bind_err = <Found<tenant_only::Entity> as ProcedureBind>::bind_many(ctx, vec![1, 2])
            .await
            .unwrap_err();
        assert_eq!(bind_err.code(), Some(code));
    }

    running.shutdown().await.unwrap();
}

/// 手写 `RouteBinding` 只覆写 `binding_query` 时，默认 `BATCH_BIND = false` 使 `bind_many` 逐条走 `binding_query` 而不跨租户泄露。
#[tokio::test]
async fn manual_route_binding_defaults_to_sequential_bind_many() {
    const { assert!(!<manual_scoped::Entity as RouteBinding>::BATCH_BIND) };
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .plugin(crate::seaorm::SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();
    let db = running.app_state().require::<DatabaseConnection>().unwrap();
    setup_tables(&db).await;

    for (id, tenant, title) in [
        (10_i64, "acme", "secret-a"),
        (11, "acme", "secret-b"),
        (12, "globex", "own"),
    ] {
        let row = manual_scoped::ActiveModel {
            id: Set(id),
            tenant_id: Set(tenant.to_owned()),
            title: Set(title.to_owned()),
        };
        row.insert(&*db).await.unwrap();
    }

    let globex_ctx = scoped_ctx(running.app_state(), Some("globex"));
    let bound =
        <Found<manual_scoped::Entity> as ProcedureBind>::bind_many(&globex_ctx, vec![10, 11, 12])
            .await
            .unwrap();
    assert!(bound[0].is_none());
    assert!(bound[1].is_none());
    assert_eq!(bound[2].as_ref().unwrap().title, "own");

    running.shutdown().await.unwrap();
}
