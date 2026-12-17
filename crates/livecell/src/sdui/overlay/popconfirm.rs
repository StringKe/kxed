//! Popconfirm：贴着触发按钮弹出的轻量确认。触发按钮本身不带任何 wire 属性，结构化 call 只挂在确认按钮上，因此点一下触发按钮不会执行动作；面板在动作成功完成后才收起。

use super::{overlay_style, state_key, OverlayPlacement, ANCHORED_TRANSITION};
use crate::sdui::actions::chrome::ActionChrome;
use crate::sdui::actions::ProcedureCall;
use crate::sdui::schema::{Closure, ClosureCtx, Color, IntoClosure};
use crate::sdui::widgets::css_length;
use crate::sdui::{
    push_assets, push_style, AttrBag, AttrBagExt, Button, Lazy, RenderSink, RenderSsr,
};
use serde_json::Value;

const PANEL_REF: &str = "kxedPopconfirmPanel";
const TRIGGER_REF: &str = "kxedPopconfirmTrigger";
const CANCEL_REF: &str = "kxedPopconfirmCancel";
const STATE: &str =
    "kxedDisclosure({trigger: 'kxedPopconfirmTrigger', panel: 'kxedPopconfirmPanel'})";

/// 就地确认气泡，只用于低风险、可轻易撤销的操作；破坏性或需要填内容的操作用 Modal 确认，规则见 SDUI-LAYOUT.md「操作按钮的颜色与二次确认」。
#[derive(Clone)]
pub struct Popconfirm {
    pub(crate) chrome: ActionChrome,
    pub(crate) call: Option<ProcedureCall>,
    wired: bool,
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
    width: Option<String>,
}

