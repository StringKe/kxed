use super::{routes, Entry, Panel, Visibility};
use crate::{
    CreatePage, EditPage, ListPage, ResourceContract, ResourceOperation, ResourceRoutes, ViewPage,
};
use kxed_livecell_sdui::LiveComponent;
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
            Box::pin(async move {
                resource
                    .access(viewer, None)
                    .await
                    .map(|access| access.allows(ResourceOperation::List))
                    .map_err(|error| error.to_string())
            })
        });
        for (kind, path) in [
            (PageKind::List, routes.index_pattern()),
            (PageKind::Create, routes.create_pattern()),
            (PageKind::View, routes.view_pattern()),
            (PageKind::Edit, routes.edit_pattern()),
        ] {
            let routes = routes.clone();
            let factory = factory.clone();
            self.shared.entries.push(Entry {
                path,
                label: matches!(kind, PageKind::List).then(R::plural_label),
                visible: matches!(kind, PageKind::List).then(|| visibility.clone()),
                factory: Arc::new(move |context| {
                    let bound = routes
                        .bind(context)
                        .ok_or("Resource route parameter is missing")?;
                    let resource = factory();
                    let page: Box<dyn LiveComponent> = match kind {
                        PageKind::List => Box::new(ListPage::with_routes(resource, bound)),
                        PageKind::Create => Box::new(CreatePage::with_routes(resource, bound)),
                        PageKind::View => Box::new(ViewPage::with_routes(resource, bound)),
                        PageKind::Edit => Box::new(EditPage::with_routes(resource, bound)),
                    };
                    Ok(page)
                }),
            });
        }
        self
    }
}
