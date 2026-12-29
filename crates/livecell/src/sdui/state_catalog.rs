//! 状态字典：一次声明状态码、展示文案与语义色，统一生成独立徽标、表格药丸列、详情状态条目、下拉筛选器与表单选项。

use crate::sdui::display::Badge;
use crate::sdui::fields::SelectOption;
use crate::sdui::infolist::TextEntry;
use crate::sdui::schema::{Color, IntoClosure};
use crate::sdui::table::{BadgeColumn, FilterOption, SelectFilter};

/// 单条状态定义，绑定持久化状态码、展示文案与语义色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateSpec {
    code: &'static str,
    label: &'static str,
    color: Color,
}

impl StateSpec {
    /// 声明一条状态定义：`code` 为状态码，`label` 为展示文案，`color` 为语义色。
    pub const fn new(code: &'static str, label: &'static str, color: Color) -> Self {
        Self { code, label, color }
    }

    /// 状态码。
    pub const fn code(self) -> &'static str {
        self.code
    }

    /// 展示文案。
    pub const fn label(self) -> &'static str {
        self.label
    }

    /// 语义色。
    pub const fn color(self) -> Color {
        self.color
    }
}

impl From<(&'static str, &'static str, Color)> for StateSpec {
    fn from((code, label, color): (&'static str, &'static str, Color)) -> Self {
        Self::new(code, label, color)
    }
}

/// 静态状态字典，可在 `const` 上下文中声明并复用到列表、详情、筛选器与表单下拉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateCatalog {
    specs: &'static [StateSpec],
    fallback_color: Color,
}

impl StateCatalog {
    /// 用静态状态列表构造状态字典，未知状态码默认回退到 `Color::Gray`。
    pub const fn new(specs: &'static [StateSpec]) -> Self {
        Self {
            specs,
            fallback_color: Color::Gray,
        }
    }

    /// 指定未知状态码回退使用的语义色。
    pub const fn with_fallback_color(mut self, color: Color) -> Self {
        self.fallback_color = color;
        self
    }

