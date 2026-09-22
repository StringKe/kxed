//! Select 的一条选项。描述与分组都是 `Closure`，因此可以随 schema state 变化；
//! 分组只在相邻同名选项之间成立，作者写下的顺序就是渲染顺序。

use crate::schema::{Closure, ClosureCtx, IntoClosure};

#[derive(Clone)]
pub struct SelectOption {
    pub(crate) value: Closure<String>,
    pub(crate) label: Closure<String>,
    pub(crate) description: Option<Closure<String>>,
    pub(crate) group: Option<Closure<String>>,
    pub(crate) disabled: Closure<bool>,
}

impl SelectOption {
    pub fn new(value: impl IntoClosure<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into_closure(),
            label: label.into_closure(),
            description: None,
            group: None,
            disabled: Closure::value(false),
        }
    }

    /// 选项的副标题。可搜索面板把它排在标签下面，原生 `<select>` 只能写进 title，
    /// 因为 `<option>` 的内容模型不接受元素。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 选项所属分组。原生模式渲染成 `<optgroup>`，面板模式渲染成带标题的一段。
    pub fn group(mut self, group: impl IntoClosure<String>) -> Self {
        self.group = Some(group.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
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
