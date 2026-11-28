//! 一个 Resource 的一组结果：Panel 准入放行列表地址之后，先核对列表权限，放行了才取 `global_search`，每条结果另经 `access(viewer, Some(id))` 核对 `View`。

use super::{BoundGroup, BoundSearcher, Group, Outcome, SearchCall, Searcher};
use crate::fly::{authorize_bounded, ResourceContract, ResourceOperation, ResourceRoutes};
use crate::sdui::{MountCtx, SearchResult, WarnWindow};
use std::sync::{Arc, LazyLock};
use tokio::time::timeout_at;

pub(in crate::fly::panel) fn searcher<R>(
    factory: Arc<dyn Fn() -> R + Send + Sync>,
    routes: ResourceRoutes,
) -> Searcher
where
    R: ResourceContract,
{
    Arc::new(move |ctx: &MountCtx<'_>| {
        let routes = routes.bind_with(|name| ctx.param(name))?;
        let list = routes.index();
        let label = R::localized_plural_label(&ctx.language());
        let factory = factory.clone();
        let bound: BoundSearcher = Arc::new(move |call: SearchCall| {
            let (resource, routes) = (factory(), routes.clone());
            Box::pin(async move { search(resource, routes, call).await })
        });
        Some(BoundGroup {
            list,
            label,
            searchable: R::has_global_search(),
            search: bound,
        })
    })
}

/// 列表权限确认之前不发查询：被拒的 viewer 既不触发 `global_search`，也从耗时上看不出这个 Resource 有没有匹配。
static UNDECIDED: LazyLock<WarnWindow> = LazyLock::new(WarnWindow::default);

/// viewer 不能进这个列表或它不参与时 `Hidden`，列表权限暂时无法确认时 `Undecided`，两者整组连同条数都不出现。
/// 查询失败、超时与记录权限故障是该组失败。
async fn search<R: ResourceContract>(
    resource: R,
    routes: ResourceRoutes,
    call: SearchCall,
) -> Outcome {
    let SearchCall {
        viewer,
        query,
        language,
        deadline,
    } = call;
    match timeout_at(deadline, resource.access(&viewer, None)).await {
        Ok(Ok(access)) if access.allows(ResourceOperation::List) => {}
        Ok(Ok(_)) => return Outcome::Hidden,
        Ok(Err(error)) if !error.is_retryable() => return Outcome::Hidden,
        // 拿不准能不能看时不显示这一组：带名字的失败说明本身就会透露这个 Resource 对他可见。
        Ok(Err(_)) | Err(_) => {
            if let Some(suppressed) = UNDECIDED.admit() {
                tracing::warn!(target: "kxed::livecell", resource = %R::label(), suppressed, "Fly global search skipped a Resource whose list access could not be decided");
            }
            return Outcome::Undecided;
        }
    }
    let label = R::localized_plural_label(&language);
    let failed = |label: String| {
        Outcome::Shown(Group {
            label,
            hits: Err(()),
        })
    };
    let records = match timeout_at(deadline, resource.global_search(&viewer, &query)).await {
        Ok(Ok(None)) => return Outcome::Hidden,
        Ok(Ok(Some(records))) => records,
        Ok(Err(_)) | Err(_) => return failed(label),
    };
    let checks = records.into_iter().take(query.limit()).map(|record| {
        let (resource, viewer, routes, label) = (&resource, &viewer, &routes, &label);
        let language = &language;
        async move {
            let id = R::record_id(&record);
            match resource.access(viewer, Some(&id)).await {
                Ok(access) if access.allows(ResourceOperation::View) => {
                    let title = R::record_label(&R::record_value(&record), language);
                    let id = id.to_string();
                    let title = if title.trim().is_empty() {
                        id.clone()
                    } else {
                        title
                    };
                    Ok(Some(
                        SearchResult::new(title, routes.view(&id)).group(label.clone()),
                    ))
                }
                Ok(_) => Ok(None),
                Err(error) if !error.is_retryable() => Ok(None),
                Err(error) => Err(error),
            }
        }
    });
    match timeout_at(deadline, authorize_bounded(checks)).await {
        Ok(Ok(hits)) => Outcome::Shown(Group {
            label,
            hits: Ok(hits.into_iter().flatten().collect()),
        }),
        Ok(Err(_)) | Err(_) => failed(label),
    }
}
