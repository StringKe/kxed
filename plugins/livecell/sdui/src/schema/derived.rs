//! Validator 与 Dehydrator 共用的字段集合：显式字段加上从 schema 派生的字段。
//! 派生用一次收集渲染取回经过 `PreparedField::new` 的全部字段，HTML 丢弃；
//! `.child(Html)` 里预先渲染好的字段不经过它，因此不在派生范围内。

use super::nested::{expand, Collector, NestedField};
use super::{ClosureCtx, Field, SchemaSource};
use std::collections::BTreeSet;
use std::sync::PoisonError;

#[derive(Clone, Default)]
pub(crate) struct FieldSet {
    explicit: Vec<Field>,
    sources: Vec<SchemaSource>,
    without: Vec<String>,
}

impl FieldSet {
    pub(crate) fn push(&mut self, field: Field) {
        self.explicit.push(field);
    }

    pub(crate) fn source(&mut self, source: SchemaSource) {
        self.sources.push(source);
    }

    pub(crate) fn exclude(&mut self, name: String) {
        self.without.push(name);
    }

    pub(crate) fn derives(&self) -> bool {
        !self.sources.is_empty()
    }

    /// 按渲染顺序给出全部字段，容器排在自己的子字段之前。显式字段替换同名派生项及其子项，
    /// 再接上自己的子字段；`without` 最后去掉被排除的名字及其子项。
    pub(crate) fn entries(&self, ctx: &ClosureCtx<'_>) -> Vec<NestedField> {
        let mut entries = self.derived(ctx);
        for field in &self.explicit {
            let name = field.prepare(ctx).name;
            let position = entries.iter().position(|entry| entry.name == name);
            entries.retain(|entry| !covers(&name, &entry.name));
            let mut block = vec![NestedField {
                name,
                scope: ctx.scope().to_string(),
                field: field.clone(),
            }];
            block.extend(expand(field, ctx));
            let at = position.map_or(entries.len(), |index| index.min(entries.len()));
            let tail = entries.split_off(at);
            entries.extend(block);
            entries.extend(tail);
        }
        entries.retain(|entry| {
            !self
                .without
                .iter()
                .any(|excluded| covers(excluded, &entry.name))
        });
        entries
    }

    /// `$` 开头的是框架命名空间（modal、表格、折叠态），不是本表单的字段。同名只保留第一次出现。
    fn derived(&self, ctx: &ClosureCtx<'_>) -> Vec<NestedField> {
        if self.sources.is_empty() {
            return Vec::new();
        }
        let collector = Collector::default();
        let collecting = ctx.collecting_into(&collector);
        for source in &self.sources {
            source.get(&collecting).render(&collecting);
        }
        let mut seen = BTreeSet::new();
        collector
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .into_iter()
            .filter(|entry| !entry.name.starts_with('$') && seen.insert(entry.name.clone()))
            .collect()
    }
}

/// `name` 等于 `prefix` 或位于它之下。
pub(crate) fn covers(prefix: &str, name: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}
