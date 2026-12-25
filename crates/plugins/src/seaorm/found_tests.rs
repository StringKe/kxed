//! `Found<E>`、`FoundOf<E, C>` 与 `RouteBinding::CONNECTION` 的具名数据库连接绑定测试。

use crate::seaorm::{
    AppCtxDatabase, AppCtxList, DATABASE_CONNECTION_MISSING, DatabaseConnectionName, Found,
    FoundOf, ListSpec, SeaOrmPlugin,
};
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::routing::get;
use kxed_core::testing::PluginHarness;
use kxed_core::{RequestContext, StatusCode};
use kxed_runtime::procedure::{ListInput, ProcedureBind};
use sea_orm::ConnectionTrait;
use tower::ServiceExt;

mod plain {
    use crate::seaorm::RouteBinding;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_found_named_visits")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub path: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}

    impl RouteBinding for Entity {
        const BATCH_BIND: bool = true;
    }
}

mod analytics {
    use crate::seaorm::RouteBinding;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_found_named_visits")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub path: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}

    impl RouteBinding for Entity {
        const BATCH_BIND: bool = true;
        const CONNECTION: Option<&'static str> = Some("analytics");
    }
}

struct AnalyticsDb;
impl DatabaseConnectionName for AnalyticsDb {
    const NAME: &'static str = "analytics";
}

struct MissingDb;
impl DatabaseConnectionName for MissingDb {
    const NAME: &'static str = "reports";
}

const VISIT_LIST: ListSpec = ListSpec::new().sort(&["id"]);

async fn send(state: kxed_core::plugin::AppState, uri: &str) -> (StatusCode, String) {
    let router = Router::new()
        .route(
            "/plain/{id}",
            get(|Found(visit): Found<plain::Entity>| async move { visit.path }),
        )
        .route(
            "/analytics/{id}",
            get(|Found(visit): Found<analytics::Entity>| async move { visit.path }),
        )
        .route(
            "/of/{id}",
            get(
                |visit: FoundOf<plain::Entity, AnalyticsDb>| async move { visit.into_inner().path },
            ),
        )
        .route(
            "/missing/{id}",
            get(|visit: FoundOf<plain::Entity, MissingDb>| async move { visit.into_inner().path }),
        );
    let request = Request::builder()
        .uri(uri)
        .extension(RequestContext::new("req", state))
        .body(Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

/// `RouteBinding::CONNECTION` 与 `FoundOf<E, C>` 从具名连接加载行；未指定连接时 `Found<E>` 保持走主库，缺失连接返回 500 `database_connection_missing`。
#[tokio::test]
async fn found_and_found_of_load_entities_from_named_connections() {
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.connections.analytics.url", "sqlite::memory:")
        .plugin(SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = running.app().clone();
    let main = ctx.db().unwrap();
    let other = ctx.db_of("analytics").unwrap();
    for db in [&main, &other] {
        db.execute_unprepared(
            "CREATE TABLE kxed_found_named_visits (id BIGINT PRIMARY KEY, path TEXT NOT NULL)",
        )
        .await
        .unwrap();
    }
    main.execute_unprepared("INSERT INTO kxed_found_named_visits (id, path) VALUES (1, '/main')")
        .await
        .unwrap();
    other
        .execute_unprepared(
            "INSERT INTO kxed_found_named_visits (id, path) VALUES (1, '/analytics-one'), (2, '/analytics-two')",
        )
        .await
        .unwrap();

    let state = running.app_state();
    assert_eq!(
        send(state.clone(), "/plain/1").await,
        (StatusCode::OK, "/main".to_owned())
    );
    assert_eq!(
        send(state.clone(), "/plain/2").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(state.clone(), "/analytics/1").await,
        (StatusCode::OK, "/analytics-one".to_owned())
    );
    assert_eq!(
        send(state.clone(), "/analytics/99").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(state.clone(), "/of/2").await,
        (StatusCode::OK, "/analytics-two".to_owned())
    );
    let (status, body) = send(state, "/missing/1").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert!(body.contains(DATABASE_CONNECTION_MISSING), "{body}");

    let bound = Found::<analytics::Entity>::bind(&ctx, 1).await.unwrap();
    assert_eq!(bound.path, "/analytics-one");
    let many = Found::<analytics::Entity>::bind_many(&ctx, vec![2, 99, 1])
        .await
        .unwrap();
    let paths: Vec<Option<&str>> = many
        .iter()
        .map(|row| row.as_ref().map(|item| item.path.as_str()))
        .collect();
    assert_eq!(
        paths,
        vec![Some("/analytics-two"), None, Some("/analytics-one")]
    );
    assert!(
        Found::<analytics::Entity>::bind_many(&ctx, Vec::new())
            .await
            .unwrap()
            .is_empty()
    );

    let of_one = FoundOf::<plain::Entity, AnalyticsDb>::bind(&ctx, 2)
        .await
        .unwrap();
    assert_eq!(of_one.path, "/analytics-two");
    assert!(format!("{of_one:?}").contains("/analytics-two"));
    assert_eq!(of_one.into_inner().id, 2);
    let of_many = FoundOf::<plain::Entity, AnalyticsDb>::bind_many(&ctx, vec![1, 2])
        .await
        .unwrap();
    assert_eq!(of_many[0].as_ref().unwrap().path, "/analytics-one");
    assert_eq!(of_many[1].as_ref().unwrap().path, "/analytics-two");
    let missing = FoundOf::<plain::Entity, MissingDb>::bind(&ctx, 1)
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Some(DATABASE_CONNECTION_MISSING));

    let listed = ctx
        .list::<analytics::Entity>(&ListInput::default(), &VISIT_LIST)
        .await
        .unwrap();
    assert_eq!(listed.data.len(), 2);
    running.shutdown().await.unwrap();
}
