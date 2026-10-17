mod access;
mod i18n;
mod navigation;
mod page;
mod resource;
mod routes;
#[cfg(test)]
mod tests;
mod topbar;

pub use access::{AccountLinks, PanelAccess};

use access::ErasedPanelAccess;

use kxed_livecell_sdui::{
    Brand, ComponentBox, Html, LiveComponent, LiveResult, LivecellRuntime, Locale, MountCtx,
    MountError, RenderCtx, Viewer, ViewerProfile,
};
use std::sync::Arc;

type Factory = Arc<dyn Fn(&MountCtx<'_>) -> LiveResult<ComponentBox> + Send + Sync>;
type Visibility = Arc<
    dyn Fn(Viewer) -> kxed_livecell_sdui::ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;
type Tools = Arc<dyn Fn(&RenderCtx<'_>, &Viewer, &ViewerProfile) -> Html + Send + Sync>;
type Label = Arc<dyn Fn(&Locale) -> String + Send + Sync>;

#[derive(Clone)]
struct Entry {
    path: String,
    label: Option<Label>,
    factory: Factory,
    visible: Option<Visibility>,
}

struct Shared {
    id: String,
    brand: Brand,
    access: Arc<dyn ErasedPanelAccess>,
    tenant_parameter: Option<String>,
    tools: Option<Tools>,
    topbar_items: Vec<Tools>,
    account_links: Option<AccountLinks>,
    entries: Vec<Entry>,
}

/// Panel 统一注册和保护页面，Resource 仍负责记录级与操作级权限。
pub struct Panel {
    base: String,
    shared: Shared,
    messages: Vec<(String, String)>,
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
                tools: None,
                topbar_items: Vec::new(),
                entries: Vec::new(),
            },
            messages: Vec::new(),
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

    /// 替换顶栏末端的缺省账户菜单。render 期间调用，只组合 mount 时由 [`PanelAccess::profile`] 取得的资料（与 `ctx.viewer_profile()` 同一份），
    /// 不查询 service；文案经 `ctx` 按 page locale 解析，组件用 `ctx.render(..)` 渲染，缺省菜单的槽位由 [`AccountLinks::menu`] 给出。
    pub fn tools(
        mut self,
        render: impl Fn(&RenderCtx<'_>, &Viewer, &ViewerProfile) -> Html + Send + Sync + 'static,
    ) -> Self {
        self.shared.tools = Some(Arc::new(render));
        self
    }

    /// 在顶栏末端追加一项，排在账户菜单（或 `tools`）之前，可多次调用；与 `tools` 同样只在 render 期间组合已取得的资料。
    pub fn topbar_item(
        mut self,
        render: impl Fn(&RenderCtx<'_>, &Viewer, &ViewerProfile) -> Html + Send + Sync + 'static,
    ) -> Self {
        self.shared.topbar_items.push(Arc::new(render));
        self
    }

    /// 不渲染缺省账户菜单；设了 `tools` 时仍渲染 `tools`。
    pub fn without_account_menu(mut self) -> Self {
        self.shared.account_links = None;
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
            label: Some(Arc::new(move |_: &Locale| label.clone())),
            factory: Arc::new(move |_| Ok(ComponentBox::new(factory()))),
            visible: None,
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
            factory: Arc::new(move |_| Ok(ComponentBox::new(factory()))),
            visible: None,
        });
        self
    }

    /// 注册失败必须终止宿主启动，不能继续使用部分注册的路由。
    pub fn register(self, runtime: &LivecellRuntime) -> Result<(), MountError> {
        self.validate()?;
        let shared = Arc::new(self.shared);
        for entry in &shared.entries {
            let factory = entry.factory.clone();
            let shared = shared.clone();
            runtime.page(entry.path.clone(), move || {
                page::PanelPage::new(shared.clone(), factory.clone())
            })?;
        }
        Ok(())
    }
}
