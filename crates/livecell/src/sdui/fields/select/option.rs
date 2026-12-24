//! Select 的一条选项。描述与分组都是 `Closure`，因此可以随 schema state 变化；分组只在相邻同名选项之间成立，作者写下的顺序就是渲染顺序。

use crate::sdui::icons::IntoIcon;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::{view, PreEscaped, RenderSsrExt};

#[derive(Clone)]
enum Lead {
    Dot(Color),
    Icon(PreEscaped<String>),
}

#[derive(Clone)]
pub struct SelectOption {
    pub(crate) value: Closure<String>,
    pub(crate) label: Closure<String>,
    pub(crate) description: Option<Closure<String>>,
    pub(crate) group: Option<Closure<String>>,
    pub(crate) disabled: Closure<bool>,
    pub(crate) exclusive: bool,
    lead: Option<Lead>,
}

impl SelectOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            description: None,
            group: None,
            disabled: Closure::value(false),
            exclusive: false,
            lead: None,
        }
    }

    /// 选项标签前的色点；选中后触发键沿用同一个色点。
    pub fn dot(mut self, color: Color) -> Self {
        self.lead = Some(Lead::Dot(color));
        self
    }

    /// 选项标签前的图标；选中后触发键沿用同一个图标。
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.lead = Some(Lead::Icon(icon.into_icon()));
        self
    }

    /// 选项的副标题，排在选项标签下方。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 选项所属分组，渲染成带标题的分组段。
    pub fn group(mut self, group: impl IntoClosure<String>) -> Self {
        self.group = Some(group.into_closure());
        self
    }

    /// 多选里的独占选项，例如「全部」：选中它清掉其余选项，选中其余任一项清掉它。单选不受影响。
    /// 只决定点选的结果，不校验提交值：服务端仍要自己处理它与其他取值同时出现的情况。
    pub fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    /// 面板选项与触发键共用的前缀标记；浏览器端同步选中态时按 `data-kxed-select-lead` 复制它。
    pub(crate) fn lead_html(&self) -> Option<PreEscaped<String>> {
        let html = match self.lead.as_ref()? {
            Lead::Dot(color) => view! {
                <span class={format!("kxed-select-lead {}", color.class())} data-kxed-select-lead="dot" aria-hidden="true"></span>
            }
            .render_to_string(),
            Lead::Icon(icon) => view! {
                <span class="kxed-select-lead" data-kxed-select-lead="icon" aria-hidden="true">{icon}</span>
            }
            .render_to_string(),
        };
        Some(PreEscaped(html))
    }

    pub(crate) fn description_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.description
            .as_ref()
            .map(|description| description.get(ctx))
            .filter(|text| !text.is_empty())
    }

    pub(crate) fn group_name(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.group
            .as_ref()
            .map(|group| group.get(ctx))
            .filter(|name| !name.is_empty())
    }
}
