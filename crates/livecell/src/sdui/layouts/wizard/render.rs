//! 向导的四段 HTML：步骤条、当前面板、阻挡提示与前后动作。步骤条与动作都走 `$field.*`，runtime 直接消费，不惊动组件。

use super::status::finish_icon;
use super::{Progress, StepStatus, StepsVariant, Wizard};
use crate::sdui::schema::nested::collecting;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::{write_el, AttrBag, AttrBagExt, ClosureCtx, RenderSink};

impl Wizard {
    pub(super) fn render_step_list(
        &self,
        ctx: &ClosureCtx<'_>,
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
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(crate::sdui::Size::DATA, size);
        }
        let target = ctx.item_path(name);
        write_el(sink, "div", &attrs, |s| {
            for (index, step) in self.steps.iter().enumerate() {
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
                btn_attrs = btn_attrs
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data(
                        "livecell-params",
                        params(&[target.as_str().into(), index.into()]),
                    )
                    .data("livecell-optimistic", "false");
                let status_label = self.status_labels.get(status, ctx);
                write_el(s, "button", &btn_attrs, |s2| {
                    self.render_indicator(ctx, index, status, s2);
                    self.render_step_text(ctx, index, &status_label, s2);
                });
            }
        });
    }

    /// 点状外观只画圆点；否则用声明的图标，没有图标时已完成步骤画对勾，其余用步骤序号。
    fn render_indicator(
        &self,
        ctx: &ClosureCtx<'_>,
        index: usize,
        status: StepStatus,
        sink: &mut RenderSink<'_>,
    ) {
        if self.variant == StepsVariant::Dot {
            let dot_attrs = AttrBag::new()
                .class("kxed-wizard-step-dot")
                .aria("hidden", "true");
            write_el(sink, "span", &dot_attrs, |_| {});
            return;
        }
        let icon_attrs = AttrBag::new()
            .class(ElementKind::WIZARD_STEP_ICON.default_classes())
            .aria("hidden", "true");
        write_el(sink, "span", &icon_attrs, |s| match &self.steps[index].icon {
            Some(icon) => {
                let html = icon.get(ctx);
                s.buf.push_raw(&html.0);
            }
            None if status == StepStatus::Finish => {
                let icon = finish_icon();
                s.buf.push_raw(&icon.0);
            }
            None => {
                s.buf.push_escaped(&(index + 1).to_string());
            }
        });
    }

    fn render_step_text(
        &self,
        ctx: &ClosureCtx<'_>,
        index: usize,
        status_label: &str,
        sink: &mut RenderSink<'_>,
    ) {
        let step = &self.steps[index];
        let text_attrs = AttrBag::new().class(ElementKind::WIZARD_STEP_TEXT.default_classes());
        write_el(sink, "span", &text_attrs, |s| {
            let label_attrs = AttrBag::new().class(ElementKind::WIZARD_STEP_LABEL.default_classes());
            let label = step.label.get(ctx);
            write_el(s, "span", &label_attrs, |s2| s2.buf.push_escaped(&label));
            if let Some(description) = &step.description {
                let desc_attrs =
                    AttrBag::new().class(ElementKind::WIZARD_STEP_DESCRIPTION.default_classes());
                let desc = description.get(ctx);
                write_el(s, "span", &desc_attrs, |s2| s2.buf.push_escaped(&desc));
            }
            let sr_attrs = AttrBag::new().class("kxed-sr-only");
            write_el(s, "span", &sr_attrs, |s2| s2.buf.push_escaped(status_label));
        });
    }

    /// 只渲染当前步的 schema，其余步的字段不进 DOM，因此也不会被浏览器脏值回传灌进 store；收集渲染要取回全部步骤的字段供派生校验与提交面使用，输出本就丢弃，因此逐步渲染。
    pub(super) fn render_panels(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
        sink: &mut RenderSink<'_>,
    ) {
        if collecting(ctx) {
            for step in &self.steps {
                step.schema.get(ctx).render(ctx, sink);
            }
            return;
        }
        let index = progress.active;
        if let Some(step) = self.steps.get(index) {
            let attrs = AttrBag::new()
                .id(format!("{dom}-panel-{index}"))
                .class(ElementKind::WIZARD_PANEL.default_classes())
                .role("tabpanel")
                .aria("labelledby", format!("{dom}-step-{index}"))
                .data("livecell-key", format!("wizard:{name}:{index}"));
            write_el(sink, "div", &attrs, |s| {
                step.schema.get(ctx).render(ctx, s);
            });
        }
    }

    pub(super) fn render_errors(&self, dom: &str, progress: &Progress, sink: &mut RenderSink<'_>) {
        let attrs = AttrBag::new()
            .id(errors_id(dom))
            .class(ElementKind::WIZARD_ERRORS.default_classes())
            .role("alert");
        let err_attrs = AttrBag::new().class(ElementKind::ERROR.default_classes());
        write_el(sink, "div", &attrs, |s| {
            for message in &progress.messages {
                write_el(s, "p", &err_attrs, |s2| s2.buf.push_escaped(message));
            }
        });
    }

    pub(super) fn render_actions(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
        sink: &mut RenderSink<'_>,
    ) {
        let attrs = AttrBag::new().class(ElementKind::WIZARD_ACTIONS.default_classes());
        let step = params(&[ctx.item_path(name).into()]);
        write_el(sink, "div", &attrs, |s| {
            if progress.active > 0 {
                let prev_attrs = step_button_attrs(Variant::Outlined, Color::Default)
                    .data("livecell-click", crate::sdui::FIELD_PREV)
                    .data("livecell-params", &step);
                let label = self.previous_label.get(ctx);
                write_el(s, "button", &prev_attrs, |s2| s2.buf.push_escaped(&label));
            }
            if progress.active < progress.last {
                let mut next_attrs = step_button_attrs(Variant::Filled, Color::Primary)
                    .data("livecell-click", crate::sdui::FIELD_NEXT)
                    .data("livecell-params", &step)
                    .data("livecell-validate", "");
                if !progress.messages.is_empty() {
                    next_attrs = next_attrs.aria("describedby", errors_id(dom));
                }
                let label = self.next_label.get(ctx);
                write_el(s, "button", &next_attrs, |s2| s2.buf.push_escaped(&label));
            }
        });
    }
}

fn errors_id(dom: &str) -> String {
    format!("{dom}-wizard-errors")
}

fn step_button_attrs(variant: Variant, color: Color) -> AttrBag {
    let mut attrs = AttrBag::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(color.class())
        .attr("type", "button");
    if let Some(variant) = variant.class() {
        attrs = attrs.class(variant);
    }
    attrs
}

fn params(values: &[serde_json::Value]) -> String {
    serde_json::to_string(values).expect("wizard params serialize")
}
