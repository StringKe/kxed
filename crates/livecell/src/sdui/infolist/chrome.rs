//! entry 的通用外壳：`Entry` 承载所有 entry 共用的状态，`PreparedEntry` 是一次取值渲染的已解析态。值的 HTML 由持有 chrome 的 entry 自己产出，外壳与装饰在 `render` 里组装。

use super::decorate::{EntryAlign, EntryWeight};
use crate::sdui::schema::field::humanize;
use crate::sdui::schema::{Closure, ClosureCtx, Color, ColumnSpan, ElementKind, FieldSlots};
use crate::sdui::schema::{IconPosition, Size};
use crate::sdui::value::cell_text;
use crate::sdui::{Assets, PreEscaped, RenderSink};
use serde_json::Value;
use std::borrow::Cow;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CollectMode {
    /// 诊断模式：仅收集实际可见并渲染的条目路径。
    #[cfg(feature = "fly")]
    Rendered,
    /// 投影声明模式：收集全部声明的条目与就近依赖字段（忽略 `Entry::visible` 条件）。
    Declared,
}

struct EntryCollector {
    mode: CollectMode,
    fields: Vec<String>,
}

thread_local! {
    static ENTRY_COLLECTOR: RefCell<Option<EntryCollector>> = const { RefCell::new(None) };
}

#[cfg(feature = "fly")]
fn collect_entries_with_mode(mode: CollectMode, render: impl FnOnce()) -> Vec<String> {
    struct Guard(Option<EntryCollector>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ENTRY_COLLECTOR.with(|cell| {
                *cell.borrow_mut() = self.0.take();
            });
        }
    }
    let previous = ENTRY_COLLECTOR.with(|cell| {
        cell.borrow_mut().replace(EntryCollector {
            mode,
            fields: Vec::new(),
        })
    });
    let _guard = Guard(previous);
    render();
    let collected = ENTRY_COLLECTOR.with(|cell| {
        cell.borrow_mut()
            .take()
            .map(|c| c.fields)
            .unwrap_or_default()
    });
    let mut seen = std::collections::BTreeSet::new();
    collected
        .into_iter()
        .filter(|name| !name.is_empty() && seen.insert(name.clone()))
        .collect()
}

/// 在一次干跑渲染中收集实际可见并渲染的条目与依赖字段路径（按顺序去重）。
#[cfg(feature = "fly")]
pub(crate) fn collect_rendered_entry_names(render: impl FnOnce()) -> Vec<String> {
    collect_entries_with_mode(CollectMode::Rendered, render)
}

/// 在一次干跑收集遍历中收集所有声明的详情条目与就近依赖字段路径（忽略 `Entry::visible` 条件，按顺序去重）。
#[cfg(feature = "fly")]
pub(crate) fn collect_declared_entry_names(render: impl FnOnce()) -> Vec<String> {
    collect_entries_with_mode(CollectMode::Declared, render)
}

pub(crate) fn is_collecting_entries() -> bool {
    ENTRY_COLLECTOR.with(|cell| cell.borrow().is_some())
}

/// 当前是否处于声明式投影收集遍历中（应忽略 `Entry::visible` 条件）。
pub(crate) fn is_collecting_declared_entries() -> bool {
    ENTRY_COLLECTOR.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|c| c.mode == CollectMode::Declared)
    })
}

/// 在字段收集遍历中登记一条需要进入默认投影的记录字段路径。
pub(crate) fn record_projected_field(name: &str) {
    if name.is_empty() {
        return;
    }
    ENTRY_COLLECTOR.with(|cell| {
        if let Some(collector) = cell.borrow_mut().as_mut() {
            collector.fields.push(name.to_owned());
        }
    });
}

/// 收集遍历中登记组件自身声明的投影字段。
pub(crate) fn record_component_fields(component: &impl crate::sdui::SchemaComponent) {
    if is_collecting_entries() {
        for field in component.projected_fields() {
            record_projected_field(&field);
        }
    }
}

fn record_entry_name(name: &str) {
    record_projected_field(name);
}

struct ProjectedFieldsMarker(Vec<String>);

impl crate::sdui::SchemaComponent for ProjectedFieldsMarker {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, _sink: &mut RenderSink<'_>) {}

    fn projected_fields(&self) -> Vec<String> {
        self.0.clone()
    }
}

impl crate::sdui::Schema {
    /// 就近声明本 Schema 区块额外依赖的记录字段路径（支持点分路径），自动纳入详情页默认白名单投影。
    pub fn needs_fields<I, S>(self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let fields: Vec<String> = fields.into_iter().map(Into::into).collect();
        if fields.is_empty() {
            return self;
        }
        self.component(ProjectedFieldsMarker(fields))
    }
}

/// entry `default` 的取值类型。`entry_builders!` 展开在调用方 crate 里，需要一条不依赖调用方 import 的路径。
pub type EntryDefault = Value;

