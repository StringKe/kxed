//! `Found<E>` 路由模型绑定：`#[tenant]` 实体只绑定当前租户的行，普通实体取路径里最后一个参数作主键。

use crate::entities::{order, tenant, NOT_FOUND, TENANT_REQUIRED};
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, RequestContext, StatusCode};
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use kxed_plugin_seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait};
use kxed_plugin_seaorm::tenant::insert_in;
use kxed_plugin_seaorm::Found;
use std::sync::Arc;
use tower::ServiceExt;

mod note {
    use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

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

    impl kxed_plugin_seaorm::RouteBinding for Entity {}
}

async fn show_order(Found(order): Found<order::Entity>) -> String {
    order.title
}

async fn show_note(Found(note): Found<note::Entity>) -> String {
    note.title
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
        .route("/teams/{team}/notes/{note}", get(show_note));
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

pub async fn found_binds_plain_entities_by_the_last_path_parameter(db: &DatabaseConnection) {
    let drop_notes = Table::drop()
        .table("kxed_found_notes")
        .if_exists()
        .to_owned();
    db.execute(&drop_notes).await.unwrap();
    let mut create = Table::create();
    create
        .table("kxed_found_notes")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null());
    db.execute(&create).await.unwrap();
    note::ActiveModel {
        id: Set(5),
        title: Set("five".to_owned()),
    }
    .insert(db)
    .await
    .unwrap();

    assert_eq!(
        get_as(db, None, "/teams/acme/notes/5").await,
        (StatusCode::OK, "five".to_owned())
    );
    let (status, body) = get_as(db, None, "/teams/5/notes/6").await;
    assert_eq!(status, NOT_FOUND.0, "{body}");
    db.execute(&drop_notes).await.unwrap();
}
