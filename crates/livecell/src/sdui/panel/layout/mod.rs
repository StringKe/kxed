//! Admin 后台骨架（四层 Layout 体系的最上层：`Layout` -> `PageLayout` -> `AppLayout` -> `PanelLayout`）：
//! 直接组合 `AppLayout` 复用顶栏、主题切换、内容区与页头底座，在其上叠加左侧业务侧栏、侧栏折叠、应用切换器与多标签页。
//! 骨架自己不取数也不裁权，导航树是 mount 里 await 出来的 `ResolvedNavigation`，这里只把它摆进 DOM。

mod render;
mod topbar;

use super::app_layout::AppLayout;
use super::brand::Brand;
use super::breadcrumb::Breadcrumb;
use super::mode::NavigationMode;
use super::navigation::ResolvedNavigation;
use super::page_header::{HelpAction, PageHeader};
use super::subnav::SubNavigation;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::sdui::schema::{Closure, IntoClosure, IntoSchema, SchemaComponent, SchemaNode};
use crate::sdui::{Script, Style};

pub struct PanelLayout {
    pub(super) app: AppLayout,
    pub(super) navigation: ResolvedNavigation,
    pub(super) navigation_label: Option<Closure<String>>,
    pub(super) breadcrumb: Breadcrumb,
    pub(super) sidebar: bool,
    pub(super) collapsible: bool,
    pub(super) collapsed: bool,
    pub(super) sidebar_scope: Option<String>,
    pub(super) topbar: bool,
    pub(super) mode: NavigationMode,
    pub(super) tabs_bar: Option<String>,
    pub(super) tab_title: Option<Closure<String>>,
    pub(super) toggle_label: Closure<String>,
    pub(super) app_switcher: Option<SchemaNode>,
    pub(super) sidebar_header: Vec<SchemaNode>,
    pub(super) sidebar_footer: Vec<SchemaNode>,
}

impl PanelLayout {
    /// 侧栏折叠态存在浏览器本地：它是一次性 UI 偏好，回传服务端只会让每次点击多一轮往返；
    /// `sidebar_scope` 给出名字时键是 `kxed-sidebar:<scope>`。
    pub const SIDEBAR_STORAGE_KEY: &'static str = "kxed-sidebar";
    /// 多标签页栏的本地记录键；`tabs_bar_scope` 给出名字时键是 `kxed-tabs:<scope>`。
    pub const TABS_STORAGE_KEY: &'static str = "kxed-tabs";

    pub fn make() -> Self {
        Self {
            app: AppLayout::make(),
            navigation: ResolvedNavigation::default(),
            navigation_label: None,
            breadcrumb: Breadcrumb::make(),
            sidebar: true,
            collapsible: true,
            collapsed: false,
            sidebar_scope: None,
            topbar: true,
            mode: NavigationMode::Side,
            tabs_bar: None,
            tab_title: None,
            toggle_label: crate::sdui::i18n::msg("sdui-panel-toggle-sidebar"),
            app_switcher: None,
            sidebar_header: Vec::new(),
            sidebar_footer: Vec::new(),
        }
    }

    pub fn style(mut self, style: Style) -> Self {
        self.app = self.app.style(style);
        self
    }

    pub fn script(mut self, script: Script) -> Self {
        self.app = self.app.script(script);
        self
    }

    pub fn brand(mut self, brand: Brand) -> Self {
        self.app = self.app.brand(brand);
        self
    }

    /// 顶栏最左端回到工作台（应用总入口）的主页图标入口（透传给内置 `AppLayout`，同时在窄屏抽屉底部展示快捷入口）。
    pub fn app_launcher(
        mut self,
        url: impl IntoClosure<String>,
        label: impl IntoClosure<String>,
    ) -> Self {
        self.app = self.app.app_launcher(url, label);
        self
    }

    /// 应用切换器统一槽位：`Side` 模式落在侧栏头部，`Top`/`Mix` 模式落在顶栏左端并替代裸 `Brand`。
    pub fn app_switcher(mut self, content: impl SchemaComponent) -> Self {
        self.app_switcher = Some(SchemaNode::component(content));
        self
    }

    /// 已解析的导航树。它来自 mount 里的 `Navigation::resolve(...).await`，在这里传的是那次结果的副本，渲染路径上没有裁决。
    pub fn navigation(mut self, navigation: ResolvedNavigation) -> Self {
        self.navigation = navigation;
        self
    }

