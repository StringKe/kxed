//! `Select::remote` / `Select::remote_options` 的第一页：表单装载时带着已选值取一次，打开下拉即有选项，已选值即使不在第一页也有名称。
//! 结果与 `options_async` 同放在 `$async_options`，用后缀与字段自己的异步选项区分，保存后重填表单仍在。

use super::async_options::normalize_repeater_key;
use crate::fly::ResourceError;
use crate::sdui::fields::remote_options::{self, RemoteOptionsQuery, SEEN};
use crate::sdui::schema::nested::NestedField;
use crate::sdui::schema::{ClosureCtx, OptionsTrigger};
use crate::sdui::{LiveError, Procedures, Viewer};
use crate::store::get_path;
use futures_util::future::join_all;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// 没有装入 runner 时按过程名取数的字段跳过，闭包照常取。
pub(super) struct FirstPages<'a>(pub(super) Option<Procedures<'a>>);

impl FirstPages<'_> {
    pub(super) async fn load(
        &self,
        entries: &[NestedField],
        viewer: &Viewer,
        form_state: &Value,
        ctx: &ClosureCtx<'_>,
    ) -> Map<String, Value> {
        let pages = self.wanted(entries).into_iter().map(|entry| async move {
            let query = RemoteOptionsQuery {
                viewer: viewer.clone(),
                search: String::new(),
                page: 1,
                selected: selected(entry, form_state),
                field: entry.name.clone(),
                row_scope: (!entry.scope.is_empty()).then(|| entry.scope.clone()),
                form_state: form_state.clone(),
            };
            let procedures = self
                .0
                .ok_or_else(|| LiveError::unavailable("no ProcedureRunner is installed"));
            match remote_options::fetch_page(&entry.field, query, procedures, ctx).await {
                Ok((options, more)) => Some((entry.name.as_str(), options, more)),
                // 第一页只是预取：取不到不挡页面，已选值按原值显示，用户搜索时照常报错。
                Err(error) => {
                    let error = ResourceError::from(error);
                    tracing::warn!(target: "kxed::livecell", field = %entry.name, %error, "remote options first page failed");
                    None
                }
            }
        });
        let mut cache = Map::new();
        for (name, options, more) in join_all(pages).await.into_iter().flatten() {
            remember_labels(&mut cache, seen_key(name), &options, |_| true);
            cache.insert(remote_options::options_key(name), Value::Array(options));
            cache.insert(remote_options::more_key(name), Value::Bool(more));
        }
        cache
    }

    /// 行内字段声明了 `depends_on` 时每行条件不同，按行各取一次；否则整列共用行模板取的一份。
    fn wanted<'e>(&self, entries: &'e [NestedField]) -> Vec<&'e NestedField> {
        let names: BTreeSet<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        let mut seen = BTreeSet::new();
        entries
            .iter()
            .filter(|entry| {
                let field = &entry.field;
                let has_source = field.remote_options_loader.is_some()
                    || (field.options_procedure.is_some() && self.0.is_some());
                let template = normalize_repeater_key(&entry.name);
                let shared = if field.reactivity.depends_on.is_empty() {
                    template != entry.name && names.contains(template.as_str())
                } else {
                    entry.name.split('.').any(|segment| segment == "*")
                };
                has_source
                    && field.options_trigger == OptionsTrigger::Search
                    && !shared
                    && seen.insert(entry.name.as_str())
            })
            .collect()
    }
}

fn selected(entry: &NestedField, form_state: &Value) -> Vec<String> {
    if entry.name.split('.').any(|segment| segment == "*") {
        return selected_in_rows(form_state, &entry.name);
    }
    get_path(form_state, &entry.name)
        .filter(|value| !value.is_null())
        .or(entry.default.as_ref())
        .map(remote_options::selected_values)
        .unwrap_or_default()
}

/// 模板路径 `items.*.owner` 在各行里的已选值；不含 `*` 的路径就是字段自己的已选值。
fn selected_in_rows(state: &Value, template: &str) -> Vec<String> {
    let mut nodes = vec![state];
    for segment in template.split('.') {
        nodes = nodes
            .into_iter()
            .flat_map(|node| match (segment, node) {
                ("*", Value::Array(rows)) => rows.iter().collect(),
                _ => node.get(segment).into_iter().collect::<Vec<_>>(),
            })
            .collect();
    }
    let mut seen = BTreeSet::new();
    nodes
        .into_iter()
        .flat_map(remote_options::selected_values)
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

/// 各行共用一份名称簿，行删除或移位后名称仍对得上。
fn seen_key(name: &str) -> String {
    format!("{}{SEEN}", normalize_repeater_key(name))
}

/// 换词会换掉整页选项，名称簿只留仍被选中的旧条目再并入新结果；翻页是追加，旧条目全留。
pub(crate) fn remember_page(
    cache: &mut Map<String, Value>,
    name: &str,
    page: u64,
    options: &[Value],
    state: &Value,
) {
    let selected = selected_in_rows(state, &normalize_repeater_key(name));
    remember_labels(cache, seen_key(name), options, |value| {
        page > 1 || selected.iter().any(|item| item == value)
    });
}

/// 把取回的选项并入名称簿 `key`，旧条目按 `keep` 留存，同值以新名称为准。
pub(crate) fn remember_labels(
    cache: &mut Map<String, Value>,
    key: String,
    options: &[Value],
    keep: impl Fn(&str) -> bool,
) {
    let mut seen = match cache.remove(&key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    seen.retain(|known| {
        known["value"].as_str().is_some_and(&keep)
            && !options.iter().any(|item| item["value"] == known["value"])
    });
    seen.extend(options.iter().cloned());
    cache.insert(key, Value::Array(seen));
}
