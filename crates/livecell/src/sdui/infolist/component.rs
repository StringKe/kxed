//! Infolist 组件：把一条记录写成 `<dl>` 只读详情。它不取数、不写状态、不发事件，记录由调用方在 mount 或 event 里取回后交进来，render 因此保持同步。

use super::descriptions::{descriptions_style, Descriptions};
use super::render::render_entry;
use super::InfolistEntry;
use crate::hooks::{FormHook, HookPayload};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
    SchemaSource,
};
use crate::sdui::{push_assets, push_style, Assets, AttrBag, AttrBagExt, RenderSink};
use serde_json::Value;

/// 一条记录的只读详情。记录来源可以是直接给的 `Value`，也可以是按当前求值根算出记录的闭包；渲染时求值根换成这条记录，每个 entry 的取值路径因此相对记录本身。
pub struct Infolist {
    record: Closure<Value>,
    entries: Vec<Box<dyn InfolistEntry>>,
    pub(super) derived_schema: Option<SchemaSource>,
    pub(super) derived_entry_names: Vec<String>,
    pub(super) descriptions: Descriptions,
    assets: Assets,
}

impl Infolist {
    pub fn make(record: impl IntoClosure<Value>) -> Self {
        Self {
            record: record.into_closure(),
            entries: Vec::new(),
            derived_schema: None,
            derived_entry_names: Vec::new(),
            descriptions: Descriptions::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn entry(mut self, entry: impl InfolistEntry) -> Self {
        self.entries.push(Box::new(entry));
        self
    }

    pub fn entries<E>(mut self, entries: impl IntoIterator<Item = E>) -> Self
    where
        E: InfolistEntry,
    {
        self.entries.extend(
            entries
                .into_iter()
                .map(|entry| Box::new(entry) as Box<dyn InfolistEntry>),
        );
        self
    }

    /// 返回当前列表所有条目引用的字段路径（按声明顺序）。
    pub fn entry_names(&self) -> Vec<&str> {
        self.derived_entry_names
            .iter()
            .map(String::as_str)
            .chain(self.entries.iter().map(|entry| entry.entry().name.as_str()))
            .collect()
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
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
            if let Some(schema) = &self.derived_schema {
                for entry in super::derived::build_entries(schema, &record_ctx) {
                    render_entry(entry.as_ref(), &record_ctx, sink);
                }
            }
            for entry in &self.entries {
                render_entry(entry.as_ref(), &record_ctx, sink);
            }
        });
        sink.render(crate::view! {
            <dl ..&attrs>{&body}</dl>
        });
        // 带边框的格子留白读 table-view.css 里的密度变量，两张样式表一起挂。
        if styled {
            push_style(sink, crate::sdui::table::table_view_style());
            push_style(sink, descriptions_style());
        }
        push_assets(sink, &self.assets);
        if let Some(render_ctx) = ctx.render_ctx() {
            render_ctx.render_hook_to(FormHook::InfolistAfter, payload, sink);
        }
    }
}

crate::sdui::schema::impl_schema_render!(Infolist);
