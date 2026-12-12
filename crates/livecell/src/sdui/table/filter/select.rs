//! 下拉筛选器：单选或多选。选项值一律按字符串比对，回解成什么 JSON 形状由 `TableState::defaults` 里这一维的默认值决定。

use super::{contains_option, PreparedFilter, TableFilter};
use crate::sdui::fields::select_panel::simple::{SimpleOption, SimpleSelect};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink};

const CHECKLIST_OPTION: ElementKind = ElementKind::new("kxed-select-check");

#[cfg(feature = "fly")]
pub(crate) const ASYNC_FILTER_OPTIONS_KEY: &str = "$async_filter_options";

#[cfg(feature = "fly")]
pub(crate) type AsyncFilterOptionsLoader = std::sync::Arc<
    dyn Fn(
            &crate::sdui::Viewer,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<Vec<FilterOption>, crate::fly::ResourceError>,
                    > + Send,
            >,
        > + Send
        + Sync,
>;

/// 下拉筛选器的一个选项。
pub struct FilterOption {
    value: String,
    label: Closure<String>,
}

impl FilterOption {
    pub fn new(value: impl Into<String>, label: impl IntoClosure<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into_closure(),
        }
    }

    /// 选项文字与取值相同。
    pub fn plain(value: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            label: Closure::value(value.clone()),
            value,
        }
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    #[cfg(feature = "fly")]
    pub(crate) fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }
}

pub struct SelectFilter {
    key: String,
    label: Option<Closure<String>>,
    options: Vec<FilterOption>,
    #[cfg(feature = "fly")]
    async_options: Option<AsyncFilterOptionsLoader>,
    multiple: bool,
    placeholder: Closure<String>,
}

impl SelectFilter {
    /// `key` 是筛选键，同时决定 URL 键 `<表>_f_<key>` 与控件路径。
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            options: Vec::new(),
            #[cfg(feature = "fly")]
            async_options: None,
            multiple: false,
            placeholder: crate::sdui::i18n::msg("sdui-all"),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = FilterOption>) -> Self {
        self.options.extend(options);
        self
    }

    /// 声明式异步动态筛选选项：Fly `ListPage` 在 `mount` 阶段并发拉取并缓存到本页状态，渲染时自动注入。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    pub fn options_async<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(&crate::sdui::Viewer) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Vec<FilterOption>, crate::fly::ResourceError>>
            + Send
            + 'static,
    {
        self.async_options = Some(std::sync::Arc::new(move |viewer| Box::pin(loader(viewer))));
        self
    }

    /// 允许多选。回传的是选中值的数组，URL 上写成逗号分隔。
    pub fn multiple(mut self) -> Self {
        self.multiple = true;
        self
    }

    /// 空值选项的文字，选中它等于清掉这一维。多选时不出现。
    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = placeholder.into_closure();
        self
    }

    fn resolved_options(&self, filter: &PreparedFilter<'_>) -> Vec<(String, String)> {
        let ctx = filter.ctx();
        let mut pairs: Vec<(String, String)> = Vec::with_capacity(self.options.len());
        for option in &self.options {
            let label = option.label.get(ctx);
            if let Some(existing) = pairs.iter_mut().find(|(v, _)| v == &option.value) {
                existing.1 = label;
            } else {
                pairs.push((option.value.clone(), label));
            }
        }
        #[cfg(feature = "fly")]
        let pairs = self.append_async_options(pairs, ctx);
        pairs
    }

    #[cfg(feature = "fly")]
    fn append_async_options(
        &self,
        mut pairs: Vec<(String, String)>,
        ctx: &ClosureCtx<'_>,
    ) -> Vec<(String, String)> {
        if self.async_options.is_some() {
            if let Some(serde_json::Value::Object(cache)) = ctx.get(ASYNC_FILTER_OPTIONS_KEY) {
                if let Some(serde_json::Value::Array(items)) = cache.get(&self.key) {
                    for item in items {
                        if let (Some(value), Some(label)) = (
                            item.get("value").and_then(serde_json::Value::as_str),
                            item.get("label").and_then(serde_json::Value::as_str),
                        ) {
                            if let Some(existing) = pairs.iter_mut().find(|(v, _)| v == value) {
                                existing.1 = label.to_string();
                            } else {
                                pairs.push((value.to_string(), label.to_string()));
                            }
                        }
                    }
                }
            }
        }
        pairs
    }

    fn labels(&self, filter: &PreparedFilter<'_>) -> Vec<String> {
        let value = filter.value(&self.key);
        self.resolved_options(filter)
            .into_iter()
            .filter(|(option_value, _)| contains_option(value, option_value))
            .map(|(_, label)| label)
            .collect()
    }
}

