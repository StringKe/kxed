//! Wizard：分步表单。`$field.next` / `$field.prev` / `$field.select` 由 runtime 直接消费，组件拦不到点击，步骤校验因此在渲染时把当前步夹回来：store 的目标步越过未通过校验的步时向导停在那一步并显示错误，填好之后下一次渲染自动前进。
//! Next 与 Back 从展示的这一步起算。

mod flow;
mod position;
mod render;
mod status;
mod step;

pub use flow::{FlowStep, FlowSteps};
pub use position::{WizardPosition, observe_wizard};
pub use status::{StepStatus, StepsVariant};
pub use step::Step;

use super::builders::{layout_condition_builders, layout_visibility_builders};
use super::span::{GridColumns, effective_condition, span_declarations, style_attribute, token};
use crate::sdui::schema::derived::{FieldSet, covers};
use crate::sdui::schema::nested::{collecting, collecting_hidden, register_rendered};
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, IntoClosure, Size, Surface,
    field_api::component_asset_builders, shape,
};
use crate::sdui::store::rendered::RenderedCollection;
use crate::sdui::{
    Assets, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_assets, push_style,
};
use status::StatusLabels;

pub struct Wizard {
    name: Closure<String>,
    steps: Vec<Step>,
    active: Closure<usize>,
    skippable: Closure<bool>,
    next_label: Closure<String>,
    previous_label: Closure<String>,
    vertical: bool,
    size: Closure<Size>,
    surface: Closure<Surface>,
    variant: StepsVariant,
    status_labels: StatusLabels,
    visible: Closure<bool>,
    visible_when: Option<Condition>,
    span: ColumnSpan,
    assets: Assets,
}

/// 一次渲染里已经定下来的步进状态，供 `render` 子 module 的各段共用。
pub(super) struct Progress {
    pub active: usize,
    pub last: usize,
    /// 拦下这次前进的文案。它非空就等于用户按过 Next 而当前步没通过，空集合时不渲染提示，刚打开的向导因此不会先甩出一串必填错误。
    pub messages: Vec<String>,
}

impl Wizard {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            steps: Vec::new(),
            active: Closure::value(0),
            skippable: Closure::value(false),
            next_label: crate::sdui::i18n::msg("sdui-wizard-next"),
            previous_label: crate::sdui::i18n::msg("sdui-wizard-back"),
            vertical: false,
            size: Closure::value(Size::Md),
            surface: Closure::value(Surface::default()),
            variant: StepsVariant::Default,
            status_labels: StatusLabels::default(),
            visible: Closure::value(true),
            visible_when: None,
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    layout_visibility_builders!();
    layout_condition_builders!();

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器或资源表单里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    pub fn steps(mut self, steps: impl IntoIterator<Item = Step>) -> Self {
        self.steps.extend(steps);
        self
    }

