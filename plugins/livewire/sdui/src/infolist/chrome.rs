//! entry 的通用外壳：`Entry` 承载所有 entry 共用的状态，`PreparedEntry` 是一次取值渲染的
//! 已解析态，`render_entry` 把值套进 `<dl>` 里的一组 dt/dd。

use super::InfolistEntry;
use crate::schema::{Closure, ClosureCtx, ElementKind};
use crate::value::cell_text;
use crate::{
    Assets, Html, HtmlAttributes, HtmlButton, HtmlDd, HtmlDiv, HtmlDt, HtmlP, HtmlSpan, ToHtml,
};
use serde_json::Value;

/// inline 是每个 entry 一个布尔开关，与 `ColumnAlign` 同理写成 inline style，
/// 不为它新增 utility class；CSS 只保留 label 堆叠在值上方这一种默认排版。
const INLINE_STYLE: &str = "display:flex;flex-wrap:wrap;align-items:baseline;column-gap:0.5rem";

/// 复制按钮读自己的 data-copy。morph 会重排兄弟节点，按相邻节点取文本在下一次 patch 之后
/// 就会复制到别的条目上。
const COPY_SCRIPT: &str = "navigator.clipboard?.writeText($el.dataset.copy)";

/// entry 的通用 chrome 载体，本身不是 entry：它只持有 label、helper、占位与可见性这类
/// 所有 entry 共用的状态，值的 HTML 由持有它的 entry 自己渲染。自定义 entry 把它作为
/// 名为 `entry` 的成员，再用 `entry_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Entry {
    /// 记录内的取值路径，同时是默认的 label 文字来源。
    pub name: String,
    pub label: Option<Closure<String>>,
    pub helper_text: Option<Closure<String>>,
    /// 取值为空时显示的文字，默认是空串。
    pub placeholder: Closure<String>,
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
            helper_text: None,
            placeholder: Closure::value(String::new()),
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

    /// 本条目在这条记录里的取值。路径求值以记录为根，`team.name` 直接下钻。
    pub fn value(&self) -> Option<&'a Value> {
        self.ctx.get(&self.entry.name)
    }

    /// 取值的文本化结果，可能为空串。
    pub fn state(&self) -> String {
        cell_text(self.value())
    }

    /// 空值占位。没有设置 placeholder 时返回空 `Html`，`<dd>` 因此留空而不是造一个假值。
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

/// 把一个 entry 渲染成 `<dl>` 里的一组：wrapper 承载 chrome，`<dt>` 是 label，
/// `<dd>` 是值、复制按钮与 helper。entry 不可见时返回空 `Html`。
pub(super) fn render_entry(entry: &dyn InfolistEntry, context: &ClosureCtx<'_>) -> Html {
    let chrome = entry.entry();
    let prepared = PreparedEntry::new(chrome, *context);
    let ctx = prepared.ctx();
    if !chrome.visible.get(ctx) {
        return Html::default();
    }
    let mut value = HtmlDd::new()
        .class(chrome.value_kind.default_classes())
        .child(entry.value(&prepared));
    if chrome.copyable.get(ctx) {
        if let Some(button) = copy_button(&prepared) {
            value = value.child(button);
        }
    }
    if let Some(helper) = helper_html(chrome, ctx) {
        value = value.child(helper);
    }
    HtmlDiv::new()
        .with_attributes(wrapper_attributes(chrome, ctx))
        .child(label_html(chrome, ctx))
        .child(value)
        .to_html()
        .with_assets(&chrome.assets)
}

fn wrapper_attributes(entry: &Entry, ctx: &ClosureCtx<'_>) -> HtmlAttributes {
    let mut attributes = HtmlAttributes::new().class(ElementKind::INFOLIST_ENTRY.default_classes());
    for class in &entry.extra_classes {
        attributes = attributes.class(class.get(ctx));
    }
    if entry.inline.get(ctx) {
        attributes = attributes.attr("style", INLINE_STYLE);
    }
    for (name, value) in &entry.extra_attributes {
        attributes = attributes.attr(name.get(ctx), value.get(ctx));
    }
    attributes
}

fn label_html(entry: &Entry, ctx: &ClosureCtx<'_>) -> Html {
    HtmlDt::new()
        .class(ElementKind::INFOLIST_ENTRY_LABEL.default_classes())
        .child(Html::text(&entry.label_text(ctx)))
        .to_html()
}

/// helper 写在 `<dd>` 内部：`<dl>` 的内容模型只允许 dt 与 dd 两种子元素，
/// 把说明文字提到 wrapper 下会让整份详情不再是合法的定义列表。
fn helper_html(entry: &Entry, ctx: &ClosureCtx<'_>) -> Option<Html> {
    let helper = entry.helper_text.as_ref()?.get(ctx);
    (!helper.is_empty()).then(|| {
        HtmlP::new()
            .class(ElementKind::INFOLIST_ENTRY_HELPER.default_classes())
            .child(Html::text(&helper))
            .to_html()
    })
}

/// 复制按钮是纯客户端行为：它自带 `x-data` 作用域，因此不依赖祖先上是否已有 Alpine 组件，
/// 也不回传服务端。复制的是记录原文，不是 entry 格式化之后的展示文本。
fn copy_button(prepared: &PreparedEntry<'_>) -> Option<Html> {
    let text = prepared.state();
    if text.is_empty() {
        return None;
    }
    let label = prepared.entry().copy_label.get(prepared.ctx());
    Some(
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::INFOLIST_COPY.default_classes())
            .attr("x-data", "{}")
            .attr("x-on:click", COPY_SCRIPT)
            .data("copy", text)
            .child(Html::text(&label))
            .to_html(),
    )
}
