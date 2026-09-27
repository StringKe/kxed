//! TagsInput 字段：一个文本框加一排 chip。store 里是字符串数组，
//! 浏览器按 `data-livecell-separator` 切分输入框文本，因此服务端只认数组。

use crate::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::store::rendered::RenderedCollection;
use crate::{Html, HtmlButton, HtmlDatalist, HtmlDiv, HtmlInput, HtmlOption, HtmlSpan, ToHtml};
use serde_json::Value;

pub struct TagsInput {
    pub(super) field: Field,
    values: Closure<Vec<String>>,
    separator: Closure<String>,
    suggestions: Vec<Closure<String>>,
    split_keys: Vec<String>,
    max_tags: Option<usize>,
}

impl TagsInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TAGS_INPUT),
            values: Closure::value(Vec::new()),
            separator: Closure::value(",".to_string()),
            suggestions: Vec::new(),
            split_keys: Vec::new(),
            max_tags: None,
        }
    }

    pub fn values(mut self, values: impl IntoClosure<Vec<String>>) -> Self {
        self.values = values.into_closure();
        self
    }

    pub fn tags(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.values = Closure::value(values.into_iter().map(Into::into).collect());
        self
    }

    pub fn separator(mut self, separator: impl IntoClosure<String>) -> Self {
        self.separator = separator.into_closure();
        self
    }

    /// 候选值走原生 datalist，因此补全、键盘导航与移动端弹层都由浏览器提供。
    pub fn suggestions(
        mut self,
        suggestions: impl IntoIterator<Item = impl IntoClosure<String>>,
    ) -> Self {
        self.suggestions
            .extend(suggestions.into_iter().map(IntoClosure::into_closure));
        self
    }

    /// 按下这些键就把当前输入断成一个 tag。写成 Alpine 表达式补一个分隔符再派发 input，
    /// 因为 runtime 只在 document 上监听 input 一类事件，keydown 到不了 model handler。
    pub fn split_keys(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.split_keys.extend(keys.into_iter().map(Into::into));
        self
    }

    /// tag 数量上限。浏览器侧不再接受新的分隔键，服务端另有一条规则判定同一个上限。
    pub fn max_tags(mut self, maximum: usize) -> Self {
        self.max_tags = Some(maximum);
        self.field
            .rules
            .push(Rule::custom_with_key("max_tags", move |value, _| {
                if value.and_then(Value::as_array).map_or(0, Vec::len) <= maximum {
                    return Ok(());
                }
                Err(format!(":attribute 最多 {maximum} 个标签。"))
            }));
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let prepared = self.field.prepare(context);
        let ctx = prepared.ctx();
        // store 里已有的数组优先，声明值只是 default；登记后 chip 的删除按钮才作用在这组声明值上。
        // chip 带的是条目在整个数组里的下标：跳过的非字符串条目仍占位，`$field.remove` 按同一数组计数。
        let (tags, rendered): (Vec<(usize, String)>, _) = match ctx.get(&prepared.name) {
            Some(Value::Array(items)) => (
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| Some((index, item.as_str()?.to_string())))
                    .collect(),
                Some(RenderedCollection::View),
            ),
            _ => {
                let values = self.values.get(&ctx);
                let items = values.iter().map(|value| Value::from(value.as_str()));
                let rendered =
                    (!values.is_empty()).then(|| RenderedCollection::Declared(items.collect()));
                (values.into_iter().enumerate().collect(), rendered)
            }
        };
        let values: Vec<&str> = tags.iter().map(|(_, value)| value.as_str()).collect();
        let separator = self.separator.get(&ctx);
        let prepared = prepared.with_state(values.join(&separator));
        let ctx = prepared.ctx();
        if let Some(collection) = rendered.filter(|_| self.field.visible.get(&ctx)) {
            crate::schema::nested::register_rendered(&ctx, &prepared.name, collection);
        }
        let list_id = format!("{}-suggestions", prepared.name);
        let target = ctx.item_path(&prepared.name);
        let chips = tags
            .iter()
            .map(|(index, value)| chip(&prepared.name, &target, *index, value));
        let mut input = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .name(&prepared.name)
            .value(values.join(&separator))
            .data("livecell-value", "tags")
            .data("livecell-separator", &separator);
        let suggestions = self
            .suggestions
            .iter()
            .map(|suggestion| suggestion.get(&ctx))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>();
        if !suggestions.is_empty() {
            input = input.list(&list_id);
        }
        if let Some(expression) = self.split_expression(&separator) {
            input = input.attr("x-on:keydown", expression);
        }
        let mut control = HtmlDiv::new()
            .class(ElementKind::TAGS_INPUT.default_classes())
            .children(chips)
            .child(input);
        if !suggestions.is_empty() {
            control = control.child(
                HtmlDatalist::new().id(list_id).children(
                    suggestions
                        .into_iter()
                        .map(|text| HtmlOption::new().value(text).to_html()),
                ),
            );
        }
        prepared.wrap(control.to_html(), FieldChrome::Group, None)
    }

    /// 表达式在补分隔符之前先数一遍当前 tag 数，上限到顶就什么也不做。
    fn split_expression(&self, separator: &str) -> Option<String> {
        if self.split_keys.is_empty() {
            return None;
        }
        let keys = serde_json::to_string(&self.split_keys).expect("split keys serialize");
        let separator = serde_json::to_string(separator).expect("separator serialize");
        let guard = self.max_tags.map_or_else(
            || "true".to_string(),
            |maximum| format!("$el.value.split({separator}).filter(Boolean).length < {maximum}"),
        );
        Some(format!(
            "if ({keys}.includes($event.key)) {{ $event.preventDefault(); \
             if ($el.value.trim() && !$el.value.endsWith({separator}) && {guard}) {{ \
             $el.value = $el.value.trim() + {separator}; \
             $el.dispatchEvent(new Event('input', {{ bubbles: true }})) }} }}"
        ))
    }
}

/// 删除带上 tag 本身作为身份：tag 集合里值就是条目，页面没有逐个改 tag 的控件；同一次渲染上
/// 先删了前面的 tag，这个下标已经指向别的 tag。
fn chip(name: &str, target: &str, index: usize, value: &str) -> Html {
    let params =
        serde_json::to_string(&[Value::from(target), Value::from(index), Value::from(value)])
            .expect("tag remove params serialize");
    HtmlSpan::new()
        .class(ElementKind::TAG.default_classes())
        .data("livecell-key", format!("tag:{name}:{index}"))
        .child(Html::text(value))
        .child(
            HtmlButton::new()
                .r#type("button")
                .aria("label", "Remove tag")
                .data("livecell-click", crate::FIELD_REMOVE)
                .data("livecell-params", params)
                .child(Html::text("×")),
        )
        .to_html()
}

field_builders!(TagsInput);

#[cfg(test)]
mod tests;