    /// store 里还没有步进记录时停在哪一步。
    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
        self
    }

    /// 全部步骤都不阻挡前进，等价于给每一步都加 `Step::skippable`。
    pub fn skippable(self) -> Self {
        self.skippable_if(true)
    }

    pub fn skippable_if(mut self, skippable: impl IntoClosure<bool>) -> Self {
        self.skippable = skippable.into_closure();
        self
    }

    pub fn next_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.next_label = label.into_closure();
        self
    }

    pub fn previous_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.previous_label = label.into_closure();
        self
    }

    /// 步骤条竖排在面板一侧，窄容器下回到横排。
    pub fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    /// 步骤条尺寸，默认 `Md`。其余档写进步骤条 `kxed-wizard-list` 的 `data-kxed-size`，xs 到 xl 的序号圈与字号逐档变大；各步面板里的控件不跟着变。
    pub fn size(mut self, size: impl IntoClosure<Size>) -> Self {
        self.size = size.into_closure();
        self
    }

    pub fn variant(mut self, variant: StepsVariant) -> Self {
        self.variant = variant;
        self
    }

    /// 某个状态读给读屏软件的文字。
    pub fn status_label(mut self, status: StepStatus, label: impl IntoClosure<String>) -> Self {
        self.status_labels.set(status, label.into_closure());
        self
    }

    pub(super) fn visible_steps(&self, ctx: &ClosureCtx<'_>) -> Vec<&Step> {
        self.steps
            .iter()
            .filter(|step| step.visible.get(ctx))
            .collect()
    }

    fn collect_steps(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        for step in &self.steps {
            let step_cond = effective_condition(ctx, step.visible_when.as_ref());
            let step_ctx = step_cond
                .as_ref()
                .map(|c| ctx.with_condition(c))
                .unwrap_or(*ctx);
            step.schema.get(&step_ctx).render(&step_ctx, sink);
        }
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let wizard_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                self.collect_steps(&wizard_ctx, sink);
            }
            return;
        }
        let name = self.name.get(&wizard_ctx);
        let dom = token(&name, "wizard");
        let steps = self.visible_steps(&wizard_ctx);
        let progress = self.progress(&wizard_ctx, &steps);
        let surface = self.surface.get(&wizard_ctx);
        let block = shape::Block::Steps(steps.len());
        let _shape = shape::open_as(
            &wizard_ctx,
            block,
            (surface, false),
            &GridColumns::default(),
            &self.span,
        );
        if !crate::sdui::schema::nested::suppress_side_effects(&wizard_ctx) {
            position::report(WizardPosition {
                step: progress.active,
                last: progress.last,
            });
        }
        // runtime 的 Next 与 Back 从这次展示的当前步起算，不从 store 里可能领先的目标步起算。
        if !steps.is_empty() {
            let read = wizard_ctx.get(&name).cloned();
            let shown = progress.active as i64;
            register_rendered(
                &wizard_ctx,
                &name,
                RenderedCollection::Cursor { shown, read },
            );
        }
        let mut attrs = AttrBag::new()
            .class(ElementKind::WIZARD.default_classes())
            .data(Surface::DATA, surface.name())
            .data("livecell-wizard", &name);
        if self.vertical {
            attrs = attrs.class("kxed-wizard-vertical");
        }
        if let Some(class) = self.variant.class() {
            attrs = attrs.class(class);
        }
        let mut declarations = span_declarations(&self.span, &wizard_ctx);
        if let Some(condition) = &self.visible_when {
            attrs = attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_step_list(&wizard_ctx, &steps, &name, &dom, &progress, s);
            self.render_panels(&wizard_ctx, &steps, &name, &dom, &progress, s);
            if !progress.messages.is_empty() {
                self.render_errors(&dom, &progress, s);
            }
            self.render_actions(&wizard_ctx, &name, &dom, &progress, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/wizard.css"));
        push_assets(sink, &self.assets);
    }

    /// Next 始终可点：runtime 直接消费 `$field.next`，组件拦不到点击，禁用按钮只会让用户停在原地又看不到原因。目标步越过未通过校验的步时在这里夹回来并交出那一步的文案。
    fn progress(&self, ctx: &ClosureCtx<'_>, steps: &[&Step]) -> Progress {
        let last = steps.len().saturating_sub(1);
        let requested = self
            .stored_step(ctx)
            .unwrap_or_else(|| self.active.get(ctx))
            .min(last);
        let skip_all = self.skippable.get(ctx);
        let mut active = requested;
        let mut messages = Vec::new();
        for (index, step) in steps.iter().take(requested).enumerate() {
            let found = step.messages(ctx, skip_all);
            if found.is_empty() {
                continue;
            }
            active = index;
            messages = found;
            break;
        }
        if messages.is_empty() {
            active = self.first_invalid_step(ctx, steps).unwrap_or(active);
        }
        Progress {
            active,
            last,
            messages,
        }
    }

    /// 提交后服务端校验错误落在的第一步。其余步的字段不进 DOM，错误只有切到那一步才看得见，提交失败时回到出错步骤；当前步自己有错时不换步。
    fn first_invalid_step(&self, ctx: &ClosureCtx<'_>, steps: &[&Step]) -> Option<usize> {
        if collecting(ctx) {
            return None;
        }
        let invalid: Vec<&str> = ctx.invalid_fields().collect();
        if invalid.is_empty() {
            return None;
        }
        let owns = |index: usize| {
            let mut fields = FieldSet::default();
            fields.source(steps[index].schema.clone());
            fields.entries(ctx).iter().any(|entry| {
                invalid
                    .iter()
                    .any(|field| covers(&entry.name, field) || covers(field, &entry.name))
            })
        };
        let shown = self
            .stored_step(ctx)
            .unwrap_or_else(|| self.active.get(ctx));
        if steps.get(shown).is_some() && owns(shown) {
            return None;
        }
        (0..steps.len()).find(|&index| owns(index))
    }

    fn stored_step(&self, ctx: &ClosureCtx<'_>) -> Option<usize> {
        ctx.get(&self.name.get(ctx))
            .and_then(serde_json::Value::as_u64)
            .map(|value| value as usize)
    }
}
