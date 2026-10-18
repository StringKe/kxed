//! Popconfirm：贴着触发按钮弹出的轻量确认。触发按钮本身不带任何 wire 属性，结构化 call
//! 只挂在确认按钮上，因此点一下触发按钮不会执行动作；面板在动作成功完成后才收起。

use super::{overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::actions::chrome::ActionChrome;
use crate::schema::{Closure, ClosureCtx, Color, IntoClosure, SchemaComponent};
use crate::{Button, Html, HtmlDiv, HtmlP, ToHtml};
use serde_json::Value;

const PANEL_REF: &str = "kxedPopconfirmPanel";
const TRIGGER_REF: &str = "kxedPopconfirmTrigger";
const CANCEL_REF: &str = "kxedPopconfirmCancel";
const STATE: &str =
    "kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})";

pub struct Popconfirm {
    chrome: ActionChrome,
    action: Closure<String>,
    key: Option<Closure<String>>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
    title: Closure<String>,
    description: Option<Closure<String>>,
    confirm_label: Closure<String>,
    cancel_label: Closure<String>,
    confirm_color: Closure<Color>,
    placement: OverlayPlacement,
}

impl Popconfirm {
    /// `action` 是确认后调用的服务端动作名。
    pub fn make(action: impl IntoClosure<String>) -> Self {
        let action = action.into_closure();
        Self {
            chrome: ActionChrome::new(action.clone()),
            action,
            key: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            title: crate::i18n::msg("sdui-popconfirm-title"),
            description: None,
            confirm_label: crate::i18n::msg("sdui-confirm"),
            cancel_label: crate::i18n::msg("sdui-cancel"),
            confirm_color: Closure::value(Color::Danger),
            placement: OverlayPlacement::Top,
        }
    }

    /// 页面上的唯一标识，决定面板 id 与 morph 身份。默认取动作名；同一动作在一页出现多次
    /// （例如每行一个删除）时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn arguments(mut self, arguments: impl IntoIterator<Item = Value>) -> Self {
        self.arguments = Closure::value(arguments.into_iter().collect());
        self
    }

    pub fn arguments_with(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.arguments = arguments.into_closure();
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.metadata = metadata.into_closure();
        self
    }

    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = title.into_closure();
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    pub fn confirm_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.confirm_label = label.into_closure();
        self
    }

    pub fn cancel_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.cancel_label = label.into_closure();
        self
    }

    /// 确认按钮颜色，默认 `Color::Danger`；非破坏性确认改用 `Color::Primary`。
    pub fn confirm_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.confirm_color = color.into_closure();
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }

    pub(crate) fn action_name(&self, context: &ClosureCtx<'_>) -> String {
        self.action.get(context)
    }

    fn panel(&self, context: &ClosureCtx<'_>, token: &str, action: &str) -> HtmlDiv {
        let title_id = format!("kxed-popconfirm-{token}-title");
        let description_id = format!("kxed-popconfirm-{token}-description");
        let mut panel = HtmlDiv::new()
            .id(format!("kxed-popconfirm-{token}"))
            .class("kxed-overlay-panel kxed-popconfirm-panel")
            .data("placement", self.placement.token())
            .role("alertdialog")
            .aria("labelledby", &title_id)
            .tabindex(-1)
            .attr("x-ref", PANEL_REF)
            .attr("x-show", "open")
            .attr("x-cloak", "")
            .attr("x-on:keydown.tab", "trap($event)");
        for (name, value) in ANCHORED_TRANSITION {
            panel = panel.attr(name, value);
        }
        panel = panel.child(
            HtmlP::new()
                .id(&title_id)
                .class("kxed-popconfirm-title")
                .child(Html::text(&self.title.get(context))),
        );
        if let Some(description) = &self.description {
            panel = panel.aria("describedby", &description_id).child(
                HtmlP::new()
                    .id(&description_id)
                    .class("kxed-popconfirm-description")
                    .child(Html::text(&description.get(context))),
            );
        }
        let cancel = Button::make(self.cancel_label.get(context))
            .color(Color::Default)
            .outlined()
            .size(crate::Size::Sm)
            .alpine("x-ref", CANCEL_REF)
            .alpine("x-on:click", "dismiss()");
        let confirm = Button::make(self.confirm_label.get(context))
            .color(self.confirm_color.get(context))
            .size(crate::Size::Sm)
            .action(action.to_string())
            .arguments(self.arguments.get(context))
            .metadata(self.metadata.get(context));
        panel.child(
            HtmlDiv::new()
                .class("kxed-popconfirm-actions")
                .child(cancel.render_with_context(context))
                .child(confirm.render_with_context(context)),
        )
    }
}

impl SchemaComponent for Popconfirm {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        if !self.chrome.is_rendered(context) {
            return Html::default();
        }
        let action = self.action.get(context);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| action.clone(), |key| key.get(context));
        let token = state_key(&key, "popconfirm");
        let action_json = serde_json::to_string(&action).expect("action name serializes");
        // 打开时把焦点放在取消上：确认是破坏性动作，回车不能直接执行它。
        let tooltip_key = format!("kxed-popconfirm-{token}-tooltip");
        let mut trigger = Button::from_chrome(self.chrome.clone())
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-on:click", format!("toggle('{CANCEL_REF}')"))
            .alpine("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .extra_attribute("aria-controls", format!("kxed-popconfirm-{token}"));
        if let Some(id) = self.chrome.dropdown_tooltip_id(context, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        let popconfirm = HtmlDiv::new()
            .class("kxed-overlay-anchor kxed-popconfirm")
            .data("livecell-key", format!("popconfirm:{token}"))
            .attr("x-data", STATE)
            // 点到外部的可聚焦元素时焦点已经过去，不抢回；只有焦点丢到 body 或仍在面板里才还给触发按钮。
            .attr("x-on:click.outside", "release()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr(
                "x-on:kxed:message-completed.dot.window",
                format!("completed($event, {action_json})"),
            )
            .child(trigger.render_control(context))
            .child(self.panel(context, &token, &action))
            .to_html()
            .style(overlay_style())
            .with_assets(&self.chrome.assets);
        self.chrome
            .with_dropdown_tooltip(context, &tooltip_key, popconfirm)
    }
}

crate::action_chrome_builders!(Popconfirm);
crate::action_control_builders!(Popconfirm);
