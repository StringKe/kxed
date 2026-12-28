//! 详情页主题编排（`view_content`）：允许在标准 `ViewPage` 的同一主题页签内按声明顺序混排
//! 主详情正文、普通 `Schema` 摘要与多张已登记的 `EmbeddedRelation` 列表，各自保持独立分页、筛选、报错、重试与 URL 同步。

mod live;
mod query;
mod render;
mod state;

pub(crate) use live::merge_schema_state;
pub use query::{parse_view_tab_query, with_view_tab_query};
pub(crate) use state::ViewContentState;

use crate::sdui::{Schema, Text};
use std::collections::BTreeSet;

/// 详情页 URL 上表示当前激活主题页签的查询参数键名（`?tab=<slug>`）。
pub const VIEW_TAB_QUERY_KEY: &str = "tab";
/// 页内事件切换详情页主题页签的动作名，参数为 `[slug]`。
pub const ACTION_SELECT_VIEW_TAB: &str = "$resource.view_tab.select";
/// 兄弟子表更新地址栏后向同页其他已挂载子表同步查询串的内部动作名。
pub(crate) const ACTION_SYNC_EMBEDDED_QUERY: &str = "$resource.relation.sync_query";

/// 单个主题页签内的有序内容块。
pub enum ViewBlock {
    /// 渲染资源标准详情正文（`R::detail(record)` + `record_trail`）。
    Detail,
    /// 渲染一段普通 `Schema` 内容（摘要卡片、指标或只读说明）。
    Schema(Schema),
    /// 渲染已登记在 `embedded_relations()` 中对应稳定 `slug` 的关联子表。
    Relation(String),
}

/// 详情页单个主题页签定义。
pub struct ViewTab {
    pub(crate) slug: String,
    pub(crate) label: Text,
    pub(crate) blocks: Vec<ViewBlock>,
}

impl ViewTab {
    /// 创建带稳定 `slug` 与展示文案的主题页签。
    pub fn new(slug: impl Into<String>, label: impl Into<Text>) -> Self {
        let slug = slug.into();
        assert!(
            !slug.is_empty()
                && slug
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "view_content tab slug must be a nonempty identifier"
        );
        Self {
            slug,
            label: label.into(),
            blocks: Vec::new(),
        }
    }

    /// 在当前位置插入标准详情正文。
    pub fn detail(mut self) -> Self {
        self.blocks.push(ViewBlock::Detail);
        self
    }

    /// 在当前位置插入普通 `Schema` 摘要块。
    pub fn schema(mut self, schema: Schema) -> Self {
        self.blocks.push(ViewBlock::Schema(schema));
        self
    }

    /// 在当前位置引用一张已登记在 `embedded_relations()` 的关联子表。
    pub fn relation(mut self, slug: impl Into<String>) -> Self {
        let slug = slug.into();
        assert!(
            !slug.is_empty()
                && slug
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "view_content relation slug must be a nonempty identifier"
        );
        self.blocks.push(ViewBlock::Relation(slug));
        self
    }

    pub fn slug(&self) -> &str {
        &self.slug
    }

    pub fn label(&self) -> &Text {
        &self.label
    }

    pub fn blocks(&self) -> &[ViewBlock] {
        &self.blocks
    }
}

/// 详情页显式主题编排：由多个有序 [`ViewTab`] 组成，启用后替代默认「正文 + 底部关联区」双段结构。
#[derive(Default)]
pub struct ViewContent {
    tabs: Vec<ViewTab>,
}

/// `view_content` 与 `embedded_relations` 登记关系的核对结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewContentValidation {
    /// `view_content` 引用了但 `embedded_relations` 中未登记的 slug。
    pub missing: Vec<String>,
    /// `view_content` 中重复引用的关系 slug。
    pub duplicate: Vec<String>,
    /// 已在 `embedded_relations` 登记但未在 `view_content` 中安置的 slug。
    pub unplaced: Vec<String>,
}

impl ViewContentValidation {
    pub fn is_clean(&self) -> bool {
        self.missing.is_empty() && self.duplicate.is_empty() && self.unplaced.is_empty()
    }
}

impl ViewContent {
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加一个主题页签；同名 `slug` 会触发断言失败。
    pub fn tab(mut self, tab: ViewTab) -> Self {
        assert!(
            !self.tabs.iter().any(|existing| existing.slug == tab.slug),
            "duplicate view_content tab slug `{}`",
            tab.slug
        );
        self.tabs.push(tab);
        self
    }

    pub fn tabs(&self) -> &[ViewTab] {
        &self.tabs
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// 核对编排中引用的关系 slug 与已登记 `embedded_relations` 是否完整匹配。
    pub fn validate_relations(&self, registered: &[&str]) -> ViewContentValidation {
        let reg_set: BTreeSet<&str> = registered.iter().copied().collect();
        let mut seen = BTreeSet::new();
        let mut missing = Vec::new();
        let mut duplicate = Vec::new();
        for tab in &self.tabs {
            for block in &tab.blocks {
                if let ViewBlock::Relation(slug) = block {
                    if !reg_set.contains(slug.as_str()) {
                        missing.push(slug.clone());
                    }
                    if !seen.insert(slug.as_str()) {
                        duplicate.push(slug.clone());
                    }
                }
            }
        }
        let unplaced = registered
            .iter()
            .copied()
            .filter(|slug| !seen.contains(*slug))
            .map(str::to_owned)
            .collect();
        ViewContentValidation {
            missing,
            duplicate,
            unplaced,
        }
    }
}
