//! 向导的四段 HTML：步骤条、当前面板、阻挡提示与前后动作。步骤条与动作都走 `$field.*`，runtime 直接消费，不惊动组件。

use super::status::finish_icon;
use super::{Progress, Step, StepStatus, StepsVariant, Wizard};
use crate::sdui::layouts::span::{effective_condition, style_attribute};
use crate::sdui::schema::nested::collecting;
use crate::sdui::schema::{ElementKind, Variant};
use crate::sdui::{AttrBag, AttrBagExt, ClosureCtx, Lazy, PreEscaped, RenderSink, RenderSsr};

impl Wizard {
    pub(super) fn render_step_list(
        &self,
        ctx: &ClosureCtx<'_>,
        steps: &[&Step],
        name: &str,
        dom: &str,
        progress: &Progress,
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .class(ElementKind::WIZARD_LIST.default_classes())
            .role("tablist");
        if self.vertical {
            attrs = attrs.aria("orientation", "vertical");
        }
        // 档位只写在步骤条上：写在根上会传进各步面板，改掉面板里搜索框与筛选这类控件的高度。
        let size = self.size.get(ctx).regular();
        if size != crate::sdui::Size::Md {
            attrs = attrs.data(crate::sdui::Size::DATA, size.name());
        }
        let target = ctx.item_path(name);
        let step_items = Lazy::new(|s: &mut RenderSink<'_>| {
            for (index, step) in steps.iter().enumerate() {
                let selected = index == progress.active;
                let status = step
                    .status
                    .as_ref()
                    .map_or_else(|| progress.status_of(index), |status| status.get(ctx));
                let mut btn_attrs = AttrBag::new()
                    .id(format!("{dom}-step-{index}"))
                    .class(ElementKind::WIZARD_STEP.default_classes())
                    .class(status.class())
                    .attr("type", "button")
                    .role("tab")
                    .aria("selected", selected.to_string())
                    .aria("controls", format!("{dom}-panel-{index}"));
                if selected {
                    btn_attrs = btn_attrs.aria("current", "step");
                }
                if let Some(condition) = &step.visible_when {
                    btn_attrs = condition.toggle(btn_attrs.attr("x-data", "{}"), ctx);
                    if !condition.matches_for_x_show(ctx) {
                        btn_attrs = btn_attrs.attr("style", "display:none");
                    }
                }
                btn_attrs = btn_attrs
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data(
                        "livecell-params",
                        params(&[target.as_str().into(), index.into()]),
                    )
                    .data("livecell-optimistic", "false")
                    // 换步会卸掉当前步的上传字段，之后的提交就看不到它还在传。
                    .data("kxed-await-upload", "");
                let status_label = self.status_labels.get(status, ctx);
                let btn_body = Lazy::new(|s2: &mut RenderSink<'_>| {
                    self.render_indicator(ctx, step, index, status, s2);
                    self.render_step_text(ctx, step, &status_label, s2);
                });
                crate::view! {
                    <button ..btn_attrs>{btn_body}</button>
                }
                .render_to(s);
            }
        });
        crate::view! {
            <div ..attrs>{step_items}</div>
        }
        .render_to(sink);
    }

    /// 点状外观只画圆点；否则用声明的图标，没有图标时已完成步骤画对勾，其余用步骤序号。
    fn render_indicator(
        &self,
        ctx: &ClosureCtx<'_>,
        step: &Step,
        index: usize,
        status: StepStatus,
        sink: &mut RenderSink<'_>,
    ) {
        if self.variant == StepsVariant::Dot {
            crate::view! {
                <span class="kxed-wizard-step-dot" aria-hidden="true"></span>
            }
            .render_to(sink);
            return;
        }
        let icon_html = match &step.icon {
            Some(icon) => Some(icon.get(ctx)),
            None if status == StepStatus::Finish => Some(finish_icon()),
            None => None,
        };
        let step_num = index + 1;
        crate::view! {
            <span class={ElementKind::WIZARD_STEP_ICON.default_classes()} aria-hidden="true">
                @if let Some(ref html) = icon_html {
                    {PreEscaped(html.0.as_str())}
                } else {
                    {step_num}
                }
            </span>
        }
        .render_to(sink);
    }

    fn render_step_text(
        &self,
        ctx: &ClosureCtx<'_>,
        step: &Step,
        status_label: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let label = step.label.get(ctx);
        let desc = step.description.as_ref().map(|d| d.get(ctx));
        crate::view! {
            <span class={ElementKind::WIZARD_STEP_TEXT.default_classes()}>
                <span class={ElementKind::WIZARD_STEP_LABEL.default_classes()}>{label}</span>
                @if let Some(ref desc) = desc {
                    <span class={ElementKind::WIZARD_STEP_DESCRIPTION.default_classes()}>{desc}</span>
                }
                <span class="kxed-sr-only">{status_label}</span>
            </span>
        }
        .render_to(sink);
    }

    /// 只渲染当前步的 schema，其余步的字段不进 DOM，因此也不会被浏览器脏值回传灌进 store；收集渲染要取回全部步骤的字段供派生校验与提交面使用，输出本就丢弃，因此逐步渲染。
    pub(super) fn render_panels(
        &self,
        ctx: &ClosureCtx<'_>,
        steps: &[&Step],
        name: &str,
        dom: &str,
        progress: &Progress,
        sink: &mut RenderSink<'_>,
    ) {
        if collecting(ctx) {
            let active_step = steps.get(progress.active).copied();
            for step in &self.steps {
                let is_active = active_step.is_some_and(|s| std::ptr::eq(s, step));
                let step_cond = effective_condition(ctx, step.visible_when.as_ref());
                let step_ctx = step_cond
                    .as_ref()
                    .map(|c| ctx.with_condition(c))
                    .unwrap_or(*ctx);
                let step_ctx = step_ctx.shaped_if(is_active);
                step.schema.get(&step_ctx).render(&step_ctx, sink);
            }
            return;
        }
        let index = progress.active;
        if let Some(step) = steps.get(index) {
            let step_cond = effective_condition(ctx, step.visible_when.as_ref());
            let step_ctx = step_cond
                .as_ref()
                .map(|c| ctx.with_condition(c))
                .unwrap_or(*ctx);
            let mut attrs = AttrBag::new()
                .id(format!("{dom}-panel-{index}"))
                .class(ElementKind::WIZARD_PANEL.default_classes())
                .role("tabpanel")
                .tabindex(-1)
                .aria("labelledby", format!("{dom}-step-{index}"))
                .data("livecell-key", format!("wizard:{name}:{index}"));
            let mut declarations = step.columns.declarations(&step_ctx);
            if !declarations.is_empty() {
                attrs = attrs.class(ElementKind::GRID.default_classes());
            }
            if let Some(condition) = &step.visible_when {
                attrs = condition.toggle(attrs.attr("x-data", "{}"), ctx);
                if !condition.matches_for_x_show(ctx) {
                    declarations.push("display:none".to_string());
                }
            }
            if let Some(style) = style_attribute(declarations) {
                attrs = attrs.attr("style", style);
            }
            let body = Lazy::new(|s: &mut RenderSink<'_>| {
                step.schema.get(&step_ctx).render(&step_ctx, s);
            });
            crate::view! {
                <div ..attrs>{body}</div>
            }
            .render_to(sink);
        }
    }

    pub(super) fn render_errors(&self, dom: &str, progress: &Progress, sink: &mut RenderSink<'_>) {
        let id = errors_id(dom);
        let items = Lazy::new(|s: &mut RenderSink<'_>| {
            for message in &progress.messages {
                crate::view! {
                    <p class={ElementKind::ERROR.default_classes()}>{message}</p>
                }
                .render_to(s);
            }
        });
        crate::view! {
            <div id={id.as_str()} class={ElementKind::WIZARD_ERRORS.default_classes()} role="alert">
                {items}
            </div>
        }
        .render_to(sink);
    }

    pub(super) fn render_actions(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
        sink: &mut RenderSink<'_>,
    ) {
        let step = params(&[ctx.item_path(name).into()]);
        // 固定 key：首步只有「下一步」，没有 key 时换步会把这个按钮节点原位改成「上一步」。
        let prev = (progress.active > 0).then(|| {
            let attrs = step_button_attrs(Variant::Default)
                .data("livecell-key", format!("wizard:{name}:prev"))
                .data("livecell-click", crate::sdui::FIELD_PREV)
                .data("livecell-params", &step)
                .data("kxed-await-upload", "");
            (attrs, self.previous_label.get(ctx))
        });
        let next = (progress.active < progress.last).then(|| {
            let mut attrs = step_button_attrs(Variant::Filled)
                .data("livecell-key", format!("wizard:{name}:next"))
                .data("livecell-click", crate::sdui::FIELD_NEXT)
                .data("livecell-params", &step)
                .data("livecell-validate", "");
            if !progress.messages.is_empty() {
                attrs = attrs.aria("describedby", errors_id(dom));
            }
            (attrs, self.next_label.get(ctx))
        });
        if prev.is_none() && next.is_none() {
            return;
        }
        crate::view! {
            <div class={ElementKind::WIZARD_ACTIONS.default_classes()}>
                @if let Some((ref prev_attrs, ref label)) = prev {
                    <button ..prev_attrs>{label}</button>
                }
                @if let Some((ref next_attrs, ref label)) = next {
                    <button ..next_attrs>{label}</button>
                }
            </div>
        }
        .render_to(sink);
    }
}

fn errors_id(dom: &str) -> String {
    format!("{dom}-wizard-errors")
}

/// 与 Mantine Stepper 示例一致：上一步是 default，下一步是默认的主色 filled。
fn step_button_attrs(variant: Variant) -> AttrBag {
    AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(variant.class())
        .attr("type", "button")
}

fn params(values: &[serde_json::Value]) -> String {
    serde_json::to_string(values).expect("wizard params serialize")
}
