//! entry 的通用外壳：`Entry` 承载所有 entry 共用的状态，`PreparedEntry` 是一次取值渲染的
//! 已解析态。值的 HTML 由持有 chrome 的 entry 自己产出，外壳与装饰在 `render` 里组装。

use super::decorate::{EntryAlign, EntrySize, EntryWeight};
use crate::schema::IconPosition;
use crate::schema::{Closure, ClosureCtx, Color, ColumnSpan, ElementKind, FieldSlots};
use crate::value::cell_text;
use crate::{Assets, Html, HtmlSpan, ToHtml};
use serde_json::Value;
use std::borrow::Cow;

/// entry `default` 的取值类型。`entry_builders!` 展开在调用方 crate 里，
/// 需要一条不依赖调用方 import 的路径。
pub type EntryDefault = Value;

/// entry 的通用 chrome 载体，本身不是 entry：它只持有 label、helper、装饰与可见性这类
/// 所有 entry 共用的状态，值的 HTML 由持有它的 entry 自己渲染。自定义 entry 把它作为
/// 名为 `entry` 的成员，再用 `entry_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Entry {
    /// 记录内的取值路径，同时是默认的 label 文字来源。
    pub name: String,
    pub label: Option<Closure<String>>,
    /// label 只做视觉隐藏而不删节点：`<dl>` 要求每个 dd 都有配对的 dt。
    pub hidden_label: Closure<bool>,
    pub helper_text: Option<Closure<String>>,
    /// 取值为空时显示的文字，默认是 Ant 数据格式的 `-`；设成空串时 `<dd>` 留空。
    pub placeholder: Closure<String>,
    /// 取值缺席时的回退值。与 placeholder 不同，它继续参与格式化、截断与 badge。
    pub default: Option<Closure<EntryDefault>>,
    pub tooltip: Option<Closure<String>>,
    /// 值的外发地址，过 `safe_href` 白名单后把整块内容包成链接。
    pub url: Option<Closure<String>>,
    pub open_in_new_tab: bool,
    pub align: EntryAlign,
    pub column_span: ColumnSpan,
    pub size: EntrySize,
    pub weight: EntryWeight,
    pub color: Option<Closure<Color>>,
    pub icon: Option<Closure<Html>>,
    pub icon_position: IconPosition,
    /// 值渲染成 badge 药丸形态。
    pub badge: Closure<bool>,
    pub slots: FieldSlots,
    pub visible: Closure<bool>,
    /// label 与值排在同一行，默认 label 堆叠在值上方。
    pub inline: Closure<bool>,
    pub copyable: Closure<bool>,
    pub copy_label: Closure<String>,
    /// 值所在 `<dd>` 的 class 槽位。
    pub value_kind: ElementKind,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub assets: Assets,
}

impl Entry {
    /// 外部唯一的构造入口：`kind` 决定值所在 `<dd>` 的默认 class。
    pub fn new(name: impl Into<String>, kind: ElementKind) -> Self {
        Self {
            name: name.into(),
            label: None,
            hidden_label: Closure::value(false),
            helper_text: None,
            placeholder: Closure::value("-".to_string()),
            default: None,
            tooltip: None,
            url: None,
            open_in_new_tab: false,
            align: EntryAlign::Start,
            column_span: ColumnSpan::default(),
            size: EntrySize::Medium,
            weight: EntryWeight::Normal,
            color: None,
            icon: None,
            icon_position: IconPosition::Before,
            badge: Closure::value(false),
            slots: FieldSlots::default(),
            visible: Closure::value(true),
            inline: Closure::value(false),
            copyable: Closure::value(false),
            copy_label: Closure::value("Copy".to_string()),
            value_kind: kind,
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            assets: Assets::default(),
        }
    }

    /// label 文字。没有显式 label 时按路径推导，`created_at` 显示成 `Created at`。
    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.label {
            Some(label) => label.get(ctx),
            None => humanize(&self.name),
        }
    }
}

fn humanize(name: &str) -> String {
    let words = name.replace(['_', '-', '.'], " ");
    let mut characters = words.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

/// 一次 entry 渲染的已解析态：求值根已换成整条记录，取值路径相对记录本身。
pub struct PreparedEntry<'a> {
    entry: &'a Entry,
    ctx: ClosureCtx<'a>,
}

impl<'a> PreparedEntry<'a> {
    pub const fn new(entry: &'a Entry, ctx: ClosureCtx<'a>) -> Self {
        Self { entry, ctx }
    }

    pub const fn ctx(&self) -> &ClosureCtx<'a> {
        &self.ctx
    }

    pub const fn entry(&self) -> &'a Entry {
        self.entry
    }

    /// 本条目在这条记录里的原始取值，不含 default。路径求值以记录为根，`team.name` 直接下钻。
    pub fn value(&self) -> Option<&'a Value> {
        self.ctx.get(&self.entry.name)
    }

    /// 参与渲染的取值：缺席或 Null 时回落到 entry 的 default。渲染取值的 entry 用它，
    /// 只关心记录原文的场合才用 `value`。
    pub fn resolved(&self) -> Option<Cow<'a, Value>> {
        match self.value() {
            None | Some(Value::Null) => {
                let entry: &'a Entry = self.entry;
                Some(Cow::Owned(entry.default.as_ref()?.get(&self.ctx)))
            }
            Some(value) => Some(Cow::Borrowed(value)),
        }
    }

    /// 取值的文本化结果，可能为空串。
    pub fn state(&self) -> String {
        cell_text(self.resolved().as_deref())
    }

    /// 空值占位。placeholder 设成空串时返回空 `Html`，`<dd>` 因此留空。
    pub fn placeholder(&self) -> Html {
        let text = self.entry.placeholder.get(&self.ctx);
        if text.is_empty() {
            return Html::default();
        }
        HtmlSpan::new()
            .class(ElementKind::INFOLIST_PLACEHOLDER.default_classes())
            .child(Html::text(&text))
            .to_html()
    }

    /// 展示文本的统一出口：空串走 placeholder，非空一律经 `Html::text` 转义。
    pub fn text_or_placeholder(&self, text: &str) -> Html {
        if text.is_empty() {
            self.placeholder()
        } else {
            Html::text(text)
        }
    }
}
