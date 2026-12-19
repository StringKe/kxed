use super::{Crumb, Entry, Panel};
use crate::fly::{RelationPages, ResourceContract, ResourceRoutes};
use crate::sdui::{ComponentBox, MountCtx};
use std::str::FromStr;
use std::sync::Arc;

impl Panel {
    /// 父记录下的关联页挂进 Panel：四个页面带侧栏、顶栏与面包屑，经同一个 Panel 准入与租户核对，不进侧栏导航。
    /// `routes` 的 base 相对 Panel base，与 `resource` 一致；面包屑在所属列表与当前页之间插入链到父记录详情的 `P` 详情一段。
    pub fn relation<P: ResourceContract>(
        mut self,
        pages: RelationPages<impl FromStr + Send + 'static, impl ResourceContract>,
    ) -> Self {
        let pages = pages.within(&self.base);
        let crumb = owner_crumb::<P>(pages.routes().clone());
        // 父参数写错在 register 时报 InvalidPath；这里先记下，避免 builder 链中途返回 Result。
        match pages.pages() {
            Ok(entries) => {
                self.last_entry_start = Some(self.shared.entries.len());
                for (path, page) in entries {
                    self.shared.entries.push(Entry {
                        path,
                        label: None,
                        visible: None,
                        crumb: Some(crumb.clone()),
                        group: self.group,
                        skeleton: None,
                        cluster: None,
                        cluster_root: None,
                        has_inner_page: true,
                        clear_on_forbidden_event: false,
                        badge: None,
                        factory: Arc::new(move |_, _| Ok(ComponentBox::new(page()))),
                    });
                }
            }
            Err(_) => self.invalid_relation = true,
        }
        self
    }
}

/// 关联页的上一级是父记录详情：base 去掉最后一段就是父记录地址，标题与详情页页头相同。
fn owner_crumb<P: ResourceContract>(routes: ResourceRoutes) -> Crumb {
    Arc::new(move |ctx: &MountCtx<'_>| {
        let url = routes.bind(ctx)?.parent()?;
        let resource = P::localized_label(ctx).into();
        let label = crate::fly::i18n::text(ctx, "fly-view-heading", &[("resource", resource)]);
        Some((label, url))
    })
}
