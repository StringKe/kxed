//! 批量多行文本筛选器：用于逗号/换行分隔的批量账号、ID、手机号等精准批量查询。
//! 默认标记为 `off_url`：不直接把海量文本编码进 GET URL，改由服务端短句柄 `<表>_fref` 跨翻页、排序与导出传递，避免 414 URI Too Long。

use super::{FilterTier, PreparedFilter, TableFilter};
use crate::sdui::fields::Textarea;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, LiveBinding, Schema};
use crate::sdui::table::query::{parse_batch_items, BatchKey};
use crate::sdui::{MessageArg, RenderSink};

const DEFAULT_BATCH_ROWS: u16 = 3;
const DEFAULT_MAX_ITEMS: usize = 10_000;

pub struct BatchTextFilter {
    key: String,
    label: Option<Closure<String>>,
    placeholder: Option<Closure<String>>,
    rows: u16,
    max_items: usize,
    off_url: bool,
    tier: FilterTier,
}

impl BatchTextFilter {
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: None,
            placeholder: None,
            rows: DEFAULT_BATCH_ROWS,
            max_items: DEFAULT_MAX_ITEMS,
            off_url: true,
            tier: FilterTier::Basic,
        }
    }

    /// 使用共享批量筛选键构造批量文本筛选器，并自动应用键声明的 `max_items` 上限。
    pub fn for_key(key: BatchKey) -> Self {
        Self::make(key.name()).max_items(key.max_items())
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    pub fn placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn rows(mut self, rows: u16) -> Self {
        self.rows = rows.max(1);
        self
    }

    /// 建议的最大项数上限（供展示与校验口径统一，服务端查询时配合 `TableQuery::filter_batch(key, max)` 执行硬校验）。
    pub fn max_items(mut self, max: usize) -> Self {
        self.max_items = max.max(1);
        self
    }

    /// 允许把较短的批量输入直接编码进 URL（超出单键 URL 字节上限时仍自动回退到短句柄 `<表>_fref`）。
    pub fn in_url(mut self) -> Self {
        self.off_url = false;
        self
    }

    pub fn tier(mut self, tier: FilterTier) -> Self {
        self.tier = tier;
        self
    }

    pub fn advanced(self) -> Self {
        self.tier(FilterTier::Advanced)
    }

    pub const fn max_items_limit(&self) -> usize {
        self.max_items
    }
}

impl TableFilter for BatchTextFilter {
    fn keys(&self) -> Vec<String> {
        vec![self.key.clone()]
    }

    fn off_url_keys(&self) -> Vec<String> {
        if self.off_url {
            vec![self.key.clone()]
        } else {
            Vec::new()
        }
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
        let ctx = filter.ctx();
        let own = self.placeholder_hint(ctx);
        let placeholder = filter
            .placeholder(TableFilter::label(self, ctx), own)
            .unwrap_or_else(|| ctx.sdui("sdui-batch-text-placeholder"));
        let mut textarea = Textarea::make(filter.field_name(&self.key))
            .label(TableFilter::label(self, ctx))
            .hidden_label()
            .placeholder(placeholder)
            .rows(self.rows)
            .without_grammarly()
            .value(filter.text(&self.key));
        if !filter.is_drafting() {
            textarea = textarea.live_with(LiveBinding::new().on_change());
        }
        Schema::new().component(textarea).render(ctx, sink);
    }

    fn indicator(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let summary = self.summary(filter)?;
        Some(format!(
            "{}: {summary}",
            TableFilter::label(self, filter.ctx())
        ))
    }

    fn summary(&self, filter: &PreparedFilter<'_>) -> Option<String> {
        let raw = filter.text(&self.key);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let count = match parse_batch_items(trimmed, usize::MAX) {
            Ok(items) => {
                if items.is_empty() {
                    return None;
                }
                if items.len() == 1 {
                    return Some(items[0].clone());
                }
                items.len()
            }
            Err(actual) => actual,
        };
        Some(filter.ctx().sdui_with(
            "sdui-batch-text-summary",
            &[("count", MessageArg::Number(count as f64))],
        ))
    }
}
