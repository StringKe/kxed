//! action：一次命名调用加上它的全部外观、授权与确认配置。渲染成一个按钮，需要 modal 开合状态时再套一层 Alpine 作用域，把确认框与触发点放进同一个 `$refs` 域。

use super::builders::action_builders;
use super::chrome::ActionChrome;
use super::keybinding::TRIGGER_REF;
use super::modal::{Modal, OPEN_EXPRESSION};
use super::scope::Scope;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaSource};
use crate::sdui::{Button, Lazy, RenderSink};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone)]
pub struct Action {
    name: Closure<String>,
    chrome: ActionChrome,
    modal: Option<Modal>,
    key: Option<Closure<String>>,
    arguments: Closure<Vec<Value>>,
    metadata: Closure<Value>,
    pub(super) call: Option<ProcedureCall>,
    pending_input: Option<Closure<Value>>,
    pending_success: Option<Closure<String>>,
    /// 写过 `.arguments` 或 `.metadata`：与 `.run` 互斥，`ActionSet` 收入时拒绝。
    pub(super) wired: bool,
    /// 动作所属的记录投影，渲染时经 `ClosureCtx::record` 交给按钮与弹窗。
    record: Option<Arc<Value>>,
}

/// `.run` 绑定的 procedure 与页面动作的 input、成功文案。
#[derive(Clone)]
pub(crate) struct ProcedureCall {
    pub(crate) procedure: &'static str,
    pub(crate) input: Option<Closure<Value>>,
    pub(crate) success: Option<Closure<String>>,
}

