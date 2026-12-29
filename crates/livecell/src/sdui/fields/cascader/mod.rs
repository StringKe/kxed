//! Cascader 字段：多级选项逐列展开，字段值是路径数组（多选时是路径数组的数组）。
//! 展开写 `{name}:active`，这是一次普通的 `field:` 更新，组件 event 因此能在这里懒加载下一级；选中经 `$field.select` 写回按渲染时的树算好的完整新值，服务端规则再校验路径有效。

mod checked;
#[cfg(test)]
mod consistency;
mod listing;
mod render;
#[cfg(test)]
mod tests;
mod tree;

pub use tree::CascaderOption;

use super::autocomplete::listbox::{OPEN_SCOPE, picker_style};
use super::remote_options;
use crate::sdui::schema::{
    Closure, ClosureCtx, ElementKind, IntoClosure,
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
};
use crate::sdui::{RenderSink, ShowChecked};
use checked::Checked;
use serde_json::Value;
use std::sync::Arc;
use tree::{Node, Path};

const CASCADER: ElementKind = ElementKind::input_control("kxed-cascader");
const RULE_KEY: &str = "cascader_path";

type PathCheck = Arc<dyn Fn(&[String], &ClosureCtx<'_>) -> bool + Send + Sync>;

/// 渲染与校验共用的配置快照：选项树来源与决定路径是否合法的开关。
#[derive(Clone)]
struct Source {
    options: Vec<CascaderOption>,
    resolver: Option<Closure<Vec<CascaderOption>>>,
    multiple: Closure<bool>,
    change_on_select: Closure<bool>,
    valid_path: Option<PathCheck>,
}

impl Source {
    fn roots(&self, ctx: &ClosureCtx<'_>) -> Vec<Node> {
        let mut roots: Vec<Node> = self
            .options
            .iter()
            .map(|option| option.resolve(ctx))
            .collect();
        if let Some(resolver) = &self.resolver {
            roots.extend(resolver.get(ctx).iter().map(|option| option.resolve(ctx)));
        }
        roots
    }

    fn check(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Result<(), String> {
        let multiple = self.multiple.get(ctx);
        let Some(paths) = tree::parse_value(value, multiple) else {
            return Err(ctx.sdui("sdui-rule-option-path"));
        };
        if paths.is_empty() {
            return Ok(());
        }
        let roots = self.roots(ctx);
        let parents = multiple || self.change_on_select.get(ctx);
        for path in &paths {
            let valid = match &self.valid_path {
                Some(check) => check(path, ctx),
                None => tree::chain(&roots, path).is_some_and(|nodes| {
                    nodes.last().is_some_and(|last| parents || last.is_leaf())
                        && nodes.iter().all(|node| !node.disabled)
                }),
            };
            if !valid {
                return Err(ctx.sdui_with(
                    "sdui-rule-invalid-path",
                    &[("path", tree::labels(&roots, path).join(" / ").into())],
                ));
            }
        }
        Ok(())
    }
}

pub struct Cascader {
    pub(super) field: Field,
    value: Vec<String>,
    values: Vec<Path>,
    source: Source,
    strategy: ShowChecked,
    searchable: Closure<bool>,
    search_limit: Closure<usize>,
    last_level_only: Closure<bool>,
    separator: Closure<String>,
    texts: render::Texts,
}

impl Cascader {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, CASCADER);
        field.wrapper_data = Closure::value(OPEN_SCOPE.to_string());
        field.assets = std::mem::take(&mut field.assets).styles([
            picker_style(),
            crate::sdui::style!(file: "assets/cascader.css"),
        ]);
        Self {
            field,
            value: Vec::new(),
            values: Vec::new(),
            source: Source {
                options: Vec::new(),
                resolver: None,
                multiple: Closure::value(false),
                change_on_select: Closure::value(false),
                valid_path: None,
            },
            strategy: ShowChecked::Parent,
            searchable: Closure::value(false),
            search_limit: Closure::value(50),
            last_level_only: Closure::value(false),
            separator: Closure::value(" / ".to_string()),
            texts: render::Texts::default(),
        }
        .sync_rule()
    }

    /// 单选的默认路径，合并视图里已有取值时以取值为准。
    pub fn value(mut self, path: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.value = path.into_iter().map(Into::into).collect();
        self
    }

    /// 多选的默认路径集合。
    pub fn values<P>(mut self, paths: impl IntoIterator<Item = P>) -> Self
    where
        P: IntoIterator,
        P::Item: Into<String>,
    {
        self.values = paths
            .into_iter()
            .map(|path| path.into_iter().map(Into::into).collect())
            .collect();
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = CascaderOption>) -> Self {
        self.source.options.extend(options);
        self.sync_rule()
    }

    /// 选项来自一个 query：`{name}:search` 与翻页事件到达时 `FormState::options` 调用它，取回的 `value` 与 `label` 作为第一层选项；需要多层树或按 `{name}:active` 懒加载子级的数据源用 `options_with`。
    pub fn remote(mut self, procedure: impl Into<&'static str>) -> Self {
        self.field.bind_options(procedure.into());
        let name = self.field.name.clone();
        self.searchable = Closure::value(true);
        self.options_with(move |ctx| {
            remote_options::pairs(&name, ctx)
                .into_iter()
                .map(|(value, label)| CascaderOption::new(value, label))
                .collect()
        })
    }

    /// 搜索时读 `{name}:search`，可以交回一棵更深的树供整路径匹配。
    pub fn options_with(
        mut self,
        options: impl Fn(&ClosureCtx<'_>) -> Vec<CascaderOption> + Send + Sync + 'static,
    ) -> Self {
        self.source.resolver = Some(Closure::new(options));
        self.sync_rule()
    }

    /// 懒加载树的路径校验。缺省时按当前求值出的树判定，未展开过的合法路径会被拒绝。
    pub fn validate_path_with(
        mut self,
        check: impl Fn(&[String], &ClosureCtx<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.source.valid_path = Some(Arc::new(check));
        self.sync_rule()
    }

    pub fn multiple(self) -> Self {
        self.multiple_if(true)
    }

    pub fn multiple_if(mut self, multiple: impl IntoClosure<bool>) -> Self {
        self.source.multiple = multiple.into_closure();
        self.sync_rule()
    }

    /// 单选时点击任意一级都选中该级路径，而不是只有末级可选。
    pub fn change_on_select(self) -> Self {
        self.change_on_select_if(true)
    }

    pub fn change_on_select_if(mut self, enabled: impl IntoClosure<bool>) -> Self {
        self.source.change_on_select = enabled.into_closure();
        self.sync_rule()
    }

    /// 多选时值里放哪些路径，缺省 `ShowChecked::Parent`。
    pub fn show_checked_strategy(mut self, strategy: ShowChecked) -> Self {
        self.strategy = strategy;
        self
    }

    /// 搜索按完整路径的标签匹配，结果渲染成一列平铺的路径。
    pub fn searchable(self) -> Self {
        self.searchable_if(true)
    }

    pub fn searchable_if(mut self, searchable: impl IntoClosure<bool>) -> Self {
        self.searchable = searchable.into_closure();
        self
    }

    pub fn search_limit(mut self, limit: impl IntoClosure<usize>) -> Self {
        self.search_limit = limit.into_closure();
        self
    }

    pub fn search_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.texts.search_placeholder = placeholder.into_closure();
        self
    }

    /// 触发器只显示末级标签，默认显示完整路径。
    pub fn display_last_level(self) -> Self {
        self.display_last_level_if(true)
    }

    pub fn display_last_level_if(mut self, last_only: impl IntoClosure<bool>) -> Self {
        self.last_level_only = last_only.into_closure();
        self
    }

    pub fn separator(mut self, separator: impl IntoClosure<String>) -> Self {
        self.separator = separator.into_closure();
        self
    }

    pub fn loading(mut self, loading: impl IntoClosure<bool>) -> Self {
        self.texts.loading = loading.into_closure();
        self
    }

    pub fn loading_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.texts.loading_message = message.into_closure();
        self
    }

    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.texts.empty = message.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let prepared = self.field.prepare(ctx);
        let (multiple, paths) = {
            let base = prepared.ctx();
            let multiple = self.source.multiple.get(&base);
            if crate::sdui::schema::nested::collecting(&base) {
                if multiple && !self.values.is_empty() {
                    let normalized =
                        Checked::new(&self.source.roots(&base), &self.values).values(self.strategy);
                    if !normalized.is_empty() {
                        prepared.record_default(serde_json::Value::Array(
                            normalized
                                .into_iter()
                                .map(|path| {
                                    serde_json::Value::Array(
                                        path.into_iter().map(serde_json::Value::String).collect(),
                                    )
                                })
                                .collect(),
                        ));
                    }
                } else if !multiple && !self.value.is_empty() {
                    prepared.record_default(serde_json::Value::Array(
                        self.value
                            .iter()
                            .cloned()
                            .map(serde_json::Value::String)
                            .collect(),
                    ));
                }
            }
            let mut paths = match base.get(&prepared.name).filter(|value| !value.is_null()) {
                Some(value) => tree::parse_value(Some(value), multiple).unwrap_or_default(),
                None if multiple => self.values.clone(),
                None if self.value.is_empty() => Vec::new(),
                None => vec![self.value.clone()],
            };
            if multiple {
                paths = Checked::new(&self.source.roots(&base), &paths).values(self.strategy);
            }
            (multiple, paths)
        };
        let state: Vec<String> = paths.iter().map(|path| path.join("/")).collect();
        let prepared = prepared.with_state(state.join(","));
        prepared.wrap_control(
            FieldChrome::Group,
            |s| render::render(self, &prepared, &paths, multiple, s),
            sink,
        );
    }

    /// 规则捕获的是选项来源与开关的快照，因此每次改动它们都重建这一条，其余规则保持原位。
    fn sync_rule(mut self) -> Self {
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        let source = self.source.clone();
        self.field
            .rules
            .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
                source.check(value, ctx)
            }));
        self
    }
}

field_builders!(Cascader);
