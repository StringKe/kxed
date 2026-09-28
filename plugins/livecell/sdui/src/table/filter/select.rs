//! 下拉筛选器：单选或多选。选项值一律按字符串比对，回解成什么 JSON 形状由
//! `TableState::defaults` 里这一维的默认值决定。

use super::{contains_option, PreparedFilter, TableFilter};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlOption, HtmlSelect, ToHtml};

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
            placeholder: Closure::value("All".to_string()),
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
        let mut control = HtmlSelect::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::SELECT.default_classes())
            .aria("label", self.label(filter.ctx()))
            .data("livecell-model", filter.target(&self.key))
            .data("livecell-events", "change")
            .data("livecell-debounce", "0")
            .children(options);
        if self.multiple {
            control = control.multiple().data("livecell-value", "array");
        }
        control.to_html()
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
