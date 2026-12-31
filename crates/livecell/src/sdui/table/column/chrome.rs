//! 列的通用外壳：`Column` 承载所有列共用的状态，本身不是列。它只持有 label、排序、宽度、说明文字与可见性这类状态，单元格 HTML 由持有它的列自己渲染。

use super::length::{css_length, width_property};
use crate::sdui::infolist::EntryWeight;
use crate::sdui::schema::field::humanize;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ElementKind, IconPosition, Size};
use crate::sdui::{Assets, AttrBag, AttrBagExt, PreEscaped};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use serde_json::Value;
use std::sync::LazyLock;

/// 行内编辑在 field store 里的命名段，完整路径形如 `$table.users.$edit.status:42`。
/// 编辑值与记录分处不同顶层键：store 合并是顶层键覆盖，写回记录所在的键会把整份记录冲掉。
pub const EDIT_SEGMENT: &str = "$edit";

/// 列名与行 key 进入 field path 前的转义集合。`.` 会多切出一段，纯数字段会被 store 当成数组下标而按下标扩容，`:` 是列与行之间的分隔符。
const PATH_ESCAPE: &AsciiSet = &CONTROLS.add(b'.').add(b'%').add(b':');

/// 把一段任意文本编码成单个 field path 段。
pub fn escape_segment(raw: &str) -> String {
    utf8_percent_encode(raw, PATH_ESCAPE).to_string()
}

/// `escape_segment` 的逆运算。
pub fn unescape_segment(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

/// 列内容的水平对齐。tables.css 让 `<th>` 继承对齐，而对齐是每列一个值，因此写成 inline style，不为三个取值新增 utility class。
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

/// 固定列贴在哪一侧。横向滚动时它们以 `position: sticky` 贴边，前端依据 `data-pin` 自动累加多列偏移。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnFixed {
    Start,
    End,
}

impl ColumnFixed {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "start" | "left" => Some(Self::Start),
            "end" | "right" => Some(Self::End),
            _ => None,
        }
    }
}

/// 所有列共用的状态。自定义列把它作为名为 `column` 的成员，再用 `column_builders!` 生成链式 builder。
/// `visible` 的求值上下文是表级而不是行级：一列显示与否整表一致，闭包里读不到任何一条记录，按行决定显示与否要写在单元格内容里。
#[derive(Clone)]
#[non_exhaustive]
pub struct Column {
    /// 记录内的取值路径，同时是默认的排序键、搜索键与表头文字来源。
    pub name: String,
    pub sort_key: Option<String>,
    pub label: Option<Closure<String>>,
    pub sortable: bool,
    pub searchable: bool,
    pub search_key: Option<String>,
    pub align: ColumnAlign,
    pub visible: Closure<bool>,
    /// 常显列：不进列设置的勾选，不受 `<表>_cols` 影响。
    pub always_visible: bool,
    /// 默认态是否收起。用户动过开关之后由查询里的显式集合说了算。
    pub hidden_by_default: bool,
    pub width: Option<String>,
    pub min_width: Option<String>,
    /// 窄屏不显示本列，表头、单元格与汇总格同步隐藏。
    pub narrow_hidden: bool,
    /// 显式指定的标题列：整行点击行为落在这一列，窄屏卡片也拿它做标题。
    pub record_title: bool,
    pub grow: bool,
    pub wrap: bool,
    pub nowrap: bool,
    pub truncate: bool,
    /// 按列宽截断时省略号放在开头，露出末尾。
    pub truncate_start: bool,
    pub resizable: bool,
    pub fixed: Option<ColumnFixed>,
    pub cell_kind: ElementKind,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub extra_header_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub description_above: Option<Closure<String>>,
    pub description_below: Option<Closure<String>>,
    pub summary: Option<Closure<String>>,
    /// `summary` 由几段拼成时的各段，汇总行逐段输出，样式才能一段排一行。
    pub summary_parts: Option<Closure<Vec<String>>>,
    pub summary_label: Option<Closure<String>>,
    pub tooltip: Option<Closure<String>>,
    pub url: Option<Closure<String>>,
    pub filter_key: Option<String>,
    pub filter_value: Option<Closure<String>>,
    pub cell_action: Option<Closure<String>>,
    pub cell_action_arguments: Option<Closure<Vec<Value>>>,
    pub open_in_new_tab: bool,
    /// `url` 目标页在导航往返时显示的骨架形状。
    pub skeleton: Option<crate::sdui::RouteSkeleton>,
    /// 没有自己的 `url` 时是否跟随整行点击行为。可编辑列关掉它，否则控件会被套进一个链接里，点一下先跳走。
    pub record_link: bool,
    /// 空值占位，默认是 `-`，空单元格因此不会被误读成渲染缺失。
    pub placeholder: Closure<String>,
    pub prefix: Option<Closure<String>>,
    pub suffix: Option<Closure<String>>,
    /// 按 char 截断的上限。字节切分会把多字节字符切成半个码位。
    pub limit: Option<usize>,
    /// 按空白分词的词数上限，先于 `limit` 生效。
    pub words: Option<usize>,
    pub icon: Option<Closure<PreEscaped<String>>>,
    pub icon_position: IconPosition,
    pub text_size: Size,
    pub weight: EntryWeight,
    pub monospace: bool,
    pub description_monospace: bool,
    pub color: Option<Closure<Color>>,
    pub copyable: Closure<bool>,
    pub copy_label: Closure<String>,
    pub assets: Assets,
}

