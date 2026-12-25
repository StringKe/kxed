use super::support::{Article, Fixture, actor, article, tenant};
use kxed_plugins::seaorm::audit::{self, within_actor};
use kxed_plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait};
use kxed_plugins::search::{
    Filter, FilterValue, OperationOutcome, Scope, SearchError, SearchRequest, SortOrder, Total,
    hydrate,
};
use std::ops::Bound;

fn by_views(scope: Scope) -> SearchRequest {
    SearchRequest::new(scope).sort("views", SortOrder::Asc)
}

async fn keys(fixture: &Fixture, request: SearchRequest) -> Vec<String> {
    fixture.search.keys::<Article>(request).await.unwrap().keys
}

fn ids(models: &[article::Model]) -> Vec<i64> {
    models.iter().map(|model| model.id).collect()
}

pub async fn text_matches_within_the_scope(fixture: &Fixture) {
    let page = fixture
        .search
        .search::<Article>(by_views(tenant(1)).text("rust"))
        .await
        .unwrap();
    assert_eq!(ids(&page.models), [1, 2]);
    assert_eq!((page.total, page.stale), (Total::Exact(2), 0));

    let other = keys(fixture, by_views(tenant(2)).text("RUST")).await;
    assert_eq!(other, ["4"]);
    let none = keys(fixture, by_views(tenant(1)).text("isolation")).await;
    assert!(none.is_empty());
}

pub async fn filters_combine_with_and(fixture: &Fixture) {
    let published = by_views(tenant(1)).filter(Filter::eq("status", "published"));
    assert_eq!(keys(fixture, published).await, ["1", "3", "5"]);

    let drafts = by_views(tenant(1)).filter(Filter::any_of("status", ["draft", "archived"]));
    assert_eq!(keys(fixture, drafts).await, ["2"]);

    let range = Filter::range(
        "views",
        Bound::Included(FilterValue::Int(20)),
        Bound::Excluded(FilterValue::Int(50)),
    );
    assert_eq!(
        keys(fixture, by_views(tenant(1)).filter(range)).await,
        ["2", "3"]
    );

    let descending = SearchRequest::new(tenant(1)).sort("views", SortOrder::Desc);
    assert_eq!(keys(fixture, descending).await, ["5", "3", "2", "1"]);
}

pub async fn pages_are_capped(fixture: &Fixture) {
    let hits = fixture
        .search
        .keys::<Article>(by_views(tenant(1)).page(1, 2))
        .await
        .unwrap();
    assert_eq!(
        (hits.keys, hits.total),
        (vec!["2".to_owned(), "3".to_owned()], Total::Exact(4))
    );

    for request in [
        by_views(tenant(1)).page(0, 0),
        by_views(tenant(1)).page(0, 1_001),
        by_views(tenant(1)).page(9_999, 2),
        by_views(tenant(1)).text("x".repeat(1_025)),
        by_views(tenant(1)).filter(statuses(1_001)),
    ] {
        let error = fixture.search.keys::<Article>(request).await.unwrap_err();
        assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
    }
}

fn statuses(count: usize) -> Filter {
    Filter::any_of("status", (0..count).map(|index| format!("status-{index}")))
}

/// 恰好等于上限的请求被接受：单页 1000 条、offset + limit = 10000、1024 字节文本、1000 个 In 值。
pub async fn pages_accept_the_cap(fixture: &Fixture) {
    for request in [
        by_views(tenant(1)).page(0, 1_000),
        by_views(tenant(1)).page(9_000, 1_000),
        by_views(tenant(1)).text("x".repeat(1_024)),
        by_views(tenant(1)).filter(statuses(1_000)),
    ] {
        fixture.search.keys::<Article>(request).await.unwrap();
    }
}

pub async fn scope_is_required_and_whitelisted(fixture: &Fixture) {
    for request in [
        SearchRequest::new(Scope::filters(Vec::new())),
        SearchRequest::new(Scope::tenant("title", "Rust")),
        by_views(tenant(1)).filter(Filter::eq("body", "isolation")),
        by_views(tenant(1)).filter(Filter::any_of("status", Vec::<&str>::new())),
        SearchRequest::new(tenant(1)).sort("title", SortOrder::Asc),
    ] {
        let error = fixture.search.keys::<Article>(request).await.unwrap_err();
        assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
    }
    let everyone = keys(fixture, by_views(Scope::global())).await;
    assert_eq!(everyone, ["1", "2", "3", "4", "5"]);
}

/// 软删除行不回表；内存引擎在重新同步前仍返回它的 key 并计为 stale。
pub async fn soft_deleted_rows_are_not_hydrated(fixture: &Fixture) {
    let delete = audit::soft_delete::<Article>(&*fixture.db, article::Column::Id.eq(1_i64));
    within_actor(actor(), delete).await.unwrap();

    let page = fixture
        .search
        .search::<Article>(by_views(tenant(1)).text("rust"))
        .await
        .unwrap();
    assert_eq!(ids(&page.models), [2]);
    assert_eq!(page.stale, u64::from(fixture.keeps_copies()));

    let deleted = Article::find_by_id(1_i64)
        .one(&*fixture.db)
        .await
        .unwrap()
        .unwrap();
    let outcome = fixture.search.sync::<Article>(&deleted, 2).await.unwrap();
    assert_eq!(outcome, OperationOutcome::Applied);
    assert_eq!(keys(fixture, by_views(tenant(1)).text("rust")).await, ["2"]);
}

pub async fn force_deleted_rows_count_as_stale(fixture: &Fixture) {
    audit::force_delete::<Article>(&*fixture.db, article::Column::Id.eq(3_i64))
        .await
        .unwrap();
    let request = by_views(tenant(1)).filter(Filter::eq("status", "published"));
    let page = fixture.search.search::<Article>(request).await.unwrap();
    assert_eq!(ids(&page.models), [1, 5]);
    assert_eq!(page.stale, u64::from(fixture.keeps_copies()));
}

/// 回表保持调用方给出的顺序；其他租户、不存在与无法解析的 key 都计为 stale。
pub async fn hydrate_keeps_engine_order(fixture: &Fixture) {
    let keys: Vec<String> = ["3", "4", "1", "999", "not-a-number"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let hydrated = hydrate::<Article>(&*fixture.db, &keys, &tenant(1))
        .await
        .unwrap();
    assert_eq!(ids(&hydrated.models), [3, 1]);
    assert_eq!(hydrated.stale, 3);

    let empty = hydrate::<Article>(&*fixture.db, &[], &tenant(1))
        .await
        .unwrap();
    assert!(empty.models.is_empty());
    assert_eq!(empty.stale, 0);
}

pub async fn cjk_text_matches_substrings(fixture: &Fixture) {
    if !fixture.splits_cjk() {
        return;
    }
    assert_eq!(keys(fixture, by_views(tenant(1)).text("搜索")).await, ["5"]);
    assert!(
        keys(fixture, by_views(tenant(2)).text("搜索"))
            .await
            .is_empty()
    );
}
