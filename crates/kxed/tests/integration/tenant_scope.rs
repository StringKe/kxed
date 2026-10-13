//! 只依赖 facade 的应用经真实 App、`AuthPlugin` 与 `SeaOrmPlugin` 使用 `#[kxed::tenant]` 与 `tenant_route`：
//! 路径租户与身份不符在 handler 之前拒绝，读写都只落在身份的租户里。

use kxed::plugins::auth::{
    AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
    MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed::plugins::seaorm::sea_orm::{ActiveValue::Set, ConnectionTrait, EntityTrait, QueryOrder};
use kxed::plugins::seaorm::{DatabaseConnection, SeaOrmPlugin};
use kxed::prelude::*;
use kxed::tenant::{delete_in, insert_in};

mod note {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed::tenant(column = "tenant_id")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "tenant_notes")]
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

struct Active;

impl AuthSessionValidator for Active {
    async fn valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

#[derive(Deserialize)]
struct NoteInput {
    id: i64,
    title: String,
    tenant_id: String,
}

async fn index(ctx: AppCtx) -> Result<String, AppErr> {
    let db = ctx.db()?;
    let notes = note::Entity::scoped(&ctx)?
        .order_by_asc(note::Column::Id)
        .all(&*db)
        .await?;
    Ok(notes
        .into_iter()
        .map(|note| format!("{}:{}", note.tenant_id, note.title))
        .collect::<Vec<_>>()
        .join(","))
}

async fn store(ctx: AppCtx, Json(input): Json<NoteInput>) -> Result<String, AppErr> {
    let db = ctx.db()?;
    let model = note::ActiveModel {
        id: Set(input.id),
        title: Set(input.title),
        tenant_id: Set(input.tenant_id),
    };
    Ok(insert_in(&ctx, &*db, model).await?.tenant_id)
}

async fn destroy(ctx: AppCtx, Path((_, id)): Path<(String, i64)>) -> Result<StatusCode, AppErr> {
    let db = ctx.db()?;
    let model = note::ActiveModel {
        id: Set(id),
        ..Default::default()
    };
    delete_in(&ctx, &*db, model).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn current(tenant: CurrentTenant) -> String {
    tenant.as_str().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tenant_routes_and_scoped_entities_keep_tenants_apart() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("tenants.sqlite").display()
    );
    let config = crate::ephemeral::config()
        .with_override("database.url", url)
        .unwrap();
    let running = App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Active))
        .routes(|router| {
            router
                .get("/tenant", current)
                .group("/tenants/{tenant}", |tenant| {
                    tenant
                        .layer(tenant_route("tenant"))
                        .get("/notes", index)
                        .post("/notes", store)
                        .delete("/notes/{id}", destroy);
                });
            router.group("/teams/{team}", |team| {
                team.layer(tenant_route("tenant")).get("/notes", index);
            });
        })
        .start()
        .await
        .expect("start");
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let table = Table::create()
        .table("tenant_notes")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("tenant_id").string_len(64).not_null())
        .col(ColumnDef::new("title").string_len(64).not_null())
        .to_owned();
    db.execute(&table).await.unwrap();

    let guards = running.require_state::<AuthGuards>().unwrap();
    let sessions = guards.get("user").expect("default guard").clone();
    let mut tokens = Vec::new();
    for principal in [
        AuthPrincipal::new("7").with_tenant("acme"),
        AuthPrincipal::new("8").with_tenant("globex"),
        AuthPrincipal::new("9"),
    ] {
        let issued = sessions
            .issue_token(principal, LoginOptions::default())
            .await
            .unwrap();
        tokens.push(issued.token.expose_secret().to_owned());
    }
    let (acme, globex, tenantless) = (tokens[0].as_str(), tokens[1].as_str(), tokens[2].as_str());
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let base = format!("http://{}", running.http_addr());
    let send =
        |method: &'static str, path: &'static str, token: &str, body: Option<serde_json::Value>| {
            let mut request = client
                .request(method.parse().unwrap(), format!("{base}{path}"))
                .bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            async move {
                let response = request.send().await.expect("response");
                (
                    response.status().as_u16(),
                    response.text().await.expect("body"),
                )
            }
        };
    let note = |id: i64, title: &str| {
        Some(serde_json::json!({"id": id, "title": title, "tenant_id": "globex"}))
    };

    // 请求体里的租户被身份的租户覆盖。
    assert_eq!(
        send("POST", "/tenants/acme/notes", acme, note(1, "a")).await,
        (200, "acme".to_owned())
    );
    assert_eq!(
        send("POST", "/tenants/globex/notes", globex, note(2, "g")).await,
        (200, "globex".to_owned())
    );
    assert_eq!(
        send("GET", "/tenants/acme/notes", acme, None).await,
        (200, "acme:a".to_owned())
    );
    assert_eq!(
        send("GET", "/tenants/globex/notes", globex, None).await,
        (200, "globex:g".to_owned())
    );
    assert_eq!(
        send("GET", "/tenant", acme, None).await,
        (200, "acme".to_owned())
    );

    let (status, body) = send("GET", "/tenants/globex/notes", acme, None).await;
    assert_eq!(status, 403);
    assert!(body.contains("tenant_mismatch"), "{body}");
    let (status, body) = send("POST", "/tenants/globex/notes", acme, note(3, "x")).await;
    assert_eq!(status, 403, "refused before the body is used: {body}");
    for path in ["/tenant", "/tenants/acme/notes"] {
        let (status, body) = send("GET", path, tenantless, None).await;
        assert_eq!(status, 403, "{path}");
        assert!(body.contains("tenant_required"), "{path}: {body}");
    }
    let (status, body) = send("GET", "/teams/acme/notes", acme, None).await;
    assert_eq!(status, 500);
    assert!(body.contains("invalid_tenant_route"), "{body}");
    let anonymous = client
        .get(format!("{base}/tenants/acme/notes"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status().as_u16(), 401);

    // 别的租户的行对删除是 404，与主键不存在相同；自己的行照常删除。
    assert_eq!(
        send("DELETE", "/tenants/acme/notes/2", acme, None).await.0,
        404
    );
    assert_eq!(
        send("DELETE", "/tenants/acme/notes/1", acme, None).await.0,
        204
    );
    let rows = note::Entity::find()
        .order_by_asc(note::Column::Id)
        .all(&*db)
        .await
        .unwrap();
    assert_eq!(
        rows.into_iter()
            .map(|row| (row.id, row.tenant_id))
            .collect::<Vec<_>>(),
        vec![(2, "globex".to_owned())]
    );
    running.shutdown().await.expect("shutdown");
}