/// entry 的通用 chrome 载体，本身不是 entry：它只持有 label、helper、装饰与可见性这类所有 entry 共用的状态，值的 HTML 由持有它的 entry 自己渲染。自定义 entry 把它作为名为 `entry` 的成员，再用 `entry_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Entry {
    /// 记录内的取值路径，同时是默认的 label 文字来源。
    pub name: String,
    pub label: Option<Closure<String>>,
    /// label 只做视觉隐藏而不删节点：`<dl>` 要求每个 dd 都有配对的 dt。
    pub hidden_label: Closure<bool>,
    pub hint: Option<Closure<String>>,
    pub helper_text: Option<Closure<String>>,
    /// 取值为空时显示的文字，默认是 `-`；设成空串时 `<dd>` 留空。
    pub placeholder: Closure<String>,
    /// 取值缺席时的回退值。与 placeholder 不同，它继续参与格式化、截断与 badge。
    pub default: Option<Closure<EntryDefault>>,
    pub tooltip: Option<Closure<String>>,
    /// 值的外发地址，过 `is_safe_href` 白名单后把整块内容包成链接。
    pub url: Option<Closure<String>>,
    pub open_in_new_tab: bool,
    /// 在 `RepeatableEntry` 的明细表里做主列，别处不起作用。
    pub record_title: bool,
    pub align: EntryAlign,
    pub column_span: ColumnSpan,
    pub text_size: Size,
    pub weight: EntryWeight,
    pub color: Option<Closure<Color>>,
    pub icon: Option<Closure<PreEscaped<String>>>,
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
    /// 本条目格式化或条件渲染额外依赖的记录字段路径（支持点分路径）。
    pub extra_fields: Vec<String>,
    pub assets: Assets,
}

impl Entry {
    /// 外部唯一的构造入口：`kind` 决定值所在 `<dd>` 的默认 class。
    pub fn new(name: impl Into<String>, kind: ElementKind) -> Self {
        Self {
            name: name.into(),
            label: None,
            hidden_label: Closure::value(false),
            hint: None,
            helper_text: None,
            placeholder: Closure::new(|_| crate::sdui::display::empty_text().into()),
            default: None,
            tooltip: None,
            url: None,
            open_in_new_tab: false,
            record_title: false,
            align: EntryAlign::Start,
            column_span: ColumnSpan::default(),
            text_size: Size::Sm,
            weight: EntryWeight::Normal,
            color: None,
            icon: None,
            icon_position: IconPosition::Before,
            badge: Closure::value(false),
            slots: FieldSlots::default(),
            visible: Closure::value(true),
            inline: Closure::value(false),
            copyable: Closure::value(false),
            copy_label: crate::sdui::i18n::msg("sdui-copy"),
            value_kind: kind,
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            extra_fields: Vec::new(),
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

/// 一次 entry 渲染的已解析态：求值根已换成整条记录，取值路径相对记录本身。
pub struct PreparedEntry<'a> {
    entry: &'a Entry,
    ctx: ClosureCtx<'a>,
}

impl<'a> PreparedEntry<'a> {
    pub fn new(entry: &'a Entry, ctx: ClosureCtx<'a>) -> Self {
        record_entry_name(&entry.name);
        for extra in &entry.extra_fields {
            record_projected_field(extra);
        }
        Self { entry, ctx }
    }

    pub const fn ctx(&self) -> &ClosureCtx<'a> {
        &self.ctx
    }

    pub const fn entry(&self) -> &'a Entry {
        self.entry
    }

    /// 记录中是否缺失该键（区别于显式 `null` 或 `false`）。
    pub fn is_missing(&self) -> bool {
        self.value().is_none()
    }

    /// 严格三态布尔读取：缺失、`null` 或非布尔文本返回 `None`，避免把缺值静默当成 `false`。
    pub fn bool_value(&self) -> Option<bool> {
        crate::sdui::value::boolean_state(self.resolved().as_deref())
    }

    /// 本条目在这条记录里的原始取值，不含 default。路径求值以记录为根，`team.name` 直接下钻。
    pub fn value(&self) -> Option<&'a Value> {
        self.ctx.get(&self.entry.name)
    }

    /// 参与渲染的取值：缺席或 Null 时回落到 entry 的 default。渲染取值的 entry 用它，只关心记录原文的场合才用 `value`。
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

    /// 空值占位。placeholder 设成空串时不写入任何节点，`<dd>` 因此留空。
    pub fn placeholder(&self, sink: &mut RenderSink<'_>) {
        let text = self.entry.placeholder.get(&self.ctx);
        if text.is_empty() {
            return;
        }
        let class = ElementKind::INFOLIST_PLACEHOLDER.default_classes();
        sink.render(crate::view! {
            <span class={class}>{&text}</span>
        });
    }

    /// 展示文本的统一出口：空串走 placeholder，非空一律经 `push_escaped` 转义。
    pub fn text_or_placeholder(&self, text: &str, sink: &mut RenderSink<'_>) {
        if text.is_empty() {
            self.placeholder(sink);
        } else {
            sink.buf.push_escaped(text);
        }
    }
}
