//! Validator、Dehydrator 与 schema 字段枚举共用的字段集合：显式字段加上从 schema 派生的字段。派生用一次收集渲染取回经过 `PreparedField::new` 的全部字段，HTML 丢弃；`.child(Html)` 里预先渲染好的字段不经过它，因此不在派生范围内。

use super::dehydrate::{get_path, set_path};
use super::field::humanize;
use super::nested::{expand, Collector, NestedField};
use super::{ClosureCtx, Field, IntoSchema, Schema, SchemaSource};
use crate::sdui::{PageLanguage, RenderOperation, Viewer};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::PoisonError;

#[derive(Clone, Default)]
pub(crate) struct FieldSet {
    explicit: Vec<Field>,
    sources: Vec<SchemaSource>,
    without: Vec<String>,
    keep_namespace: Option<&'static str>,
    #[cfg(feature = "fly")]
    include_hidden_containers: bool,
}

impl FieldSet {
    pub(crate) fn push(&mut self, field: Field) {
        self.explicit.push(field);
    }

    pub(crate) fn source(&mut self, source: SchemaSource) {
        self.sources.push(source);
    }

    /// `$` 开头的名字默认按框架命名空间滤掉；调用方自己的字段挂在某个 `$` 命名空间下时（例如仪表盘筛选），用它放行该命名空间。
    #[cfg(feature = "fly")]
    pub(crate) fn keep_namespace(&mut self, namespace: &'static str) {
        self.keep_namespace = Some(namespace);
    }

    /// 静态全量收集（如 `Select::options_async` 预加载）时穿透条件隐藏的布局容器，确保后显示字段也能拿到预加载选项。
    #[cfg(feature = "fly")]
    pub(crate) fn include_hidden_containers(&mut self) {
        self.include_hidden_containers = true;
    }

    pub(crate) fn exclude(&mut self, name: String) {
        self.without.push(name);
    }

    pub(crate) fn derives(&self) -> bool {
        !self.sources.is_empty()
    }

    /// 按渲染顺序给出全部字段，容器排在自己的子字段之前。显式字段替换同名派生项及其子项，再接上自己的子字段；`without` 最后去掉被排除的名字及其子项。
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
        #[cfg(feature = "fly")]
        let collecting = if self.include_hidden_containers {
            ctx.collecting_all_into(&collector)
        } else {
            ctx.collecting_into(&collector)
        };
        #[cfg(not(feature = "fly"))]
        let collecting = ctx.collecting_into(&collector);
        let mut buf = crate::sdui::HtmlBuffer::new();
        let mut assets = crate::sdui::AssetCollector::new();
        let mut sink = crate::sdui::RenderSink::new(&mut buf, &mut assets);
        for source in &self.sources {
            source.get(&collecting).render(&collecting, &mut sink);
            sink.buf.clear();
        }
        let mut seen = BTreeSet::new();
        collector
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .into_iter()
            .filter(|entry| {
                let own = !entry.name.starts_with('$')
                    || self
                        .keep_namespace
                        .is_some_and(|ns| entry.name.starts_with(&format!("{ns}.")));
                own && seen.insert(entry.name.clone())
            })
            .collect()
    }
}

impl Schema {
    /// 顶层字段名，按声明顺序，不含敏感字段。收集不针对任何记录，按条件隐藏、非当前页签与向导其他步骤里的字段都在内；Repeater 与 Builder 条目里的子字段跟随容器，不单独列出。
    pub fn field_names(&self) -> Vec<String> {
        plain_fields(self.clone().into_schema())
            .into_iter()
            .map(|entry| entry.name)
            .collect()
    }

    /// `field_names` 里一个字段按 page 语言的称呼：声明了 label 取它，没声明或为空时按字段名推导，与表单上显示的一致；不是顶层的非敏感字段时返回 None。
    pub fn field_label(&self, name: &str, page: &impl PageLanguage) -> Option<String> {
        let entry = plain_fields(self.clone().into_schema())
            .into_iter()
            .find(|entry| entry.name == name)?;
        let errors = BTreeMap::new();
        let record = Value::Object(Map::new());
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false)
            .with_language(page.locale(), page.catalog());
        let declared = entry
            .field
            .label
            .map(|label| label.get(&ctx))
            .filter(|label| !label.is_empty());
        Some(declared.unwrap_or_else(|| humanize(name)))
    }

    /// 从一条记录里只取 `field_names` 列出的字段，记录里的其他键不进结果。
    pub fn project(&self, record: &Value) -> Value {
        let mut output = Value::Object(Map::new());
        for name in self.field_names() {
            if let Some(value) = get_path(record, &name) {
                set_path(&mut output, &name, value.clone());
            }
        }
        output
    }
}

/// 顶层且非敏感的字段：记录投影与派生表格列都不能带出密码这类字段。
pub(crate) fn plain_fields(source: SchemaSource) -> Vec<NestedField> {
    let errors = BTreeMap::new();
    let record = Value::Object(Map::new());
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false);
    let mut fields = FieldSet::default();
    fields.source(source);
    fields
        .entries(&ctx)
        .into_iter()
        .filter(|entry| entry.scope.is_empty() && !entry.field.sensitive)
        .collect()
}

/// `name` 等于 `prefix` 或位于它之下。
pub(crate) fn covers(prefix: &str, name: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}
