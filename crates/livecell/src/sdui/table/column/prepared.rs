//! 一次单元格渲染的已解析态：求值根已换成整条记录，字段路径已按行限定。

use super::action_binding::RowActionBindings;
use super::chrome::{escape_segment, Column, EDIT_SEGMENT};
use crate::sdui::panel::{declare_skeleton, RouteSkeleton};
use crate::sdui::schema::{ClosureCtx, ElementKind};
use crate::sdui::table::inline::inline_button_attrs;
use crate::sdui::table::records::Record;
use crate::sdui::value::cell_text;
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr};
use serde_json::Value;

/// 整行点击行为。URL 优先于动作：能写成地址的行为要保持可分享、可回退、可粘贴。
#[derive(Clone, Debug, Default)]
pub struct RecordLink {
    url: Option<String>,
    action: Option<String>,
    params: Option<String>,
    open_in_new_tab: bool,
    skeleton: Option<RouteSkeleton>,
}

impl RecordLink {
    pub(crate) fn with_skeleton(mut self, skeleton: Option<RouteSkeleton>) -> Self {
        self.skeleton = skeleton;
        self
    }

    /// URL 走与列 `url` 相同的 scheme 白名单，被拒时这一行退回没有整行行为。
    pub fn url(url: &str, open_in_new_tab: bool) -> Self {
        Self {
            url: crate::sdui::url::is_safe_href(url).then(|| url.to_string()),
            action: None,
            params: None,
            open_in_new_tab,
            skeleton: None,
        }
    }

    /// 一次 wire 动作，参数通常是这一行的主键。
    pub fn action(action: impl Into<String>, params: &[Value]) -> Self {
        Self {
            url: None,
            action: Some(action.into()),
            params: serde_json::to_string(params).ok(),
            open_in_new_tab: false,
            skeleton: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.url.is_none() && self.action.is_none()
    }

    pub fn wrap(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        if let Some(url) = &self.url {
            let attrs = AttrBag::new().class(ElementKind::LINK.default_classes());
            let attrs = if self.open_in_new_tab {
                attrs
                    .attr("href", url)
                    .attr("target", "_blank")
                    .attr("rel", "noopener noreferrer")
            } else {
                declare_skeleton(attrs, self.skeleton)
                    .data("livecell-navigate", "")
                    .attr("href", url)
            };
            let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
            sink.render(crate::view! {
                <a ..&attrs>{&body}</a>
            });
            return;
        }
        let Some(action) = &self.action else {
            content.render_to(sink);
            return;
        };
        let attrs = inline_button_attrs()
            .data("livecell-click", action)
            .data("livecell-params", self.params.clone().unwrap_or_default());
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
        sink.render(crate::view! {
            <button ..&attrs>{&body}</button>
        });
    }
}

/// 一次单元格渲染的已解析态。`new` 保持四参数签名，整行点击行为用 `with_record_link` 追加，自定义列的 `cell` 实现因此不需要改动。
pub struct PreparedColumn<'a> {
    column: &'a Column,
    ctx: ClosureCtx<'a>,
    record: &'a Record,
    field_root: &'a str,
    record_link: Option<&'a RecordLink>,
    filter_url: Option<String>,
    row_editable: bool,
    row_action_bindings: Option<&'a dyn RowActionBindings>,
    row_title: Option<&'a str>,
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
            row_action_bindings: None,
            row_title: None,
        }
    }

    /// 行标题（标题列的文本），行内控件的可访问名靠它区分是哪一行。
    pub const fn with_row_title(mut self, title: Option<&'a str>) -> Self {
        self.row_title = title;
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
        if let Some(url) = &self.column.url {
            let url = url.get(&self.ctx);
            if !url.is_empty() && crate::sdui::url::is_safe_href(&url) {
                let attrs = AttrBag::new().class(ElementKind::LINK.default_classes());
                let attrs = if self.column.open_in_new_tab {
                    attrs
                        .attr("href", url)
                        .attr("target", "_blank")
                        .attr("rel", "noopener noreferrer")
                } else {
                    declare_skeleton(attrs, self.column.skeleton)
                        .data("livecell-navigate", "")
                        .attr("href", url)
                };
                let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
                sink.render(crate::view! {
                    <a ..&attrs>{&body}</a>
                });
                return;
            }
        }
        if let Some(href) = &self.filter_url {
            if !href.is_empty() && crate::sdui::url::is_safe_href(href) {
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

    pub(super) fn has_filter_url(&self) -> bool {
        self.filter_url.is_some()
    }

    pub(super) fn has_active_record_link(&self) -> bool {
        self.record_link
            .is_some_and(|link| self.column.record_link && !link.is_empty())
    }

    fn record_linked(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        match self.record_link {
            Some(link) if self.column.record_link => link.wrap(content, sink),
            _ => content.render_to(sink),
        }
    }
}
