//! 租户切换器：列出 viewer 可访问的租户，当前租户高亮。条目有两种去向，见 [`TenantSwitcher`]。
//! 租户只走路径段，不走子域名：kxed 的 HTTP 层没有 host 路由，形态是 `.page("/t/{tenant}/orders", ..)` 加 `MountCtx::param("tenant")`。

mod target;

pub use target::{DEFAULT_TENANT_TEMPLATE, TENANT_PLACEHOLDER, TenantSubmit};

use crate::sdui::account::assets::menu_assets;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::actions::{
    ActionChrome, ActionGroupAlignment, action_chrome_builders, action_hidden_label_builders,
};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, Link, RenderSink, RenderSsr, push_assets, view};
use std::sync::Arc;
use target::TenantTarget;

/// 切换器里的一个租户。它是 `ViewerTenant` 的展示副本，因此组件不必要求外部身份类型实现 `Clone`，测试也能不经身份体系直接构造。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantChoice {
    id: String,
    name: String,
    current: bool,
}

impl TenantChoice {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            current: false,
        }
    }

    pub fn with_current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn is_current(&self) -> bool {
        self.current
    }
}

/// 条目缺省是导航链接（`path_template`、`url_using`），只适用于路径段即租户、进入页面不变更可信身份的产品；可信身份带租户的宿主用 `submit_to` 换成 POST 表单，由宿主端点校验成员关系、变更身份并轮换 session。
/// 切换器不建立数据隔离：隔离由后端的 `#[tenant]` 或 Fly 的 `DataScope` 提供，两者都不用的查询要自己带租户条件。
pub struct TenantSwitcher {
    chrome: ActionChrome,
    tenants: Vec<TenantChoice>,
    target: TenantTarget,
    external: bool,
    heading: Option<Closure<String>>,
    empty_label: Closure<String>,
    more: Option<Link>,
    key: Option<Closure<String>>,
    alignment: ActionGroupAlignment,
}

impl TenantSwitcher {
    /// 按一组租户建切换器，触发器文字默认取当前租户名，条目缺省按 [`DEFAULT_TENANT_TEMPLATE`] 导航。
    pub fn make(tenants: impl IntoIterator<Item = TenantChoice>) -> Self {
        let tenants: Vec<TenantChoice> = tenants.into_iter().collect();
        let label = tenants
            .iter()
            .find(|tenant| tenant.is_current())
            .map(|tenant| tenant.name().to_string());
        let mut chrome = match label {
            Some(label) => ActionChrome::new(label),
            None => ActionChrome::new(crate::sdui::i18n::msg("sdui-tenant")),
        };
        chrome.assets = menu_assets();
        Self {
            chrome,
            tenants,
            target: TenantTarget::Template(DEFAULT_TENANT_TEMPLATE.to_string()),
            external: false,
            heading: None,
            empty_label: crate::sdui::i18n::msg("sdui-tenant-empty"),
            more: None,
            key: None,
            alignment: ActionGroupAlignment::default(),
        }
    }

    /// 导航式条目的路径模板，`{tenant}` 会被租户标识替换；kxed 的 HTTP 层没有 host 路由，租户只出现在路径段里，不支持子域名形态。
    pub fn path_template(mut self, template: impl Into<String>) -> Self {
        self.target = TenantTarget::Template(template.into());
        self
    }

    /// 导航式条目自己算地址。闭包的返回值仍要过 href 的 scheme 白名单。
    pub fn url_using(
        mut self,
        build: impl Fn(&TenantChoice) -> String + Send + Sync + 'static,
    ) -> Self {
        self.target = TenantTarget::Custom(Arc::new(build));
        self
    }

    /// 导航式条目整页跳转，不走 Livecell 导航；地址是普通 HTTP 页面（例如宿主的切换确认页）时用它。
    pub fn external(mut self) -> Self {
        self.external = true;
        self
    }

    /// 提交式条目：每项是提交到宿主切换端点的 POST 表单，取代导航。`action` 过不了 href 白名单时条目不可用。
    pub fn submit_to(mut self, submit: TenantSubmit) -> Self {
        self.target = TenantTarget::Submit(submit);
        self
    }

    pub fn tenant(mut self, tenant: TenantChoice) -> Self {
        self.tenants.push(tenant);
        self
    }

