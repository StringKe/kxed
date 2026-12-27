//! 一次单元格渲染的已解析态：求值根已换成整条记录，字段路径已按行限定。

use super::action_binding::RowActionBindings;
use super::chrome::{Column, EDIT_SEGMENT, escape_segment};
use super::record_link::RecordLink;
use crate::sdui::display::{empty_text, render_empty};
use crate::sdui::i18n::MessageArg;
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::records::Record;
use crate::sdui::value::cell_text;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr};
use serde_json::Value;

/// 一次单元格渲染的已解析态。`new` 保持四参数签名，整行点击行为用 `with_record_link` 追加，自定义列的 `cell` 实现因此不需要改动。
pub struct PreparedColumn<'a> {
    column: &'a Column,
    ctx: ClosureCtx<'a>,
    record: &'a Record,
    field_root: &'a str,
    record_link: Option<&'a RecordLink>,
    filter_url: Option<String>,
    row_editable: bool,
    selection_locked: bool,
    row_action_bindings: Option<&'a dyn RowActionBindings>,
    row_title: Option<&'a str>,
    title: bool,
}

impl<'a> PreparedColumn<'a> {
    /// `field_root` 是本表在 field store 里的命名空间，例如 `$table.users`。
    pub const fn new(
        column: &'a Column,
        ctx: ClosureCtx<'a>,
        record: &'a Record,
        field_root: &'a str,
    ) -> Self {
        Self {
            column,
            ctx,
            record,
            field_root,
            record_link: None,
            filter_url: None,
            row_editable: true,
            selection_locked: false,
            row_action_bindings: None,
            row_title: None,
            title: false,
        }
    }

    /// 行标题（标题列的文本），行内控件的可访问名靠它区分是哪一行。
    pub const fn with_row_title(mut self, title: Option<&'a str>) -> Self {
        self.row_title = title;
        self
    }

    /// 标记本格是标题列，空值时列自己的 `url` 才会保留。
    pub(crate) const fn with_title(mut self, title: bool) -> Self {
        self.title = title;
        self
    }

    /// 行内控件的可访问名：`列名: 行标题`，没有行标题时只有列名。
    pub fn control_label(&self) -> String {
        let header = self.column.header_label(&self.ctx);
        match self.row_title.filter(|title| !title.is_empty()) {
            Some(title) => format!("{header}: {title}"),
            None => header,
        }
    }

    pub const fn with_record_link(mut self, link: &'a RecordLink) -> Self {
        self.record_link = Some(link);
        self
    }

    pub(crate) fn with_filter_url(mut self, url: Option<String>) -> Self {
        self.filter_url = url;
        self
    }

    pub const fn with_row_editable(mut self, editable: bool) -> Self {
        self.row_editable = editable;
        self
    }

    pub const fn is_row_editable(&self) -> bool {
        self.row_editable
    }

    pub(crate) const fn with_selection_locked(mut self, locked: bool) -> Self {
        self.selection_locked = locked;
        self
    }

    /// 表格有选中行：单行写入的控件渲染成禁用，单行操作不与批量范围混在一起。只管呈现，`Table::edit` 的复核不看它。
    pub(crate) const fn is_selection_locked(&self) -> bool {
        self.selection_locked
    }

    pub const fn with_row_action_bindings(mut self, bindings: &'a dyn RowActionBindings) -> Self {
        self.row_action_bindings = Some(bindings);
        self
    }

