//! 一次单元格渲染的已解析态：求值根已换成整条记录，字段路径已按行限定。

use super::chrome::{escape_segment, Column, EDIT_SEGMENT};
use crate::schema::{ClosureCtx, Color, ElementKind, Size, Variant};
use crate::table::records::Record;
use crate::value::cell_text;
use crate::{Html, HtmlA, HtmlAttributes, HtmlButton, ToHtml};
use serde_json::Value;

/// 整行点击行为。URL 优先于动作：能写成地址的行为要保持可分享、可回退、可粘贴。
#[derive(Clone, Debug, Default)]
pub struct RecordLink {
    url: Option<String>,
    action: Option<String>,
    params: Option<String>,
    open_in_new_tab: bool,
}

impl RecordLink {
    /// URL 走与列 `url` 相同的 scheme 白名单，被拒时这一行退回没有整行行为。
    pub fn url(url: &str, open_in_new_tab: bool) -> Self {
        Self {
            url: crate::url::safe_href(url).then(|| url.to_string()),
            action: None,
            params: None,
            open_in_new_tab,
        }
    }

    /// 一次 wire 动作，参数通常是这一行的主键。
    pub fn action(action: impl Into<String>, params: &[Value]) -> Self {
        Self {
            url: None,
            action: Some(action.into()),
            params: serde_json::to_string(params).ok(),
            open_in_new_tab: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.url.is_none() && self.action.is_none()
    }

    fn wrap(&self, content: Html) -> Html {
        if let Some(url) = &self.url {
            let mut link = HtmlA::new()
                .class(ElementKind::LINK.default_classes())
                .href(url)
                .child(content);
            link = if self.open_in_new_tab {
                link.target("_blank").rel("noopener noreferrer")
            } else {
                link.data("livecell-navigate", "")
            };
            return link.to_html();
        }
        let Some(action) = &self.action else {
            return content;
        };
        HtmlButton::new()
            .class(ElementKind::BUTTON.default_classes())
            .class(Color::Default.class())
            .class(Size::Small.class())
            .class(Variant::Ghost.class().unwrap_or_default())
            .r#type("button")
            .data("livecell-click", action)
            .data("livecell-params", self.params.clone().unwrap_or_default())
            .child(content)
            .to_html()
    }
}

/// 一次单元格渲染的已解析态。`new` 保持四参数签名，整行点击行为用 `with_record_link` 追加，
/// 自定义列的 `cell` 实现因此不需要改动。
pub struct PreparedColumn<'a> {
    column: &'a Column,
    ctx: ClosureCtx<'a>,
    record: &'a Record,
    field_root: &'a str,
    record_link: Option<&'a RecordLink>,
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
        }
    }

    pub const fn with_record_link(mut self, link: &'a RecordLink) -> Self {
        self.record_link = Some(link);
        self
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

    /// 本列取值的数值化结果。字符串按十进制解析，布尔算 1 与 0，非有限数一律视为缺席，
    /// 进度条与星级因此不会把 NaN 写进 aria 值属性。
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
    pub fn control(&self, kind: ElementKind, events: &str, debounce: u64) -> HtmlAttributes {
        let mut attributes = HtmlAttributes::new();
        if kind.has_input_base() {
            attributes = attributes.class(ElementKind::INPUT.default_classes());
        }
        attributes
            .class(kind.default_classes())
            .aria("label", self.column.header_label(&self.ctx))
            .data("livecell-model", self.field_target())
            .data("livecell-events", events.to_string())
            .data("livecell-debounce", debounce.to_string())
    }

    /// 按列的 `url` 把内容包成链接，没有列 URL 时回落到整行点击行为。href 与 Redirect 走
    /// 同一道 scheme 白名单，被拒的 URL 不渲染链接而是原样交回内容。
    pub fn linked(&self, content: Html) -> Html {
        let Some(url) = &self.column.url else {
            return self.record_linked(content);
        };
        let url = url.get(&self.ctx);
        if url.is_empty() || !crate::url::safe_href(&url) {
            return self.record_linked(content);
        }
        let mut link = HtmlA::new()
            .class(ElementKind::LINK.default_classes())
            .href(url)
            .child(content);
        if self.column.open_in_new_tab {
            link = link.target("_blank").rel("noopener noreferrer");
        } else {
            link = link.data("livecell-navigate", "");
        }
        link.to_html()
    }

    fn record_linked(&self, content: Html) -> Html {
        match self.record_link {
            Some(link) if self.column.record_link => link.wrap(content),
            _ => content,
        }
    }
}