impl Action {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            chrome: ActionChrome::new(crate::sdui::i18n::msg("sdui-action")),
            modal: None,
            key: None,
            arguments: Closure::value(Vec::new()),
            metadata: Closure::value(Value::Object(Default::default())),
            call: None,
            pending_input: None,
            pending_success: None,
            wired: false,
            record: None,
        }
    }

    /// 点击时经 [`crate::sdui::ActionSet`] 调用这个 procedure：能不能做、input 是否合法与写什么都由它决定，没有权限的行不渲染按钮；行 key 与 modal 字段并入 input，不采信按钮上的参数。
    pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
        self.refuse_mixing(".run");
        let procedure = procedure.into();
        crate::sdui::record_procedure_use(procedure, crate::sdui::ProcedureUsage::Action);
        self.call = Some(ProcedureCall {
            procedure,
            input: self.pending_input.take(),
            success: self.pending_success.take(),
        });
        self
    }

    /// `.run` 的 input 由 `ActionSet` 构造，与按钮自带的 `.arguments`、`.metadata` 是两条互斥的路，同时写在构造时就失败。
    fn refuse_mixing(&self, adding: &str) {
        let mixed = match adding {
            ".run" => self.wired,
            _ => self.call.is_some(),
        };
        if mixed {
            panic!(
                "action `{}` mixes .run with .arguments or .metadata (adding {adding})",
                self.name.get(&ClosureCtx::empty())
            );
        }
    }

    /// 页面动作的 input，缺省空对象；行动作与批量动作的 input 由 `ActionSet` 构造。可在 `.run(...)` 前后任意顺序调用。
    pub fn input(mut self, input: impl IntoClosure<Value>) -> Self {
        let input = input.into_closure();
        if let Some(call) = &mut self.call {
            call.input = Some(input);
        } else {
            self.pending_input = Some(input);
        }
        self
    }

    /// 成功通知的文案，缺省是「`<label>`已完成」。可在 `.run(...)` 前后任意顺序调用。
    pub fn success(mut self, text: impl IntoClosure<String>) -> Self {
        let text = text.into_closure();
        if let Some(call) = &mut self.call {
            call.success = Some(text);
        } else {
            self.pending_success = Some(text);
        }
        self
    }

    pub(crate) fn is_danger(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.color.get(ctx) == crate::sdui::schema::Color::Danger
    }

    /// `success` 的清晰别名，避免与语义色命名混淆。
    pub fn success_message(self, text: impl IntoClosure<String>) -> Self {
        self.success(text)
    }

    pub(crate) fn name_with(&self, ctx: &ClosureCtx<'_>) -> String {
        self.name.get(ctx)
    }

    pub(crate) fn chrome(&self) -> &ActionChrome {
        &self.chrome
    }

    pub(crate) fn chrome_mut(&mut self) -> &mut ActionChrome {
        &mut self.chrome
    }

    /// 应用层组合动作时绑定实际事件，外观与 modal 配置可以独立复用。
    pub fn action(mut self, name: impl IntoClosure<String>) -> Self {
        self.name = name.into_closure();
        self
    }

    /// 本 action 在页面上的唯一标识，同时是 modal 表单的 store 命名段。默认取动作名，同一个动作在一页里出现多次时必须给出不同的 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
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

    /// `ActionSet` 给行动作写入行 key 参数，不算应用自己的 `.arguments`。
    pub(crate) fn row_arguments(mut self, arguments: impl IntoClosure<Vec<Value>>) -> Self {
        self.arguments = arguments.into_closure();
        self
    }

    pub(crate) fn resolved_wire(mut self, arguments: Vec<Value>, metadata: Value) -> Self {
        self.arguments = Closure::value(arguments);
        self.metadata = Closure::value(metadata);
        self
    }

    pub(crate) fn fills_from_record(&self) -> bool {
        self.modal.as_ref().is_some_and(Modal::fills_from_record)
    }

    /// 本 action 的 key。handler 用它配合 `modal_field` 拼出 modal 表单的 field path。
    pub fn resolved_key(&self, ctx: &ClosureCtx<'_>) -> String {
        match &self.key {
            Some(key) => key.get(ctx),
            None => self.name.get(ctx),
        }
    }

    /// modal 表单的 schema，没有 modal 时为 `None`。handler 据此派生 `Validator` 与 `Dehydrator`。
    pub fn modal_form(&self) -> Option<SchemaSource> {
        self.modal
            .as_ref()
            .map(|modal| modal.schema_source().clone())
    }

    #[cfg(feature = "fly")]
    pub(crate) fn is_slide_over(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.modal
            .as_ref()
            .is_some_and(|modal| modal.is_slide_over(ctx))
    }

    /// 当前行/页上下文下是否需要渲染此动作（`visible`/`hidden` 判定）。
    #[cfg(feature = "fly")]
    pub(crate) fn is_rendered(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.chrome.is_rendered(ctx)
    }

    #[cfg(feature = "fly")]
    pub(crate) fn with_record(mut self, record: Arc<Value>) -> Self {
        self.record = Some(record);
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn map_modal(mut self, f: impl FnOnce(Modal) -> Modal) -> Self {
        let modal = self.modal.take().unwrap_or_default();
        self.modal = Some(f(modal));
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn with_local_choices(mut self) -> Self {
        self.modal = self.modal.map(Modal::with_local_choices);
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn bound_record(&self) -> Option<Arc<Value>> {
        self.record.clone()
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let bound;
        let ctx = match &self.record {
            Some(record) => {
                bound = ctx.for_action_record(record);
                &bound
            }
            None => ctx,
        };
        if !self.chrome.is_rendered(ctx) {
            return;
        }
        let name = self.name.get(ctx);
        let arguments = self.arguments.get(ctx);
        let metadata = self.metadata.get(ctx);
        let shortcut = self.chrome.shortcut_bindings();
        let hint = shortcut.as_ref().and(self.chrome.keybinding_hint());
        let mut trigger = Button::from_chrome(self.chrome.clone());
        if let Some(bindings) = &shortcut {
            crate::sdui::bundles::push_ui_extras(sink);
            trigger = trigger.extra_attribute("data-livecell-shortcut", bindings.clone());
        }
        let Some(modal) = &self.modal else {
            let button = trigger.action(name).arguments(arguments).metadata(metadata);
            if hint.is_none() {
                button.render_with_context(ctx, sink);
                return;
            }
            Scope::new(None).keyboard(hint).wrap(sink, |sink| {
                button.render_with_context(ctx, sink);
            });
            return;
        };
        let key = self.resolved_key(ctx);
        if modal.is_slide_over(ctx) {
            modal.render_slide_over_with_context(
                ctx,
                &self.chrome,
                shortcut,
                hint,
                &key,
                &name,
                &self.chrome.label_text(ctx),
                arguments,
                metadata,
                sink,
            );
            return;
        }
        let tooltip_key = format!("action-{key}");
        let mut trigger = trigger
            .alpine("x-ref", TRIGGER_REF)
            .alpine("x-bind:aria-expanded", "open ? 'true' : 'false'")
            .extra_attribute("aria-haspopup", "dialog")
            .alpine("x-on:click", OPEN_EXPRESSION);
        // 对话框开着时说明由 overlay.css 按 aria-expanded 藏起，不压在遮罩上。
        if let Some(id) = self.chrome.dropdown_tooltip_id(ctx, &tooltip_key) {
            trigger = trigger.extra_attribute("aria-describedby", id);
        }
        let label = self.chrome.label_text(ctx);
        let trigger_color = self.chrome.color.get(ctx);
        self.chrome.wrap_dropdown_tooltip(
            ctx,
            &tooltip_key,
            Lazy(|sink: &mut RenderSink<'_>| {
                Scope::new(Some(modal.scope_state(ctx, &key)))
                    .key(&key)
                    .keyboard(hint.clone())
                    .wrap(sink, |sink| {
                        sink.render(trigger.control(ctx));
                        modal.render_with_context(
                            ctx,
                            trigger_color,
                            &key,
                            &name,
                            &label,
                            arguments.clone(),
                            metadata.clone(),
                            sink,
                        );
                    });
            }),
            sink,
        );
    }
}

action_builders!(Action);

#[cfg(test)]
mod order_tests {
    use super::Action;
    use crate::sdui::ClosureCtx;
    use serde_json::json;

    #[test]
    fn input_and_success_work_before_or_after_run() {
        let before = Action::make("ban")
            .input(json!({"force": true}))
            .success_message("Banned")
            .run("users.ban");
        let call = before.call.as_ref().expect("call");
        assert_eq!(call.procedure, "users.ban");
        assert_eq!(
            call.input.as_ref().unwrap().get(&ClosureCtx::empty()),
            json!({"force": true})
        );
        assert_eq!(
            call.success.as_ref().unwrap().get(&ClosureCtx::empty()),
            "Banned"
        );

        let after = Action::make("ban")
            .run("users.ban")
            .input(json!({"force": false}))
            .success("Done");
        let call = after.call.as_ref().expect("call");
        assert_eq!(
            call.input.as_ref().unwrap().get(&ClosureCtx::empty()),
            json!({"force": false})
        );
        assert_eq!(
            call.success.as_ref().unwrap().get(&ClosureCtx::empty()),
            "Done"
        );
    }
}