    pub fn navigation_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.navigation_label = Some(label.into_closure());
        self
    }

    pub fn breadcrumb(mut self, breadcrumb: Breadcrumb) -> Self {
        self.breadcrumb = breadcrumb;
        self
    }

    /// 用导航的激活分支当面包屑。要自定义层级时改用 `breadcrumb`。
    pub fn breadcrumb_from_navigation(mut self) -> Self {
        self.breadcrumb = Breadcrumb::from_navigation(&self.navigation);
        self
    }

    pub fn sub_navigation(mut self, sub_navigation: SubNavigation) -> Self {
        self.app = self.app.sub_navigation(sub_navigation);
        self
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.app = self.app.heading(heading);
        self
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.app = self.app.subheading(subheading);
        self
    }

    pub fn width(mut self, width: ContentWidth) -> Self {
        self.app = self.app.width(width);
        self
    }

    /// 见 [`PageLayout::narrow_forms`](crate::sdui::PageLayout::narrow_forms)。
    pub fn narrow_forms(mut self) -> Self {
        self.app = self.app.narrow_forms();
        self
    }

    pub fn narrow(self) -> Self {
        self.width(ContentWidth::Narrow)
    }

    pub fn wide(self) -> Self {
        self.width(ContentWidth::Wide)
    }

    pub fn full_width(self) -> Self {
        self.width(ContentWidth::Full)
    }

    /// 不要侧栏。登录页与全屏向导用它，内容区随之占满整个骨架。
    pub fn without_sidebar(mut self) -> Self {
        self.sidebar = false;
        self
    }

    /// 侧栏不可折叠：不渲染切换按钮，也不挂 Alpine 状态。
    pub fn fixed_sidebar(mut self) -> Self {
        self.collapsible = false;
        self
    }

    pub fn collapsed_sidebar(mut self) -> Self {
        self.collapsible = true;
        self.collapsed = true;
        self
    }

    /// 把折叠偏好的本地记录按 `scope` 分开：同一域名下的几套面板各记各的，缺省折叠的面板不会被另一套面板的展开偏好盖掉。
    pub fn sidebar_scope(mut self, scope: impl Into<String>) -> Self {
        self.sidebar_scope = Some(scope.into());
        self
    }

    /// 面板所属路径前缀（写入 `data-livecell-base`），供浏览器放行前缀外的原站链接。
    pub fn base_path(mut self, base: impl Into<String>) -> Self {
        self.app = self.app.base_path(base);
        self
    }

    /// 只对 Side 有效：Top 与 Mix 的导航在顶栏上，顶栏照常渲染。
    pub fn without_topbar(mut self) -> Self {
        self.topbar = false;
        self
    }

    /// 主导航放在侧栏、顶栏，或顶栏放一级、侧栏放当前一级下的条目，缺省 `Side`。
    /// Top 与 Mix 下品牌位移到顶栏左端，面包屑移到内容区顶部；Top 下 `fixed_sidebar` 与 `without_sidebar` 不起作用，窄屏总有抽屉。
    pub fn navigation_mode(mut self, mode: NavigationMode) -> Self {
        self.mode = mode;
        self
    }

    /// 顶栏缺省固定在视口顶部；关掉后顶栏随页面滚动，内容长、需要更多可视高度的页面用它。
    pub fn without_fixed_header(mut self) -> Self {
        self.app = self.app.without_fixed_header();
        self
    }

    /// 在顶栏下放多标签页栏，打开过的页面记在浏览器本地，键是 [`Self::TABS_STORAGE_KEY`]。
    pub fn tabs_bar(mut self) -> Self {
        self.tabs_bar.get_or_insert_with(String::new);
        self
    }

    /// 多标签页栏，并把本地记录按 `scope` 分开：同一域名下有几套面板时各给一个名字，标签不会串到另一套面板里。
    pub fn tabs_bar_scope(mut self, scope: impl Into<String>) -> Self {
        self.tabs_bar = Some(scope.into());
        self
    }

    /// 当前页在多标签页栏里的标题。缺省依次取 `heading`、面包屑末段与导航激活分支的末段，页头由内层组件自己渲染时用它给出。
    pub fn tab_title(mut self, title: impl IntoClosure<String>) -> Self {
        self.tab_title = Some(title.into_closure());
        self
    }

    pub fn theme_switch(mut self, switch: ThemeSwitch) -> Self {
        self.app = self.app.theme_switch(switch);
        self
    }

    pub fn without_theme_switch(mut self) -> Self {
        self.app = self.app.without_theme_switch();
        self
    }

    pub fn toggle_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.toggle_label = label.into_closure();
        self
    }

    /// topbar 左侧追加内容，排在折叠按钮与面包屑之后。
    pub fn topbar_start(mut self, content: impl SchemaComponent) -> Self {
        self.app = self.app.topbar_start(content);
        self
    }

    /// topbar 右侧追加内容。用户菜单与租户切换器放这里，它们的数据来自 viewer，由页面自己组装后传进来。
    pub fn topbar_end(mut self, content: impl SchemaComponent) -> Self {
        self.app = self.app.topbar_end(content);
        self
    }

    pub fn sidebar_header(mut self, content: impl SchemaComponent) -> Self {
        self.sidebar_header.push(SchemaNode::component(content));
        self
    }

    pub fn sidebar_footer(mut self, content: impl SchemaComponent) -> Self {
        self.sidebar_footer.push(SchemaNode::component(content));
        self
    }

    /// 页面标题右侧的动作区。
    pub fn header_action(mut self, content: impl SchemaComponent) -> Self {
        self.app = self.app.header_action(content);
        self
    }

    /// 页面标题右侧的帮助/使用说明弹窗入口。
    pub fn help_action(self, help: HelpAction) -> Self {
        self.header_action(help)
    }

    /// 用声明式 `PageHeader` 一次性设置页头。
    pub fn page_header(mut self, header: PageHeader) -> Self {
        self.app = self.app.header_action(header);
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.app = self.app.schema(schema);
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.app = self.app.child(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.app = self.app.children(children);
        self
    }

    pub fn footer(mut self, content: impl SchemaComponent) -> Self {
        self.app = self.app.footer(content);
        self
    }
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self::make()
    }
}
