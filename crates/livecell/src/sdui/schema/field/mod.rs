//! 字段通用外壳：`Field` 承载所有字段共用的 chrome 状态，`FieldChrome` 决定排版形态。

mod client;
mod constraints;
mod slots;
mod state;
#[cfg(test)]
mod tests;

pub(crate) use constraints::FieldConstraint;
pub use slots::{ColumnSpan, FieldSlots};

use super::dehydrate::Dehydrate;
use super::nested::NestedRender;
use super::reactivity::FieldReactivity;
use super::validation::Rule;
use super::{Closure, ClosureCtx, Condition, ElementKind, IntoClosure, LiveBinding, Size};
use crate::sdui::{Assets, AttrBag, AttrBagExt};
use std::collections::BTreeMap;
use std::time::Duration;

/// 字段外壳的排版形态，传给 `PreparedField::wrap` 决定 label 与控件的相对位置。`Input` 额外套一层 kxed-input-wrap 以承载 prefix 与 suffix，`Boolean` 把 label 放在控件之后。
#[derive(Clone, Copy)]
pub enum FieldChrome {
    Input,
    Boolean,
    Group,
}

/// 远程选项由哪个事件触发取数：`Search` 是 `field:<name>:search` 与翻页，`Text` 是字段自己的文本（Autocomplete），`Mention` 是 `field:<name>:mention` 的提及查询（Mentions）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionsTrigger {
    #[default]
    Search,
    Text,
    Mention,
}

/// 批量 validator 与 dehydrator 的取值入口：它们要读的是通用层而不是某个具体字段类型。`field_builders!` 为每个字段自动实现，因此自定义字段不必手写。
pub trait AsField {
    fn as_field(&self) -> &Field;
}

impl AsField for Field {
    fn as_field(&self) -> &Field {
        self
    }
}

/// `Infolist::from_schema` 派生详情条目时使用的字段语义提示。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DerivedEntryKind {
    #[default]
    Text,
    Boolean,
    Date,
    DateTime,
}

/// 集合容器字段类型：投影与提交面脱水据此只保留必要条目身份，未声明子键与敏感旧值一律剥离。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContainerKind {
    Repeater,
    Builder,
}

impl ContainerKind {
    pub(crate) fn skeleton_items(self, items: &[serde_json::Value]) -> Vec<serde_json::Value> {
        items
            .iter()
            .map(|item| match item {
                serde_json::Value::Object(entries) => {
                    let mut kept = serde_json::Map::new();
                    if let Some(id) = entries.get("id")
                        && is_item_id(id)
                    {
                        kept.insert("id".to_string(), id.clone());
                    }
                    if self == Self::Builder
                        && let Some(kind @ serde_json::Value::String(_)) = entries.get("kind")
                    {
                        kept.insert("kind".to_string(), kind.clone());
                    }
                    serde_json::Value::Object(kept)
                }
                _ => serde_json::Value::Null,
            })
            .collect()
    }
}

fn is_item_id(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(_) => true,
        serde_json::Value::Number(number) => number.is_i64() || number.is_u64(),
        _ => false,
    }
}