impl TableFilter for SelectFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.key.clone()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => self.key.clone(),
        }
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        if self.multiple {
            self.checklist(filter, sink);
            return;
        }
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let resolved = self.resolved_options(filter);
        let selected = resolved
            .iter()
            .find(|(option_value, _)| contains_option(value, option_value))
            .map_or("", |(option_value, _)| option_value.as_str());
        let mut options = vec![SimpleOption::new("", self.placeholder.get(ctx))];
        for (option_value, label) in &resolved {
            options.push(SimpleOption::new(option_value, label.clone()));
        }
        SimpleSelect::new(self.label(ctx), selected)
            .model(filter.target(&self.key))
            .options(options)
            .render(sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let labels = self.labels(filter);
        (!labels.is_empty()).then(|| labels.join(", "))
    }

    #[cfg(feature = "fly")]
    fn async_options_loader(&self) -> Option<(String, AsyncFilterOptionsLoader)> {
        self.async_options
            .as_ref()
            .map(|loader| (self.key.clone(), loader.clone()))
    }
}

impl SelectFilter {
    /// 多选收成与单选同高的触发器，点开是一列勾选框。
    /// 原生 `<select multiple>` 渲染成多行列表框，会把同一行的筛选控件撑成不同高度。
    fn checklist(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        push_style(sink, crate::sdui::style!(file: "assets/pickers.css"));
        push_style(
            sink,
            crate::sdui::style!(file: "assets/select-dropdown.css"),
        );
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let label = TableFilter::label(self, ctx);
        let target = filter.target(&self.key);
        let resolved = self.resolved_options(filter);
        let summary = self
            .summary(filter)
            .unwrap_or_else(|| self.placeholder.get(ctx));

        let root_attrs = AttrBag::new()
            .class("kxed-picker-root")
            .data("livecell-field", "")
            .attr("x-data", "kxedPicker()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "open=false");
        let trigger_attrs = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::INPUT.default_classes())
            .class("kxed-select-trigger")
            .aria("label", &label)
            .aria("expanded", "false")
            .attr("x-bind:aria-expanded", "open")
            .attr("x-on:click", "open = !open");
        let mut dropdown_attrs = crate::sdui::overlay::DROPDOWN_TRANSITION
            .into_iter()
            .fold(AttrBag::new(), |panel, (name, value)| {
                panel.attr(name, value)
            })
            .class("kxed-select-dropdown")
            .role("group")
            .aria("label", &label)
            .attr("x-show", "open")
            .attr("x-cloak", "");
        let _ = &mut dropdown_attrs;

        sink.buf.push_static("<div");
        root_attrs.write_to(sink.buf);
        sink.buf.push_static("><button");
        trigger_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        sink.buf.push_escaped(&summary);
        sink.buf.push_static("</button><div");
        dropdown_attrs.write_to(sink.buf);
        sink.buf.push_static(">");

        let label_attrs = AttrBag::new().class(CHECKLIST_OPTION.default_classes());
        for (option_value, option_label) in resolved {
            let mut input_attrs = AttrBag::new()
                .class(ElementKind::CHECKBOX.default_classes())
                .attr("type", "checkbox")
                .attr("value", &option_value);
            if contains_option(value, &option_value) {
                input_attrs = input_attrs.bool_attr("checked", true);
            }
            input_attrs = input_attrs
                .data("livecell-debounce", "0")
                .data("livecell-events", "change")
                .data("livecell-model", &target)
                .data("livecell-value", "array");
            sink.buf.push_static("<label");
            label_attrs.write_to(sink.buf);
            sink.buf.push_static("><input");
            input_attrs.write_to(sink.buf);
            sink.buf.push_static(">");
            sink.buf.push_escaped(&option_label);
            sink.buf.push_static("</label>");
        }
        sink.buf.push_static("</div></div>");
    }
}

#[cfg(test)]
mod dedup_tests {
    use super::*;
    use crate::sdui::table::{MemoryRecords, TableState};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn select_filter_deduplicates_static_and_async_options_by_value() {
        let filter = SelectFilter::make("status").options([
            FilterOption::new("open", "Open Old"),
            FilterOption::new("closed", "Closed"),
            FilterOption::new("open", "Open Static"),
        ]);
        #[cfg(feature = "fly")]
        let filter = filter.options_async(|_| async { Ok(Vec::new()) });

        let state = json!({
            "$async_filter_options": {
                "status": [
                    { "value": "open", "label": "Open Async" },
                    { "value": "pending", "label": "Pending Async" }
                ]
            }
        });
        let errors = BTreeMap::new();
        let viewer = crate::sdui::Viewer::anonymous();
        let ctx = ClosureCtx::for_render(
            &errors,
            &state,
            &viewer,
            crate::sdui::RenderOperation::Direct,
            false,
        );
        let table_state = TableState::new("items", MemoryRecords::new([]));
        let prepared = PreparedFilter::new(&table_state, ctx, vec!["status".to_owned()]);
        let resolved = filter.resolved_options(&prepared);
        #[cfg(feature = "fly")]
        assert_eq!(
            resolved,
            vec![
                ("open".to_owned(), "Open Async".to_owned()),
                ("closed".to_owned(), "Closed".to_owned()),
                ("pending".to_owned(), "Pending Async".to_owned()),
            ]
        );
        #[cfg(not(feature = "fly"))]
        assert_eq!(
            resolved,
            vec![
                ("open".to_owned(), "Open Static".to_owned()),
                ("closed".to_owned(), "Closed".to_owned()),
            ]
        );
    }
}