    /// 返回字典中的全部状态定义。
    pub const fn specs(&self) -> &'static [StateSpec] {
        self.specs
    }

    /// 按状态码查找状态定义；重复状态码以最后一条为准，与 `BadgeColumn`/`TextEntry` 的覆盖语义保持一致。
    pub fn find(&self, code: &str) -> Option<StateSpec> {
        self.specs
            .iter()
            .rev()
            .find(|spec| spec.code == code)
            .copied()
    }

    /// 返回状态码对应的展示文案；未知状态码回退返回原 `code`。
    pub fn label<'a>(&self, code: &'a str) -> &'a str {
        match self.find(code) {
            Some(spec) => spec.label,
            None => code,
        }
    }

    /// 返回状态码对应的语义色；未知状态码回退返回默认语义色（`Color::Gray`）。
    pub fn color(&self, code: &str) -> Color {
        self.find(code)
            .map_or(self.fallback_color, StateSpec::color)
    }

    /// 生成独立展示型 `Badge`，自动带入状态文案与语义色。
    pub fn badge(&self, code: &str) -> Badge {
        Badge::make(self.label(code).to_owned()).color(self.color(code))
    }

    /// 生成预填充全部状态映射的表格 `BadgeColumn`。
    pub fn badge_column(
        &self,
        field: impl Into<String>,
        label: impl IntoClosure<String>,
    ) -> BadgeColumn {
        BadgeColumn::make(field).label(label).states(
            self.specs
                .iter()
                .map(|spec| (spec.code, spec.label, spec.color)),
        )
    }

    /// 生成预填充全部状态映射的详情 `TextEntry`，命中状态码时渲染为语义色药丸。
    pub fn badge_entry(
        &self,
        field: impl Into<String>,
        label: impl IntoClosure<String>,
    ) -> TextEntry {
        TextEntry::make(field).label(label).states(
            self.specs
                .iter()
                .map(|spec| (spec.code, spec.label, spec.color)),
        )
    }

    /// 生成预填充全部状态选项的表格 `SelectFilter`。
    pub fn select_filter(
        &self,
        field: impl Into<String>,
        label: impl IntoClosure<String>,
    ) -> SelectFilter {
        SelectFilter::make(field)
            .label(label)
            .options(self.filter_options())
    }

    /// 生成供 `SelectFilter` 使用的筛选选项列表，顺序与字典声明一致。
    pub fn filter_options(&self) -> Vec<FilterOption> {
        self.specs
            .iter()
            .map(|spec| FilterOption::new(spec.code, spec.label))
            .collect()
    }

    /// 生成供 `Select` 字段使用的下拉选项列表，每项自动附带状态语义色圆点。
    pub fn select_options(&self) -> Vec<SelectOption> {
        self.specs
            .iter()
            .map(|spec| SelectOption::new(spec.code, spec.label).dot(spec.color))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::fields::Select;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::{ClosureCtx, Schema};
    use crate::sdui::table::{MemoryRecords, Table, TableState};
    use serde_json::json;
    use std::sync::Arc;

    const ORDER_STATES: StateCatalog = StateCatalog::new(&[
        StateSpec::new("pending", "待支付", Color::Warning),
        StateSpec::new("paid", "已支付", Color::Success),
        StateSpec::new("cancelled", "已取消", Color::Danger),
    ]);

    #[test]
    fn lookup_hits_and_falls_back_on_unknown_code() {
        assert_eq!(ORDER_STATES.label("pending"), "待支付");
        assert_eq!(ORDER_STATES.label("paid"), "已支付");
        assert_eq!(ORDER_STATES.label("cancelled"), "已取消");
        assert_eq!(ORDER_STATES.label("unknown_code"), "unknown_code");

        assert_eq!(ORDER_STATES.color("pending"), Color::Warning);
        assert_eq!(ORDER_STATES.color("paid"), Color::Success);
        assert_eq!(ORDER_STATES.color("cancelled"), Color::Danger);
        assert_eq!(ORDER_STATES.color("unknown_code"), Color::Gray);

        let custom = ORDER_STATES.with_fallback_color(Color::Info);
        assert_eq!(custom.color("unknown_code"), Color::Info);
    }

    #[test]
    fn spec_accessors_and_tuple_conversion() {
        let spec: StateSpec = ("active", "启用", Color::Success).into();
        assert_eq!(spec.code(), "active");
        assert_eq!(spec.label(), "启用");
        assert_eq!(spec.color(), Color::Success);
        assert_eq!(ORDER_STATES.specs().len(), 3);
    }

    #[test]
    fn badge_renders_known_and_unknown_states() {
        let known_html = ORDER_STATES.badge("paid").render_to_string();
        assert!(known_html.contains("已支付"), "{known_html}");
        assert!(known_html.contains("kxed-color-success"), "{known_html}");

        let unknown_html = ORDER_STATES.badge("refunding").render_to_string();
        assert!(unknown_html.contains("refunding"), "{unknown_html}");
        assert!(unknown_html.contains("kxed-color-gray"), "{unknown_html}");
    }

    #[tokio::test]
    async fn badge_column_renders_label_and_states_in_table() {
        let records = vec![
            json!({"id": 1, "status": "paid"}),
            json!({"id": 2, "status": "pending"}),
            json!({"id": 3, "status": "archived"}),
        ];
        let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(records)));
        state.load().await;

        let html = Table::make(&state)
            .column(ORDER_STATES.badge_column("status", "订单状态"))
            .render_to_string();

        assert!(html.contains("订单状态"), "{html}");
        assert!(html.contains("已支付"), "{html}");
        assert!(html.contains("kxed-color-success"), "{html}");
        assert!(html.contains("待支付"), "{html}");
        assert!(html.contains("kxed-color-warning"), "{html}");
        assert!(html.contains("archived"), "{html}");
    }

    #[test]
    fn badge_entry_renders_infolist_label_and_state() {
        let html = Infolist::make(json!({"status": "cancelled"}))
            .entry(ORDER_STATES.badge_entry("status", "当前状态"))
            .render_to_string();

        assert!(html.contains("当前状态"), "{html}");
        assert!(html.contains("已取消"), "{html}");
        assert!(html.contains("kxed-color-danger"), "{html}");

        let unknown_html = Infolist::make(json!({"status": "custom_raw"}))
            .entry(ORDER_STATES.badge_entry("status", "当前状态"))
            .render_to_string();

        assert!(unknown_html.contains("custom_raw"), "{unknown_html}");
    }

    #[tokio::test]
    async fn select_filter_renders_label_and_all_options() {
        let mut state = TableState::new("orders", Arc::new(MemoryRecords::new(vec![])));
        state.load().await;

        let html = Table::make(&state)
            .filter(ORDER_STATES.select_filter("status", "状态筛选"))
            .render_to_string();

        assert!(html.contains("状态筛选"), "{html}");
        for (code, label) in [
            ("pending", "待支付"),
            ("paid", "已支付"),
            ("cancelled", "已取消"),
        ] {
            assert!(html.contains(code), "missing code {code}: {html}");
            assert!(html.contains(label), "missing label {label}: {html}");
        }
    }

    #[test]
    fn select_options_preserve_order_labels_and_color_dots() {
        let options = ORDER_STATES.select_options();
        assert_eq!(options.len(), 3);

        let ctx = ClosureCtx::empty();
        let resolved: Vec<(String, String)> = options
            .iter()
            .map(|opt| (opt.value.get(&ctx), opt.label.get(&ctx)))
            .collect();
        assert_eq!(
            resolved,
            vec![
                ("pending".to_owned(), "待支付".to_owned()),
                ("paid".to_owned(), "已支付".to_owned()),
                ("cancelled".to_owned(), "已取消".to_owned()),
            ]
        );

        let html = Schema::new()
            .component(Select::make("status").label("状态").options(options))
            .render_to_string(&ctx);
        assert!(html.contains("待支付"), "{html}");
        assert!(html.contains("已支付"), "{html}");
        assert!(html.contains("已取消"), "{html}");
        assert!(html.contains("kxed-color-warning"), "{html}");
        assert!(html.contains("kxed-color-success"), "{html}");
        assert!(html.contains("kxed-color-danger"), "{html}");
    }

    #[test]
    fn duplicate_code_uses_last_spec() {
        const DUP: StateCatalog = StateCatalog::new(&[
            StateSpec::new("open", "旧文案", Color::Gray),
            StateSpec::new("open", "新文案", Color::Success),
        ]);
        assert_eq!(DUP.label("open"), "新文案");
        assert_eq!(DUP.color("open"), Color::Success);
    }
}
