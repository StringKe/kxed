//! Infolist 组件：把一条记录写成 `<dl>` 只读详情。它不取数、不写状态、不发事件，记录由调用方在 mount 或 event 里取回后交进来，render 因此保持同步。

use super::derived::FormFields;
use super::descriptions::{descriptions_style, Descriptions};
use super::render::render_entry;
use super::InfolistEntry;
use crate::hooks::{FormHook, HookPayload};
use crate::sdui::schema::{
    field_api::component_asset_builders, shape, Closure, ClosureCtx, ColumnSpan, ElementKind,
    IntoClosure,
};
use crate::sdui::{push_assets, push_style, Assets, AttrBag, AttrBagExt, RenderSink};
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
    pub(super) descriptions: Descriptions,
    assets: Assets,
}

impl Infolist {
    pub fn make(record: impl IntoClosure<Value>) -> Self {
        Self {
            record: record.into_closure(),
            items: Vec::new(),
            descriptions: Descriptions::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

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

    /// 返回当前列表所有条目引用的字段路径（按声明顺序）。
    pub fn entry_names(&self) -> Vec<&str> {
        let mut names = Vec::with_capacity(self.items.len());
        for item in &self.items {
            match item {
                Item::Entry(entry) => names.push(entry.entry().name.as_str()),
                Item::Form(fields) => names.extend(fields.names()),
            }
        }
        names
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if crate::sdui::schema::nested::collecting(ctx) {
            return;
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
