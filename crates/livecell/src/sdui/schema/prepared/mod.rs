//! 字段渲染的中间态：`PreparedField` 交出控件属性，再把控件包进 label 与错误外壳。

mod attributes;
mod chrome;
mod copy;
mod slots;
#[cfg(test)]
mod tests;

pub use attributes::ChoiceControlKind;

use super::field::{Field, FieldChrome};
use super::{Closure, ClosureCtx, Condition, ElementKind, Size, shape};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets};

/// 一次渲染中已解析好的字段：字段名已按 context 前缀限定，校验错误已就位。组件从它取控件属性，渲染完控件后交回 `wrap` 套上 label、helper 与 error 外壳。
pub struct PreparedField<'a> {
    /// context 限定后的完整字段名，同时用作控件 id、name 与 store key。
    pub name: String,
    pub(super) field: Field,
    pub(super) base: ClosureCtx<'a>,
    own_visible_when: Option<Condition>,
    leaf: Option<shape::Leaf>,
}

impl<'a> PreparedField<'a> {
    pub(super) fn new(mut field: Field, ctx: &ClosureCtx<'a>) -> Self {
        let own_visible_when = field.visible_when.clone();
        if let Some(parent) = ctx.inherited_condition() {
            field.visible_when = Some(match field.visible_when.take() {
                Some(own) => parent.clone().and(own),
                None => parent.clone(),
            });
        }
        let name = ctx.qualify(&field.name.get(ctx));
        if !super::nested::collecting(ctx) {
            for dep in &field.reactivity.depends_on {
                ctx.track_dependency(dep);
            }
        }
        super::nested::record(ctx, &name, &field);
        if super::nested::collecting(ctx) && !field.slots.is_empty() {
            let slot_ctx = ctx.for_field(&name, field.state.as_deref());
            if field.visible.get(&slot_ctx) || super::nested::collecting_hidden(&slot_ctx) {
                let mut buf = crate::sdui::HtmlBuffer::new();
                let mut assets = crate::sdui::AssetCollector::new();
                let mut sink = crate::sdui::RenderSink::new(&mut buf, &mut assets);
                if let Some(cond) = &field.visible_when {
                    field
                        .slots
                        .render_all(&slot_ctx.with_condition(cond), &mut sink);
                } else {
                    field.slots.render_all(&slot_ctx, &mut sink);
                }
            }
        }
        if field.error.is_none() {
            field.error = ctx
                .validation_error(&name)
                .map(|message| Closure::value(message.to_string()));
        }
        Self {
            name,
            field,
            base: *ctx,
            own_visible_when,
            leaf: None,
        }
    }

    /// 控件比一行输入框高时声明高度档，跳转占位据此画同高的块；缺省按输入框或开关。
    pub(crate) fn shaped(mut self, leaf: shape::Leaf) -> Self {
        self.leaf = Some(leaf);
        self
    }

    /// 记下控件当前值，让后续 `ctx()` 里的闭包能读到本字段的实时状态。
    pub fn with_state(mut self, state: impl Into<String>) -> Self {
        self.field.state = Some(state.into());
        self
    }

    /// 收集渲染时记录字段声明的初始值，仅在 store 未写入该键时由校验与提交面补齐。
    pub(crate) fn record_default(&self, value: serde_json::Value) {
        super::nested::record_default(&self.base, &self.name, value);
    }

