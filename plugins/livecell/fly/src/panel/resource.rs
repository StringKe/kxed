use super::{routes, Entry, Panel, Visibility};
use crate::{
    CreatePage, EditPage, ListPage, ResourceContract, ResourceOperation, ResourceRoutes, ViewPage,
};
use kxed_livecell_sdui::{ComponentBox, LiveError, MountCtx};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum PageKind {
    List,
    Create,
    View,
    Edit,
}

impl Panel {
    pub fn resource<R, F>(mut self, factory: F) -> Self
    where
        R: ResourceContract,
        F: Fn() -> R + Send + Sync + 'static,
    {
        let declared = R::routes();
        let routes = ResourceRoutes::new(routes::join(&self.base, declared.base()))
            .with_id_param(declared.id_param());
        let factory = Arc::new(factory);
        let source = factory.clone();
        let visibility: Visibility = Arc::new(move |viewer| {
            let resource = source();
            // 只有可重试失败才让整次导航裁决失败；拒绝与找不到是终局，只隐藏这一条。
            Box::pin(async move {
                match resource.access(&viewer, None).await {
                    Ok(access) => Ok(access.allows(ResourceOperation::List)),
                    Err(error) if error.is_retryable() => Err(error.to_string()),
                    Err(_) => Ok(false),
                }
            })
        });
        let label: super::Label = Arc::new(|ctx: &MountCtx<'_>| R::localized_plural_label(ctx));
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
                icon: matches!(kind, PageKind::List)
                    .then(R::navigation_icon)
                    .flatten(),
                visible: matches!(kind, PageKind::List).then(|| visibility.clone()),
                crumb,
                factory: Arc::new(move |context| {
                    let bound = routes.bind(context).ok_or_else(|| {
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
