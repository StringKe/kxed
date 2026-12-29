//! 控件元素的属性装配。规则声明的 HTML 约束、必填状态、无障碍关联、live 绑定与 restore 标记都在这里落到同一个 `AttrBag` 上。

use super::{PreparedField, apply_attrs, resolved};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{AttrBag, AttrBagExt};

/// 选择类控件的种类。浏览器不认这些控件的 `readonly`，只读时仍可聚焦，改带 `data-kxed-readonly`；ARIA 只允许 checkbox、switch、select 与 slider 带 `aria-readonly`，由种类决定带不带。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceControlKind {
    Checkbox,
    Switch,
    Select,
    Slider,
    Radio,
    Color,
}

impl ChoiceControlKind {
    const fn allows_aria_readonly(self) -> bool {
        matches!(
            self,
            Self::Checkbox | Self::Switch | Self::Select | Self::Slider
        )
    }
}

/// 字段只读时控件怎样表达：文本类原生控件认 HTML `readonly`，选择类控件只打标记，由首屏脚本取消改值动作。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Readonly {
    Attribute,
    Marked { announce: bool },
}

impl From<ChoiceControlKind> for Readonly {
    fn from(kind: ChoiceControlKind) -> Self {
        Self::Marked {
            announce: kind.allows_aria_readonly(),
        }
    }
}

