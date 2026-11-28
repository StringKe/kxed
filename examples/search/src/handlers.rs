use crate::article::{entity, Article};
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, ModelTrait};
use kxed::plugins::search::{Filter, Scope, SearchRequest, Searchable, Total};
use kxed::prelude::*;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct NewArticle {
    title: String,
    body: String,
    category: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct Created {
    id: i64,
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct ArticleId {
    id: i64,
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct SearchQuery {
    q: String,
    category: Option<String>,
    limit: Option<u32>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct Hit {
    id: i64,
    title: String,
    category: String,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct Results {
    total: Option<u64>,
    items: Vec<Hit>,
    stale: u64,
}

/// 业务行与 outbox 行在同一事务提交，relay 随后把变更写进索引。
#[mutation(name = "articles.create", public, post = "/articles", status = 201)]
pub(crate) async fn create(ctx: &AppCtx, input: NewArticle) -> Result<Created, AppErr> {
    let db = ctx.db()?;
    let search = ctx.search()?;
    let txn = db.begin_write().await?;
    let row = entity::ActiveModel {
        title: Set(input.title),
        body: Set(input.body),
        category: Set(input.category),
        ..Default::default()
    };
    let model = row.insert(&txn).await?;
    search.record::<Article>(&txn, &model).await?;
    txn.commit().await?;
    Ok(Created { id: model.id })
}

/// outbox 只记 key；relay 回读时行已不存在，就从索引删除。
#[mutation(
    name = "articles.remove",
    public,
    delete = "/articles/{id}",
    status = 204
)]
pub(crate) async fn remove(ctx: &AppCtx, input: ArticleId) -> Result<(), AppErr> {
    let db = ctx.db()?;
    let search = ctx.search()?;
    let txn = db.begin_write().await?;
    let Some(model) = Article::find_by_id(input.id).one(&txn).await? else {
        return Err(
            AppErr::new(StatusCode::NOT_FOUND, "article not found").with_code("article_not_found")
        );
    };
    model.delete(&txn).await?;
    search
        .record_change(&txn, Article::INDEX, &input.id.to_string())
        .await?;
    txn.commit().await?;
    Ok(())
}

/// 文章是公开目录，不分租户，所以用 `Scope::global()`；分租户的数据要用 `Scope::tenant`。
#[query(name = "articles.search", public, get = "/articles/search")]
pub(crate) async fn query(ctx: &AppCtx, input: SearchQuery) -> Result<Results, AppErr> {
    let search = ctx.search()?;
    let mut request = SearchRequest::new(Scope::global()).text(input.q);
    if let Some(category) = input.category {
        request = request.filter(Filter::eq("category", category));
    }
    if let Some(limit) = input.limit {
        request = request.page(0, limit);
    }
    let page = search.search::<Article>(request).await?;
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
    Ok(Results {
        total,
        items,
        stale: page.stale,
    })
}
