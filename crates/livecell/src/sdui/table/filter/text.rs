//! 文本筛选器：支持精确、前缀与包含三种匹配方式，底层复用 `TextInput`。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::RenderSink;
use crate::sdui::fields::TextInput;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Rule, Schema};
use crate::sdui::table::query::FilterKey;

/// 文本筛选器的匹配模式，决定写入 URL 与查询的键后缀。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextFilterMatch {
    #[default]
    Exact,
    Prefix,
    Contains,
}

impl TextFilterMatch {
    const fn suffix(self) -> &'static str {
        match self {
            Self::Exact => "",
            Self::Prefix => "_prefix",
            Self::Contains => "_contains",
        }
    }
}

pub struct TextFilter {
    key: String,
    label: Option<Closure<String>>,
    placeholder: Option<Closure<String>>,
    match_mode: TextFilterMatch,
    trim: bool,
    rules: Vec<Rule>,
    tier: FilterTier,
}

impl TextFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            placeholder: None,
            match_mode: TextFilterMatch::Exact,
            trim: false,
            rules: Vec::new(),
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享类型化筛选键构造文本筛选器，前后端共用同一个键名。
    pub fn for_key(key: FilterKey) -> Self {
        Self::make(key.name())
    }

    /// 给输入框挂一条校验规则，只在浏览器里提示：非法值显示错误文案，筛选值本身仍照常回传。
    /// 服务端 `TableQuery` 的筛选值不走 `Rule`，不会据此拒绝请求，需要拒绝时在 `TableQuery` 消费处自行校验。
    pub fn rule(mut self, rule: Rule) -> Self {
        self.rules.push(rule);
        self
    }

    pub fn rules(mut self, rules: impl IntoIterator<Item = Rule>) -> Self {
        self.rules.extend(rules);
        self
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn match_mode(mut self, mode: TextFilterMatch) -> Self {
        self.match_mode = mode;
        self
    }

    pub fn exact(self) -> Self {
        self.match_mode(TextFilterMatch::Exact)
    }

    pub fn prefix(self) -> Self {
        self.match_mode(TextFilterMatch::Prefix)
    }

    pub fn contains(self) -> Self {
        self.match_mode(TextFilterMatch::Contains)
    }

    pub fn trim(mut self) -> Self {
        self.trim = true;
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    /// 实际写入 URL 与 `TableQuery::filters` 的筛选键。
    pub fn wire_key(&self) -> String {
        let suffix = self.match_mode.suffix();
        if suffix.is_empty() {
            self.key.clone()
        } else {
            format!("{}{suffix}", self.key)
        }
    }
}

impl TableFilter for TextFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.wire_key()]
    }

    fn label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => crate::sdui::schema::field::humanize(&self.key),
        }
    }

    fn tier(&self) -> FilterTier {
        self.tier
    }

    fn placeholder_hint(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.placeholder.as_ref().map(|p| p.get(ctx))
    }

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let key = self.wire_key();
        let ctx = filter.ctx();
        let label = TableFilter::label(self, ctx);
        let own = self.placeholder.as_ref().map(|p| p.get(ctx));
        let placeholder = filter.placeholder(label.clone(), own);
        let mut input = TextInput::make(filter.field_name(&key))
            .label(label)
            .hidden_label()
            .value(filter.text(&key));
        if let Some(placeholder) = placeholder {
            input = input.placeholder(placeholder);
        }
        if self.trim {
            input = input.trim();
        }
        input = input.rules(self.rules.iter().cloned());
        // 面板排布没有提交按钮，非草稿模式在失焦/变更时立即回传。
        if !filter.is_drafting() {
            input = input.live_with(LiveBinding::new().on_change());
        }
        Schema::new().component(input).render(ctx, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!(
            "{}: {summary}",
            TableFilter::label(self, filter.ctx())
        ))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let raw = filter.text(&self.wire_key());
        let text = if self.trim {
            raw.trim().to_owned()
        } else {
            raw
        };
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::table::{MemoryRecords, TableState};
    use std::collections::BTreeMap;

    fn control_html(filter: &TextFilter, drafting: bool) -> String {
        let state = serde_json::json!({});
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
        let mut prepared = PreparedFilter::new(&table_state, ctx, vec![filter.wire_key()]);
        if drafting {
            prepared = prepared.drafting();
        }
        crate::sdui::render_to_string(|sink| filter.control(&prepared, sink))
    }

    #[test]
    fn rules_reach_the_browser_without_a_form_shell() {
        let filter = TextFilter::make("code")
            .rule(Rule::min_length(3))
            .rules([Rule::alpha_num()]);
        for drafting in [false, true] {
            let html = control_html(&filter, drafting);
            assert!(html.contains("data-livecell-rules"), "{html}");
            assert!(html.contains("min_length"), "{html}");
            assert!(html.contains("data-livecell-error-for"), "{html}");
        }
        let plain = control_html(&TextFilter::make("code"), false);
        assert!(!plain.contains("data-livecell-rules"), "{plain}");
    }
}
