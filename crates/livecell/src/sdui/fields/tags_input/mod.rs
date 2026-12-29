//! TagsInput 字段：一个文本框加一排标签。store 里是字符串数组，浏览器按 `data-livecell-separator` 切分输入框文本，因此服务端只认数组。

use crate::sdui::CloseVariant;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure, Size,
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_style, view};
use serde_json::Value;
use std::sync::{Arc, RwLock};

const TAGS_CLEAR: ElementKind = ElementKind::new("kxed-tags-clear");

#[derive(Clone, Default)]
struct DelimitedConfig {
    separator: Option<String>,
    lines: bool,
    unique: bool,
}

impl DelimitedConfig {
    fn is_enabled(&self) -> bool {
        self.lines || self.separator.is_some()
    }

    fn output_separator(&self) -> &str {
        if self.lines {
            "\n"
        } else {
            self.separator.as_deref().unwrap_or(",")
        }
    }

    fn split_text(&self, text: &str) -> Vec<String> {
        if self.lines {
            return text
                .lines()
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect();
        }
        let Some(sep) = self.separator.as_deref().filter(|sep| !sep.is_empty()) else {
            return Vec::new();
        };
        text.split(sep)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect()
    }
}

/// 多值标签输入：输入框文本按分隔符切成 tag。
pub struct TagsInput {
    pub(super) field: Field,
    values: Closure<Vec<String>>,
    separator: Closure<String>,
    suggestions: Vec<Closure<String>>,
    split_keys: Vec<String>,
    max_tags: Option<usize>,
    unique: bool,
    clearable: Closure<bool>,
    clear_label: Closure<String>,
    delimited: Arc<RwLock<DelimitedConfig>>,
}

