//! `Found<E>` 路由模型绑定：`#[tenant]` 实体只绑定当前租户的行，多参数路由按 `PARAM` 取参数，审计实体默认不绑定软删除行。

use crate::entities::{ledger, order, tenant, NOT_FOUND, TENANT_REQUIRED};
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, RequestContext, StatusCode};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use kxed_plugins::seaorm::tenant::{insert_in, TenantScoped};
use kxed_plugins::seaorm::{audit, Found, FoundWithTrashed};
use std::sync::Arc;
use tower::ServiceExt;

mod team {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_found_teams")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl kxed_plugins::seaorm::RouteBinding for Entity {
        const PARAM: Option<&'static str> = Some("team");
    }
}

mod note {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_found_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}

    impl kxed_plugins::seaorm::RouteBinding for Entity {
        const PARAM: Option<&'static str> = Some("note");
    }
}

async fn show_order(Found(order): Found<order::Entity>) -> String {
    order.title
}

async fn show_note(Found(team): Found<team::Entity>, Found(note): Found<note::Entity>) -> String {
    format!("{} / {}", team.title, note.title)
}

async fn show_single_note(Found(note): Found<note::Entity>) -> String {
    note.title
}

async fn show_ledger(Found(ledger): Found<ledger::Entity>) -> String {
    ledger.id.to_string()
}

async fn show_trashed(FoundWithTrashed(ledger): FoundWithTrashed<ledger::Entity>) -> String {
    ledger.id.to_string()
}

/// 每个请求带上 handler 看到的 `RequestContext`：state 里只有这个连接，身份按 `tenant` 决定是否带租户。
async fn get_as(db: &DatabaseConnection, tenant: Option<&str>, uri: &str) -> (StatusCode, String) {
    let state = AppState::with_framework_state(db.clone()).unwrap();
    let context = RequestContext::new("request", state);
    let identity = Identity::new(GuardName::new("user").unwrap(), "7", "test").unwrap();
    let identity = match tenant {
        Some(tenant) => identity.with_tenant(tenant).unwrap(),
        None => identity,
    };
    context.set_identity(Arc::new(identity)).unwrap();
    let router = Router::new()
        .route("/orders/{order}", get(show_order))
        .route("/teams/{team}/orders/{order}", get(show_order))
        .route("/teams/{team}/notes/{note}", get(show_note))
        .route("/notes/{id}", get(show_single_note))
        .route("/teams/{team}/memos/{id}", get(show_single_note))
        .route("/teams/{team}/ledgers/{ledger}", get(show_ledger))
        .route("/teams/{team}/ledgers/{ledger}/trashed", get(show_trashed));
    let request = Request::builder()
        .uri(uri)
        .extension(context)
        .body(Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

pub async fn found_binds_only_rows_of_the_current_tenant(db: &DatabaseConnection) {
    insert_in(&tenant("acme"), db, order::draft(1, "acme order"))
        .await
        .unwrap();
    insert_in(&tenant("globex"), db, order::draft(2, "globex order"))
        .await
        .unwrap();
    assert_eq!(
        get_as(db, Some("acme"), "/orders/1").await,
        (StatusCode::OK, "acme order".to_owned())
    );
    for uri in ["/orders/2", "/orders/99"] {
        let (status, body) = get_as(db, Some("acme"), uri).await;
        assert_eq!(status, NOT_FOUND.0, "{uri}: {body}");
        assert!(body.contains("\"not_found\""), "{uri}: {body}");
        assert!(!body.contains("globex"), "{uri}: {body}");
    }
    let (status, body) = get_as(db, Some("acme"), "/orders/abc").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.contains("\"invalid_path\""), "{body}");
    let (status, body) = get_as(db, None, "/orders/1").await;
    assert_eq!(status, TENANT_REQUIRED.0, "{body}");
    assert!(body.contains("\"tenant_required\""), "{body}");
}

/// 没有声明 `PARAM` 的实体在多参数路由上 500，不猜取哪一个参数。
pub async fn found_refuses_to_guess_among_several_path_parameters(db: &DatabaseConnection) {
    insert_in(&tenant("acme"), db, order::draft(1, "acme order"))
        .await
        .unwrap();
    let (status, body) = get_as(db, Some("acme"), "/teams/1/orders/1").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.contains("\"invalid_path\""), "{body}");
    assert!(!body.contains("acme order"), "{body}");
}

/// 同一 handler 的两个 `Found` 各取自己的参数：`team` 若也取 `{note}`，`/teams/3/notes/5` 会找 5 号团队而 404。
/// 声明了 `PARAM` 的实体在参数名不同的单参数路由上取唯一参数，在不含该名字的多参数路由上 500。
pub async fn found_binds_each_entity_by_its_declared_parameter(db: &DatabaseConnection) {
    let tables = ["kxed_found_teams", "kxed_found_notes"];
    for table in tables {
        let drop = Table::drop().table(table).if_exists().to_owned();
        db.execute(&drop).await.unwrap();
        let mut create = Table::create();
        create
            .table(table)
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(64).not_null());
        db.execute(&create).await.unwrap();
    }
    let red = team::ActiveModel {
        id: Set(3),
        title: Set("red".to_owned()),
    };
    red.insert(db).await.unwrap();
    let five = note::ActiveModel {
        id: Set(5),
        title: Set("five".to_owned()),
    };
    five.insert(db).await.unwrap();

    assert_eq!(
        get_as(db, None, "/teams/3/notes/5").await,
        (StatusCode::OK, "red / five".to_owned())
    );
    let (status, body) = get_as(db, None, "/teams/5/notes/3").await;
    assert_eq!(status, NOT_FOUND.0, "{body}");
    assert_eq!(
        get_as(db, None, "/notes/5").await,
        (StatusCode::OK, "five".to_owned())
    );
    let (status, body) = get_as(db, None, "/teams/3/memos/5").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.contains("\"invalid_path\""), "{body}");
    for table in tables {
        let drop = Table::drop().table(table).if_exists().to_owned();
        db.execute(&drop).await.unwrap();
    }
}

/// `#[tenant]` 加 `#[audit]` 的实体：软删除行对 `Found` 是 404，`FoundWithTrashed` 取得到，两者都只看当前租户。
pub async fn found_skips_soft_deleted_rows_of_audited_entities(db: &DatabaseConnection) {
    let acme = tenant("acme");
    for id in [1, 2] {
        insert_in(&acme, db, ledger::draft(id)).await.unwrap();
    }
    let first = ledger::Entity::tenant_condition(&acme)
        .unwrap()
        .add(ledger::Column::Id.eq(1_i64));
    let deleted = audit::soft_delete::<ledger::Entity>(db, first)
        .await
        .unwrap();
    assert_eq!(deleted.rows_affected, 1);

    let (status, body) = get_as(db, Some("acme"), "/teams/9/ledgers/1").await;
    assert_eq!(status, NOT_FOUND.0, "{body}");
    assert!(body.contains("\"not_found\""), "{body}");
    assert_eq!(
        get_as(db, Some("acme"), "/teams/9/ledgers/2").await,
        (StatusCode::OK, "2".to_owned())
    );
    assert_eq!(
        get_as(db, Some("acme"), "/teams/9/ledgers/1/trashed").await,
        (StatusCode::OK, "1".to_owned())
    );
    let (status, body) = get_as(db, Some("globex"), "/teams/9/ledgers/1/trashed").await;
    assert_eq!(status, NOT_FOUND.0, "{body}");
}
