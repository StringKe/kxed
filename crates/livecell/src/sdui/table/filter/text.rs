//! 文本筛选器：支持精确、前缀与包含三种匹配方式，底层复用 `TextInput`。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::TextInput;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Schema};
use crate::sdui::RenderSink;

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
            tier: FilterTier::Basic,
        }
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

    fn control(&self, filter: &PreparedFilter<'_>, sink: &mut RenderSink<'_>) {
        let key = self.wire_key();
        let ctx = filter.ctx();
        let mut input = TextInput::make(filter.field_name(&key))
            .label(TableFilter::label(self, ctx))
            .hidden_label()
            .value(filter.text(&key));
        if let Some(placeholder) = &self.placeholder {
            input = input.placeholder(placeholder.clone());
        }
        if self.trim {
            input = input.trim();
        }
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