impl TagsInput {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, ElementKind::TAGS_INPUT),
            values: Closure::value(Vec::new()),
            separator: Closure::value(",".to_string()),
            suggestions: Vec::new(),
            split_keys: vec!["Enter".to_string()],
            max_tags: None,
            unique: false,
            clearable: Closure::value(false),
            clear_label: crate::sdui::i18n::msg("sdui-tags-clear"),
            delimited: Arc::new(RwLock::new(DelimitedConfig::default())),
        }
    }

    fn ensure_delimited_hook(&mut self) {
        let cfg = Arc::clone(&self.delimited);
        self.field.dehydrate.state_using = Some(Closure::new(move |ctx| {
            let cfg = cfg.read().expect("tags delimited config lock").clone();
            dehydrate_delimited(ctx.get(ctx.name()), &cfg)
        }));
    }

    /// 以分隔符字符串双向读写：水合时按 `sep` 拆 `Value::String` 为标签数组，提交时去空白（支持 `.unique()` 去重）并按 `sep` 拼回 `Value::String`。
    pub fn delimited(mut self, sep: impl Into<String>) -> Self {
        let sep = sep.into();
        {
            let mut cfg = self.delimited.write().expect("tags delimited config lock");
            cfg.separator = Some(sep.clone());
            cfg.lines = false;
        }
        if !sep.is_empty() && !sep.contains('\n') && !sep.contains('\r') {
            self.separator = Closure::value(sep);
        }
        self.ensure_delimited_hook();
        self
    }

    /// 以换行符分隔字符串双向读写：水合时按行拆 `Value::String` 为标签数组，提交时去空白（支持 `.unique()` 去重）并以 `\n` 拼回 `Value::String`。
    pub fn lines(mut self) -> Self {
        {
            let mut cfg = self.delimited.write().expect("tags delimited config lock");
            cfg.separator = Some("\n".to_string());
            cfg.lines = true;
        }
        self.ensure_delimited_hook();
        self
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

    /// 按下这些键就把当前输入断成一个 tag，默认已有 `Enter`，这里追加。写成 Alpine 表达式补一个分隔符再派发 input，因为 runtime 只在 document 上监听 input 一类事件，keydown 到不了 model handler。
    pub fn split_keys(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for key in keys.into_iter().map(Into::into) {
            if !self.split_keys.contains(&key) {
                self.split_keys.push(key);
            }
        }
        self
    }

    /// tag 数量上限。达到上限时浏览器侧忽略新的分隔键，服务端另有一条规则判定同一个上限。
    pub fn max_tags(mut self, maximum: usize) -> Self {
        self.max_tags = Some(maximum);
        let cfg = Arc::clone(&self.delimited);
        self.field
            .rules
            .push(Rule::custom_with_key("max_tags", move |value, ctx| {
                let cfg = cfg.read().expect("tags delimited config lock").clone();
                if extract_tags_for_validation(value, &cfg).len() <= maximum {
                    return Ok(());
                }
                Err(crate::sdui::i18n::count(ctx, "sdui-rule-max-tags", maximum))
            }));
        self
    }

    /// 拒绝重复 tag。浏览器取值时去重，分隔键遇到重复的草稿直接丢弃，服务端另有一条规则拒绝绕过浏览器写进来的重复值。
    pub fn unique(mut self) -> Self {
        self.delimited
            .write()
            .expect("tags delimited config lock")
            .unique = true;
        if !self.unique {
            let cfg = Arc::clone(&self.delimited);
            self.field
                .rules
                .push(Rule::custom_with_key("distinct_tags", move |value, ctx| {
                    let cfg = cfg.read().expect("tags delimited config lock").clone();
                    let tags = extract_tags_for_validation(value, &cfg);
                    let distinct = tags
                        .iter()
                        .enumerate()
                        .all(|(index, tag)| !tags[..index].contains(tag));
                    if distinct {
                        return Ok(());
                    }
                    Err(ctx.sdui("sdui-rule-distinct-tags"))
                }));
        }
        self.unique = true;
        self
    }

    pub fn clearable(self) -> Self {
        self.clearable_if(true)
    }

    /// 有 tag 且可编辑时渲染清空按钮，点击以 `$field.select` 把字段写成空数组。
    pub fn clearable_if(mut self, clearable: impl IntoClosure<bool>) -> Self {
        self.clearable = clearable.into_closure();
        self
    }

    pub fn clear_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.clear_label = label.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let ctx = prepared.ctx();
        if crate::sdui::schema::nested::collecting(&ctx) {
            let defaults = self.values.get(&ctx);
            if !defaults.is_empty() {
                prepared.record_default(Value::Array(
                    defaults.into_iter().map(Value::String).collect(),
                ));
            }
        }
        // store 里已有的数组优先，声明值只是 default；登记后标签的移除键才作用在这组声明值上。
        // 标签带的是条目在整个数组里的下标：跳过的非字符串条目仍占位，`$field.remove` 按同一数组计数。
        let delimited_cfg = self
            .delimited
            .read()
            .expect("tags delimited config lock")
            .clone();
        let (tags, rendered): (Vec<(usize, String)>, _) = match ctx.get(&prepared.name) {
            Some(Value::Array(items)) => {
                let rendered = if ctx.has_raw_array(&prepared.name) {
                    Some(RenderedCollection::View)
                } else {
                    (!items.is_empty()).then(|| RenderedCollection::Declared(items.clone()))
                };
                (
                    items
                        .iter()
                        .enumerate()
                        .filter_map(|(index, item)| Some((index, item.as_str()?.to_string())))
                        .collect(),
                    rendered,
                )
            }
            Some(Value::String(text)) if delimited_cfg.is_enabled() => {
                let parsed = delimited_cfg.split_text(text);
                let items: Vec<Value> = parsed.iter().cloned().map(Value::String).collect();
                let rendered = (!items.is_empty()).then_some(RenderedCollection::Declared(items));
                (parsed.into_iter().enumerate().collect(), rendered)
            }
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
        let visible = self.field.visible.get(&ctx);
        if let Some(collection) = rendered.filter(|_| visible) {
            crate::sdui::schema::nested::register_rendered(&ctx, &prepared.name, collection);
        }
        let editable = prepared.field().is_interactive(&ctx);
        let list_id = format!("{}-suggestions", prepared.name);
        let target = ctx.item_path(&prepared.name);
        let remove_label = editable.then(|| ctx.sdui("sdui-remove-tag"));
        let mut input = prepared
            .control_attributes()
            .id(&prepared.name)
            .attr("type", "text")
            .name(&prepared.name)
            .attr("value", values.join(&separator))
            .data("livecell-value", "tags")
            .data("livecell-separator", &separator);
        let suggestions = self
            .suggestions
            .iter()
            .map(|suggestion| suggestion.get(&ctx))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>();
        if !suggestions.is_empty() {
            input = input.attr("list", &list_id);
        }
        if self.unique {
            input = input.data("livecell-unique", "");
        }
        let split_options = editable.then(|| self.split_options(&separator));
        if let Some(options) = &split_options {
            // 不可编辑时不挂按键处理，也不为它加载脚本。
            input = input
                .attr("x-data", format!("kxedTagsInput({options})"))
                .attr("x-on:keydown", "keydown($event)")
                .attr("x-on:blur", "blur($event)");
        }
        let clear_label = (editable && !tags.is_empty() && self.clearable.get(&ctx))
            .then(|| self.clear_label.get(&ctx));
        let size = self.field.size.get(&ctx);
        let field_name = prepared.name.clone();
        let field_name_ref = field_name.as_str();
        let target_ref = target.as_str();
        let remove_label_ref = remove_label.as_deref();
        let list_id_ref = list_id.as_str();
        let suggestions_ref = &suggestions;
        let needs_widgets = split_options.is_some() || (editable && !tags.is_empty());
        let control = view! {
            <div class={ElementKind::TAGS_INPUT.default_classes()}>
                @for (index, value) in &tags key=*index {
                    {Lazy::new(|s| render_tag(field_name_ref, target_ref, *index, value, remove_label_ref, s))}
                }
                <input ..input>
                {clear_label.as_deref().map(|label| Lazy::new(move |s| render_clear_button(target_ref, label, size, s)))}
                @if !suggestions_ref.is_empty() {
                    <datalist id={list_id_ref}>
                        @for text in suggestions_ref key=text.as_str() {
                            <option value={text}></option>
                        }
                    </datalist>
                }
            </div>
        };
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                if needs_widgets {
                    crate::sdui::bundles::push_form_widgets(s);
                }
                control.render_to(s);
                push_style(s, crate::sdui::style!(file: "assets/tags-input.css"));
            },
            sink,
        );
    }

    /// 按分隔键把草稿收成 tag 的 `kxedTagsInput` 参数；上限与去重由组件在按键时判断。
    fn split_options(&self, separator: &str) -> serde_json::Value {
        serde_json::json!({
            "keys": self.split_keys,
            "separator": separator,
            "max": self.max_tags,
            "unique": self.unique,
        })
    }
}