impl Column {
    /// 外部唯一的构造入口：`kind` 决定单元格 `<td>` 的默认 class。
    pub fn new(name: impl Into<String>, kind: ElementKind) -> Self {
        static COPY_LABEL: LazyLock<Closure<String>> =
            LazyLock::new(|| crate::sdui::i18n::msg("sdui-copy"));
        Self {
            name: name.into(),
            sort_key: None,
            label: None,
            sortable: false,
            searchable: false,
            search_key: None,
            align: ColumnAlign::Start,
            visible: Closure::value(true),
            always_visible: false,
            hidden_by_default: false,
            width: None,
            min_width: None,
            narrow_hidden: false,
            record_title: false,
            grow: false,
            wrap: false,
            nowrap: false,
            truncate: false,
            truncate_start: false,
            resizable: true,
            fixed: None,
            cell_kind: kind,
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            extra_header_attributes: Vec::new(),
            description_above: None,
            description_below: None,
            summary: None,
            summary_parts: None,
            summary_label: None,
            tooltip: None,
            url: None,
            filter_key: None,
            filter_value: None,
            cell_action: None,
            cell_action_arguments: None,
            open_in_new_tab: false,
            skeleton: None,
            record_link: true,
            placeholder: Closure::new(|_| crate::sdui::display::empty_text().into()),
            prefix: None,
            suffix: None,
            limit: None,
            words: None,
            icon: None,
            icon_position: IconPosition::Before,
            text_size: Size::Sm,
            weight: EntryWeight::Normal,
            monospace: false,
            description_monospace: false,
            color: None,
            copyable: Closure::value(false),
            copy_label: COPY_LABEL.clone(),
            assets: Assets::default(),
        }
    }

    /// 排序键，默认与取值路径相同。
    pub fn sort_key(&self) -> &str {
        self.sort_key.as_deref().unwrap_or(&self.name)
    }

    /// 单列搜索键，默认与取值路径相同。它同时是 URL 键 `<表>_s_<键>` 的后半段。
    pub fn search_key(&self) -> &str {
        self.search_key.as_deref().unwrap_or(&self.name)
    }

