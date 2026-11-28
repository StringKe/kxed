//! 向导的四段 HTML：步骤条、当前面板、阻挡提示与前后动作。步骤条与动作都走 `$field.*`，runtime 直接消费，不惊动组件。

use super::status::finish_icon;
use super::{Progress, StepStatus, StepsVariant, Wizard};
use crate::sdui::schema::nested::collecting;
use crate::sdui::schema::{Color, ElementKind, Variant};
use crate::sdui::{ClosureCtx, Html, HtmlButton, HtmlDiv, HtmlP, HtmlSpan, ToHtml};

impl Wizard {
    pub(super) fn step_list(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
    ) -> Html {
        let mut list = HtmlDiv::new()
            .class(ElementKind::WIZARD_LIST.default_classes())
            .role("tablist");
        if self.vertical {
            list = list.aria("orientation", "vertical");
        }
        // 档位只写在步骤条上：写在根上会传进各步面板，改掉面板里搜索框与筛选这类控件的高度。
        if let Some(size) = self.size.get(ctx).data_value() {
            list = list.data(crate::sdui::Size::DATA, size);
        }
        let target = ctx.item_path(name);
        for (index, step) in self.steps.iter().enumerate() {
            let selected = index == progress.active;
            let status = step
                .status
                .as_ref()
                .map_or_else(|| progress.status_of(index), |status| status.get(ctx));
            let mut button = HtmlButton::new()
                .id(format!("{dom}-step-{index}"))
                .class(ElementKind::WIZARD_STEP.default_classes())
                .class(status.class())
                .r#type("button")
                .role("tab")
                .aria("selected", selected.to_string())
                .aria("controls", format!("{dom}-panel-{index}"));
            if selected {
                button = button.aria("current", "step");
            }
            button = button.child(self.indicator(ctx, index, status));
            let label = self.status_labels.get(status, ctx);
            button = button.child(
                self.step_text(ctx, index).child(
                    HtmlSpan::new()
                        .class("kxed-sr-only")
                        .child(Html::text(&label)),
                ),
            );
            list = list.child(
                button
                    .data("livecell-click", crate::sdui::FIELD_SELECT)
                    .data(
                        "livecell-params",
                        params(&[target.as_str().into(), index.into()]),
                    )
                    .data("livecell-optimistic", "false"),
            );
        }
        list.to_html()
    }

    /// 点状外观只画圆点；否则用声明的图标，没有图标时已完成步骤画对勾，其余用步骤序号。
    fn indicator(&self, ctx: &ClosureCtx<'_>, index: usize, status: StepStatus) -> Html {
        if self.variant == StepsVariant::Dot {
            return HtmlSpan::new()
                .class("kxed-wizard-step-dot")
                .aria("hidden", "true")
                .to_html();
        }
        let content = match &self.steps[index].icon {
            Some(icon) => icon.get(ctx),
            None if status == StepStatus::Finish => finish_icon(),
            None => Html::text(&(index + 1).to_string()),
        };
        HtmlSpan::new()
            .class(ElementKind::WIZARD_STEP_ICON.default_classes())
            .aria("hidden", "true")
            .child(content)
            .to_html()
    }

    fn step_text(&self, ctx: &ClosureCtx<'_>, index: usize) -> HtmlSpan {
        let step = &self.steps[index];
        let mut text = HtmlSpan::new()
            .class(ElementKind::WIZARD_STEP_TEXT.default_classes())
            .child(
                HtmlSpan::new()
                    .class(ElementKind::WIZARD_STEP_LABEL.default_classes())
                    .child(Html::text(&step.label.get(ctx))),
            );
        if let Some(description) = &step.description {
            text = text.child(
                HtmlSpan::new()
                    .class(ElementKind::WIZARD_STEP_DESCRIPTION.default_classes())
                    .child(Html::text(&description.get(ctx))),
            );
        }
        text
    }

    /// 只渲染当前步的 schema，其余步的字段不进 DOM，因此也不会被浏览器脏值回传灌进 store；收集渲染要取回全部步骤的字段供派生校验与提交面使用，输出本就丢弃，因此逐步渲染。
    pub(super) fn panels(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
    ) -> Vec<Html> {
        if collecting(ctx) {
            return self
                .steps
                .iter()
                .map(|step| step.schema.get(ctx).render(ctx))
                .collect();
        }
        let index = progress.active;
        self.steps
            .get(index)
            .map(|step| {
                HtmlDiv::new()
                    .id(format!("{dom}-panel-{index}"))
                    .class(ElementKind::WIZARD_PANEL.default_classes())
                    .role("tabpanel")
                    .aria("labelledby", format!("{dom}-step-{index}"))
                    .data("livecell-key", format!("wizard:{name}:{index}"))
                    .child(step.schema.get(ctx).render(ctx))
                    .to_html()
            })
            .into_iter()
            .collect()
    }

    pub(super) fn errors(&self, dom: &str, progress: &Progress) -> Html {
        HtmlDiv::new()
            .id(errors_id(dom))
            .class(ElementKind::WIZARD_ERRORS.default_classes())
            .role("alert")
            .children(progress.messages.iter().map(|message| {
                HtmlP::new()
                    .class(ElementKind::ERROR.default_classes())
                    .child(Html::text(message))
                    .to_html()
            }))
            .to_html()
    }

    pub(super) fn actions(
        &self,
        ctx: &ClosureCtx<'_>,
        name: &str,
        dom: &str,
        progress: &Progress,
    ) -> Html {
        let mut actions = HtmlDiv::new().class(ElementKind::WIZARD_ACTIONS.default_classes());
        let step = params(&[ctx.item_path(name).into()]);
        if progress.active > 0 {
            actions = actions.child(
                step_button(
                    &self.previous_label.get(ctx),
                    Variant::Outlined,
                    Color::Default,
                )
                .data("livecell-click", crate::sdui::FIELD_PREV)
                .data("livecell-params", &step),
            );
        }
        if progress.active < progress.last {
            let mut next = step_button(&self.next_label.get(ctx), Variant::Filled, Color::Primary)
                .data("livecell-click", crate::sdui::FIELD_NEXT)
                .data("livecell-params", &step)
                .data("livecell-validate", "");
            if !progress.messages.is_empty() {
                next = next.aria("describedby", errors_id(dom));
            }
            actions = actions.child(next);
        }
        actions.to_html()
    }
}

fn errors_id(dom: &str) -> String {
    format!("{dom}-wizard-errors")
}

fn step_button(label: &str, variant: Variant, color: Color) -> HtmlButton {
    let mut button = HtmlButton::new()
        .class(ElementKind::BUTTON.default_classes())
        .class(color.class())
        .r#type("button")
        .child(Html::text(label));
    if let Some(variant) = variant.class() {
        button = button.class(variant);
    }
    button
}

fn params(values: &[serde_json::Value]) -> String {
    serde_json::to_string(values).expect("wizard params serialize")
}