impl Popconfirm {
    #[cfg(feature = "fly")]
    pub(crate) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.color.get(ctx) == Color::Danger || self.confirm_color.get(ctx) == Color::Danger
    }

    /// `action` 是确认后调用的服务端动作名。
    pub fn make(action: impl IntoClosure<String>) -> Self {
        let action = action.into_closure();
        Self {
            chrome: ActionChrome::new(action.clone()),
            call: None,
            wired: false,
            action,
            key: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            title: crate::sdui::i18n::msg("sdui-popconfirm-title"),
            description: None,
            confirm_label: crate::sdui::i18n::msg("sdui-confirm"),
            cancel_label: crate::sdui::i18n::msg("sdui-cancel"),
            confirm_color: Closure::value(Color::Danger),
            placement: OverlayPlacement::Top,
            width: None,
        }
    }

    /// 页面上的唯一标识，决定面板 id 与 morph 身份。默认取动作名；同一动作在一页出现多次（例如每行一个删除）时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    /// 确认后经 [`crate::sdui::ActionSet`] 调用这个 procedure，与 `Action::run` 同一条路：放行、input 与成功通知都由 `ActionSet` 处理。
    pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
        self.refuse_mixing(".run");
        let procedure = procedure.into();
        crate::sdui::record_procedure_use(procedure, crate::sdui::ProcedureUsage::Action);
        self.call = Some(ProcedureCall {
            procedure,
            input: None,
            success: None,
        });
        self
    }

    /// 成功通知的文案，缺省是「`<label>`已完成」；只对 `.run` 生效。
    pub fn success(mut self, text: impl IntoClosure<String>) -> Self {
        if let Some(call) = &mut self.call {
            call.success = Some(text.into_closure());
        }
        self
    }

    pub fn arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.refuse_mixing(".arguments");
        self.arguments = arguments.into_closure();
        self.wired = true;
        self
    }

    pub fn metadata(mut self, metadata: impl IntoClosure<Value>) -> Self {
        self.refuse_mixing(".metadata");
        self.metadata = metadata.into_closure();
        self.wired = true;
        self
    }

    /// `.run` 的 input 由 `ActionSet` 构造，再写 `.arguments` 或 `.metadata` 是两条互斥的路，构造时就失败。
    fn refuse_mixing(&self, adding: &str) {
        let mixed = match adding {
            ".run" => self.wired,
            _ => self.call.is_some(),
        };
        if mixed {
            panic!(
                "popconfirm `{}` mixes .run with .arguments or .metadata (adding {adding})",
                self.action.get(&ClosureCtx::empty())
            );
        }
    }

    /// `ActionSet` 给行内确认写入行 key 参数与 key，不算应用自己的 `.arguments`。
    pub(crate) fn row_bound(
        mut self,
        key: impl IntoClosure<String>,
        arguments: impl IntoClosure<Vec<Value>>,
    ) -> Self {
        self.key = Some(key.into_closure());
        self.arguments = arguments.into_closure();
        self
    }

    pub(crate) fn resolved_wire(mut self, arguments: Vec<Value>, metadata: Value) -> Self {
        self.arguments = Closure::value(arguments);
        self.metadata = Closure::value(metadata);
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

    /// 确认按钮颜色，默认 `Color::Danger`；非破坏性确认可用 `Color::Primary`。
    pub fn confirm_color(mut self, color: impl IntoClosure<Color>) -> Self {
        self.confirm_color = color.into_closure();
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    /// 气泡面板宽度，写成 CSS 长度（如 `20rem`）。只放行数字加单位，其余取值被忽略；设置后不再受默认最小宽度约束。
    pub fn width(mut self, width: impl Into<String>) -> Self {
        let width = width.into();
        self.width = css_length(&width).map(str::to_owned);
        self
    }

    pub(crate) fn action_name(&self, ctx: &ClosureCtx<'_>) -> String {
        self.action.get(ctx)
    }

    fn write_panel(
        &self,
        ctx: &ClosureCtx<'_>,
        token: &str,
        action: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let ctx = &ctx.without_position();
        let title_id = format!("kxed-popconfirm-{token}-title");
        let description_id = format!("kxed-popconfirm-{token}-description");
        let description = self.description.as_ref().map(|d| d.get(ctx));
        let mut panel_attrs = AttrBag::new()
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
            panel_attrs = panel_attrs.attr(name, value);
        }
        if let Some(width) = &self.width {
            panel_attrs = panel_attrs.attr("style", format!("width:{width};min-width:0"));
        }
        if description.is_some() {
            panel_attrs = panel_attrs.aria("describedby", &description_id);
        }
        let cancel = Button::make(self.cancel_label.get(ctx))
            .variant_default()
            .alpine("x-ref", CANCEL_REF)
            .alpine("x-on:click", "dismiss()");
        let confirm = Button::make(self.confirm_label.get(ctx))
            .color(self.confirm_color.get(ctx))
            .action(action.to_string())
            .arguments(self.arguments.get(ctx))
            .metadata(self.metadata.get(ctx));

        let title = self.title.get(ctx);
        let actions = Lazy::new(|sink: &mut RenderSink<'_>| {
            cancel.render_with_context(ctx, sink);
            confirm.render_with_context(ctx, sink);
        });
        let description_id_ref = description_id.as_str();
        crate::view! {
            <div ..panel_attrs>
                <p id={title_id.as_str()} class="kxed-popconfirm-title">{title}</p>
                @if let Some(ref description) = description {
                    <p id={description_id_ref} class="kxed-popconfirm-description">{description}</p>
                }
                <div class="kxed-popconfirm-actions">{actions}</div>
            </div>
        }
        .render_to(sink);
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let action = self.action.get(ctx);
        let key = self
            .key
            .as_ref()
            .map_or_else(|| action.clone(), |key| key.get(ctx));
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
        if let Some(id) = self.chrome.dropdown_tooltip_id(ctx, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        let popconfirm_attrs = AttrBag::new()
            .class("kxed-overlay-anchor kxed-popconfirm")
            .data("livecell-key", format!("popconfirm:{token}"))
            .attr("x-data", STATE)
            // 点到外部的可聚焦元素时焦点已经过去，不抢回；只有焦点丢到 body 或仍在面板里才还给触发按钮。
            .attr("x-on:click.outside", "release()")
            .attr("x-on:keydown.escape", "escape($event)")
            .attr(
                "x-on:kxed:message-completed.dot.window",
                format!("completed($event, {action_json})"),
            );

        self.chrome.wrap_dropdown_tooltip(
            ctx,
            &tooltip_key,
            Lazy(|sink: &mut RenderSink<'_>| {
                let content = Lazy::new(|sink: &mut RenderSink<'_>| {
                    sink.render(trigger.control(ctx));
                    self.write_panel(ctx, &token, &action, sink);
                });
                let attrs_ref = &popconfirm_attrs;
                crate::view! {
                    <div ..attrs_ref>{content}</div>
                }
                .render_to(sink);
                push_style(sink, overlay_style());
                push_assets(sink, &self.chrome.assets);
            }),
            sink,
        );
    }
}

crate::sdui::schema::impl_schema_render!(Popconfirm);

crate::sdui::action_chrome_builders!(Popconfirm);
crate::sdui::action_hidden_label_builders!(Popconfirm);
crate::sdui::action_control_builders!(Popconfirm);
