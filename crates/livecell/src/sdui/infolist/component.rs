//! Infolist 组件：把一条记录写成 `<dl>` 只读详情。它不取数、不写状态、不发事件，记录由调用方在 mount 或 event 里取回后交进来，render 因此保持同步。

use super::InfolistEntry;
use super::derived::FormFields;
use super::descriptions::{Descriptions, descriptions_style};
use super::render::render_entry;
use crate::hooks::{FormHook, HookPayload};
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure, field_api::component_asset_builders,
    shape,
};
use crate::sdui::{Assets, AttrBag, AttrBagExt, RenderSink, push_assets, push_style};
use serde_json::Value;

/// 声明顺序里的一项：手写条目，或渲染时才展开的一组表单字段。
enum Item {
    Entry(Box<dyn InfolistEntry>),
    Form(FormFields),
}

/// 一条记录的只读详情。记录来源可以是直接给的 `Value`，也可以是按当前求值根算出记录的闭包；渲染时求值根换成这条记录，每个 entry 的取值路径因此相对记录本身。
pub struct Infolist {
    record: Closure<Value>,
    items: Vec<Item>,
    extra_fields: Vec<String>,
    pub(super) descriptions: Descriptions,
    assets: Assets,
}

impl Infolist {
    pub fn make(record: impl IntoClosure<Value>) -> Self {
        Self {
            record: record.into_closure(),
            items: Vec::new(),
            extra_fields: Vec::new(),
            descriptions: Descriptions::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    /// 就近声明本详情列表额外依赖的记录字段路径（支持点分路径），自动纳入详情默认投影。
    pub fn needs_fields<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_fields.extend(fields.into_iter().map(Into::into));
        self
    }

    pub fn entry(mut self, entry: impl InfolistEntry) -> Self {
        self.items.push(Item::Entry(Box::new(entry)));
        self
    }

    pub fn entries<E>(mut self, entries: impl IntoIterator<Item = E>) -> Self
    where
        E: InfolistEntry,
    {
        self.items.extend(
            entries
                .into_iter()
                .map(|entry| Item::Entry(Box::new(entry))),
        );
        self
    }

    pub(super) fn push_form_fields(mut self, fields: FormFields) -> Self {
        self.items.push(Item::Form(fields));
        self
    }

    /// 返回当前列表所有条目引用的字段路径（按声明顺序，含 `needs_fields` 声明）。
    pub fn entry_names(&self) -> Vec<&str> {
        let mut names = Vec::with_capacity(self.items.len() + self.extra_fields.len());
        for item in &self.items {
            match item {
                Item::Entry(entry) => {
                    let chrome = entry.entry();
                    names.push(chrome.name.as_str());
                    names.extend(chrome.extra_fields.iter().map(String::as_str));
                }
                Item::Form(fields) => names.extend(fields.names()),
            }
        }
        names.extend(self.extra_fields.iter().map(String::as_str));
        names
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
        }
        if super::is_collecting_declared_entries() {
            for name in self.entry_names() {
                super::record_projected_field(name);
            }
            for item in &self.items {
                if let Item::Entry(entry) = item {
                    let slots = &entry.entry().slots;
                    for slot in [
                        &slots.above_label,
                        &slots.before_label,
                        &slots.after_label,
                        &slots.below_label,
                        &slots.above_content,
                        &slots.before_content,
                        &slots.after_content,
                        &slots.below_content,
                    ]
                    .into_iter()
                    .flatten()
                    {
                        slot.render(ctx, sink);
                    }
                }
            }
            return;
        }
        for extra in &self.extra_fields {
            super::record_projected_field(extra);
        }
        let columns = &self.descriptions.columns;
        let _shape = shape::open(ctx, shape::Block::Terms, columns, &ColumnSpan::default());
        let record = self.record.get(ctx);
        let record_ctx = ctx.for_record(&record);
        let payload = HookPayload::Infolist {
            record: (!record.is_null()).then_some(&record),
        };
        if let Some(render_ctx) = ctx.render_ctx() {
            render_ctx.render_hook_to(FormHook::InfolistBefore, payload, sink);
        }
        let attrs = AttrBag::new().class(ElementKind::INFOLIST.default_classes());
        let (attrs, styled) = self.descriptions.apply(attrs, ctx);
        let body = crate::Lazy::new(|sink: &mut RenderSink<'_>| {
            for item in &self.items {
                match item {
                    Item::Entry(entry) => render_entry(entry.as_ref(), &record_ctx, sink),
                    Item::Form(fields) => {
                        for entry in fields.entries(&record_ctx) {
                            render_entry(entry.as_ref(), &record_ctx, sink);
                        }
                    }
                }
            }
        });
        sink.render(crate::view! {
            <dl ..&attrs>{&body}</dl>
        });
        if styled {
            push_style(sink, descriptions_style());
        }
        push_assets(sink, &self.assets);
        if let Some(render_ctx) = ctx.render_ctx() {
            render_ctx.render_hook_to(FormHook::InfolistAfter, payload, sink);
        }
    }
}

crate::sdui::schema::impl_schema_render!(Infolist);