    /// 面板顶部的小标题，同时是条目分组的可访问名。
    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn empty_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.empty_label = label.into_closure();
        self
    }

    /// 条目之后的一项链接，只列出部分租户时指向完整的租户列表；它是菜单项，参与方向键漫游。
    pub fn more(mut self, link: Link) -> Self {
        self.more = Some(
            link.class(ElementKind::TENANT_SWITCHER_ITEM.default_classes())
                .extra_attribute("role", "menuitem")
                .extra_attribute("tabindex", "-1"),
        );
        self
    }

    /// 决定面板 id 与 morph 身份；缺省取触发器文字，同一页上有两个切换器时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn alignment(mut self, alignment: ActionGroupAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    pub fn align_start(self) -> Self {
        self.alignment(ActionGroupAlignment::Start)
    }

    pub fn align_end(self) -> Self {
        self.alignment(ActionGroupAlignment::End)
    }

    pub fn tenants(&self) -> &[TenantChoice] {
        &self.tenants
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let key = self.key.as_ref().map(|key| key.get(ctx));
        let ids = DropdownIds::new(
            ElementKind::TENANT_SWITCHER.default_classes(),
            key.as_deref().unwrap_or(&self.chrome.label_text(ctx)),
        );
        let ids_ref = &ids;
        let key_ref = key.as_deref();
        self.chrome.wrap_dropdown_tooltip(
            ctx,
            &ids.tooltip_key(),
            Lazy(|s: &mut RenderSink<'_>| {
                push_assets(s, &self.chrome.assets);
                let mut wrapper = dropdown::root(
                    AttrBag::new().class(ElementKind::TENANT_SWITCHER.default_classes()),
                    s,
                );
                if let Some(key) = key_ref {
                    wrapper = wrapper.data("livecell-key", format!("tenant-switcher:{key}"));
                }
                let wrapper_ref = &wrapper;
                view! {
                    <div ..wrapper_ref>
                        {Lazy::new(|s| {
                            self.render_trigger(ctx, ids_ref, s);
                            self.render_panel(ctx, ids_ref, s);
                        })}
                    </div>
                }
                .render_to(s);
            }),
            sink,
        );
    }

    fn render_trigger(&self, ctx: &ClosureCtx<'_>, ids: &DropdownIds, sink: &mut RenderSink<'_>) {
        let mut attributes = self
            .chrome
            .attributes(ctx, ElementKind::TENANT_SWITCHER_TRIGGER);
        if let Some(id) = self.chrome.dropdown_tooltip_id(ctx, &ids.tooltip_key()) {
            attributes = attributes.aria("describedby", id);
        }
        let trigger = dropdown::trigger(attributes, ids);
        view! {
            <button ..&trigger>
                {self.chrome.content(ctx)}
            </button>
        }
        .render_to(sink);
    }

    /// `role="menu"` 的子树只放 menuitem 与分组：标题按 SDUI Menu 的分组写法成为 `role="group"` 的名字，空态是 `role="none"`。
    fn render_panel(&self, ctx: &ClosureCtx<'_>, ids: &DropdownIds, sink: &mut RenderSink<'_>) {
        let placement = match self.alignment {
            ActionGroupAlignment::Start => "bottom-start",
            ActionGroupAlignment::End => "bottom-end",
        };
        let mut panel = dropdown::panel(
            AttrBag::new()
                .class(ElementKind::TENANT_SWITCHER_PANEL.default_classes())
                .data("placement", placement),
            ids,
        );
        if let Some(style) = self.alignment.style() {
            panel = panel.attr("style", style);
        }
        let heading_id = format!("{}-heading", ids.panel);
        let heading_id_ref = heading_id.as_str();
        let heading_text = self.heading.as_ref().map(|heading| heading.get(ctx));
        let heading_text_ref = heading_text.as_deref();
        let heading_class = ElementKind::TENANT_SWITCHER_HEADING.default_classes();
        let empty_class = ElementKind::TENANT_SWITCHER_EMPTY.default_classes();
        let group_class = ElementKind::TENANT_SWITCHER_GROUP.default_classes();
        let empty_label = self.tenants.is_empty().then(|| self.empty_label.get(ctx));
        let empty_label_ref = empty_label.as_deref().unwrap_or_default();
        let is_empty = self.tenants.is_empty();

        view! {
            <div ..&panel>
                @if is_empty {
                    @if let Some(text) = heading_text_ref {
                        <p id={heading_id_ref} class={heading_class} role="presentation">{text}</p>
                    }
                    <p class={empty_class} role="none">{empty_label_ref}</p>
                } else {
                    @if let Some(text) = heading_text_ref {
                        <div class={group_class} role="group" aria-labelledby={heading_id_ref}>
                            <p id={heading_id_ref} class={heading_class} role="presentation">{text}</p>
                            {Lazy::new(|s| {
                                for tenant in &self.tenants {
                                    self.target.render_item(ctx, tenant, self.external, s);
                                }
                            })}
                        </div>
                    } else {
                        {Lazy::new(|s| {
                            for tenant in &self.tenants {
                                self.target.render_item(ctx, tenant, self.external, s);
                            }
                        })}
                    }
                }
                {Lazy::new(|s| {
                    if let Some(more) = &self.more {
                        more.render_with_context(ctx, s);
                    }
                })}
            </div>
        }
        .render_to(sink);
    }
}

action_chrome_builders!(TenantSwitcher);
action_hidden_label_builders!(TenantSwitcher);
