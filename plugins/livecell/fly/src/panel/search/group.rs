//! 一个 Resource 的一组结果：先取 `global_search`，参与的再核对列表权限，每条结果另经 `access(viewer, Some(id))` 核对 `View`。

use super::{BoundSearcher, Group, SearchCall, Searcher};
use crate::{authorize_bounded, ResourceContract, ResourceOperation, ResourceRoutes};
use kxed_livecell_sdui::{MountCtx, SearchResult};
use std::sync::Arc;
use tokio::time::timeout_at;

pub(in crate::panel) fn searcher<R>(
    factory: Arc<dyn Fn() -> R + Send + Sync>,
    routes: ResourceRoutes,
) -> Searcher
where
    R: ResourceContract,
{
    Arc::new(move |ctx: &MountCtx<'_>| {
        let routes = routes.bind_with(|name| ctx.param(name))?;
        let factory = factory.clone();
        let bound: BoundSearcher = Arc::new(move |call: SearchCall| {
            let (resource, routes) = (factory(), routes.clone());
            Box::pin(async move { search(resource, routes, call).await })
        });
        Some(bound)
    })
}

/// `None`：不参与，或 viewer 不能进这个列表，整组连同条数都不出现。查询失败、超时与可重试的权限故障是该组失败。
async fn search<R: ResourceContract>(
    resource: R,
    routes: ResourceRoutes,
    call: SearchCall,
) -> Option<Group> {
    let SearchCall {
        viewer,
        query,
        language,
        deadline,
    } = call;
    let found = match timeout_at(deadline, resource.global_search(&viewer, &query)).await {
        Ok(Ok(None)) => return None,
        Ok(Ok(Some(records))) => Some(records),
        Ok(Err(_)) | Err(_) => None,
    };
    let label = R::localized_plural_label(&language);
    let failed = |label: String| {
        Some(Group {
            label,
            hits: Err(()),
        })
    };
    match timeout_at(deadline, resource.access(&viewer, None)).await {
        Ok(Ok(access)) if access.allows(ResourceOperation::List) => {}
        Ok(Ok(_)) => return None,
        Ok(Err(error)) if !error.is_retryable() => return None,
        Ok(Err(_)) | Err(_) => return failed(label),
    }
    let Some(records) = found else {
        return failed(label);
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
        Ok(Ok(hits)) => Some(Group {
            label,
            hits: Ok(hits.into_iter().flatten().collect()),
        }),
        Ok(Err(_)) | Err(_) => failed(label),
    }
}
