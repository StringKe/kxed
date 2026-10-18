mod access;
mod dashboard;
mod navigation;
mod page;
mod resource;
mod routes;
#[cfg(test)]
mod tests;
mod topbar;

pub use access::{AccountLinks, PanelAccess};
pub use topbar::{TopbarCtx, MENU_TENANT_LIMIT};

use access::ErasedPanelAccess;

use kxed_livecell_sdui::{
    Brand, ComponentBox, Html, LiveComponent, LiveResult, LivecellRuntime, MountCtx, MountError,
    RenderCtx, Viewer,
};
use std::sync::Arc;

type Factory = Arc<dyn Fn(&MountCtx<'_>) -> LiveResult<ComponentBox> + Send + Sync>;
type Visibility = Arc<
    dyn Fn(Viewer) -> kxed_livecell_sdui::ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;
type TopbarItem = Arc<dyn Fn(&RenderCtx<'_>, &TopbarCtx<'_>) -> Html + Send + Sync>;
type Label = Arc<dyn Fn(&MountCtx<'_>) -> String + Send + Sync>;
/// 面包屑里列表与当前页之间的一段：标题与地址，例如从详情进入的编辑页插入详情。
type Crumb = Arc<dyn Fn(&MountCtx<'_>) -> Option<(String, String)> + Send + Sync>;

#[derive(Clone)]
struct Entry {
    path: String,
    label: Option<Label>,
    icon: Option<Html>,
    factory: Factory,
    visible: Option<Visibility>,
    crumb: Option<Crumb>,
}

struct Shared {
    id: String,
    brand: Brand,
    access: Arc<dyn ErasedPanelAccess>,
    tenant_parameter: Option<String>,
    topbar_items: Vec<TopbarItem>,
    account_menu: bool,
    account_links: Option<AccountLinks>,
    entries: Vec<Entry>,
}

/// Panel 统一注册和保护页面，Resource 仍负责记录级与操作级权限。
pub struct Panel {
    base: String,
    shared: Shared,
}

impl Panel {
    pub fn new(
        id: impl Into<String>,
        base: impl AsRef<str>,
        access: Arc<impl PanelAccess>,
    ) -> Self {
        let id = id.into();
        Self {
            base: crate::ResourceRoutes::new(base).index(),
            shared: Shared {
                brand: Brand::make(id.clone()),
                id,
                account_links: access.account_links(),
                access,
                tenant_parameter: None,
                topbar_items: Vec::new(),
                account_menu: true,
                entries: Vec::new(),
            },
        }
    }

    pub fn id(&self) -> &str {
        &self.shared.id
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn brand(mut self, brand: Brand) -> Self {
        self.shared.brand = brand;
        self
    }

    /// 在顶栏末端追加一项，排在缺省账户菜单之前，可多次调用。render 期间调用，只组合 mount 时由 [`PanelAccess::profile`] 取得的资料，
    /// 不查询 service；文案经 `ctx` 按 page locale 解析，组件用 `ctx.render(..)` 渲染。要换掉缺省菜单时先 `without_account_menu()`，
    /// 再在这里用 [`TopbarCtx::account_menu`] 取它的槽位与自己的条目组合，链接同样带回本页地址。
    pub fn topbar_item(
        mut self,
        render: impl Fn(&RenderCtx<'_>, &TopbarCtx<'_>) -> Html + Send + Sync + 'static,
    ) -> Self {
        self.shared.topbar_items.push(Arc::new(render));
        self
    }

    /// 不渲染缺省账户菜单；`topbar_item` 照常渲染，仍能经 [`TopbarCtx::account_menu`] 取得它的槽位。
    pub fn without_account_menu(mut self) -> Self {
        self.shared.account_menu = false;
        self
    }

    /// 路径中的租户必须等于已认证 Viewer 的租户，切换身份由账户服务完成。
    pub fn tenant_parameter(mut self, name: impl Into<String>) -> Self {
        self.shared.tenant_parameter = Some(name.into());
        self
    }

    pub fn page<C, F>(mut self, path: impl AsRef<str>, label: impl Into<String>, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        let label: String = label.into();
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: Some(Arc::new(move |_: &MountCtx<'_>| label.clone())),
            icon: None,
            factory: Arc::new(move |_| Ok(ComponentBox::new(factory()))),
            visible: None,
            crumb: None,
        });
        self
    }

    /// 隐藏页面仍经过相同的 Panel 权限检查，可用于详情和专用工作流。
    pub fn hidden_page<C, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: None,
            icon: None,
            factory: Arc::new(move |_| Ok(ComponentBox::new(factory()))),
            visible: None,
            crumb: None,
        });
        self
    }

    /// 注册失败必须终止宿主启动，不能继续使用部分注册的路由。
    pub fn register(self, runtime: &LivecellRuntime) -> Result<(), MountError> {
        self.validate()?;
        let shared = Arc::new(self.shared);
        for entry in &shared.entries {
            let factory = entry.factory.clone();
            let crumb = entry.crumb.clone();
            let shared = shared.clone();
            runtime.page(entry.path.clone(), move || {
                page::PanelPage::new(shared.clone(), factory.clone(), crumb.clone())
            })?;
        }
        Ok(())
    }
}
