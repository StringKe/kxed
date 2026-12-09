//! 分页列表与对象级可见性示例：演示 `PageQuery`、`Collection` 与基于身份的可见性过滤。

use super::access::{OPERATOR_ROLE, ROLE_CLAIM};
use kxed::plugins::openapi::{routes, utoipa};
use kxed::prelude::*;

static CATALOG: [(u64, &str, &str); 5] = [
    (1, "1001", "January sales"),
    (2, "1002", "January refunds"),
    (3, "1001", "February sales"),
    (4, "1001", "March sales"),
    (5, "1002", "March refunds"),
];

#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
pub(super) struct Report {
    id: u64,
    owner: String,
    title: String,
}

fn catalog() -> impl Iterator<Item = Report> {
    CATALOG.iter().map(|(id, owner, title)| Report {
        id: *id,
        owner: (*owner).to_owned(),
        title: (*title).to_owned(),
    })
}

fn can_view_report(ctx: &AppCtx, report: &Report) -> bool {
    let Some(identity) = ctx.identity() else {
        return false;
    };
    identity.metadata(ROLE_CLAIM) == Some(OPERATOR_ROLE) || report.owner == identity.subject()
}

pub(super) fn install(app: App) -> App {
    app.routes(|router| {
        router.api(routes!(list)).api(routes!(show));
    })
}

#[utoipa::path(
    get, path = "/reports", tag = "reports",
    params(
        ("page" = Option<u64>, Query, description = "Page number, 1 by default"),
        ("per_page" = Option<u64>, Query, description = "Rows per page, 15 by default and at most 100"),
    ),
    responses(
        (status = 200, description = "One page of the reports the caller may view: {data, meta, links}"),
        (status = 400, description = "page or per_page is out of range (invalid_page)"),
    ),
)]
pub(super) async fn list(ctx: AppCtx, page: PageQuery) -> Result<Collection<Report>, AppErr> {
    let visible: Vec<_> = catalog()
        .filter(|report| can_view_report(&ctx, report))
        .collect();
    let total = u64::try_from(visible.len()).unwrap_or(u64::MAX);
    let skip = usize::try_from(page.offset()).unwrap_or(usize::MAX);
    let take = usize::try_from(page.per_page()).unwrap_or(usize::MAX);
    let rows = visible.into_iter().skip(skip).take(take).collect();
    Ok(Collection::paged(rows, total, &page))
}

#[utoipa::path(
    get, path = "/reports/{id}", tag = "reports",
    params(("id" = u64, Path, description = "Report id")),
    responses(
        (status = 200, body = Report),
        (status = 404, description = "No such report, or the report belongs to someone else"),
    ),
)]
pub(super) async fn show(ctx: AppCtx, Path(id): Path<u64>) -> Result<Json<Report>, AppErr> {
    let report = catalog()
        .find(|report| report.id == id && can_view_report(&ctx, report))
        .ok_or_else(AppErr::not_found)?;
    Ok(Json(report))
}
