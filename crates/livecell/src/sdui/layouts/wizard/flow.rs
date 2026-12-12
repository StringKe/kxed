//! FlowSteps：只读的流转步骤条，例如订单的待付款、已付款、已发货、已完成。外观与 Wizard 的步骤条同一套，但没有面板、翻页与点击，每一步的状态由调用方按记录当前走到哪一步给出。

use super::status::{finish_icon, StatusLabels, StepStatus};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{push_assets, push_style, Assets, Lazy, RenderSink, RenderSsr, TimeDisplay};

const FLOW_STEPS: ElementKind = ElementKind::new("kxed-flow-steps");

pub struct FlowStep {
    label: Closure<String>,
    status: Closure<StepStatus>,
    description: Option<Closure<String>>,
    at: Option<Closure<String>>,
}

impl FlowStep {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            status: Closure::value(StepStatus::Wait),
            description: None,
            at: None,
        }
    }

    pub fn status(mut self, status: impl IntoClosure<StepStatus>) -> Self {
        self.status = status.into_closure();
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 这一步发生的时刻，ISO 8601 文本。写成 `<time>` 放在描述位置，按查看者的时区显示，与 `TimelineItem::viewer_time_zone` 同一套换算；空串当作这一步还没发生。
    pub fn at(mut self, at: impl IntoClosure<String>) -> Self {
        self.at = Some(at.into_closure());
        self
    }
}

pub struct FlowSteps {
    steps: Vec<FlowStep>,
    label: Option<Closure<String>>,
    status_labels: StatusLabels,
    assets: Assets,
}

impl FlowSteps {
    pub fn make() -> Self {
        Self {
            steps: Vec::new(),
            label: None,
            status_labels: StatusLabels::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn step(mut self, step: FlowStep) -> Self {
        self.steps.push(step);
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = FlowStep>) -> Self {
        self.steps.extend(steps);
        self
    }

    /// 步骤条的可访问名称。
    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = Some(label.into_closure());
        self
    }

    /// 某个状态读给读屏软件的文字。
    pub fn status_label(mut self, status: StepStatus, label: impl IntoClosure<String>) -> Self {
        self.status_labels.set(status, label.into_closure());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let root_class = format!(
            "{} {}",
            ElementKind::WIZARD.default_classes(),
            FLOW_STEPS.default_classes()
        );
        let aria_label = self.label.as_ref().map(|label| label.get(ctx));
        let steps = Lazy::new(|s: &mut RenderSink<'_>| {
            for (index, step) in self.steps.iter().enumerate() {
                self.render_step(ctx, index, step, s);
            }
        });
        crate::view! {
            <div class={root_class.as_str()}>
                <div
                    class={ElementKind::WIZARD_LIST.default_classes()}
                    role="list"
                    aria-label=aria_label
                >{steps}</div>
            </div>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/wizard.css"));
        push_assets(sink, &self.assets);
    }

    fn render_step(
        &self,
        ctx: &ClosureCtx<'_>,
        index: usize,
        step: &FlowStep,
        sink: &mut RenderSink<'_>,
    ) {
        let status = step.status.get(ctx);
        let item_class = format!(
            "{} {}",
            ElementKind::WIZARD_STEP.default_classes(),
            status.class()
        );
        let aria_current = (status == StepStatus::Process).then_some("step");
        let finish = (status == StepStatus::Finish).then(finish_icon);
        let step_num = index + 1;
        let label = step.label.get(ctx);
        let state = self.status_labels.get(status, ctx);
        let description = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_description(ctx, step, s);
        });
        crate::view! {
            <div class={item_class.as_str()} role="listitem" aria-current=aria_current>
                <span class={ElementKind::WIZARD_STEP_ICON.default_classes()} aria-hidden="true">
                    @if let Some(ref icon) = finish {
                        {crate::PreEscaped(icon.0.as_str())}
                    } else {
                        {step_num}
                    }
                </span>
                <span class={ElementKind::WIZARD_STEP_TEXT.default_classes()}>
                    <span class={ElementKind::WIZARD_STEP_LABEL.default_classes()}>{label}</span>
                    {description}
                    <span class="kxed-sr-only">{state}</span>
                </span>
            </div>
        }
        .render_to(sink);
    }

    fn render_description(&self, ctx: &ClosureCtx<'_>, step: &FlowStep, sink: &mut RenderSink<'_>) {
        let at = step
            .at
            .as_ref()
            .map(|at| at.get(ctx))
            .filter(|at| !at.is_empty());
        let desc_class = ElementKind::WIZARD_STEP_DESCRIPTION.default_classes();
        match (at, &step.description) {
            (Some(at), _) => {
                let time = TimeDisplay::iso(at);
                crate::view! {
                    <span class={desc_class}>{time}</span>
                }
                .render_to(sink);
            }
            (None, Some(description)) => {
                let text = description.get(ctx);
                crate::view! {
                    <span class={desc_class}>{text}</span>
                }
                .render_to(sink);
            }
            (None, None) => {}
        }
    }
}

impl Default for FlowSteps {
    fn default() -> Self {
        Self::make()
    }
}

crate::sdui::schema::impl_schema_render!(FlowSteps);
