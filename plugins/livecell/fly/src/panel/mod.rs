mod access;
mod i18n;
mod navigation;
mod page;
mod resource;
mod routes;
#[cfg(test)]
mod tests;

pub use access::PanelAccess;

use access::ErasedPanelAccess;

use kxed_livecell_sdui::{
    Brand, ComponentBox, Html, LiveComponent, LiveResult, LivecellRuntime, MountContext,
    MountError, Viewer,
};
use std::sync::Arc;

type Factory = Arc<dyn Fn(&MountContext<'_>) -> LiveResult<ComponentBox> + Send + Sync>;
type Visibility = Arc<
    dyn Fn(Viewer) -> kxed_livecell_sdui::ComponentFuture<'static, Result<bool, String>>
        + Send
        + Sync,
>;
type Tools = Arc<dyn Fn(&Viewer) -> Html + Send + Sync>;

#[derive(Clone)]
struct Entry {
    path: String,
    label: Option<String>,
    factory: Factory,
    visible: Option<Visibility>,
}

struct Shared {
    id: String,
    brand: Brand,
    access: Arc<dyn ErasedPanelAccess>,
    tenant_parameter: Option<String>,
    tools: Option<Tools>,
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
                access,
                tenant_parameter: None,
                tools: None,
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

    /// 顶部只组合已取得的信息；账户、租户等链接不在 render 期间查询 service。
    pub fn tools(mut self, render: impl Fn(&Viewer) -> Html + Send + Sync + 'static) -> Self {
        self.shared.tools = Some(Arc::new(render));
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
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: Some(label.into()),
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