    /// 表头文字。没有显式 label 时按路径推导，`created_at` 显示成 `Created at`。
    pub fn header_label(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => humanize(&self.name),
        }
    }

    /// `<th>` 的属性：表头槽位 class、宽度与对齐，以及表头独有的额外属性。
    pub fn header_attributes(&self, ctx: &ClosureCtx<'_>) -> AttrBag {
        self.header_attributes_with(ctx, &[])
    }

    /// 固定列的贴边偏移与缩进这类渲染期声明，与宽度对齐合并成同一条 style 写入。
    pub(crate) fn header_attributes_with(
        &self,
        ctx: &ClosureCtx<'_>,
        extra_style: &[String],
    ) -> AttrBag {
        let attributes = AttrBag::new().class(ElementKind::TABLE_HEADER_CELL.default_classes());
        self.styled(attributes, ctx, &self.extra_header_attributes, extra_style)
    }

    /// `<td>` 的属性：单元格槽位 class、语义色、额外 class、宽度、对齐与额外属性；悬停说明见 `PreparedColumn::wrap_cell_tooltip`。
    /// 语义色写在 `<td>` 上，单元格里的 badge、进度条与星级因此靠 `--kxed-role-*` 继承取色。
    pub fn cell_attributes(&self, ctx: &ClosureCtx<'_>) -> AttrBag {
        self.cell_attributes_with(ctx, &[])
    }

    pub(crate) fn cell_attributes_with(
        &self,
        ctx: &ClosureCtx<'_>,
        extra_style: &[String],
    ) -> AttrBag {
        let mut attributes = AttrBag::new().class(self.cell_kind.default_classes());
        for class in &self.extra_classes {
            attributes = attributes.class(class.get(ctx));
        }
        if let Some(color) = &self.color {
            attributes = attributes.class(color.get(ctx).class());
        }
        let mut style = self.text_style(ctx);
        style.extend_from_slice(extra_style);
        self.styled(attributes, ctx, &self.extra_attributes, &style)
    }

    /// 汇总单元格的属性：只跟着列的宽度与对齐走，不带行级的 class 与悬停说明。
    pub fn summary_attributes(&self, ctx: &ClosureCtx<'_>) -> AttrBag {
        self.summary_attributes_with(ctx, &[])
    }

    pub(crate) fn summary_attributes_with(
        &self,
        ctx: &ClosureCtx<'_>,
        extra_style: &[String],
    ) -> AttrBag {
        let attributes = AttrBag::new().class(ElementKind::TABLE_SUMMARY_CELL.default_classes());
        self.styled(attributes, ctx, &[], extra_style)
    }

    fn declared_width(&self) -> Option<&str> {
        if self.grow {
            return Some("100%");
        }
        self.width.as_deref().and_then(css_length)
    }

    /// 写在 `<table>` 上的宽度变量初值：`initial` 让单元格取自己声明的宽度，也挡住外层表格同名列的变量继承进来。
    /// 自动布局取同列单元格宽度的最大值，浏览器调宽时改这一个变量，表头与全部行才一起变窄。
    pub(crate) fn width_reset(&self) -> Option<String> {
        self.declared_width()
            .map(|_| format!("{}:initial", width_property(&self.name)))
    }

    /// 宽度、对齐与换行的 style 声明。它们与排版装饰合并成一条 style 属性后再写入，分开写入会互相覆盖：`AttrBag::attr` 对同名属性是覆盖式写入。
    pub(crate) fn box_style(&self) -> Vec<String> {
        let mut declarations: Vec<String> = Vec::new();
        if let Some(align) = self.align.style() {
            declarations.push(align.to_string());
        }
        if let Some(width) = self.declared_width() {
            declarations.push(format!(
                "width:var({}, {width})",
                width_property(&self.name)
            ));
        }
        if let Some(width) = self.min_width.as_deref().and_then(css_length) {
            let formatted = if width.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                format!("{width}px")
            } else {
                width.to_string()
            };
            declarations.push(format!("min-width:{formatted}"));
        }
        if self.wrap {
            declarations.push("white-space:normal".to_string());
        } else if self.nowrap {
            declarations.push("white-space:nowrap;overflow-wrap:normal".to_string());
        }
        declarations
    }

    fn styled(
        &self,
        mut attributes: AttrBag,
        ctx: &ClosureCtx<'_>,
        extra: &[(Closure<String>, Closure<String>)],
        extra_style: &[String],
    ) -> AttrBag {
        if self.narrow_hidden {
            attributes = attributes.class("kxed-col-narrow-hidden");
        }
        if self.wrap {
            attributes = attributes.data("wrap", "true");
        }
        // 样式表按 `data-align` 认右对齐，不去匹配 style 字符串。
        if self.align == ColumnAlign::End {
            attributes = attributes.data("align", "end");
        }
        let mut declarations = self.box_style();
        declarations.extend_from_slice(extra_style);
        if !declarations.is_empty() {
            attributes = attributes.attr("style", declarations.join(";"));
        }
        for (name, value) in extra {
            attributes = attributes.extra(name.get(ctx), value.get(ctx));
        }
        attributes
    }
}
