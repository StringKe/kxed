//! 列的通用外壳：`Column` 承载所有列共用的状态，`PreparedColumn` 是一次单元格渲染的已解析态。

use super::value::cell_text;
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::table::records::Record;
use crate::{Assets, Html, HtmlA, HtmlAttributes, ToHtml};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use serde_json::Value;

/// 行内编辑在 field store 里的命名段，完整路径形如 `$table.users.$edit.status:42`。
/// 编辑值与记录分处不同顶层键：store 合并是顶层键覆盖，写回记录所在的键会把整份记录冲掉。
pub const EDIT_SEGMENT: &str = "$edit";

/// 列名与行 key 进入 field path 前的转义集合。`.` 会多切出一段，纯数字段会被 store
/// 当成数组下标而按下标扩容，`:` 是列与行之间的分隔符。
const PATH_ESCAPE: &AsciiSet = &CONTROLS.add(b'.').add(b'%').add(b':');

/// 把一段任意文本编码成单个 field path 段。
pub fn escape_segment(raw: &str) -> String {
    utf8_percent_encode(raw, PATH_ESCAPE).to_string()
}

/// `escape_segment` 的逆运算。
pub fn unescape_segment(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

/// 列内容的水平对齐。tables.css 让 `<th>` 继承对齐，而对齐是每列一个值，
/// 因此写成 inline style，不为三个取值新增 utility class。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    #[default]
    Start,
    Center,
    End,
}

impl ColumnAlign {
    pub const fn style(self) -> Option<&'static str> {
        match self {
            Self::Start => None,
            Self::Center => Some("text-align:center"),
            Self::End => Some("text-align:end"),
        }
    }
}

/// 列的通用 chrome 载体，本身不是列：它只持有 label、排序、对齐与可见性这类所有列
/// 共用的状态，单元格 HTML 由持有它的列自己渲染。自定义列把它作为名为 `column` 的
/// 成员，再用 `column_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Column {
    /// 记录内的取值路径，同时是默认的排序键与表头文字来源。
    pub name: String,
    pub sort_key: Option<String>,
    pub label: Option<Closure<String>>,
    pub sortable: bool,
    pub align: ColumnAlign,
    pub visible: Closure<bool>,
    pub cell_kind: ElementKind,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub tooltip: Option<Closure<String>>,
    pub url: Option<Closure<String>>,
    pub open_in_new_tab: bool,
    pub placeholder: Closure<String>,
    pub assets: Assets,
}

impl Column {
    /// 外部唯一的构造入口：`kind` 决定单元格 `<td>` 的默认 class。
    pub fn new(name: impl Into<String>, kind: ElementKind) -> Self {
        Self {
            name: name.into(),
            sort_key: None,
            label: None,
            sortable: false,
            align: ColumnAlign::Start,
            visible: Closure::value(true),
            cell_kind: kind,
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            tooltip: None,
            url: None,
            open_in_new_tab: false,
            placeholder: Closure::value(String::new()),
            assets: Assets::default(),
        }
    }

    /// 排序键，默认与取值路径相同。
    pub fn sort_key(&self) -> &str {
        self.sort_key.as_deref().unwrap_or(&self.name)
    }

    /// 表头文字。没有显式 label 时按路径推导，`created_at` 显示成 `Created at`。
    pub fn header_label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => humanize(&self.name),
        }
    }

    /// `<th>` 的属性：表头槽位 class 与对齐，不带单元格的额外 class 与属性。
    pub fn header_attributes(&self, ctx: &ClosureCtx<'_>) -> HtmlAttributes {
        let attributes =
            HtmlAttributes::new().class(ElementKind::TABLE_HEADER_CELL.default_classes());
        aligned(attributes, self.align, ctx, &[])
    }

    /// `<td>` 的属性：单元格槽位 class、额外 class、对齐、tooltip 与额外属性。
    pub fn cell_attributes(&self, ctx: &ClosureCtx<'_>) -> HtmlAttributes {
        let mut attributes = HtmlAttributes::new().class(self.cell_kind.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        if let Some(tooltip) = &self.tooltip {
            attributes = attributes.title(tooltip.get(ctx));
        }
        aligned(attributes, self.align, ctx, &self.extra_attributes)
    }
}

fn aligned(
    mut attributes: HtmlAttributes,
    align: ColumnAlign,
    ctx: &ClosureCtx<'_>,
    extra: &[(Closure<String>, Closure<String>)],
) -> HtmlAttributes {
    if let Some(style) = align.style() {
        attributes = attributes.attr("style", style);
    }
    for (name, value) in extra {
        attributes = attributes.attr(name.get(ctx), value.get(ctx));
    }
    attributes
}

fn humanize(name: &str) -> String {
    let words = name.replace(['_', '-', '.'], " ");
    let mut characters = words.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

/// 一次单元格渲染的已解析态：求值根已换成整条记录，字段路径已按行限定。
pub struct PreparedColumn<'a> {
    column: &'a Column,
    ctx: ClosureCtx<'a>,
    record: &'a Record,
    field_root: &'a str,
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
        }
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
            .data("livewire-model", self.field_target())
            .data("livewire-events", events.to_string())
            .data("livewire-debounce", debounce.to_string())
    }

    /// 按列的 `url` 把内容包成链接。href 与 Redirect 走同一道 scheme 白名单，
    /// 被拒的 URL 不渲染链接而是原样交回内容。
    pub fn linked(&self, content: Html) -> Html {
        let Some(url) = &self.column.url else {
            return content;
        };
        let url = url.get(&self.ctx);
        if url.is_empty() || !crate::url::safe_href(&url) {
            return content;
        }
        let mut link = HtmlA::new()
            .class(ElementKind::LINK.default_classes())
            .href(url)
            .child(content);
        if self.column.open_in_new_tab {
            link = link.target("_blank").rel("noopener noreferrer");
        } else {
            link = link.data("livewire-navigate", "");
        }
        link.to_html()
    }
}
