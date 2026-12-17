//! 登录后无侧栏应用页壳（位于 `PageLayout` 与 `PanelLayout` 之间），供 `/account/*` 等无侧栏单页使用。
//! 顶栏承载品牌、返回入口与右侧工具条，正文居中并支持 `SubNavigation`；`PanelLayout` 直接组合本结构复用顶栏与主内容区。

mod render;

use super::brand::Brand;
use super::page_layout::PageLayout;
use super::subnav::SubNavigation;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::sdui::schema::{Closure, IntoClosure, IntoSchema, SchemaComponent, SchemaNode};
use crate::sdui::{Script, Style};

pub struct AppLayout {
    pub(super) page: PageLayout,
    pub(super) app_launcher: Option<(Closure<String>, Closure<String>)>,
    pub(super) back_link: Option<(Closure<String>, Closure<String>)>,
    pub(super) sub_navigation: Option<SubNavigation>,
}

impl AppLayout {
    pub fn make() -> Self {
        Self {
            page: PageLayout::make().theme_switch(ThemeSwitch::make()),
            app_launcher: None,
            back_link: None,
            sub_navigation: None,
        }
    }

    pub fn style(mut self, style: Style) -> Self {
        self.page = self.page.style(style);
        self
    }

    pub fn script(mut self, script: Script) -> Self {
        self.page = self.page.script(script);
        self
    }

    pub fn brand(mut self, brand: Brand) -> Self {
        self.page = self.page.brand(brand);
        self
    }

    /// 顶栏最左端的应用启动器 9-dot 入口。
    pub fn app_launcher(
        mut self,
        url: impl IntoClosure<String>,
        label: impl IntoClosure<String>,
    ) -> Self {
        self.app_launcher = Some((url.into_closure(), label.into_closure()));
        self
    }

    /// 顶栏左侧 Brand 旁的轻量返回入口（例如「返回后台」）。
    pub fn back_link(
        mut self,
        label: impl IntoClosure<String>,
        href: impl IntoClosure<String>,
    ) -> Self {
        self.back_link = Some((label.into_closure(), href.into_closure()));
        self
    }

    pub fn sub_navigation(mut self, sub_navigation: SubNavigation) -> Self {
        self.sub_navigation = Some(sub_navigation);
        self
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.page = self.page.heading(heading);
        self
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.page = self.page.subheading(subheading);
        self
    }

    pub fn width(mut self, width: ContentWidth) -> Self {
        self.page = self.page.width(width);
        self
    }

    /// 见 [`PageLayout::narrow_forms`](crate::sdui::PageLayout::narrow_forms)。
    pub fn narrow_forms(mut self) -> Self {
        self.page = self.page.narrow_forms();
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

    pub fn base_path(mut self, base: impl Into<String>) -> Self {
        self.page = self.page.base_path(base);
        self
    }

    pub fn without_fixed_header(mut self) -> Self {
        self.page = self.page.without_fixed_header();
        self
    }

    pub fn theme_switch(mut self, switch: ThemeSwitch) -> Self {
        self.page = self.page.theme_switch(switch);
        self
    }

    pub fn without_theme_switch(mut self) -> Self {
        self.page = self.page.without_theme_switch();
        self
    }

    pub fn topbar_start(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_start(content);
        self
    }

    pub fn topbar_end(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_end(content);
        self
    }

    pub fn header_action(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.header_action(content);
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.page = self.page.schema(schema);
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.page = self.page.child(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.page = self.page.children(children);
        self
    }

    pub fn footer(mut self, content: impl SchemaComponent) -> Self {
        self.page = self.page.footer(content);
        self
    }
}

impl Default for AppLayout {
    fn default() -> Self {
        Self::make()
    }
}
