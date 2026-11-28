//! 下拉筛选器：单选或多选。选项值一律按字符串比对，回解成什么 JSON 形状由 `TableState::defaults` 里这一维的默认值决定。

use super::{contains_option, PreparedFilter, TableFilter};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::sdui::{
    Html, HtmlButton, HtmlDiv, HtmlInput, HtmlLabel, HtmlOption, HtmlSelect, ToHtml,
};

const CHECKLIST_OPTION: ElementKind = ElementKind::new("kxed-select-check");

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
}

pub struct SelectFilter {
    key: String,
    label: Option<Closure<String>>,
    options: Vec<FilterOption>,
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

    fn labels(&self, filter: &PreparedFilter<'_>) -> Vec<String> {
        let value = filter.value(&self.key);
        self.options
            .iter()
            .filter(|option| contains_option(value, &option.value))
            .map(|option| option.label.get(filter.ctx()))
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

    fn control(&self, filter: &PreparedFilter<'_>) -> Html {
        if self.multiple {
            return self.checklist(filter);
        }
        let value = filter.value(&self.key);
        let mut options = Vec::new();
        if !self.multiple {
            options.push(
                HtmlOption::new()
                    .value("")
                    .child(Html::text(&self.placeholder.get(filter.ctx())))
                    .to_html(),
            );
        }
        for option in &self.options {
            let mut element = HtmlOption::new().value(&option.value);
            if contains_option(value, &option.value) {
                element = element.selected();
            }
            options.push(
                element
                    .child(Html::text(&option.label.get(filter.ctx())))
                    .to_html(),
            );
        }
        HtmlSelect::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::SELECT.default_classes())
            .aria("label", self.label(filter.ctx()))
            .data("livecell-model", filter.target(&self.key))
            .data("livecell-events", "change")
            .data("livecell-debounce", "0")
            .children(options)
            .to_html()
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!("{}: {summary}", self.label(filter.ctx())))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let labels = self.labels(filter);
        (!labels.is_empty()).then(|| labels.join(", "))
    }
}

impl SelectFilter {
    /// 多选收成与单选同高的触发器，点开是一列勾选框。
    /// 原生 `<select multiple>` 渲染成多行列表框，会把同一行的筛选控件撑成不同高度。
    fn checklist(&self, filter: &PreparedFilter<'_>) -> Html {
        let ctx = filter.ctx();
        let value = filter.value(&self.key);
        let label = TableFilter::label(self, ctx);
        let target = filter.target(&self.key);
        let items = self.options.iter().map(|option| {
            let mut input = HtmlInput::new()
                .class(ElementKind::CHECKBOX.default_classes())
                .r#type("checkbox")
                .value(&option.value)
                .data("livecell-model", &target)
                .data("livecell-events", "change")
                .data("livecell-debounce", "0")
                .data("livecell-value", "array");
            if contains_option(value, &option.value) {
                input = input.checked();
            }
            HtmlLabel::new()
                .class(CHECKLIST_OPTION.default_classes())
                .child(input)
                .child(Html::text(&option.label.get(ctx)))
                .to_html()
        });
        let summary = self
            .summary(filter)
            .unwrap_or_else(|| self.placeholder.get(ctx));
        let dropdown = crate::sdui::overlay::DROPDOWN_TRANSITION
            .into_iter()
            .fold(HtmlDiv::new(), |panel, (name, value)| {
                panel.attr(name, value)
            })
            .class("kxed-select-dropdown")
            .role("group")
            .aria("label", &label)
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .children(items);
        HtmlDiv::new()
            .class("kxed-picker-root")
            .data("livecell-field", "")
            .attr("x-data", "kxedPicker()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr("x-on:click.outside", "open=false")
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .class(ElementKind::INPUT.default_classes())
                    .class("kxed-select-trigger")
                    .aria("label", &label)
                    .aria("expanded", "false")
                    .attr("x-bind:aria-expanded", "open")
                    .attr("x-on:click", "open = !open")
                    .child(Html::text(&summary)),
            )
            .child(dropdown)
            .to_html()
            .style(crate::sdui::style!(file: "assets/pickers.css"))
            .style(crate::sdui::style!(file: "assets/select-dropdown.css"))
    }
}
