//! 通用应用/官网页壳：`Layout`（纯文档壳）之上的第一层语义骨架，面向官网、落地页、文档与公开页等非后台场景。
//! 结构为可选顶栏（`header`）+ 居中内容区（`main`）+ 可选页脚（`footer`）与内容宽度控制，不绑定后台用户菜单、业务侧栏或侧栏折叠状态。
//! `AppLayout` 直接内嵌并复用本结构的基础页壳能力，`PanelLayout` 再组合 `AppLayout`，形成 `Layout -> PageLayout -> AppLayout -> PanelLayout` 四层体系。

mod render;

pub(super) use render::render_slots_with_assets;

use super::brand::Brand;
use super::theme_switch::ThemeSwitch;
use super::width::ContentWidth;
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, IntoClosure, IntoSchema, Schema, SchemaComponent,
    SchemaNode, SchemaSource,
};
use crate::sdui::Assets;

pub struct PageLayout {
    pub(super) brand: Option<Brand>,
    pub(super) header: bool,
    pub(super) fixed_header: bool,
    pub(super) header_start: Vec<SchemaNode>,
    pub(super) header_center: Vec<SchemaNode>,
    pub(super) header_end: Vec<SchemaNode>,
    pub(super) theme_switch: Option<ThemeSwitch>,
    pub(super) heading: Option<Closure<String>>,
    pub(super) subheading: Option<Closure<String>>,
    pub(super) header_actions: Vec<SchemaNode>,
    pub(super) width: ContentWidth,
    pub(super) narrow_forms: bool,
    pub(super) base_path: Option<String>,
    pub(super) schema: SchemaSource,
    pub(super) children: Vec<SchemaNode>,
    pub(super) footer: Vec<SchemaNode>,
    pub(super) assets: Assets,
}

impl PageLayout {
    pub fn make() -> Self {
        Self {
            brand: None,
            header: true,
            fixed_header: true,
            header_start: Vec::new(),
            header_center: Vec::new(),
            header_end: Vec::new(),
            theme_switch: None,
            heading: None,
            subheading: None,
            header_actions: Vec::new(),
            width: ContentWidth::default(),
            narrow_forms: false,
            base_path: None,
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            footer: Vec::new(),
            assets: Assets::default().styles([
                crate::sdui::style!(file: "assets/panel.css"),
                crate::sdui::style!(file: "assets/panel-layouts.css"),
            ]),
        }
    }

    component_asset_builders!(assets);

    pub fn brand(mut self, brand: Brand) -> Self {
        self.brand = Some(brand);
        self
    }

    pub fn header_start(mut self, content: impl SchemaComponent) -> Self {
        self.header_start.push(SchemaNode::component(content));
        self
    }

    pub fn header_center(mut self, content: impl SchemaComponent) -> Self {
        self.header_center.push(SchemaNode::component(content));
        self
    }

    pub fn header_end(mut self, content: impl SchemaComponent) -> Self {
        self.header_end.push(SchemaNode::component(content));
        self
    }

    pub fn without_header(mut self) -> Self {
        self.header = false;
        self
    }

    pub fn without_fixed_header(mut self) -> Self {
        self.fixed_header = false;
        self
    }

    pub fn theme_switch(mut self, switch: ThemeSwitch) -> Self {
        self.theme_switch = Some(switch);
        self
    }

    pub fn without_theme_switch(mut self) -> Self {
        self.theme_switch = None;
        self
    }

    pub fn heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.heading = Some(heading.into_closure());
        self
    }

    pub fn subheading(mut self, subheading: impl IntoClosure<String>) -> Self {
        self.subheading = Some(subheading.into_closure());
        self
    }

    pub fn header_action(mut self, content: impl SchemaComponent) -> Self {
        self.header_actions.push(SchemaNode::component(content));
        self
    }

    pub fn width(mut self, width: ContentWidth) -> Self {
        self.width = width;
        self
    }

    /// `ContentWidth::Full` 下表单页缺省随内容区铺满；开了它新建、编辑等表单页回到居中窄列（`--kxed-fly-form-width`），列表与仪表盘照样铺满。
    pub fn narrow_forms(mut self) -> Self {
        self.narrow_forms = true;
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
        self.base_path = Some(base.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn child(mut self, child: impl SchemaComponent) -> Self {
        self.children.push(SchemaNode::component(child));
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn footer(mut self, content: impl SchemaComponent) -> Self {
        self.footer.push(SchemaNode::component(content));
        self
    }
}

impl Default for PageLayout {
    fn default() -> Self {
        Self::make()
    }
}