impl PreparedField<'_> {
    /// 控件元素应该带的全部属性：默认 class、规则约束、required/disabled/readonly、aria 关联、字段绑定与 restore 标记，自定义字段直接 `..attrs` 展开即可。浏览器不认选择类控件的 `readonly`，它们改用 [`Self::choice_control_attributes`]。
    pub fn control_attributes(&self) -> AttrBag {
        let attributes =
            self.control_attributes_at(self.wire_target(&self.name), Readonly::Attribute);
        self.client_rules(attributes)
    }

    /// 选择类原生控件（checkbox、radio、select、range、color）的属性：只读时带 `data-kxed-readonly` 且仍可聚焦，不出 bind 与 restore，`aria-readonly` 按 `kind` 决定。
    pub fn choice_control_attributes(&self, kind: ChoiceControlKind) -> AttrBag {
        let attributes = self.control_attributes_at(self.wire_target(&self.name), kind.into());
        self.client_rules(attributes)
    }

    /// 字段的值载体带上 `data-livecell-rules`，浏览器据此先行校验。只有写字段自身路径的载体需要，子控件（指向其他 store key 的 `*_for` 变体）不带。
    fn client_rules(&self, attributes: AttrBag) -> AttrBag {
        match self.field.client_rules(&self.ctx()) {
            Some(rules) => attributes.data("livecell-rules", rules),
            None => attributes,
        }
    }

    /// `control_attributes` 的变体，把字段绑定与 restore 标记指向另一个 store key，供 repeater 这类一个字段渲染多个子控件的组件使用。`field:` 目标同样按条目身份寻址。
    pub fn control_attributes_for(&self, target: impl Into<String>) -> AttrBag {
        let target = self.resolve_target(target.into());
        self.control_attributes_at(target, Readonly::Attribute)
    }

    /// `choice_control_attributes` 指向另一个 store key 的变体，权限矩阵这类每个子控件绑不同 key 的选择类字段用它。
    pub fn choice_control_attributes_for(
        &self,
        target: impl Into<String>,
        kind: ChoiceControlKind,
    ) -> AttrBag {
        let target = self.resolve_target(target.into());
        self.control_attributes_at(target, kind.into())
    }

    /// `control_attributes_for` 的变体。`path` 已由集合的 `ItemPaths` 换成条目身份，
    /// 这里跳过 `resolve_target`，避免逐行扫整个数组。
    pub(crate) fn control_attributes_for_resolved(&self, path: &str) -> AttrBag {
        self.control_attributes_at(format!("field:{path}"), Readonly::Attribute)
    }

    fn resolve_target(&self, target: String) -> String {
        match target.strip_prefix("field:") {
            Some(name) => self.wire_target(name),
            None => target,
        }
    }

    fn control_attributes_at(&self, target: String, as_readonly: Readonly) -> AttrBag {
        let ctx = self.ctx();
        let mut attributes = self.field.attributes.clone();
        for class in &self.field.extra_classes {
            attributes = attributes.class(class.get(&ctx));
        }
        attributes = self.rule_attributes(attributes);
        let readonly = self.field.is_readonly(&ctx);
        let disabled = self.field.is_disabled(&ctx);
        if self.field.is_required(&ctx) {
            attributes = attributes.aria("required", "true");
            // 浏览器校验会因用户改不了的空勾选拦下提交；禁用与文本类只读控件本来就不参与校验。
            if disabled || !readonly || as_readonly == Readonly::Attribute {
                attributes = attributes.boolean("required", true);
            }
        }
        if disabled {
            attributes = attributes.boolean("disabled", true);
        }
        match as_readonly {
            Readonly::Attribute if readonly => attributes = attributes.boolean("readonly", true),
            Readonly::Marked { announce } if readonly && !disabled => {
                attributes = attributes.data("kxed-readonly", "true");
                if announce {
                    attributes = attributes.aria("readonly", "true");
                }
            }
            _ => {}
        }
        if self.field.autofocus.get(&ctx) {
            attributes = attributes.boolean("autofocus", true);
        }
        if let Some(placeholder) = resolved(&self.field.placeholder, &ctx) {
            attributes = attributes.attr("placeholder", placeholder);
        }
        attributes = self.accessibility(attributes, &ctx);
        // 只读的选择类控件与只读集合里的子字段同禁用一样，不给浏览器写入面。
        let inert =
            disabled || (readonly && (as_readonly != Readonly::Attribute || ctx.lock().is_some()));
        attributes = self.wire(attributes, &ctx, inert, target);
        for (directive, expression) in &self.field.alpine {
            attributes = attributes.attr(directive.get(&ctx), expression.get(&ctx));
        }
        apply_attrs(attributes, &self.field.extra_input_attributes, &ctx)
    }

    fn rule_attributes(&self, mut attributes: AttrBag) -> AttrBag {
        for rule in &self.field.rules {
            for (name, value) in rule.html_attributes() {
                attributes = attributes.attr(name, value);
            }
        }
        attributes
    }

    /// 值载体与可聚焦元素分开的下拉触发器：必填、出错与说明要另外挂到触发器上。
    pub(crate) fn combobox_attributes(&self, mut attributes: AttrBag) -> AttrBag {
        let ctx = self.ctx();
        if self.field.is_required(&ctx) {
            attributes = attributes.aria("required", "true");
        }
        self.accessibility(attributes, &ctx)
    }

    /// 出错状态与说明关联。滑块拇指只用这一项：`slider` 角色不认 `aria-required`。
    pub(crate) fn accessibility(&self, mut attributes: AttrBag, ctx: &ClosureCtx<'_>) -> AttrBag {
        if resolved(&self.field.error, ctx).is_some() {
            attributes = attributes.aria("invalid", "true");
        }
        let described = self.described_by(ctx);
        if described.is_empty() {
            return attributes;
        }
        attributes.aria("describedby", described.join(" "))
    }

    /// 控件 `aria-describedby` 的 id 列表：error、helper，再加字段说明。tooltip 与它们共用这一个属性，选项自己另有说明的字段（ToggleButtons）在这份列表后追加，直接覆写会把已有关联挤掉。
    pub(crate) fn described_by(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let mut described = Vec::new();
        if resolved(&self.field.error, ctx).is_some() {
            described.push(format!("{}-error", self.name));
        }
        if resolved(&self.field.helper_text, ctx).is_some() {
            described.push(format!("{}-helper", self.name));
        }
        if resolved(&self.field.tooltip, ctx).is_some() {
            described.push(self.tooltip_panel_id());
        }
        described
    }

    fn wire(
        &self,
        mut attributes: AttrBag,
        ctx: &ClosureCtx<'_>,
        inert: bool,
        target: String,
    ) -> AttrBag {
        if let Some(live) = &self.field.live {
            attributes = attributes
                .data("livecell-model", target.clone())
                .data("livecell-events", live.events());
            attributes = if let Some(milliseconds) = live.throttle_ms() {
                attributes.data("livecell-throttle", milliseconds.to_string())
            } else {
                attributes.data(
                    "livecell-debounce",
                    self.field.debounce.get(ctx).as_millis().to_string(),
                )
            };
            if let Some(transport) = live.transport() {
                attributes = attributes.data(
                    "livecell-transport",
                    match transport {
                        crate::CommandTransport::Http => "post",
                        crate::CommandTransport::Websocket => "websocket",
                    },
                );
            }
        } else if !inert {
            // 非 live 字段的值随下一次动作批次送达，与 recovery 无关；敏感字段同样要提交，所以排在敏感分支之前。
            attributes = attributes.data("livecell-bind", target.clone());
        }
        if self.field.sensitive {
            crate::sdui::store::sensitive::mark(&self.name);
            return attributes;
        }
        // disabled 控件在 devtools 里可以被改回可编辑，带 restore 标记等于把它变成写入面；服务端一侧由 `Field::dehydrated` 同时把它挡在提交面之外。
        if ctx.is_recovery_enabled() && !inert {
            attributes = attributes.data("livecell-restore", target);
        }
        attributes
    }
}
