//! Transfer 字段：源栏与目标栏两个列表，字段值是目标栏的 id 数组。
//! 每次移动都由浏览器插件按渲染时的值算出完整新数组，经 `$field.select` 整组写回；服务端规则只接受数据源里存在的 id。

mod items;
mod render;
mod source;
#[cfg(test)]
mod tests;

pub use source::TransferItem;

use super::autocomplete::listbox::picker_style;
use super::remote_options;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
    shape::Leaf,
    validation::Rule,
};
use crate::sdui::{Lazy, RenderSink};
use source::Source;
use std::sync::Arc;

const TRANSFER: ElementKind = ElementKind::new("kxed-transfer");
const RULE_KEY: &str = "transfer_items";

pub struct Transfer {
    pub(super) field: Field,
    values: Vec<Closure<String>>,
    source: Source,
    page_size: Closure<usize>,
    has_more: Option<Closure<bool>>,
    searchable: Closure<bool>,
    search_placeholder: Closure<String>,
    one_way: Closure<bool>,
    titles: [Closure<String>; 2],
    labels: render::Labels,
}

impl Transfer {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, TRANSFER);
        field.assets = std::mem::take(&mut field.assets).styles([picker_style()]);
        let mut transfer = Self {
            field,
            values: Vec::new(),
            source: Source::default(),
            page_size: Closure::value(20),
            has_more: None,
            searchable: Closure::value(false),
            search_placeholder: crate::sdui::i18n::msg("sdui-search"),
            one_way: Closure::value(false),
            titles: [
                crate::sdui::i18n::msg("sdui-transfer-source"),
                crate::sdui::i18n::msg("sdui-transfer-target"),
            ],
            labels: render::Labels::default(),
        };
        transfer.sync_rule();
        transfer
    }

    /// 目标栏的默认 id，合并视图里已有取值时以取值为准。
    pub fn values(mut self, values: impl IntoIterator<Item = impl IntoClosure<String>>) -> Self {
        self.values = values.into_iter().map(IntoClosure::into_closure).collect();
        self
    }

    /// 整份静态数据源。源栏的搜索与分页都在服务端按它完成，规则也按它判定 id 是否存在。
    pub fn items(mut self, items: impl IntoIterator<Item = TransferItem>) -> Self {
        self.source.items.extend(items);
        self.sync_rule();
        self
    }

    /// 大数据源的当前一页：闭包读 `{name}:search` 与 `{name}:page` 返回已经搜索、分页好的条目，服务端只去掉已在目标栏里的项。
    /// 异步取数在组件的 event 里完成。
    pub fn items_with(
        mut self,
        items: impl Fn(&ClosureCtx<'_>) -> Vec<TransferItem> + Send + Sync + 'static,
    ) -> Self {
        self.source.page = Some(Closure::new(items));
        self.sync_rule();
        self
    }

    /// 数据源来自一个 query：`{name}:search` 与翻页事件到达时 `FormState::options` 调用它，取回的 `value` 与 `label` 作为当前一页。
    /// 目标栏的展示与存在性判定仍用 `selected_items_with` 与 `contains_with`。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        let name = self.field.name.clone();
        self.searchable = Closure::value(true);
        self.items_with(move |ctx| {
            remote_options::pairs(&name, ctx)
                .into_iter()
                .map(|(key, label)| TransferItem::new(key, label))
                .collect()
        })
    }

    /// 目标栏条目的展示信息。远程数据源下目标 id 不一定在当前页里，缺省时目标栏直接显示 id。
    pub fn selected_items_with(
        mut self,
        items: impl Fn(&ClosureCtx<'_>) -> Vec<TransferItem> + Send + Sync + 'static,
    ) -> Self {
        self.source.selected = Some(Closure::new(items));
        self.sync_rule();
        self
    }

    /// 远程数据源的存在性判定。未设置时只认静态条目与两个闭包当前返回的条目，因此当前页之外的合法 id 会被拒绝，大数据源必须提供它。
    pub fn contains_with(
        mut self,
        contains: impl Fn(&str, &ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.source.contains = Some(Arc::new(contains));
        self.sync_rule();
        self
    }

    /// 静态数据源每次多展示的条数，默认 20。
    pub fn page_size(mut self, size: impl IntoClosure<usize>) -> Self {
        self.page_size = size.into_closure();
        self
    }

    /// 远程数据源是否还有下一页。静态数据源按过滤结果自行判定，不需要它。
    pub fn has_more(mut self, has_more: impl IntoClosure<bool>) -> Self {
        self.has_more = Some(has_more.into_closure());
        self
    }

    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.search_placeholder = placeholder.into_closure();
        self
    }

    /// 单向模式：只能从源栏移入，目标栏逐项移除，没有反向移动按钮。
    pub fn one_way(self) -> Self {
        self.one_way_if(true)
    }

    pub fn one_way_if(mut self, one_way: impl IntoClosure<bool>) -> Self {
        self.one_way = one_way.into_closure();
        self
    }

    pub fn titles(
        mut self,
        source: impl IntoClosure<String>,
        target: impl IntoClosure<String>,
    ) -> Self {
        self.titles = [source.into_closure(), target.into_closure()];
        self
    }

    pub fn load_more_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.labels.load_more = label.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.labels.empty = message.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, values) = self.field.bind_values(ctx, |ctx| {
            self.values.iter().map(|value| value.get(ctx)).collect()
        });
        let prepared = prepared.shaped(Leaf::Area);
        let (control_html, control_assets) = crate::sdui::render_with_assets(|s| {
            render::render(self, &prepared, &values, s);
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }

    /// 规则捕获的是数据源配置的快照，因此每次改动数据源都重建这一条，其余规则保持原位。
    fn sync_rule(&mut self) {
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        let source = self.source.clone();
        self.field
            .rules
            .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
                source.check(value, ctx)
            }));
    }
}

field_builders!(Transfer);