// 清除键保持可聚焦：有键盘替代操作（输入框里的 Backspace 一次删掉末项）后照 Mantine 改成 tabindex -1 加 aria-hidden。
fn render_clear_button(target: &str, label: &str, size: Size, sink: &mut RenderSink<'_>) {
    let extra = AttrBag::new()
        .class(TAGS_CLEAR.default_classes())
        .data("livecell-click", crate::sdui::FIELD_SELECT)
        .data(
            "livecell-params",
            serde_json::json!([target, []]).to_string(),
        );
    crate::sdui::close_button(label, size, CloseVariant::Transparent, extra).render_to(sink);
}

/// 删除带上 tag 本身作为身份：tag 集合里值就是条目，页面没有逐个改 tag 的控件；同一次渲染上先删了前面的 tag，这个下标已经指向别的 tag。
/// `remove_label` 为 None（禁用或只读）时不出移除键。
fn render_tag(
    name: &str,
    target: &str,
    index: usize,
    value: &str,
    remove_label: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let key = format!("tag:{name}:{index}");
    sink.render(view! {
        <span class={ElementKind::TAG.default_classes()} data-livecell-key={&key}>
            {value}
            {remove_label.map(|remove_label| Lazy::new(move |s| {
                let params = serde_json::to_string(&[
                    Value::from(target),
                    Value::from(index),
                    Value::from(value),
                ])
                .expect("tag remove params serialize");
                // 照 Mantine Pill 不进 Tab 序：输入框里的值就是全部标签文字，键盘直接删改。
                let extra = AttrBag::new()
                    .class(ElementKind::TAG_CLOSE.default_classes())
                    .aria("hidden", "true")
                    .tabindex(-1)
                    .data("livecell-click", crate::sdui::FIELD_REMOVE)
                    .data("livecell-params", params);
                crate::sdui::close_button(remove_label, Size::Md, CloseVariant::Transparent, extra)
                    .render_to(s);
            }))}
        </span>
    });
}

fn extract_tags_for_validation(value: Option<&Value>, cfg: &DelimitedConfig) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().to_owned())
            .collect(),
        Some(Value::String(text)) if cfg.is_enabled() => cfg.split_text(text),
        _ => Vec::new(),
    }
}

fn dehydrate_delimited(raw: Option<&Value>, cfg: &DelimitedConfig) -> Value {
    let raw_tags = match raw {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect(),
        Some(Value::String(text)) => cfg.split_text(text),
        Some(other) => return other.clone(),
    };
    let mut tags = Vec::with_capacity(raw_tags.len());
    for tag in raw_tags {
        if cfg.unique && tags.contains(&tag) {
            continue;
        }
        tags.push(tag);
    }
    Value::String(tags.join(cfg.output_separator()))
}

field_builders!(TagsInput);

#[cfg(test)]
mod tests;