/// 字段的通用 chrome 载体，本身不是字段：它只持有 label、helper、校验、live 绑定与可见性这类所有字段共用的状态，控件 HTML 由持有它的组件自己渲染。自定义字段把它作为名为 `field` 的成员，再用 `field_builders!` 生成链式 builder。
#[derive(Clone)]
#[non_exhaustive]
pub struct Field {
    pub name: Closure<String>,
    pub state: Option<String>,
    pub label: Option<Closure<String>>,
    pub hidden_label: Closure<bool>,
    pub helper_text: Option<Closure<String>>,
    pub hint: Option<Closure<String>>,
    pub error: Option<Closure<String>>,
    pub tooltip: Option<Closure<String>>,
    pub attributes: AttrBag,
    pub extra_classes: Vec<Closure<String>>,
    pub extra_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub extra_input_attributes: Vec<(Closure<String>, Closure<String>)>,
    pub required: Closure<bool>,
    /// 星号与 required 属性分离：全员必填的表单可以关掉星号，可选字段也能单独加提示。`None` 表示跟随解析后的必填状态。
    pub mark_as_required: Option<Closure<bool>>,
    pub disabled: Closure<bool>,
    pub readonly: Closure<bool>,
    pub autofocus: Closure<bool>,
    pub placeholder: Option<Closure<String>>,
    pub prefix: Option<Closure<String>>,
    pub suffix: Option<Closure<String>>,
    pub live: Option<LiveBinding>,
    pub debounce: Closure<Duration>,
    pub inline: Closure<bool>,
    pub inline_label: Closure<bool>,
    /// 控件档位写在字段外壳的 `data-kxed-size` 上，外壳内的输入框、面板与选项都按它取高度。
    pub size: Closure<Size>,
    pub wrapper_data: Closure<String>,
    pub visible: Closure<bool>,
    /// 本地联动条件：字段总是渲染，由字段根的 `x-show` 在浏览器切换，服务端按同一条件校验与排除提交面。
    pub visible_when: Option<Condition>,
    pub alpine: Vec<(Closure<String>, Closure<String>)>,
    /// 敏感字段不进 store 快照也不带 restore 标记：一次重挂就会把明文写进 DOM，再经浏览器脏值回传灌回 field_store。
    pub sensitive: bool,
    pub assets: Assets,
    pub rules: Vec<Rule>,
    pub(crate) constraints: Vec<FieldConstraint>,
    /// 远程选项的 query：`FormState::options` 按它取一页选项写进 `<name>:options`。
    pub options_procedure: Option<&'static str>,
    pub options_trigger: OptionsTrigger,
    pub(crate) remote_options_loader:
        Option<crate::sdui::fields::remote_options::RemoteOptionsLoader>,
    pub(crate) clear_when_not_in_options: bool,
    #[cfg(feature = "fly")]
    pub(crate) async_options: Option<crate::sdui::fields::select::AsyncOptionsLoader>,
    #[cfg(feature = "fly")]
    pub(crate) async_options_needs_state: bool,
    pub reactivity: FieldReactivity,
    pub validation_attribute: Option<Closure<String>>,
    pub validation_messages: BTreeMap<&'static str, Closure<String>>,
    pub dehydrate: Dehydrate,
    /// 展示格式化：`bind` 取到值之后应用，值来自 store 还是 default 都生效。
    pub format_state: Option<Closure<String>>,
    pub after_state_hydrated: Option<Closure<String>>,
    /// 选项类字段当前可选的取值。设置后渲染、校验与提交面只认其中的取值，其余按未选处理。
    pub(crate) option_values: Option<Closure<Vec<String>>>,
    /// 选项类字段的取值与选项文字，派生详情据此显示文字而不是取值。不影响渲染、校验与提交面。
    pub(crate) option_labels: Option<Closure<Vec<(String, String)>>>,
    pub slots: FieldSlots,
    pub column_span: ColumnSpan,
    pub copyable: Closure<bool>,
    pub copy_label: Closure<String>,
    /// 容器字段的子字段来源，批量 validator 与 dehydrator 据此逐条执行子字段声明。
    pub(crate) nested: Option<NestedRender>,
    /// 容器字段的模板行收集入口，用于在空表单或新增/复制行时收集行内异步选项与自声明联动。
    pub(crate) template_nested: Option<NestedRender>,
    pub(crate) container_kind: Option<ContainerKind>,
    pub(crate) derived_entry: DerivedEntryKind,
}

impl Field {
    /// 五个 `remote` 的共同入口：名字同时登记给页面注册时的启动核对。
    pub(crate) fn bind_options(&mut self, procedure: &'static str) {
        crate::sdui::record_procedure_use(procedure, crate::sdui::ProcedureUsage::Options);
        self.options_procedure = Some(procedure);
    }

    /// 外部唯一的构造入口：`kind` 决定控件默认 class，`ElementKind::input_control` 声明的槽位会先叠加 `ElementKind::INPUT` 基类。
    pub fn new(name: impl IntoClosure<String>, kind: ElementKind) -> Self {
        let base = kind.has_input_base().then_some(ElementKind::INPUT);
        let derived_entry = if kind == ElementKind::CHECKBOX || kind == ElementKind::TOGGLE {
            DerivedEntryKind::Boolean
        } else {
            DerivedEntryKind::Text
        };
        let container_kind = if kind == ElementKind::REPEATER {
            Some(ContainerKind::Repeater)
        } else if kind == ElementKind::BUILDER {
            Some(ContainerKind::Builder)
        } else {
            None
        };
        Self {
            name: name.into_closure(),
            state: None,
            label: None,
            hidden_label: Closure::value(false),
            helper_text: None,
            hint: None,
            error: None,
            tooltip: None,
            attributes: base
                .into_iter()
                .chain([kind])
                .fold(AttrBag::new(), |attributes, kind| {
                    attributes.class(kind.default_classes())
                }),
            extra_classes: Vec::new(),
            extra_attributes: Vec::new(),
            extra_input_attributes: Vec::new(),
            required: Closure::value(false),
            mark_as_required: None,
            disabled: Closure::value(false),
            readonly: Closure::value(false),
            autofocus: Closure::value(false),
            placeholder: None,
            prefix: None,
            suffix: None,
            live: None,
            debounce: Closure::value(Duration::from_millis(150)),
            inline: Closure::value(false),
            inline_label: Closure::value(false),
            size: Closure::value(Size::Sm),
            wrapper_data: Closure::value("{}".to_string()),
            visible: Closure::value(true),
            visible_when: None,
            alpine: Vec::new(),
            sensitive: false,
            assets: Assets::default(),
            rules: Vec::new(),
            constraints: Vec::new(),
            options_procedure: None,
            options_trigger: OptionsTrigger::Search,
            remote_options_loader: None,
            clear_when_not_in_options: false,
            #[cfg(feature = "fly")]
            async_options: None,
            #[cfg(feature = "fly")]
            async_options_needs_state: false,
            reactivity: FieldReactivity::default(),
            validation_attribute: None,
            validation_messages: BTreeMap::new(),
            dehydrate: Dehydrate::default(),
            format_state: None,
            after_state_hydrated: None,
            option_values: None,
            option_labels: None,
            slots: FieldSlots::default(),
            column_span: ColumnSpan::default(),
            copyable: Closure::value(false),
            copy_label: crate::sdui::i18n::msg("sdui-copy"),
            nested: None,
            template_nested: None,
            container_kind,
            derived_entry,
        }
    }

