use super::access::record_decision_timeout;
use super::{routes, Entry, Panel, Visibility};
use crate::{
    CreatePage, EditPage, ListPage, ResourceContract, ResourceOperation, ResourceRoutes, ViewPage,
};
use kxed_livecell_sdui::{Closure, ComponentBox, LiveError, MountCtx};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

#[derive(Clone, Copy)]
enum PageKind {
    List,
    Create,
    View,
    Edit,
}

impl Panel {
    /// 每次进入页面与每次导航裁决各克隆一份 `resource`，持有的数据库句柄这类状态应是共享句柄。
    pub fn resource<R>(mut self, resource: R) -> Self
    where
        R: ResourceContract + Clone,
    {
        let declared = R::routes();
        let routes = ResourceRoutes::new(routes::join(&self.base, declared.base()))
            .with_id_param(declared.id_param());
        let factory = Arc::new(move || resource.clone());
        let source = factory.clone();
        let (panel, entry) = (self.shared.id.clone(), routes.index_pattern());
        let visibility: Visibility = Arc::new(move |viewer, limit: Duration| {
            let resource = source();
            let (panel, entry) = (panel.clone(), entry.clone());
            // 一次解析的全部可见性回调在同一时刻构造，期限因此从这一批开始算，整段至多一个期限。
            let deadline = Instant::now() + limit;
            // 只有可重试失败才让整次导航裁决失败；拒绝、找不到与到期只隐藏这一条。
            Box::pin(async move {
                let Ok(decision) = timeout_at(deadline, resource.access(&viewer, None)).await
                else {
                    record_decision_timeout(&panel, &entry, limit);
                    return Ok(false);
                };
                match decision {
                    Ok(access) => Ok(access.allows(ResourceOperation::List)),
                    Err(error) if error.is_retryable() => Err(error.to_string()),
                    Err(_) => Ok(false),
                }
            })
        });
        let mut label = super::Label::new(|page| R::localized_plural_label(page));
        label.icon = R::icon().map(Closure::value);
        let account = self
            .shared
            .account_links
            .as_ref()
            .map(|links| links.profile.clone());
        for (kind, path) in [
            (PageKind::List, routes.index_pattern()),
            (PageKind::Create, routes.create_pattern()),
            (PageKind::View, routes.view_pattern()),
            (PageKind::Edit, routes.edit_pattern()),
        ] {
            let crumb = matches!(kind, PageKind::Edit).then(|| view_crumb::<R>(routes.clone()));
            let routes = routes.clone();
            let factory = factory.clone();
            let account = account.clone();
            self.shared.entries.push(Entry {
                path,
                label: matches!(kind, PageKind::List).then(|| label.clone()),
                visible: matches!(kind, PageKind::List).then(|| visibility.clone()),
                crumb,
                factory: Arc::new(move |ctx, _| {
                    let bound = routes.bind(ctx).ok_or_else(|| {
                        LiveError::not_found("Resource route parameter is missing")
                    })?;
                    let resource = factory();
                    Ok(match kind {
                        PageKind::List => {
                            let list = ListPage::with_routes(resource, bound);
                            ComponentBox::new(match &account {
                                Some(account) => list.account_url(account.clone()),
                                None => list,
                            })
                        }
                        PageKind::Create => {
                            ComponentBox::new(CreatePage::with_routes(resource, bound))
                        }
                        PageKind::View => ComponentBox::new(ViewPage::with_routes(resource, bound)),
                        PageKind::Edit => ComponentBox::new(EditPage::with_routes(resource, bound)),
                    })
                }),
            });
        }
        self
    }
}

/// 从详情进入的编辑页在面包屑里补上详情一段，地址带着同一个列表 `return_to`。
fn view_crumb<R: ResourceContract>(routes: ResourceRoutes) -> super::Crumb {
    Arc::new(move |ctx: &MountCtx<'_>| {
        let bound = routes.bind(ctx)?;
        let url = crate::resource::view_return(&bound, bound.id_of(ctx)?, ctx.query())?;
        let resource = R::localized_label(ctx).into();
        let label = crate::i18n::text(ctx, "fly-view-heading", &[("resource", resource)]);
        Some((label, url))
    })
}
