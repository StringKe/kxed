//! 租户切换器：列出 viewer 可访问的租户，当前租户高亮，切换是一次普通导航。
//! 租户只走路径段，不走子域名：kxed 的 HTTP 层没有 host 路由，
//! 形态是 `.page("/t/{tenant}/orders", ..)` 加 `MountCtx::param("tenant")`。

use crate::account::assets::account_assets;
use crate::actions::{action_chrome_builders, ActionChrome, ActionGroupAlignment};
use crate::overlay::DROPDOWN_TRANSITION;
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlButton, HtmlDiv, HtmlP, HtmlSpan, Link, ToHtml};
use std::sync::Arc;

/// 路径模板里被租户标识替换的占位符。
pub const TENANT_PLACEHOLDER: &str = "{tenant}";

/// 默认路径模板。产品把它换成自己的页面路径，例如 `/t/{tenant}/orders`。
pub const DEFAULT_TENANT_TEMPLATE: &str = "/t/{tenant}";

/// 切换器里的一个租户。它是 `ViewerTenant` 的展示副本，因此组件不必要求
/// 外部身份类型实现 `Clone`，测试也能不经身份体系直接构造。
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

    pub fn current(self) -> Self {
        self.current_if(true)
    }

    pub fn current_if(mut self, current: bool) -> Self {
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

/// 切换目标地址的算法：按模板替换占位符，或完全交给产品的闭包。
#[derive(Clone)]
enum TenantUrl {
    Template(String),
    Custom(Arc<dyn Fn(&TenantChoice) -> String + Send + Sync>),
}

impl TenantUrl {
    /// 标识过不了路径段白名单时返回 `None`：带 `/` 或 `?` 的标识拼进模板就是一次
    /// 路径注入，宁可这一项不可点击，也不能生成一个指向别处的链接。
    fn build(&self, choice: &TenantChoice) -> Option<String> {
        match self {
            Self::Template(template) => is_url_segment(choice.id())
                .then(|| template.replace(TENANT_PLACEHOLDER, choice.id())),
            Self::Custom(build) => Some(build(choice)),
        }
    }
}

/// 一个租户切换器。路径级授权有租户隔离：authz policy 的 domain 就是租户维度，
/// 并且贯通到 `NavigationAuthorizer`，viewer 打不开别的租户的页面。
/// 数据隔离没有，见 `TenantSwitcher::make` 上的说明。
pub struct TenantSwitcher {
    chrome: ActionChrome,
    tenants: Vec<TenantChoice>,
    url: TenantUrl,
    heading: Option<Closure<String>>,
    empty_label: Closure<String>,
    key: Option<Closure<String>>,
    alignment: ActionGroupAlignment,
}

impl TenantSwitcher {
    /// 按一组租户建切换器，触发器文字默认取当前租户名。
    /// kxed 没有 Eloquent 那种自动 global scope 与创建时自动归属：每一条查询与每一次写入
    /// 都必须由使用者自己带上租户条件，漏掉一处别的租户的数据就会出现在这个租户的页面上。
    pub fn make(tenants: impl IntoIterator<Item = TenantChoice>) -> Self {
        let tenants: Vec<TenantChoice> = tenants.into_iter().collect();
        let label = tenants
            .iter()
            .find(|tenant| tenant.is_current())
            .map(|tenant| tenant.name().to_string());
        let mut chrome = match label {
            Some(label) => ActionChrome::new(label),
            None => ActionChrome::new(crate::i18n::msg("sdui-tenant")),
        };
        chrome.assets = account_assets();
        Self {
            chrome,
            tenants,
            url: TenantUrl::Template(DEFAULT_TENANT_TEMPLATE.to_string()),
            heading: None,
            empty_label: crate::i18n::msg("sdui-tenant-empty"),
            key: None,
            alignment: ActionGroupAlignment::default(),
        }
    }

    /// 切换目标的路径模板，`{tenant}` 会被租户标识替换。
    /// 子域名形态不予支持：kxed 的 HTTP 层没有 host 路由，租户只出现在路径段里。
    pub fn path_template(mut self, template: impl Into<String>) -> Self {
        self.url = TenantUrl::Template(template.into());
        self
    }

    /// 自己算切换目标。闭包的返回值仍要过 href 的 scheme 白名单。
    pub fn url_using(
        mut self,
        build: impl Fn(&TenantChoice) -> String + Send + Sync + 'static,
    ) -> Self {
        self.url = TenantUrl::Custom(Arc::new(build));
        self
    }

    pub fn tenant(mut self, tenant: TenantChoice) -> Self {
        self.tenants.push(tenant);
        self
    }

    /// 面板顶部的小标题。
    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn empty_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.empty_label = label.into_closure();
        self
    }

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(ctx) {
            return Html::default();
        }
        let mut wrapper = HtmlDiv::new()
            .class(ElementKind::TENANT_SWITCHER.default_classes())
            .attr("x-data", "{open:false}")
            .attr("x-on:keydown.escape", "open=false")
            .child(self.trigger(ctx))
            .child(self.panel(ctx));
        if let Some(key) = &self.key {
            wrapper = wrapper.data("livecell-key", format!("tenant-switcher:{}", key.get(ctx)));
        }
        wrapper.to_html().with_assets(&self.chrome.assets)
    }

    fn trigger(&self, ctx: &ClosureCtx<'_>) -> Html {
        HtmlButton::new()
            .with_attributes(
                self.chrome
                    .attributes(ctx, ElementKind::TENANT_SWITCHER_TRIGGER),
            )
            .r#type("button")
            .attr("aria-haspopup", "menu")
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open=!open")
            .child(self.chrome.content(ctx))
            .to_html()
    }

    fn panel(&self, ctx: &ClosureCtx<'_>) -> HtmlDiv {
        let mut panel = HtmlDiv::new()
            .class(ElementKind::TENANT_SWITCHER_PANEL.default_classes())
            .role("menu")
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:click.outside", "open=false");
        for (name, value) in DROPDOWN_TRANSITION {
            panel = panel.attr(name, value);
        }
        if let Some(heading) = &self.heading {
            panel = panel.child(
                HtmlP::new()
                    .class(ElementKind::TENANT_SWITCHER_HEADING.default_classes())
                    .child(Html::text(&heading.get(ctx))),
            );
        }
        if self.tenants.is_empty() {
            panel = panel.child(
                HtmlP::new()
                    .class(ElementKind::TENANT_SWITCHER_EMPTY.default_classes())
                    .child(Html::text(&self.empty_label.get(ctx))),
            );
        }
        panel = panel.children(self.tenants.iter().map(|tenant| self.item(ctx, tenant)));
        if let Some(style) = self.alignment.style() {
            panel = panel.attr("style", style);
        }
        panel
    }

    fn item(&self, ctx: &ClosureCtx<'_>, tenant: &TenantChoice) -> Html {
        let classes = if tenant.is_current() {
            format!(
                "{} {}",
                ElementKind::TENANT_SWITCHER_ITEM.default_classes(),
                ElementKind::TENANT_SWITCHER_CURRENT.default_classes()
            )
        } else {
            ElementKind::TENANT_SWITCHER_ITEM
                .default_classes()
                .to_string()
        };
        let Some(url) = self.url.build(tenant) else {
            return HtmlSpan::new()
                .class(classes)
                .aria("disabled", "true")
                .child(Html::text(tenant.name()))
                .to_html();
        };
        let mut link = Link::make(tenant.name().to_string(), url)
            .class(classes)
            .extra_attribute("role", "menuitem");
        if tenant.is_current() {
            link = link.extra_attribute("aria-current", "true");
        }
        link.render_with_context(ctx)
    }
}

/// RFC 3986 的 unreserved 字符集。租户标识拼进路径模板之前必须整段落在这里，
/// 否则 `../` 与 `?` 会把链接带到另一个路径上。
fn is_url_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_' | '~')
        })
}

action_chrome_builders!(TenantSwitcher);
