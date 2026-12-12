//! 租户条目的两种去向：导航到按租户拼出的地址，或把租户标识 POST 给宿主的切换端点。

use super::TenantChoice;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::{Link, RenderSink};
use std::sync::Arc;

/// 路径模板里被租户标识替换的占位符。
pub const TENANT_PLACEHOLDER: &str = "{tenant}";

/// 默认路径模板。产品把它换成自己的页面路径，例如 `/t/{tenant}/orders`。
pub const DEFAULT_TENANT_TEMPLATE: &str = "/t/{tenant}";

/// 提交式切换的目标：每个条目是一张 POST 表单，带 CSRF 令牌与租户标识两个隐藏字段。宿主在处理端点里校验令牌与成员关系、变更可信身份并轮换 session，组件本身不改任何状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantSubmit {
    action: String,
    csrf: String,
    csrf_field: String,
    tenant_field: String,
}

impl TenantSubmit {
    /// `csrf` 是渲染页面的同一个请求里取得的 session 令牌，session 轮换后失效，过期页面提交由宿主拒绝；字段名缺省为 `csrf` 与 `tenant`。Livecell 页面拿不到 session，这种条目只用于宿主自己渲染的普通 HTTP 页面。
    pub fn new(action: impl Into<String>, csrf: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            csrf: csrf.into(),
            csrf_field: "csrf".to_string(),
            tenant_field: "tenant".to_string(),
        }
    }

    pub fn csrf_field(mut self, name: impl Into<String>) -> Self {
        self.csrf_field = name.into();
        self
    }

    pub fn tenant_field(mut self, name: impl Into<String>) -> Self {
        self.tenant_field = name.into();
        self
    }

    pub fn action(&self) -> &str {
        &self.action
    }
}

#[derive(Clone)]
pub(super) enum TenantTarget {
    Template(String),
    Custom(Arc<dyn Fn(&TenantChoice) -> String + Send + Sync>),
    Submit(TenantSubmit),
}

impl TenantTarget {
    pub(super) fn render_item(
        &self,
        ctx: &ClosureCtx<'_>,
        tenant: &TenantChoice,
        external: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let classes = item_classes(tenant);
        match self {
            Self::Submit(submit) if crate::sdui::url::is_safe_href(&submit.action) => {
                submit.render_form(tenant, &classes, sink);
            }
            Self::Submit(_) => render_disabled(tenant, &classes, sink),
            navigation => match navigation.href(tenant) {
                Some(url) => {
                    let mut link = Link::make(tenant.name().to_string(), url)
                        .external_if(external)
                        .class(classes)
                        .extra_attribute("role", "menuitem")
                        .extra_attribute("tabindex", "-1");
                    if tenant.is_current() {
                        link = link.extra_attribute("aria-current", "true");
                    }
                    link.render_with_context(ctx, sink);
                }
                None => render_disabled(tenant, &classes, sink),
            },
        }
    }

    /// 标识过不了路径段白名单时返回 `None`：带 `/` 或 `?` 的标识拼进模板就是一次路径注入，宁可这一项不可点击，也不能生成一个指向别处的链接。
    fn href(&self, choice: &TenantChoice) -> Option<String> {
        match self {
            Self::Template(template) => is_url_segment(choice.id())
                .then(|| template.replace(TENANT_PLACEHOLDER, choice.id())),
            Self::Custom(build) => Some(build(choice)),
            Self::Submit(_) => None,
        }
    }
}

impl TenantSubmit {
    /// 表单只是条目的外壳，`role="none"` 让菜单的子树只剩 menuitem；提交走浏览器原生 POST，不经 Livecell 回传。
    fn render_form(&self, tenant: &TenantChoice, classes: &str, sink: &mut RenderSink<'_>) {
        sink.buf.push_static("<form method=\"post\" action=\"");
        sink.buf.push_attr_escaped(&self.action);
        sink.buf.push_static("\" class=\"");
        sink.buf
            .push_attr_escaped(ElementKind::TENANT_SWITCHER_FORM.default_classes());
        sink.buf
            .push_static("\" role=\"none\"><input type=\"hidden\" name=\"");
        sink.buf.push_attr_escaped(&self.csrf_field);
        sink.buf.push_static("\" value=\"");
        sink.buf.push_attr_escaped(&self.csrf);
        sink.buf
            .push_static("\"><input type=\"hidden\" name=\"");
        sink.buf.push_attr_escaped(&self.tenant_field);
        sink.buf.push_static("\" value=\"");
        sink.buf.push_attr_escaped(tenant.id());
        sink.buf
            .push_static("\"><button type=\"submit\" class=\"");
        sink.buf.push_attr_escaped(classes);
        sink.buf.push_static("\" role=\"menuitem\" tabindex=\"-1\"");
        if tenant.is_current() {
            sink.buf.push_static(" aria-current=\"true\"");
        }
        sink.buf.push_static(">");
        sink.buf.push_escaped(tenant.name());
        sink.buf.push_static("</button></form>");
    }
}

/// 不可进入的租户仍是菜单项：读屏照样读出它和「不可用」，方向键漫游按 `aria-disabled` 跳过它。
fn render_disabled(tenant: &TenantChoice, classes: &str, sink: &mut RenderSink<'_>) {
    sink.buf.push_static("<span class=\"");
    sink.buf.push_attr_escaped(classes);
    sink.buf
        .push_static("\" role=\"menuitem\" tabindex=\"-1\" aria-disabled=\"true\">");
    sink.buf.push_escaped(tenant.name());
    sink.buf.push_static("</span>");
}

fn item_classes(tenant: &TenantChoice) -> String {
    let item = ElementKind::TENANT_SWITCHER_ITEM.default_classes();
    if tenant.is_current() {
        format!(
            "{item} {}",
            ElementKind::TENANT_SWITCHER_CURRENT.default_classes()
        )
    } else {
        item.to_string()
    }
}

/// RFC 3986 的 unreserved 字符集。租户标识拼进路径模板之前必须整段落在这里，否则 `../` 与 `?` 会把链接带到另一个路径上。
fn is_url_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_' | '~')
        })
}
