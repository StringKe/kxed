//! 空态与分页构造项。空态可以只有一句话，也可以是图标、标题、说明加一组动作。

use super::Table;
use crate::sdui::schema::{Closure, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::table::query::PaginationMode;
use crate::sdui::PreEscaped;
use std::sync::LazyLock;

pub(crate) struct TableEmpty {
    pub message: Closure<String>,
    pub heading: Option<Closure<String>>,
    pub description: Option<Closure<String>>,
    pub icon: Option<Closure<PreEscaped<String>>>,
    pub actions: Option<SchemaSource>,
    pub forbidden_actions: Option<SchemaSource>,
}

impl TableEmpty {
    pub(super) fn new() -> Self {
        static NO_RECORDS: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-no-records"));
        Self {
            message: NO_RECORDS.clone(),
            heading: None,
            description: None,
            icon: None,
            actions: None,
            forbidden_actions: None,
        }
    }
}

pub(crate) struct TablePagination {
    pub previous_label: Closure<String>,
    pub next_label: Closure<String>,
    pub label: Closure<String>,
    pub mode: PaginationMode,
}

impl TablePagination {
    pub(super) fn new() -> Self {
        static PREVIOUS: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-previous"));
        static NEXT: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-next"));
        static PAGINATION: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-pagination"));
        Self {
            previous_label: PREVIOUS.clone(),
            next_label: NEXT.clone(),
            label: PAGINATION.clone(),
            mode: PaginationMode::Standard,
        }
    }
}

impl Table {
    pub fn empty_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.empty.message = message.into_closure();
        self
    }

    /// 空态标题。设置任意一项富空态之后，单句 `empty_message` 不单独显示。
    pub fn empty_heading(mut self, heading: impl IntoClosure<String>) -> Self {
        self.empty.heading = Some(heading.into_closure());
        self
    }

    pub fn empty_description(mut self, description: impl IntoClosure<String>) -> Self {
        self.empty.description = Some(description.into_closure());
        self
    }

    /// 空态图标，接受内置 `Icon` 或自定义 `PreEscaped<String>`。
    pub fn empty_icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
        self.empty.icon = Some(icon.into_closure());
        self
    }

    /// 空态里的动作按钮，直接复用 `Action` 与 `Button`。
    pub fn empty_actions(mut self, schema: impl IntoSchema) -> Self {
        self.empty.actions = Some(schema.into_schema());
        self
    }

    /// 无权限状态里的出路，通常是回到允许访问的上一级；与空态动作分开，无权时不出现新建入口。
    pub fn forbidden_actions(mut self, schema: impl IntoSchema) -> Self {
        self.empty.forbidden_actions = Some(schema.into_schema());
        self
    }

    pub fn pagination_labels(
        mut self,
        previous: impl IntoClosure<String>,
        next: impl IntoClosure<String>,
    ) -> Self {
        self.pagination.previous_label = previous.into_closure();
        self.pagination.next_label = next.into_closure();
        self
    }

    pub fn pagination_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.pagination.label = label.into_closure();
        self
    }

    /// 分页渲染模式：`Simple` 只渲染上一页与下一页，不显示总数与页码窗口。
    pub fn pagination_mode(mut self, mode: PaginationMode) -> Self {
        self.pagination.mode = mode;
        self
    }

    pub fn simple_pagination(self) -> Self {
        self.pagination_mode(PaginationMode::Simple)
    }
}
