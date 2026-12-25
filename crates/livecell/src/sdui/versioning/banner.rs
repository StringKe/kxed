//! `VersionBanner` 组件：历史快照只读预览横幅，清晰标识当前预览的历史版本号、创建时间与作者，提供「返回当前版本」「与当前对比」「回滚到此版本」三个动作槽。

use super::status::VersionStatus;
use super::{VERSION_BANNER, versioning_style};
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaComponent, SchemaSource,
    field_api::component_asset_builders,
};
use crate::sdui::{
    Assets, Button, Color, Lazy, MessageArg, RenderSink, RenderSsr, Size, TimeDisplay, Variant,
    icons, push_assets, push_style, view,
};
use serde_json::Value;

/// 历史版本只读预览横幅。
pub struct VersionBanner {
    version_label: Closure<String>,
    status: Option<VersionStatus>,
    created_at: Option<Closure<String>>,
    author: Option<Closure<String>>,
    return_action: Option<Closure<String>>,
    compare_action: Option<Closure<String>>,
    compare_arguments: Vec<Value>,
    rollback_action: Option<Closure<String>>,
    rollback_arguments: Vec<Value>,
    extra_actions: Option<SchemaSource>,
    assets: Assets,
}

impl VersionBanner {
    pub fn make(version_label: impl IntoClosure<String>) -> Self {
        Self {
            version_label: version_label.into_closure(),
            status: None,
            created_at: None,
            author: None,
            return_action: None,
            compare_action: None,
            compare_arguments: Vec::new(),
            rollback_action: None,
            rollback_arguments: Vec::new(),
            extra_actions: None,
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);

    pub fn status(mut self, status: VersionStatus) -> Self {
        self.status = Some(status);
        self
    }

    closure_builders! {
        created_at(iso: String) => Some;
        author(author: String) => Some;
        return_action(action: String) => Some;
        compare_action(action: String) => Some;
        rollback_action(action: String) => Some;
    }

    pub fn compare_arguments(mut self, arguments: Vec<Value>) -> Self {
        self.compare_arguments = arguments;
        self
    }

    pub fn rollback_arguments(mut self, arguments: Vec<Value>) -> Self {
        self.rollback_arguments = arguments;
        self
    }

    pub fn extra_actions(mut self, schema: impl IntoSchema) -> Self {
        self.extra_actions = Some(schema.into_schema());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = VERSION_BANNER.default_classes();
        let region_label = ctx.sdui("sdui-versioning-banner-label");
        let version = self.version_label.get(ctx);
        let title = ctx.sdui_with(
            "sdui-versioning-banner-title",
            &[("version", MessageArg::from(version.clone()))],
        );
        let author = self
            .author
            .as_ref()
            .map(|a| a.get(ctx))
            .filter(|a| !a.is_empty());
        let created_at = self
            .created_at
            .as_ref()
            .map(|t| t.get(ctx))
            .filter(|t| !t.is_empty());

        view! {
            <section
                class={class}
                role="region"
                aria-label={&region_label}
                data-version-banner={&version}
            >
                <div class="kxed-version-banner-body">
                    <p class="kxed-version-banner-heading">
                        {icons::alert_triangle()}
                        <span>{&title}</span>
                        {Lazy::new(|s| {
                            if let Some(status) = self.status {
                                status.badge(ctx).render_schema(ctx, s);
                            }
                        })}
                    </p>
                    @if author.is_some() || created_at.is_some() {
                        <div class="kxed-version-banner-meta">
                            @if let Some(ref author) = author {
                                <span class="kxed-version-meta-item">
                                    {icons::user()}
                                    <span>{author}</span>
                                </span>
                            }
                            @if let Some(ref created_at) = created_at {
                                <span class="kxed-version-meta-item">
                                    {icons::clock()}
                                    {TimeDisplay::iso(created_at.clone())}
                                </span>
                            }
                        </div>
                    }
                </div>
                <div class="kxed-version-banner-actions">
                    {Lazy::new(|s| {
                        if let Some(action) = &self.return_action {
                            Button::make(ctx.sdui("sdui-versioning-banner-return"))
                                .action(action.get(ctx))
                                .variant(Variant::Default)
                                .size(Size::Xs)
                                .render_with_context(ctx, s);
                        }
                        if let Some(action) = &self.compare_action {
                            Button::make(ctx.sdui("sdui-versioning-banner-compare"))
                                .action(action.get(ctx))
                                .arguments(self.compare_arguments.clone())
                                .icon(icons::layers())
                                .variant(Variant::Default)
                                .size(Size::Xs)
                                .render_with_context(ctx, s);
                        }
                        if let Some(action) = &self.rollback_action {
                            Button::make(ctx.sdui("sdui-versioning-banner-rollback"))
                                .action(action.get(ctx))
                                .arguments(self.rollback_arguments.clone())
                                .icon(icons::undo())
                                .color(Color::Danger)
                                .variant(Variant::Outline)
                                .size(Size::Xs)
                                .render_with_context(ctx, s);
                        }
                        if let Some(extra) = &self.extra_actions {
                            extra.view_in(ctx).render_to(s);
                        }
                    })}
                </div>
            </section>
        }
        .render_to(sink);
        push_style(sink, versioning_style());
        push_assets(sink, &self.assets);
    }
}

crate::sdui::schema::impl_schema_render!(VersionBanner);