    /// 本字段作用域的闭包上下文，求值 label、可见性等 `Closure` 时都用它。
    pub fn ctx(&self) -> ClosureCtx<'_> {
        self.base.for_field(&self.name, self.field.state.as_deref())
    }

    /// 本次渲染用的字段通用层，自定义字段据此读自己声明的规则与槽位。
    pub fn field(&self) -> &Field {
        &self.field
    }

    /// 控件写回 `name` 用的 `field:` 目标，名字经 `ClosureCtx::item_path` 换成条目身份。
    pub fn wire_target(&self, name: &str) -> String {
        format!("field:{}", self.base.item_path(name))
    }

    /// 整组选项控件登记本次渲染出的全部选项取值：写回时只替换这些取值，合并视图里其余取值保留。
    pub(crate) fn register_options(&self, values: impl IntoIterator<Item = String>) {
        let ctx = self.ctx();
        if self.field.visible.get(&ctx) {
            let values = values.into_iter().map(serde_json::Value::from).collect();
            super::nested::register_options(&ctx, &self.name, values);
        }
    }

    /// 字段是否按 inline 排版，选项类控件据此决定横排还是竖排。
    pub fn is_inline(&self) -> bool {
        self.field.inline.get(&self.ctx())
    }

    /// 在作者没有自定义 suffix 时挂上组件自带的尾部装饰，不覆盖显式设置。
    pub fn set_suffix_if_absent(&mut self, suffix: Closure<String>) {
        if self.field.suffix.is_none() {
            self.field.suffix = Some(suffix);
        }
    }

    /// 登记该路径不可由浏览器改写，服务端初始值与 `EventCtx::write_field` 不受影响。
    pub(crate) fn lock(&self) {
        let ctx = self.ctx();
        if ctx.lock().is_none() {
            super::nested::register_locked(&ctx, &self.base.item_path(&self.name));
        }
    }

    /// 把渲染好的控件套进字段外壳：wrapper class、内容槽位、label、helper、error 与 assets。字段不可见时登记锁定并不输出任何节点，因此这是自定义字段渲染的最后一步。
    pub fn wrap(
        &self,
        control: impl RenderSsr,
        chrome: FieldChrome,
        extra_class: Option<&'static str>,
        sink: &mut RenderSink<'_>,
    ) {
        self.wrap_with_header_action(control, chrome, extra_class, None::<&str>, sink);
    }

    pub(crate) fn wrap_control(
        &self,
        chrome: FieldChrome,
        render: impl Fn(&mut RenderSink<'_>),
        sink: &mut RenderSink<'_>,
    ) {
        self.wrap_with_header_action(Lazy::new(render), chrome, None, None::<&str>, sink);
    }

    pub(crate) fn wrap_with_header_action(
        &self,
        control: impl RenderSsr,
        chrome: FieldChrome,
        extra_class: Option<&'static str>,
        header_action: Option<impl RenderSsr>,
        sink: &mut RenderSink<'_>,
    ) {
        if super::nested::collecting(&self.base) {
            return;
        }
        let ctx = self.ctx();
        let visible = self.field.visible.get(&ctx);
        // 随外层 Repeater、Builder 锁定的子字段已被外层路径覆盖，不再逐条登记。不可见字段与禁用、只读字段同样禁止浏览器写入。
        if (!visible || !self.field.is_interactive(&ctx)) && ctx.lock().is_none() {
            super::nested::register_locked(&ctx, &self.base.item_path(&self.name));
        }
        if !visible {
            return;
        }
        if self.field.is_visible(&ctx) {
            let leaf = self.leaf.unwrap_or(match chrome {
                FieldChrome::Boolean => shape::Leaf::Toggle,
                FieldChrome::Input | FieldChrome::Group => shape::Leaf::Input,
            });
            let record = match self.field.helper_text {
                Some(_) => shape::noted_leaf,
                None => shape::leaf,
            };
            record(&ctx, leaf, &self.field.column_span);
        }
        let mut attrs = self
            .wrapper_attributes(&ctx)
            .class(ElementKind::FIELD.default_classes())
            .data("livecell-field", &self.name)
            .data(
                "livecell-key",
                format!("field:{}", ctx.item_path(&self.name)),
            )
            .attr("x-data", self.field.wrapper_data.get(&ctx));
        if let Some(condition) = &self.own_visible_when {
            attrs = condition.toggle(attrs, &ctx);
        }
        if self.field.inline.get(&ctx) || matches!(chrome, FieldChrome::Boolean) {
            attrs = attrs.class("kxed-field-inline");
        }
        if self.field.inline_label.get(&ctx) {
            attrs = attrs.class("kxed-field-inline-label");
        }
        if let Some(extra_class) = extra_class {
            attrs = attrs.class(extra_class);
        }
        // 表单默认两列里要占整行的字段：写了跨列就按取值定，没写时比一行输入框高的长内容控件占整行。
        let long = matches!(
            self.leaf,
            Some(
                shape::Leaf::Area
                    | shape::Leaf::Media
                    | shape::Leaf::Editor
                    | shape::Leaf::Rich
                    | shape::Leaf::Sections
            )
        );
        if self.field.column_span.wide(&ctx).unwrap_or(long) {
            attrs = attrs.class("kxed-field-wide");
        }
        if let Some(size) = self.field.size.get(&ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        push_assets(sink, &self.field.assets);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_body(&control, chrome, &ctx, header_action.as_ref(), s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
    }

    fn wrapper_attributes(&self, ctx: &ClosureCtx<'_>) -> AttrBag {
        let mut attributes = AttrBag::new();
        let concealed = self
            .own_visible_when
            .as_ref()
            .is_some_and(|condition| !condition.matches_for_x_show(ctx));
        let declarations: Vec<String> = self
            .field
            .column_span
            .style(ctx)
            .into_iter()
            .chain(concealed.then(|| "display:none".to_string()))
            .collect();
        if !declarations.is_empty() {
            attributes = attributes.attr("style", declarations.join(";"));
        }
        apply_attrs(attributes, &self.field.extra_attributes, ctx)
    }
}

pub(super) fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    let text = value.as_ref()?.get(ctx);
    if text.is_empty() { None } else { Some(text) }
}

pub(super) fn apply_attrs(
    mut attributes: AttrBag,
    extra: &[(Closure<String>, Closure<String>)],
    ctx: &ClosureCtx<'_>,
) -> AttrBag {
    for (name, value) in extra {
        attributes = attributes.extra(name.get(ctx), value.get(ctx));
    }
    attributes
}