    /// 追加一批固定选项的取值与文字，多次声明选项时累加。
    pub(crate) fn label_options<'o>(
        &mut self,
        options: impl IntoIterator<Item = (&'o Closure<String>, &'o Closure<String>)>,
    ) {
        let declared = self.option_labels.take();
        let added: Vec<_> = options
            .into_iter()
            .map(|(value, label)| (value.clone(), label.clone()))
            .collect();
        self.option_labels = Some(Closure::new(move |ctx| {
            let mut labels = declared
                .as_ref()
                .map(|labels| labels.get(ctx))
                .unwrap_or_default();
            labels.extend(
                added
                    .iter()
                    .map(|(value, label)| (value.get(ctx), label.get(ctx))),
            );
            labels
        }));
    }

    /// 校验与错误文案里字段的称呼：`validation_attribute` 优先，其次 label，最后字段名。
    pub fn attribute_name(&self, ctx: &ClosureCtx<'_>) -> String {
        self.validation_attribute
            .as_ref()
            .or(self.label.as_ref())
            .map(|closure| closure.get(ctx))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| self.name.get(ctx))
    }

    /// 解析后的必填状态：`required` 与任何隐含必填的规则任一成立即为真。
    pub fn is_required(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.required.get(ctx) || self.rules.iter().any(|rule| rule.requires_value(ctx))
    }

    /// 字段此刻是否可见：`visible` 与 `visible_when` 同时成立。校验与提交面以它为准；只有 `visible` 为假的字段不渲染，`visible_when` 为假的字段仍在页面里，只是被藏起。
    pub fn is_visible(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx)
            && self
                .visible_when
                .as_ref()
                .is_none_or(|when| when.matches(ctx))
    }

    /// 解析后的禁用状态：自身禁用，或所在的 Repeater、Builder 条目随外层禁用。
    pub(crate) fn is_disabled(&self, ctx: &ClosureCtx<'_>) -> bool {
        ctx.lock() == Some(false) || self.disabled.get(ctx)
    }

    /// 解析后的只读状态：自身只读，或所在的条目随外层只读。
    pub(crate) fn is_readonly(&self, ctx: &ClosureCtx<'_>) -> bool {
        ctx.lock() == Some(true) || self.readonly.get(ctx)
    }

    /// 控件可以编辑：既不禁用也不只读。为假时组合字段不渲染增删、排序、复制与移除按钮。
    pub(crate) fn is_interactive(&self, ctx: &ClosureCtx<'_>) -> bool {
        !self.is_disabled(ctx) && !self.is_readonly(ctx)
    }

    pub(crate) fn lock_items<'a>(
        &self,
        ctx: &ClosureCtx<'_>,
        items: ClosureCtx<'a>,
    ) -> ClosureCtx<'a> {
        items.locked_by(self.is_disabled(ctx), self.is_readonly(ctx))
    }

    /// 是否渲染 label 星号：`mark_as_required` 未显式设置时跟随 `is_required`。
    pub fn is_marked_required(&self, ctx: &ClosureCtx<'_>) -> bool {
        match &self.mark_as_required {
            Some(marked) => marked.get(ctx),
            None => self.is_required(ctx),
        }
    }
}

/// 未声明 label 时由名字推导的默认称呼，字段、infolist entry 与表格列共用同一种拼法。
pub(crate) fn humanize(name: &str) -> String {
    let words = name.replace(['_', '-', '.'], " ");
    let mut characters = words.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}
