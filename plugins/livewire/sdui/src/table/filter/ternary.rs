//! 三态筛选器：真 / 假 / 全部。控件回传 `true` 与 `false` 两个字符串，
//! `TableState::defaults` 里给这一维一个布尔默认值就会回解成真正的 JSON 布尔。

use super::{PreparedFilter, TableFilter};
use crate::schema::{Closure, ClosureCtx, ElementKind, IntoClosure};
use crate::{Html, HtmlOption, HtmlSelect, ToHtml};
use serde_json::Value;

pub struct TernaryFilter {
    key: String,
    label: Option<Closure<String>>,
    truthy: Closure<String>,
    falsy: Closure<String>,
    all: Closure<String>,
}

impl TernaryFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            truthy: Closure::value("Yes".to_string()),
            falsy: Closure::value("No".to_string()),
            all: Closure::value("All".to_string()),
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn labels(
        mut self,
        truthy: impl IntoClosure<String>,
        falsy: impl IntoClosure<String>,
    ) -> Self {
        self.truthy = truthy.into_closure();
        self.falsy = falsy.into_closure();
        self
    }

    /// 「全部」那一项的文字，选中它等于清掉这一维。
    pub fn all_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.all = label.into_closure();
        self
    }

    /// 把筛选值读成三态。布尔与 `true`/`1`/`on`/`yes` 这类字符串都认，
    /// `RecordSource` 因此不必关心这一维是从 URL 还是从控件来的。
    pub fn state(value: Option<&Value>) -> Option<bool> {
        match value? {
            Value::Bool(flag) => Some(*flag),
            Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "on" | "yes" => Some(true),
                "false" | "0" | "off" | "no" => Some(false),
                _ => None,
            },
            Value::Number(number) => number.as_f64().map(|number| number != 0.0),
            _ => None,
        }
    }

    fn option(&self, current: Option<bool>, flag: bool, label: &str) -> Html {
        let mut element = HtmlOption::new().value(if flag { "true" } else { "false" });
        if current == Some(flag) {
            element = element.selected();
        }
        element.child(Html::text(label)).to_html()
    }
}

impl TableFilter for TernaryFilter {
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
        let current = Self::state(filter.value(&self.key));
        let all = HtmlOption::new()
            .value("")
            .child(Html::text(&self.all.get(filter.ctx())))
            .to_html();
        HtmlSelect::new()
            .class(ElementKind::INPUT.default_classes())
            .class(ElementKind::SELECT.default_classes())
            .aria("label", self.label(filter.ctx()))
            .data("livewire-model", filter.target(&self.key))
            .data("livewire-events", "change")
            .data("livewire-debounce", "0")
            .child(all)
            .child(self.option(current, true, &self.truthy.get(filter.ctx())))
            .child(self.option(current, false, &self.falsy.get(filter.ctx())))
            .to_html()
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let state = Self::state(filter.value(&self.key))?;
        let text = if state {
            self.truthy.get(filter.ctx())
        } else {
            self.falsy.get(filter.ctx())
        };
        Some(format!("{}: {text}", self.label(filter.ctx())))
    }
}
