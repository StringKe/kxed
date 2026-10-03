use crate::article::{entity, Article};
use kxed::axum::http::StatusCode;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, DatabaseConnection, EntityTrait, ModelTrait,
    TransactionTrait,
};
use kxed::plugins::search::{Filter, Scope, Search, SearchError, SearchRequest, Searchable, Total};
use kxed::prelude::*;
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct NewArticle {
    title: String,
    body: String,
    category: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Created {
    id: i64,
}

#[derive(Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct SearchQuery {
    q: String,
    category: Option<String>,
    limit: Option<u32>,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Hit {
    id: i64,
    title: String,
    category: String,
}

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Results {
    total: Option<u64>,
    items: Vec<Hit>,
    stale: u64,
}

/// 业务行与 outbox 行在同一事务提交，relay 随后把变更写进索引。
pub(crate) async fn create(
    ctx: AppCtx,
    Json(input): Json<NewArticle>,
) -> Result<(StatusCode, Json<Created>), AppErr> {
    let (db, search) = handles(&ctx)?;
    let txn = db.begin().await.map_err(database)?;
    let row = entity::ActiveModel {
        title: Set(input.title),
        body: Set(input.body),
        category: Set(input.category),
        ..Default::default()
    };
    let model = row.insert(&txn).await.map_err(database)?;
    search
        .record::<Article, _>(&txn, &model)
        .await
        .map_err(search_failure)?;
    txn.commit().await.map_err(database)?;
    Ok((StatusCode::CREATED, Json(Created { id: model.id })))
}

/// outbox 只记 key；relay 回读时行已不存在，就从索引删除。
pub(crate) async fn remove(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let (db, search) = handles(&ctx)?;
    let txn = db.begin().await.map_err(database)?;
    let Some(model) = Article::find_by_id(id).one(&txn).await.map_err(database)? else {
        return Err(
            AppErr::new(StatusCode::NOT_FOUND, "article not found").with_code("article_not_found")
        );
    };
    model.delete(&txn).await.map_err(database)?;
    search
        .record_change(&txn, Article::INDEX, &id.to_string())
        .await
        .map_err(search_failure)?;
    txn.commit().await.map_err(database)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 文章是公开目录，不分租户，所以用 `Scope::global()`；分租户的数据要用 `Scope::tenant`。
pub(crate) async fn query(
    ctx: AppCtx,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Results>, AppErr> {
    let (_, search) = handles(&ctx)?;
    let mut request = SearchRequest::new(Scope::global()).text(query.q);
    if let Some(category) = query.category {
        request = request.filter(Filter::eq("category", category));
    }
    if let Some(limit) = query.limit {
        request = request.page(0, limit);
    }
    let page = search
        .search::<Article>(request)
        .await
        .map_err(search_failure)?;
    let total = match page.total {
        Total::Exact(count) => Some(count),
        Total::AtLeast(_) | Total::Unknown => None,
    };
    let items = page
        .models
        .into_iter()
        .map(|model| Hit {
            id: model.id,
            title: model.title,
            category: model.category,
        })
        .collect();
    Ok(Json(Results {
        total,
        items,
        stale: page.stale,
    }))
}

fn handles(ctx: &AppCtx) -> Result<(Arc<DatabaseConnection>, Arc<Search>), AppErr> {
    let db = ctx
        .state::<DatabaseConnection>()
        .ok_or_else(|| AppErr::message("database unavailable"))?;
    let search = ctx
        .state::<Search>()
        .ok_or_else(|| AppErr::message("search unavailable"))?;
    Ok((db, search))
}

/// 数据库错误文本可能含表名与连接信息，不写进响应。
fn database(_: kxed::plugins::seaorm::sea_orm::DbErr) -> AppErr {
    AppErr::message("database error").with_code("database_error")
}

fn search_failure(error: SearchError) -> AppErr {
    match error {
        SearchError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "search unavailable")
                .with_code("search_unavailable")
        }
        SearchError::InvalidRequest(message) => {
            AppErr::new(StatusCode::BAD_REQUEST, message).with_code("search_invalid_request")
        }
        _ => AppErr::message("search failed").with_code("search_failed"),
    }
}