    pub fn row_action_bindings(&self) -> Option<&'a dyn RowActionBindings> {
        self.row_action_bindings
    }

    pub const fn ctx(&self) -> &ClosureCtx<'a> {
        &self.ctx
    }

    pub const fn column(&self) -> &'a Column {
        self.column
    }

    pub const fn record(&self) -> &'a Record {
        self.record
    }

    pub fn key(&self) -> &'a str {
        self.record.key()
    }

    /// 本列在这一行的取值。路径求值以记录为根，`team.name` 直接下钻。
    pub fn value(&self) -> Option<&'a Value> {
        self.ctx.get(&self.column.name)
    }

    /// 取值的文本化结果，可能为空串。
    pub fn state(&self) -> String {
        cell_text(self.value())
    }

    /// 底层记录字段为真实 JSON 布尔值时返回 `Some(flag)`，普通字符串与数字返回 `None`。
    pub fn raw_bool(&self) -> Option<bool> {
        match self.value() {
            Some(Value::Bool(flag)) => Some(*flag),
            _ => None,
        }
    }

    /// 本列取值的数值化结果。字符串按十进制解析，布尔算 1 与 0，非有限数一律视为缺席，进度条与星级因此不会把 NaN 写进 aria 值属性。
    pub fn number(&self) -> Option<f64> {
        match self.value()? {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().parse::<f64>().ok(),
            Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
            _ => None,
        }
        .filter(|number| number.is_finite())
    }

    /// 展示用文本：取值为空时回落到列的 placeholder。
    pub fn text(&self) -> String {
        let state = self.state();
        if state.is_empty() {
            self.column.placeholder.get(&self.ctx)
        } else {
            state
        }
    }

    /// 本行本列的编辑路径。
    pub fn field_path(&self) -> String {
        format!(
            "{}.{}.{}:{}",
            self.field_root,
            EDIT_SEGMENT,
            escape_segment(&self.column.name),
            escape_segment(self.key())
        )
    }

    /// 编辑控件的 wire target，一条更新既写进 store 又送到组件 event。
    pub fn field_target(&self) -> String {
        format!("field:{}", self.field_path())
    }

    /// 可编辑单元格的控件属性。单元格里没有可见 label，列名因此写成 `aria-label`。
    pub fn control(
        &self,
        kind: ElementKind,
        events: &str,
        debounce: std::time::Duration,
    ) -> AttrBag {
        let mut attributes = AttrBag::new();
        if kind.has_input_base() {
            attributes = attributes.class(ElementKind::INPUT.default_classes());
        }
        attributes
            .class(kind.default_classes())
            .aria("label", self.control_label())
            .data("livecell-model", self.field_target())
            .data("livecell-events", events.to_string())
            .data("livecell-debounce", debounce.as_millis().to_string())
    }

    /// 按列的 `url` 把内容包成链接，没有列 URL 时依次尝试快捷筛选链接、单元格动作与整行点击行为。href 与 Redirect 走同一道 scheme 白名单，被拒的 URL 不渲染链接而是原样交回内容。
    pub fn linked(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        if let Some(link) = self.column_link() {
            link.wrap(content, sink);
            return;
        }
        if let Some(href) = &self.filter_url
            && !href.is_empty()
            && crate::sdui::url::is_safe_href(href)
        {
            let attrs = AttrBag::new()
                .class(ElementKind::LINK.default_classes())
                .class("kxed-table-filter-link")
                // 快捷筛选在筛选栏里另有键盘入口，不占每行的 Tab 停靠点。
                .attr("tabindex", "-1")
                .data("livecell-navigate", "")
                .attr("href", href);
            let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
            sink.render(crate::view! {
                <a ..&attrs>{&body}</a>
            });
            return;
        }
        if let Some(action) = &self.column.cell_action {
            let action = action.get(&self.ctx);
            if !action.is_empty() {
                let params = match &self.column.cell_action_arguments {
                    Some(arguments) => arguments.get(&self.ctx),
                    None => vec![Value::from(self.key())],
                };
                let encoded = serde_json::to_string(&params).unwrap_or_else(|_| "[]".to_string());
                let attrs = inline_button_attrs()
                    .data("livecell-click", action)
                    .data("livecell-params", encoded);
                let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
                sink.render(crate::view! {
                    <button ..&attrs>{&body}</button>
                });
                return;
            }
        }
        self.record_linked(content, sink);
    }

    /// 列自己的 `url` 在这一行的链接，地址为空或被拒时没有。
    fn column_link(&self) -> Option<RecordLink> {
        let url = self.column.url.as_ref()?.get(&self.ctx);
        let link = RecordLink::url(&url, self.column.open_in_new_tab);
        (!url.is_empty() && !link.is_empty())
            .then(|| link.with_skeleton(self.column.skeleton.clone()))
    }

    /// 标题列取值为空时要保留的入口，与有取值时同序：先列自己的 `url`，再整行点击行为。
    fn title_link(&self) -> Option<RecordLink> {
        self.title
            .then(|| self.column_link())
            .flatten()
            .or_else(|| {
                self.record_link
                    .filter(|_| self.has_active_record_link())
                    .cloned()
            })
    }

    pub(super) fn has_title_link(&self) -> bool {
        self.title_link().is_some()
    }

    pub(super) fn has_filter_url(&self) -> bool {
        self.filter_url.is_some()
    }

    pub(super) fn has_active_record_link(&self) -> bool {
        self.record_link
            .is_some_and(|link| self.column.record_link && !link.is_empty())
    }

    /// 本格是标题列、有链接可用且 `text` 为空时，写出带可访问名的链接并返回 true，地址先取列自己的 `url`，再取整行点击行为。占位文字仍是淡色，读屏读到的是行主键而不是一个符号。
    /// 返回 false 时什么都没写，列照常渲染。自定义列在 `cell` 开头调用它，空值行才点得进去。
    pub fn render_empty_link(&self, text: &str, sink: &mut RenderSink<'_>) -> bool {
        if !text.trim().is_empty() {
            return false;
        }
        let Some(link) = self.title_link() else {
            return false;
        };
        let placeholder = self.column.placeholder.get(&self.ctx);
        // 列把占位设成空串时，没有文字的链接点不到。
        let placeholder = if placeholder.trim().is_empty() {
            empty_text()
        } else {
            placeholder.as_str()
        };
        let name = self.ctx.sdui_with(
            "sdui-table-open-row",
            &[("key", MessageArg::Text(self.key().to_string()))],
        );
        link.wrap_named(
            Some(&name),
            crate::Lazy::new(|s: &mut RenderSink<'_>| render_empty(placeholder, s)),
            sink,
        );
        true
    }

    fn record_linked(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        match self.record_link {
            Some(link) if self.column.record_link => link.wrap(content, sink),
            _ => content.render_to(sink),
        }
    }
}
