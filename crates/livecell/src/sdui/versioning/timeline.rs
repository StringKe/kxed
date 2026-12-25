//! `VersionTimeline` 容器组件：承载版本列表、空态占位与分页「加载更多」动作槽。

use super::timeline_item::VersionItem;
use super::{VERSION_TIMELINE, versioning_style};
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, SchemaComponent, Size, field_api::component_asset_builders,
};
use crate::sdui::{
    Assets, Button, EmptyState, Lazy, RenderSink, RenderSsr, Variant, icons, push_assets,
    push_style, view,
};

/// 版本历史时间线组件，支持空态占位与分页加载更多。
pub struct VersionTimeline {
    items: Vec<VersionItem>,
    label: Option<Closure<String>>,
    empty_title: Option<Closure<String>>,
    empty_description: Option<Closure<String>>,
    has_more: Closure<bool>,
    load_more_action: Option<Closure<String>>,
    load_more_label: Option<Closure<String>>,
    size: Closure<Size>,
    assets: Assets,
}

impl VersionTimeline {
    pub fn make() -> Self {
        Self {
            items: Vec::new(),
            label: None,
            empty_title: None,
            empty_description: None,
            has_more: Closure::value(false),
            load_more_action: None,
            load_more_label: None,
            size: Closure::value(Size::Sm),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn item(mut self, item: VersionItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = VersionItem>) -> Self {
        self.items.extend(items);
        self
    }

    closure_builders! {
        label(label: String) => Some;
        empty_title(title: String) => Some;
        empty_description(description: String) => Some;
        has_more(more: bool);
        load_more_action(action: String) => Some;
        load_more_label(label: String) => Some;
        size(size: Size);
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.items.is_empty() {
            let title = self
                .empty_title
                .as_ref()
                .map_or_else(|| ctx.sdui("sdui-versioning-empty-title"), |t| t.get(ctx));
            let description = self.empty_description.as_ref().map_or_else(
                || ctx.sdui("sdui-versioning-empty-description"),
                |d| d.get(ctx),
            );
            EmptyState::make()
                .icon(icons::clock())
                .title(title)
                .description(description)
                .render_schema(ctx, sink);
            push_style(sink, versioning_style());
            push_assets(sink, &self.assets);
            return;
        }

        let class = VERSION_TIMELINE.default_classes();
        let label = self.label.as_ref().map_or_else(
            || ctx.sdui("sdui-versioning-timeline-label"),
            |l| l.get(ctx),
        );
        let size = self.size.get(ctx).data_value();
        let has_more = self.has_more.get(ctx);
        let load_more_action = self.load_more_action.as_ref().map(|a| a.get(ctx));
        let load_more_label = self
            .load_more_label
            .as_ref()
            .map_or_else(|| ctx.sdui("sdui-versioning-load-more"), |l| l.get(ctx));

        view! {
            <div class="kxed-version-timeline-wrap">
                <ol class={class} aria-label={&label} data-kxed-size={size}>
                    {Lazy::new(|s| {
                        for item in &self.items {
                            item.render(ctx, s);
                        }
                    })}
                </ol>
                @if has_more {
                    @if let Some(ref action) = load_more_action {
                        <div class="kxed-version-timeline-footer">
                            {Lazy::new(|s| {
                                Button::make(load_more_label.clone())
                                    .action(action.clone())
                                    .variant(Variant::Default)
                                    .size(Size::Sm)
                                    .render_with_context(ctx, s);
                            })}
                        </div>
                    }
                }
            </div>
        }
        .render_to(sink);
        push_style(sink, versioning_style());
        push_assets(sink, &self.assets);
    }
}

impl Default for VersionTimeline {
    fn default() -> Self {
        Self::make()
    }
}

crate::sdui::schema::impl_schema_render!(VersionTimeline);
