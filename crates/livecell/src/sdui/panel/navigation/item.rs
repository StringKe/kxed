//! 导航条目：一条菜单的声明。授权在 `Navigation::resolve` 里异步裁剪，`visible` 是同步展示判定，两者分工固定，render 只求 `visible`。

use super::access::NavigationAuthorization;
use super::active::NavigationActive;
use super::badge::NavigationBadge;
use crate::sdui::panel::RouteSkeleton;
use crate::sdui::schema::{Closure, IntoClosure};
use crate::sdui::{PreEscaped, Viewer};
use std::future::Future;
use std::sync::Arc;

#[derive(Clone)]
pub struct NavigationItem {
    pub(crate) key: String,
    pub(crate) label: Closure<String>,
    pub(crate) url: String,
    pub(crate) icon: Option<Closure<PreEscaped<String>>>,
    pub(crate) badge: Option<NavigationBadge>,
    pub(crate) sort: i32,
    pub(crate) active: NavigationActive,
    pub(crate) visible: Closure<bool>,
    pub(crate) authorization: Option<NavigationAuthorization>,
    pub(crate) authorized: bool,
    pub(crate) parent: Option<String>,
    pub(crate) children: Vec<NavigationItem>,
    pub(crate) external: bool,
    pub(crate) new_tab: bool,
    pub(crate) skeleton: Option<RouteSkeleton>,
}

impl NavigationItem {
    /// `url` 是稳定的路由路径而不是闭包：激活判定与授权裁剪都在 render 之外发生，那时没有渲染上下文可求值。
    pub fn make(label: impl IntoClosure<String>, url: impl Into<String>) -> Self {
        let url = url.into();
        Self {
            key: url.clone(),
            label: label.into_closure(),
            url,
            icon: None,
            badge: None,
            sort: 0,
            active: NavigationActive::default(),
            visible: Closure::value(true),
            authorization: None,
            authorized: true,
            parent: None,
            children: Vec::new(),
            external: false,
            new_tab: false,
            skeleton: None,
        }
    }

    /// 点进这个条目时内容区的加载占位形状；不声明用通用页面形状。
    pub fn skeleton(mut self, skeleton: RouteSkeleton) -> Self {
        self.skeleton = Some(skeleton);
        self
    }

    /// 条目在整棵导航里的稳定标识。默认取 url，延迟 badge 的 morph target 与 `parent` 引用都用它，因此同名条目要显式区分。
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    pub fn badge(mut self, badge: NavigationBadge) -> Self {
        self.badge = Some(badge);
        self
    }

    /// 同步 badge 的简写。
    pub fn badge_text(self, value: impl IntoClosure<String>) -> Self {
        self.badge(NavigationBadge::make(value))
    }

    /// 延迟 badge 的简写：首屏空壳，数字由推送端 morph 补上。
    pub fn deferred_badge(self) -> Self {
        self.badge(NavigationBadge::deferred())
    }

    /// 排序权重，小的在前。相同权重按声明顺序，排序是稳定的。
    pub fn sort(mut self, sort: i32) -> Self {
        self.sort = sort;
        self
    }

    pub fn active(mut self, active: NavigationActive) -> Self {
        self.active = active;
        self
    }

    pub fn active_exact(self) -> Self {
        self.active(NavigationActive::Exact)
    }

    pub fn active_never(self) -> Self {
        self.active(NavigationActive::Never)
    }

    /// 自定义激活判定，收到已规范化的当前路径。
    pub fn active_with(self, predicate: impl Fn(&str) -> bool + Send + Sync + 'static) -> Self {
        self.active(NavigationActive::custom(predicate))
    }

    /// 展示判定，render 时同步求值。权限裁剪不要写在这里，写进 `NavigationAccess`。
    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }

    pub fn hidden(self) -> Self {
        self.hidden_if(true)
    }

    pub fn hidden_if(mut self, hidden: impl IntoClosure<bool>) -> Self {
        let hidden = hidden.into_closure();
        self.visible = Closure::new(move |ctx| !hidden.get(ctx));
        self
    }

    /// 按 viewer 的异步授权裁剪，例如 Resource 的列表权限：只在 `Navigation::resolve` 里、目标已被放行之后求值；
    /// `Ok(false)` 连同子树一起隐藏，`Err` 是裁决本身失败（authz 不可达、会话读取出错），让整次 `resolve` 以错误结束而不是静默隐藏。
    /// 闭包收 viewer 的副本，可以 move 进 future；`resolve_public` 不求值它。
    pub fn authorize_with<F, Fut>(mut self, check: F) -> Self
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, String>> + Send + 'static,
    {
        let check: NavigationAuthorization = Arc::new(move |viewer| Box::pin(check(viewer)));
        self.authorization = Some(check);
        self
    }

    /// 跳过异步授权裁剪。登录页、帮助中心这类公开目标用它省掉一次裁决。
    pub fn public(mut self) -> Self {
        self.authorized = false;
        self
    }

    /// 声明自己挂在同一分组里哪个条目之下。目标不存在时条目留在顶层，拼错一个 key 不该让整条菜单消失。
    pub fn parent(mut self, key: impl Into<String>) -> Self {
        self.parent = Some(key.into());
        self
    }

    pub fn child(mut self, child: NavigationItem) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = NavigationItem>) -> Self {
        self.children.extend(children);
        self
    }

    /// 外部链接：不走 SPA 导航，浏览器整页跳转。
    pub fn external(mut self) -> Self {
        self.external = true;
        self
    }

    pub fn open_in_new_tab(mut self) -> Self {
        self.new_tab = true;
        self.external = true;
        self
    }

    pub fn url_path(&self) -> &str {
        &self.url
    }

    pub fn item_key(&self) -> &str {
        &self.key
    }

    pub fn needs_authorization(&self) -> bool {
        self.authorized
    }

    /// 当前路径下是否激活。父条目还要看后代，那部分在解析树上判定。
    pub fn is_active(&self, path: &str) -> bool {
        self.active.matches(path, &self.url)
    }
}
