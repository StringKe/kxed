//! 原生 `<select>` 渲染。`<option>` 的内容模型只接受纯文本，因此描述写进 title 属性，
//! 标签一律经 `Html::text` 转义：不转义出口只在可搜索面板成立。

use super::option::SelectOption;
use crate::elements::HtmlAttributes;
use crate::schema::ClosureCtx;
use crate::{Html, HtmlOptgroup, HtmlOption, HtmlSelect, ToHtml};

pub(super) struct NativeState<'a> {
    pub name: &'a str,
    pub control: HtmlAttributes,
    pub placeholder: Option<String>,
    pub selected_values: &'a [String],
    pub options: &'a [SelectOption],
    pub multiple: bool,
}

pub(super) fn render(ctx: &ClosureCtx<'_>, state: NativeState<'_>) -> Html {
    let mut children = Vec::new();
    if let Some(placeholder) = state.placeholder.as_deref() {
        if !state.multiple {
            children.push(
                HtmlOption::new()
                    .value("")
                    .child(Html::text(placeholder))
                    .to_html(),
            );
        }
    }
    children.extend(grouped_options(ctx, &state));
    let NativeState {
        name,
        control,
        multiple,
        ..
    } = state;
    let mut select = HtmlSelect::new()
        .with_attributes(control)
        .id(name)
        .name(name);
    if multiple {
        select = select.multiple().data("livecell-value", "array");
    }
    select.children(children).to_html()
}

/// 相邻同名的选项合成一个 `<optgroup>`，未分组的选项按原位输出。
/// 只看相邻项让作者写下的顺序等于渲染顺序，不必再声明分组之间的先后。
fn grouped_options(ctx: &ClosureCtx<'_>, state: &NativeState<'_>) -> Vec<Html> {
    let mut children = Vec::new();
    let mut open: Option<(String, HtmlOptgroup)> = None;
    for option in state.options {
        let element = option_element(option, ctx, state.name, state.selected_values);
        let Some(name) = option.group_name(ctx) else {
            if let Some((_, group)) = open.take() {
                children.push(group.to_html());
            }
            children.push(element);
            continue;
        };
        let (current, group) = match open.take() {
            Some((current, group)) if current == name => (current, group),
            Some((_, previous)) => {
                children.push(previous.to_html());
                open_group(name)
            }
            None => open_group(name),
        };
        open = Some((current, group.child(element)));
    }
    if let Some((_, group)) = open {
        children.push(group.to_html());
    }
    children
}

fn open_group(name: String) -> (String, HtmlOptgroup) {
    let group = HtmlOptgroup::new().label(name.as_str());
    (name, group)
}

fn option_element(
    option: &SelectOption,
    ctx: &ClosureCtx<'_>,
    name: &str,
    selected_values: &[String],
) -> Html {
    let value = option.value.get(ctx);
    let label = option.label.get(ctx);
    let mut element = HtmlOption::new()
        .value(&value)
        .data("livecell-key", format!("option:{name}:{value}"));
    if let Some(description) = option.description_text(ctx) {
        element = element.title(description);
    }
    if selected_values.iter().any(|selected| selected == &value) {
        element = element.selected();
    }
    if option.disabled.get(ctx) {
        element = element.disabled();
    }
    element.child(Html::text(&label)).to_html()
}
