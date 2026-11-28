//! FlowSteps：只读的流转步骤条，例如订单的待付款、已付款、已发货、已完成。外观与 Wizard 的步骤条同一套，但没有面板、翻页与点击，每一步的状态由调用方按记录当前走到哪一步给出。

use super::status::{finish_icon, StatusLabels, StepStatus};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ElementKind, IntoClosure,
    SchemaComponent,
};
use crate::sdui::value::standard_date_time;
use crate::sdui::{Assets, Html, HtmlDiv, HtmlSpan, HtmlTime, ToHtml};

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut list = HtmlDiv::new()
            .class(ElementKind::WIZARD_LIST.default_classes())
            .role("list");
        if let Some(label) = &self.label {
            list = list.aria("label", label.get(ctx));
        }
        for (index, step) in self.steps.iter().enumerate() {
            list = list.child(self.render_step(ctx, index, step));
        }
        HtmlDiv::new()
            .class(ElementKind::WIZARD.default_classes())
            .class(FLOW_STEPS.default_classes())
            .child(list)
            .to_html()
            .style(crate::sdui::style!(file: "assets/wizard.css"))
            .with_assets(&self.assets)
    }

    fn render_step(&self, ctx: &ClosureCtx<'_>, index: usize, step: &FlowStep) -> Html {
        let status = step.status.get(ctx);
        let mut item = HtmlDiv::new()
            .class(ElementKind::WIZARD_STEP.default_classes())
            .class(status.class())
            .role("listitem");
        if status == StepStatus::Process {
            item = item.aria("current", "step");
        }
        let mut text = HtmlSpan::new()
            .class(ElementKind::WIZARD_STEP_TEXT.default_classes())
            .child(
                HtmlSpan::new()
                    .class(ElementKind::WIZARD_STEP_LABEL.default_classes())
                    .child(Html::text(&step.label.get(ctx))),
            );
        if let Some(description) = self.description(ctx, step) {
            text = text.child(description);
        }
        let state = self.status_labels.get(status, ctx);
        let marker = if status == StepStatus::Finish {
            finish_icon()
        } else {
            Html::text(&(index + 1).to_string())
        };
        item.child(
            HtmlSpan::new()
                .class(ElementKind::WIZARD_STEP_ICON.default_classes())
                .aria("hidden", "true")
                .child(marker),
        )
        .child(
            text.child(
                HtmlSpan::new()
                    .class("kxed-sr-only")
                    .child(Html::text(&state)),
            ),
        )
        .to_html()
    }

    fn description(&self, ctx: &ClosureCtx<'_>, step: &FlowStep) -> Option<Html> {
        let at = step
            .at
            .as_ref()
            .map(|at| at.get(ctx))
            .filter(|at| !at.is_empty());
        let content = match (at, &step.description) {
            (Some(at), _) => HtmlTime::new()
                .datetime(at.clone())
                .data("livecell-local-time", "datetime")
                .child(Html::text(&standard_date_time(&at)))
                .to_html(),
            (None, Some(description)) => Html::text(&description.get(ctx)),
            (None, None) => return None,
        };
        Some(
            HtmlSpan::new()
                .class(ElementKind::WIZARD_STEP_DESCRIPTION.default_classes())
                .child(content)
                .to_html(),
        )
    }
}

impl Default for FlowSteps {
    fn default() -> Self {
        Self::make()
    }
}

impl SchemaComponent for FlowSteps {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}
