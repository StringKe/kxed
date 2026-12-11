use super::{routes, Panel};
use crate::fly::{ResourceContract, ResourcePageKind, ResourceRoutes};
use crate::sdui::{ComponentBox, LiveComponent, LiveResult, MountCtx};
use std::sync::Arc;

impl Panel {
    /// 覆写已注册 Resource 的单个 CRUD 页面（对标 Filament `getPages()`）；
    /// 保留原有侧栏导航、权限可见性、面包屑与路由占位，仅替换该路由对应的页面组件工厂。
    /// 调用方可在自定义组件中组合 [`crate::fly::ListPage`] / [`crate::fly::CreatePage`] / [`crate::fly::EditPage`] / [`crate::fly::ViewPage`] 复用默认页，或完全替换实现。
    pub fn resource_page_override<R, C, F>(mut self, kind: ResourcePageKind, factory: F) -> Self
    where
        R: ResourceContract,
        C: LiveComponent,
        F: Fn(&MountCtx<'_>) -> LiveResult<C> + Send + Sync + 'static,
    {
        let declared = R::routes();
        let resolved = ResourceRoutes::new(routes::join(&self.base, declared.base()))
            .with_id_param(declared.id_param());
        let target_path = match kind {
            ResourcePageKind::List => resolved.index_pattern(),
            ResourcePageKind::Create => resolved.create_pattern(),
            ResourcePageKind::View => resolved.view_pattern(),
            ResourcePageKind::Edit => resolved.edit_pattern(),
        };
        if let Some(entry) = self
            .shared
            .entries
            .iter_mut()
            .find(|entry| entry.path == target_path)
        {
            entry.factory =
                Arc::new(move |mount, _deadlines| Ok(ComponentBox::new(factory(mount)?)));
        }
        self
    }
}
