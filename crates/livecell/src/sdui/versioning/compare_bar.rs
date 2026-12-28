//! `VersionCompareBar` 组件：提供 Base / Target 双版本选择器、方向交换按钮、「仅看差异」过滤开关与差异统计摘要。

use super::diff_render::render_stats_badges;
use super::line_diff::DiffSummary;
use super::status::VersionStatus;
use super::{VERSION_COMPARE_BAR, versioning_style};
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, Size, field_api::component_asset_builders,
};
use crate::sdui::{
    ActionIcon, Assets, Button, Lazy, RenderSink, RenderSsr, Variant, icons, push_assets,
    push_style, view,
};

/// 对比选择器中的单个版本候选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionOption {
    pub id: String,
    pub label: String,
    pub status: Option<VersionStatus>,
}

impl VersionOption {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            status: None,
        }
    }

    pub fn status(mut self, status: VersionStatus) -> Self {
        self.status = Some(status);
        self
    }
}

/// 双版本选择对比栏。
pub struct VersionCompareBar {
    options: Vec<VersionOption>,
    base: Closure<String>,
    target: Closure<String>,
    base_field: Closure<String>,
    target_field: Closure<String>,
    swap_action: Option<Closure<String>>,
    only_changes: Closure<bool>,
    toggle_changes_action: Option<Closure<String>>,
    stats: Option<DiffSummary>,
    assets: Assets,
}

impl VersionCompareBar {
    pub fn make(options: impl IntoIterator<Item = VersionOption>) -> Self {
        Self {
            options: options.into_iter().collect(),
            base: Closure::value(String::new()),
            target: Closure::value(String::new()),
            base_field: Closure::value("$versioning.base".to_owned()),
            target_field: Closure::value("$versioning.target".to_owned()),
            swap_action: None,
            only_changes: Closure::value(false),
            toggle_changes_action: None,
            stats: None,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    closure_builders! {
        base(id: String);
        target(id: String);
        base_field(field: String);
        target_field(field: String);
        swap_action(action: String) => Some;
        toggle_changes_action(action: String) => Some;
    }

    pub fn only_changes(self) -> Self {
        self.only_changes_if(true)
    }

    pub fn only_changes_if(mut self, only: impl IntoClosure<bool>) -> Self {
        self.only_changes = only.into_closure();
        self
    }

    pub fn stats(mut self, stats: DiffSummary) -> Self {
        self.stats = Some(stats);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = VERSION_COMPARE_BAR.default_classes();
        let region_label = ctx.sdui("sdui-versioning-compare-bar-label");
        let base_label = ctx.sdui("sdui-versioning-compare-base");
        let target_label = ctx.sdui("sdui-versioning-compare-target");
        let base_selected = self.base.get(ctx);
        let target_selected = self.target.get(ctx);
        let base_model = format!("field:{}", self.base_field.get(ctx));
        let target_model = format!("field:{}", self.target_field.get(ctx));
        let only_changes = self.only_changes.get(ctx);

        view! {
            <div class={class} role="region" aria-label={&region_label}>
                <div class="kxed-version-compare-selectors">
                    <label class="kxed-version-compare-field">
                        <span class="kxed-version-compare-label">{&base_label}</span>
                        <select
                            class="kxed-version-compare-select"
                            aria-label={&base_label}
                            data-version-select="base"
                            data-livecell-model={&base_model}
                            data-livecell-events="change"
                            data-livecell-debounce="0"
                        >
                            {Lazy::new(|s| self.render_options(&base_selected, ctx, s))}
                        </select>
                    </label>
                    {Lazy::new(|s| {
                        if let Some(action) = &self.swap_action {
                            ActionIcon::make(
                                ctx.sdui("sdui-versioning-compare-swap"),
                                icons::arrow_left_right(),
                            )
                            .action(action.get(ctx))
                            .variant(Variant::Default)
                            .size(Size::InputSm)
                            .render_with_context(ctx, s);
                        }
                    })}
                    <label class="kxed-version-compare-field">
                        <span class="kxed-version-compare-label">{&target_label}</span>
                        <select
                            class="kxed-version-compare-select"
                            aria-label={&target_label}
                            data-version-select="target"
                            data-livecell-model={&target_model}
                            data-livecell-events="change"
                            data-livecell-debounce="0"
                        >
                            {Lazy::new(|s| self.render_options(&target_selected, ctx, s))}
                        </select>
                    </label>
                </div>
                <div class="kxed-version-compare-controls">
                    {Lazy::new(|s| {
                        if let Some(stats) = self.stats {
                            render_stats_badges(stats, ctx, s);
                        }
                        if let Some(action) = &self.toggle_changes_action {
                            let label = if only_changes {
                                ctx.sdui("sdui-versioning-show-all")
                            } else {
                                ctx.sdui("sdui-versioning-only-changes")
                            };
                            let variant = if only_changes {
                                Variant::Light
                            } else {
                                Variant::Default
                            };
                            Button::make(label)
                                .action(action.get(ctx))
                                .icon(icons::filter())
                                .variant(variant)
                                .size(Size::Xs)
                                .render_with_context(ctx, s);
                        }
                    })}
                </div>
            </div>
        }
        .render_to(sink);
        push_style(sink, versioning_style());
        push_assets(sink, &self.assets);
    }

    fn render_options(&self, selected: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        for option in &self.options {
            let is_selected = option.id == selected;
            let text = match option.status {
                Some(status) => format!("{} ({})", option.label, status.localized_label(ctx)),
                None => option.label.clone(),
            };
            view! {
                <option value={&option.id} selected={is_selected}>{&text}</option>
            }
            .render_to(sink);
        }
    }
}

crate::sdui::schema::impl_schema_render!(VersionCompareBar);
